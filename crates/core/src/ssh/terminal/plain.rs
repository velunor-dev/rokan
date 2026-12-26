//! Plain SSH PTYs, startup input and shell integration.
//!
//! Keep decoders separate per stream and channel. Finish on EOF only, since a
//! transport loss can cut a character short. Encode text but preserve protocol bytes.
//! Type startup as shell input before queued keys. A one-time command follows the
//! configured command on the initial open only. A failed write may have sent a prefix.
//!
//! Keep a bootstrap channel closed during startup or switch resize so the exit
//! handler can report the early-exit note before the terminal exits.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use rokan_ssh::channel::{ChannelError, ChannelEvent, ChannelOwner, PtyRequest};
use rokan_term::session::{OutboundRx, Terminal};
use tokio::sync::{oneshot, watch};
use tokio::time::Instant;
use uuid::Uuid;

use super::super::encoding::{self, Decoder};
use super::super::reconnect::Link;
use super::super::{ConnectionManager, ManagerError, Mode};
use super::Live;
use super::{SessionEvent, Shared, SshTerminal, pixels};
use crate::connections::ConnectionOptions;
use crate::shell;

impl Live {
    pub(super) fn append_startup(&mut self, command: Option<&str>) {
        if let Some(command) = command.filter(|s| !s.is_empty()) {
            self.startup
                .extend_from_slice(&encoding::encode(&self.shell.encoding, format!("{command}\r").as_bytes()));
        }
    }
}

impl Link for Shared {
    type Live = Live;

    fn connection(&self) -> Uuid {
        self.connection
    }

    fn manager(&self) -> &Arc<ConnectionManager> {
        &self.manager
    }

    fn control(&self) -> &watch::Sender<()> {
        &self.reconnect
    }

    fn emit(&self, event: SessionEvent) {
        self.gate.pass(|| (self.events)(event));
    }

    async fn open(self: &Arc<Self>, mode: Mode) -> Result<Live, ManagerError> {
        if self.keep.load(Ordering::Relaxed) {
            return self.attach(mode, false).await?.map_err(|_| ManagerError::Channel(ChannelError::Closed));
        }
        let size = self.terminal.size();
        let generation = self.generation();
        let shared = self.clone();
        let shell = move |options: &ConnectionOptions, refused: bool| {
            let pty = PtyRequest {
                term: "xterm-256color".to_owned(),
                cols: size.cols,
                rows: size.rows,
                width_px: pixels(size.cols, size.cell_width),
                height_px: pixels(size.rows, size.cell_height),
                utf8: encoding::is_utf8(&options.encoding),
            };
            let (done, ended) = oneshot::channel();
            let (mut done, mut status) = (Some(done), None);
            let (mut stdout, mut stderr) = (Decoder::new(&options.encoding), Decoder::new(&options.encoding));
            let (shared, mut notice) = (shared.clone(), refused.then_some(shell::REFUSED));
            let sink: Box<dyn FnMut(ChannelEvent) + Send> = Box::new(move |event| {
                if matches!(event, ChannelEvent::Data(_) | ChannelEvent::Stderr(_))
                    && let Some(notice) = notice.take()
                {
                    shared.received(generation, notice.as_bytes());
                }
                match event {
                    ChannelEvent::Data(bytes) => shared.received(generation, &stdout.decode(&bytes)),
                    ChannelEvent::Stderr(bytes) => shared.received(generation, &stderr.decode(&bytes)),
                    ChannelEvent::ExitStatus(code) => status = Some(code),
                    ChannelEvent::ExitSignal(_) => status = None,
                    ChannelEvent::Eof => {
                        shared.received(generation, &stdout.finish());
                        shared.received(generation, &stderr.finish());
                    }
                    ChannelEvent::Closed(reason) => {
                        if let Some(done) = done.take() {
                            let _ = done.send((reason, status));
                        }
                    }
                }
            });
            (pty, sink, (ended, options.shell_integration && !refused))
        };
        let owner = ChannelOwner::Terminal(self.session);
        let (channel, closed, (options, shell), line, (ended, bootstrap)) = self.manager.open_shell(self.connection, mode, owner, shell).await?;
        let startup = match options.startup.is_empty() {
            true => Vec::new(),
            false => encoding::encode(&options.encoding, format!("{}\r", options.startup).as_bytes()).into_owned(),
        };
        Ok(Live {
            channel,
            closed,
            ended,
            line,
            shell,
            startup,
            generation,
            bootstrapped: bootstrap.then(Instant::now),
            hosted: None,
        })
    }
}

impl Shared {
    pub(super) async fn type_startup(&self, live: &Live, limit: Duration) -> Result<(), ChannelError> {
        if live.startup.is_empty() {
            return Ok(());
        }
        let typed = tokio::time::timeout(limit, live.channel.write(&live.startup)).await;
        typed.unwrap_or(Err(ChannelError::Timeout))
    }

    pub(super) async fn plain(self: &Arc<Self>, startup_once: Option<&str>) -> Result<Live, ManagerError> {
        let mut live = self.open(Mode::Interactive).await?;
        live.append_startup(startup_once);
        match self.type_startup(&live, self.manager.settings.timeouts.handshake).await {
            Ok(()) => Ok(live),
            Err(ChannelError::Closed) if live.bootstrapped.is_some() => Ok(live),
            Err(error) => {
                self.retire();
                Err(ManagerError::Channel(error))
            }
        }
    }
}

impl ConnectionManager {
    pub async fn open_terminal(
        self: &Arc<Self>,
        connection: Uuid,
        session: Uuid,
        terminal: Arc<Terminal>,
        outbound: OutboundRx,
        events: Box<dyn Fn(SessionEvent) + Send + Sync>,
    ) -> Result<SshTerminal, ManagerError> {
        self.open_terminal_with(connection, session, None, None, (terminal, outbound), events).await
    }
}
