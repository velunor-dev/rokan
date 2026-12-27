//! What the two servers say about themselves.
//!
//! Whoever writes reads first what became of a request whose line was lost. That write may still be under way, and the
//! list does not wait for it. `settle` does, because it needs the same lock.
//!
//! `tunnels` stops where another server than the one the plan was made for answers. Without the other server nothing is
//! asked that would give this one a key.
//!
//! An installation goes on by itself on its server, whoever began it and whatever becomes of the line. So it is followed
//! where it is found, and `install` returns what it ended with.
//!
//! `Talk::hosts` has no `stop` while a run is undone, because the user is not to stop that. A name that no agent asks for
//! is one that this server cannot resolve.

use super::Inner;
use super::flow::port_text;
use super::form::Failing;
use crate::i18n::{Arg, Text};
use crate::manage::{Cause, FirewallView, ManageFailure, Tail, fault_key};
use crate::talk::{self, busy};
use rokan_core::collect::manage::{Listener, ManageError, ManageRequest, Package, PackageAction};
use rokan_core::collect::sites::{InstallChunk, InstallFailure};
use rokan_core::collect::tunnel::{ListenFault, PublicKey, TunnelOffer, TunnelState, is_host};
use std::sync::Arc;
use uuid::Uuid;

pub(super) struct Facts {
    pub(super) offer: Option<TunnelOffer>,
    pub(super) listeners: Vec<Listener>,
    pub(super) tunnels: TunnelState,
    pub(super) firewall: FirewallView,
}

pub(super) enum Halt {
    Talk(talk::Halt),
    Changed,
    Reverted(Uuid, bool),
    Told(Text),
    Printed(Text, String),
}

#[derive(Clone)]
pub(super) struct Talk {
    pub(super) inner: Arc<Inner>,
    pub(super) dialog: u64,
    pub(super) hosts: talk::Talk,
}

impl From<talk::Halt> for Halt {
    fn from(halt: talk::Halt) -> Self {
        Self::Talk(halt)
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
    pub(super) fn unread(&self) -> bool {
        matches!(self, Self::Talk(halt) if halt.unread())
    }

    pub(super) fn failing(&self) -> Failing {
        match self {
            Self::Talk(halt) if halt.outdated() => Failing::Outdated,
            Self::Talk(talk::Halt::Refused(_, refused)) if busy(refused) => Failing::Passing,
            _ if self.unread() => Failing::Passing,
            _ => Failing::Refused,
        }
    }

    pub(super) fn explain(self, inner: &Inner) -> (Text, Option<String>) {
        match self {
            Self::Talk(halt) => unanswered(halt, inner),
            Self::Changed => (Text::new("tunnel-changed"), None),
            Self::Told(reason) => (reason, None),
            Self::Printed(reason, output) => (reason, Some(output).filter(|output| !output.is_empty())),
            Self::Reverted(_, true) => (Text::new("manage-firewall-reverted-others"), None),
            Self::Reverted(host, false) => (Text::new("tunnel-reverted").arg("name", Arg::Str(inner.hosts.name(host))), None),
        }
    }
}

fn unanswered(halt: talk::Halt, inner: &Inner) -> (Text, Option<String>) {
    use talk::Halt;
    if let Some(text) = halt.text(&inner.hosts) {
        return (text, None);
    }
    let about = |id, host| Text::new(id).arg("name", Arg::Str(inner.hosts.name(host)));
    match halt {
        Halt::Stopped | Halt::Lost(_) => unreachable!("they have a text"),
        Halt::Refused(_, refused) if refused.guarded() => match refused.explain() {
            (ManageFailure::Diagnostic { detail, .. }, text) => (text, Some(detail)),
            (_, text) => (text, None),
        },
        Halt::Refused(host, refused) => match refused.cause {
            Cause::Fault(fault) => (Text::new(fault_key(fault)), None),
            Cause::Agent(ManageError::Conflict) => (Text::new("tunnel-changed"), None),
            Cause::Agent(ManageError::Unavailable { reason }) => (about("talk-no-connection", host), reason),
            Cause::Agent(ManageError::Listen { port, fault }) => (deaf(fault, inner.hosts.name(host), port_text(port, true)), None),
            Cause::Agent(ManageError::Failed { message }) => (about("tunnel-not-applied", host), Some(message)),
            Cause::Agent(_) | Cause::Stopped => (about("tunnel-not-applied", host), None),
        },
    }
}

impl Talk {
    pub(super) async fn install(&self, host: Uuid) -> Result<(Option<InstallFailure>, String), Halt> {
        let request = ManageRequest::Package {
            package: Package::WireGuard,
            action: PackageAction::Install,
            link: None,
        };
        match self.hosts.ask::<()>(host, request).await {
            Err(talk::Halt::Refused(_, refused)) if busy(&refused) => {}
            started => started?,
        }
        let mut output = Tail::default();
        let read = |chunk| {
            match chunk {
                InstallChunk::Started {
                    package: Package::WireGuard, ..
                } => output = Tail::default(),
                InstallChunk::Started { .. } | InstallChunk::Idle => return Err(ManageError::Busy),
                InstallChunk::Output { text } => output.append(&text),
                InstallChunk::Slow => self.tell(Text::new("ui-site-slow-note"), None),
                InstallChunk::Done { failure, .. } => return Ok(Some((failure, std::mem::take(&mut output.text)))),
            }
            Ok(None)
        };
        Ok(self.hosts.follow(host, ManageRequest::PackageView, read).await?)
    }

    pub(super) async fn tunnels(&self, host: Uuid, key: &PublicKey) -> Result<TunnelState, Halt> {
        let state: TunnelState = self.hosts.ask(host, ManageRequest::TunnelList).await?;
        if state.key.as_ref() == Some(key) { Ok(state) } else { Err(Halt::Changed) }
    }

    pub(super) async fn prepare(&self, host: Uuid, other: Uuid) -> Result<TunnelOffer, Halt> {
        let peer = self.inner.address(other).filter(|address| is_host(address));
        Ok(self.hosts.ask(host, ManageRequest::TunnelPrepare { peer }).await?)
    }

    pub(super) async fn settle(&self, host: Uuid) -> Result<(), Halt> {
        self.hosts.ask::<TunnelOffer>(host, ManageRequest::TunnelPrepare { peer: None }).await?;
        Ok(())
    }

    pub(super) async fn facts(&self, host: Uuid, other: Option<Uuid>) -> Result<Facts, Halt> {
        let offer = match other {
            Some(other) => Some(self.prepare(host, other).await?),
            None => None,
        };
        Ok(Facts {
            offer,
            listeners: self.hosts.ask(host, ManageRequest::ListenList).await?,
            tunnels: self.hosts.ask(host, ManageRequest::TunnelList).await?,
            firewall: self.hosts.firewall(host).await?,
        })
    }
}
