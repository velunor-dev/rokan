//! Local, dynamic and remote SSH forwards across reconnects.
//!
//! Bind locally before dialing. Only the runner owns the remote registration and
//! its queue so early arrivals wait and detach withdraws it independently of children.
//! Admission requires ConnectionManager::current and the same attachment generation.
//! Ignore stale notices. Detach leaves admitted bridges running. Ordinary vault locks
//! allow clients on an existing attachment, an interrupted root change does not.
//! After reconnect exhaustion the local listener keeps refusing clients until stopped.
//!
//! Preserve half-closes and drain queued replies on SSH close. Linger after FIN, even
//! on a SOCKS refusal: closing with unread data can reset TCP and lose the reply.
//! Stop joins children but cannot cancel blocking trust reads, await all background
//! cancellations or bound the transport's wait for a late channel confirmation.
//! shortcut: every new connection re-checks trust, reading the vault and the `known_hosts` files;
//! when that becomes a bottleneck on forwards with very frequent connections, give the trust store a
//! revision and read again only when it changed.
//! shortcut: the lingering close waits at most `LINGER` for a client that keeps sending; one that
//! reads the end of the reply more slowly than that while still sending can still lose it to the
//! reset, so make the deadline longer or per-forward if real clients show that.
//! `stop_during_a_target_connect_leaves_no_connection` needs a target that never answers: on macOS
//! 127.0.0.2, which `lo0` does not have (a full listen backlog is reset there), on Linux a full
//! listen backlog, since all of 127/8 is local there. That test pauses briefly so the target connect
//! is under way when it stops the forward; its verdict does not rest on the pause.
//! shortcut: Windows has no such target yet; add one when these tests run there.

use std::future::pending;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::pin::Pin;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use rokan_ssh::channel::{ChannelError, ChannelOwner, CloseReason, Hold};
use rokan_ssh::forward::{Forwarded, RemoteForward};
use rokan_ssh::stream::StreamTarget;
use rokan_ssh::transport::Disconnect;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Notify, mpsc, watch};
use tokio::task::{JoinHandle, JoinSet};
use uuid::Uuid;

use super::manager::{AbortOnDrop, Attached, Entry, Key};
use super::reconnect::{self, Link, Round};
use super::socks::{self, Reply};
use super::{ConnectionManager, ManagerError, Mode, SessionEvent};
use crate::connections::{ConnectionError, ConnectionField};
use crate::forwards::{Forward, ForwardDraft, ForwardKind, validate};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ForwardStats {
    pub open: u32,
    pub total: u64,
    pub sent: u64,
    pub received: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForwardChannel {
    pub client: String,
    pub opened: SystemTime,
    pub sent: u64,
    pub received: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ForwardError {
    PortInUse,
    PermissionDenied,
    Bind(io::ErrorKind),
}

pub struct RunningForward {
    port: u16,
    counters: Arc<Counters>,
    stop: Arc<Notify>,
    task: JoinHandle<()>,
}

#[derive(Default)]
struct Counters {
    open: AtomicU32,
    total: AtomicU64,
    sent: AtomicU64,
    received: AtomicU64,
    channels: Mutex<Vec<Arc<Channel>>>,
}

struct Channel {
    client: String,
    opened: SystemTime,
    sent: AtomicU64,
    received: AtomicU64,
}

struct Runner {
    manager: Arc<ConnectionManager>,
    id: Uuid,
    draft: ForwardDraft,
    control: watch::Sender<()>,
    events: Box<dyn Fn(SessionEvent) + Send + Sync>,
    counters: Arc<Counters>,
    generation: AtomicU64,
}

enum Held {
    Local {
        _hold: Hold,
    },
    Remote {
        forward: RemoteForward,
        arrivals: mpsc::UnboundedReceiver<Forwarded>,
    },
}

struct Admission {
    entry: Arc<Entry>,
    key: Key,
    generation: u64,
}

struct Open<'a> {
    counters: &'a Counters,
    channel: Arc<Channel>,
}

type Attachment = Attached<Held>;
type Reconnecting = Pin<Box<dyn Future<Output = Attachment> + Send>>;

const ACCEPT_PAUSE: Duration = Duration::from_millis(100);
const LINGER: Duration = Duration::from_secs(2);

enum Failed {
    Read,
    Write,
}

impl RunningForward {
    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn stats(&self) -> ForwardStats {
        let counters = &self.counters;
        ForwardStats {
            open: counters.open.load(Ordering::Relaxed),
            total: counters.total.load(Ordering::Relaxed),
            sent: counters.sent.load(Ordering::Relaxed),
            received: counters.received.load(Ordering::Relaxed),
        }
    }

    pub fn channels(&self) -> Vec<ForwardChannel> {
        let channels = self.counters.channels.lock().unwrap_or_else(PoisonError::into_inner);
        channels
            .iter()
            .map(|channel| ForwardChannel {
                client: channel.client.clone(),
                opened: channel.opened,
                sent: channel.sent.load(Ordering::Relaxed),
                received: channel.received.load(Ordering::Relaxed),
            })
            .collect()
    }

    pub async fn stop(mut self) {
        self.stop.notify_one();
        if let Err(error) = (&mut self.task).await
            && error.is_panic()
        {
            std::panic::resume_unwind(error.into_panic());
        }
    }
}

impl Drop for RunningForward {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Link for Runner {
    type Live = Attachment;

    fn connection(&self) -> Uuid {
        self.draft.connection
    }

    fn manager(&self) -> &Arc<ConnectionManager> {
        &self.manager
    }

    fn control(&self) -> &watch::Sender<()> {
        &self.control
    }

    fn emit(&self, event: SessionEvent) {
        (self.events)(event);
    }

    async fn open(self: &Arc<Self>, mode: Mode) -> Result<Attachment, ManagerError> {
        attach(&self.manager, self.id, &self.draft, mode).await
    }
}

impl<'a> Open<'a> {
    fn new(counters: &'a Counters, host: &str, port: u32) -> Open<'a> {
        let client = if host.contains(':') {
            format!("[{host}]:{port}")
        } else {
            format!("{host}:{port}")
        };
        let channel = Arc::new(Channel {
            client,
            opened: SystemTime::now(),
            sent: AtomicU64::new(0),
            received: AtomicU64::new(0),
        });
        counters.open.fetch_add(1, Ordering::Relaxed);
        counters.channels.lock().unwrap_or_else(PoisonError::into_inner).push(channel.clone());
        Open { counters, channel }
    }
}

impl Drop for Open<'_> {
    fn drop(&mut self) {
        let mut channels = self.counters.channels.lock().unwrap_or_else(PoisonError::into_inner);
        channels.retain(|channel| !Arc::ptr_eq(channel, &self.channel));
        self.counters.open.fetch_sub(1, Ordering::Relaxed);
    }
}

impl ConnectionManager {
    pub async fn start_forward(
        self: &Arc<Self>,
        forward: &Forward,
        mode: Mode,
        events: Box<dyn Fn(SessionEvent) + Send + Sync>,
    ) -> Result<RunningForward, ManagerError> {
        let starting = self.runtime.spawn(begin(self.clone(), forward.clone(), mode));
        let _abort = AbortOnDrop(starting.abort_handle());
        let (draft, listener, attached) = match starting.await {
            Ok(started) => started?,
            Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
            Err(_) => return Err(ManagerError::Channel(ChannelError::TransportLost)),
        };
        let port = match &attached.held {
            Held::Local { .. } => draft.port,
            Held::Remote { forward, .. } => forward.port(),
        };
        log::info!(target: "forward", "listening rule={} conn={} kind={:?} port={port}", forward.id, draft.connection, draft.kind);
        let runner = Arc::new(Runner {
            manager: self.clone(),
            id: forward.id,
            draft,
            control: watch::Sender::new(()),
            events,
            counters: Arc::default(),
            generation: AtomicU64::new(0),
        });
        let stop = Arc::new(Notify::new());
        let task = self.runtime.spawn(run(runner.clone(), listener, attached, stop.clone()));
        Ok(RunningForward {
            port,
            counters: runner.counters.clone(),
            stop,
            task,
        })
    }
}

async fn begin(manager: Arc<ConnectionManager>, forward: Forward, mode: Mode) -> Result<(ForwardDraft, Option<TcpListener>, Attachment), ManagerError> {
    let draft = validate(forward.draft)?;
    manager.ensure_unlocked()?;
    let listener = match draft.kind {
        ForwardKind::Local | ForwardKind::Dynamic => {
            let ip: IpAddr = draft.bind.parse().map_err(|_| ConnectionError::Invalid(ConnectionField::Bind))?;
            Some(TcpListener::bind((ip, draft.port)).await.map_err(|error| {
                log::error!(target: "forward", "bind failed rule={} conn={} port={} reason={:?}", forward.id, draft.connection, draft.port, error.kind());
                bind_error(error)
            })?)
        }
        ForwardKind::Remote => None,
    };
    let attached = attach(&manager, forward.id, &draft, mode).await?;
    Ok((draft, listener, attached))
}

async fn attach(manager: &ConnectionManager, id: Uuid, draft: &ForwardDraft, mode: Mode) -> Result<Attachment, ManagerError> {
    let owner = ChannelOwner::Forward(id);
    if draft.kind != ForwardKind::Remote {
        let hold = move |entry: Arc<Entry>| async move {
            Ok(Held::Local {
                _hold: entry.transport.hold(owner)?,
            })
        };
        return manager.attach(draft.connection, None, mode, hold).await;
    }
    let (bind, port) = (draft.bind.clone(), draft.port);
    let (deliver, arrivals) = mpsc::unbounded_channel();
    let accept = Box::new(move |forwarded| {
        let _ = deliver.send(forwarded);
    });
    let register = move |entry: Arc<Entry>| async move {
        let forward = entry.transport.forward_remote(owner, &bind, port, accept).await.inspect_err(|e| {
            log::error!(target: "forward", "remote listen failed rule={id} conn={} port={port} reason={e}", entry.connection);
        })?;
        Ok(Held::Remote { forward, arrivals })
    };
    manager.attach(draft.connection, None, mode, register).await
}

fn bind_error(error: io::Error) -> ManagerError {
    ManagerError::Forward(match error.kind() {
        io::ErrorKind::AddrInUse => ForwardError::PortInUse,
        io::ErrorKind::PermissionDenied => ForwardError::PermissionDenied,
        kind => ForwardError::Bind(kind),
    })
}

async fn run(runner: Arc<Runner>, listener: Option<TcpListener>, attached: Attachment, stop: Arc<Notify>) {
    let (notices, mut stale) = mpsc::unbounded_channel();
    let mut children = JoinSet::new();
    let mut attached = Some(attached);
    let mut reconnecting: Option<Reconnecting> = None;
    loop {
        tokio::select! {
            () = stop.notified() => break,
            accepted = accept(listener.as_ref()) => match accepted {
                Ok((socket, peer)) => {
                    let _ = socket.set_nodelay(true);
                    runner.counters.total.fetch_add(1, Ordering::Relaxed);
                    if let Some(attached) = &attached {
                        children.spawn(serve(runner.clone(), admission(&runner, attached), socket, peer, notices.clone()));
                    }
                }
                Err(_) => tokio::time::sleep(ACCEPT_PAUSE).await,
            },
            Some(_) = children.join_next() => {}
            reason = transport_lost(attached.as_ref().map(|attached| attached.closed.clone())) => {
                attached = None;
                reconnecting = Some(reconnect(&runner, reason));
            }
            Some(forwarded) = arrival(attached.as_mut()) => {
                runner.counters.total.fetch_add(1, Ordering::Relaxed);
                if let Some(attached) = &attached {
                    children.spawn(deliver(runner.clone(), admission(&runner, attached), forwarded, notices.clone()));
                }
            }
            Some(notice) = stale.recv() => {
                if notice == runner.generation.load(Ordering::SeqCst) {
                    attached = None;
                    reconnecting = Some(reconnect(&runner, Disconnect::Local));
                }
            }
            live = reconnected(&mut reconnecting) => {
                reconnecting = None;
                #[cfg(test)]
                if runner.manager.wait_for_arrival.load(Ordering::SeqCst) {
                    let Held::Remote { arrivals, .. } = &live.held else { unreachable!() };
                    tests::until(|| !arrivals.is_empty(), "no early channel queued before installation").await;
                }
                attached = Some(live);
                runner.emit(SessionEvent::Reconnected);
            }
        }
    }
    drop((listener, reconnecting));
    let forward = attached.and_then(|attached| match attached.held {
        Held::Remote { forward, .. } => Some(forward),
        Held::Local { .. } => None,
    });
    children.shutdown().await;
    if let Some(forward) = forward
        && let Err(e) = forward.cancel().await
    {
        log::error!(target: "forward", "remote cancel failed rule={} conn={} reason={e}", runner.id, runner.draft.connection);
    }
    log::info!(target: "forward", "stopped rule={} conn={}", runner.id, runner.draft.connection);
}

async fn arrival(attached: Option<&mut Attachment>) -> Option<Forwarded> {
    match attached {
        Some(Attached {
            held: Held::Remote { arrivals, .. },
            ..
        }) => arrivals.recv().await,
        _ => pending().await,
    }
}

fn admission(runner: &Runner, attached: &Attachment) -> Admission {
    Admission {
        entry: attached.entry.clone(),
        key: attached.key.clone(),
        generation: runner.generation.load(Ordering::SeqCst),
    }
}

async fn accept(listener: Option<&TcpListener>) -> io::Result<(TcpStream, SocketAddr)> {
    match listener {
        Some(listener) => listener.accept().await,
        None => pending().await,
    }
}

async fn transport_lost(closed: Option<watch::Receiver<Option<Disconnect>>>) -> Disconnect {
    match closed {
        Some(closed) => reconnect::lost(closed).await,
        None => pending().await,
    }
}

async fn reconnected(reconnecting: &mut Option<Reconnecting>) -> Attachment {
    match reconnecting {
        Some(reconnecting) => reconnecting.await,
        None => pending().await,
    }
}

fn reconnect(runner: &Arc<Runner>, reason: Disconnect) -> Reconnecting {
    runner.generation.fetch_add(1, Ordering::SeqCst);
    let mut round = Round::start(&**runner, reason);
    let runner = runner.clone();
    Box::pin(async move { round.next(&runner).await })
}

async fn admitted(runner: &Runner, admission: &Admission, notices: &mpsc::UnboundedSender<u64>) -> bool {
    if !runner.manager.current(runner.draft.connection, &admission.key, &admission.entry).await {
        let _ = notices.send(admission.generation);
        return false;
    }
    runner.generation.load(Ordering::SeqCst) == admission.generation
}

async fn serve(runner: Arc<Runner>, admission: Admission, mut socket: TcpStream, peer: SocketAddr, notices: mpsc::UnboundedSender<u64>) {
    let open = Open::new(&runner.counters, &peer.ip().to_string(), peer.port().into());
    let dynamic = runner.draft.kind == ForwardKind::Dynamic;
    let (host, port) = match dynamic {
        true => match tokio::time::timeout(runner.manager.settings.timeouts.connect, socks::negotiate(&mut socket)).await {
            Ok(Some(target)) => target,
            Ok(None) => return close(socket).await,
            Err(_) => return,
        },
        false => (runner.draft.target_host.clone(), runner.draft.target_port),
    };
    if !admitted(&runner, &admission, &notices).await {
        drop(admission);
        if dynamic {
            refuse(socket, Reply::GeneralFailure).await;
        }
        return;
    }
    let target = StreamTarget::DirectTcpip { host, port, originator: peer };
    let opened = admission.entry.transport.open_stream(ChannelOwner::Forward(runner.id), target).await;
    drop(admission);
    match opened {
        Ok(stream) => {
            if dynamic && socks::reply(&mut socket, Reply::Succeeded).await.is_err() {
                return;
            }
            let closed = stream.closed();
            bridge(socket, stream, closed, &runner.counters, &open.channel).await;
        }
        Err(ChannelError::Refused(_)) if dynamic => refuse(socket, Reply::ConnectionRefused).await,
        Err(_) if dynamic => refuse(socket, Reply::GeneralFailure).await,
        Err(_) => {}
    }
}

async fn refuse(mut socket: TcpStream, answer: Reply) {
    if socks::reply(&mut socket, answer).await.is_ok() {
        close(socket).await;
    }
}

async fn close(mut socket: TcpStream) {
    let _ = socket.shutdown().await;
    linger(&mut socket).await;
}

async fn deliver(runner: Arc<Runner>, admission: Admission, forwarded: Forwarded, notices: mpsc::UnboundedSender<u64>) {
    let (host, port) = &forwarded.originator;
    let open = Open::new(&runner.counters, host, *port);
    if !admitted(&runner, &admission, &notices).await {
        return;
    }
    drop(admission);
    let target = (runner.draft.target_host.as_str(), runner.draft.target_port);
    let Ok(Ok(socket)) = tokio::time::timeout(runner.manager.settings.timeouts.connect, TcpStream::connect(target)).await else {
        return;
    };
    let _ = socket.set_nodelay(true);
    let closed = forwarded.stream.closed();
    bridge(socket, forwarded.stream, closed, &runner.counters, &open.channel).await;
}

async fn bridge(
    mut socket: TcpStream,
    stream: impl AsyncRead + AsyncWrite,
    closed: watch::Receiver<Option<CloseReason>>,
    counters: &Counters,
    channel: &Channel,
) {
    let (mut channel_read, mut channel_write) = tokio::io::split(stream);
    let (mut local_read, mut local_write) = socket.split();
    let upstream = async {
        tokio::select! {
            copied = copy(&mut local_read, &mut channel_write, [&counters.sent, &channel.sent]) => match copied {
                Err(Failed::Read) => Err(Failed::Read),
                _ => Ok(()),
            },
            () = ended(closed) => Ok(()),
        }
    };
    if tokio::try_join!(upstream, copy(&mut channel_read, &mut local_write, [&counters.received, &channel.received])).is_ok() {
        linger(&mut local_read).await;
    }
}

async fn copy(from: &mut (impl AsyncRead + Unpin), to: &mut (impl AsyncWrite + Unpin), delivered: [&AtomicU64; 2]) -> Result<(), Failed> {
    let mut buf = vec![0; 32 * 1024];
    loop {
        let n = from.read(&mut buf).await.map_err(|_| Failed::Read)?;
        if n == 0 {
            return to.shutdown().await.map_err(|_| Failed::Write);
        }
        async {
            to.write_all(&buf[..n]).await?;
            to.flush().await
        }
        .await
        .map_err(|_| Failed::Write)?;
        for counter in delivered {
            counter.fetch_add(n as u64, Ordering::Relaxed);
        }
    }
}

async fn linger(from: &mut (impl AsyncRead + Unpin)) {
    let mut buf = [0; 8 * 1024];
    let _ = tokio::time::timeout(LINGER, async { while from.read(&mut buf).await.is_ok_and(|n| n > 0) {} }).await;
}

async fn ended(mut closed: watch::Receiver<Option<CloseReason>>) {
    let _ = closed.wait_for(Option::is_some).await;
}

#[cfg(test)]
pub(super) mod tests;
