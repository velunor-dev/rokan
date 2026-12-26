//! Drive an SSH terminal across shell opens and reconnects (plain.rs and kept.rs).
//!
//! Publish Shell from the committed route before Bound. Gate Reconnected separately
//! because a Bound callback can close the terminal. Plain channel exit is final.
//! Transport loss discards the channel and any in-flight bytes before Disconnected.
//!
//! One task owns OutboundRx. Install its waker before draining and keep a single
//! pinned write, including resizes, while polling for disconnects. Never restart a
//! write: it may already have consumed window or delivered a prefix.
//! On reconnect the first empty queue marks the switch. Discard earlier input and
//! terminal replies, retaining only the latest size. Later input follows startup.
//! See gate.rs for the generation boundary that prevents late replies.
//! Close the input before publishing Exited, or a key typed in between is taken and lost.

mod gate;
mod kept;
mod plain;

use std::pin::pin;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use rokan_ssh::Endpoint;
use rokan_ssh::channel::{ChannelError, CloseReason, SessionChannel};
use rokan_ssh::transport::Disconnect;
use rokan_term::session::{Outbound, OutboundRx, Replay, TermSize, Terminal, TryRecv};
use tokio::sync::{Notify, oneshot, watch};
use tokio::task::AbortHandle;
use tokio::time::Instant;
use uuid::Uuid;

use super::encoding;
use super::reconnect::{self, Link, Round};
use super::transfer;
use super::{ConnectionManager, Line, ManagerError};
use crate::shell;
use gate::Gate;
pub(super) use kept::{Hand, Hosted, greeted, wire};
use kept::{attached, framed};

const ENDED_EARLY: Duration = Duration::from_secs(5);

#[derive(Debug)]
pub enum SessionEvent {
    Disconnected(Disconnect),
    Reconnecting { attempt: u32, delay: Duration },
    Bound(Line),
    Reconnected,
    ReconnectFailed(ManagerError),
    Exited(Option<u32>),
    Keeping(Keeping),
    AgentForwardingRefused,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Open {
    New,
    Attach,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shell {
    pub user: String,
    pub endpoint: Endpoint,
    pub encoding: String,
    pub route: transfer::Route,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keeping {
    On,
    NoAgent,
    Version,
    Failed,
    Encoding,
}

pub struct SshTerminal {
    shared: Arc<Shared>,
    task: AbortHandle,
}

pub(super) struct Shared {
    container_shell: bool,
    manager: Arc<ConnectionManager>,
    connection: Uuid,
    session: Uuid,
    terminal: Arc<Terminal>,
    outbound: OutboundRx,
    events: Box<dyn Fn(SessionEvent) + Send + Sync>,
    gate: Gate,
    feeding: Mutex<u64>,
    reconnect: watch::Sender<()>,
    paused: watch::Sender<bool>,
    keep: AtomicBool,
    shell: Mutex<Option<Shell>>,
}

pub(super) struct Live {
    channel: SessionChannel,
    closed: watch::Receiver<Option<Disconnect>>,
    ended: Ended,
    line: Line,
    shell: Shell,
    startup: Vec<u8>,
    generation: u64,
    bootstrapped: Option<Instant>,
    hosted: Option<Hosted>,
}

pub(super) type Ended = oneshot::Receiver<(CloseReason, Option<u32>)>;
type Ready = oneshot::Sender<Result<Option<Live>, ManagerError>>;

struct Abandon(Option<(Arc<Shared>, AbortHandle)>);

enum End {
    Exited(Option<u32>),
    Lost(Option<Disconnect>),
    Failed(ManagerError),
    Stop,
}

enum Step {
    Ended(Option<(CloseReason, Option<u32>)>),
    Lost,
    Exit(Option<u32>),
    Broken,
    Timeout,
    Stop,
}

impl SshTerminal {
    pub fn reconnect_now(&self) {
        self.shared.reconnect.send_replace(());
        self.shared.paused.send_if_modified(std::mem::take);
    }

    pub fn stop_reconnecting(&self) {
        self.shared.paused.send_replace(true);
    }

    pub fn shell(&self) -> Option<Shell> {
        self.shared.shell.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    pub fn close(&self) {
        if self.shared.gate.close() {
            self.shared.terminal.replay(Replay::End);
        }
        self.task.abort();
        self.shared.outbound.close();
    }
}

impl Drop for SshTerminal {
    fn drop(&mut self) {
        self.close();
    }
}

impl Drop for Abandon {
    fn drop(&mut self) {
        if let Some((shared, task)) = self.0.take() {
            shared.retire();
            task.abort();
        }
    }
}

impl Shared {
    fn exited(&self, status: Option<u32>) {
        self.outbound.close();
        self.emit(SessionEvent::Exited(status));
    }

    fn bound_plain(&self, live: &Live) {
        if live.channel.agent_refused() {
            self.emit(SessionEvent::AgentForwardingRefused);
        }
        self.bound(live.line, &live.shell);
    }

    fn bound(&self, line: Line, shell: &Shell) {
        *self.shell.lock().unwrap_or_else(PoisonError::into_inner) = Some(shell.clone());
        self.emit(SessionEvent::Bound(line));
    }

    async fn switch(&self, live: &mut Live, size: &mut Option<TermSize>) -> Option<Result<(), ChannelError>> {
        loop {
            match self.outbound.try_recv() {
                TryRecv::Msg(Outbound::Bytes(_) | Outbound::Text(_)) => {}
                TryRecv::Msg(Outbound::Resize(latest)) => *size = Some(latest),
                TryRecv::Empty => break,
                TryRecv::Closed => return None,
            }
        }
        match size.take() {
            _ if live.hosted.is_some() => Some(self.handshake(live).await),
            Some(size) => Some(resize(&live.channel, size).await),
            None => Some(Ok(())),
        }
    }
}

impl ConnectionManager {
    pub async fn open_terminal_with(
        self: &Arc<Self>,
        connection: Uuid,
        session: Uuid,
        open: Option<Open>,
        startup_once: Option<String>,
        (terminal, outbound): (Arc<Terminal>, OutboundRx),
        events: Box<dyn Fn(SessionEvent) + Send + Sync>,
    ) -> Result<SshTerminal, ManagerError> {
        let container_shell = rokan_collect::docker::is_container_shell(startup_once.as_deref());
        let open = open.filter(|_| !container_shell);
        let shared = Arc::new(Shared {
            container_shell,
            manager: self.clone(),
            connection,
            session,
            terminal,
            outbound,
            events,
            gate: Gate::default(),
            feeding: Mutex::new(0),
            reconnect: watch::Sender::new(()),
            paused: watch::Sender::new(false),
            keep: AtomicBool::new(open.is_some()),
            shell: Mutex::new(None),
        });
        let (ready, answer) = oneshot::channel();
        let opening = self.runtime.spawn(begin(shared.clone(), open, startup_once, ready));
        let mut abandon = Abandon(Some((shared.clone(), opening.abort_handle())));
        let task = match answer.await {
            Ok(Ok(None)) => opening.abort_handle(),
            Ok(Ok(Some(live))) => {
                abandon.0 = None;
                shared.bound_plain(&live);
                self.runtime.spawn(run(shared.clone(), live, None)).abort_handle()
            }
            Ok(Err(error)) => return Err(error),
            Err(_) => match opening.await {
                Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
                _ => return Err(ManagerError::Channel(ChannelError::TransportLost)),
            },
        };
        abandon.0 = None;
        Ok(SshTerminal { shared, task })
    }
}

async fn begin(shared: Arc<Shared>, open: Option<Open>, startup_once: Option<String>, ready: Ready) {
    let kept = match open {
        Some(open) => shared.kept(open, startup_once.as_deref()).await,
        None => Ok(None),
    };
    match kept {
        Ok(Some(live)) => run(shared, live, Some(ready)).await,
        Ok(None) => drop(ready.send(shared.plain(startup_once.as_deref()).await.map(Some))),
        Err(error) => drop(ready.send(Err(error))),
    }
}

async fn run(shared: Arc<Shared>, mut live: Live, mut ready: Option<Ready>) {
    let wake = Arc::new(Notify::new());
    let notify = wake.clone();
    shared.outbound.set_waker(Box::new(move || notify.notify_one()));
    let mut pending = None;
    loop {
        let lost = match connected(&shared, &wake, &mut live, &mut pending, &mut ready).await {
            End::Stop => return,
            End::Exited(status) => {
                if status != Some(0) && live.bootstrapped.is_some_and(|opened| opened.elapsed() < ENDED_EARLY) {
                    shared.received(live.generation, shell::ENDED_EARLY.as_bytes());
                }
                shared.exited(status);
                return;
            }
            End::Failed(error) => match (ready.take(), pending.take()) {
                (Some(ready), _) => {
                    shared.retire();
                    return drop(ready.send(Err(error)));
                }
                (None, Some(mut round)) => {
                    round.failed(error);
                    Err(round)
                }
                (None, None) => return,
            },
            End::Lost(_) if shared.container_shell => {
                shared.exited(None);
                return;
            }
            End::Lost(reason) => Ok(reason),
        };
        let Live {
            channel,
            closed,
            ended,
            hosted,
            ..
        } = live;
        if hosted.is_some() {
            shared.retire();
        }
        drop((channel, ended, hosted));
        let mut size = None;
        let mut round = match lost {
            Err(round) => round,
            Ok(Some(reason)) => Round::start(&*shared, reason),
            Ok(None) => {
                let Some(reason) = pumping(&shared, &wake, &mut size, reconnect::lost(closed)).await else {
                    return;
                };
                Round::start(&*shared, reason)
            }
        };
        let mut paused = shared.paused.subscribe();
        live = loop {
            let dial = async {
                loop {
                    let _ = paused.wait_for(|p| !p).await;
                    tokio::select! {
                        biased;
                        _ = paused.changed() => continue,
                        live = round.next(&shared) => return live,
                    }
                }
            };
            let Some(mut live) = pumping(&shared, &wake, &mut size, dial).await else {
                return;
            };
            if live.hosted.as_ref().is_some_and(Hosted::gone) {
                shared.exited(None);
                return;
            }
            if *paused.borrow() {
                shared.retire();
                continue;
            }
            let switched = match shared.switch(&mut live, &mut size).await {
                None => return,
                Some(Ok(())) => shared.type_startup(&live, shared.manager.settings.timeouts.handshake).await,
                Some(Err(error)) => Err(error),
            };
            if *paused.borrow() {
                shared.retire();
                continue;
            }
            match switched {
                Ok(()) => break live,
                Err(ChannelError::Closed) if live.bootstrapped.is_some() => break live,
                Err(error) => {
                    shared.retire();
                    round.failed(ManagerError::Channel(error));
                }
            }
        };
        shared.paused.send_replace(false);
        if live.hosted.is_some() {
            pending = Some(round);
            continue;
        }
        shared.bound_plain(&live);
        shared.emit(SessionEvent::Reconnected);
    }
}

async fn pumping<T>(shared: &Shared, wake: &Notify, size: &mut Option<TermSize>, work: impl Future<Output = T>) -> Option<T> {
    tokio::pin!(work);
    loop {
        tokio::select! {
            done = &mut work => return Some(done),
            msg = next(&shared.outbound, wake) => match msg {
                None => return None,
                Some(Outbound::Bytes(_) | Outbound::Text(_)) => {}
                Some(Outbound::Resize(latest)) => *size = Some(latest),
            },
        }
    }
}

async fn connected(shared: &Shared, wake: &Notify, live: &mut Live, round: &mut Option<Round>, ready: &mut Option<Ready>) -> End {
    let step = {
        let mut writing = pin!(None);
        loop {
            let due = live.hosted.as_ref().map(Hosted::due);
            let msg = tokio::select! {
                biased;
                ended = &mut live.ended => break Step::Ended(ended.ok()),
                () = async {
                    let _ = live.closed.wait_for(Option::is_some).await;
                } => break Step::Lost,
                Some(_) = async {
                    match writing.as_mut().as_pin_mut() {
                        Some(write) => Some(write.await),
                        None => None,
                    }
                } => {
                    writing.set(None);
                    continue;
                }
                Some(hand) = async {
                    match &mut live.hosted {
                        Some(hosted) => match hosted.exit.take() {
                            Some(code) => Some(Hand::Exit(code)),
                            None => hosted.handed.recv().await,
                        },
                        None => None,
                    }
                } => match hand {
                    Hand::Replayed => {
                        attached(shared, &mut live.hosted, live.line, &live.shell, round, ready);
                        continue;
                    }
                    Hand::Exit(code) => break Step::Exit(code),
                    Hand::Broken => break Step::Broken,
                    _ => continue,
                },
                () = async {
                    match due {
                        Some(due) => tokio::time::sleep_until(due).await,
                        None => std::future::pending().await,
                    }
                } => {
                    if live.hosted.as_ref().is_some_and(|hosted| hosted.due() <= Instant::now()) {
                        break Step::Timeout;
                    }
                    continue;
                }
                msg = next(&shared.outbound, wake), if writing.is_none() => msg,
            };
            match msg.map(|msg| framed(&mut live.hosted, msg)) {
                None => break Step::Stop,
                Some(None) => {}
                Some(Some(msg)) => writing.set(Some(send(&live.channel, &live.shell.encoding, msg))),
            }
        }
    };
    let (replayed, exit) = match step {
        Step::Stop => return End::Stop,
        Step::Exit(code) => (false, Some(code)),
        _ => live.hosted.as_mut().map_or((false, None), Hosted::settle),
    };
    if replayed || exit.is_some() {
        attached(shared, &mut live.hosted, live.line, &live.shell, round, ready);
    }
    if let Some(code) = exit {
        return End::Exited(code);
    }
    let waiting = live.hosted.as_ref().is_some_and(|hosted| hosted.waiting.is_some());
    let alive = match step {
        Step::Ended(Some((reason, _))) => reason != CloseReason::TransportLost,
        _ => matches!(step, Step::Broken | Step::Timeout),
    } && live.closed.borrow().is_none();
    match step {
        Step::Timeout if waiting => End::Failed(ManagerError::Channel(ChannelError::Timeout)),
        _ if waiting => End::Failed(ManagerError::Channel(if alive { ChannelError::Closed } else { ChannelError::TransportLost })),
        Step::Ended(Some((_, status))) if alive && live.hosted.is_none() => End::Exited(status),
        _ if alive => End::Lost(Some(Disconnect::Io("session channel closed".to_owned()))),
        _ => End::Lost(None),
    }
}

async fn send(channel: &SessionChannel, encoding: &str, msg: Outbound) -> Result<(), ChannelError> {
    match msg {
        Outbound::Bytes(bytes) => channel.write(&bytes).await,
        Outbound::Text(text) => channel.write(&encoding::encode(encoding, &text)).await,
        Outbound::Resize(size) => resize(channel, size).await,
    }
}

async fn next(outbound: &OutboundRx, wake: &Notify) -> Option<Outbound> {
    loop {
        match outbound.try_recv() {
            TryRecv::Msg(msg) => return Some(msg),
            TryRecv::Closed => return None,
            TryRecv::Empty => wake.notified().await,
        }
    }
}

async fn resize(channel: &SessionChannel, size: TermSize) -> Result<(), ChannelError> {
    channel
        .resize(size.cols, size.rows, pixels(size.cols, size.cell_width), pixels(size.rows, size.cell_height))
        .await
}

fn pixels(cells: u16, cell: u16) -> u32 {
    u32::from(cells) * u32::from(cell)
}

#[cfg(test)]
pub(super) mod tests;
