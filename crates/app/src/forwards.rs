//! Stored port forwards and their live listeners. Only the latest reload may publish. Repeat
//! reads across a rule or host change. Apply rule removals even if host metadata failed.
//! A remote bind is a request and does not establish the server's actual listening address.
//!
//! Queue per rule before spawning work. Stop invalidates active and queued starts immediately.
//! A detached link counts against the next turn until stopped.
//! Recheck auto-start eligibility in the turn and the run generation after stopping an old
//! link. Persist edits before restarting. Only the save can publish an edit until the old listener stops.
//! Reconnect failure can leave a link holding the port.
//!
//! Never hold the model lock across backend calls or stops. Enable the idle waiter before
//! checking the generation so invalidation can cancel a dial even during a prompt. Reject
//! stale events and stop late links. A cancelled start may briefly retain its port while
//! the backend unwinds. On a borrowed runtime, stops can outlive the shutdown deadline
//! and keep the vault and data directory lock alive.

mod presentation;
pub use presentation::*;

use crate::app::{AppError, Core, ModelId, app_error};
use crate::backend::{BResult, BackendError, ForwardLink, SessionEvents};
use crate::errors::error_text;
use crate::format;
use crate::hosts::{ColumnDef, DetailLine, ScopeCounts, group_paths, natural};
use crate::i18n::{self, Arg, Text};
use crate::icons::Icon;
use crate::sessions::{Busy, SAMPLE, Working};
use crate::settings::{self, SortState};
use crate::sort::Columns;
use crate::text::TextQuery;
use crate::tray::{TrayForward, TrayForwardAction};
use jiff::Timestamp;
use jiff::tz::TimeZone;
use rokan_core::connections::{ConnectionError, ConnectionField};
use rokan_core::forwards::{Forward, ForwardDraft, ForwardKind};
use rokan_core::ssh::{AuthError, ConnectError, ForwardStats, ManagerError, SessionEvent};
use rokan_core::zone;
use std::cmp::Ordering;
use std::collections::{HashMap, VecDeque};
use std::iter;
use std::pin::pin;
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::select;
use tokio::sync::Notify;
use tokio::time::sleep;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum ForwardKindView {
    Local,
    Remote,
    Dynamic,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum ForwardState {
    Stopped,
    Starting,
    Running,
    Reconnecting,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ForwardRow {
    pub id: String,
    pub title: String,
    pub name: String,
    pub kind: ForwardKindView,
    pub bind: String,
    pub port: u16,
    pub target_host: String,
    pub target_port: u16,
    pub connection: String,
    pub host: String,
    pub connected: bool,
    pub auto_start: bool,
    pub state: ForwardState,
    pub detail: Option<String>,
    pub since: Option<i64>,
    pub open: u32,
    pub total: u64,
    pub sent: u64,
    pub received: u64,
    pub group: String,
    pub listen: String,
    pub target: String,
    pub link: String,
    pub tip: String,
    pub status: String,
    pub traffic_text: String,
    pub received_rates: Vec<Option<u64>>,
    pub sent_rates: Vec<Option<u64>>,
    pub speed: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum ForwardScope {
    #[default]
    All,
    Running,
    Stopped,
    Failed,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ForwardFilter {
    pub query: String,
    pub scope: ForwardScope,
    pub kind: Option<ForwardKindView>,
    pub connection: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ForwardSection {
    pub group: Option<String>,
    pub title: String,
    pub start: u32,
    pub count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ForwardHost {
    pub connection: String,
    pub name: String,
    pub count: u32,
    pub running: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ForwardsSnapshot {
    pub selection: Option<String>,
    pub panel_selection: Option<String>,
    pub collapsed: Vec<Option<String>>,
    pub list_version: u64,
    pub pending_switches: HashMap<String, bool>,
    pub revision: u64,
    pub loading: bool,
    pub rows: Vec<ForwardRow>,
    pub sections: Vec<ForwardSection>,
    pub columns: Vec<ColumnDef>,
    pub sort: SortState,
    pub filter: ForwardFilter,
    pub chips: ScopeCounts,
    pub total: u32,
    pub running: u32,
    pub stopped: u32,
    pub failed: u32,
    pub local: u32,
    pub remote: u32,
    pub dynamic: u32,
    pub hosts: Vec<ForwardHost>,
    pub active: u32,
    pub startable: u32,
    pub refresh_error: Option<String>,
    pub new_connection: Option<String>,
    pub stop_all_note: String,
    pub running_rows: Vec<ForwardRow>,
    pub all_rows: Vec<ForwardRow>,
    pub all_sections: Vec<ForwardSection>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ForwardInput {
    pub connection: String,
    pub name: String,
    pub kind: ForwardKindView,
    pub bind: String,
    pub port: String,
    pub target_host: String,
    pub target_port: String,
    pub auto_start: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ForwardPreview {
    pub from: ForwardNode,
    pub to: ForwardNode,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ForwardNode {
    pub title: String,
    pub address: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum ForwardField {
    Host,
    Bind,
    Port,
    TargetHost,
    TargetPort,
}

impl ForwardField {
    pub(crate) fn for_error(id: &str) -> Option<Self> {
        Some(match id {
            "forward-invalid-host" => Self::Host,
            "forward-invalid-bind" => Self::Bind,
            "forward-invalid-port" => Self::Port,
            "forward-invalid-target" => Self::TargetHost,
            "forward-invalid-target-port" => Self::TargetPort,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum ForwardAction {
    Start,
    Stop,
    Edit,
    RouteTest,
    CopyAddress,
    OpenInBrowser,
    Delete,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn forward_action_destructive(action: ForwardAction) -> bool {
    matches!(action, ForwardAction::Stop | ForwardAction::Delete)
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn forward_action_icon(action: ForwardAction) -> Icon {
    match action {
        ForwardAction::Start => Icon::Play,
        ForwardAction::Stop => Icon::Stop,
        ForwardAction::Edit => Icon::PencilSimple,
        ForwardAction::RouteTest => Icon::Path,
        ForwardAction::CopyAddress => Icon::Copy,
        ForwardAction::OpenInBrowser => Icon::ArrowSquareOut,
        ForwardAction::Delete => Icon::Trash,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ForwardMenuItem {
    pub action: ForwardAction,
    pub enabled: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ForwardDetails {
    pub address: String,
    pub reason: Option<String>,
    pub lines: Vec<DetailLine>,
    pub open: Option<String>,
    pub connections: Vec<ForwardConnection>,
    pub events: Vec<ForwardEvent>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ForwardConnection {
    pub client: String,
    pub opened: String,
    pub traffic: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ForwardEvent {
    pub time: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct HostChoice {
    pub id: String,
    pub name: String,
}

#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct Forwards {
    inner: Arc<Inner>,
}

struct Inner {
    core: Arc<Core>,
    state: Mutex<State>,
    idle: Notify,
    cold: tokio::sync::Mutex<()>,
}

#[derive(Default)]
struct State {
    selection: Option<String>,
    panel_selection: Option<String>,
    collapsed: Vec<Option<String>>,
    editing: Option<ForwardEdit>,
    edit_session: u64,
    list_version: u64,
    language: &'static str,
    next_switch: u64,
    switches: HashMap<String, (u64, bool)>,
    sessions_seq: u64,
    connected_hosts: Vec<String>,
    loads: u64,
    changes: u64,
    loaded: bool,
    serial: u64,
    revision: u64,
    forwards: Vec<Forward>,
    hosts: HashMap<Uuid, Host>,
    groups: Vec<(Uuid, String)>,
    filter: ForwardFilter,
    sort: Option<(SortState, SortKey)>,
    runs: HashMap<Uuid, Run>,
    slots: HashMap<Uuid, Slot>,
    refresh_error: Option<Text>,
    ticking: bool,
    events: HashMap<Uuid, VecDeque<(i64, Event)>>,
}

#[derive(PartialEq)]
struct Host {
    name: String,
    group: Option<usize>,
}

#[derive(Clone, Copy)]
enum SortKey {
    Name,
    Kind,
    Listen,
    Target,
    Host,
    Status,
}

const TABLE: &str = "forwards";
const HISTORY: usize = 300;
const EVENTS: usize = 20;
const CONNECTIONS: usize = 20;

type Column = (&'static str, Option<&'static str>, u32, u32, u32, Option<SortKey>);

const SORT: Columns<Column, SortKey> = Columns(&COLUMNS, |c| (c.0, c.5));
const COLUMNS: [Column; 8] = [
    ("toggle", None, 48, 44, 0, None),
    ("name", Some("forwards-column-name"), 112, 100, 0, Some(SortKey::Name)),
    ("kind", Some("forwards-column-kind"), 96, 80, 3, Some(SortKey::Kind)),
    ("listen", Some("forwards-column-listen"), 144, 100, 4, Some(SortKey::Listen)),
    ("target", Some("forwards-column-target"), 168, 100, 1, Some(SortKey::Target)),
    ("host", Some("forwards-column-host"), 80, 80, 2, Some(SortKey::Host)),
    ("status", Some("forwards-column-status"), 144, 100, 5, Some(SortKey::Status)),
    ("actions", None, 104, 100, 0, None),
];

#[derive(Default)]
struct Run {
    generation: u64,
    phase: Phase,
    link: Option<Box<dyn ForwardLink>>,
    since: Option<i64>,
    stats: ForwardStats,
    traffic: VecDeque<(u64, u64)>,
    rule: Option<ForwardDraft>,
}

#[derive(Default)]
enum Phase {
    #[default]
    Stopped,
    Starting,
    Running,
    Reconnecting(Text),
    Failed(Text),
}

enum Event {
    Created,
    Enabled { auto: bool },
    Disabled,
    Failed(Text),
}

#[derive(Default)]
struct Slot {
    jobs: VecDeque<(u64, Job)>,
    stopping: usize,
    stopped: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Job {
    Start,
    Save,
    Delete,
}

struct Turn {
    inner: Arc<Inner>,
    ticket: u64,
    id: Uuid,
}

type Halt = (Uuid, Box<dyn ForwardLink>, Working);

struct Claim {
    forward: Forward,
    generation: u64,
    old: Option<Halt>,
    working: Working,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Forwards {
    pub fn state(&self) -> ForwardsSnapshot {
        self.inner.lock().snapshot(i18n::current_tag())
    }

    pub async fn reload(&self) -> Result<(), AppError> {
        let inner = self.inner.clone();
        self.inner.core.exec(async move { inner.reload().await.map_err(|e| forward_error(&e)) }).await
    }

    pub fn set_filter(&self, filter: ForwardFilter) {
        self.inner.change(|state| {
            let old = std::mem::replace(&mut state.filter, filter);
            state.keep_filter();
            old != state.filter
        });
    }

    pub async fn set_sort(&self, column: String, ascending: bool) -> Result<(), AppError> {
        let (sort, key) = SORT.requested(column, ascending)?;
        let (written, changed) = {
            let mut state = self.inner.lock();
            let changed = state.sort.as_ref().map_or_else(|| default_sort().0 != sort, |(old, _)| *old != sort);
            let saved = sort.clone();
            let written = self.inner.core.settings.edit_table(TABLE, |table| table.sort = Some(saved))?;
            state.sort = Some((sort, key));
            state.list_version += u64::from(changed);
            (written, changed)
        };
        if changed {
            self.inner.core.notify_only(ModelId::Forwards);
        }
        settings::wait(written).await
    }

    pub async fn save(&self, id: Option<String>, input: ForwardInput) -> Result<String, AppError> {
        self.save_input(id, input, None).await
    }

    pub async fn delete(&self, id: String) -> Result<(), AppError> {
        let turn = self.inner.turn(parse_id(&id)?, Job::Delete);
        let inner = self.inner.clone();
        self.inner.core.exec(async move { inner.delete(turn).await }).await
    }

    pub async fn start(&self, id: String) -> Result<(), AppError> {
        let id = parse_id(&id)?;
        let inner = self.inner.clone();
        let turn = inner.turn(id, Job::Start);
        self.inner.core.exec(async move { inner.start(turn).await }).await
    }

    pub async fn stop(&self, id: String) {
        if let Ok(id) = Uuid::parse_str(&id) {
            self.inner.stop(Some(id)).await;
        }
    }

    pub async fn stop_all(&self) {
        self.inner.stop(None).await;
    }

    pub fn menu(&self, id: String) -> Vec<ForwardMenuItem> {
        use ForwardAction::{CopyAddress, Delete, Edit, OpenInBrowser, RouteTest, Start, Stop};
        let state = self.inner.lock();
        let Some(forward) = state.find(&id) else { return Vec::new() };
        let (draft, now) = (&forward.draft, state.state_of(forward.id));
        let item = |action, enabled| ForwardMenuItem { action, enabled };
        let mut items = vec![
            item(Start, startable(now)),
            item(Stop, now != ForwardState::Stopped),
            item(Edit, true),
            item(CopyAddress, !(draft.kind == ForwardKind::Remote && draft.bind.is_empty())),
        ];
        if draft.kind != ForwardKind::Dynamic {
            items.insert(3, item(RouteTest, true));
        }
        if draft.kind == ForwardKind::Local {
            items.push(item(OpenInBrowser, now == ForwardState::Running));
        }
        items.push(item(Delete, true));
        items
    }

    pub fn address(&self, id: String) -> String {
        let state = self.inner.lock();
        state
            .find(&id)
            .map_or_else(String::new, |forward| listen(&forward.draft.bind, forward.draft.port))
    }

    pub fn url(&self, id: String) -> Option<String> {
        let state = self.inner.lock();
        state.find(&id).and_then(|forward| url(&forward.draft))
    }

    pub fn input(&self, id: String) -> Option<ForwardInput> {
        self.inner.lock().input(&id)
    }

    pub fn preview(&self, input: ForwardInput) -> ForwardPreview {
        let lang = i18n::current();
        let kind = ForwardKind::from(input.kind);
        let listen = parse_port(input.port.trim())
            .filter(|_| kind == ForwardKind::Remote || !input.bind.is_empty())
            .map_or_else(String::new, |port| listen(&input.bind, port));
        let target_port = match kind {
            ForwardKind::Dynamic => Some(0),
            _ => parse_port(input.target_port.trim()).filter(|_| !input.target_host.trim().is_empty()),
        };
        let target = target_port.map_or_else(String::new, |port| target(kind, &input.target_host, port, &lang));
        let text = |id| Text::new(id).render(&lang);
        let host = Uuid::parse_str(&input.connection)
            .ok()
            .and_then(|id| self.inner.lock().hosts.get(&id).map(|host| host.name.clone()));
        let description = match &host {
            Some(host) if !listen.is_empty() && !target.is_empty() => Text::new(match kind {
                ForwardKind::Local => "forward-preview-local",
                ForwardKind::Remote => "forward-preview-remote",
                ForwardKind::Dynamic => "forward-preview-dynamic",
            })
            .arg("listen", Arg::Str(listen.clone()))
            .arg("target", Arg::Str(target.clone()))
            .arg("host", Arg::Str(host.clone()))
            .render(&lang),
            _ => String::new(),
        };
        let local = text("ui-forward-node-local");
        let host = host.unwrap_or_else(|| text("ui-forward-node-remote"));
        let (from, to) = if kind == ForwardKind::Remote { (host, local) } else { (local, host) };
        ForwardPreview {
            from: ForwardNode { title: from, address: listen },
            to: ForwardNode {
                title: to,
                address: if kind == ForwardKind::Dynamic { text("ui-forward-node-exit") } else { target },
            },
            description,
        }
    }

    pub fn details(&self, id: String) -> ForwardDetails {
        let lang = i18n::current();
        self.inner.lock().details(&id, Timestamp::now().as_second(), &zone::system(), &lang)
    }

    pub fn rows_for(&self, connection: String) -> Vec<ForwardRow> {
        let lang = i18n::current();
        let state = self.inner.lock();
        state
            .forwards
            .iter()
            .filter(|forward| forward.draft.connection.to_string() == connection)
            .map(|forward| state.row(forward, &lang).1)
            .collect()
    }

    pub async fn host_choices(&self) -> Result<Vec<HostChoice>, AppError> {
        let inner = self.inner.clone();
        self.inner
            .core
            .exec(async move {
                let connections = inner.core.backend.connections().await.map_err(|e| forward_error(&e))?;
                {
                    let mut state = inner.lock();
                    for profile in &connections {
                        state.hosts.entry(profile.id).or_insert_with(|| Host {
                            name: profile.name.clone(),
                            group: None,
                        });
                    }
                }
                let mut choices: Vec<HostChoice> = connections
                    .into_iter()
                    .map(|profile| HostChoice {
                        id: profile.id.to_string(),
                        name: profile.name,
                    })
                    .collect();
                choices.sort_by(|a, b| natural(&a.name.to_lowercase(), &b.name.to_lowercase()).then_with(|| a.id.cmp(&b.id)));
                Ok(choices)
            })
            .await
    }

    pub async fn set_auto_start(&self, id: String, on: bool) -> Result<(), AppError> {
        let id = parse_id(&id)?;
        let inner = self.inner.clone();
        let turn = inner.turn(id, Job::Save);
        self.inner.core.exec(async move { inner.set_auto_start(turn, on).await }).await
    }
}

impl Forwards {
    async fn save_input(&self, id: Option<String>, input: ForwardInput, session: Option<u64>) -> Result<String, AppError> {
        let id = id.as_deref().map(parse_id).transpose()?;
        let draft = input.draft()?;
        let inner = self.inner.clone();
        let turn = id.map(|id| inner.turn(id, Job::Save));
        self.inner
            .core
            .exec(async move {
                let id = inner.save(turn, draft).await?;
                if let Some(session) = session {
                    inner.change(|state| state.saved_edit(session, &id));
                }
                Ok(id)
            })
            .await
    }

    pub(crate) fn tray_forwards(&self) -> Vec<TrayForward> {
        let state = self.inner.lock();
        state
            .forwards
            .iter()
            .map(|forward| {
                let phase = state.state_of(forward.id);
                TrayForward {
                    id: forward.id.to_string(),
                    name: forward.draft.name.clone(),
                    state: phase,
                    action: Some(if in_scope(ForwardScope::Running, phase) {
                        TrayForwardAction::Stop
                    } else {
                        TrayForwardAction::Start
                    }),
                }
            })
            .collect()
    }

    pub(crate) fn new(core: Arc<Core>) -> Forwards {
        Forwards {
            inner: Arc::new(Inner {
                core,
                state: Mutex::default(),
                idle: Notify::new(),
                cold: tokio::sync::Mutex::new(()),
            }),
        }
    }

    pub(crate) async fn refresh(&self) {
        let _ = self.inner.reload().await;
    }

    pub(crate) async fn hosts_changed(&self) {
        let loaded = {
            let mut state = self.inner.lock();
            state.changes += 1;
            state.loaded
        };
        if loaded {
            self.refresh().await;
        }
    }

    pub(crate) fn connected(&self, connection: Uuid) {
        let inner = self.inner.clone();
        drop(self.inner.core.spawn(async move { inner.connected(connection).await }));
    }

    pub(crate) fn close_all(&self) {
        let halts: Vec<Halt> = {
            let mut guard = self.inner.lock();
            let state = &mut *guard;
            state.list_version += u64::from(!state.runs.is_empty());
            let runs: Vec<(Uuid, Run)> = state.runs.drain().collect();
            runs.into_iter()
                .filter_map(|(id, run)| Some(state.detach(id, run.link?, &self.inner.core.busy)))
                .collect()
        };
        self.inner.core.notify(ModelId::Forwards);
        self.inner.idle.notify_waiters();
        for halt in halts {
            let inner = self.inner.clone();
            drop(self.inner.core.spawn(async move { inner.halt(halt).await }));
        }
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        self.inner.lock().settle(self.id, |slot| slot.jobs.retain(|&(ticket, _)| ticket != self.ticket));
        self.inner.idle.notify_waiters();
    }
}

impl Turn {
    async fn wait(&self) {
        loop {
            let mut idle = pin!(self.inner.idle.notified());
            idle.as_mut().enable();
            let ready = {
                let state = self.inner.lock();
                let slot = &state.slots[&self.id];
                slot.stopping == 0 && slot.jobs.front().is_some_and(|&(ticket, _)| ticket == self.ticket)
            };
            if ready {
                return;
            }
            idle.await;
        }
    }
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    fn turn(self: &Arc<Self>, id: Uuid, job: Job) -> Turn {
        let mut state = self.lock();
        state.serial += 1;
        let ticket = state.serial;
        state.slots.entry(id).or_default().jobs.push_back((ticket, job));
        Turn {
            inner: self.clone(),
            id,
            ticket,
        }
    }

    async fn halt(&self, (id, link, working): Halt) {
        link.stop().await;
        self.lock().settle(id, |slot| slot.stopping -= 1);
        drop(working);
        self.idle.notify_waiters();
    }

    async fn halt_all(self: &Arc<Self>, halts: Vec<Halt>) {
        let tasks: Vec<_> = halts
            .into_iter()
            .map(|halt| {
                let inner = self.clone();
                self.core.spawn(async move { inner.halt(halt).await })
            })
            .collect();
        for task in tasks {
            let _ = task.await;
        }
    }

    async fn reload(self: &Arc<Self>) -> BResult<()> {
        let load = {
            let mut state = self.lock();
            state.loads += 1;
            state.loads
        };
        loop {
            let changes = self.lock().changes;
            let forwards = self.core.backend.forwards().await;
            let hosts = match forwards {
                Ok(_) => Some(self.hosts().await),
                Err(_) => None,
            };
            let (result, gone, changed, tray) = {
                let mut guard = self.lock();
                let state = &mut *guard;
                if state.loads != load {
                    return Ok(());
                }
                if state.changes != changes {
                    continue;
                }
                let sort = SORT.saved(self.core.settings.table(TABLE).as_ref());
                let effective = |sort: &Option<(SortState, SortKey)>| sort.clone().unwrap_or_else(default_sort).0;
                let mut changed = effective(&sort) != effective(&state.sort);
                state.sort = sort;
                let mut tray = false;
                let mut gone = Vec::new();
                let result = forwards.map(|mut forwards| {
                    let mut index: HashMap<_, _> = forwards.iter_mut().map(|f| (f.id, f)).collect();
                    for stored in &state.forwards {
                        if let Some(slot) = state.slots.get(&stored.id)
                            && matches!(slot.jobs.front(), Some((_, Job::Save)))
                            && let Some(row) = index.get_mut(&stored.id)
                        {
                            **row = stored.clone();
                        }
                    }
                    let ids: Vec<Uuid> = state.runs.keys().filter(|id| !index.contains_key(id)).copied().collect();
                    for id in ids {
                        if let Some(link) = state.runs.remove(&id).and_then(|run| run.link) {
                            gone.push(state.detach(id, link, &self.core.busy));
                        }
                    }
                    state.events.retain(|id, _| index.contains_key(id));
                    changed |= !state.loaded;
                    if state.forwards != forwards {
                        fn names(f: &Forward) -> (Uuid, &str) {
                            (f.id, &f.draft.name)
                        }
                        tray = state.forwards.iter().map(names).ne(forwards.iter().map(names));
                        changed = true;
                        state.revision += 1;
                    }
                    state.loaded = true;
                    state.forwards = forwards;
                    state.keep_filter();
                });
                let result = result.and_then(|()| {
                    hosts.map_or(Ok(()), |hosts| {
                        hosts.map(|(hosts, groups)| {
                            changed |= state.hosts != hosts || state.groups != groups;
                            (state.hosts, state.groups) = (hosts, groups);
                        })
                    })
                });
                let error = result.as_ref().err().map(forward_text);
                changed |= state.refresh_error != error;
                state.refresh_error = error;
                state.list_version += u64::from(changed);
                (result, gone, changed, tray)
            };
            if changed {
                self.publish(tray);
            }
            self.idle.notify_waiters();
            self.halt_all(gone).await;
            return result;
        }
    }

    async fn hosts(&self) -> BResult<(HashMap<Uuid, Host>, Vec<(Uuid, String)>)> {
        let connections = self.core.backend.connections().await?;
        let groups = self.core.backend.groups().await?;
        let groups: Vec<(Uuid, String)> = group_paths(&groups).into_iter().map(|(path, group)| (group.id, path)).collect();
        let index: HashMap<Uuid, usize> = groups.iter().enumerate().map(|(i, (id, _))| (*id, i)).collect();
        let hosts = connections
            .into_iter()
            .map(|profile| {
                let group = profile.group.and_then(|id| index.get(&id).copied());
                (profile.id, Host { name: profile.name, group })
            })
            .collect();
        Ok((hosts, groups))
    }

    async fn save(self: &Arc<Self>, turn: Option<Turn>, draft: ForwardDraft) -> Result<String, AppError> {
        if let Some(turn) = &turn {
            turn.wait().await;
        }
        let id = turn.as_ref().map(|turn| turn.id);
        let forward = self.core.backend.save_forward(id, draft).await.map_err(|e| forward_error(&e))?;
        if id.is_none() {
            self.lock().log(forward.id, Event::Created);
        }
        let mut claim = {
            let mut state = self.lock();
            let changed = state
                .runs
                .get(&forward.id)
                .is_some_and(|run| run.live() && run.rule.as_ref().is_some_and(|rule| !runs_alike(rule, &forward.draft)));
            (changed && self.core.admit().is_ok()).then(|| self.claim(&mut state, forward.clone()))
        };
        if let Some(old) = claim.as_mut().and_then(|claim| claim.old.take()) {
            self.halt(old).await;
        }
        if let Some(turn) = &turn {
            turn.wait().await;
        }
        let id = forward.id.to_string();
        self.apply(forward, claim.is_some());
        if let Some(claim) = claim {
            let _ = self.launch(claim, true).await;
        }
        let _ = self.reload().await;
        Ok(id)
    }

    async fn set_auto_start(&self, turn: Turn, on: bool) -> Result<(), AppError> {
        turn.wait().await;
        let id = turn.id;
        let draft = self.lock().forwards.iter().find(|forward| forward.id == id).map(|forward| ForwardDraft {
            auto_start: on,
            ..forward.draft.clone()
        });
        let draft = draft.ok_or_else(|| app_error(&Text::new("forward-not-found")))?;
        let forward = self.core.backend.save_forward(Some(id), draft).await.map_err(|e| forward_error(&e))?;
        self.apply(forward, false);
        Ok(())
    }

    fn publish(&self, tray: bool) {
        if tray {
            self.core.notify(ModelId::Forwards);
        } else {
            self.core.notify_only(ModelId::Forwards);
        }
    }

    fn apply(&self, forward: Forward, mut tray: bool) {
        {
            let mut state = self.lock();
            state.changes += 1;
            match state.forwards.iter_mut().find(|stored| stored.id == forward.id) {
                Some(stored) if *stored == forward && !tray => return,
                Some(stored) => {
                    tray |= stored.draft.name != forward.draft.name;
                    if *stored != forward {
                        *stored = forward;
                        state.revision += 1;
                    }
                }
                None => {
                    state.forwards.push(forward);
                    state.revision += 1;
                    tray = true;
                }
            }
            state.keep_filter();
            state.list_version += 1;
        }
        self.publish(tray);
    }

    async fn delete(self: &Arc<Self>, turn: Turn) -> Result<(), AppError> {
        let id = turn.id;
        self.stop(Some(id)).await;
        turn.wait().await;
        let deleted = self.core.backend.delete_forward(id).await;
        if deleted.is_ok() {
            {
                let mut state = self.lock();
                state.changes += 1;
                state.runs.remove(&id);
                state.events.remove(&id);
                if let Some(at) = state.forwards.iter().position(|forward| forward.id == id) {
                    state.forwards.remove(at);
                    state.list_version += 1;
                    state.revision += 1;
                }
                state.keep_filter();
            }
            self.core.notify(ModelId::Forwards);
        }
        let _ = self.reload().await;
        deleted.map_err(|e| forward_error(&e))
    }

    async fn start(self: &Arc<Self>, turn: Turn) -> Result<(), AppError> {
        let id = turn.id;
        {
            let state = self.lock();
            let starting = state.slots[&id].jobs.front().is_some_and(|&(_, job)| job == Job::Start);
            if starting && state.runs.get(&id).is_some_and(|run| matches!(run.phase, Phase::Starting)) {
                return Ok(());
            }
        }
        turn.wait().await;
        let claim = {
            let mut state = self.lock();
            if turn.ticket <= state.slots[&id].stopped {
                return Ok(());
            }
            self.core.admit()?;
            let forward = state.forwards.iter().find(|forward| forward.id == id).cloned();
            let forward = forward.ok_or_else(|| app_error(&Text::new("forward-not-found")))?;
            if state.runs.get(&id).is_some_and(|run| matches!(run.phase, Phase::Starting | Phase::Running)) {
                return Ok(());
            }
            self.claim(&mut state, forward)
        };
        self.core.notify(ModelId::Forwards);
        self.launch(claim, true).await.map_err(|e| forward_error(&e))
    }

    async fn stop(self: &Arc<Self>, id: Option<Uuid>) {
        if self.core.admit().is_err() {
            return;
        }
        let halts: Vec<Halt> = {
            let mut state = self.lock();
            let stopped = state.serial;
            let ids = if let Some(id) = id {
                if let Some(slot) = state.slots.get_mut(&id) {
                    slot.stopped = stopped;
                }
                vec![id]
            } else {
                for slot in state.slots.values_mut() {
                    slot.stopped = stopped;
                }
                state.runs.keys().copied().collect()
            };
            let ids: Vec<Uuid> = ids.into_iter().filter(|id| state.active(*id)).collect();
            if ids.is_empty() {
                return;
            }
            ids.into_iter()
                .filter_map(|id| {
                    state.log(id, Event::Disabled);
                    state.reset(id, Phase::Stopped, None, &self.core.busy).1
                })
                .collect()
        };
        self.core.notify(ModelId::Forwards);
        self.idle.notify_waiters();
        self.halt_all(halts).await;
    }

    async fn connected(self: &Arc<Self>, connection: Uuid) {
        {
            let _cold = self.cold.lock().await;
            loop {
                let loaded = self.lock().loaded;
                if loaded {
                    break;
                }
                if self.reload().await.is_err() && !self.lock().loaded {
                    return;
                }
            }
        }
        let ids: Vec<Uuid> = {
            let state = self.lock();
            state
                .forwards
                .iter()
                .filter(|forward| forward.draft.connection == connection && forward.draft.auto_start && !state.active(forward.id))
                .map(|forward| forward.id)
                .collect()
        };
        for id in ids {
            let inner = self.clone();
            let turn = self.turn(id, Job::Start);
            drop(self.core.spawn(async move { inner.auto_start(turn, connection).await }));
        }
    }

    async fn auto_start(self: &Arc<Self>, turn: Turn, connection: Uuid) {
        let id = turn.id;
        turn.wait().await;
        let claim = {
            let mut state = self.lock();
            if turn.ticket <= state.slots[&id].stopped {
                return;
            }
            let forward = state
                .forwards
                .iter()
                .find(|forward| forward.id == id && forward.draft.auto_start && forward.draft.connection == connection)
                .cloned();
            match forward {
                Some(forward) if self.core.admit().is_ok() && !state.active(id) => self.claim(&mut state, forward),
                _ => return,
            }
        };
        self.core.notify(ModelId::Forwards);
        let _ = self.launch(claim, false).await;
    }

    fn claim(&self, state: &mut State, forward: Forward) -> Claim {
        let (generation, old) = state.reset(forward.id, Phase::Starting, Some(forward.draft.clone()), &self.core.busy);
        Claim {
            forward,
            generation,
            old,
            working: self.core.busy.start(),
        }
    }

    async fn launch(self: &Arc<Self>, claim: Claim, interactive: bool) -> BResult<()> {
        let Claim {
            forward,
            generation,
            old,
            working,
        } = claim;
        if let Some(old) = old {
            self.halt(old).await;
        }
        let id = forward.id;
        let current = |state: &State| state.runs.get(&id).is_some_and(|run| run.generation == generation);
        if !current(&self.lock()) {
            return Ok(());
        }
        let mut start = self.core.backend.start_forward(forward, interactive, self.events(id, generation));
        let started = loop {
            let mut idle = pin!(self.idle.notified());
            idle.as_mut().enable();
            if !current(&self.lock()) {
                return Ok(());
            }
            select! {
                started = &mut start => break started,
                () = idle => {}
            }
        };
        let (late, result) = {
            let mut guard = self.lock();
            let state = &mut *guard;
            match (state.runs.get_mut(&id).filter(|run| run.generation == generation), started) {
                (Some(run), Ok(link)) => {
                    state.list_version += 1;
                    run.link = Some(link);
                    if matches!(run.phase, Phase::Starting) {
                        run.phase = Phase::Running;
                        run.since = Some(Timestamp::now().as_second());
                        state.log(id, Event::Enabled { auto: !interactive });
                    }
                    if !state.ticking {
                        state.ticking = true;
                        self.core.runtime.spawn(tick(Arc::downgrade(self)));
                    }
                    (None, Ok(()))
                }
                (
                    Some(_),
                    Err(BackendError::Manager(ManagerError::Connect(ConnectError::Auth {
                        error: AuthError::Cancelled, ..
                    }))),
                ) => {
                    state.reset(id, Phase::Stopped, None, &self.core.busy);
                    (None, Ok(()))
                }
                (Some(run), Err(e)) => {
                    state.list_version += 1;
                    run.phase = Phase::Failed(forward_text(&e));
                    state.log(id, Event::Failed(forward_text(&e)));
                    (None, Err(e))
                }
                (None, started) => (started.ok(), Ok(())),
            }
        };
        match late {
            Some(link) => link.stop().await,
            None => self.core.notify(ModelId::Forwards),
        }
        drop(working);
        result
    }

    fn events(self: &Arc<Self>, id: Uuid, generation: u64) -> SessionEvents {
        let model = Arc::downgrade(self);
        Box::new(move |event| {
            if let Some(inner) = model.upgrade() {
                inner.event(id, generation, event);
            }
        })
    }

    fn event(&self, id: Uuid, generation: u64, event: SessionEvent) {
        {
            let mut state = self.lock();
            let Some(run) = state.runs.get_mut(&id).filter(|run| run.generation == generation) else {
                return;
            };
            if matches!(event, SessionEvent::Disconnected(_) | SessionEvent::Reconnecting { .. }) {
                run.traffic.clear();
            }
            run.phase = match event {
                SessionEvent::Disconnected(_) => Phase::Reconnecting(Text::new("forward-reconnect-lost")),
                SessionEvent::Reconnecting { attempt, delay } => Phase::Reconnecting(
                    Text::new("forward-reconnecting")
                        .arg("secs", Arg::Num(i64::try_from(delay.as_secs()).unwrap_or(i64::MAX)))
                        .arg("attempt", Arg::Num(attempt.into())),
                ),
                SessionEvent::Reconnected => {
                    if !matches!(run.phase, Phase::Running) {
                        run.since = Some(Timestamp::now().as_second());
                    }
                    Phase::Running
                }
                SessionEvent::ReconnectFailed(e) => Phase::Failed(forward_text(&BackendError::Manager(e))),
                SessionEvent::Exited(_) | SessionEvent::Bound(_) | SessionEvent::Keeping(_) | SessionEvent::AgentForwardingRefused => return,
            };
            if let Phase::Failed(reason) = &run.phase {
                let reason = reason.clone();
                state.log(id, Event::Failed(reason));
            }
            state.list_version += 1;
        }
        self.core.notify(ModelId::Forwards);
    }
}

async fn tick(model: Weak<Inner>) {
    loop {
        sleep(SAMPLE).await;
        let Some(inner) = model.upgrade() else { return };
        let changed = {
            let mut state = inner.lock();
            if state.runs.values().all(|run| run.link.is_none()) {
                state.ticking = false;
                return;
            }
            let mut changed = false;
            for run in state.runs.values_mut() {
                if let Some(link) = &run.link {
                    let stats = link.stats();
                    changed |= run.record(&stats) || stats != run.stats;
                    run.stats = stats;
                }
            }
            state.list_version += u64::from(changed);
            changed
        };
        if changed {
            inner.publish(false);
        }
    }
}

impl State {
    fn log(&mut self, id: Uuid, event: Event) {
        let events = self.events.entry(id).or_default();
        if events.len() == EVENTS {
            events.pop_front();
        }
        events.push_back((Timestamp::now().as_second(), event));
    }

    fn details(&self, id: &str, now: i64, tz: &TimeZone, lang: &str) -> ForwardDetails {
        let Some(forward) = self.find(id) else { return ForwardDetails::default() };
        let run = self.runs.get(&forward.id);
        let row = self.row(forward, lang).1;
        let live = matches!(row.state, ForwardState::Running | ForwardState::Reconnecting);
        let remote = row.kind == ForwardKindView::Remote;
        let text = |id| Text::new(id).render(lang);
        let line = |id: &str, title, value, mono| DetailLine {
            id: id.into(),
            title: text(title),
            value,
            mono,
        };
        let (listen, access) = if remote {
            ("ui-forward-detail-listen-remote", "ui-forward-access-server")
        } else {
            ("ui-forward-detail-listen-local", "ui-forward-access-local")
        };
        let mut lines = vec![
            line("listen", listen, row.listen.clone(), true),
            line("target", "ui-forward-detail-target", row.target, true),
            line("host", "ui-forward-host", row.host.clone(), false),
            line("access", "ui-forward-detail-access", text(access), false),
        ];
        if let Some(since) = row.since.filter(|_| live) {
            let uptime = format::duration_in(now.saturating_sub(since).max(0) as u64, lang);
            lines.push(line("since", "ui-forward-detail-since", uptime, false));
        }
        lines.extend([
            line("traffic", "ui-forward-detail-traffic", row.traffic_text, true),
            line("auto", "ui-forward-auto-start", text(if row.auto_start { "ui-yes" } else { "ui-no" }), false),
            line("disconnect", "ui-forward-disconnect", text("ui-forward-reconnect-note"), false),
        ]);
        let clock = |at: SystemTime| {
            let second = at.duration_since(UNIX_EPOCH).ok().and_then(|since| i64::try_from(since.as_secs()).ok());
            second
                .and_then(|second| Timestamp::from_second(second).ok())
                .map_or_else(String::new, |at| at.to_zoned_datetime(tz.clone()).strftime("%H:%M:%S").to_string())
        };
        let channels = run.and_then(|run| run.link.as_ref()).map(|link| link.channels()).unwrap_or_default();
        ForwardDetails {
            address: url(&forward.draft).unwrap_or(row.listen),
            reason: row.detail,
            lines,
            open: live.then(|| {
                let open = Text::new("ui-forward-detail-open").arg("n", Arg::Str(row.open.to_string()));
                open.render(lang)
            }),
            connections: channels
                .iter()
                .rev()
                .take(CONNECTIONS)
                .map(|channel| ForwardConnection {
                    client: channel.client.clone(),
                    opened: clock(channel.opened),
                    traffic: format::bytes(channel.sent.saturating_add(channel.received)),
                })
                .collect(),
            events: self
                .events
                .get(&forward.id)
                .into_iter()
                .flatten()
                .rev()
                .map(|(at, event)| {
                    let text = match event {
                        Event::Created => Text::new("forward-event-created"),
                        Event::Enabled { auto: false } => Text::new("forward-event-enabled"),
                        Event::Enabled { auto: true } => Text::new("forward-event-enabled-auto").arg("host", Arg::Str(row.host.clone())),
                        Event::Disabled => Text::new("forward-event-disabled"),
                        Event::Failed(reason) => Text::new("forward-event-failed").arg("reason", Arg::Str(reason.render(lang))),
                    };
                    ForwardEvent {
                        time: format::short_date_time_in(*at, now, tz, lang),
                        text: text.render(lang),
                    }
                })
                .collect(),
        }
    }

    fn active(&self, id: Uuid) -> bool {
        self.runs.get(&id).is_some_and(|run| !matches!(run.phase, Phase::Stopped))
    }

    fn reset(&mut self, id: Uuid, phase: Phase, rule: Option<ForwardDraft>, busy: &Arc<Busy>) -> (u64, Option<Halt>) {
        self.serial += 1;
        self.list_version += 1;
        let run = self.runs.entry(id).or_default();
        let link = run.link.take();
        *run = Run {
            generation: self.serial,
            phase,
            rule,
            ..Run::default()
        };
        (self.serial, link.map(|link| self.detach(id, link, busy)))
    }

    fn detach(&mut self, id: Uuid, link: Box<dyn ForwardLink>, busy: &Arc<Busy>) -> Halt {
        self.slots.entry(id).or_default().stopping += 1;
        (id, link, busy.start())
    }

    fn settle(&mut self, id: Uuid, change: impl FnOnce(&mut Slot)) {
        if let Some(slot) = self.slots.get_mut(&id) {
            change(slot);
            if slot.jobs.is_empty() && slot.stopping == 0 {
                self.slots.remove(&id);
            }
        }
    }

    fn keep_filter(&mut self) {
        let forwards = &self.forwards;
        self.filter
            .connection
            .take_if(|connection| !forwards.iter().any(|forward| forward.draft.connection.to_string() == *connection));
    }

    fn input(&self, id: &str) -> Option<ForwardInput> {
        let draft = &self.find(id)?.draft;
        Some(ForwardInput {
            connection: draft.connection.to_string(),
            name: draft.name.clone(),
            kind: draft.kind.into(),
            bind: draft.bind.clone(),
            port: draft.port.to_string(),
            target_host: draft.target_host.clone(),
            target_port: if draft.target_port == 0 {
                String::new()
            } else {
                draft.target_port.to_string()
            },
            auto_start: draft.auto_start,
        })
    }

    fn find(&self, id: &str) -> Option<&Forward> {
        let id = Uuid::parse_str(id).ok()?;
        self.forwards.iter().find(|forward| forward.id == id)
    }

    fn state_of(&self, id: Uuid) -> ForwardState {
        self.runs.get(&id).map_or(ForwardState::Stopped, |run| run.phase.state())
    }

    fn row(&self, forward: &Forward, lang: &str) -> (Option<usize>, ForwardRow) {
        let idle = Run::default();
        let (run, draft) = (self.runs.get(&forward.id).unwrap_or(&idle), &forward.draft);
        let stats = &run.stats;
        let state = run.phase.state();
        let traffic_text = format::bytes(stats.sent.saturating_add(stats.received));
        let connection = draft.connection.to_string();
        let connected = self.connected_hosts.contains(&connection);
        let (detail, status) = match &run.phase {
            Phase::Stopped if draft.auto_start && !connected => (None, Text::new("ui-forwards-disconnected").render(lang)),
            Phase::Stopped => (None, Text::new("forward-status-stopped").render(lang)),
            Phase::Starting => (None, Text::new("forward-status-starting").render(lang)),
            Phase::Running => {
                let running = Text::new("forward-status-running")
                    .arg("open", Arg::Num(stats.open.into()))
                    .arg("traffic", Arg::Str(traffic_text.clone()));
                (None, running.render(lang))
            }
            Phase::Reconnecting(detail) => (Some(detail.render(lang)), Text::new("ui-tray-reconnecting").render(lang)),
            Phase::Failed(detail) => (Some(detail.render(lang)), detail.render(lang)),
        };
        let host = self.hosts.get(&draft.connection);
        let group = host.and_then(|host| host.group);
        let none = VecDeque::new();
        let traffic = match state {
            ForwardState::Running | ForwardState::Reconnecting => &run.traffic,
            _ => &none,
        };
        let rates = |pick: fn(&(u64, u64)) -> u64| match traffic.len() {
            0 => Vec::new(),
            n => iter::repeat_n(None, HISTORY - n)
                .chain(traffic.iter().map(|sample| Some(pick(sample))))
                .collect(),
        };
        let listen = listen(&draft.bind, draft.port);
        let target = match draft.kind {
            ForwardKind::Remote => Text::new("forward-target-local")
                .arg("address", Arg::Str(address(&draft.target_host, draft.target_port)))
                .render(lang),
            kind => target(kind, &draft.target_host, draft.target_port, lang),
        };
        let row = ForwardRow {
            id: forward.id.to_string(),
            title: title(draft),
            name: draft.name.clone(),
            kind: draft.kind.into(),
            bind: draft.bind.clone(),
            port: draft.port,
            target_host: draft.target_host.clone(),
            target_port: draft.target_port,
            host: host.map_or_else(|| connection.clone(), |host| host.name.clone()),
            connection,
            connected,
            auto_start: draft.auto_start,
            state,
            detail,
            since: run.since,
            open: stats.open,
            total: stats.total,
            sent: stats.sent,
            received: stats.received,
            group: group.map_or_else(String::new, |g| self.groups[g].1.clone()),
            link: format!("{} → {target}", draft.port),
            tip: if draft.name.is_empty() {
                listen.clone()
            } else {
                format!("{} · {listen}", draft.name)
            },
            listen,
            target,
            status,
            traffic_text,
            received_rates: rates(|sample| sample.0),
            sent_rates: rates(|sample| sample.1),
            speed: traffic.back().map_or_else(String::new, |(received, sent)| {
                Text::new("forward-speed")
                    .arg("received", Arg::Str(format::rate(*received)))
                    .arg("sent", Arg::Str(format::rate(*sent)))
                    .render(lang)
            }),
        };
        (group, row)
    }

    fn snapshot(&mut self, lang: &'static str) -> ForwardsSnapshot {
        let list_version = self.list_version(lang);
        let all: Vec<(Option<usize>, ForwardRow)> = self.forwards.iter().map(|forward| self.row(forward, lang)).collect();

        let count = |keep: fn(&ForwardRow) -> bool| all.iter().filter(|(_, row)| keep(row)).count() as u32;
        let mut hosts = HashMap::new();
        for (_, row) in &all {
            let host = hosts.entry(row.connection.as_str()).or_insert_with(|| ForwardHost {
                connection: row.connection.clone(),
                name: row.host.clone(),
                count: 0,
                running: false,
            });
            host.count += 1;
            host.running |= in_scope(ForwardScope::Running, row.state);
        }
        let mut hosts: Vec<_> = hosts.into_values().collect();
        hosts.sort_by(|a, b| natural(&a.name.to_lowercase(), &b.name.to_lowercase()).then_with(|| a.connection.cmp(&b.connection)));

        let (sort, key) = self.sort.clone().unwrap_or_else(default_sort);
        let filter = &self.filter;
        let query = TextQuery::new(filter.query.trim());
        let others = |row: &ForwardRow| filter.matches(row, &query);
        let chip = |scope| all.iter().filter(|(_, row)| in_scope(scope, row.state) && others(row)).count() as u32;
        let chips = ScopeCounts {
            all: chip(ForwardScope::All),
            running: chip(ForwardScope::Running),
            stopped: chip(ForwardScope::Stopped),
            failed: chip(ForwardScope::Failed),
        };
        let (rows, sections) = self.listing(&all, &sort, key, lang, |row| in_scope(filter.scope, row.state) && others(row));
        let (all_rows, all_sections) = self.listing(&all, &sort, key, lang, |_| true);

        let running_rows: Vec<_> = all
            .iter()
            .map(|(_, row)| row)
            .filter(|row| in_scope(ForwardScope::Running, row.state))
            .cloned()
            .collect();
        let quoted = |row: &ForwardRow| Text::new("ui-forwards-quoted").arg("name", Arg::Str(row.title.clone())).render(lang);
        let names: Vec<_> = running_rows.iter().map(quoted).collect();

        self.selection.take_if(|id| !rows.iter().any(|row| row.id == *id));
        self.panel_selection.take_if(|id| !all_rows.iter().any(|row| row.id == *id));
        ForwardsSnapshot {
            selection: self.selection.clone(),
            panel_selection: self.panel_selection.clone(),
            collapsed: self.collapsed.clone(),
            list_version,
            pending_switches: self.switches.iter().map(|(id, &(_, on))| (id.clone(), on)).collect(),
            revision: self.revision,
            loading: !self.loaded,
            sections,
            columns: COLUMNS
                .iter()
                .map(|&(id, title, width, min, priority, sort)| ColumnDef {
                    id: id.into(),
                    title: title.map_or_else(String::new, |title| Text::new(title).render(lang)),
                    default_width: width,
                    min_width: min,
                    priority,
                    default_visible: true,
                    sortable: sort.is_some(),
                })
                .collect(),
            sort,
            filter: filter.clone(),
            chips,
            total: all.len() as u32,
            running: count(|row| in_scope(ForwardScope::Running, row.state)),
            stopped: count(|row| row.state == ForwardState::Stopped),
            failed: count(|row| row.state == ForwardState::Failed),
            local: count(|row| row.kind == ForwardKindView::Local),
            remote: count(|row| row.kind == ForwardKindView::Remote),
            dynamic: count(|row| row.kind == ForwardKindView::Dynamic),
            hosts,
            active: count(|row| row.state != ForwardState::Stopped),
            startable: count(|row| startable(row.state)),
            refresh_error: self.refresh_error.as_ref().map(|text| text.render(lang)),
            new_connection: filter.connection.clone().or_else(|| {
                let selected = rows.iter().find(|row| Some(&row.id) == self.selection.as_ref());
                selected.map(|row| row.connection.clone())
            }),
            stop_all_note: match names.as_slice() {
                [] => Text::new("ui-forwards-stop-all-idle"),
                _ => {
                    let names = names.join(if lang == "en" { ", " } else { "" });
                    Text::new("ui-forwards-stop-all-note").arg("names", Arg::Str(names))
                }
            }
            .render(lang),
            rows,
            running_rows,
            all_rows,
            all_sections,
        }
    }

    fn listing(
        &self,
        all: &[(Option<usize>, ForwardRow)],
        sort: &SortState,
        key: SortKey,
        lang: &str,
        keep: impl Fn(&ForwardRow) -> bool,
    ) -> (Vec<ForwardRow>, Vec<ForwardSection>) {
        let mut rows: Vec<&(Option<usize>, ForwardRow)> = all.iter().filter(|(_, row)| keep(row)).collect();
        rows.sort_by(|(ga, a), (gb, b)| {
            let primary = order(key, a, b);
            ga.unwrap_or(usize::MAX)
                .cmp(&gb.unwrap_or(usize::MAX))
                .then(if sort.ascending { primary } else { primary.reverse() })
                .then_with(|| order(SortKey::Host, a, b))
                .then_with(|| a.connection.cmp(&b.connection))
        });
        let mut runs: Vec<(Option<usize>, u32, u32)> = Vec::new();
        for (start, (group, _)) in rows.iter().enumerate() {
            match runs.last_mut() {
                Some((last, _, n)) if last == group => *n += 1,
                _ => runs.push((*group, start as u32, 1)),
            }
        }
        let sections = runs
            .into_iter()
            .map(|(group, start, count)| ForwardSection {
                group: group.map(|g| self.groups[g].0.to_string()),
                title: Text::new("forwards-section")
                    .arg(
                        "group",
                        Arg::Str(group.map_or_else(|| Text::new("hosts-ungrouped").render(lang), |g| self.groups[g].1.clone())),
                    )
                    .arg("n", Arg::Num(count.into()))
                    .render(lang),
                start,
                count,
            })
            .collect();
        (rows.into_iter().map(|(_, row)| row.clone()).collect(), sections)
    }
}

impl ForwardFilter {
    fn matches(&self, row: &ForwardRow, query: &TextQuery) -> bool {
        self.kind.is_none_or(|kind| kind == row.kind)
            && self.connection.as_ref().is_none_or(|connection| *connection == row.connection)
            && [&row.name, &row.host, &row.listen, &row.target].iter().any(|s| query.matches(s))
    }
}

fn in_scope(scope: ForwardScope, state: ForwardState) -> bool {
    match scope {
        ForwardScope::All => true,
        ForwardScope::Running => matches!(state, ForwardState::Starting | ForwardState::Running | ForwardState::Reconnecting),
        ForwardScope::Stopped => state == ForwardState::Stopped,
        ForwardScope::Failed => state == ForwardState::Failed,
    }
}

fn order(key: SortKey, a: &ForwardRow, b: &ForwardRow) -> Ordering {
    let status = |row: &ForwardRow| match row.state {
        ForwardState::Running => 0,
        ForwardState::Starting => 1,
        ForwardState::Reconnecting => 2,
        ForwardState::Failed => 3,
        ForwardState::Stopped => 4,
    };
    let text = |a: &str, b: &str| natural(&a.to_lowercase(), &b.to_lowercase());
    match key {
        SortKey::Name => text(&a.name, &b.name),
        SortKey::Kind => (a.kind as u8).cmp(&(b.kind as u8)),
        SortKey::Listen => a.port.cmp(&b.port).then_with(|| natural(&a.bind, &b.bind)),
        SortKey::Target => text(&a.target, &b.target),
        SortKey::Host => text(&a.host, &b.host),
        SortKey::Status => status(a).cmp(&status(b)),
    }
}

impl Run {
    fn live(&self) -> bool {
        self.link.is_some() || matches!(self.phase, Phase::Starting | Phase::Running | Phase::Reconnecting(_))
    }

    fn record(&mut self, stats: &ForwardStats) -> bool {
        if !matches!(self.phase, Phase::Running) {
            return false;
        }
        let sample = (stats.received.saturating_sub(self.stats.received), stats.sent.saturating_sub(self.stats.sent));
        let same = !self.traffic.is_empty() && self.traffic.iter().all(|held| *held == sample) && (sample == (0, 0) || self.traffic.len() == HISTORY);
        if self.traffic.len() == HISTORY {
            self.traffic.pop_front();
        }
        self.traffic.push_back(sample);
        !same
    }
}

impl Phase {
    fn state(&self) -> ForwardState {
        match self {
            Phase::Stopped => ForwardState::Stopped,
            Phase::Starting => ForwardState::Starting,
            Phase::Running => ForwardState::Running,
            Phase::Reconnecting(_) => ForwardState::Reconnecting,
            Phase::Failed(_) => ForwardState::Failed,
        }
    }
}

fn runs_alike(a: &ForwardDraft, b: &ForwardDraft) -> bool {
    (a.connection, a.kind, &a.bind, a.port, &a.target_host, a.target_port) == (b.connection, b.kind, &b.bind, b.port, &b.target_host, b.target_port)
}

fn listen(bind: &str, port: u16) -> String {
    address(if bind.is_empty() { "*" } else { bind }, port)
}

fn target(kind: ForwardKind, host: &str, port: u16, lang: &str) -> String {
    match kind {
        ForwardKind::Dynamic => Text::new("forward-target-dynamic").render(lang),
        _ => address(host, port),
    }
}

fn url(draft: &ForwardDraft) -> Option<String> {
    (draft.kind == ForwardKind::Local).then(|| format!("http://{}", listen(&draft.bind, draft.port)))
}

fn address(host: &str, port: u16) -> String {
    if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

fn default_sort() -> (SortState, SortKey) {
    let sort = SortState {
        column: "host".into(),
        ascending: true,
    };
    (sort, SortKey::Host)
}

impl ForwardInput {
    fn draft(self) -> Result<ForwardDraft, AppError> {
        let invalid = |id: &'static str| app_error(&Text::new(id));
        if self.connection.is_empty() {
            return Err(invalid("forward-invalid-host"));
        }
        let connection = parse_id(&self.connection)?;
        let port = parse_port(self.port.trim()).ok_or_else(|| invalid("forward-invalid-port"))?;
        let kind = ForwardKind::from(self.kind);
        let (target_host, target_port) = match kind {
            ForwardKind::Dynamic => (String::new(), 0),
            _ => {
                let target_port = parse_port(self.target_port.trim()).ok_or_else(|| invalid("forward-invalid-target-port"))?;
                (self.target_host, target_port)
            }
        };
        Ok(ForwardDraft {
            connection,
            name: self.name,
            kind,
            bind: self.bind,
            port,
            target_host,
            target_port,
            auto_start: self.auto_start,
        })
    }
}

impl From<ForwardKind> for ForwardKindView {
    fn from(kind: ForwardKind) -> ForwardKindView {
        match kind {
            ForwardKind::Local => ForwardKindView::Local,
            ForwardKind::Remote => ForwardKindView::Remote,
            ForwardKind::Dynamic => ForwardKindView::Dynamic,
        }
    }
}

impl From<ForwardKindView> for ForwardKind {
    fn from(kind: ForwardKindView) -> ForwardKind {
        match kind {
            ForwardKindView::Local => ForwardKind::Local,
            ForwardKindView::Remote => ForwardKind::Remote,
            ForwardKindView::Dynamic => ForwardKind::Dynamic,
        }
    }
}

pub(crate) fn parse_port(text: &str) -> Option<u16> {
    text.parse().ok().filter(|port| *port != 0)
}

fn forward_text(e: &BackendError) -> Text {
    match e {
        BackendError::Connection(ConnectionError::NotFound) | BackendError::Manager(ManagerError::Profile(ConnectionError::NotFound)) => {
            Text::new("forward-not-found")
        }
        BackendError::Connection(ConnectionError::Invalid(ConnectionField::Bind)) => Text::new("forward-invalid-bind"),
        BackendError::Connection(ConnectionError::Invalid(ConnectionField::TargetHost)) => Text::new("forward-invalid-target"),
        e => error_text(e),
    }
}

fn forward_error(e: &BackendError) -> AppError {
    app_error(&forward_text(e))
}

fn parse_id(id: &str) -> Result<Uuid, AppError> {
    Uuid::parse_str(id).map_err(|_| app_error(&Text::new("forward-not-found")))
}

#[cfg(test)]
pub(crate) mod tests;
