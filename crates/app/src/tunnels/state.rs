//! What the two servers say about themselves, and how they are asked.
//!
//! An agent answers `Busy` while another change is made on its server, so everything is asked again for ten seconds.
//! A line that is lost has thirty seconds to come back. A request that was under way then is asked again if it only
//! reads; whoever writes reads first what became of it, because an answer that did not arrive says nothing. That write
//! may still be under way, and the list does not wait for it. `settle` does, because it needs the same lock. The
//! monitor may learn that a line is gone a moment later than the request that was lost with it.
//!
//! `tunnels` stops where another server than the one the plan was made for answers. Without the other server nothing is
//! asked that would give this one a key.
//!
//! An installation goes on by itself on its server, whoever began it and whatever becomes of the line. So it is followed
//! where it is found, and `install` returns what it ended with.
//!
//! `Halt` carries no text of the refused request, only what the agent or the transport said about it.
//!
//! `Talk::stop` is missing while a run is undone, because the user is not to stop that. A name that no agent asks for
//! is one that this server cannot resolve.

use super::Inner;
use super::flow::port_text;
use super::form::Failing;
use crate::i18n::{Arg, Text};
use crate::manage::{Cause, FirewallView, Guarded, ManageFailure, Refused, Tail, fault_key, sync_pending};
use crate::route::ready;
use rokan_core::collect::manage::{FirewallState, Listener, ManageError, ManageReply, ManageRequest, Package, PackageAction, SshLink};
use rokan_core::collect::sites::{InstallChunk, InstallFailure};
use rokan_core::collect::tunnel::{ListenFault, PublicKey, TunnelOffer, TunnelState, is_host};
use rokan_core::ssh::{Line, ManageFault};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, watch};
use tokio::time::{Instant, sleep};
use uuid::Uuid;

pub(super) const BUSY: Duration = Duration::from_secs(10);
const LOST: Duration = Duration::from_secs(30);
pub(super) const PAUSE: Duration = Duration::from_secs(1);

pub(super) struct Facts {
    pub(super) offer: Option<TunnelOffer>,
    pub(super) listeners: Vec<Listener>,
    pub(super) tunnels: TunnelState,
    pub(super) firewall: FirewallView,
}

pub(super) enum Halt {
    Stopped,
    Changed,
    Lost(Uuid),
    Reverted(Uuid, bool),
    Told(Text),
    Printed(Text, String),
    Refused(Uuid, Refused),
}

#[derive(Clone)]
pub(super) struct Talk {
    pub(super) inner: Arc<Inner>,
    pub(super) generation: Option<u64>,
    pub(super) dialog: u64,
    pub(super) stop: Option<watch::Receiver<bool>>,
}

pub(super) struct Patience {
    until: Instant,
    turns: u32,
}

impl Patience {
    pub(super) fn new() -> Self {
        Self {
            until: Instant::now() + BUSY,
            turns: 2,
        }
    }

    pub(super) async fn busy(&self, refused: &Refused) -> bool {
        let wait = busy(refused) && Instant::now() < self.until;
        if wait {
            sleep(PAUSE).await;
        }
        wait
    }

    pub(super) fn turn(&mut self) -> bool {
        self.turns -= 1;
        self.turns > 0
    }
}

pub(super) fn busy(refused: &Refused) -> bool {
    matches!(refused.cause, Cause::Fault(ManageFault::Busy) | Cause::Agent(ManageError::Busy))
}

pub(super) fn unsure(refused: &Refused) -> bool {
    use ManageError as E;
    match &refused.cause {
        Cause::Stopped => true,
        Cause::Fault(fault) => matches!(fault, ManageFault::Timeout | ManageFault::Unavailable),
        Cause::Agent(error) => matches!(error, E::Timeout | E::Failed { .. } | E::Listen { .. } | E::RevertFailed { .. }),
    }
}

pub(super) fn deaf(fault: ListenFault, name: String, port: String) -> Text {
    let id = match fault {
        ListenFault::PortInUse => "tunnel-port-taken",
        ListenFault::Failed => "tunnel-port-failed",
    };
    Text::new(id).arg("name", Arg::Str(name)).arg("port", Arg::Str(port))
}

impl Halt {
    pub(super) fn outdated(&self) -> bool {
        matches!(self, Self::Refused(_, refused) if matches!(refused.cause, Cause::Fault(ManageFault::Invalid | ManageFault::NeedsUpdate)))
    }

    pub(super) fn unread(&self) -> bool {
        match self {
            Self::Stopped | Self::Lost(_) => true,
            Self::Refused(_, refused) => matches!(
                refused.cause,
                Cause::Stopped | Cause::Fault(ManageFault::Timeout | ManageFault::Unavailable) | Cause::Agent(ManageError::Timeout)
            ),
            _ => false,
        }
    }

    pub(super) fn failing(&self) -> Failing {
        match self {
            _ if self.outdated() => Failing::Outdated,
            Self::Refused(_, refused) if busy(refused) => Failing::Passing,
            _ if self.unread() => Failing::Passing,
            _ => Failing::Refused,
        }
    }

    pub(super) fn explain(self, inner: &Inner) -> (Text, Option<String>) {
        let about = |id, key, host| Text::new(id).arg(key, Arg::Str(inner.hosts.name(host)));
        let outdated = self.outdated();
        match self {
            Self::Stopped => (Text::new("tunnel-cancelled"), None),
            Self::Changed => (Text::new("tunnel-changed"), None),
            Self::Lost(host) => (about("tunnel-lost", "name", host), None),
            Self::Told(reason) => (reason, None),
            Self::Printed(reason, output) => (reason, Some(output).filter(|output| !output.is_empty())),
            Self::Reverted(_, true) => (Text::new("manage-firewall-reverted-others"), None),
            Self::Reverted(host, false) => (about("tunnel-reverted", "name", host), None),
            Self::Refused(host, _) if outdated => (about("route-needs-update", "host", host), None),
            Self::Refused(host, refused) if busy(&refused) => (about("tunnel-busy", "name", host), None),
            Self::Refused(
                host,
                Refused {
                    cause: Cause::Fault(ManageFault::Timeout) | Cause::Agent(ManageError::Timeout),
                    ..
                },
            ) => (about("tunnel-timeout", "name", host), None),
            Self::Refused(
                host,
                Refused {
                    cause: Cause::Fault(ManageFault::Unavailable) | Cause::Stopped,
                    ..
                },
            ) => (about("tunnel-no-connection", "name", host), None),
            Self::Refused(_, refused) if refused.guarded() => match refused.explain() {
                (ManageFailure::Diagnostic { detail, .. }, text) => (text, Some(detail)),
                (_, text) => (text, None),
            },
            Self::Refused(host, refused) => match refused.cause {
                Cause::Fault(fault) => (Text::new(fault_key(fault)), None),
                Cause::Agent(ManageError::Conflict) => (Text::new("tunnel-changed"), None),
                Cause::Agent(ManageError::Unavailable { reason }) => (about("tunnel-no-connection", "name", host), reason),
                Cause::Agent(ManageError::Listen { port, fault }) => (deaf(fault, inner.hosts.name(host), port_text(port, true)), None),
                Cause::Agent(ManageError::Failed { message }) => (about("tunnel-not-applied", "name", host), Some(message)),
                Cause::Agent(_) | Cause::Stopped => (about("tunnel-not-applied", "name", host), None),
            },
        }
    }
}

impl Talk {
    fn current(&self, host: Uuid, line: Line) -> bool {
        self.inner.core.unlocked() == self.generation && !self.stopped() && self.inner.monitor.management(host).is_some_and(|(now, _)| now == line)
    }

    pub(super) fn stopped(&self) -> bool {
        self.stop.as_ref().is_some_and(|stop| *stop.borrow())
    }

    pub(super) async fn pause(&self, time: Duration) -> Result<(), Halt> {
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

    pub(super) async fn line(&self, host: Uuid) -> Result<Line, Halt> {
        let until = Instant::now() + LOST;
        loop {
            if self.stopped() || self.inner.core.unlocked() != self.generation {
                return Err(Halt::Stopped);
            }
            match ready(&self.inner.monitor, host) {
                Ok(line) => return Ok(line),
                Err(_) if Instant::now() < until => self.inner.monitor.probe_management(host),
                Err(_) => return Err(Halt::Lost(host)),
            }
            self.pause(PAUSE).await?;
        }
    }

    pub(super) async fn guarded<T>(&self, host: Uuid, line: Line, act: impl AsyncFnOnce(Guarded<'_>) -> T) -> T {
        let current = || self.current(host, line);
        act(Guarded {
            core: &self.inner.core,
            monitor: &self.inner.monitor,
            host,
            line,
            current: &current,
        })
        .await
    }

    pub(super) async fn cut(&self, host: Uuid, line: Line, refused: &Refused) -> bool {
        if matches!(refused.cause, Cause::Fault(ManageFault::Unavailable)) {
            sleep(PAUSE).await;
        }
        matches!(refused.cause, Cause::Stopped | Cause::Fault(ManageFault::Unavailable | ManageFault::Timeout)) && !self.current(host, line)
    }

    pub(super) async fn ask<T: serde::de::DeserializeOwned>(&self, host: Uuid, request: ManageRequest) -> Result<T, Halt> {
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

    pub(super) async fn install(&self, host: Uuid) -> Result<(Option<InstallFailure>, String), Halt> {
        let request = ManageRequest::Package {
            package: Package::WireGuard,
            action: PackageAction::Install,
            link: None,
        };
        match self.ask::<()>(host, request).await {
            Err(Halt::Refused(_, refused)) if busy(&refused) => {}
            started => started?,
        }
        let mut patience = Patience::new();
        loop {
            let line = self.line(host).await?;
            let refused = match self.unless_stopped(self.follow(host, line)).await? {
                Ok(end) => return Ok(end),
                Err(cause) => Refused::new(cause),
            };
            let silent = matches!(refused.cause, Cause::Fault(_)) && unsure(&refused);
            if !self.cut(host, line, &refused).await && !(silent && patience.turn()) {
                return Err(Halt::Refused(host, refused));
            }
        }
    }

    async fn follow(&self, host: Uuid, line: Line) -> Result<(Option<InstallFailure>, String), Cause> {
        let (chunks, mut frames) = mpsc::channel(4);
        let transfer = self.inner.core.backend.manage(host, line, ManageRequest::PackageView, Some(chunks));
        let end = async {
            let mut output = Tail::default();
            while let Some(frame) = frames.recv().await {
                match ManageReply::<InstallChunk>::decode(&frame).map_err(Cause::Agent)? {
                    ManageReply::Error(error) => return Err(Cause::Agent(error)),
                    ManageReply::Data { data, .. } => match data {
                        InstallChunk::Output { text } => output.append(&text),
                        InstallChunk::Done { failure, .. } => return Ok(Some((failure, output.text))),
                        InstallChunk::Slow => self.tell(Text::new("ui-site-slow-note"), None),
                        InstallChunk::Started {
                            package: Package::WireGuard, ..
                        } => {}
                        InstallChunk::Started { .. } | InstallChunk::Idle => return Err(Cause::Agent(ManageError::Busy)),
                    },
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

    pub(super) async fn link(&self, host: Uuid) -> Result<Option<SshLink>, Halt> {
        let line = self.line(host).await?;
        Ok(self.inner.core.backend.ssh_link(host, line).await)
    }

    pub(super) async fn firewall(&self, host: Uuid) -> Result<FirewallView, Halt> {
        let link = self.link(host).await?;
        let port = link.as_ref().map(|link| link.port);
        let monitor = &self.inner.monitor;
        let previous = monitor.pending_firewall(host);
        let state: FirewallState = self.ask(host, ManageRequest::FirewallState { link }).await?;
        sync_pending(monitor, host, previous, &state);
        Ok(FirewallView::new(state, port))
    }

    pub(super) async fn tunnels(&self, host: Uuid, key: &PublicKey) -> Result<TunnelState, Halt> {
        let state: TunnelState = self.ask(host, ManageRequest::TunnelList).await?;
        if state.key.as_ref() == Some(key) { Ok(state) } else { Err(Halt::Changed) }
    }

    pub(super) async fn prepare(&self, host: Uuid, other: Uuid) -> Result<TunnelOffer, Halt> {
        let peer = self.inner.address(other).filter(|address| is_host(address));
        self.ask(host, ManageRequest::TunnelPrepare { peer }).await
    }

    pub(super) async fn settle(&self, host: Uuid) -> Result<(), Halt> {
        self.ask::<TunnelOffer>(host, ManageRequest::TunnelPrepare { peer: None }).await.map(drop)
    }

    pub(super) async fn facts(&self, host: Uuid, other: Option<Uuid>) -> Result<Facts, Halt> {
        let offer = match other {
            Some(other) => Some(self.prepare(host, other).await?),
            None => None,
        };
        Ok(Facts {
            offer,
            listeners: self.ask(host, ManageRequest::ListenList).await?,
            tunnels: self.ask(host, ManageRequest::TunnelList).await?,
            firewall: self.firewall(host).await?,
        })
    }
}
