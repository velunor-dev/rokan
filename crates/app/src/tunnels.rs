//! Port forwards from one server to a port of itself, to an address it reaches, or to a service of another server.
//!
//! The first two, and a forward without encryption, are rules of the firewall: the form ends in the question that
//! `ManageModel::request_firewall` asks. A tunnel changes both servers, so it is confirmed for each of them and set up
//! in steps that are undone together. Over WireGuard the kernel carries it, and the forward into the tunnel is one of the
//! firewall too, but it belongs to the tunnel and comes and goes with it.
//!
//! A `TunnelChoice` carries the change that selects it. All texts of the records are finished for the language in use.
//! Deleting a forward and bringing the target in line with the entry go through the same dialog, with other questions
//! and steps. A deletion is not undone, so nothing ends it but its last step.
//! While the steps run, only `cancel` ends the dialog, which first undoes them. A lock or the end of the app stops them
//! at once: nothing is written after that, a pending change of a firewall is taken back by the agent's own timer, and
//! what was finished stays.
//!
//! `forwards` is the tab of the firewall page, put together from the firewall and the tunnels (`list`), which `poll` reads
//! while that page is open. It changes with `ModelId::Tunnels` and with `ModelId::Manage`. The topology shows the same
//! forwards of all hosts at once (`graph`) and has the interface place them (`layout`).
//!
//! Lock order: the state, then the app's lock slot. The state is never held while another model is changed.
//!
//! In the state, `hosts` is what the topology was last told of the connected hosts: the line, why they cannot be asked
//! and their system. `link` is the line selected there, with the number of the choice of a host after which it was.
//! `names` holds the addresses of hosts saved by a name; one without a time is to be resolved again.
//!
//! In the dialog, `left` is what earlier tries could not undo, `looked` the lines on which the agent was already
//! identified again, and `installed` the hosts whose agent was installed or updated from here. `busy` is why the
//! entry's firewall page, through which every forward without a tunnel goes, takes no change now.

use crate::activity::Event;
use crate::app::{Core, ModelId};
use crate::hosts::Hosts;
use crate::i18n::{self, Text};
use crate::latency::LatencyValue;
use crate::manage::{Goal, ManageModel, ManageSection, OrderFailure, OrderStep};
use crate::monitor::{Monitor, MonitorSlot};
use crate::route::{Installs, Reason, RouteEntry, Tasks};
use flow::Progress;
use form::{Draft, Plan, Slot};
pub use graph::*;
pub use layout::*;
pub(crate) use list::{forwards_without_agent, opened};
use poll::Seen;
pub(crate) use poll::kept;
use removal::Removal;
use rokan_core::collect::manage::{FirewallChange, Forward};
use rokan_core::collect::tunnel::{PublicKey, TunnelRule};
use rokan_core::ssh::Line;
use std::collections::{BTreeMap, HashMap};
use std::net::IpAddr;
use std::sync::{Arc, Mutex, MutexGuard};
use tokio::sync::watch;
use tokio::time::Instant;
use uuid::Uuid;

mod flow;
mod form;
mod graph;
#[cfg(test)]
mod graph_tests;
mod layout;
#[cfg(test)]
mod layout_tests;
mod list;
#[cfg(test)]
mod list_tests;
#[cfg(test)]
mod opening_tests;
mod poll;
mod removal;
mod state;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod trouble_tests;
mod undo;
mod view;
#[cfg(test)]
mod wireguard_tests;

pub(crate) fn ready(monitor: &Monitor, id: Uuid) -> Result<Line, Reason> {
    if monitor.windows(id) {
        return Err(Reason::Unsupported);
    }
    crate::route::ready(monitor, id)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum TunnelTarget {
    ThisHost,
    Address,
    Host,
}

/// How a forward gets to another server. `Plain` is a forward of the firewall to its public address.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum TunnelVia {
    #[default]
    Direct,
    WireGuard,
    Plain,
}

/// Which side opens the connection of the tunnel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum TunnelWay {
    Auto,
    Entry,
    Target,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum TunnelChange {
    Target { target: TunnelTarget },
    Host { connection: String },
    Protocol { udp: bool },
    Port { text: String },
    Source { text: String },
    Address { text: String },
    ToPort { text: String },
    Service { address: Option<String>, port: u16 },
    Via { via: TunnelVia },
    Transport { quic: bool },
    Way { way: TunnelWay },
    WithTunnel { on: bool },
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct TunnelChoice {
    pub change: TunnelChange,
    pub text: String,
    pub note: Option<String>,
    pub enabled: bool,
    pub selected: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct TunnelServiceRow {
    pub change: TunnelChange,
    pub port: String,
    pub name: String,
    pub address: String,
    pub selected: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum TunnelAction {
    Connect,
    InstallAgent,
    UpdateAgent,
    Retry,
}

/// Why the host `connection` cannot be read, and what helps.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct TunnelMissing {
    pub connection: String,
    pub text: String,
    pub hint: Option<String>,
    pub action: Option<TunnelAction>,
    pub action_text: Option<String>,
    pub installing: bool,
    pub failure: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum TunnelField {
    Host,
    Port,
    Source,
    Address,
    ToPort,
    Via,
    Way,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct TunnelProblem {
    pub field: TunnelField,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct TunnelLabels {
    pub target: String,
    pub host: String,
    pub protocol: String,
    pub port: String,
    pub source: String,
    pub any_source: String,
    pub address: String,
    pub to_port: String,
    pub service: String,
    pub via: String,
    pub transport: String,
    pub way: String,
}

/// What changes on one host. `note` belongs below `text`.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct TunnelTerm {
    pub label: String,
    pub text: String,
    pub note: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct TunnelSide {
    pub title: String,
    pub rows: Vec<TunnelTerm>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct TunnelFact {
    pub label: String,
    pub text: String,
    pub good: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct TunnelWait {
    pub title: String,
    pub hint: String,
    pub facts: Vec<TunnelFact>,
    pub keep_waiting: String,
}

/// The box below the question whether a forward is to go.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct TunnelBox {
    pub title: String,
    pub text: String,
    pub on: bool,
}

/// `Reading` comes before the confirmation when both hosts have to be read first. `Question` asks for a deletion, the
/// button for it is a dangerous one. A deletion that is done closes the dialog.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum TunnelStage {
    Form,
    Reading,
    Question {
        message: String,
        tunnel: Option<TunnelBox>,
    },
    Confirm {
        sides: Vec<TunnelSide>,
        footer: Option<String>,
    },
    Running {
        steps: Vec<OrderStep>,
        slow: Option<TunnelWait>,
    },
    Failed {
        steps: Vec<OrderStep>,
        failure: OrderFailure,
        left: Vec<String>,
    },
    Done {
        title: String,
        facts: Vec<TunnelFact>,
    },
}

/// The whole dialog. Its fields belong to the stage `Form`; `missing`, `reading` and `error` to `Reading` too. `back` and
/// `next` are the texts of its buttons in the present stage; without a text there is no such button. In `Reading` and
/// `Failed` the second one is `retry`, in `Question` and `Confirm` it is `start`. `service` is the chosen service or a dash.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct TunnelForm {
    pub title: String,
    pub stage: TunnelStage,
    pub labels: TunnelLabels,
    pub target: TunnelTarget,
    pub targets: Vec<TunnelChoice>,
    pub hosts: Vec<TunnelChoice>,
    pub missing: Option<TunnelMissing>,
    pub reading: Option<String>,
    pub protocols: Vec<TunnelChoice>,
    pub port: String,
    pub source: String,
    pub address: String,
    pub to_port: String,
    pub service: String,
    pub services: Vec<TunnelServiceRow>,
    pub vias: Vec<TunnelChoice>,
    pub transports: Vec<TunnelChoice>,
    pub ways: Vec<TunnelChoice>,
    pub way_note: Option<String>,
    pub preview: Option<String>,
    pub note: Option<String>,
    pub problems: Vec<TunnelProblem>,
    pub error: Option<String>,
    pub can_continue: bool,
    pub back: Option<String>,
    pub next: Option<String>,
}

/// Names a forward across reads, computers and both of its servers. `peer` is the public key of the other server.
/// Without a `rule` it is the whole tunnel.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum HostForwardKey {
    Firewall { forward: Forward },
    Tunnel { peer: String, rule: Option<u32> },
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum HostForwardAction {
    Delete { key: HostForwardKey },
    Reapply { key: HostForwardKey },
    Show { connection: String, key: HostForwardKey },
    ShowService { connection: String, name: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct HostForwardButton {
    pub text: String,
    pub action: HostForwardAction,
}

/// `Connecting` is drawn as activity, `Off` as an empty circle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum TunnelDot {
    Good,
    Connecting,
    Warning,
    Alert,
    Off,
}

/// `dot` is missing for a forward of the firewall. `state` stands beside `via` when something is wrong.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct HostForwardRow {
    pub key: HostForwardKey,
    pub protocol: String,
    pub port: String,
    pub source: String,
    pub target: String,
    pub target_port: String,
    pub via: String,
    pub dot: Option<TunnelDot>,
    pub state: Option<LatencyValue>,
    pub selected: bool,
    pub route: Option<RouteEntry>,
    pub delete: Option<HostForwardButton>,
}

/// A forward of another server that ends on this one.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct IncomingForward {
    pub key: HostForwardKey,
    pub source: String,
    pub service: String,
    pub via: String,
    pub dot: TunnelDot,
    pub state: Option<LatencyValue>,
    pub button: Option<HostForwardButton>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct HostForwardBanner {
    pub title: String,
    pub text: String,
    pub tone: crate::latency::LatencyTone,
    pub button: Option<HostForwardButton>,
}

/// `note` follows the value after a dot. `code` asks for the font of addresses and ports.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct HostForwardFact {
    pub label: String,
    pub value: LatencyValue,
    pub note: Option<String>,
    pub code: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct HostForwardSection {
    pub title: String,
    pub note: Option<String>,
    pub facts: Vec<HostForwardFact>,
}

/// The inspector of the selected row.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct HostForwardDetail {
    pub title: String,
    pub dot: Option<TunnelDot>,
    pub route: Option<RouteEntry>,
    pub delete: Option<HostForwardButton>,
    pub banner: Option<HostForwardBanner>,
    pub sections: Vec<HostForwardSection>,
}

/// The headings that the page has no texts of its own for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct HostForwardLabels {
    pub via: String,
    pub incoming: String,
    pub read_only: String,
    pub source: String,
    pub service: String,
}

/// The port forwarding tab of the firewall page. `shown`: it is this tab that is shown. `banners` stand above the rows.
/// `error`: the tunnels could not be read, the rows are those of the firewall only.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct HostForwardsView {
    pub shown: bool,
    pub count: u32,
    pub rows: Vec<HostForwardRow>,
    pub incoming: Vec<IncomingForward>,
    pub banners: Vec<HostForwardBanner>,
    pub detail: Option<HostForwardDetail>,
    pub labels: HostForwardLabels,
    pub note: Option<String>,
    pub error: Option<String>,
}

/// A forward that stops when the agent goes, or that goes on without it.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct HostForwardLine {
    pub port: String,
    pub target: String,
    pub via: String,
}

/// Where the interface is to go: the management page of a host. What is to be selected there is known to the model.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ManageJump {
    pub connection: String,
    pub section: ManageSection,
}

/// What a step says beside its detail while its deadline runs.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn tunnel_countdown(seconds: u64) -> String {
    i18n::tf("tunnel-countdown", &[("seconds", i18n::Arg::Str(seconds.to_string()))])
}

#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct Tunnels {
    inner: Arc<Inner>,
}

struct Inner {
    core: Arc<Core>,
    hosts: Arc<Hosts>,
    monitor: Arc<Monitor>,
    manage: Arc<ManageModel>,
    installs: Installs,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    serial: u64,
    open: Option<Open>,
    seen: HashMap<Uuid, Seen>,
    page: Option<(Uuid, Line, u64)>,
    topology: bool,
    link: Option<(TopologyKey, u64)>,
    names: HashMap<String, (Option<Instant>, Vec<IpAddr>)>,
    hosts: BTreeMap<Uuid, (Line, Option<Reason>, Option<String>)>,
}

enum Purpose {
    Add,
    Again {
        peer: PublicKey,
        rule: u32,
    },
    Ask {
        title: Text,
        peer: String,
        rule: Option<u32>,
        rules: Vec<TunnelRule>,
        since: Instant,
    },
    Remove(Box<Removal>),
}

struct Open {
    serial: u64,
    entry: Uuid,
    purpose: Purpose,
    draft: Draft,
    slots: [Slot; 2],
    stage: Stage,
    plan: Option<Plan>,
    left: Vec<String>,
    looked: Vec<Line>,
    installed: Vec<Uuid>,
    error: Option<Text>,
    busy: Option<String>,
    stop: watch::Sender<bool>,
    run: Tasks,
    _watcher: Tasks,
}

enum Stage {
    Form,
    Confirm(Box<Plan>),
    Question,
    Running(Progress),
    Failed(Progress, Failure),
    Done(Option<u32>),
}

struct Failure {
    detail: Option<String>,
    left: Vec<String>,
}

impl Tunnels {
    pub(crate) fn new(core: Arc<Core>, hosts: Arc<Hosts>, monitor: Arc<Monitor>, manage: Arc<ManageModel>) -> Self {
        Self {
            inner: Arc::new(Inner {
                core,
                hosts,
                monitor,
                manage,
                installs: Installs::default(),
                state: Mutex::default(),
            }),
        }
    }

    pub(crate) fn start_polling(&self) {
        self.inner.core.runtime.spawn(poll::run(Arc::downgrade(&self.inner)));
    }

    pub(crate) fn running(&self) -> bool {
        matches!(&self.inner.lock().open, Some(Open { stage: Stage::Running(_), .. }))
    }

    pub(crate) fn stop(&self) {
        let State { open, .. } = {
            let mut state = self.inner.lock();
            let serial = state.serial;
            std::mem::replace(&mut *state, State { serial, ..State::default() })
        };
        if let Some(open) = open.filter(|open| matches!(open.stage, Stage::Running(_))) {
            let (action, target) = match (&open.purpose, &open.plan) {
                (Purpose::Remove(removal), _) => ("manage-firewall-forward-delete", removal.label.clone()),
                (Purpose::Again { .. }, Some(plan)) => ("tunnel-reapply", self.inner.preview(plan)),
                (_, plan) => (
                    "manage-firewall-forward-add",
                    plan.as_ref().map(|plan| self.inner.preview(plan)).unwrap_or_default(),
                ),
            };
            self.inner.record(open.entry, Event::ManagementInterrupted { action, target }, None);
        }
        self.inner.changed();
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Tunnels {
    pub fn open(&self, connection: String) {
        if let Ok(entry) = Uuid::parse_str(&connection) {
            self.inner
                .edit(|state| self.inner.open(state, entry, Purpose::Add, Stage::Form, Draft::default()));
        }
    }

    pub fn form(&self) -> Option<TunnelForm> {
        let inner = &self.inner;
        inner.core.snapshot(
            || inner.lock().open.as_ref().map(|open| inner.view(open, i18n::current_tag())),
            |shown| *shown = None,
        )
    }

    pub fn edit(&self, change: TunnelChange) {
        self.inner.edit_open(|open| {
            if let (Stage::Question, Purpose::Remove(removal), TunnelChange::WithTunnel { on }) = (&open.stage, &mut open.purpose, &change) {
                removal.with_tunnel(*on);
            } else if matches!((&open.stage, &open.purpose), (Stage::Form, Purpose::Add)) {
                open.error = None;
                open.draft.change(change);
                self.inner.look(open);
            }
        });
    }

    /// A jump is returned for the interface to make, the dialog is closed then.
    pub fn next(&self) -> Option<ManageJump> {
        self.inner.next()
    }

    /// From the confirmation to the form. There is none for a tunnel that is only repeated, whose dialog closes.
    pub fn back(&self) {
        self.inner.edit(|state| {
            let Some(open) = state.open.as_mut().filter(|open| matches!(open.stage, Stage::Confirm(_))) else {
                return;
            };
            match open.purpose {
                Purpose::Add => open.stage = Stage::Form,
                _ => state.open = None,
            }
        });
    }

    pub fn start(&self) {
        self.inner.edit_open(|open| {
            if let Stage::Confirm(plan) = &open.stage {
                self.inner.launch(open, Plan::clone(plan));
            } else if let (Stage::Question, Purpose::Remove(removal)) = (&open.stage, &open.purpose) {
                let removal = removal.clone();
                self.inner.begin_removal(open, removal);
            }
        });
    }

    pub fn keep_waiting(&self) {
        self.inner.edit_open(|open| {
            if let Stage::Running(progress) = &mut open.stage {
                progress.keep_waiting();
            }
        });
    }

    pub fn cancel(&self) {
        self.inner.edit_open(|open| {
            if matches!(open.stage, Stage::Running(_)) && !matches!(open.purpose, Purpose::Remove(_)) {
                open.stop.send_replace(true);
            }
        });
    }

    /// Reads a host again whose answer failed, or begins again after a failure.
    pub fn retry(&self) {
        let mut lost = Vec::new();
        self.inner.edit_open(|open| {
            if matches!(open.stage, Stage::Form) {
                let hosts = [Some(open.entry), open.draft.host].into_iter().zip(&open.slots);
                lost.extend(hosts.filter_map(|(host, slot)| host.filter(|_| slot.state.is_some())));
            }
            self.inner.retry(open);
        });
        for host in lost {
            self.inner.monitor.retry_for(MonitorSlot::Dock, "agent".into(), host.to_string());
        }
    }

    pub fn close(&self) {
        self.inner.edit(|state| {
            if state.open.as_ref().is_some_and(|open| !matches!(open.stage, Stage::Running(_))) {
                state.open = None;
            }
        });
    }

    /// The port forwarding tab of the firewall page, for the host that is open there.
    pub fn forwards(&self, connection: String) -> HostForwardsView {
        let inner = &self.inner;
        inner.core.snapshot(
            || {
                let page = inner.manage.forward_page().filter(|page| page.host.to_string() == connection);
                page.map(|page| inner.list(&inner.lock(), &page, i18n::current_tag())).unwrap_or_default()
            },
            |shown| *shown = HostForwardsView::default(),
        )
    }

    /// Does what a button of the tab offers on `connection`. A deletion and a repetition open a dialog, that of the
    /// firewall for its own forwards. A jump is returned for the interface to make.
    pub fn act(&self, connection: String, action: HostForwardAction) -> Option<ManageJump> {
        let inner = &self.inner;
        inner.core.admit_unlocked().ok()?;
        let host = Uuid::parse_str(&connection).ok()?;
        let jump = |connection: String, goal: Goal| Some(inner.jump(Uuid::parse_str(&connection).ok()?, goal));
        match action {
            HostForwardAction::Delete {
                key: HostForwardKey::Firewall { forward },
            } => return inner.ask_forward(host, FirewallChange::DeleteForward { forward }).ok().flatten(),
            HostForwardAction::Delete {
                key: HostForwardKey::Tunnel { peer, rule },
            } => inner.edit(|state| inner.ask_removal(state, host, &peer, rule)),
            HostForwardAction::Reapply {
                key: HostForwardKey::Tunnel { peer, rule: Some(rule) },
            } => inner.edit(|state| inner.ask_again(state, host, &peer, rule)),
            HostForwardAction::Reapply { .. } => {}
            HostForwardAction::Show { connection, key } => return jump(connection, Goal::Forward(key)),
            HostForwardAction::ShowService { connection, name } => return jump(connection, Goal::Service(name)),
        }
        None
    }

    pub async fn install_agent(&self, connection: String) {
        if let Ok(id) = Uuid::parse_str(&connection) {
            let serial = self.inner.lock().serial;
            self.inner.installs.install(&self.inner.monitor, id).await;
            if let Some(open) = self.inner.lock().open.as_mut().filter(|open| open.serial == serial) {
                open.installed.push(id);
            }
            self.inner.changed();
        }
    }
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    fn edit(&self, edit: impl FnOnce(&mut State)) {
        let mut state = self.lock();
        if self.core.admit_unlocked().is_err() {
            return;
        }
        edit(&mut state);
        drop(state);
        self.changed();
    }

    fn edit_open(&self, edit: impl FnOnce(&mut Open)) {
        self.edit(|state| {
            if let Some(open) = &mut state.open {
                edit(open);
            }
        });
    }

    fn changed(&self) {
        self.core.notify_many(&[ModelId::Tunnels]);
    }

    fn record(&self, host: Uuid, event: Event, detail: Option<Text>) {
        if self.core.record(event, Some((host, self.hosts.name(host))), None, detail) {
            self.core.notify(ModelId::Activity);
        }
    }
}
