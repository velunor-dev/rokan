//! Background connections: trusted non-interactive transports without a terminal, kept across ordinary app locks.
//! `wanted` names the hosts: the pinned ones, those with the agent while automatic connections are on, and those asked
//! for in this run. A host disconnected in this run is left out until it is connected again, unless it is pinned.
//! `sync` makes the rows follow that list.
//!
//! Serialize membership and catalog changes through persistence and row registration.
//! Release the Hosts lock before updating this model because Monitor can look up host names.
//! Publish sequenced lines to Monitor and statuses to Hosts under the state lock. Release model
//! and edit locks before starting links or notifying observers.
//!
//! Register generations before dialing because callbacks can be synchronous. Reject stale
//! callbacks and stop late handles. Replacements wait for their predecessor's release,
//! including a start still in flight. Independent tasks hold `Busy` through cleanup even
//! if a reload is cancelled. A committed deletion releases the connection despite a failed
//! settings write. Startup prunes stale pins.

use crate::app::{AppError, Core, ModelId, failed};
use crate::backend::{BackendError, PinLink};
use crate::hosts::{Catalog, HostStatus, Hosts, address};
use crate::i18n::Text;
use crate::monitor::Monitor;
use crate::pins::{PinRow, PinState, parse, persist, route};
use crate::sessions::Working;
use rokan_core::connections::{ConnectionError, ConnectionProfile};
use rokan_core::ssh::{AuthError, ConnectError, Line, ManagerError, SessionEvent, TrustState};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use tokio::sync::{Mutex as AsyncMutex, MutexGuard, watch};
use uuid::Uuid;

#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct Background {
    inner: Arc<Inner>,
}

struct Inner {
    core: Arc<Core>,
    models: OnceLock<(Weak<Monitor>, Weak<Hosts>)>,
    edit: AsyncMutex<()>,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    rows: HashMap<Uuid, Row>,
    asked: HashSet<Uuid>,
    stopped: HashSet<Uuid>,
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
    terminal: bool,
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
impl Background {
    /// Connects a host without a terminal, for this run only.
    pub async fn ask(&self, connection: String) -> Result<(), AppError> {
        let id = parse(&connection)?;
        let inner = self.inner.clone();
        self.inner
            .core
            .exec(async move {
                let edit = inner.edit.lock().await;
                inner.core.admit()?;
                {
                    let mut state = inner.state.lock().unwrap();
                    state.stopped.remove(&id);
                    state.asked.insert(id);
                }
                inner.connect(id, edit).await
            })
            .await
    }

    pub fn retry(&self, connection: String) {
        if let Ok(id) = parse(&connection) {
            self.inner.retry(id);
        }
    }

    pub fn system_woke(&self) {
        let mut state = self.inner.state.lock().unwrap();
        for row in state.rows.values_mut().filter(|r| matches!(r.state, PinState::Live | PinState::Reconnecting)) {
            row.handle.reconnect();
        }
    }
}

impl Background {
    pub(crate) fn new(core: Arc<Core>) -> Self {
        Self {
            inner: Arc::new(Inner {
                core,
                models: OnceLock::new(),
                edit: AsyncMutex::default(),
                state: Mutex::default(),
            }),
        }
    }

    pub(crate) fn attach(&self, monitor: &Arc<Monitor>, hosts: &Arc<Hosts>) {
        assert!(self.inner.models.set((Arc::downgrade(monitor), Arc::downgrade(hosts))).is_ok());
    }

    pub(crate) async fn start(&self) -> Result<(), AppError> {
        let inner = self.inner.clone();
        self.inner.core.exec(async move { inner.start().await }).await
    }

    /// Remembers whether the host has a working agent, which decides if it connects automatically.
    pub(crate) fn probed(&self, id: Uuid, works: bool) {
        let settings = &self.inner.core.settings;
        if !works {
            let mut state = self.inner.state.lock().unwrap();
            // Removing the agent leaves the connection for this run: OpenSSH may be removed over it next.
            if state.rows.contains_key(&id) && settings.auto_connected().contains(&id) {
                state.asked.insert(id);
            }
        }
        settings.record_agents(&[id], works);
        if works {
            self.ensure(id);
        }
    }

    /// A terminal of the host has connected, so a disconnect before it no longer counts.
    pub(crate) fn resume(&self, id: Uuid) {
        self.inner.state.lock().unwrap().stopped.remove(&id);
        self.ensure(id);
    }

    /// Whether the host has or awaits a background connection.
    pub(crate) fn holds(&self, id: Uuid) -> bool {
        self.inner.state.lock().unwrap().rows.contains_key(&id)
    }

    fn ensure(&self, id: Uuid) {
        let inner = self.inner.clone();
        drop(self.inner.core.spawn(async move {
            let edit = inner.edit.lock().await;
            let _ = inner.connect(id, edit).await;
        }));
    }

    /// Leaves the host alone for the rest of this run. A pinned host stays connected.
    pub(crate) fn stop(&self, id: Uuid) {
        {
            let mut state = self.inner.state.lock().unwrap();
            state.asked.remove(&id);
            state.stopped.insert(id);
        }
        let inner = self.inner.clone();
        drop(self.inner.core.spawn(async move {
            let edit = inner.edit.lock().await;
            let _ = inner.sync(&[], edit).await;
        }));
    }

    pub(crate) async fn refresh(&self) -> Result<(), AppError> {
        let inner = self.inner.clone();
        self.inner
            .core
            .exec(async move {
                let edit = inner.edit.lock().await;
                inner.sync(&[], edit).await
            })
            .await
    }

    pub(crate) fn rows(&self, hosts: &[Uuid], lang: &str) -> Vec<PinRow> {
        let state = self.inner.state.lock().unwrap();
        let row = |id: &Uuid| {
            let row = state.rows.get(id)?;
            Some(PinRow {
                connection: id.to_string(),
                name: row.name.clone(),
                address: row.address.clone(),
                state: row.state,
                reason: row.reason.as_ref().map(|r| r.render(lang)),
            })
        };
        hosts.iter().filter_map(row).collect()
    }

    pub(crate) async fn catalog_edit(&self) -> MutexGuard<'_, ()> {
        self.inner.edit.lock().await
    }

    pub(crate) fn fill(&self, catalog: &[ConnectionProfile], edit: MutexGuard<'_, ()>) -> Result<(), AppError> {
        self.inner.fill(catalog, edit)
    }

    pub(crate) async fn sync(&self, edit: MutexGuard<'_, ()>) -> Result<(), AppError> {
        self.inner.sync(&[], edit).await
    }

    pub(crate) fn hosts_changed(&self, catalog: &Catalog, edit: MutexGuard<'_, ()>) -> impl Future<Output = ()> + use<> {
        self.inner.replace(Some(catalog), edit)
    }

    pub(crate) async fn trust_changed(&self) {
        let edit = self.inner.edit.lock().await;
        self.inner.replace(None, edit).await;
    }

    pub(crate) async fn removed(&self, ids: &[Uuid]) -> Result<(), AppError> {
        let edit = self.inner.edit.lock().await;
        self.inner.core.settings.record_agents(ids, false);
        let saved = persist(&self.inner.core, |p| {
            p.hosts.retain(|id| !ids.contains(id));
            Ok(())
        })
        .await;
        self.inner.state.lock().unwrap().asked.retain(|id| !ids.contains(id));
        let _ = self.inner.sync(ids, edit).await;
        saved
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
        let changed = self.inner.update(&mut state);
        drop(state);
        self.inner.core.notify_many(&changed);
        for (link, working) in stopped {
            self.inner.stop(link, working);
        }
    }
}

impl Inner {
    async fn start(self: &Arc<Self>) -> Result<(), AppError> {
        let edit = self.edit.lock().await;
        self.core.admit()?;
        if self.state.lock().unwrap().started {
            return Ok(());
        }
        let settings = &self.core.settings;
        if !settings.loaded() {
            return Err(failed(&BackendError::Unavailable));
        }
        let pinned = settings.pinned().hosts;
        if pinned.is_empty() && settings.auto_connected().is_empty() {
            self.state.lock().unwrap().started = true;
            return Ok(());
        }
        let catalog = self.core.backend.connections().await.map_err(|e| failed(&e))?;
        persist(&self.core, |p| {
            p.hosts.retain(|id| catalog.iter().any(|profile| profile.id == *id));
            Ok(())
        })
        .await?;
        self.state.lock().unwrap().started = true;
        self.fill(&catalog, edit)
    }

    fn wanted(&self, state: &State) -> HashSet<Uuid> {
        let settings = &self.core.settings;
        let auto = if state.started { settings.auto_connected() } else { Vec::new() };
        let mut wanted: HashSet<_> = auto.into_iter().chain(state.asked.iter().copied()).collect();
        wanted.retain(|id| !state.stopped.contains(id));
        wanted.extend(settings.pinned().hosts);
        wanted
    }

    async fn connect(self: &Arc<Self>, id: Uuid, edit: MutexGuard<'_, ()>) -> Result<(), AppError> {
        let present = {
            let state = self.state.lock().unwrap();
            if !self.wanted(&state).contains(&id) {
                return Ok(());
            }
            state.rows.contains_key(&id)
        };
        if !present {
            return self.sync(&[], edit).await;
        }
        drop(edit);
        self.retry(id);
        Ok(())
    }

    /// Drops the rows of `gone` and of hosts no longer wanted, and adds the missing ones.
    async fn sync(self: &Arc<Self>, gone: &[Uuid], edit: MutexGuard<'_, ()>) -> Result<(), AppError> {
        let (stopped, missing, changed) = {
            let mut state = self.state.lock().unwrap();
            let mut wanted = self.wanted(&state);
            wanted.retain(|id| !gone.contains(id));
            let stopped: Vec<_> = state
                .rows
                .extract_if(|id, _| !wanted.contains(id))
                .filter_map(|(_, row)| row.handle.into_link())
                .map(|link| (link, self.core.busy.start()))
                .collect();
            let missing = !state.closed && wanted.iter().any(|id| !state.rows.contains_key(id));
            (stopped, missing, self.update(&mut state))
        };
        let edit = missing.then_some(edit);
        #[cfg(test)]
        if let Some(resume) = crate::testing::BEFORE_UNPIN_NOTIFY.take() {
            let _ = resume.await;
        }
        self.core.notify_many(&changed);
        let filled = match edit {
            Some(edit) => match self.core.backend.connections().await {
                Ok(catalog) => self.fill(&catalog, edit),
                Err(e) => Err(failed(&e)),
            },
            None => Ok(()),
        };
        for (link, _working) in stopped {
            link.stop().await;
        }
        filled
    }

    fn fill(self: &Arc<Self>, catalog: &[ConnectionProfile], edit: MutexGuard<'_, ()>) -> Result<(), AppError> {
        let mut state = self.state.lock().unwrap();
        if state.closed {
            return Err(failed(&BackendError::Unavailable));
        }
        let wanted = self.wanted(&state);
        let mut launches = Vec::new();
        for profile in catalog.iter().filter(|p| wanted.contains(&p.id)) {
            if !state.rows.contains_key(&profile.id) {
                launches.push((profile.id, state.register(profile, catalog)));
            }
        }
        let changed = self.update(&mut state);
        drop(state);
        drop(edit);
        self.core.notify_many(&changed);
        for (id, generation) in launches {
            self.launch(id, generation);
        }
        Ok(())
    }

    fn update(&self, state: &mut State) -> Vec<ModelId> {
        let mut changed = vec![ModelId::Pins];
        state.seq += 1;
        let Some((monitor, hosts)) = self.models.get().and_then(|(m, h)| Some((m.upgrade()?, h.upgrade()?))) else {
            return changed;
        };
        let lines = state.rows.iter().filter_map(|(&id, row)| Some((id, row.line?))).collect();
        if monitor.update_pins(state.seq, lines) {
            changed.push(ModelId::Monitor);
        }
        let pinned = self.core.settings.pinned().hosts;
        let statuses = state.rows.iter().map(|(id, row)| (*id, row.status(pinned.contains(id)))).collect();
        changed.extend(hosts.update_background(statuses));
        changed
    }

    fn retry(self: &Arc<Self>, id: Uuid) {
        let mut state = self.state.lock().unwrap();
        let Some(row) = state.rows.get_mut(&id) else { return };
        if !matches!(row.state, PinState::Reconnecting | PinState::NeedsTrust | PinState::Failed) || row.handle.reconnect() {
            return;
        }
        row.state = PinState::Connecting;
        row.reason = None;
        row.handle = Handle::Starting { retry: false };
        state.generation += 1;
        let generation = state.generation;
        state.rows.get_mut(&id).unwrap().generation = generation;
        let changed = self.update(&mut state);
        drop(state);
        self.core.notify_many(&changed);
        self.launch(id, generation);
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
        let published = (!launches.is_empty()).then(|| self.update(&mut state));
        drop(state);
        drop(edit);
        if let Some(published) = published {
            self.core.notify_many(&published);
        } else if changed {
            self.core.notify(ModelId::Pins);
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
                let changed = self.update(&mut state);
                drop(state);
                self.core.notify_many(&changed);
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
        let changed = self.update(&mut state);
        drop(state);
        self.core.notify_many(&changed);
    }

    fn stop(&self, link: RunningLink, working: Working) {
        self.core.spawn(async move {
            let _working = working;
            link.stop().await;
        });
    }
}

impl State {
    fn register(&mut self, profile: &ConnectionProfile, catalog: &[ConnectionProfile]) -> u64 {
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
                terminal: false,
                handle: Handle::Starting { retry: false },
                released: None,
            },
        );
        self.generation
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
    fn status(&self, pinned: bool) -> HostStatus {
        let (reason, terminal) = match self.state {
            PinState::Live => return HostStatus::Connected { sessions: 0 },
            // Disconnecting does not stop a pinned host, so its button opens a terminal instead.
            PinState::Connecting => (None, pinned),
            PinState::Reconnecting => (Some("background-retrying".into()), false),
            PinState::NeedsTrust | PinState::Failed => (self.reason.as_ref().map(|text| text.id.into()), self.terminal),
        };
        HostStatus::Background { reason, terminal }
    }

    fn fail(&mut self, error: Option<&ManagerError>) {
        self.line = None;
        self.state = PinState::Failed;
        let (terminal, reason) = match error {
            Some(ManagerError::HostKey { state, .. }) => {
                self.state = PinState::NeedsTrust;
                let reason = match state {
                    TrustState::Unknown => "pin-key-unknown",
                    TrustState::Mismatch { .. } | TrustState::Revoked => "pin-key-changed",
                    TrustState::Undecidable(_) | TrustState::Trusted => "pin-key-undecidable",
                };
                (true, reason)
            }
            Some(ManagerError::HostKeyUnexpected { .. }) => {
                self.state = PinState::NeedsTrust;
                (true, "pin-key-changed")
            }
            Some(ManagerError::Connect(ConnectError::Auth {
                error: AuthError::InteractionRequired,
                ..
            })) => (true, "pin-interaction"),
            Some(ManagerError::Profile(ConnectionError::Incomplete { .. })) => (true, "error-connection-incomplete"),
            Some(ManagerError::Login(_)) => (false, "login-rejected"),
            _ => (false, "pin-failed"),
        };
        (self.terminal, self.reason) = (terminal, Some(Text::new(reason)));
    }
}

#[cfg(test)]
mod tests;
