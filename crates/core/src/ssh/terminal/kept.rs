//! Attach a UTF-8 terminal to a rokan-agent holder over exec without a PTY.
//! The session name is its UUID in lowercase simple form. The caller enforces one
//! local attachment per session. See rokan_collect::session for framing.
//!
//! Only Open::New may start a session or fall back permanently to a plain shell.
//! Fall back only on an explicit incompatibility or refusal, never an ambiguous
//! failure. Trust pre-header nonzero status only on remote close. Wait for close
//! on version mismatch so the fallback works with MaxSessions 1. Attach and retry
//! must reject a new header before feeding data or writing input. Gone is final.
//!
//! Ignore stderr and bounded pre-header noise. Require HELLO first. Only a fresh
//! session gets optional RUN before SIZE and startup INPUT afterwards. Reattach
//! drops queued keys and sends the latest size. Gate every replay step by generation.
//! The sink bounds control traffic by reporting only the first REPLAYED. Later
//! replays still need idle and absolute deadlines: nested REPLAY cannot extend the
//! absolute limit. A queued EXIT wins even over a failed handshake write. A replay
//! already completed before disconnect counts as a bind before reconnecting.
//! Keeping(On) precedes Bound and callbacks may run before open returns.
//! Never expose noise, stderr, frames or RUN in diagnostics.

use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use rokan_collect::session::{self, Hello, Opened};
use rokan_ssh::channel::{ChannelError, ChannelEvent, ChannelOwner, CloseReason, SessionChannel};
use rokan_term::session::{Outbound, OutboundRx, Replay, Terminal};
use tokio::sync::{mpsc, oneshot};
use tokio::time::Instant;
use uuid::Uuid;

use super::super::encoding;
use super::super::manager::{Entry, Route, again};
use super::super::reconnect::Link;
use super::super::reconnect::Round;
use super::super::windows::refuse_sh;
use super::super::{ConnectionManager, Line, ManagerError, Mode};
use super::{Ended, Keeping, Live, Open, Ready, SessionEvent, Shared, Shell, SshTerminal};
use crate::shell;

#[cfg(not(test))]
pub(super) const REPLAY_IDLE: Duration = Duration::from_secs(30);
#[cfg(test)]
pub(super) const REPLAY_IDLE: Duration = Duration::from_secs(1);
#[cfg(not(test))]
pub(super) const REPLAY_LIMIT: Duration = Duration::from_secs(300);
#[cfg(test)]
pub(super) const REPLAY_LIMIT: Duration = Duration::from_secs(3);

pub(in crate::ssh) struct Hosted {
    pub(in crate::ssh) handed: mpsc::UnboundedReceiver<Hand>,
    last: Arc<Mutex<(Instant, Option<Instant>)>>,
    pub(super) exit: Option<Option<u32>>,
    opened: Option<Opened>,
    integrated: bool,
    pub(super) waiting: Option<Instant>,
    sent: Option<(u16, u16)>,
}

pub(in crate::ssh) enum Hand {
    Opened(Opened),
    Hello,
    Version,
    Replayed,
    Exit(Option<u32>),
    Broken,
}

struct Wire {
    target: Option<(Arc<Shared>, u64)>,
    name: String,
    hand: mpsc::UnboundedSender<Hand>,
    last: Arc<Mutex<(Instant, Option<Instant>)>>,
    head: Option<Vec<u8>>,
    decoder: session::Decoder,
    new: bool,
    hello: bool,
    began: Option<Instant>,
    replayed: bool,
    stopped: bool,
    status: Option<u32>,
    done: Option<oneshot::Sender<(CloseReason, Option<u32>)>>,
}

impl Shared {
    pub(super) async fn kept(self: &Arc<Self>, open: Open, startup_once: Option<&str>) -> Result<Option<Live>, ManagerError> {
        match self.attach(Mode::Interactive, open == Open::New).await? {
            Ok(live) if live.hosted.as_ref().is_some_and(Hosted::gone) => {
                self.exited(None);
                Err(ManagerError::Channel(ChannelError::Closed))
            }
            Ok(mut live) => {
                let handshake = match open {
                    Open::Attach => self.switch(&mut live, &mut None).await.unwrap_or(Err(ChannelError::Closed)),
                    Open::New => {
                        live.append_startup(startup_once);
                        self.handshake(&mut live).await
                    }
                };
                handshake.map(|()| Some(live)).map_err(|error| {
                    self.retire();
                    ManagerError::Channel(error)
                })
            }
            Err(reason) => {
                self.emit(SessionEvent::Keeping(reason));
                if open == Open::Attach {
                    return Err(ManagerError::Channel(ChannelError::Closed));
                }
                self.keep.store(false, Ordering::Relaxed);
                Ok(None)
            }
        }
    }

    pub(super) async fn attach(self: &Arc<Self>, mode: Mode, new: bool) -> Result<Result<Live, Keeping>, ManagerError> {
        let generation = self.generation();
        let name = self.session.simple().to_string();
        let command = session::attach(&name, new).ok_or(ManagerError::Channel(ChannelError::Closed))?;
        let (shared, owner) = (self.clone(), ChannelOwner::Terminal(self.session));
        let open = move |route: &Route, entry: Arc<Entry>| {
            let (options, shell, line) = (route.options.clone(), route.shell(), Line(entry.id));
            async move {
                refuse_sh(&entry)?;
                if !encoding::is_utf8(&options.encoding) {
                    return Ok(None);
                }
                let mut tried = 0;
                loop {
                    let (sink, ended, hosted) = wire(Some((shared.clone(), generation)), name.clone(), new);
                    let opened = entry.transport.open_session(owner, None, Some(command.clone()), sink).await;
                    if let Some(wait) = again(&entry, &mut tried, &opened) {
                        tokio::time::sleep(wait).await;
                        continue;
                    }
                    return opened.map(|channel| Some((channel, ended, hosted, options, shell, line)));
                }
            }
        };
        let ((channel, mut ended, mut hosted, options, shell, line), closed) = match self.manager.open_on(self.connection, None, mode, false, open).await {
            Ok((Some(opened), closed)) => (opened, closed),
            Ok((None, _)) => return Ok(Err(Keeping::Encoding)),
            Err(ManagerError::Channel(ChannelError::Rejected(_))) => {
                log::warn!(target: "ssh.channel", "kept session unavailable conn={}", self.connection);
                return Ok(Err(Keeping::Failed));
            }
            Err(ManagerError::Channel(error)) => {
                log::error!(target: "ssh.channel", "kept session open failed conn={} reason={error}", self.connection);
                return Err(ManagerError::Channel(error));
            }
            Err(error) => return Err(error),
        };
        let deadline = Instant::now() + self.manager.settings.timeouts.handshake;
        let greeted = greeted(&channel, &mut ended, &mut hosted, deadline).await;
        if !matches!(greeted, Ok(Ok(()))) {
            self.retire();
        }
        if let Err(reason) = greeted? {
            return Ok(Err(reason));
        }
        hosted.integrated = options.shell_integration;
        let startup = match new && !options.startup.is_empty() {
            true => format!("{}\r", options.startup).into_bytes(),
            false => Vec::new(),
        };
        Ok(Ok(Live {
            channel,
            closed,
            ended,
            line,
            shell,
            startup,
            generation,
            bootstrapped: None,
            hosted: Some(hosted),
        }))
    }

    pub(super) async fn handshake(&self, live: &mut Live) -> Result<(), ChannelError> {
        let Some(hosted) = &mut live.hosted else {
            return Ok(());
        };
        let fresh = hosted.opened == Some(Opened::New);
        let size = self.terminal.size();
        let mut frames = Vec::new();
        if fresh && hosted.integrated {
            session::encode(session::RUN, shell::remote_command().as_bytes(), &mut frames);
        }
        session::encode(session::SIZE, &session::size(size.cols, size.rows), &mut frames);
        if fresh {
            input(&live.startup, &mut frames);
        }
        hosted.sent = Some((size.cols, size.rows));
        hosted.last.lock().unwrap_or_else(PoisonError::into_inner).0 = Instant::now();
        hosted.waiting = Some(Instant::now() + REPLAY_LIMIT);
        let limit = self.manager.settings.timeouts.handshake;
        let written = tokio::time::timeout(limit, live.channel.write(&frames))
            .await
            .unwrap_or(Err(ChannelError::Timeout));
        if written.is_err()
            && let (_, Some(code)) = hosted.settle()
        {
            hosted.exit = Some(code);
            return Ok(());
        }
        written
    }
}

impl Hosted {
    pub(in crate::ssh) fn gone(&self) -> bool {
        self.opened == Some(Opened::Gone)
    }

    pub(super) fn due(&self) -> Instant {
        let (last, began) = *self.last.lock().unwrap_or_else(PoisonError::into_inner);
        match self.waiting.or(began.map(|began| began + REPLAY_LIMIT)) {
            Some(cap) => (last + REPLAY_IDLE).min(cap),
            None => Instant::now() + REPLAY_IDLE,
        }
    }

    pub(super) fn settle(&mut self) -> (bool, Option<Option<u32>>) {
        let mut replayed = false;
        if let Some(code) = self.exit.take() {
            return (replayed, Some(code));
        }
        while let Ok(hand) = self.handed.try_recv() {
            match hand {
                Hand::Replayed => replayed = true,
                Hand::Exit(code) => return (replayed, Some(code)),
                _ => {}
            }
        }
        (replayed, None)
    }
}

pub(in crate::ssh) fn wire(target: Option<(Arc<Shared>, u64)>, name: String, new: bool) -> (Box<dyn FnMut(ChannelEvent) + Send>, Ended, Hosted) {
    let (done, ended) = oneshot::channel();
    let (hand, handed) = mpsc::unbounded_channel();
    let last = Arc::new(Mutex::new((Instant::now(), None)));
    let mut wire = Wire {
        target,
        name,
        hand,
        last: last.clone(),
        head: Some(Vec::new()),
        decoder: session::Decoder::default(),
        new,
        hello: false,
        began: None,
        replayed: false,
        stopped: false,
        status: None,
        done: Some(done),
    };
    let hosted = Hosted {
        handed,
        last,
        exit: None,
        opened: None,
        integrated: false,
        waiting: None,
        sent: None,
    };
    (Box::new(move |event| wire.event(event)), ended, hosted)
}

impl Wire {
    fn event(&mut self, event: ChannelEvent) {
        match event {
            ChannelEvent::Data(bytes) => self.data(&bytes),
            ChannelEvent::ExitStatus(code) => self.status = Some(code),
            ChannelEvent::ExitSignal(_) => self.status = None,
            ChannelEvent::Closed(reason) => {
                if let Some(done) = self.done.take() {
                    let _ = done.send((reason, self.status));
                }
            }
            ChannelEvent::Stderr(_) | ChannelEvent::Eof => {}
        }
    }

    fn data(&mut self, bytes: &[u8]) {
        if self.stopped {
            return;
        }
        match &mut self.head {
            Some(head) => {
                head.extend_from_slice(bytes);
                match session::opened(head, &self.name) {
                    Some((opened, through)) => {
                        let _ = self.hand.send(Hand::Opened(opened));
                        if opened == Opened::New && !self.new {
                            return self.stop(Hand::Broken);
                        }
                        self.decoder.push(&head[through..]);
                        self.head = None;
                    }
                    None if head.len() >= session::LIMIT => return self.stop(Hand::Broken),
                    None => return,
                }
            }
            None => self.decoder.push(bytes),
        }
        let mut seen = false;
        while !self.stopped {
            match self.decoder.frame() {
                Ok(Some((kind, payload))) => {
                    seen = true;
                    self.frame(kind, &payload);
                }
                Ok(None) => break,
                Err(session::TooLong) => self.stop(Hand::Broken),
            }
        }
        if seen {
            *self.last.lock().unwrap_or_else(PoisonError::into_inner) = (Instant::now(), self.began);
        }
    }

    fn frame(&mut self, kind: u8, payload: &[u8]) {
        if !self.hello {
            return match (kind, Hello::parse(payload)) {
                (session::HELLO, Some(hello)) if hello.protocol == session::PROTOCOL => {
                    self.hello = true;
                    let _ = self.hand.send(Hand::Hello);
                }
                (session::HELLO, Some(_)) => self.stop(Hand::Version),
                _ => self.stop(Hand::Broken),
            };
        }
        match (kind, session::sized(payload)) {
            (session::REPLAY, Some((cols, rows))) => {
                self.began.get_or_insert_with(Instant::now);
                self.apply(|terminal| {
                    terminal.replay(Replay::Begin { cols, rows });
                    terminal.feed(&payload[4..]);
                });
            }
            (session::REPLAY, None) => self.stop(Hand::Broken),
            (session::DATA, _) => self.apply(|terminal| terminal.feed(payload)),
            (session::RESIZE, Some((cols, rows))) if self.began.is_some() => self.apply(|terminal| terminal.replay(Replay::Resize { cols, rows })),
            (session::REPLAYED, _) if self.began.is_some() => {
                self.began = None;
                self.apply(|terminal| terminal.replay(Replay::End));
                if !std::mem::replace(&mut self.replayed, true) {
                    let _ = self.hand.send(Hand::Replayed);
                }
            }
            (session::EXIT, _) => {
                if self.began.is_some() {
                    self.apply(|terminal| terminal.replay(Replay::End));
                }
                self.stop(Hand::Exit(session::exit(payload).and_then(|code| u32::try_from(code).ok())));
            }
            _ => {}
        }
    }

    fn apply(&self, step: impl Fn(&Terminal)) {
        if let Some((shared, generation)) = &self.target {
            shared.apply(*generation, step);
        }
    }

    fn stop(&mut self, hand: Hand) {
        (self.stopped, self.head, self.decoder) = (true, None, session::Decoder::default());
        let _ = self.hand.send(hand);
    }
}

pub(in crate::ssh) async fn greeted(
    channel: &SessionChannel,
    ended: &mut Ended,
    hosted: &mut Hosted,
    deadline: Instant,
) -> Result<Result<(), Keeping>, ManagerError> {
    loop {
        tokio::select! {
            biased;
            Some(hand) = hosted.handed.recv() => match hand {
                Hand::Opened(opened) => {
                    hosted.opened = Some(opened);
                    if opened == Opened::Gone {
                        return Ok(Ok(()));
                    }
                }
                Hand::Hello => return Ok(Ok(())),
                Hand::Version => {
                    let closing = async {
                        channel.eof().await;
                        (&mut *ended).await
                    };
                    return match tokio::time::timeout_at(deadline, closing).await {
                        Ok(Ok((CloseReason::Remote, _))) => Ok(Err(Keeping::Version)),
                        Ok(Ok((CloseReason::TransportLost, _)) | Err(_)) => Err(ManagerError::Channel(ChannelError::TransportLost)),
                        Ok(Ok(_)) => Err(ManagerError::Channel(ChannelError::Closed)),
                        Err(_) => Err(ManagerError::Channel(ChannelError::Timeout)),
                    };
                }
                _ => return Err(ManagerError::Channel(ChannelError::Closed)),
            },
            ended = &mut *ended => return match (hosted.opened, ended) {
                (None, Ok((CloseReason::Remote, Some(126 | 127)))) => Ok(Err(Keeping::NoAgent)),
                (None, Ok((CloseReason::Remote, Some(2)))) => Ok(Err(Keeping::Version)),
                (None, Ok((CloseReason::Remote, Some(1..)))) => Ok(Err(Keeping::Failed)),
                (_, Ok((CloseReason::TransportLost, _)) | Err(_)) => Err(ManagerError::Channel(ChannelError::TransportLost)),
                _ => Err(ManagerError::Channel(ChannelError::Closed)),
            },
            () = tokio::time::sleep_until(deadline) => return Err(ManagerError::Channel(ChannelError::Timeout)),
        }
    }
}

impl ConnectionManager {
    pub async fn open_kept_terminal(
        self: &Arc<Self>,
        connection: Uuid,
        session: Uuid,
        open: Open,
        terminal: Arc<Terminal>,
        outbound: OutboundRx,
        events: Box<dyn Fn(SessionEvent) + Send + Sync>,
    ) -> Result<SshTerminal, ManagerError> {
        self.open_terminal_with(connection, session, Some(open), None, (terminal, outbound), events)
            .await
    }
}

pub(super) fn attached(shared: &Shared, hosted: &mut Option<Hosted>, line: Line, shell: &Shell, round: &mut Option<Round>, ready: &mut Option<Ready>) {
    if hosted.as_mut().and_then(|hosted| hosted.waiting.take()).is_none() {
        return;
    }
    shared.emit(SessionEvent::Keeping(Keeping::On));
    shared.bound(line, shell);
    if round.take().is_some() {
        shared.emit(SessionEvent::Reconnected);
    }
    if let Some(ready) = ready.take() {
        let _ = ready.send(Ok(None));
    }
}

pub(super) fn framed(hosted: &mut Option<Hosted>, msg: Outbound) -> Option<Outbound> {
    let Some(hosted) = hosted else {
        return Some(msg);
    };
    let mut frames = Vec::new();
    match msg {
        Outbound::Bytes(bytes) | Outbound::Text(bytes) => input(&bytes, &mut frames),
        Outbound::Resize(size) => {
            if hosted.sent.replace((size.cols, size.rows)) == Some((size.cols, size.rows)) {
                return None;
            }
            session::encode(session::SIZE, &session::size(size.cols, size.rows), &mut frames);
        }
    }
    Some(Outbound::Bytes(frames))
}

fn input(bytes: &[u8], frames: &mut Vec<u8>) {
    for chunk in bytes.chunks(session::LIMIT) {
        session::encode(session::INPUT, chunk, frames);
    }
}
