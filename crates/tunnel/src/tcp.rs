//! A link over TLS on TCP. Every forwarded connection has a TLS connection of its own, so none waits for another. The
//! side that dials says with its first byte what a connection is for:
//!
//! `CONTROL` stays open and carries a `PING` every 20 s in each direction, answered at once with a `PONG`. It is the
//! state of the link. A newer one takes the place of an older one.
//! `OPEN` carries one visitor: the number of the rule, then the visitor's data (rules.rs).
//! `SPARE` (standby in the design) waits on the accepting side for a visitor there, which then sends the same frame in
//! the other direction. Spares belong to the control connection they were opened under and end with it, so that none
//! survives an address change unnoticed. The dialing side lets a spare go with a clean end of its data; a visitor that
//! was given it at that moment sees the end instead of an answer and takes another one. A spare looks at its own end
//! before it looks for a visitor, so a visitor never gets one that is known to be dead.
//!
//! A connection counts as unauthenticated until its first frame is complete: our own dialer sends that frame with the
//! last flight of the handshake, so an honest peer never waits, and a known peer cannot pile up silent connections.
//! After a failed handshake we close only our half and read on for a moment, because a reset would overtake the alert
//! that tells the other side why.
//!
//! No connection has a TCP user timeout: Linux also counts the time in which the other side takes nothing, so a paused
//! download would be cut. A path that dies shows on the control connection. A visitor's connection with data on its way
//! ends when Linux gives up, as it would without a tunnel, and a silent one by its keepalive.
//!
//! The address a control connection was established with is the one visitors use, which spares them the name lookup and
//! addresses that do not answer.
//!
//! An accept that fails because the host has run out of something would fail again at once, so it pauses instead of
//! turning into a busy loop. Any other error of an accept is that of one connection.
//!
//! UDP sockets ask for large buffers to have room for bursts; Linux gives what its limits allow.

use std::io;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use rokan_collect::tunnel::{PublicKey, Transport};
use rustls::pki_types::ServerName;
use socket2::{Domain, SockRef, Socket, TcpKeepalive, Type};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio::task::{JoinHandle, JoinSet};
use tokio::time::{Instant, MissedTickBehavior, interval, sleep, sleep_until};
use tokio_rustls::{TlsConnector, TlsStream};

use crate::identity::spoken;
use crate::rules::{self, Carrier, Link};
use crate::{Limits, Pass, Retry, Shared, bound, log, within};

const CONTROL: u8 = 0;
pub(crate) const OPEN: u8 = 1;
const SPARE: u8 = 2;
const PING: u8 = 0;
const PONG: u8 = 1;
const BACKLOG: i32 = 1024;
const DATAGRAMS: usize = 1 << 20;

fn wildcard(kind: Type, port: u16) -> io::Result<Socket> {
    let open = |domain, address: SocketAddr| -> io::Result<Socket> {
        let socket = Socket::new(domain, kind, None)?;
        if domain == Domain::IPV6 {
            socket.set_only_v6(false)?;
        }
        if kind == Type::STREAM {
            socket.set_reuse_address(true)?;
        }
        socket.set_nonblocking(true)?;
        socket.bind(&address.into())?;
        Ok(socket)
    };
    match open(Domain::IPV6, (Ipv6Addr::UNSPECIFIED, port).into()) {
        Err(error) if matches!(error.raw_os_error(), Some(libc::EAFNOSUPPORT | libc::EADDRNOTAVAIL)) => {
            open(Domain::IPV4, (Ipv4Addr::UNSPECIFIED, port).into())
        }
        result => result,
    }
}

pub(crate) fn listener(port: u16) -> io::Result<TcpListener> {
    let socket = wildcard(Type::STREAM, port)?;
    socket.listen(BACKLOG)?;
    TcpListener::from_std(socket.into())
}

pub(crate) fn widen(socket: &Socket) -> io::Result<()> {
    socket.set_recv_buffer_size(DATAGRAMS)?;
    socket.set_send_buffer_size(DATAGRAMS)
}

pub(crate) fn datagrams(port: u16) -> io::Result<std::net::UdpSocket> {
    let socket = wildcard(Type::DGRAM, port)?;
    widen(&socket)?;
    Ok(socket.into())
}

/// A random port of the tunnel's range that is free for TCP and UDP.
pub fn free_port() -> io::Result<u16> {
    let free = |port: u16| wildcard(Type::STREAM, port).and_then(|socket| socket.listen(1)).is_ok() && wildcard(Type::DGRAM, port).is_ok();
    (0..100)
        .map(|_| 20000 + (crate::random() % 40000) as u16)
        .find(|port| free(*port))
        .ok_or_else(|| io::Error::other("no free port"))
}

/// Whether another program has this UDP port.
pub fn taken(port: u16) -> bool {
    wildcard(Type::DGRAM, port).is_err_and(|error| error.kind() == io::ErrorKind::AddrInUse)
}

pub(crate) fn tune(socket: &TcpStream) -> io::Result<()> {
    let socket = SockRef::from(socket);
    socket.set_tcp_nodelay(true)?;
    let keepalive = TcpKeepalive::new().with_time(Duration::from_secs(60));
    socket.set_tcp_keepalive(&keepalive.with_interval(Duration::from_secs(15)).with_retries(4))
}

pub(crate) fn listen(shared: &Arc<Shared>, port: u16) -> JoinHandle<()> {
    let first = listener(port);
    shared.listening(Transport::Tcp, port, first.as_ref().err());
    let shared = shared.clone();
    tokio::spawn(async move {
        let listener = bound(&shared.limits, first, || listener(port)).await;
        shared.listening(Transport::Tcp, port, None);
        loop {
            let (socket, from) = accept(&listener).await;
            match shared.gate.enter(from.ip(), &shared.limits) {
                Some(pass) => drop(tokio::spawn(admitted(shared.clone(), socket, pass))),
                None => shared.turned_away(),
            }
        }
    })
}

pub(crate) fn exhausted(error: &io::Error) -> bool {
    matches!(error.raw_os_error(), Some(libc::EMFILE | libc::ENFILE | libc::ENOBUFS | libc::ENOMEM))
}

pub(crate) async fn accept(listener: &TcpListener) -> (TcpStream, SocketAddr) {
    let mut noted = false;
    loop {
        match listener.accept().await {
            Ok(accepted) => return accepted,
            Err(error) if exhausted(&error) => {
                if !noted {
                    log(format_args!("accept: {error}"));
                }
                noted = true;
                sleep(Duration::from_secs(1)).await;
            }
            Err(_) => {}
        }
    }
}

async fn admitted(shared: Arc<Shared>, socket: TcpStream, pass: Pass) -> io::Result<()> {
    let limits = &shared.limits;
    tune(&socket)?;
    let accepted = within(limits.handshake, async { Ok(shared.acceptor.accept(socket).into_fallible().await) }).await?;
    let mut stream = match accepted {
        Ok(stream) => stream,
        Err((error, mut socket)) => {
            socket.shutdown().await?;
            drain(&mut socket, Duration::from_secs(1)).await;
            return Err(error);
        }
    };
    spoken(stream.get_ref().1.alpn_protocol())?;
    let key = stream.get_ref().1.peer_certificates().and_then(|keys| PublicKey::from_spki(keys.first()?));
    let Some(link) = key.and_then(|key| shared.accepted(&key, Transport::Tcp)) else {
        return Ok(());
    };
    let (kind, id) = within(limits.first, async {
        let kind = stream.read_u8().await?;
        Ok((kind, if kind == OPEN { stream.read_u32().await? } else { 0 }))
    })
    .await?;
    shared.gate.knows(&link.key, pass);
    let stream = TlsStream::from(stream);
    tokio::select! {
        () = link.stop.wait() => {}
        () = async {
            match kind {
                CONTROL => held(limits, &link, stream).await,
                OPEN => rules::exit(limits, &link, id, Carrier::tls(stream)).await,
                SPARE => spare(&link, Carrier::tls(stream)).await,
                _ => {}
            }
        } => {}
    }
    Ok(())
}

pub(crate) async fn drain(stream: &mut (impl AsyncRead + Unpin), limit: Duration) {
    let _ = within(limit, tokio::io::copy(stream, &mut tokio::io::sink())).await;
}

async fn held(limits: &Limits, link: &Link, stream: TlsStream<TcpStream>) {
    let mut number = 0;
    link.session.send_modify(|session| {
        *session += 1;
        number = *session;
    });
    link.up();
    let mut session = link.session.subscribe();
    let error = tokio::select! {
        _ = session.wait_for(|session| *session != number) => return,
        error = control(limits, stream, |rtt| link.measured(rtt)) => error,
    };
    if link.session.send_if_modified(|session| {
        let current = *session == number;
        *session += u64::from(current);
        current
    }) {
        link.down(&error);
    }
}

pub(crate) async fn control(limits: &Limits, stream: impl AsyncRead + AsyncWrite, mut heard: impl FnMut(Duration)) -> io::Error {
    let (mut reader, mut writer) = tokio::io::split(stream);
    let mut tick = interval(limits.ping);
    tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut last = Instant::now();
    let mut asked = None;
    let mut byte = [0];
    loop {
        let write = tokio::select! {
            _ = tick.tick() => {
                asked.get_or_insert_with(Instant::now);
                PING
            }
            read = reader.read(&mut byte) => {
                match read {
                    Ok(0) => return io::ErrorKind::UnexpectedEof.into(),
                    Ok(_) => last = Instant::now(),
                    Err(error) => return error,
                }
                match byte[0] {
                    PING => PONG,
                    PONG => {
                        if let Some(asked) = asked.take() {
                            heard(last - asked);
                        }
                        continue;
                    }
                    _ => return io::ErrorKind::InvalidData.into(),
                }
            }
            () = sleep_until(last + limits.silence) => return io::ErrorKind::TimedOut.into(),
        };
        let written = within(limits.silence, async {
            writer.write_all(&[write]).await?;
            writer.flush().await
        });
        if let Err(error) = written.await {
            return error;
        }
    }
}

async fn spare(link: &Link, mut carrier: Carrier) {
    let Ok(place) = link.spares.try_acquire() else { return };
    let mut session = link.session.subscribe();
    let number = *session.borrow_and_update();
    loop {
        let taker = tokio::select! {
            biased;
            _ = session.wait_for(|session| *session != number) => return,
            _ = carrier.read_u8() => return,
            taker = async { link.waiting.lock().await.recv().await } => taker,
        };
        let Some(taker) = taker else { return };
        match taker.send(carrier) {
            Ok(()) => return drop(place),
            Err(back) => carrier = back,
        }
    }
}

pub(crate) async fn connect(shared: &Shared, link: &Link, address: SocketAddr, kind: u8) -> io::Result<TlsStream<TcpStream>> {
    let _permit = link.dials.acquire().await.map_err(io::Error::other)?;
    within(shared.limits.handshake, async {
        let socket = TcpStream::connect(address).await?;
        tune(&socket)?;
        let config = link.client.get_or_init(|| Arc::new(shared.identity.client(&link.key)));
        let name = ServerName::from(address.ip());
        let mut stream = TlsConnector::from(config.clone()).connect(name, socket).await?;
        spoken(stream.get_ref().1.alpn_protocol())?;
        stream.write_u8(kind).await?;
        stream.flush().await?;
        Ok(stream.into())
    })
    .await
}

pub(crate) async fn session(shared: &Arc<Shared>, link: &Arc<Link>, retry: &mut Retry) -> io::Error {
    let addresses = match link.addresses().await {
        Ok(addresses) => addresses,
        Err(error) => return error,
    };
    let mut result = Err(io::ErrorKind::NotFound.into());
    for address in addresses {
        result = connect(shared, link, address, CONTROL).await.map(|stream| (stream, address));
        if result.is_ok() {
            break;
        }
    }
    let (stream, address) = match result {
        Ok(connected) => connected,
        Err(error) => return error,
    };
    let (up, mut ready) = tokio::sync::watch::channel(false);
    let mut exits = link.exits.subscribe();
    let heard = |rtt| {
        if !up.send_replace(true) {
            link.up();
            link.address.send_replace(Some(address));
            retry.reset();
        }
        link.measured(rtt);
    };
    tokio::select! {
        error = control(&shared.limits, stream, heard) => error,
        error = async {
            let _ = ready.wait_for(|up| *up).await;
            loop {
                let _ = exits.wait_for(|exits| *exits > 0).await;
                tokio::select! {
                    () = keep_spares(shared, link, address) => {}
                    _ = exits.wait_for(|exits| *exits == 0) => {}
                }
            }
        } => error,
    }
}

struct Spares {
    shared: Arc<Shared>,
    link: Arc<Link>,
    address: SocketAddr,
    idle: AtomicUsize,
    more: mpsc::UnboundedSender<()>,
}

async fn keep_spares(shared: &Arc<Shared>, link: &Arc<Link>, address: SocketAddr) {
    let (more, mut wanted) = mpsc::unbounded_channel();
    let spares = Arc::new(Spares {
        shared: shared.clone(),
        link: link.clone(),
        address,
        idle: AtomicUsize::new(shared.limits.spare),
        more,
    });
    let mut slots = JoinSet::new();
    for _ in 0..shared.limits.spare {
        slots.spawn(spares.clone().slot());
    }
    loop {
        tokio::select! {
            Some(()) = wanted.recv() => drop(slots.spawn(spares.clone().slot())),
            Some(_) = slots.join_next() => {}
        }
    }
}

impl Spares {
    async fn slot(self: Arc<Self>) {
        let limits = &self.shared.limits;
        let mut retry = Retry::new(limits);
        loop {
            if let Ok(mut stream) = connect(&self.shared, &self.link, self.address, SPARE).await {
                let mut first = [0];
                let read = loop {
                    match tokio::time::timeout(limits.spare_life, stream.read(&mut first)).await {
                        Ok(read) => break read,
                        Err(_) if self.surplus() => {
                            let _ = stream.shutdown().await;
                            return drain(&mut stream, limits.first).await;
                        }
                        Err(_) => {}
                    }
                };
                if matches!(read, Ok(1)) {
                    retry.reset();
                    let used = self.clone();
                    tokio::spawn(async move { used.serve(first[0], stream).await });
                    let most = limits.spare_most;
                    if self
                        .idle
                        .try_update(Ordering::Relaxed, Ordering::Relaxed, |idle| (idle < most).then_some(idle + 1))
                        .is_ok()
                    {
                        let _ = self.more.send(());
                    }
                    continue;
                }
            }
            sleep(retry.pause()).await;
            if self.surplus() {
                return;
            }
        }
    }

    fn surplus(&self) -> bool {
        let least = self.shared.limits.spare;
        self.idle
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |idle| (idle > least).then(|| idle - 1))
            .is_ok()
    }

    async fn serve(&self, first: u8, mut stream: TlsStream<TcpStream>) -> io::Result<()> {
        let limits = &self.shared.limits;
        let mut rest = [0; 3];
        within(limits.first, stream.read_exact(&mut rest)).await?;
        rules::exit(limits, &self.link, u32::from_be_bytes([first, rest[0], rest[1], rest[2]]), Carrier::tls(stream)).await;
        Ok(())
    }
}
