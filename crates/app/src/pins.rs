//! Pinned hosts retain trusted non-interactive transports across ordinary app locks.
//! Serialize membership and catalog changes through persistence and row registration.
//! Release the Hosts lock before updating Pins because Monitor can look up host names.
//! Publish sequenced lines to Monitor under the Pins state lock. Release model and edit
//! locks before starting links or notifying observers.
//!
//! Register generations before dialing because callbacks can be synchronous. Reject stale
//! callbacks and stop late handles. Replacements wait for their predecessor's release,
//! including a start still in flight. Independent tasks hold `Busy` through cleanup even
//! if a reload is cancelled. A committed deletion releases the pin despite a failed settings
//! write. Startup prunes stale preferences.

use crate::app::{AppError, Core, ModelId, app_error, failed};
use crate::backend::{BackendError, PinLink};
use crate::hosts::{Catalog, address};
use crate::i18n::{self, Text};
use crate::monitor::Monitor;
use crate::sessions::Working;
use crate::settings::{self, Pinned};
use rokan_core::connections::{ConnectionError, ConnectionProfile};
use rokan_core::ssh::{AuthError, ConnectError, Line, ManagerError, SessionEvent, TrustState};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex, OnceLock, Weak};
use tokio::sync::{Mutex as AsyncMutex, MutexGuard, watch};
use uuid::Uuid;

pub(crate) const LIMIT: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum PinStyle {
    Bars,
    Rings,
    Number,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum PinMetric {
    Cpu,
    Memory,
    Disk,
}

pub(crate) fn valid_order(order: &[PinMetric]) -> bool {
    order.len() == 3 && valid_metrics(order)
}

pub(crate) fn valid_metrics(metrics: &[PinMetric]) -> bool {
    (1..=3).contains(&metrics.len()) && metrics.iter().enumerate().all(|(i, m)| !metrics[..i].contains(m))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum PinState {
    Connecting,
    Live,
    Reconnecting,
    NeedsTrust,
    Failed,
}

#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PinRow {
    pub connection: String,
    pub name: String,
    pub address: String,
    pub state: PinState,
    pub reason: Option<String>,
}

#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PinsSnapshot {
    pub rows: Vec<PinRow>,
    pub style: PinStyle,
    pub metrics: Vec<PinMetric>,
    pub metric_order: Vec<PinMetric>,
    pub show_names: bool,
    pub hide_when_locked: bool,
    pub hide_default: bool,
    pub limit: u32,
}

impl fmt::Debug for PinRow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PinRow").field("state", &self.state).finish_non_exhaustive()
    }
}

impl fmt::Debug for PinsSnapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PinsSnapshot")
            .field("rows", &self.rows)
            .field("style", &self.style)
            .field("metrics", &self.metrics)
            .field("metric_order", &self.metric_order)
            .field("show_names", &self.show_names)
            .field("hide_when_locked", &self.hide_when_locked)
            .field("hide_default", &self.hide_default)
            .field("limit", &self.limit)
            .finish()
    }
}

#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct Pins {
    inner: Arc<Inner>,
}

struct Inner {
    core: Arc<Core>,
    monitor: OnceLock<Weak<Monitor>>,
    edit: AsyncMutex<()>,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    rows: HashMap<Uuid, Row>,
    generation: u64,
    seq: u64,
    started: bool,
    closed: bool,
}

struct Row {
    route: Vec<(Uuid, u64)>,
    generation: u64,
    name: String,
    address: String,
    state: PinState,
    reason: Option<Text>,
    line: Option<Line>,
    handle: Handle,
    released: Option<watch::Receiver<()>>,
}

enum Handle {
    Starting { retry: bool },
    Running(RunningLink),
    Unavailable,
}

struct RunningLink {
    link: Box<dyn PinLink>,
    release: watch::Sender<()>,
}

impl RunningLink {
    async fn stop(self) {
        self.link.stop().await;
        drop(self.release);
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Pins {
    pub fn state(&self) -> PinsSnapshot {
        self.inner.core.snapshot(
            || {
                let state = self.inner.state.lock().unwrap();
                let prefs = self.inner.core.settings.pinned();
                let lang = i18n::current();
                let rows = prefs
                    .hosts
                    .iter()
                    .filter_map(|id| {
                        let row = state.rows.get(id)?;
                        Some(PinRow {
                            connection: id.to_string(),
                            name: row.name.clone(),
                            address: row.address.clone(),
                            state: row.state,
                            reason: row.reason.as_ref().map(|r| r.render(&lang)),
                        })
                    })
                    .collect();
                PinsSnapshot {
                    rows,
                    style: prefs.style,
                    metrics: prefs.metrics,
                    metric_order: prefs.metric_order,
                    show_names: prefs.show_names,
                    hide_when_locked: prefs.hide_when_locked,
                    hide_default: prefs.hide_default,
                    limit: LIMIT as u32,
                }
            },
            |snapshot| {
                for row in &mut snapshot.rows {
                    row.name.clear();
                    row.address.clear();
                    row.reason = None;
                }
            },
        )
    }

    pub async fn start(&self) -> Result<(), AppError> {
        let inner = self.inner.clone();
        self.inner.core.exec(async move { inner.start().await }).await
    }

    pub async fn pin(&self, connection: String) -> Result<(), AppError> {
        let id = parse(&connection)?;
        let inner = self.inner.clone();
        self.inner.core.exec(async move { inner.pin(id).await }).await
    }

    pub async fn unpin(&self, connection: String) -> Result<(), AppError> {
        let id = parse(&connection)?;
        let inner = self.inner.clone();
        self.inner.core.exec(async move { inner.remove(&[id], true).await }).await
    }

    pub async fn move_pin(&self, connection: String, to: u32) -> Result<(), AppError> {
        let id = parse(&connection)?;
        self.edit(move |prefs| {
            if let Some(from) = prefs.hosts.iter().position(|i| *i == id) {
                prefs.hosts.remove(from);
                prefs.hosts.insert((to as usize).min(prefs.hosts.len()), id);
            }
            Ok(())
        })
        .await
    }

    pub async fn set_style(&self, style: PinStyle) -> Result<(), AppError> {
        self.edit(move |p| {
            p.style = style;
            Ok(())
        })
        .await
    }

    pub async fn set_metrics(&self, metrics: Vec<PinMetric>) -> Result<(), AppError> {
        if !valid_metrics(&metrics) {
            return Err(app_error(&Text::new("pin-metrics")));
        }
        self.edit(move |p| {
            p.metrics = p.metric_order.iter().copied().filter(|m| metrics.contains(m)).collect();
            Ok(())
        })
        .await
    }

    pub async fn set_metric_order(&self, order: Vec<PinMetric>) -> Result<(), AppError> {
        if !valid_order(&order) {
            return Err(app_error(&Text::new("pin-metrics")));
        }
        self.edit(move |p| {
            p.metric_order = order;
            p.metrics = p.metric_order.iter().copied().filter(|m| p.metrics.contains(m)).collect();
            Ok(())
        })
        .await
    }

    pub async fn set_show_names(&self, show: bool) -> Result<(), AppError> {
        self.edit(move |p| {
            p.show_names = show;
            Ok(())
        })
        .await
    }

    pub async fn set_hide_when_locked(&self, hide: bool) -> Result<(), AppError> {
        self.edit(move |p| {
            p.hide_when_locked = hide;
            Ok(())
        })
        .await
    }

    pub async fn set_hide_default(&self, hide: bool) -> Result<(), AppError> {
        self.edit(move |p| {
            p.hide_default = hide;
            Ok(())
        })
        .await
    }

    pub fn system_woke(&self) {
        let mut state = self.inner.state.lock().unwrap();
        for row in state.rows.values_mut().filter(|r| matches!(r.state, PinState::Live | PinState::Reconnecting)) {
            row.handle.reconnect();
        }
    }

    pub fn retry(&self, connection: String) {
        let Ok(id) = parse(&connection) else { return };
        let generation = {
            let mut state = self.inner.state.lock().unwrap();
            let Some(row) = state.rows.get_mut(&id) else { return };
            if !matches!(row.state, PinState::Reconnecting | PinState::NeedsTrust | PinState::Failed) {
                return;
            }
            if row.handle.reconnect() {
                return;
            }
            state.generation += 1;
            let generation = state.generation;
            let row = state.rows.get_mut(&id).unwrap();
            row.state = PinState::Connecting;
            row.reason = None;
            row.generation = generation;
            row.handle = Handle::Starting { retry: false };
            generation
        };
        self.inner.notify();
        self.inner.launch(id, generation);
    }
}

impl Pins {
    pub(crate) fn new(core: Arc<Core>) -> Self {
        Self {
            inner: Arc::new(Inner {
                core,
                monitor: OnceLock::new(),
                edit: AsyncMutex::default(),
                state: Mutex::default(),
            }),
        }
    }

    async fn edit(&self, change: impl FnOnce(&mut Pinned) -> Result<(), Text> + Send + 'static) -> Result<(), AppError> {
        let inner = self.inner.clone();
        self.inner
            .core
            .exec(async move {
                let edit = inner.edit.lock().await;
                inner.core.admit()?;
                inner.persist(change).await?;
                drop(edit);
                inner.notify();
                Ok(())
            })
            .await
    }

    pub(crate) fn attach_monitor(&self, monitor: &Arc<Monitor>) {
        self.inner.monitor.set(Arc::downgrade(monitor)).unwrap();
    }

    pub(crate) fn count(&self) -> u32 {
        self.inner.state.lock().unwrap().rows.len() as u32
    }

    pub(crate) async fn catalog_edit(&self) -> MutexGuard<'_, ()> {
        self.inner.edit.lock().await
    }

    pub(crate) fn hosts_changed(&self, catalog: &Catalog, edit: MutexGuard<'_, ()>) -> impl Future<Output = ()> + use<> {
        self.inner.replace(Some(catalog), edit)
    }

    pub(crate) async fn trust_changed(&self) {
        let edit = self.inner.edit.lock().await;
        self.inner.replace(None, edit).await;
    }

    pub(crate) async fn removed(&self, ids: &[Uuid]) -> Result<(), AppError> {
        self.inner.remove(ids, false).await
    }

    pub(crate) fn close(&self) {
        let mut state = self.inner.state.lock().unwrap();
        state.closed = true;
        if state.rows.is_empty() {
            return;
        }
        let stopped: Vec<_> = state
            .rows
            .drain()
            .filter_map(|(_, row)| row.handle.into_link())
            .map(|link| (link, self.inner.core.busy.start()))
            .collect();
        let monitored = self.inner.update_monitor(&mut state);
        drop(state);
        self.inner.publish(monitored);
        for (link, working) in stopped {
            self.inner.stop(link, working);
        }
    }
}

impl Inner {
    async fn persist(&self, edit: impl FnOnce(&mut Pinned) -> Result<(), Text>) -> Result<(), AppError> {
        if let Some(written) = self.core.settings.edit_pins(edit).map_err(|text| app_error(&text))? {
            settings::wait(written).await?;
        }
        Ok(())
    }

    async fn start(self: &Arc<Self>) -> Result<(), AppError> {
        let edit = self.edit.lock().await;
        self.core.admit()?;
        if self.state.lock().unwrap().started {
            return Ok(());
        }
        if !self.core.settings.loaded() {
            return Err(failed(&BackendError::Unavailable));
        }
        let hosts = self.core.settings.pinned().hosts;
        let mut launches = Vec::new();
        if !hosts.is_empty() {
            let catalog = self.core.backend.connections().await.map_err(|e| failed(&e))?;
            let profiles: Vec<_> = hosts.iter().filter_map(|id| catalog.iter().find(|p| p.id == *id)).collect();
            self.persist(|p| {
                p.hosts = profiles.iter().map(|p| p.id).collect();
                Ok(())
            })
            .await?;
            let mut state = self.state.lock().unwrap();
            for p in profiles {
                if !state.rows.contains_key(&p.id) {
                    launches.push((p.id, state.register(p, &catalog)?));
                }
            }
        }
        self.state.lock().unwrap().started = true;
        drop(edit);
        if !launches.is_empty() {
            self.notify();
        }
        for (id, generation) in launches {
            self.launch(id, generation);
        }
        Ok(())
    }

    async fn pin(self: &Arc<Self>, id: Uuid) -> Result<(), AppError> {
        let edit = self.edit.lock().await;
        self.core.admit()?;
        if self.state.lock().unwrap().rows.contains_key(&id) {
            return Ok(());
        }
        let catalog = self.core.backend.connections().await.map_err(|e| failed(&e))?;
        let profile = complete_profile(&catalog, id).map_err(|e| failed(&BackendError::Connection(e)))?;
        self.persist(|p| {
            if !p.hosts.contains(&id) {
                if p.hosts.len() == LIMIT {
                    return Err(Text::new("pin-limit"));
                }
                p.hosts.push(id);
            }
            Ok(())
        })
        .await?;
        let generation = self.state.lock().unwrap().register(profile, &catalog)?;
        drop(edit);
        self.notify();
        self.launch(id, generation);
        Ok(())
    }

    fn notify(&self) {
        self.core.notify(ModelId::Pins);
    }

    fn update_monitor(&self, state: &mut State) -> bool {
        state.seq += 1;
        self.monitor.get().and_then(Weak::upgrade).is_some_and(|monitor| {
            let lines = state.rows.iter().filter_map(|(&id, row)| Some((id, row.line?))).collect();
            monitor.update_pins(state.seq, lines)
        })
    }

    fn publish(&self, monitored: bool) {
        if monitored {
            self.core.notify_many(&[ModelId::Pins, ModelId::Monitor]);
        } else {
            self.notify();
        }
    }

    async fn remove(&self, ids: &[Uuid], user_edit: bool) -> Result<(), AppError> {
        let edit = self.edit.lock().await;
        if user_edit {
            self.core.admit()?;
        }
        let result = self
            .persist(|p| {
                p.hosts.retain(|id| !ids.contains(id));
                Ok(())
            })
            .await;
        if user_edit && result.is_err() {
            return result;
        }
        let (stopped, monitored) = {
            let mut state = self.state.lock().unwrap();
            let mut stopped = Vec::new();
            let mut changed = false;
            for id in ids {
                if let Some(row) = state.rows.remove(id) {
                    changed = true;
                    if let Some(link) = row.handle.into_link() {
                        stopped.push((link, self.core.busy.start()));
                    }
                }
            }
            (stopped, changed.then(|| self.update_monitor(&mut state)))
        };
        drop(edit);
        #[cfg(test)]
        if let Some(resume) = crate::testing::BEFORE_UNPIN_NOTIFY.take() {
            let _ = resume.await;
        }
        if let Some(monitored) = monitored {
            self.publish(monitored);
        }
        for (link, _working) in stopped {
            link.stop().await;
        }
        result
    }

    fn replace(self: &Arc<Self>, catalog: Option<&Catalog>, edit: MutexGuard<'_, ()>) -> impl Future<Output = ()> + use<> {
        let mut state = self.state.lock().unwrap();
        let State { rows, generation, .. } = &mut *state;
        let mut launches = Vec::new();
        let mut changed = false;
        for (&id, row) in rows {
            if let Some(catalog) = catalog {
                let Some(profile) = catalog.profile(id) else { continue };
                let address = address(profile);
                changed |= row.name != profile.name || row.address != address;
                row.name.clone_from(&profile.name);
                row.address = address;
                let route = route(profile, |hop| catalog.profile(hop));
                if row.route == route {
                    continue;
                }
                row.route = route;
            }
            *generation += 1;
            row.generation = *generation;
            row.state = PinState::Connecting;
            row.reason = None;
            row.line = None;
            let old = std::mem::replace(&mut row.handle, Handle::Starting { retry: false }).into_link();
            launches.push((id, *generation, old, row.released.clone(), self.core.busy.start()));
        }
        let monitored = (!launches.is_empty()).then(|| self.update_monitor(&mut state));
        drop(state);
        drop(edit);
        if let Some(monitored) = monitored {
            self.publish(monitored);
        } else if changed {
            self.notify();
        }
        let mut tasks = Vec::new();
        for (id, generation, old, released, working) in launches {
            let inner = self.clone();
            tasks.push(self.core.spawn(async move {
                let _working = working;
                if let Some(link) = old {
                    link.stop().await;
                } else if let Some(mut released) = released {
                    let _ = released.changed().await;
                }
                inner.launch(id, generation);
            }));
        }
        async move {
            for task in tasks {
                let _ = task.await;
            }
        }
    }

    fn launch(self: &Arc<Self>, id: Uuid, generation: u64) {
        let (working, release) = {
            let mut state = self.state.lock().unwrap();
            let Some(row) = state.rows.get_mut(&id).filter(|r| r.generation == generation) else {
                return;
            };
            let (release, released) = watch::channel(());
            row.released = Some(released);
            (self.core.busy.start(), release)
        };
        let weak = Arc::downgrade(self);
        let result = self.core.backend.start_pin(
            id,
            Box::new(move |event| {
                if let Some(inner) = weak.upgrade() {
                    inner.event(id, generation, event);
                }
            }),
        );
        let result = result.map(|link| RunningLink { link, release });
        let mut state = self.state.lock().unwrap();
        let row = state.rows.get_mut(&id).filter(|r| r.generation == generation);
        match (row, result) {
            (Some(row), Ok(running)) => {
                if matches!(row.handle, Handle::Starting { retry: true }) {
                    running.link.reconnect_now();
                }
                row.handle = Handle::Running(running);
            }
            (None, Ok(link)) => {
                drop(state);
                self.stop(link, working);
            }
            (Some(row), Err(error)) => {
                row.handle = Handle::Unavailable;
                row.fail(match &error {
                    BackendError::Manager(e) => Some(e),
                    _ => None,
                });
                let monitored = self.update_monitor(&mut state);
                drop(state);
                self.publish(monitored);
            }
            (None, Err(_)) => {}
        }
    }

    fn event(&self, id: Uuid, generation: u64, event: SessionEvent) {
        let mut state = self.state.lock().unwrap();
        let Some(row) = state.rows.get_mut(&id).filter(|r| r.generation == generation) else {
            return;
        };
        match event {
            SessionEvent::Bound(line) => {
                row.state = PinState::Live;
                row.line = Some(line);
                row.reason = None;
            }
            SessionEvent::Disconnected(_) | SessionEvent::Reconnecting { .. } => {
                row.state = PinState::Reconnecting;
                row.line = None;
                row.reason = None;
            }
            SessionEvent::ReconnectFailed(e) => row.fail(Some(&e)),
            SessionEvent::Reconnected | SessionEvent::Keeping(_) | SessionEvent::Exited(_) | SessionEvent::AgentForwardingRefused => return,
        }
        let monitored = self.update_monitor(&mut state);
        drop(state);
        self.publish(monitored);
    }

    fn stop(&self, link: RunningLink, working: Working) {
        self.core.spawn(async move {
            let _working = working;
            link.stop().await;
        });
    }
}

impl State {
    fn register(&mut self, profile: &ConnectionProfile, catalog: &[ConnectionProfile]) -> Result<u64, AppError> {
        if self.closed {
            return Err(failed(&BackendError::Unavailable));
        }
        self.generation += 1;
        self.rows.insert(
            profile.id,
            Row {
                generation: self.generation,
                route: route(profile, |hop| catalog.iter().find(|p| p.id == hop)),
                name: profile.name.clone(),
                address: address(profile),
                state: PinState::Connecting,
                line: None,
                reason: None,
                handle: Handle::Starting { retry: false },
                released: None,
            },
        );
        Ok(self.generation)
    }
}

impl Handle {
    fn reconnect(&mut self) -> bool {
        match self {
            Self::Starting { retry } => *retry = true,
            Self::Running(running) => running.link.reconnect_now(),
            Self::Unavailable => return false,
        }
        true
    }

    fn into_link(self) -> Option<RunningLink> {
        match self {
            Self::Running(link) => Some(link),
            _ => None,
        }
    }
}

impl Row {
    fn fail(&mut self, error: Option<&ManagerError>) {
        self.line = None;
        self.state = PinState::Failed;
        self.reason = Some(Text::new(match error {
            Some(ManagerError::HostKey { state, .. }) => {
                self.state = PinState::NeedsTrust;
                match state {
                    TrustState::Unknown => "pin-key-unknown",
                    TrustState::Mismatch { .. } | TrustState::Revoked => "pin-key-changed",
                    TrustState::Undecidable(_) | TrustState::Trusted => "pin-key-undecidable",
                }
            }
            Some(ManagerError::HostKeyUnexpected { .. }) => {
                self.state = PinState::NeedsTrust;
                "pin-key-changed"
            }
            Some(ManagerError::Connect(ConnectError::Auth {
                error: AuthError::InteractionRequired,
                ..
            })) => "pin-interaction",
            Some(ManagerError::Profile(ConnectionError::Incomplete { .. })) => "error-connection-incomplete",
            _ => "pin-failed",
        }));
    }
}

pub(crate) fn route<'a>(profile: &ConnectionProfile, lookup: impl Fn(Uuid) -> Option<&'a ConnectionProfile>) -> Vec<(Uuid, u64)> {
    profile
        .jump
        .iter()
        .filter_map(|&id| lookup(id).map(|hop| (id, hop.revision)))
        .chain([(profile.id, profile.revision)])
        .collect()
}

pub(crate) fn complete_profile(catalog: &[ConnectionProfile], id: Uuid) -> Result<&ConnectionProfile, ConnectionError> {
    let lookup = |id| catalog.iter().find(|p| p.id == id).ok_or(ConnectionError::NotFound);
    let profile = lookup(id)?;
    check_route(profile, |id| catalog.iter().find(|p| p.id == id))?;
    Ok(profile)
}

pub(crate) fn check_route<'a>(profile: &ConnectionProfile, lookup: impl Fn(Uuid) -> Option<&'a ConnectionProfile>) -> Result<(), ConnectionError> {
    if !profile.incomplete.is_empty() {
        return Err(ConnectionError::Incomplete { connection: profile.id });
    }
    for &id in &profile.jump {
        if !lookup(id).ok_or(ConnectionError::NotFound)?.incomplete.is_empty() {
            return Err(ConnectionError::Incomplete { connection: id });
        }
    }
    Ok(())
}

fn missing() -> AppError {
    failed(&BackendError::Connection(ConnectionError::NotFound))
}
fn parse(id: &str) -> Result<Uuid, AppError> {
    Uuid::parse_str(id).map_err(|_| missing())
}

#[cfg(test)]
mod tests;
