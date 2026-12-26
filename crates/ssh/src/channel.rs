//! SSH shell and exec channels. StreamChannel shares the open, queue and writer machinery.
//! shortcut: SSH transport Bytes retain unwiped copies of sudo and login passwords,
//! use zeroizing transport buffers if residual process memory must be protected.
//!
//! Keep opens alive past caller cancellation to close late confirmations. Only terminal PTYs
//! may request agent forwarding, after confirmed PTY success and before shell or exec.
//! Cancellation revokes the Claim immediately. Release the Lease before publishing closure (see
//! handler.rs).
//!
//! Never wait for the sink in the reader. A blocked russh queue stalls the entire transport and
//! keepalives. Charge pre-confirmation events too, including entry overhead and peer-sized
//! fields even for messages outside SSH flow control. Hold the charge until sink returns or a
//! stream takes the entry. On overflow session sinks skip the backlog and receive only the
//! final ConsumerTooSlow event. Streams can still drain queued data (stream.rs).
//!
//! With russh's manual_window_adjust, return credit for consumed bytes and
//! discarded extended data, never for a backlog abandoned on overflow. Small batched grants
//! keep high-latency transfers moving. A stream may grant one entry ahead of its caller.
//! Release the queue lock before granting credit or waking a reader.
//!
//! russh reserves window before enqueueing writes and may wait past channel closure. Let the
//! writer own submitted chunks across caller cancellation. Race against both channel and
//! transport end, preferring an already completed write. Close must bypass the submission
//! lock to unblock a stalled write.
//!
//! shortcut: only packets of the same kind are appended to one entry, so a peer that keeps to the
//! window but alternates tiny data and stderr packets (2 MiB of them cost about 130 MiB) still
//! reaches the budget while the consumer stops and is closed as `ConsumerTooSlow`; charge only the
//! entry overhead beyond the window if that shows up with real servers.
//! Each session sink occupies a blocking-pool thread. A dropped write can still send one
//! submitted chunk.

use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, MutexGuard};
use std::task::{Context, Poll, Waker};
use std::time::Duration;

use bytes::{Bytes, BytesMut};
use russh::client::{Msg, WindowGrant};
use russh::{Channel, ChannelMsg, ChannelReadHalf, ChannelWriteHalf, Pty, Sig};
use tokio::runtime::Handle;
use tokio::sync::{Mutex, mpsc, oneshot, watch};
use tokio::time::timeout;
use uuid::Uuid;

use crate::handler::{Agent, Claim, Lease};
use crate::transport::{Disconnect, Transport, WINDOW};

pub(crate) const CHUNK: usize = 32 * 1024;
pub(crate) const PENDING_LIMIT: usize = 64 * 1024 * 1024;
const GRANT: usize = WINDOW as usize / 16;
const ENTRY: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ChannelOwner {
    Terminal(Uuid),
    Command(Uuid),
    Forward(Uuid),
    Pin(Uuid),
    Agent,
    Sftp,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChannelEvent {
    Data(Bytes),
    Stderr(Bytes),
    ExitStatus(u32),
    ExitSignal(String),
    Eof,
    Closed(CloseReason),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseReason {
    Remote,
    Local,
    TransportLost,
    ConsumerTooSlow,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PtyRequest {
    pub term: String,
    pub cols: u16,
    pub rows: u16,
    pub width_px: u32,
    pub height_px: u32,
    pub utf8: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChannelError {
    Closed,
    TransportLost,
    Refused(String),
    Rejected(String),
    Timeout,
}

#[derive(Default)]
pub(crate) struct Channels {
    pub(crate) open: HashMap<u64, ChannelOwner>,
    pub(crate) generation: u64,
    pub(crate) idle_closed: bool,
    next: u64,
}

pub(crate) type Owners = watch::Sender<Channels>;

pub(crate) struct Registration {
    owners: Arc<Owners>,
    id: u64,
}

impl Registration {
    pub(crate) fn new(owners: &Arc<Owners>, owner: ChannelOwner) -> Option<Registration> {
        let mut id = None;
        owners.send_if_modified(|channels| {
            if channels.idle_closed {
                return false;
            }
            channels.next += 1;
            channels.generation += 1;
            channels.open.insert(channels.next, owner);
            id = Some(channels.next);
            true
        });
        id.map(|id| Registration { owners: owners.clone(), id })
    }

    fn release(&self) {
        self.owners.send_if_modified(|channels| {
            let removed = channels.open.remove(&self.id).is_some();
            if removed {
                channels.generation += 1;
            }
            removed
        });
    }
}

impl Drop for Registration {
    fn drop(&mut self) {
        self.release();
    }
}

pub struct Hold {
    _registration: Registration,
}

struct Shared {
    state: std::sync::Mutex<State>,
    pending: AtomicUsize,
    window: Option<WindowGrant>,
}

#[derive(Default)]
struct State {
    events: VecDeque<ChannelEvent>,
    waker: Option<Waker>,
    closed: bool,
    consumed: usize,
}

impl Shared {
    fn credit(&self, amount: usize) {
        let mut state = self.state.lock().unwrap();
        state.consumed += amount;
        if state.consumed < GRANT {
            return;
        }
        let amount = std::mem::take(&mut state.consumed) as u32;
        drop(state);
        if let Some(window) = &self.window {
            window.grant(amount);
        }
    }
}

fn wake(mut state: MutexGuard<'_, State>) {
    let waker = state.waker.take();
    drop(state);
    if let Some(waker) = waker {
        waker.wake();
    }
}

pub(crate) struct Queue {
    shared: Arc<Shared>,
}

impl Queue {
    pub(crate) fn new(window: Option<WindowGrant>) -> (Queue, Events) {
        let shared = Arc::new(Shared {
            state: std::sync::Mutex::default(),
            pending: AtomicUsize::default(),
            window,
        });
        (Queue { shared: shared.clone() }, Events { shared })
    }

    fn take(&self, msg: ChannelMsg, map: fn(ChannelMsg) -> Option<ChannelEvent>) -> bool {
        let size = match &msg {
            ChannelMsg::Data { data } | ChannelMsg::ExtendedData { data, .. } => data.len(),
            _ => 0,
        };
        match map(msg) {
            Some(event) => self.push(event),
            None => {
                self.shared.credit(size);
                true
            }
        }
    }

    pub(crate) fn push(&self, event: ChannelEvent) -> bool {
        if let ChannelEvent::Data(bytes) | ChannelEvent::Stderr(bytes) = &event
            && bytes.is_empty()
        {
            return true;
        }
        let mut state = self.shared.state.lock().unwrap();
        let tail = match (state.events.back_mut(), &event) {
            (Some(ChannelEvent::Data(tail)), ChannelEvent::Data(_)) | (Some(ChannelEvent::Stderr(tail)), ChannelEvent::Stderr(_)) => Some(tail),
            _ => None,
        }
        .filter(|tail| tail.len() < CHUNK);
        let cost = if tail.is_some() { cost(&event) - ENTRY } else { cost(&event) };
        if cost > 0 && self.shared.pending.fetch_add(cost, Ordering::SeqCst) + cost > PENDING_LIMIT {
            return false;
        }
        match (tail, event) {
            (Some(tail), ChannelEvent::Data(bytes) | ChannelEvent::Stderr(bytes)) => {
                let mut merged = BytesMut::from(std::mem::take(tail));
                merged.extend_from_slice(&bytes);
                *tail = merged.freeze();
            }
            (_, event) => state.events.push_back(event),
        }
        wake(state);
        true
    }

    fn overflowed(&self) -> bool {
        self.shared.pending.load(Ordering::SeqCst) > PENDING_LIMIT
    }
}

impl Drop for Queue {
    fn drop(&mut self) {
        let mut state = self.shared.state.lock().unwrap();
        state.closed = true;
        wake(state);
    }
}

pub(crate) struct Events {
    shared: Arc<Shared>,
}

impl Events {
    pub(crate) fn poll_recv(&mut self, cx: &mut Context<'_>) -> Poll<Option<ChannelEvent>> {
        let mut state = self.shared.state.lock().unwrap();
        match state.events.pop_front() {
            Some(event) => Poll::Ready(Some(event)),
            None if state.closed => Poll::Ready(None),
            None => {
                state.waker = Some(cx.waker().clone());
                Poll::Pending
            }
        }
    }

    pub(crate) fn done(&self, event: &ChannelEvent) {
        self.shared.pending.fetch_sub(cost(event), Ordering::SeqCst);
        if let ChannelEvent::Data(bytes) | ChannelEvent::Stderr(bytes) = event {
            self.shared.credit(bytes.len());
        }
    }
}

pub(crate) fn cost(event: &ChannelEvent) -> usize {
    match event {
        ChannelEvent::Data(bytes) | ChannelEvent::Stderr(bytes) => bytes.len() + ENTRY,
        ChannelEvent::ExitSignal(name) => name.len() + ENTRY,
        ChannelEvent::Closed(_) => 0,
        _ => ENTRY,
    }
}

pub(crate) enum Op {
    Data(Bytes),
    WindowChange { cols: u32, rows: u32, width_px: u32, height_px: u32 },
    Eof,
}

pub(crate) struct Command {
    op: Op,
    done: oneshot::Sender<Result<(), russh::Error>>,
}

pub(crate) struct Inner {
    pub(crate) ended: watch::Sender<Option<CloseReason>>,
    transport: watch::Receiver<Option<Disconnect>>,
    registration: Registration,
    lease: std::sync::Mutex<Option<Lease>>,
}

impl Inner {
    pub(crate) fn end(&self, reason: CloseReason) -> bool {
        drop(self.lease.lock().unwrap().take());
        let first = self.ended.send_if_modified(|ended| {
            if ended.is_some() {
                return false;
            }
            *ended = Some(reason);
            true
        });
        if first {
            log::debug!(target: "ssh.channel", "closed channel={} reason={reason:?}", self.registration.id);
            self.registration.release();
        }
        first
    }

    pub(crate) fn error(&self) -> Option<ChannelError> {
        match *self.ended.borrow() {
            Some(CloseReason::TransportLost) => Some(ChannelError::TransportLost),
            Some(_) => Some(ChannelError::Closed),
            None if self.transport.borrow().is_some() => Some(ChannelError::TransportLost),
            None => None,
        }
    }

    async fn lost(&self) -> ChannelError {
        let mut ended = self.ended.subscribe();
        let mut transport = self.transport.clone();
        tokio::select! {
            ended = ended.wait_for(Option::is_some) => match ended.map(|reason| *reason) {
                Ok(Some(CloseReason::TransportLost)) | Err(_) => ChannelError::TransportLost,
                Ok(_) => ChannelError::Closed,
            },
            _ = transport.wait_for(Option::is_some) => ChannelError::TransportLost,
        }
    }
}

pub struct SessionChannel {
    agent_refused: bool,
    inner: Arc<Inner>,
    commands: mpsc::UnboundedSender<Command>,
    turn: Mutex<()>,
}

impl SessionChannel {
    pub fn agent_refused(&self) -> bool {
        self.agent_refused
    }

    pub async fn write(&self, bytes: &[u8]) -> Result<(), ChannelError> {
        let _turn = self.turn.lock().await;
        for chunk in bytes.chunks(CHUNK) {
            submit(&self.inner, &self.commands, Op::Data(Bytes::copy_from_slice(chunk))).await?;
        }
        Ok(())
    }

    pub async fn resize(&self, cols: u16, rows: u16, width_px: u32, height_px: u32) -> Result<(), ChannelError> {
        let _turn = self.turn.lock().await;
        if let Some(error) = self.inner.error() {
            return Err(error);
        }
        let op = Op::WindowChange {
            cols: cols.into(),
            rows: rows.into(),
            width_px,
            height_px,
        };
        submit(&self.inner, &self.commands, op).await
    }

    pub async fn eof(&self) {
        let _turn = self.turn.lock().await;
        if self.inner.error().is_none() {
            let _ = submit(&self.inner, &self.commands, Op::Eof).await;
        }
    }

    pub async fn close(&self) {
        self.inner.end(CloseReason::Local);
    }
}

pub(crate) fn submit(inner: &Arc<Inner>, commands: &mpsc::UnboundedSender<Command>, op: Op) -> impl Future<Output = Result<(), ChannelError>> + Send + 'static {
    let (done, result) = oneshot::channel();
    let sent = commands.send(Command { op, done }).is_ok();
    let inner = inner.clone();
    async move {
        let lost = inner.lost();
        tokio::pin!(lost);
        if !sent {
            return Err(lost.await);
        }
        tokio::select! {
            biased;
            result = result => match result {
                Ok(Ok(())) => Ok(()),
                Ok(Err(_)) => Err(ChannelError::TransportLost),
                Err(_) => Err(lost.await),
            },
            error = &mut lost => Err(error),
        }
    }
}

impl Drop for SessionChannel {
    fn drop(&mut self) {
        self.inner.end(CloseReason::Local);
    }
}

impl Transport {
    pub async fn open_session(
        &self,
        owner: ChannelOwner,
        pty: Option<PtyRequest>,
        command: Option<String>,
        sink: Box<dyn FnMut(ChannelEvent) + Send>,
    ) -> Result<SessionChannel, ChannelError> {
        let terminal = matches!(owner, ChannelOwner::Terminal(_)) && pty.is_some();
        let agent = self.agent.clone().filter(|_| terminal);
        let claim = agent.as_ref().map(Agent::claim);
        let agent = agent.zip(claim.as_ref().map(Claim::alive));
        let (_waiting, left) = oneshot::channel::<()>();
        let opened = self
            .open(owner, self.session(), move |channel, wait, transport, registration| {
                start(channel, wait, transport, registration, pty, command, sink, agent, left)
            })
            .await;
        if opened.is_ok()
            && let Some(claim) = claim
        {
            claim.keep();
        }
        opened
    }

    pub(crate) async fn open<T, S, F>(
        &self,
        owner: ChannelOwner,
        opening: impl Future<Output = Result<Channel<Msg>, russh::Error>> + Send + 'static,
        start: S,
    ) -> Result<T, ChannelError>
    where
        T: Send + 'static,
        S: FnOnce(Channel<Msg>, Duration, watch::Receiver<Option<Disconnect>>, Registration) -> F + Send + 'static,
        F: Future<Output = Result<T, ChannelError>> + Send + 'static,
    {
        let registration = self.register(owner)?;
        let id = registration.id;
        let wait = self.timeouts.handshake;
        let transport = self.closed();
        let (reply, answer) = oneshot::channel();
        tokio::spawn(async move {
            tokio::pin!(opening);
            let channel = match timeout(wait, &mut opening).await {
                Ok(Ok(channel)) if reply.is_closed() => {
                    drop(registration);
                    discard(channel).await;
                    return;
                }
                Ok(Ok(channel)) => channel,
                Ok(Err(error)) => {
                    let _ = reply.send(Err(match error {
                        russh::Error::ChannelOpenFailure(reason) => ChannelError::Refused(format!("{reason:?}")),
                        _ => ChannelError::TransportLost,
                    }));
                    return;
                }
                Err(_) => {
                    drop(registration);
                    let _ = reply.send(Err(ChannelError::Timeout));
                    if let Ok(late) = opening.await {
                        discard(late).await;
                    }
                    return;
                }
            };
            let _ = reply.send(start(channel, wait, transport, registration).await);
        });
        let result = answer.await.unwrap_or(Err(ChannelError::TransportLost));
        match &result {
            Ok(_) => log::debug!(target: "ssh.channel", "opened channel={id} owner={owner:?}"),
            Err(_) if matches!(owner, ChannelOwner::Terminal(_)) => {}
            Err(error) => {
                let level = match error {
                    ChannelError::Refused(_) | ChannelError::Rejected(_) => log::Level::Debug,
                    _ => log::Level::Error,
                };
                log::log!(target: "ssh.channel", level, "open failed owner={owner:?} reason={error}");
            }
        }
        result
    }

    pub fn hold(&self, owner: ChannelOwner) -> Result<Hold, ChannelError> {
        Ok(Hold {
            _registration: self.register(owner)?,
        })
    }

    pub(crate) fn register(&self, owner: ChannelOwner) -> Result<Registration, ChannelError> {
        let registration = Registration::new(&self.owners, owner).ok_or(ChannelError::TransportLost)?;
        if self.is_closed() {
            return Err(ChannelError::TransportLost);
        }
        Ok(registration)
    }

    pub fn channel_count(&self) -> usize {
        self.owners.borrow().open.len()
    }
}

async fn discard(channel: Channel<Msg>) {
    let (read, write) = channel.split();
    drop(read);
    let _ = write.close().await;
}

#[allow(clippy::too_many_arguments)]
async fn start(
    channel: Channel<Msg>,
    wait: Duration,
    transport: watch::Receiver<Option<Disconnect>>,
    registration: Registration,
    pty: Option<PtyRequest>,
    command: Option<String>,
    mut sink: Box<dyn FnMut(ChannelEvent) + Send>,
    agent: Option<(Agent, Arc<AtomicBool>)>,
    left: oneshot::Receiver<()>,
) -> Result<SessionChannel, ChannelError> {
    let (mut read, write) = channel.split();
    let lease = agent.map(|(agent, alive)| agent.lease(write.id().into(), alive));
    let (queue, events) = Queue::new(read.window_grant());
    let requested = tokio::select! {
        requested = request(&mut read, &write, &queue, wait, pty, command, lease.as_ref()) => requested,
        _ = left => Err(ChannelError::Closed),
    };
    let agent_refused = match requested {
        Ok(refused) => refused,
        Err(error) => {
            drop(lease);
            drop(read);
            let _ = write.close().await;
            if queue.overflowed() {
                tokio::task::spawn_blocking(move || sink(ChannelEvent::Closed(CloseReason::ConsumerTooSlow)));
            }
            return Err(error);
        }
    };
    let (inner, commands) = spawn(read, write, queue, transport, registration, lease, event);
    let ended = inner.ended.subscribe();
    tokio::task::spawn_blocking(move || deliver(events, ended, sink));
    Ok(SessionChannel {
        agent_refused,
        inner,
        commands,
        turn: Mutex::new(()),
    })
}

async fn request(
    read: &mut ChannelReadHalf,
    write: &ChannelWriteHalf<Msg>,
    queue: &Queue,
    wait: Duration,
    pty: Option<PtyRequest>,
    command: Option<String>,
    lease: Option<&Lease>,
) -> Result<bool, ChannelError> {
    if let Some(pty) = pty {
        let modes = [(Pty::ECHO, 1), (Pty::ICRNL, 1), (Pty::IUTF8, u32::from(pty.utf8))];
        let sent = write.request_pty(true, &pty.term, pty.cols.into(), pty.rows.into(), pty.width_px, pty.height_px, &modes);
        confirm(read, queue, wait, "pty", event, sent).await?;
    }
    let mut agent_refused = false;
    if let Some(lease) = lease
        && timeout(wait, lease.ask()).await.map_err(|_| ChannelError::Timeout)?
    {
        match confirm(read, queue, wait, "agent", event, write.agent_forward(true)).await {
            Ok(()) => {}
            Err(ChannelError::Rejected(_)) => agent_refused = true,
            Err(error) => return Err(error),
        }
    }
    match command {
        None => confirm(read, queue, wait, "shell", event, write.request_shell(true)).await,
        Some(command) => confirm(read, queue, wait, "exec", event, write.exec(true, command)).await,
    }?;
    Ok(agent_refused)
}

pub(crate) async fn confirm(
    read: &mut ChannelReadHalf,
    queue: &Queue,
    wait: Duration,
    what: &str,
    map: fn(ChannelMsg) -> Option<ChannelEvent>,
    sent: impl Future<Output = Result<(), russh::Error>>,
) -> Result<(), ChannelError> {
    log::debug!(target: "ssh.channel", "request={what} timeout_ms={}", wait.as_millis());
    let answer = async {
        sent.await.map_err(|_| ChannelError::TransportLost)?;
        loop {
            match read.wait().await {
                Some(ChannelMsg::Success) => return Ok(()),
                Some(ChannelMsg::Failure) => return Err(ChannelError::Rejected(format!("{what} request rejected"))),
                Some(ChannelMsg::Close) => return Err(ChannelError::Closed),
                None => return Err(ChannelError::TransportLost),
                Some(msg) => {
                    if !queue.take(msg, map) {
                        return Err(ChannelError::Closed);
                    }
                }
            }
        }
    };
    timeout(wait, answer).await.unwrap_or(Err(ChannelError::Timeout))
}

fn event(msg: ChannelMsg) -> Option<ChannelEvent> {
    Some(match msg {
        ChannelMsg::Data { data } => ChannelEvent::Data(data),
        ChannelMsg::ExtendedData { data, ext: 1 } => ChannelEvent::Stderr(data),
        ChannelMsg::ExitStatus { exit_status } => ChannelEvent::ExitStatus(exit_status),
        ChannelMsg::ExitSignal { signal_name, .. } => ChannelEvent::ExitSignal(match signal_name {
            Sig::Custom(name) => name,
            signal => format!("{signal:?}"),
        }),
        ChannelMsg::Eof => ChannelEvent::Eof,
        _ => return None,
    })
}

pub(crate) fn spawn(
    read: ChannelReadHalf,
    write: ChannelWriteHalf<Msg>,
    queue: Queue,
    transport: watch::Receiver<Option<Disconnect>>,
    registration: Registration,
    lease: Option<Lease>,
    map: fn(ChannelMsg) -> Option<ChannelEvent>,
) -> (Arc<Inner>, mpsc::UnboundedSender<Command>) {
    let inner = Arc::new(Inner {
        ended: watch::Sender::new(None),
        transport,
        registration,
        lease: std::sync::Mutex::new(lease),
    });
    let (commands, queued) = mpsc::unbounded_channel();
    tokio::spawn(forward(read, inner.clone(), queue, map));
    tokio::spawn(writer(write, queued, inner.clone()));
    (inner, commands)
}

async fn forward(mut read: ChannelReadHalf, inner: Arc<Inner>, queue: Queue, map: fn(ChannelMsg) -> Option<ChannelEvent>) {
    let mut ended = inner.ended.subscribe();
    loop {
        let msg = tokio::select! {
            biased;
            _ = ended.wait_for(Option::is_some) => break,
            msg = read.wait() => msg,
        };
        match msg {
            None => {
                inner.end(CloseReason::TransportLost);
            }
            Some(ChannelMsg::Close) => {
                inner.end(CloseReason::Remote);
            }
            Some(msg) => {
                if !queue.take(msg, map) {
                    inner.end(CloseReason::ConsumerTooSlow);
                }
            }
        }
    }
    drop(read);
    let reason = (*ended.borrow()).unwrap_or(CloseReason::TransportLost);
    queue.push(ChannelEvent::Closed(reason));
}

async fn writer(write: ChannelWriteHalf<Msg>, mut commands: mpsc::UnboundedReceiver<Command>, inner: Arc<Inner>) {
    let mut ended = inner.ended.subscribe();
    loop {
        let command = tokio::select! {
            biased;
            _ = ended.wait_for(Option::is_some) => break,
            command = commands.recv() => match command {
                Some(command) => command,
                None => break,
            },
        };
        let result = tokio::select! {
            biased;
            _ = ended.wait_for(Option::is_some) => break,
            result = run(&write, command.op) => result,
        };
        let _ = command.done.send(result);
    }
    drop(commands);
    let reason = *ended.borrow();
    if matches!(reason, Some(CloseReason::Local | CloseReason::ConsumerTooSlow)) {
        let _ = write.close().await;
    }
}

async fn run(write: &ChannelWriteHalf<Msg>, op: Op) -> Result<(), russh::Error> {
    match op {
        Op::Data(bytes) => write.data_bytes(bytes).await,
        Op::WindowChange {
            cols,
            rows,
            width_px,
            height_px,
        } => write.window_change(cols, rows, width_px, height_px).await,
        Op::Eof => write.eof().await,
    }
}

fn deliver(mut events: Events, ended: watch::Receiver<Option<CloseReason>>, mut sink: Box<dyn FnMut(ChannelEvent) + Send>) {
    let handle = Handle::current();
    while let Some(event) = handle.block_on(std::future::poll_fn(|cx| events.poll_recv(cx))) {
        let charge = cost(&event);
        let payload = match &event {
            ChannelEvent::Data(bytes) | ChannelEvent::Stderr(bytes) => bytes.len(),
            _ => 0,
        };
        if matches!(event, ChannelEvent::Closed(_)) || *ended.borrow() != Some(CloseReason::ConsumerTooSlow) {
            sink(event);
            events.shared.credit(payload);
        }
        events.shared.pending.fetch_sub(charge, Ordering::SeqCst);
    }
}

impl fmt::Display for ChannelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ChannelError::Closed => f.write_str("channel closed"),
            ChannelError::TransportLost => f.write_str("connection lost"),
            ChannelError::Refused(reason) => write!(f, "channel refused: {reason}"),
            ChannelError::Rejected(reason) => write!(f, "channel rejected: {reason}"),
            ChannelError::Timeout => f.write_str("channel request timed out"),
        }
    }
}

impl std::error::Error for ChannelError {}

#[cfg(test)]
mod tests {
    use super::*;

    fn drain(events: &mut Events) -> Vec<ChannelEvent> {
        let mut cx = Context::from_waker(Waker::noop());
        let mut drained = Vec::new();
        while let Poll::Ready(Some(event)) = events.poll_recv(&mut cx) {
            drained.push(event);
        }
        drained
    }

    fn alternating(index: usize, bytes: Bytes) -> ChannelEvent {
        if index.is_multiple_of(2) {
            ChannelEvent::Data(bytes)
        } else {
            ChannelEvent::Stderr(bytes)
        }
    }

    #[test]
    fn empty_data_is_not_queued() {
        let (queue, mut events) = Queue::new(None);
        assert!(queue.push(ChannelEvent::Data(Bytes::new())));
        assert!(queue.push(ChannelEvent::Stderr(Bytes::new())));
        assert!(drain(&mut events).is_empty());
        assert_eq!(queue.shared.pending.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn a_window_of_tiny_packets_stays_within_budget() {
        let (queue, mut events) = Queue::new(None);
        let sent = (0..WINDOW as usize).map(|i| (i % 251) as u8).collect::<Vec<_>>();
        for byte in &sent {
            assert!(queue.push(ChannelEvent::Data(Bytes::copy_from_slice(&[*byte]))));
        }
        let pending = queue.shared.pending.load(Ordering::SeqCst);
        assert!(pending <= WINDOW as usize + WINDOW as usize / 2, "pending {pending}");
        let mut received = Vec::new();
        for event in drain(&mut events) {
            let ChannelEvent::Data(bytes) = event else { panic!("{event:?}") };
            received.extend_from_slice(&bytes);
        }
        assert!(received == sent, "received {} bytes that differ", received.len());
    }

    #[test]
    fn tiny_packets_of_alternating_kinds_keep_their_order() {
        let (queue, mut events) = Queue::new(None);
        let sent = (0..1000).map(|i| alternating(i, Bytes::copy_from_slice(&[i as u8]))).collect::<Vec<_>>();
        for event in &sent {
            assert!(queue.push(event.clone()));
        }
        assert_eq!(drain(&mut events), sent);
    }

    #[test]
    fn discarded_data_counts_toward_the_grant_step() {
        let (queue, mut events) = Queue::new(None);
        let counted = || queue.shared.state.lock().unwrap().consumed;
        let discarded = |n| ChannelMsg::ExtendedData {
            data: Bytes::from(vec![0; n]),
            ext: 2,
        };
        for _ in 0..GRANT / CHUNK - 1 {
            assert!(queue.take(discarded(CHUNK), event));
        }
        assert_eq!(counted(), GRANT - CHUNK);
        assert!(queue.take(discarded(CHUNK), event));
        assert_eq!(counted(), 0);
        assert!(queue.take(
            ChannelMsg::Data {
                data: Bytes::from(vec![1; GRANT - 1])
            },
            event
        ));
        let delivered = drain(&mut events);
        assert_eq!(delivered.len(), 1);
        events.done(&delivered[0]);
        assert_eq!(counted(), GRANT - 1);
        assert!(queue.take(discarded(1), event));
        assert_eq!(counted(), 0);
    }

    #[tokio::test]
    async fn output_skipped_after_overflow_is_not_credited() {
        let (queue, events) = Queue::new(None);
        let shared = events.shared.clone();
        let (ended_tx, ended) = watch::channel(None);
        assert!(queue.push(ChannelEvent::Data(Bytes::from_static(b"seen"))));
        assert!(queue.push(ChannelEvent::Stderr(Bytes::from_static(b"skipped"))));
        assert!(queue.push(ChannelEvent::Closed(CloseReason::ConsumerTooSlow)));
        drop(queue);
        let (seen_tx, seen) = std::sync::mpsc::channel();
        let sink = Box::new(move |event| {
            ended_tx.send_replace(Some(CloseReason::ConsumerTooSlow));
            seen_tx.send(event).unwrap();
        });
        tokio::task::spawn_blocking(move || deliver(events, ended, sink)).await.unwrap();
        assert_eq!(
            seen.try_iter().collect::<Vec<_>>(),
            [
                ChannelEvent::Data(Bytes::from_static(b"seen")),
                ChannelEvent::Closed(CloseReason::ConsumerTooSlow)
            ]
        );
        assert_eq!(shared.state.lock().unwrap().consumed, 4);
        assert_eq!(shared.pending.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn alternating_tiny_packets_reach_the_budget() {
        let (queue, _events) = Queue::new(None);
        let byte = Bytes::from_static(b"x");
        for i in 0..PENDING_LIMIT / 65 {
            assert!(queue.push(alternating(i, byte.clone())));
        }
        assert!(!queue.push(alternating(PENDING_LIMIT / 65, byte)));
    }

    #[test]
    fn repeated_eof_reaches_the_budget() {
        let (queue, _events) = Queue::new(None);
        for _ in 0..PENDING_LIMIT / 64 {
            assert!(queue.push(ChannelEvent::Eof));
        }
        assert!(!queue.push(ChannelEvent::Eof));
    }

    #[test]
    fn large_exit_signals_reach_the_budget() {
        let (queue, _events) = Queue::new(None);
        let name = "x".repeat(64 * 1024 - ENTRY);
        for _ in 0..PENDING_LIMIT / (ENTRY + name.len()) {
            assert!(queue.push(ChannelEvent::ExitSignal(name.clone())));
        }
        assert!(!queue.push(ChannelEvent::ExitSignal(name)));
    }
}
