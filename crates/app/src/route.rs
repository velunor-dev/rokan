//! One route test at a time. It lives while its dialog is open: dropping `Open` aborts its tasks, and with
//! them go the receivers that keep the probes running. Nothing of it is saved or logged.
//!
//! Only the agents of the two chosen places are asked about: a probe also updates an old agent, and the lists
//! name every connected host. The monitor does not repeat a failed probe, so `retry` asks it to.
//!
//! The refusal of an installation belongs to the dialog that asked for it, also when it comes after the dialog
//! closed and the next one opened. It counts until the next attempt for that host, wherever that begins.
//! `Installs`, `ready` and `Reason` also serve the latency monitor.
//!
//! Take the state lock before those of the hosts and the monitor, and notify after releasing it. Admission is
//! checked under it, so that a lock or a shutdown that begins meanwhile still finds the test and closes it.
//! The watcher starts under it too: what it loads belongs in an `Open` that is already in place.

use crate::app::{Core, ModelId};
use crate::bench::{self, BenchAvailability};
use crate::forwards::{ForwardKindView, Forwards, parse_port};
use crate::hosts::Hosts;
use crate::i18n::{self, Text};
use crate::manage::ManageStatus;
use crate::monitor::{Monitor, MonitorSlot};
use networks::{Download, Names};
use rokan_core::collect::route::RouteMethod;
use rokan_core::ssh::Line;
use run::{Phase, Round, Run};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tokio::sync::Notify;
use uuid::Uuid;

mod hints;
mod networks;
mod run;
#[cfg(test)]
mod tests;
mod view;

pub(crate) use hints::{Reach, reach};
pub(crate) use run::Tasks;
pub(crate) use view::{fault_id, without_agent};

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum RouteEntry {
    Host {
        connection: String,
    },
    Forward {
        id: String,
    },
    Firewall {
        connection: String,
        address: String,
        port: u16,
        tcp: bool,
    },
    Terminal {
        connection: String,
    },
    Target {
        connection: String,
        host: Option<String>,
        address: String,
        port: Option<u16>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum RoutePlace {
    Local,
    Host { connection: String },
    Address { text: String },
}

impl RoutePlace {
    fn host(&self) -> Option<Uuid> {
        match self {
            Self::Host { connection } => Uuid::parse_str(connection).ok(),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum RouteSide {
    Out,
    Back,
}

const SIDES: [RouteSide; 2] = [RouteSide::Out, RouteSide::Back];

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct RouteChoice {
    pub place: RoutePlace,
    pub name: String,
    pub connected: Option<bool>,
}

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct RouteSnapshot {
    pub starts: Vec<RouteChoice>,
    pub ends: Vec<RouteChoice>,
    pub start: RoutePlace,
    pub end: RoutePlace,
    pub can_swap: bool,
    pub tcp: bool,
    pub port: String,
    pub port_valid: bool,
    pub running: bool,
    pub can_restart: bool,
    pub can_copy: bool,
    pub status_text: String,
    pub missing: Option<RouteMissing>,
    pub cards: Vec<RouteCard>,
    pub selected: RouteSide,
    pub hint: Option<RouteHint>,
    pub rows: Vec<RouteRow>,
    pub networks: RouteNetworks,
    pub copy_note: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum RouteAction {
    Retry,
    InstallAgent,
    UpdateAgent,
    UseTcp,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct RouteMissing {
    pub title: String,
    pub text: String,
    pub action: Option<RouteAction>,
    pub installing: bool,
    pub failure: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct RouteCard {
    pub side: RouteSide,
    pub method: String,
    pub text: String,
    pub loss: Option<String>,
    pub error: bool,
    pub value: String,
    pub busy: bool,
    pub action: Option<RouteAction>,
    pub installing: bool,
    pub failure: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct RouteHint {
    pub text: String,
    pub warning: bool,
    pub action: Option<RouteAction>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct RouteRow {
    pub hop: String,
    pub address: String,
    pub others: u8,
    pub addresses: String,
    pub network: String,
    pub end: bool,
    pub silent: bool,
    pub loss: String,
    pub loss_warning: bool,
    pub lossless: bool,
    pub average: String,
    pub min: String,
    pub max: String,
    pub jitter: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum NetworksState {
    Missing,
    Downloading { percent: u8 },
    Failed,
    Ready,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct RouteNetworks {
    pub state: NetworksState,
    pub text: String,
}

#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct RouteTest {
    inner: Arc<Inner>,
}

struct Inner {
    core: Arc<Core>,
    hosts: Arc<Hosts>,
    forwards: Arc<Forwards>,
    monitor: Arc<Monitor>,
    fresh: Notify,
    state: Mutex<State>,
    download: Mutex<Download>,
    #[cfg(test)]
    port: std::sync::atomic::AtomicU16,
}

#[derive(Default)]
struct State {
    serial: u64,
    open: Option<Open>,
}

struct Open {
    start: RoutePlace,
    end: RoutePlace,
    hosts: HashMap<Uuid, String>,
    moved: bool,
    tcp: bool,
    port: String,
    selected: RouteSide,
    runs: [Option<Run>; 2],
    round: Round,
    names: Names,
    connected: Vec<(Uuid, Result<Line, Reason>)>,
    agents: [(u64, bool, Option<Text>); 2],
    installs: Installs,
    _watcher: Tasks,
}

impl Open {
    fn port(&self) -> Option<u16> {
        parse_port(&self.port)
    }

    fn chosen(&self) -> impl Iterator<Item = Uuid> {
        [&self.start, &self.end].into_iter().filter_map(RoutePlace::host)
    }

    fn invalid_port(&self) -> bool {
        self.tcp && self.port().is_none()
    }

    fn running(&self) -> bool {
        self.runs.iter().flatten().any(|run| run.phase == Phase::Running)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reason {
    Same,
    Incomplete,
    Start,
    NotHost,
    Offline,
    Pending,
    ProbeFailed,
    NeedsAgent,
    NeedsUpdate,
    Unsupported,
}

pub(crate) fn ready(monitor: &Monitor, id: Uuid) -> Result<Line, Reason> {
    if monitor.windows(id) {
        return Err(Reason::Unsupported);
    }
    let (line, status) = monitor.management(id).ok_or(Reason::Offline)?;
    if status == Some(ManageStatus::ProbeFailed) {
        return Err(Reason::ProbeFailed);
    }
    match bench::availability(status) {
        BenchAvailability::Ready => Ok(line),
        BenchAvailability::NeedsAgent => Err(Reason::NeedsAgent),
        BenchAvailability::NeedsUpdate => Err(Reason::NeedsUpdate),
        BenchAvailability::Unsupported => Err(Reason::Unsupported),
        BenchAvailability::Offline | BenchAvailability::Running => Err(Reason::Pending),
    }
}

#[derive(Clone, Default)]
pub(crate) struct Installs(Arc<Mutex<HashMap<Uuid, (u64, String)>>>);

impl Installs {
    pub(crate) async fn install(&self, monitor: &Monitor, id: Uuid) {
        let (attempts, ..) = monitor.installation(id);
        if let Err(refusal) = monitor.install_agent(id.to_string()).await {
            self.0.lock().unwrap().insert(id, (attempts, refusal.to_string()));
        }
    }

    pub(crate) fn state(&self, monitor: &Monitor, id: Uuid, action: Option<RouteAction>, lang: &str) -> (bool, Option<String>) {
        let (attempts, installing, failure) = monitor.installation(id);
        let failure = matches!(action, Some(RouteAction::InstallAgent | RouteAction::UpdateAgent)).then(|| {
            let refused = self.0.lock().unwrap().get(&id).filter(|(at, _)| *at == attempts).cloned();
            refused.map(|(_, refusal)| refusal).or_else(|| Some(failure?.render(lang)))
        });
        (installing, failure.flatten())
    }
}

struct Plan {
    from: Option<(Uuid, Line)>,
    to: Target,
    method: RouteMethod,
}

enum Target {
    Computer { seen_by: Uuid },
    Host { id: Uuid, address: String },
    Address(String),
}

impl RouteTest {
    pub(crate) fn new(core: Arc<Core>, hosts: Arc<Hosts>, forwards: Arc<Forwards>, monitor: Arc<Monitor>) -> Self {
        Self {
            inner: Arc::new(Inner {
                core,
                hosts,
                forwards,
                monitor,
                fresh: Notify::new(),
                state: Mutex::default(),
                download: Mutex::default(),
                #[cfg(test)]
                port: Default::default(),
            }),
        }
    }

    pub(crate) fn quit(&self) {
        self.close();
        self.inner.abort_download();
    }

    fn change(&self, change: impl FnOnce(&mut Open) -> bool) {
        let mut state = self.inner.state.lock().unwrap();
        let Some(open) = &mut state.open else { return };
        if !change(open) {
            return;
        }
        self.inner.start(&mut state);
        drop(state);
        self.inner.core.notify_only(ModelId::Route);
    }

    fn known(&self, place: &RoutePlace) -> bool {
        place.host().is_none_or(|id| self.inner.hosts.known(id).is_some())
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl RouteTest {
    pub fn open(&self, entry: RouteEntry) {
        let inner = &self.inner;
        let Some(open) = inner.enter(entry) else { return };
        let mut state = inner.state.lock().unwrap();
        if inner.core.admit_unlocked().is_err() {
            return;
        }
        state.open = Some(Open {
            _watcher: Tasks::one(&inner.core.runtime, inner.clone().watch()),
            ..open
        });
        inner.start(&mut state);
        drop(state);
        inner.core.notify_only(ModelId::Route);
    }

    pub fn close(&self) {
        let open = self.inner.state.lock().unwrap().open.take();
        if open.is_some() {
            self.inner.core.notify_only(ModelId::Route);
        }
    }

    pub fn set_start(&self, place: RoutePlace) {
        if matches!(place, RoutePlace::Address { .. }) || !self.known(&place) {
            return;
        }
        self.change(|open| {
            let changed = open.start != place;
            open.moved &= !changed;
            open.start = place;
            changed
        });
    }

    pub fn set_end(&self, place: RoutePlace) {
        let place = match place {
            RoutePlace::Address { text } if text.trim().is_empty() => return,
            RoutePlace::Address { text } => RoutePlace::Address { text: text.trim().into() },
            place if self.known(&place) => place,
            _ => return,
        };
        self.change(|open| {
            let changed = open.end != place;
            open.moved &= !changed;
            open.end = place;
            changed
        });
    }

    pub fn swap(&self) {
        self.change(|open| {
            let possible = !matches!(open.end, RoutePlace::Address { .. });
            if possible {
                open.moved = false;
                std::mem::swap(&mut open.start, &mut open.end);
            }
            possible
        });
    }

    pub fn set_tcp(&self, tcp: bool) {
        self.change(|open| std::mem::replace(&mut open.tcp, tcp) != tcp);
    }

    pub fn set_port(&self, text: String) {
        let text = text.trim();
        self.change(|open| {
            let changed = open.port != text;
            open.port = text.into();
            changed
        });
    }

    pub fn select(&self, side: RouteSide) {
        let mut state = self.inner.state.lock().unwrap();
        let Some(open) = &mut state.open else { return };
        open.selected = side;
        drop(state);
        self.inner.core.notify_only(ModelId::Route);
    }

    pub fn stop(&self) {
        let mut state = self.inner.state.lock().unwrap();
        let Some(open) = &mut state.open else { return };
        open.stop();
        drop(state);
        self.inner.core.notify_only(ModelId::Route);
    }

    pub fn restart(&self) {
        self.change(|_| true);
    }

    pub fn retry(&self, side: RouteSide) {
        let mut state = self.inner.state.lock().unwrap();
        let Some(open) = &mut state.open else { return };
        if !open.round.left() || open.runs[side as usize].as_ref().is_some_and(|run| run.phase == Phase::Running) {
            return;
        }
        open.round.stopped = false;
        let host = open.ends(side).0.host();
        self.inner.launch(&mut state, &[side]);
        drop(state);
        if let Some(id) = host {
            self.inner.monitor.retry_for(MonitorSlot::Dock, "agent".into(), id.to_string());
        }
        self.inner.core.notify_only(ModelId::Route);
    }

    pub async fn install_agent(&self, side: RouteSide) {
        let asked = {
            let state = self.inner.state.lock().unwrap();
            state.open.as_ref().and_then(|open| Some((open.ends(side).0.host()?, open.installs.clone())))
        };
        let Some((id, installs)) = asked else { return };
        installs.install(&self.inner.monitor, id).await;
        self.inner.core.notify_only(ModelId::Route);
    }

    pub fn snapshot(&self) -> Option<RouteSnapshot> {
        self.inner.show(Inner::view)
    }

    pub fn download_networks(&self) {
        self.inner.fetch();
    }

    pub fn copy_text(&self) -> String {
        self.inner.show(Inner::copy).unwrap_or_default()
    }
}

impl Inner {
    fn show<T>(&self, draw: fn(&Self, &Open, &str) -> T) -> Option<T> {
        self.core.snapshot(
            || self.state.lock().unwrap().open.as_ref().map(|open| draw(self, open, &i18n::current())),
            |shown| *shown = None,
        )
    }

    fn enter(self: &Arc<Self>, entry: RouteEntry) -> Option<Open> {
        let port = |connection: &str| self.hosts.profile(Uuid::parse_str(connection).ok()?, |profile| profile.port);
        let local = |connection: String, tcp| {
            let port = port(&connection)?;
            Some((RoutePlace::Local, RoutePlace::Host { connection }, tcp, port.to_string()))
        };
        let (mut start, end, tcp, port) = match entry {
            RouteEntry::Host { connection } => local(connection, false)?,
            RouteEntry::Terminal { connection } => local(connection, true)?,
            RouteEntry::Forward { id } => {
                let forward = self.forwards.input(id)?;
                let start = match forward.kind {
                    ForwardKindView::Local => RoutePlace::Host {
                        connection: forward.connection,
                    },
                    ForwardKindView::Remote => RoutePlace::Local,
                    ForwardKindView::Dynamic => return None,
                };
                (start, RoutePlace::Address { text: forward.target_host }, true, forward.target_port)
            }
            RouteEntry::Firewall {
                connection,
                address,
                port: target,
                tcp,
            } => {
                port(&connection)?;
                (RoutePlace::Host { connection }, RoutePlace::Address { text: address }, tcp, target.to_string())
            }
            RouteEntry::Target {
                connection,
                host,
                address,
                port: target,
            } => {
                port(&connection)?;
                let own = host.as_deref().and_then(port);
                let end = match host.filter(|_| own.is_some()) {
                    Some(connection) => RoutePlace::Host { connection },
                    None => RoutePlace::Address { text: address },
                };
                let shown = target.or(own).map_or_else(String::new, |port| port.to_string());
                (RoutePlace::Host { connection }, end, target.is_some(), shown)
            }
        };
        let jump = end.host().filter(|_| start == RoutePlace::Local).and_then(|id| self.last_jump(id));
        let moved = jump.filter(|&id| self.ready(id).is_ok());
        if let Some(id) = moved {
            start = RoutePlace::Host { connection: id.to_string() };
        }
        Some(Open {
            start,
            end,
            hosts: HashMap::new(),
            moved: moved.is_some(),
            tcp,
            port,
            selected: RouteSide::Out,
            runs: [None, None],
            round: Round::default(),
            names: Names::default(),
            connected: Vec::new(),
            agents: Default::default(),
            installs: Installs::default(),
            _watcher: Tasks::default(),
        })
    }

    fn last_jump(&self, id: Uuid) -> Option<Uuid> {
        self.hosts.profile(id, |profile| profile.jump.last().copied())?
    }

    fn direct(&self, id: Uuid) -> bool {
        self.hosts.profile(id, |profile| profile.jump.is_empty() && profile.proxy.is_none()) == Some(true)
    }

    fn ready(&self, id: Uuid) -> Result<Line, Reason> {
        ready(&self.monitor, id)
    }

    fn plan(&self, open: &Open, side: RouteSide) -> Result<Plan, Reason> {
        let (start, end) = (&open.start, &open.end);
        if start == end {
            return Err(Reason::Same);
        }
        let empty = matches!(end, RoutePlace::Address { text } if text.is_empty());
        let port = open.port().filter(|_| open.tcp);
        if empty || open.invalid_port() {
            return Err(Reason::Incomplete);
        }
        let (from, to) = match side {
            RouteSide::Out => (start, end),
            RouteSide::Back => (end, start),
        };
        let from = match from {
            RoutePlace::Local => None,
            RoutePlace::Host { .. } => {
                let id = from.host().ok_or(Reason::Offline)?;
                Some((id, self.ready(id)?))
            }
            RoutePlace::Address { .. } => return Err(Reason::NotHost),
        };
        if let Some(id) = start.host().filter(|_| side == RouteSide::Back) {
            self.ready(id).map_err(|_| Reason::Start)?;
        }
        let tcp = |port| RouteMethod::Tcp { port };
        let (to, port) = match (to, from) {
            (RoutePlace::Address { text }, _) => (Target::Address(text.clone()), port),
            (RoutePlace::Local, from) => {
                let (seen_by, _) = from.ok_or(Reason::Same)?;
                (Target::Computer { seen_by }, None)
            }
            (RoutePlace::Host { .. }, _) => {
                let id = to.host().ok_or(Reason::Offline)?;
                let (address, own) = self.hosts.profile(id, |p| (p.host.clone(), p.port)).ok_or(Reason::Offline)?;
                let port = port.map(|port| if side == RouteSide::Back { own } else { port });
                (Target::Host { id, address }, port)
            }
        };
        let method = port.map_or(RouteMethod::Icmp, tcp);
        Ok(Plan { from, to, method })
    }
}
