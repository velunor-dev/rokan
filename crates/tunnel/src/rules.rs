//! Links to peers, their rules, and the way of one visitor: an entry accepts it, gets a carrier to the other side, sends
//! the rule's number with whatever the visitor says meanwhile, and copies both ways once the exit has answered
//! `CONNECTED`. The exit looks the number up among the rules of that peer only, so a peer can reach nothing that its
//! own rules do not name.
//!
//! What a visitor has said before the answer is kept (up to `EARLY`), because a carrier that ends cleanly without an
//! answer was let go unused by the other side, and the visitor then tries another one. A carrier that fails in any
//! other way may have delivered something, so the visitor is closed instead of being served twice.
//! An exit that declines answers, ends its half and reads on until the entry has let go: closing at once would reset
//! the connection and could destroy the answer.
//!
//! `Local` and `Carrier` abort when they are dropped before `done`: the visitor or the target sees a reset, the other
//! side an incomplete stream (TLS without its closing alert, a QUIC stream that is reset). So neither end can take a
//! broken transfer for a complete one, whichever way the task ends. quinn ends a stream cleanly when it is dropped, so
//! there the abort has to be said. A half-closed connection stays half closed.
//!
//! `copy` watches two things while it moves data. A visitor or target that data waits for all the time and that takes
//! less than `ENOUGH` in ten seconds is slow. It holds a part of the window that all streams of a QUIC connection share,
//! so the link has a number of places for slow ones, given back when it speeds up or ends; one that finds none is
//! aborted. A paused download is slow and goes on as long as there is a place.
//! Nothing reads the carrier once the other side has sent everything, or while the visitor or target here takes
//! nothing. Its failure would then go unnoticed and the places stay taken, so it is asked every now and then. What has
//! arrived is still handed to one that takes some of it. A QUIC stream that has sent its end does not tell that the
//! connection below it has failed, so that is asked too.
//!
//! The other side can write a part of an error's text, so control characters are taken out of it (`plain`).
//! `Link::spares` limits the idle connections that a peer may leave with us, above what our own dialer keeps.

use std::collections::{BTreeMap, HashMap};
use std::future::{Future, poll_fn};
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::pin::{Pin, pin};
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::task::{Context, Poll, Waker, ready};
use std::time::Duration;

use quinn::{RecvStream, SendStream};
use rokan_collect::network::Network;
use rokan_collect::tunnel::{LinkState, Peer, PeerStatus, Protocol, PublicKey, Rule, RuleFault, RuleStatus, Side, Transport};
use rustls::ClientConfig;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};
use tokio::net::TcpStream;
use tokio::sync::{Semaphore, mpsc, oneshot, watch};
use tokio::task::JoinHandle;
use tokio::time::{Instant, MissedTickBehavior, interval, sleep, timeout_at};
use tokio_rustls::TlsStream;

use crate::datagram::{Entry, Flow};
use crate::{Limits, Retry, Shared, bound, end, lock, log, now, quic, tcp, within};

const CONNECTED: u8 = 0;
const UNKNOWN: u8 = 1;
const NO_TARGET: u8 = 2;
const FULL: u8 = 3;
const EARLY: usize = 16 << 10;
const BUFFER: usize = 32 << 10;
const ENOUGH: u64 = 64 << 10;
const CHECKS: u32 = 10;

fn micros(rtt: Duration) -> u32 {
    u32::try_from(rtt.as_micros()).unwrap_or(u32::MAX)
}

pub(crate) fn plain(error: &io::Error) -> String {
    error.to_string().replace(char::is_control, " ")
}

pub(crate) struct Stop(watch::Sender<bool>);

impl Stop {
    fn new() -> Self {
        Self(watch::Sender::new(false))
    }

    fn set(&self) {
        self.0.send_replace(true);
    }

    pub async fn wait(&self) {
        let _ = self.0.subscribe().wait_for(|set| *set).await;
    }
}

fn source(rule: &Rule) -> Option<Network> {
    match rule.side {
        Side::Entry { source, .. } => source,
        Side::Exit { .. } => None,
    }
}

fn same(a: &Rule, b: &Rule) -> bool {
    let anyone = |side| match side {
        Side::Entry { port, .. } => Side::Entry { port, source: None },
        exit => exit,
    };
    (a.id, a.protocol, anyone(a.side)) == (b.id, b.protocol, anyone(b.side))
}

pub(crate) struct Live {
    pub rule: Rule,
    source: Mutex<Option<Network>>,
    pub stop: Stop,
    active: AtomicU32,
    refused: AtomicU64,
    received: AtomicU64,
    sent: AtomicU64,
    fault: Mutex<Option<RuleFault>>,
    listener: Mutex<Option<JoinHandle<()>>>,
    pub entry: Mutex<Option<Arc<Entry>>>,
    pub flows: Mutex<HashMap<u32, Arc<Flow>>>,
    refusals: AtomicUsize,
}

impl Live {
    fn new(rule: &Rule) -> Self {
        Self {
            rule: rule.clone(),
            source: Mutex::new(source(rule)),
            stop: Stop::new(),
            active: AtomicU32::new(0),
            refused: AtomicU64::new(0),
            received: AtomicU64::new(0),
            sent: AtomicU64::new(0),
            fault: Mutex::default(),
            listener: Mutex::default(),
            entry: Mutex::default(),
            flows: Mutex::default(),
            refusals: AtomicUsize::new(0),
        }
    }

    pub fn welcomes(&self, visitor: IpAddr) -> bool {
        lock(&self.source).is_none_or(|source| source.contains(visitor))
    }

    pub fn set(&self, fault: Option<RuleFault>) {
        *lock(&self.fault) = fault;
    }

    pub fn fault(&self) -> Option<RuleFault> {
        *lock(&self.fault)
    }

    pub fn received(&self, bytes: usize) {
        self.received.fetch_add(bytes as u64, Ordering::Relaxed);
    }

    pub fn sent(&self, bytes: usize) {
        self.sent.fetch_add(bytes as u64, Ordering::Relaxed);
    }

    /// Notes that a UDP target did not take a packet. `turn` then names the next of its addresses.
    pub fn refused(&self) {
        self.set(Some(RuleFault::Target));
        self.refusals.fetch_add(1, Ordering::Relaxed);
    }

    pub fn turn(&self) -> usize {
        self.refusals.load(Ordering::Relaxed)
    }

    async fn close(&self) {
        self.stop.set();
        let listener = lock(&self.listener).take();
        if let Some(task) = listener {
            end(task).await;
        }
        lock(&self.entry).take();
    }

    fn status(&self) -> RuleStatus {
        RuleStatus {
            id: self.rule.id,
            active: self.active.load(Ordering::Relaxed),
            refused: self.refused.load(Ordering::Relaxed),
            received: self.received.load(Ordering::Relaxed),
            sent: self.sent.load(Ordering::Relaxed),
            fault: self.fault(),
        }
    }
}

pub(crate) struct Place(pub Arc<Live>);

impl Place {
    pub fn take(rule: &Arc<Live>, limits: &Limits) -> Option<Self> {
        let free = |active| (active < limits.connections).then_some(active + 1);
        if rule.active.try_update(Ordering::Relaxed, Ordering::Relaxed, free).is_err() {
            rule.refused.fetch_add(1, Ordering::Relaxed);
            return None;
        }
        Some(Self(rule.clone()))
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        self.0.active.fetch_sub(1, Ordering::Relaxed);
    }
}

struct State {
    link: LinkState,
    down: Option<u64>,
    handshake: Option<u64>,
    rtt: Option<u32>,
}

pub(crate) struct Link {
    pub key: PublicKey,
    pub dial: Option<String>,
    pub transport: Transport,
    pub stop: Stop,
    pub client: OnceLock<Arc<ClientConfig>>,
    pub dials: Semaphore,
    pub address: watch::Sender<Option<SocketAddr>>,
    pub exits: watch::Sender<u32>,
    pub connection: watch::Sender<Option<quinn::Connection>>,
    pub session: watch::Sender<u64>,
    pub spares: Semaphore,
    slow: Semaphore,
    /// Numbers the packets that leave from exits.
    pub packets: AtomicU32,
    pub waiting: tokio::sync::Mutex<mpsc::Receiver<oneshot::Sender<Carrier>>>,
    visitors: mpsc::Sender<oneshot::Sender<Carrier>>,
    rules: Mutex<BTreeMap<u32, Arc<Live>>>,
    state: Mutex<State>,
}

impl Link {
    pub fn new(peer: &Peer, limits: &Limits) -> Self {
        let (visitors, waiting) = mpsc::channel(limits.connections as usize);
        Self {
            key: peer.key.clone(),
            dial: peer.dial.clone(),
            transport: peer.transport,
            stop: Stop::new(),
            client: OnceLock::new(),
            dials: Semaphore::new(limits.dials),
            address: watch::Sender::new(None),
            exits: watch::Sender::new(0),
            connection: watch::Sender::new(None),
            session: watch::Sender::new(0),
            spares: Semaphore::new(2 * limits.spare_most),
            slow: Semaphore::new(limits.slow_most),
            packets: AtomicU32::new(0),
            waiting: tokio::sync::Mutex::new(waiting),
            visitors,
            rules: Mutex::default(),
            state: Mutex::new(State {
                link: LinkState::Connecting,
                down: Some(now()),
                handshake: None,
                rtt: None,
            }),
        }
    }

    #[cfg(test)]
    pub fn slow_places(&self) -> usize {
        self.slow.available_permits()
    }

    pub fn status(&self) -> PeerStatus {
        let state = lock(&self.state);
        let quic = self.connection.borrow().as_ref().map(|connection| micros(connection.rtt()));
        PeerStatus {
            key: self.key.clone(),
            link: state.link,
            down: state.down,
            handshake: state.handshake,
            rtt: quic.or(state.rtt),
            rules: lock(&self.rules).values().map(|rule| rule.status()).collect(),
            traffic: None,
        }
    }

    pub fn up(&self) {
        let mut state = lock(&self.state);
        if state.link != LinkState::Up {
            log(format_args!("peer {}: up", self.key.short()));
        }
        state.link = LinkState::Up;
        state.down = None;
        state.handshake = Some(now());
    }

    pub fn measured(&self, rtt: Duration) {
        lock(&self.state).rtt = Some(micros(rtt));
    }

    pub fn down(&self, error: &io::Error) {
        let refused = error.get_ref().is_some_and(|error| {
            let quic = || error.downcast_ref::<quinn::ConnectionError>().is_some_and(quic::refused);
            error.is::<rustls::Error>() || quic()
        });
        let link = if refused { LinkState::Refused } else { LinkState::Unreachable };
        let mut state = lock(&self.state);
        if state.link != link {
            match error.kind() {
                io::ErrorKind::UnexpectedEof => log(format_args!("peer {}: gone", self.key.short())),
                _ => log(format_args!("peer {}: {}", self.key.short(), plain(error))),
            }
        }
        state.link = link;
        state.down.get_or_insert_with(now);
        state.rtt = None;
    }

    /// Makes a QUIC connection the one that visitors use, in place of an older one.
    pub fn connected(&self, connection: &quinn::Connection) {
        if let Some(old) = self.connection.send_replace(Some(connection.clone())) {
            old.close(0u32.into(), b"replaced");
        }
        self.up();
    }

    pub fn disconnected(&self, connection: &quinn::Connection, error: &io::Error) {
        if self
            .connection
            .send_if_modified(|current| current.take_if(|current| current.stable_id() == connection.stable_id()).is_some())
        {
            self.down(error);
        }
    }

    pub fn rule(&self, id: u32) -> Option<Arc<Live>> {
        lock(&self.rules).get(&id).cloned()
    }

    /// Closes every rule that is not among `rules`, apart from its source.
    pub async fn keep(&self, rules: &[Rule]) {
        let gone: Vec<_> = lock(&self.rules)
            .extract_if(.., |_, live| !rules.iter().any(|rule| same(rule, &live.rule)))
            .collect();
        for (_, live) in gone {
            live.close().await;
        }
    }

    /// Starts every rule of `rules` that does not run yet, and gives the others their source.
    pub fn add(self: &Arc<Self>, shared: &Arc<Shared>, rules: &[Rule]) {
        for rule in rules {
            let mut running = lock(&self.rules);
            if let Some(live) = running.get(&rule.id) {
                *lock(&live.source) = source(rule);
                continue;
            }
            let live = Arc::new(Live::new(rule));
            running.insert(rule.id, live.clone());
            drop(running);
            if let Side::Entry { port, .. } = rule.side {
                let task = match rule.protocol {
                    Protocol::Tcp => listen(shared, self, &live, port),
                    Protocol::Udp => listen_datagrams(shared, self, &live, port),
                };
                *lock(&live.listener) = Some(task);
            }
        }
        let exits = rules
            .iter()
            .filter(|rule| rule.protocol == Protocol::Tcp && matches!(rule.side, Side::Exit { .. }));
        self.exits.send_replace(exits.count() as u32);
    }

    pub async fn close(&self) {
        self.stop.set();
        self.keep(&[]).await;
    }

    /// Where the peer that we dial is now.
    pub async fn addresses(&self) -> io::Result<Vec<SocketAddr>> {
        let (host, port) = self.dial.as_deref().and_then(crate::config::split).ok_or(io::ErrorKind::InvalidInput)?;
        let name = host.to_owned();
        within(Duration::from_secs(10), async { Ok(tokio::net::lookup_host((name, port)).await?.collect()) }).await
    }

    async fn carrier(&self, shared: &Shared) -> io::Result<Carrier> {
        if self.transport == Transport::Quic {
            let mut connection = self.connection.subscribe();
            loop {
                let current = connection.wait_for(Option::is_some).await.map_err(io::Error::other)?.clone();
                let Some(current) = current else { continue };
                match open(&current, tcp::OPEN).await {
                    Ok(carrier) => return Ok(carrier),
                    Err(_) => connection.changed().await.map_err(io::Error::other)?,
                }
            }
        }
        if self.dial.is_none() {
            let (sender, carrier) = oneshot::channel();
            self.visitors.send(sender).await.map_err(io::Error::other)?;
            return carrier.await.map_err(io::Error::other);
        }
        let mut address = self.address.subscribe();
        loop {
            let to = address
                .wait_for(Option::is_some)
                .await
                .map_err(io::Error::other)?
                .ok_or(io::ErrorKind::NotFound)?;
            match tcp::connect(shared, self, to, tcp::OPEN).await {
                Ok(stream) => return Ok(Carrier::tls(stream)),
                Err(_) => sleep(shared.limits.retry).await,
            }
        }
    }
}

pub(crate) async fn dialer(shared: Arc<Shared>, link: Arc<Link>) {
    let mut retry = Retry::new(&shared.limits);
    let dial = async {
        loop {
            let error = match link.transport {
                Transport::Tcp => tcp::session(&shared, &link, &mut retry).await,
                Transport::Quic => quic::session(&shared, &link, &mut retry).await,
            };
            link.down(&error);
            sleep(retry.pause()).await;
        }
    };
    tokio::select! {
        () = link.stop.wait() => {}
        () = dial => {}
    }
}

fn opened<S>(live: &Live, port: u16, first: io::Result<S>) -> io::Result<S> {
    if let Err(error) = &first {
        log(format_args!("rule {} port {port}: {error}", live.rule.id));
        live.set(Some(RuleFault::PortInUse));
    }
    first
}

fn listen_datagrams(shared: &Arc<Shared>, link: &Arc<Link>, live: &Arc<Live>, port: u16) -> JoinHandle<()> {
    let first = opened(live, port, Entry::open(port));
    let (shared, link, live) = (shared.clone(), link.clone(), live.clone());
    tokio::spawn(async move {
        let entry = Arc::new(bound(&shared.limits, first, || Entry::open(port)).await);
        live.set(None);
        *lock(&live.entry) = Some(entry.clone());
        entry.serve(&shared, &link, &live).await;
    })
}

fn listen(shared: &Arc<Shared>, link: &Arc<Link>, live: &Arc<Live>, port: u16) -> JoinHandle<()> {
    let first = opened(live, port, tcp::listener(port));
    let (shared, link, live) = (shared.clone(), link.clone(), live.clone());
    tokio::spawn(async move {
        let listener = bound(&shared.limits, first, || tcp::listener(port)).await;
        live.set(None);
        loop {
            let (socket, from) = tcp::accept(&listener).await;
            if !live.welcomes(from.ip()) {
                let _ = socket.set_zero_linger();
                continue;
            }
            match Place::take(&live, &shared.limits) {
                Some(place) if tcp::tune(&socket).is_ok() => {
                    tokio::spawn(visitor(shared.clone(), link.clone(), Local { socket, place, done: false }));
                }
                _ => {
                    let _ = socket.set_zero_linger();
                }
            }
        }
    })
}

async fn visitor(shared: Arc<Shared>, link: Arc<Link>, mut local: Local) {
    let live = local.place.0.clone();
    tokio::select! {
        () = live.stop.wait() => {}
        _ = carry(&shared, &link, &live, &mut local) => {}
    }
}

async fn carry(shared: &Shared, link: &Link, live: &Live, local: &mut Local) -> io::Result<()> {
    let limits = &shared.limits;
    let deadline = Instant::now() + limits.wait;
    let mut early = Vec::new();
    while Instant::now() < deadline {
        let mut carrier = timeout_at(deadline, link.carrier(shared)).await??;
        match within(limits.answer, greet(&mut carrier, live.rule.id, local, &mut early)).await? {
            None => continue,
            Some(CONNECTED) => {
                live.set(None);
                return copy(limits, link, local, &mut carrier).await;
            }
            Some(UNKNOWN) => live.set(Some(RuleFault::Unknown)),
            Some(NO_TARGET) => live.set(Some(RuleFault::Target)),
            Some(FULL) => drop(live.refused.fetch_add(1, Ordering::Relaxed)),
            Some(_) => {}
        }
        return Err(io::ErrorKind::ConnectionRefused.into());
    }
    Err(io::ErrorKind::TimedOut.into())
}

async fn greet(carrier: &mut Carrier, id: u32, local: &mut Local, early: &mut Vec<u8>) -> io::Result<Option<u8>> {
    let mut open = carrier.say(&[&id.to_be_bytes(), early.as_slice()].concat()).await.is_ok();
    let mut answer = [0];
    let mut chunk = [0; 4 << 10];
    loop {
        let room = chunk.len().min(EARLY - early.len());
        tokio::select! {
            read = carrier.read(&mut answer) => return Ok((read? == 1).then_some(answer[0])),
            read = local.read(&mut chunk[..room]), if open && room > 0 => {
                let said = &chunk[..read?];
                early.extend_from_slice(said);
                open = !said.is_empty() && carrier.say(said).await.is_ok();
            }
        }
    }
}

async fn open(connection: &quinn::Connection, kind: u8) -> io::Result<Carrier> {
    let (send, recv) = connection.open_bi().await?;
    let mut carrier = Carrier::quic(connection, send, recv);
    carrier.write_u8(kind).await?;
    Ok(carrier)
}

pub(crate) async fn answer(limits: &Limits, link: &Link, id: u32, carrier: Carrier) {
    let known = link
        .rule(id)
        .is_some_and(|live| live.rule.protocol == Protocol::Udp && matches!(live.rule.side, Side::Exit { .. }));
    decline(limits, carrier, if known { CONNECTED } else { UNKNOWN }).await;
}

pub(crate) async fn ask(limit: Duration, connection: quinn::Connection, live: Arc<Live>) -> io::Result<()> {
    let mut answer = [0];
    within(limit, async {
        let mut carrier = open(&connection, quic::ASK).await?;
        carrier.say(&live.rule.id.to_be_bytes()).await?;
        carrier.read_exact(&mut answer).await
    })
    .await?;
    live.set((answer[0] == UNKNOWN).then_some(RuleFault::Unknown));
    Ok(())
}

pub(crate) async fn exit(limits: &Limits, link: &Link, id: u32, mut carrier: Carrier) {
    let live = link.rule(id).filter(|live| live.rule.protocol == Protocol::Tcp);
    let Some((live, Side::Exit { address, port })) = live.map(|live| (live.clone(), live.rule.side)) else {
        return decline(limits, carrier, UNKNOWN).await;
    };
    let Some(place) = Place::take(&live, limits) else {
        return decline(limits, carrier, FULL).await;
    };
    let serve = async {
        let Ok(socket) = target(limits, address, port).await else {
            live.set(Some(RuleFault::Target));
            drop(place);
            return decline(limits, carrier, NO_TARGET).await;
        };
        live.set(None);
        let mut local = Local { socket, place, done: false };
        if carrier.say(&[CONNECTED]).await.is_ok() {
            let _ = copy(limits, link, &mut local, &mut carrier).await;
        }
    };
    tokio::select! {
        () = live.stop.wait() => {}
        () = serve => {}
    }
}

pub(crate) fn targets(address: Option<IpAddr>) -> Vec<IpAddr> {
    address.map_or_else(|| vec![Ipv4Addr::LOCALHOST.into(), Ipv6Addr::LOCALHOST.into()], |address| vec![address])
}

async fn target(limits: &Limits, address: Option<IpAddr>, port: u16) -> io::Result<TcpStream> {
    let mut result = Err(io::ErrorKind::NotFound.into());
    for address in targets(address) {
        result = within(limits.target, TcpStream::connect((address, port))).await;
        if result.is_ok() {
            break;
        }
    }
    result.and_then(|socket| tcp::tune(&socket).map(|()| socket))
}

async fn decline(limits: &Limits, mut carrier: Carrier, answer: u8) {
    if carrier.say(&[answer]).await.is_ok() && carrier.shutdown().await.is_ok() {
        tcp::drain(&mut carrier, limits.first).await;
        carrier.done();
    }
}

struct Course {
    buffer: Vec<u8>,
    from: usize,
    to: usize,
    passed: u64,
    unflushed: bool,
    ended: bool,
    closed: bool,
}

impl Course {
    fn new() -> Self {
        Self {
            buffer: vec![0; BUFFER],
            from: 0,
            to: 0,
            passed: 0,
            unflushed: false,
            ended: false,
            closed: false,
        }
    }

    fn waiting(&self) -> bool {
        self.from < self.to
    }

    fn poll(&mut self, cx: &mut Context<'_>, reader: &mut (impl AsyncRead + Unpin), writer: &mut (impl AsyncWrite + Unpin)) -> Poll<io::Result<()>> {
        while !self.closed {
            if self.waiting() {
                let written = ready!(Pin::new(&mut *writer).poll_write(cx, &self.buffer[self.from..self.to]))?;
                if written == 0 {
                    return Poll::Ready(Err(io::ErrorKind::WriteZero.into()));
                }
                self.from += written;
                self.passed += written as u64;
                self.unflushed = true;
            } else if self.ended {
                ready!(Pin::new(&mut *writer).poll_shutdown(cx))?;
                self.closed = true;
            } else {
                let mut read = ReadBuf::new(&mut self.buffer);
                match Pin::new(&mut *reader).poll_read(cx, &mut read) {
                    Poll::Ready(result) => {
                        result?;
                        (self.from, self.to) = (0, read.filled().len());
                        self.ended = self.to == 0;
                    }
                    Poll::Pending => {
                        if self.unflushed {
                            ready!(Pin::new(&mut *writer).poll_flush(cx))?;
                            self.unflushed = false;
                        }
                        return Poll::Pending;
                    }
                }
            }
        }
        Poll::Ready(Ok(()))
    }
}

async fn copy(limits: &Limits, link: &Link, local: &mut Local, carrier: &mut Carrier) -> io::Result<()> {
    let (mut out, mut back) = (Course::new(), Course::new());
    let mut check = interval(limits.slow / CHECKS);
    check.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let (mut calm, mut checks, mut mark, mut last, mut slow) = (true, 0, 0, 0, None);
    poll_fn(|cx| {
        let sent = out.poll(cx, local, carrier)?.is_ready();
        let received = back.poll(cx, carrier, local)?.is_ready();
        if sent && received {
            return Poll::Ready(Ok::<_, io::Error>(()));
        }
        if !back.waiting() {
            calm = true;
            slow = None;
        }
        while (back.waiting() || received) && check.poll_tick(cx).is_ready() {
            let stuck = !calm && back.passed == last;
            if (received || stuck) && carrier.broken() {
                return Poll::Ready(Err(io::ErrorKind::ConnectionAborted.into()));
            }
            last = back.passed;
            checks += 1;
            if calm || checks == CHECKS {
                if !calm && back.passed - mark < ENOUGH {
                    if slow.is_none() && matches!(carrier, Carrier::Quic(_)) {
                        slow = Some(link.slow.try_acquire().map_err(io::Error::other)?);
                    }
                } else {
                    slow = None;
                }
                (calm, checks, mark) = (false, 0, back.passed);
            }
        }
        Poll::Pending
    })
    .await?;
    local.done = true;
    carrier.done();
    Ok(())
}

struct Local {
    socket: TcpStream,
    place: Place,
    done: bool,
}

impl Drop for Local {
    fn drop(&mut self) {
        if !self.done {
            let _ = self.socket.set_zero_linger();
        }
    }
}

impl AsyncRead for Local {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buffer: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        let before = buffer.filled().len();
        ready!(Pin::new(&mut self.socket).poll_read(cx, buffer))?;
        self.place.0.sent(buffer.filled().len() - before);
        Poll::Ready(Ok(()))
    }
}

impl AsyncWrite for Local {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, bytes: &[u8]) -> Poll<io::Result<usize>> {
        let written = ready!(Pin::new(&mut self.socket).poll_write(cx, bytes))?;
        self.place.0.received(written);
        Poll::Ready(Ok(written))
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.socket).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.socket).poll_shutdown(cx)
    }
}

pub(crate) enum Carrier {
    Tls(Box<TlsStream<TcpStream>>),
    Quic(Stream),
}

pub(crate) struct Stream {
    connection: quinn::Connection,
    send: SendStream,
    recv: RecvStream,
    done: bool,
}

impl Drop for Stream {
    fn drop(&mut self) {
        if !self.done {
            let _ = self.send.reset(1u32.into());
        }
    }
}

impl Carrier {
    pub fn tls(stream: TlsStream<TcpStream>) -> Self {
        Self::Tls(Box::new(stream))
    }

    pub fn quic(connection: &quinn::Connection, send: SendStream, recv: RecvStream) -> Self {
        Self::Quic(Stream {
            connection: connection.clone(),
            send,
            recv,
            done: false,
        })
    }

    fn broken(&self) -> bool {
        match self {
            Self::Tls(stream) => !matches!(stream.get_ref().0.take_error(), Ok(None)),
            Self::Quic(stream) => {
                let stopped = pin!(stream.send.stopped()).poll(&mut Context::from_waker(Waker::noop()));
                stream.connection.close_reason().is_some() || matches!(stopped, Poll::Ready(Ok(Some(_)) | Err(_)))
            }
        }
    }

    fn done(&mut self) {
        if let Self::Quic(stream) = self {
            stream.done = true;
        }
    }

    async fn say(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.write_all(bytes).await?;
        self.flush().await
    }
}

impl AsyncRead for Carrier {
    fn poll_read(self: Pin<&mut Self>, cx: &mut Context<'_>, buffer: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Tls(stream) => Pin::new(stream).poll_read(cx, buffer),
            Self::Quic(stream) => AsyncRead::poll_read(Pin::new(&mut stream.recv), cx, buffer),
        }
    }
}

impl Carrier {
    fn writer(self: Pin<&mut Self>) -> Pin<&mut (dyn AsyncWrite + Send + Unpin)> {
        match self.get_mut() {
            Self::Tls(stream) => Pin::new(stream),
            Self::Quic(stream) => Pin::new(&mut stream.send),
        }
    }
}

impl AsyncWrite for Carrier {
    fn poll_write(self: Pin<&mut Self>, cx: &mut Context<'_>, bytes: &[u8]) -> Poll<io::Result<usize>> {
        self.writer().poll_write(cx, bytes)
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.writer().poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.writer().poll_shutdown(cx)
    }
}
