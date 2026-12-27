//! Requests to any connected Linux host, for work that goes on without its management page.
//!
//! An agent answers `Busy` while another change is made on its server, so everything is asked again for ten seconds.
//! A line that is lost has thirty seconds to come back. A request that was under way then is asked again if it only
//! reads; whoever writes reads first what became of it, because an answer that did not arrive says nothing. The
//! monitor may learn that a line is gone a moment later than the request that was lost with it.
//!
//! What `follow` reads goes on by itself on its server. After a lost line it is read once more from its beginning.
//!
//! `Halt` carries no text of the refused request, only what the agent or the transport said about it. `text` has the words
//! for what does not depend on the request.
//!
//! Nothing is asked once `stop` says so, or once the app was locked since `generation`. Without `stop` only the lock
//! ends the work.

use crate::app::Core;
use crate::hosts::Hosts;
use crate::i18n::{Arg, Text};
use crate::manage::{Cause, FirewallView, Guarded, Refused, sync_pending};
use crate::monitor::Monitor;
use crate::route::Reason;
use rokan_core::collect::manage::{FirewallState, ManageError, ManageReply, ManageRequest, SshLink};
use rokan_core::ssh::{Line, ManageFault};
use serde::de::DeserializeOwned;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, watch};
use tokio::time::{Instant, sleep};
use uuid::Uuid;

pub(crate) const BUSY: Duration = Duration::from_secs(10);
const LOST: Duration = Duration::from_secs(30);
pub(crate) const PAUSE: Duration = Duration::from_secs(1);

pub(crate) fn ready(monitor: &Monitor, id: Uuid) -> Result<Line, Reason> {
    if monitor.windows(id) {
        return Err(Reason::Unsupported);
    }
    crate::route::ready(monitor, id)
}

pub(crate) enum Halt {
    Stopped,
    Lost(Uuid),
    Refused(Uuid, Refused),
}

#[derive(Clone)]
pub(crate) struct Talk {
    pub(crate) core: Arc<Core>,
    pub(crate) monitor: Arc<Monitor>,
    pub(crate) generation: Option<u64>,
    pub(crate) stop: Option<watch::Receiver<bool>>,
}

pub(crate) struct Patience {
    until: Instant,
    turns: u32,
}

impl Patience {
    pub(crate) fn new() -> Self {
        Self {
            until: Instant::now() + BUSY,
            turns: 2,
        }
    }

    pub(crate) async fn busy(&self, refused: &Refused) -> bool {
        let wait = busy(refused) && Instant::now() < self.until;
        if wait {
            sleep(PAUSE).await;
        }
        wait
    }

    pub(crate) fn turn(&mut self) -> bool {
        self.turns -= 1;
        self.turns > 0
    }
}

pub(crate) fn busy(refused: &Refused) -> bool {
    matches!(refused.cause, Cause::Fault(ManageFault::Busy) | Cause::Agent(ManageError::Busy))
}

pub(crate) fn unsure(refused: &Refused) -> bool {
    use ManageError as E;
    match &refused.cause {
        Cause::Stopped => true,
        Cause::Fault(fault) => matches!(fault, ManageFault::Timeout | ManageFault::Unavailable),
        Cause::Agent(error) => matches!(error, E::Timeout | E::Failed { .. } | E::Listen { .. } | E::RevertFailed { .. }),
    }
}

impl Halt {
    pub(crate) fn text(&self, hosts: &Hosts) -> Option<Text> {
        let (id, key, host) = match self {
            Self::Stopped => return Some(Text::new("talk-cancelled")),
            Self::Lost(host) => ("talk-lost", "name", host),
            Self::Refused(host, _) if self.outdated() => ("route-needs-update", "host", host),
            Self::Refused(host, refused) if busy(refused) => ("talk-busy", "name", host),
            Self::Refused(host, refused) => match refused.cause {
                Cause::Fault(ManageFault::Timeout) | Cause::Agent(ManageError::Timeout) => ("talk-timeout", "name", host),
                Cause::Fault(ManageFault::Unavailable) | Cause::Stopped => ("talk-no-connection", "name", host),
                _ => return None,
            },
        };
        Some(Text::new(id).arg(key, Arg::Str(hosts.name(*host))))
    }

    pub(crate) fn outdated(&self) -> bool {
        matches!(self, Self::Refused(_, refused) if matches!(refused.cause, Cause::Fault(ManageFault::Invalid | ManageFault::NeedsUpdate)))
    }

    pub(crate) fn unread(&self) -> bool {
        match self {
            Self::Stopped | Self::Lost(_) => true,
            Self::Refused(_, refused) => matches!(
                refused.cause,
                Cause::Stopped | Cause::Fault(ManageFault::Timeout | ManageFault::Unavailable) | Cause::Agent(ManageError::Timeout)
            ),
        }
    }
}

impl Talk {
    fn current(&self, host: Uuid, line: Line) -> bool {
        self.core.unlocked() == self.generation && !self.stopped() && self.monitor.management(host).is_some_and(|(now, _)| now == line)
    }

    pub(crate) fn stopped(&self) -> bool {
        self.stop.as_ref().is_some_and(|stop| *stop.borrow())
    }

    pub(crate) async fn pause(&self, time: Duration) -> Result<(), Halt> {
        self.unless_stopped(sleep(time)).await
    }

    async fn unless_stopped<T>(&self, work: impl Future<Output = T>) -> Result<T, Halt> {
        let stopped = async {
            match self.stop.clone() {
                Some(mut stop) => stop.wait_for(|stop| *stop).await.is_ok(),
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            true = stopped => Err(Halt::Stopped),
            done = work => Ok(done),
        }
    }

    pub(crate) async fn line(&self, host: Uuid) -> Result<Line, Halt> {
        let until = Instant::now() + LOST;
        loop {
            if self.stopped() || self.core.unlocked() != self.generation {
                return Err(Halt::Stopped);
            }
            match ready(&self.monitor, host) {
                Ok(line) => return Ok(line),
                Err(_) if Instant::now() < until => self.monitor.probe_management(host),
                Err(_) => return Err(Halt::Lost(host)),
            }
            self.pause(PAUSE).await?;
        }
    }

    pub(crate) async fn guarded<T>(&self, host: Uuid, line: Line, act: impl AsyncFnOnce(Guarded<'_>) -> T) -> T {
        let current = || self.current(host, line);
        act(Guarded {
            core: &self.core,
            monitor: &self.monitor,
            host,
            line,
            current: &current,
        })
        .await
    }

    pub(crate) async fn cut(&self, host: Uuid, line: Line, refused: &Refused) -> bool {
        if matches!(refused.cause, Cause::Fault(ManageFault::Unavailable)) {
            sleep(PAUSE).await;
        }
        matches!(refused.cause, Cause::Stopped | Cause::Fault(ManageFault::Unavailable | ManageFault::Timeout)) && !self.current(host, line)
    }

    pub(crate) async fn ask<T: DeserializeOwned>(&self, host: Uuid, request: ManageRequest) -> Result<T, Halt> {
        let patience = Patience::new();
        loop {
            let line = self.line(host).await?;
            let refused = match self.guarded(host, line, async |guarded| guarded.write(request.clone()).await).await {
                Ok(data) => return Ok(data),
                Err(refused) => refused,
            };
            if !patience.busy(&refused).await && !self.cut(host, line, &refused).await {
                return Err(Halt::Refused(host, refused));
            }
        }
    }

    pub(crate) async fn follow<T: DeserializeOwned, E>(
        &self,
        host: Uuid,
        request: ManageRequest,
        mut read: impl FnMut(T) -> Result<Option<E>, ManageError>,
    ) -> Result<E, Halt> {
        let mut patience = Patience::new();
        loop {
            let line = self.line(host).await?;
            let refused = match self.unless_stopped(self.stream(host, line, request.clone(), &mut read)).await? {
                Ok(end) => return Ok(end),
                Err(cause) => Refused::new(cause),
            };
            let silent = matches!(refused.cause, Cause::Fault(_)) && unsure(&refused);
            if !self.cut(host, line, &refused).await && !(silent && patience.turn()) {
                return Err(Halt::Refused(host, refused));
            }
        }
    }

    async fn stream<T: DeserializeOwned, E>(
        &self,
        host: Uuid,
        line: Line,
        request: ManageRequest,
        read: &mut impl FnMut(T) -> Result<Option<E>, ManageError>,
    ) -> Result<E, Cause> {
        let (chunks, mut frames) = mpsc::channel(4);
        let transfer = self.core.backend.manage(host, line, request, Some(chunks));
        let end = async {
            while let Some(frame) = frames.recv().await {
                match ManageReply::decode(&frame).map_err(Cause::Agent)? {
                    ManageReply::Error(error) => return Err(Cause::Agent(error)),
                    ManageReply::Data { data, .. } => {
                        if let Some(end) = read(data).map_err(Cause::Agent)? {
                            return Ok(Some(end));
                        }
                    }
                }
            }
            Ok(None)
        };
        tokio::pin!(transfer, end);
        let (reply, end) = tokio::select! {
            biased;
            end = &mut end => (None, end?),
            reply = &mut transfer => (Some(reply), end.await?),
        };
        match (end, reply) {
            (Some(end), _) => Ok(end),
            (None, Some(Err(fault))) => Err(Cause::Fault(fault)),
            (None, _) => Err(Cause::Fault(ManageFault::Unavailable)),
        }
    }

    pub(crate) async fn link(&self, host: Uuid) -> Result<Option<SshLink>, Halt> {
        let line = self.line(host).await?;
        Ok(self.core.backend.ssh_link(host, line).await)
    }

    pub(crate) async fn firewall(&self, host: Uuid) -> Result<FirewallView, Halt> {
        let link = self.link(host).await?;
        let port = link.as_ref().map(|link| link.port);
        let monitor = &self.monitor;
        let previous = monitor.pending_firewall(host);
        let state: FirewallState = self.ask(host, ManageRequest::FirewallState { link }).await?;
        sync_pending(monitor, host, previous, &state);
        Ok(FirewallView::new(state, port))
    }
}
