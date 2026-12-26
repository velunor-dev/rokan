//! The delay from servers to their targets, measured by their agents: what the panels show and edit of it.
//! Every number and text leaves here finished. The interfaces draw.
//!
//! A panel claims its host while it is on screen and releases it. The claims are counted, since a new panel may
//! appear before the old one goes. `poll` reads the hosts.
//!
//! An agent keeps an address in one form, that of `canonical`. Every other address is brought into it before the two
//! are compared.
//!
//! The alerts outlast a lock, or a condition that goes on would be told again after each one.
//!
//! Take the state lock before the lock slot and those of the hosts and the monitor, and notify after releasing it.
//! `cell` and `delete` change the state too, but `cell` is called while drawing: a notification from there would ask for
//! the next drawing, so they send none. Everything is dropped when Rokan locks, and an answer that comes later finds
//! no link it belongs to.

use crate::app::{Core, ModelId};
use crate::hosts::Hosts;
use crate::i18n;
use crate::monitor::{Monitor, MonitorSlot};
use crate::route::{Installs, RouteAction, RouteEntry};
use alerts::Alerts;
use form::Form;
use matrix::Cell;
use mutual::Mutual;
use poll::{History, Link};
use rokan_core::collect::latency::LatencyTarget;
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex, MutexGuard};
use uuid::Uuid;
pub(crate) use view::delay_text;

mod alerts;
mod form;
mod matrix;
mod mutual;
mod poll;
#[cfg(test)]
mod tests;
mod view;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum LatencyTone {
    #[default]
    Plain,
    Muted,
    Warning,
    Alert,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct LatencyValue {
    pub text: String,
    pub tone: LatencyTone,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct LatencyFact {
    pub label: String,
    pub value: LatencyValue,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct LatencyColumns {
    pub target: String,
    pub hour: String,
    pub loss: String,
    pub delay: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct LatencyPanel {
    pub count: u32,
    pub missing: Option<LatencyMissing>,
    pub loading: bool,
    pub empty: Option<String>,
    pub error: Option<String>,
    pub add: String,
    pub can_add: bool,
    pub add_hint: Option<String>,
    pub columns: LatencyColumns,
    pub rows: Vec<LatencyLine>,
    pub expanded: Option<LatencyDetail>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct LatencyMissing {
    pub text: String,
    pub action: Option<RouteAction>,
    pub installing: bool,
    pub failure: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct LatencyLine {
    pub id: u32,
    pub name: String,
    pub spark: Vec<Option<f32>>,
    pub loss: Option<LatencyValue>,
    pub delay: LatencyValue,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum LatencyRange {
    #[default]
    Hour,
    Day,
    Week,
    Quarter,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct LatencyRangeChoice {
    pub range: LatencyRange,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct LatencyDetail {
    pub id: u32,
    pub range: LatencyRange,
    pub ranges: Vec<LatencyRangeChoice>,
    pub chart: LatencyChart,
    pub note: Option<String>,
    pub note_alert: bool,
    pub summary: Vec<LatencyFact>,
    pub loading: bool,
    pub route: RouteEntry,
}

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct LatencyChart {
    pub start: i64,
    pub end: i64,
    pub step: u32,
    pub points: Vec<LatencyDot>,
    pub top: f32,
    pub top_text: String,
    pub half_text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct LatencyAxis {
    pub top: u32,
    pub ticks: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct LatencyDot {
    pub at: i64,
    pub gap: bool,
    pub min: f32,
    pub average: Option<f32>,
    pub max: f32,
    pub loss: f32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct LatencyReading {
    pub time: String,
    pub facts: Vec<LatencyFact>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct LatencyDeletion {
    pub title: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum LatencyFormTarget {
    New,
    Edit { id: u32 },
    Host { connection: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum LatencyField {
    Target,
    Address,
    Method,
    Port,
    Loss,
    Delay,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum LatencyFormChange {
    Choose { connection: String },
    Type,
    Address { text: String },
    Name { text: String },
    Tcp { on: bool },
    Port { text: String },
    AlertLoss { on: bool },
    Loss { text: String },
    AlertDelay { on: bool },
    Delay { text: String },
    Left { field: LatencyField },
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct LatencyChoice {
    pub connection: String,
    pub name: String,
    pub connected: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct LatencyProblem {
    pub field: LatencyField,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct LatencyFormLabels {
    pub target: String,
    pub choose: String,
    pub typed: String,
    pub type_address: String,
    pub address: String,
    pub name: String,
    pub optional: String,
    pub method: String,
    pub port: String,
    pub alerts: String,
    pub loss: String,
    pub delay: String,
    pub ms: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct LatencyForm {
    pub title: String,
    pub start: String,
    pub save: String,
    pub labels: LatencyFormLabels,
    pub hosts: Vec<LatencyChoice>,
    pub chosen: Option<String>,
    pub typed: bool,
    pub address: String,
    pub name: String,
    pub tcp: bool,
    pub port: String,
    pub alert_loss: bool,
    pub loss: String,
    pub alert_delay: bool,
    pub delay: String,
    pub problems: Vec<LatencyProblem>,
    pub changed: Option<LatencyProblem>,
    pub ssh_note: Option<String>,
    pub alert_note: String,
    pub error: Option<String>,
    pub can_reload: bool,
    pub can_save: bool,
    pub saving: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct LatencyMatrix {
    pub note: String,
    pub hidden: Option<String>,
    pub start: String,
    pub add: String,
    pub empty: Option<String>,
    pub empty_hint: Option<String>,
    pub columns: Vec<LatencyMatrixHost>,
    pub rows: Vec<LatencyMatrixRow>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct LatencyMatrixHost {
    pub connection: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct LatencyMatrixRow {
    pub connection: String,
    pub name: String,
    pub connected: bool,
    pub missing: Option<LatencyMissing>,
    pub cells: Vec<LatencyCell>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum LatencyCellState {
    Own,
    Loading,
    Empty,
    Target,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct LatencyCell {
    pub state: LatencyCellState,
    pub id: Option<u32>,
    pub delay: LatencyValue,
    pub loss: Option<LatencyValue>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct LatencyWay {
    pub from: String,
    pub to: String,
    pub text: String,
    pub chosen: bool,
    pub cell: LatencyCell,
}

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct LatencyCellDetail {
    pub hour: String,
    pub day: String,
    pub ways: Vec<LatencyWay>,
    pub detail: Option<LatencyDetail>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum LatencyDirectionState {
    New,
    Present,
    Skipped,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct LatencyDirection {
    pub from: String,
    pub to: String,
    pub text: String,
    pub state: LatencyDirectionState,
    pub state_text: String,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct LatencyMutual {
    pub title: String,
    pub reading: Option<String>,
    pub summary: String,
    pub reasons: Vec<String>,
    pub note: String,
    pub rows: Vec<LatencyDirection>,
    pub start: String,
    pub can_start: bool,
    pub busy: bool,
    pub done: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct LatencySourceTarget {
    pub id: u32,
    pub name: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct LatencySource {
    pub id: Option<u32>,
    pub name: String,
    pub delay: Option<LatencyValue>,
    pub loss: Option<LatencyValue>,
    pub chart: Option<LatencyChart>,
    pub local: String,
    pub heading: String,
    pub targets: Vec<LatencySourceTarget>,
}

#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct Latency {
    inner: Arc<Inner>,
}

struct Inner {
    core: Arc<Core>,
    hosts: Arc<Hosts>,
    monitor: Arc<Monitor>,
    installs: Installs,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    serial: u64,
    form: Option<Form>,
    matrix: bool,
    cell: Option<Cell>,
    mutual: Option<Mutual>,
    claims: HashMap<Uuid, u32>,
    links: HashMap<Uuid, Link>,
    open: HashMap<Uuid, (u32, LatencyRange)>,
    histories: HashMap<poll::Key, History>,
    alerts: Alerts,
    deleting: Option<(Uuid, LatencyTarget)>,
}

pub(crate) fn canonical(address: &str) -> String {
    address
        .parse::<IpAddr>()
        .map_or_else(|_| address.to_ascii_lowercase(), |ip| ip.to_canonical().to_string())
}

fn same_address(a: &str, b: &str) -> bool {
    let ip = |address: &str| Some(address.parse::<IpAddr>().ok()?.to_canonical());
    a.eq_ignore_ascii_case(b) || ip(a).is_some_and(|a| ip(b) == Some(a))
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn latency_axis(peak: u32) -> LatencyAxis {
    view::axis(peak, i18n::current_tag())
}

impl Latency {
    pub(crate) fn new(core: Arc<Core>, hosts: Arc<Hosts>, monitor: Arc<Monitor>) -> Self {
        Self {
            inner: Arc::new(Inner {
                core,
                hosts,
                monitor,
                installs: Installs::default(),
                state: Mutex::default(),
            }),
        }
    }

    pub(crate) fn start(&self) {
        self.inner.core.runtime.spawn(poll::run(Arc::downgrade(&self.inner)));
    }

    pub(crate) fn close(&self) {
        {
            let mut state = self.inner.lock();
            let alerts = std::mem::take(&mut state.alerts);
            *state = State {
                alerts,
                serial: state.serial,
                ..State::default()
            };
        }
        self.inner.core.notify_only(ModelId::Latency);
    }

    pub(crate) fn show_alert(&self, alert: &str) -> bool {
        let target = alerts::target(alert);
        if let Some((host, id)) = target {
            self.expand(host.to_string(), Some(id));
        }
        target.is_some()
    }

    #[cfg(any(test, feature = "mock"))]
    pub fn mock_claims(&self) -> Vec<String> {
        let state = self.inner.lock();
        let hosts = state.claims.iter().flat_map(|(host, count)| (0..*count).map(|_| host.to_string()));
        let matrix = state.matrix.then(|| "matrix".to_owned());
        hosts.chain(matrix).chain(state.cell.map(|cell| format!("{} {}", cell.from, cell.to))).collect()
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Latency {
    pub fn claim(&self, connection: String) {
        self.inner.change(&connection, |state, id| {
            *state.claims.entry(id).or_default() += 1;
            state.ask(id);
        });
    }

    pub fn release(&self, connection: String) {
        self.inner.change(&connection, |state, id| {
            if let Some(count) = state.claims.get_mut(&id) {
                *count -= 1;
                if *count == 0 {
                    state.claims.remove(&id);
                }
            }
        });
    }

    pub fn panel(&self, connection: String) -> LatencyPanel {
        self.inner.show(&connection, Inner::panel).unwrap_or_default()
    }

    pub fn expand(&self, connection: String, id: Option<u32>) {
        self.inner.change(&connection, |state, host| {
            if let Some(link) = state.links.get_mut(&host) {
                link.error = None;
            }
            match id {
                Some(id) => state.open.insert(host, (id, LatencyRange::Hour)),
                None => state.open.remove(&host),
            };
        });
    }

    pub fn set_range(&self, connection: String, range: LatencyRange) {
        self.inner.change(&connection, |state, host| {
            if let Some((_, shown)) = state.open.get_mut(&host) {
                *shown = range;
            }
        });
    }

    pub fn hover(&self, connection: String, index: u32) -> Option<LatencyReading> {
        self.inner
            .show(&connection, |inner, state, host, lang| {
                let &(id, range) = state.open.get(&host)?;
                inner.reading(state, (host, id, range), index, lang)
            })
            .flatten()
    }

    pub fn delete(&self, connection: String, id: u32) -> Option<LatencyDeletion> {
        let host = Uuid::parse_str(&connection).ok()?;
        self.inner.edit_quietly(|state| {
            let row = state.links.get(&host).and_then(|link| link.row(id));
            state.deleting = row.map(|row| (host, row.target.clone()));
        })?;
        self.inner.draw(Inner::deletion).flatten()
    }

    pub fn confirm_delete(&self, connection: String, id: u32) {
        self.inner.change(&connection, |state, host| {
            if let Some((_, target)) = state.deleting.take_if(|(at, target)| (*at, target.id) == (host, id)) {
                self.inner.delete(host, target);
            }
        });
    }

    pub fn open_form(&self, connection: String, target: LatencyFormTarget) {
        self.inner.change(&connection, |state, host| self.inner.open_form(state, host, target));
    }

    pub fn form(&self) -> Option<LatencyForm> {
        self.inner.draw(|inner, state, lang| inner.form(state, lang)).flatten()
    }

    pub fn edit_form(&self, change: LatencyFormChange) {
        self.inner.edit(|state| {
            if let Some(form) = &mut state.form {
                self.inner.edit_form(form, change);
            }
        });
    }

    pub fn save_form(&self) {
        self.inner.edit(|state| self.inner.save_form(state));
    }

    pub fn reload_form(&self) {
        self.inner.edit(|state| {
            if let Some(form) = &mut state.form {
                Inner::reload_form(form);
            }
        });
    }

    pub fn close_form(&self) {
        self.inner.edit(|state| state.form = None);
    }

    pub fn claim_matrix(&self, on: bool) {
        self.inner.edit(|state| {
            state.matrix = on;
            if !on {
                state.cell = None;
            }
        });
    }

    pub fn matrix(&self, hosts: Vec<String>) -> LatencyMatrix {
        self.inner.draw(|inner, state, lang| inner.matrix(state, &hosts, lang)).unwrap_or_default()
    }

    pub fn cell(&self, from: String, to: String) -> Option<LatencyCellDetail> {
        let (from, to) = (Uuid::parse_str(&from).ok()?, Uuid::parse_str(&to).ok()?);
        if self.inner.edit_quietly(|state| state.choose(from, to))? {
            self.inner.core.latency_wake.notify_one();
        }
        self.inner.draw(Inner::cell_detail).flatten()
    }

    pub fn hover_cell(&self, index: u32) -> Option<LatencyReading> {
        self.inner
            .draw(|inner, state, lang| {
                let (host, id) = inner.chosen(state)?;
                inner.reading(state, (host, id, LatencyRange::Day), index, lang)
            })
            .flatten()
    }

    pub fn close_cell(&self) {
        self.inner.edit(|state| state.cell = None);
    }

    pub fn open_mutual(&self, hosts: Vec<String>) {
        self.inner.edit(|state| self.inner.open_mutual(state, &hosts));
    }

    pub fn mutual(&self) -> Option<LatencyMutual> {
        self.inner.draw(Inner::mutual).flatten()
    }

    pub fn start_mutual(&self) {
        self.inner.edit(|state| self.inner.start_mutual(state));
    }

    pub fn close_mutual(&self) {
        self.inner.edit(|state| state.mutual = None);
    }

    pub fn source(&self, connection: String) -> LatencySource {
        self.inner.show(&connection, Inner::source).unwrap_or_default()
    }

    pub fn set_source(&self, connection: String, id: Option<u32>) {
        self.inner.change(&connection, |_, host| self.inner.core.settings.set_latency_source(host, id));
    }

    pub fn hover_source(&self, connection: String, index: u32) -> Option<LatencyReading> {
        self.inner
            .show(&connection, |inner, state, host, lang| {
                let id = inner.core.settings.latency_source(host)?;
                inner.reading(state, (host, id, LatencyRange::Hour), index, lang)
            })
            .flatten()
    }

    pub async fn install_agent(&self, connection: String) {
        let Ok(id) = Uuid::parse_str(&connection) else { return };
        self.inner.installs.install(&self.inner.monitor, id).await;
        self.inner.core.notify_only(ModelId::Latency);
    }

    pub fn retry(&self, connection: String) {
        self.inner.monitor.retry_for(MonitorSlot::Dock, "agent".into(), connection.clone());
        self.inner.change(&connection, State::ask);
    }
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    fn change(&self, connection: &str, change: impl FnOnce(&mut State, Uuid)) {
        if let Ok(id) = Uuid::parse_str(connection) {
            self.edit(|state| change(state, id));
        }
    }

    fn edit(&self, edit: impl FnOnce(&mut State)) {
        if self.edit_quietly(edit).is_some() {
            self.changed();
        }
    }

    fn edit_quietly<T>(&self, edit: impl FnOnce(&mut State) -> T) -> Option<T> {
        let mut state = self.lock();
        self.core.admit_unlocked().ok()?;
        Some(edit(&mut state))
    }

    fn changed(&self) {
        self.core.latency_wake.notify_one();
        self.core.notify_only(ModelId::Latency);
    }

    fn show<T>(&self, connection: &str, draw: impl FnOnce(&Self, &State, Uuid, &str) -> T) -> Option<T> {
        let id = Uuid::parse_str(connection).ok()?;
        self.draw(|inner, state, lang| draw(inner, state, id, lang))
    }

    fn draw<T>(&self, draw: impl FnOnce(&Self, &State, &str) -> T) -> Option<T> {
        self.core
            .snapshot(|| Some(draw(self, &self.lock(), i18n::current_tag())), |shown| *shown = None)
    }
}
