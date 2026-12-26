//! Process list for one watch. Never nest the process and monitor locks. Borrow a collector
//! only for the round, following `Monitor`'s release protocol. Poll release first and check
//! `holds` again at dispatch and before exposing results. A snapshot can lose its collector
//! before its revision changes. After a good listing, treat an unreadable reply from the
//! same collector as stale data.
//!
//! Mock shots can request the next listing as soon as a collector opens. The fixture
//! advances uptime by five seconds per call, independently of the wall clock.
//!
//! Only state() publishes a display order. Sampling never advances the held order. Pages
//! refer to the last publication so a pending sample cannot change the meaning of a row index.
//! Row IDs are `<generation>-<pid>-<started_ms>`. Invalidate them across watches, collectors,
//! boots and PID namespaces. Sanitize server text before display. Use `Listing::target` on
//! live rows, hold the claim through answer validation and never retry an uncertain call.
//!
//! shortcut: a release after that last `holds` check and before the call goes out can still let a call already on its way complete, so `Stale` does not mean nothing was sent, upgrade when the monitor can hold its lease across the dispatch.

mod order;
pub use order::{ProcessOrder, process_order};

use crate::app::{AppError, Core, ModelId, app_error};
use crate::backend::{BackendError, MonitorError, MonitorLink};
use crate::errors::error_text;
use crate::format;
use crate::hosts::{ColumnDef, natural};
use crate::i18n::{self, Arg, Text};
use crate::icons::Icon;
use crate::monitor::{Lease, Leased, Monitor, MonitorLevel, process_level};
use crate::prompts::plain;
use crate::settings::{self, SortState};
use crate::sort::Columns;
use crate::text::TextQuery;
use rokan_core::collect::{Listing, Process, Signal, Signalled, Target};
use rokan_core::ssh::{CommandLimit, ManagerError};
use std::cmp::Ordering;
use std::collections::HashSet;
use std::pin::pin;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::select;
use tokio::sync::Notify;
use tokio::task::AbortHandle;
use tokio::time::{Instant, sleep_until};
use uuid::Uuid;

const EVERY_SECS: u64 = 5;
const PAUSE: Duration = Duration::from_secs(30);
const TABLE: &str = "processes";
const NAME_CHARS: usize = 64;
const USER_CHARS: usize = 64;
const COMMAND_CHARS: usize = 256;
const GONE: &str = "processes-row-gone";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum ProcessesStatus {
    #[default]
    Idle,
    Off,
    Waiting,
    Loading,
    Live,
    Stale,
    Paused,
    Unsupported,
    NeedsAgent,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ProcessRow {
    pub id: String,
    pub pid: u32,
    pub name: String,
    pub user: String,
    pub cpu: String,
    pub memory: String,
    pub cpu_permille: Option<u32>,
    pub memory_permille: Option<u16>,
    pub cpu_level: MonitorLevel,
    pub memory_level: MonitorLevel,
    pub threads: String,
    pub state: String,
    pub command: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ProcessesSnapshot {
    pub connection: Option<String>,
    pub status: ProcessesStatus,
    pub note: String,
    pub revision: u64,
    pub total: u32,
    pub shown: u32,
    pub version: u64,
    pub order_version: u64,
    pub block_size: u32,
    pub blocks: Vec<u64>,
    pub selection: Option<String>,
    pub selected_index: Option<u32>,
    pub columns: Vec<ColumnDef>,
    pub sort: SortState,
    pub filter: String,
}

const BLOCK: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ProcessPage {
    pub version: u64,
    pub rows: Vec<ProcessRow>,
}

#[derive(Default)]
struct Display {
    snapshot: Option<ProcessesSnapshot>,
    rows: Vec<ProcessRow>,
    lang: &'static str,
    memory: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum ProcessAction {
    End,
    Kill,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn process_action_destructive(action: ProcessAction) -> bool {
    matches!(action, ProcessAction::End | ProcessAction::Kill)
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn process_action_icon(action: ProcessAction) -> Icon {
    match action {
        ProcessAction::End => Icon::StopCircle,
        ProcessAction::Kill => Icon::XCircle,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ProcessConfirmation {
    pub title: String,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum ProcessSignalled {
    Sent,
    Gone,
    Stale,
}

#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct Processes {
    inner: Arc<Inner>,
}

struct Inner {
    core: Arc<Core>,
    monitor: Arc<Monitor>,
    state: Mutex<State>,
    nudge: Notify,
}

#[derive(Default)]
struct State {
    claims: crate::claims::Claims,
    display: Display,
    selection: Option<String>,
    token: u64,
    generation: u64,
    connection: Option<Uuid>,
    task: Option<AbortHandle>,
    status: ProcessesStatus,
    note: Option<Text>,
    collector: Option<u64>,
    entries: Vec<Entry>,
    listing: Option<Arc<Listing>>,
    origin: Option<(String, Option<u64>)>,
    sending: HashSet<String>,
    soon: Option<Instant>,
    revision: u64,
    filter: String,
    closed: bool,
}

#[derive(Clone, PartialEq)]
struct Entry {
    pid: u32,
    started_ms: u64,
    name: String,
    user: String,
    cpu: Option<u32>,
    memory: Option<u64>,
    threads: Option<u32>,
    state: char,
    command: String,
}

#[derive(Clone, Copy)]
enum SortKey {
    Name,
    Pid,
    User,
    Cpu,
    Memory,
    Threads,
    State,
}

type Column = (&'static str, &'static str, u32, u32, u32, bool, Option<SortKey>);

const SORT: Columns<Column, SortKey> = Columns(&COLUMNS, |c| (c.0, c.6));
const COLUMNS: [Column; 8] = [
    ("name", "processes-column-name", 160, 100, 0, true, Some(SortKey::Name)),
    ("pid", "processes-column-pid", 64, 48, 3, true, Some(SortKey::Pid)),
    ("user", "processes-column-user", 90, 60, 2, true, Some(SortKey::User)),
    ("cpu", "processes-column-cpu", 64, 52, 4, true, Some(SortKey::Cpu)),
    ("memory", "processes-column-memory", 80, 60, 4, true, Some(SortKey::Memory)),
    ("threads", "processes-column-threads", 64, 48, 1, false, Some(SortKey::Threads)),
    ("state", "processes-column-state", 80, 60, 1, false, Some(SortKey::State)),
    ("command", "processes-column-command", 320, 120, 1, true, None),
];

enum Next {
    Stop,
    Tick,
    Held(u64, Arc<Notify>),
}

#[cfg(feature = "mock")]
impl crate::app::App {
    pub fn mock_prime_processes(&self, connection: &str) {
        let (Some(_), Ok(id)) = (self.mock.get(), Uuid::parse_str(connection)) else {
            return;
        };
        if !matches!(self.monitor().lease(id), Leased::Ready(_)) {
            return;
        }
        let processes = self.processes();
        let inner = &processes.inner;
        let mut state = inner.lock();
        if state.connection == Some(id) && !state.entries.iter().any(|e| e.cpu.is_some()) {
            state.soon = Some(Instant::now());
            inner.nudge.notify_one();
        }
    }
}

#[derive(Default)]
struct Round {
    previous: Option<(u64, Arc<Listing>)>,
    quiet: Option<(u64, Instant)>,
    unsupported: Option<u64>,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Processes {
    pub fn state(&self) -> ProcessesSnapshot {
        let lang = i18n::current_tag();
        let (mut guard, memory_total, held, needed) = loop {
            let (connection, collector) = {
                let state = self.inner.lock();
                (state.connection, state.collector)
            };
            let memory = connection.and_then(|id| self.inner.monitor.memory_total(id));
            let held = connection.zip(collector).is_some_and(|(id, of)| self.inner.monitor.holds(id, of));
            let needed = connection.and_then(|id| self.inner.monitor.agent_needed(id, lang));
            let state = self.inner.lock();
            if (connection, collector) == (state.connection, state.collector) {
                break (state, memory, held, needed);
            }
        };
        let (sort, key) = SORT.saved(self.inner.core.settings.table(TABLE).as_ref()).unwrap_or_else(|| {
            (
                SortState {
                    column: "cpu".into(),
                    ascending: false,
                },
                SortKey::Cpu,
            )
        });
        let state = &mut *guard;
        let display = &mut state.display;
        let (status, note, entries) = if state.entries.is_empty() || held {
            (state.status, state.note.as_ref(), state.entries.as_slice())
        } else {
            (ProcessesStatus::Waiting, None, &[][..])
        };
        let revision = state.revision;
        let old = display.snapshot.as_ref();
        if let Some(old) = old
            && old.revision == revision
            && old.status == status
            && old.sort == sort
            && display.lang == lang
            && display.memory == memory_total
            && old.selection == state.selection
            && (status != ProcessesStatus::NeedsAgent || needed.as_ref().is_none_or(|needed| *needed == old.note))
        {
            return old.clone();
        }
        let filter = state.filter.clone();
        let generation = state.generation;
        let sentence = |id: &'static str| Text::new(id).render(lang);
        let note = match status {
            ProcessesStatus::Idle | ProcessesStatus::Live => String::new(),
            ProcessesStatus::Stale => note.map(|text| text.render(lang)).unwrap_or_default(),
            ProcessesStatus::Off => sentence("processes-status-off"),
            ProcessesStatus::Waiting => sentence("processes-status-waiting"),
            ProcessesStatus::Loading => sentence("processes-status-loading"),
            ProcessesStatus::Paused => sentence("processes-status-paused"),
            ProcessesStatus::Unsupported => sentence("processes-status-unsupported"),
            ProcessesStatus::NeedsAgent => needed.unwrap_or_else(|| sentence("processes-status-needs-agent")),
        };
        let total = entries.len() as u32;
        let matcher = TextQuery::new(&filter);
        let mut rows: Vec<(&Entry, ProcessRow)> = entries
            .iter()
            .map(|entry| {
                let row = entry.row(generation, lang, memory_total);
                (entry, row)
            })
            .filter(|(_, row)| {
                filter.is_empty() || [&row.name, &row.command, &row.user].iter().any(|text| matcher.matches(text)) || row.pid.to_string().contains(&filter)
            })
            .collect();
        rows.sort_by(|a, b| order(key, sort.ascending, a, b));
        let mut rows: Vec<_> = rows.into_iter().map(|(_, row)| row).collect();
        if let Some(previous) = old
            && state.selection.is_some()
        {
            let displayed = ProcessOrder {
                ids: display.rows.iter().map(|r| r.id.as_str()).collect(),
                sort: previous.sort.clone(),
                filter: previous.filter.clone(),
            };
            let next = ProcessOrder {
                ids: rows.iter().map(|r| r.id.as_str()).collect(),
                sort: sort.clone(),
                filter: filter.clone(),
            };
            if let Some(order) = process_order(displayed, next, status, state.selection.clone()) {
                let mut source: Vec<_> = rows.into_iter().map(Some).collect();
                rows = order.into_iter().map(|i| source[i as usize].take().unwrap()).collect();
            } else {
                state.selection = None;
            }
        }
        let selected_index = state.selection.as_ref().and_then(|id| rows.iter().position(|r| &r.id == id)).map(|i| i as u32);
        let language_changed = display.lang != lang;
        let version = old.map_or(1, |h| h.version + u64::from(language_changed || display.rows != rows));
        let order_version = old.map_or(1, |h| {
            h.order_version + u64::from(display.rows.iter().map(|r| &r.id).ne(rows.iter().map(|r| &r.id)))
        });
        let blocks = rows
            .chunks(BLOCK)
            .enumerate()
            .map(|(i, chunk)| {
                let start = i * BLOCK;
                if !language_changed && display.rows.get(start..(start + BLOCK).min(display.rows.len())) == Some(chunk) {
                    old.unwrap().blocks[i]
                } else {
                    version
                }
            })
            .collect();
        let snapshot = ProcessesSnapshot {
            connection: state.connection.map(|id| id.to_string()),
            status,
            note,
            revision,
            total,
            shown: rows.len() as u32,
            version,
            order_version,
            blocks,
            block_size: BLOCK as u32,
            selection: state.selection.clone(),
            selected_index,
            columns: COLUMNS
                .iter()
                .map(|&(id, title, width, min, priority, visible, key)| ColumnDef {
                    id: id.into(),
                    title: Text::new(title).render(lang),
                    default_width: width,
                    min_width: min,
                    priority,
                    default_visible: visible,
                    sortable: key.is_some(),
                })
                .collect(),
            sort,
            filter,
        };
        *display = Display {
            rows,
            snapshot: Some(snapshot.clone()),
            memory: memory_total,
            lang,
        };
        snapshot
    }

    pub fn rows(&self, offset: u32, limit: u32) -> ProcessPage {
        let state = self.inner.lock();
        let view = &state.display;
        let rows = view.rows.get(offset as usize..).unwrap_or_default();
        ProcessPage {
            version: view.snapshot.as_ref().map_or(0, |h| h.version),
            rows: rows[..rows.len().min(limit as usize)].to_vec(),
        }
    }

    pub fn claim(&self, owner: String, connection: Option<String>) {
        self.inner.edit_claims(|claims| claims.claim(owner, connection));
    }

    pub fn follow(&self, owner: String, connection: Option<String>) {
        self.inner.edit_claims(|claims| claims.follow(&owner, connection));
    }

    pub fn release(&self, owner: String) {
        self.inner.edit_claims(|claims| claims.release(&owner));
    }

    pub fn owns(&self, owner: String) -> bool {
        self.inner.lock().claims.holds(&owner)
    }

    pub fn contains(&self, id: String) -> bool {
        self.inner.lock().display.rows.iter().any(|row| row.id == id)
    }

    pub fn select(&self, id: Option<String>) {
        let mut state = self.inner.lock();
        let selection = id.filter(|id| state.display.rows.iter().any(|row| &row.id == id));
        if selection == state.selection {
            return;
        }
        state.selection = selection;
        drop(state);
        self.inner.core.notify_only(ModelId::Processes);
    }

    pub async fn set_sort(&self, column: String, ascending: bool) -> Result<(), AppError> {
        let (changed, written) = SORT.set(&self.inner.core, TABLE, Some(column), ascending, Some(("cpu", false)))?;
        if changed {
            self.inner.lock().revision += 1;
            self.inner.core.notify_only(ModelId::Processes);
        }
        settings::wait(written).await
    }

    pub fn set_filter(&self, text: String) {
        {
            let mut state = self.inner.lock();
            if state.filter == text {
                return;
            }
            state.filter = text;
            state.revision += 1;
        }
        self.inner.core.notify(ModelId::Processes);
    }

    pub fn menu(&self, id: String) -> Vec<ProcessAction> {
        match self.inner.offered(&id) {
            Some((connection, ..)) if self.inner.monitor.windows(connection) => vec![ProcessAction::Kill],
            Some(_) => vec![ProcessAction::End, ProcessAction::Kill],
            None => Vec::new(),
        }
    }

    pub fn confirmation(&self, id: String, action: ProcessAction) -> Option<ProcessConfirmation> {
        let (connection, name, pid, user) = self.inner.offered(&id)?;
        let lang = i18n::current();
        let windows = cfg!(windows) && connection == crate::monitor::LOCAL || self.inner.monitor.windows(connection);
        let (title, message) = match action {
            ProcessAction::End if windows => ("processes-confirm-end", "processes-confirm-kill-note"),
            ProcessAction::End => ("processes-confirm-end", "processes-confirm-end-note"),
            ProcessAction::Kill => ("processes-confirm-kill", "processes-confirm-kill-note"),
        };
        Some(ProcessConfirmation {
            title: Text::new(title).arg("name", Arg::Str(name)).render(&lang),
            message: Text::new(message)
                .arg("pid", Arg::Str(pid.to_string()))
                .arg("user", Arg::Str(user))
                .render(&lang),
        })
    }

    pub async fn signal(&self, id: String, action: ProcessAction) -> Result<ProcessSignalled, AppError> {
        let inner = &*self.inner;
        let picked = {
            let mut state = inner.lock();
            let picked = state
                .target(&id)
                .map(|(connection, collector, target, _)| (state.generation, (connection, collector, target)));
            if picked.is_ok() {
                state.sending.insert(id.clone());
            }
            picked
        };
        let (epoch, (connection, collector, target)) = picked.map_err(|id| app_error(&Text::new(id)))?;
        let sending = Sending(inner, id);
        let gone = || Err(app_error(&Text::new(GONE)));
        let Leased::Ready(Lease { link, generation, released }) = inner.monitor.lease(connection) else {
            return gone();
        };
        if generation != collector {
            return gone();
        }
        let mut notified = pin!(released.notified());
        notified.as_mut().enable();
        if !inner.monitor.holds(connection, collector) {
            return gone();
        }
        let signal = match action {
            ProcessAction::End => Signal::Term,
            ProcessAction::Kill => Signal::Kill,
        };
        let answer = select! {
            biased;
            () = &mut notified => return Ok(ProcessSignalled::Stale),
            answer = send(&inner.monitor, connection, collector, &*link, target, signal) => answer,
        };
        let Some(answer) = answer else {
            return Ok(ProcessSignalled::Stale);
        };
        drop(link);
        if !inner.monitor.holds(connection, collector) {
            return Ok(ProcessSignalled::Stale);
        }
        let (outcome, again) = match answer {
            Ok(Signalled::Sent) => (Ok(ProcessSignalled::Sent), Some(Duration::from_secs(1))),
            Ok(Signalled::Gone) => (Ok(ProcessSignalled::Gone), Some(Duration::ZERO)),
            Ok(Signalled::Denied) => (Err(Text::new("processes-denied")), None),
            Ok(Signalled::Changed) => (Err(Text::new("processes-changed")), Some(Duration::ZERO)),
            Ok(Signalled::Foreign) | Err(MonitorError::Unsupported) => (Err(Text::new("processes-foreign")), None),
            Ok(Signalled::Unknown) => (Err(Text::new("processes-unknown")), Some(Duration::ZERO)),
            Err(MonitorError::Paused) => (Err(Text::new("processes-status-paused")), None),
            Err(MonitorError::Failed(e @ BackendError::Manager(ManagerError::Locked))) => (Err(error_text(&e)), None),
            Err(MonitorError::Failed(e)) => (Err(error_text(&e)), Some(Duration::ZERO)),
        };
        {
            let mut state = inner.lock();
            if state.generation != epoch {
                return Ok(ProcessSignalled::Stale);
            }
            if let Some(after) = again {
                let at = Instant::now() + after;
                state.soon = Some(state.soon.map_or(at, |soon| soon.min(at)));
            }
        }
        if again.is_some() {
            inner.nudge.notify_one();
        }
        drop(sending);
        outcome.map_err(|text| app_error(&text))
    }
}

impl Processes {
    pub(crate) fn new(core: Arc<Core>, monitor: Arc<Monitor>) -> Processes {
        Processes {
            inner: Arc::new(Inner {
                core,
                monitor,
                state: Mutex::default(),
                nudge: Notify::new(),
            }),
        }
    }

    #[cfg(test)]
    fn watch(&self, connection: String) {
        self.inner.restart(self.inner.lock(), connection.parse().ok(), false);
    }

    #[cfg(test)]
    fn unwatch(&self) {
        self.inner.restart(self.inner.lock(), None, false);
    }

    pub(crate) fn close(&self) {
        self.inner.restart(self.inner.lock(), None, true);
    }
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    fn offered(&self, id: &str) -> Option<(Uuid, String, u32, String)> {
        let picked = self
            .lock()
            .target(id)
            .map(|(connection, collector, _, entry)| (connection, collector, (entry.name.clone(), entry.pid, entry.user.clone())));
        picked
            .ok()
            .filter(|&(connection, collector, _)| self.monitor.holds(connection, collector))
            .map(|(connection, _, (name, pid, user))| (connection, name, pid, user))
    }

    fn edit_claims(self: &Arc<Self>, edit: impl FnOnce(&mut crate::claims::Claims)) {
        let mut state = self.lock();
        edit(&mut state.claims);
        let connection = state.claims.target().and_then(|id| id.parse().ok());
        if connection != state.connection {
            self.restart(state, connection, false);
        }
    }

    fn restart(self: &Arc<Self>, mut guard: MutexGuard<'_, State>, connection: Option<Uuid>, closing: bool) {
        {
            let state = &mut *guard;
            if state.closed {
                return;
            }
            if let Some(task) = state.task.take() {
                task.abort();
            }
            state.closed = closing;
            state.token += 1;
            state.generation += 1;
            state.revision += 1;
            state.connection = connection;
            state.status = if connection.is_some() {
                ProcessesStatus::Waiting
            } else {
                ProcessesStatus::Idle
            };
            (state.note, state.collector, state.origin, state.soon) = (None, None, None, None);
            state.clear();
            state.filter.clear();
            state.selection = None;
            state.task = connection.map(|id| self.core.runtime.spawn(self.clone().watching(state.token, id)).abort_handle());
        }
        drop(guard);
        self.core.notify_only(ModelId::Processes);
    }

    async fn watching(self: Arc<Self>, token: u64, connection: Uuid) {
        let start = Instant::now();
        let mut round = Round::default();
        loop {
            let next = self.round(token, connection, &mut round).await;
            {
                let mut state = self.lock();
                if state.token == token {
                    state.soon = state.soon.filter(|at| *at > Instant::now());
                }
            }
            let tick = sleep_until(start + Duration::from_secs((start.elapsed().as_secs() / EVERY_SECS + 1) * EVERY_SECS));
            let (generation, released) = match next {
                Next::Stop => return,
                Next::Tick => {
                    select! {
                        () = tick => {}
                        () = self.early() => {}
                    }
                    continue;
                }
                Next::Held(generation, released) => (generation, released),
            };
            let mut notified = pin!(released.notified());
            notified.as_mut().enable();
            if self.monitor.holds(connection, generation) {
                select! {
                    biased;
                    () = &mut notified => {}
                    () = tick => continue,
                    () = self.early() => continue,
                }
            }
            round.previous = None;
            self.show(token, ProcessesStatus::Waiting);
        }
    }

    async fn round(&self, token: u64, connection: Uuid, round: &mut Round) -> Next {
        let Lease { link, generation, released } = match self.monitor.lease(connection) {
            Leased::Ready(lease) => lease,
            other => {
                self.show(
                    token,
                    match other {
                        Leased::Probing => ProcessesStatus::Loading,
                        Leased::Off => ProcessesStatus::Off,
                        Leased::Paused => ProcessesStatus::Paused,
                        Leased::Unsupported => ProcessesStatus::Unsupported,
                        Leased::NeedsAgent => ProcessesStatus::NeedsAgent,
                        _ => ProcessesStatus::Waiting,
                    },
                );
                return Next::Tick;
            }
        };
        let held = Next::Held(generation, released.clone());
        if round.unsupported == Some(generation) {
            self.show(token, ProcessesStatus::Unsupported);
            return held;
        }
        if round.quiet.is_some_and(|(of, until)| of == generation && Instant::now() < until) {
            self.show(token, ProcessesStatus::Paused);
            return held;
        }
        let mut notified = pin!(released.notified());
        notified.as_mut().enable();
        if !self.monitor.holds(connection, generation) {
            return held;
        }
        if !self.loading(token, generation) {
            return Next::Stop;
        }
        let listed = select! {
            biased;
            () = &mut notified => return held,
            listed = list(&self.monitor, connection, generation, &*link) => listed,
        };
        let Some(listed) = listed else {
            return held;
        };
        drop(link);
        if !self.monitor.holds(connection, generation) {
            return held;
        }
        match listed {
            Ok(listing) => {
                let listing = Arc::new(listing);
                let earlier = round
                    .previous
                    .take()
                    .filter(|(of, earlier)| *of == generation && (&earlier.boot, earlier.space) == (&listing.boot, listing.space))
                    .map(|(_, listing)| listing);
                let usage = rokan_core::collect::usage(earlier.as_deref(), &listing);
                let entries = listing
                    .processes
                    .iter()
                    .zip(usage)
                    .map(|(process, cpu)| entry(process, cpu, listing.space == Some(0)))
                    .collect();
                round.previous = Some((generation, listing.clone()));
                self.listed(token, connection, generation, listing, entries);
            }
            Err(MonitorError::Paused) => {
                round.quiet = Some((generation, Instant::now() + PAUSE));
                self.show(token, ProcessesStatus::Paused);
            }
            Err(MonitorError::Unsupported) if round.previous.as_ref().is_some_and(|(of, _)| *of == generation) => {
                self.stale(token, Text::new("error-unavailable"));
            }
            Err(MonitorError::Unsupported) => {
                (round.previous, round.unsupported) = (None, Some(generation));
                self.show(token, ProcessesStatus::Unsupported);
            }
            Err(MonitorError::Failed(BackendError::Manager(ManagerError::CommandLimit(CommandLimit::Output)))) => {
                self.stale(token, Text::new("processes-too-many"));
            }
            Err(MonitorError::Failed(e)) => self.stale(token, error_text(&e)),
        }
        held
    }

    fn show(&self, token: u64, status: ProcessesStatus) {
        self.change(token, |state| {
            let changed = state.status != status || state.note.is_some() || !state.entries.is_empty();
            (state.status, state.note) = (status, None);
            state.clear();
            changed
        });
    }

    fn loading(&self, token: u64, collector: u64) -> bool {
        let changed = {
            let mut guard = self.lock();
            let state = &mut *guard;
            if state.token != token {
                return false;
            }
            if state.collector != Some(collector) {
                state.generation += 1;
                (state.collector, state.origin, state.soon) = (Some(collector), None, None);
                (state.status, state.note) = (ProcessesStatus::Waiting, None);
                state.clear();
            }
            let changed = !matches!(state.status, ProcessesStatus::Live | ProcessesStatus::Stale | ProcessesStatus::Loading);
            if changed {
                state.status = ProcessesStatus::Loading;
                state.revision += 1;
            }
            changed
        };
        if changed {
            self.core.notify(ModelId::Processes);
        }
        self.lock().token == token
    }

    fn listed(&self, token: u64, connection: Uuid, collector: u64, listing: Arc<Listing>, entries: Vec<Entry>) {
        if !self.monitor.holds(connection, collector) {
            return;
        }
        {
            let mut state = self.lock();
            if state.token != token || state.collector != Some(collector) {
                return;
            }
            let origin = (listing.boot.clone(), listing.space);
            if state.status == ProcessesStatus::Live && state.origin.as_ref() == Some(&origin) && state.entries == entries {
                state.listing = Some(listing);
                return;
            }
            if state.origin.as_ref().is_some_and(|known| *known != origin) {
                state.generation += 1;
            }
            state.origin = Some(origin);
            (state.status, state.note, state.entries, state.listing) = (ProcessesStatus::Live, None, entries, Some(listing));
            state.revision += 1;
        }
        if !self.monitor.holds(connection, collector) {
            let mut state = self.lock();
            if state.token == token {
                state.status = ProcessesStatus::Waiting;
                state.clear();
                state.revision += 1;
            }
        }
        self.core.notify(ModelId::Processes);
    }

    async fn early(&self) {
        loop {
            let nudged = self.nudge.notified();
            let soon = self.lock().soon;
            match soon {
                Some(at) => select! {
                    () = sleep_until(at) => return,
                    () = nudged => {}
                },
                None => nudged.await,
            }
        }
    }

    fn stale(&self, token: u64, note: Text) {
        self.change(token, |state| {
            let changed = state.status != ProcessesStatus::Stale || state.note.as_ref() != Some(&note);
            (state.status, state.note) = (ProcessesStatus::Stale, Some(note));
            changed
        });
    }

    fn change(&self, token: u64, edit: impl FnOnce(&mut State) -> bool) {
        {
            let mut state = self.lock();
            if state.token != token || !edit(&mut state) {
                return;
            }
            state.revision += 1;
        }
        self.core.notify(ModelId::Processes);
    }
}

impl State {
    fn clear(&mut self) {
        self.entries.clear();
        self.listing = None;
    }

    fn target(&self, id: &str) -> Result<(Uuid, u64, Target, &Entry), &'static str> {
        let Some(entry) = self.entries.iter().find(|entry| entry.id(self.generation) == id) else {
            return Err(GONE);
        };
        if self.sending.contains(id) {
            return Err("processes-row-busy");
        }
        let (ProcessesStatus::Live, Some(connection), Some(collector)) = (self.status, self.connection, self.collector) else {
            return Err(GONE);
        };
        let target = self.listing.as_ref().and_then(|listing| listing.target(entry.pid)).ok_or(GONE)?;
        Ok((connection, collector, target, entry))
    }
}

struct Sending<'a>(&'a Inner, String);

impl Drop for Sending<'_> {
    fn drop(&mut self) {
        self.0.lock().sending.remove(&self.1);
    }
}

impl Entry {
    fn id(&self, generation: u64) -> String {
        format!("{generation}-{}-{}", self.pid, self.started_ms)
    }

    fn row(&self, generation: u64, lang: &str, memory_total: Option<u64>) -> ProcessRow {
        let memory_permille = self
            .memory
            .zip(memory_total)
            .and_then(|(used, total)| crate::monitor::ratio(used.min(total).into(), total.into()));
        ProcessRow {
            id: self.id(generation),
            pid: self.pid,
            name: self.name.clone(),
            user: self.user.clone(),
            cpu: self
                .cpu
                .map(|n| crate::format::decimal(format!("{}.{}%", n / 10, n % 10), lang))
                .unwrap_or_default(),
            memory: self.memory.map(format::bytes).unwrap_or_default(),
            cpu_permille: self.cpu,
            memory_permille,
            cpu_level: process_level(self.cpu.unwrap_or(0)),
            memory_level: process_level(memory_permille.unwrap_or(0).into()),
            threads: self.threads.map(|n| n.to_string()).unwrap_or_default(),
            state: state_word(self.state, lang),
            command: self.command.clone(),
        }
    }
}

async fn list(monitor: &Monitor, connection: Uuid, generation: u64, link: &dyn MonitorLink) -> Option<Result<Listing, MonitorError>> {
    if !monitor.holds(connection, generation) {
        return None;
    }
    Some(link.processes().await)
}

async fn send(
    monitor: &Monitor,
    connection: Uuid,
    generation: u64,
    link: &dyn MonitorLink,
    target: Target,
    signal: Signal,
) -> Option<Result<Signalled, MonitorError>> {
    if !monitor.holds(connection, generation) {
        return None;
    }
    Some(link.signal(target, signal).await)
}

fn entry(process: &Process, cpu: Option<u32>, mac: bool) -> Entry {
    let known = !mac || process.threads != 0 || process.resident != 0 || process.cpu_ms != 0;
    Entry {
        pid: process.pid,
        started_ms: process.started_ms,
        name: plain(&process.name, NAME_CHARS),
        user: process.user.as_deref().map_or_else(|| process.uid.to_string(), |name| plain(name, USER_CHARS)),
        cpu: cpu.filter(|_| known),
        memory: known.then_some(process.resident),
        threads: known.then_some(process.threads),
        state: process.state,
        command: plain(&process.command, COMMAND_CHARS),
    }
}

fn state_word(state: char, lang: &str) -> String {
    let id = match state {
        'R' => "processes-state-running",
        'S' => "processes-state-sleeping",
        'D' => "processes-state-disk",
        'T' => "processes-state-stopped",
        't' => "processes-state-traced",
        'Z' => "processes-state-zombie",
        'I' => "processes-state-idle",
        other => return plain(&other.to_string(), 1),
    };
    Text::new(id).render(lang)
}

fn order(key: SortKey, ascending: bool, (a, row_a): &(&Entry, ProcessRow), (b, row_b): &(&Entry, ProcessRow)) -> Ordering {
    let directed = |order: Ordering| if ascending { order } else { order.reverse() };
    let text = |x: &str, y: &str| directed(natural(&x.to_lowercase(), &y.to_lowercase()));
    let first = match key {
        SortKey::Name => text(&row_a.name, &row_b.name),
        SortKey::Pid => directed(a.pid.cmp(&b.pid)),
        SortKey::User => text(&row_a.user, &row_b.user),
        SortKey::Cpu => a
            .cpu
            .is_none()
            .cmp(&b.cpu.is_none())
            .then_with(|| directed(a.cpu.cmp(&b.cpu)))
            .then_with(|| b.memory.cmp(&a.memory)),
        SortKey::Memory => directed(a.memory.cmp(&b.memory)),
        SortKey::Threads => directed(a.threads.cmp(&b.threads)),
        SortKey::State => text(&row_a.state, &row_b.state),
    };
    first.then_with(|| a.pid.cmp(&b.pid))
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn process_label(action: ProcessAction) -> String {
    i18n::t(match action {
        ProcessAction::End => "ui-processes-end",
        ProcessAction::Kill => "ui-processes-kill",
    })
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn process_notice(result: ProcessSignalled) -> Option<String> {
    (result == ProcessSignalled::Stale).then(|| i18n::t("ui-processes-unknown"))
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn clear_process_selection(row: bool, selected: bool, modified: bool) -> bool {
    !row || selected && modified
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum ProcessContent {
    Busy,
    Sentence,
    Table,
    NoMatch,
    Empty,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn process_content(status: ProcessesStatus, total: u32, shown: u32, filtered: bool) -> ProcessContent {
    use ProcessesStatus::*;
    match status {
        Waiting | Loading => ProcessContent::Busy,
        Stale if total == 0 && shown == 0 => ProcessContent::Sentence,
        Live | Stale if shown > 0 => ProcessContent::Table,
        Live | Stale if filtered => ProcessContent::NoMatch,
        Live | Stale => ProcessContent::Empty,
        _ => ProcessContent::Sentence,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{App, BootState, Listener};
    use crate::backend::Backend;
    use crate::backend::mock::{MockBackend, MockListing, MockMonitor, MockScenario, MockSignalled, method};
    use crate::editor::EditorField;
    use crate::monitor::{MonitorStatus, Watched};
    use crate::testing::{make, until};
    use ProcessesStatus::{Idle, Live, Loading, Off, Paused, Stale, Unsupported, Waiting};
    use rokan_core::ssh::Line;
    use std::cell::Cell;
    use std::collections::HashMap;
    use std::sync::{OnceLock, Weak};
    use tokio::runtime::Handle;
    use tokio::task::yield_now;

    const A: Uuid = Uuid::from_u128(1);
    const B: Uuid = Uuid::from_u128(2);
    const C: Uuid = Uuid::from_u128(3);
    const D: Uuid = Uuid::from_u128(4);
    const BOOT: &str = "0f8fad5b-d9cb-469f-a165-70867728950e";

    type Env = crate::testing::Env<Fixture>;

    struct Fixture {
        monitor: Arc<Monitor>,
        processes: Arc<Processes>,
        seq: Cell<u64>,
    }

    async fn env() -> Env {
        env_with(MockScenario::FirstRun).await
    }

    async fn env_with(scenario: MockScenario) -> Env {
        let (app, mock, rec) = make(scenario).await;
        Env {
            fixture: Fixture {
                monitor: app.monitor(),
                processes: app.processes(),
                seq: Cell::new(0),
            },
            app,
            mock,
            rec,
        }
    }

    impl Env {
        fn push(&self, hosts: &[(Uuid, u64)]) {
            self.push_on(hosts, 1);
        }

        fn push_on(&self, hosts: &[(Uuid, u64)], line: u64) {
            self.seq.set(self.seq.get() + 1);
            self.monitor.sessions(self.seq.get(), watched(hosts, line));
        }

        fn live(&self, host: Uuid) -> bool {
            self.monitor
                .state()
                .hosts
                .iter()
                .any(|h| h.connection == host.to_string() && h.status == MonitorStatus::Live)
        }

        async fn start_watching(&self) {
            self.collecting(&[(A, 1)]).await;
            self.watch(A);
            drain().await;
        }

        async fn collecting(&self, hosts: &[(Uuid, u64)]) {
            self.push(hosts);
            drain().await;
            if !hosts.iter().all(|(host, _)| self.live(*host)) {
                self.seconds(1).await;
            }
            until("the collectors opened", || hosts.iter().all(|(host, _)| self.live(*host))).await;
        }

        fn watch(&self, host: Uuid) {
            self.processes.watch(host.to_string());
        }

        fn listed(&self) -> usize {
            self.mock
                .calls()
                .iter()
                .filter(|call| call.starts_with(&format!("{} ", method::MONITOR_PROCESSES)))
                .count()
        }

        fn listed_for(&self, host: Uuid) -> usize {
            self.mock
                .calls()
                .iter()
                .filter(|call| **call == format!("{} {host}", method::MONITOR_PROCESSES))
                .count()
        }

        async fn seconds(&self, n: u64) {
            for _ in 0..n {
                tokio::time::advance(Duration::from_secs(1)).await;
                drain().await;
            }
        }

        fn state(&self) -> ProcessesSnapshot {
            self.processes.state()
        }

        fn rows(&self) -> Vec<ProcessRow> {
            let snapshot = self.state();
            self.processes.rows(0, snapshot.shown).rows
        }

        fn said(&self) -> (ProcessesStatus, String) {
            let state = self.state();
            (state.status, state.note)
        }

        fn names(&self) -> Vec<String> {
            self.rows().into_iter().map(|row| row.name).collect()
        }

        fn pids(&self) -> Vec<u32> {
            self.rows().into_iter().map(|row| row.pid).collect()
        }

        fn ids(&self) -> HashSet<String> {
            self.rows().into_iter().map(|row| row.id).collect()
        }

        fn notices(&self) -> usize {
            self.rec.changed().iter().filter(|model| **model == ModelId::Processes).count()
        }

        fn generation(&self, host: Uuid) -> u64 {
            match self.monitor.lease(host) {
                Leased::Ready(lease) => lease.generation,
                _ => panic!("no collector"),
            }
        }

        async fn stopped(&self) -> u64 {
            let token = {
                let mut state = self.processes.inner.lock();
                state.task.take().unwrap().abort();
                state.token
            };
            drain().await;
            token
        }

        fn cpus(&self) -> Vec<String> {
            self.rows().into_iter().map(|row| row.cpu).collect()
        }

        fn id(&self, pid: u32) -> String {
            self.rows().into_iter().find(|row| row.pid == pid).unwrap().id
        }

        fn menu(&self, id: &str) -> Vec<ProcessAction> {
            self.processes.menu(id.into())
        }

        fn confirmations(&self, id: &str) -> [Option<ProcessConfirmation>; 2] {
            BOTH.map(|action| self.processes.confirmation(id.into(), action))
        }

        fn refuses(&self, id: &str) {
            assert_eq!(self.confirmations(id), [None, None], "{id}");
            assert!(self.menu(id).is_empty(), "{id}");
        }

        fn target(&self, pid: u32) -> Target {
            self.processes.inner.lock().listing.as_ref().unwrap().target(pid).unwrap()
        }

        fn signalled(&self) -> usize {
            self.mock
                .calls()
                .iter()
                .filter(|call| call.starts_with(&format!("{} ", method::MONITOR_SIGNAL)))
                .count()
        }

        fn sending(&self, id: &str, action: ProcessAction) -> tokio::task::JoinHandle<Result<ProcessSignalled, AppError>> {
            let (processes, id) = (self.processes.clone(), id.to_owned());
            tokio::spawn(async move { processes.signal(id, action).await })
        }

        async fn signal(&self, id: &str, action: ProcessAction) -> Result<ProcessSignalled, AppError> {
            answered(self.sending(id, action)).await
        }
    }

    async fn answered(call: tokio::task::JoinHandle<Result<ProcessSignalled, AppError>>) -> Result<ProcessSignalled, AppError> {
        until("the signal answered", || call.is_finished()).await;
        call.await.unwrap()
    }

    fn refused(message: &str) -> Result<ProcessSignalled, AppError> {
        Err(AppError::Failed { message: message.into() })
    }

    const BOTH: [ProcessAction; 2] = [ProcessAction::End, ProcessAction::Kill];
    const ROW_GONE: &str = "This process is no longer in the list";

    async fn drain() {
        for _ in 0..100 {
            yield_now().await;
        }
    }

    fn watched(hosts: &[(Uuid, u64)], line: u64) -> HashMap<Uuid, Watched> {
        hosts.iter().map(|&(host, token)| (host, Watched { token, line: Line(line) })).collect()
    }

    #[test]
    fn only_an_uncertain_signal_needs_a_notice() {
        for result in [ProcessSignalled::Sent, ProcessSignalled::Gone] {
            assert_eq!(process_notice(result), None);
        }
        assert!(process_notice(ProcessSignalled::Stale).is_some());
        assert_ne!(process_label(ProcessAction::Kill), process_label(ProcessAction::End));
    }

    #[test]
    fn a_plain_click_keeps_the_selected_process() {
        for (row, selected, modified, clear) in [
            (true, true, false, false),
            (true, true, true, true),
            (true, false, true, false),
            (false, false, false, true),
        ] {
            assert_eq!(clear_process_selection(row, selected, modified), clear);
        }
    }

    #[test]
    fn process_panel_only_spins_while_fetching() {
        use ProcessesStatus::*;
        for status in [Waiting, Loading, Off, Idle] {
            assert_eq!(
                process_content(status, 0, 0, false) == ProcessContent::Busy,
                matches!(status, Waiting | Loading)
            );
        }
        for status in [Idle, Off, Paused, Unsupported, NeedsAgent, Stale] {
            assert_eq!(process_content(status, 0, 0, false), ProcessContent::Sentence);
        }
        assert_eq!(process_content(Stale, 1, 1, false), ProcessContent::Table);
        assert_eq!(process_content(Live, 1, 0, true), ProcessContent::NoMatch);
    }

    #[allow(clippy::too_many_arguments)]
    fn process(pid: u32, cpu_ms: u64, resident: u64, name: &str, user: Option<&str>, uid: u32, state: char, threads: u32, command: &str) -> Process {
        Process {
            pid,
            parent: 1,
            uid,
            user: user.map(str::to_owned),
            state,
            threads,
            resident,
            cpu_ms,
            started_ms: u64::from(pid) * 100,
            name: name.into(),
            command: command.into(),
        }
    }

    fn listing(n: u64, processes: Vec<Process>) -> Listing {
        Listing {
            boot: BOOT.into(),
            uptime_ms: 1_000_000 + 5000 * n,
            space: Some(4_026_531_836),
            processes,
        }
    }

    fn table(n: u64) -> Listing {
        let busy = |ms: u64| ms * n;
        let mut processes = vec![
            process(20, busy(500), 500, "alpha", None, 1001, 'R', 4, "alpha --Flag"),
            process(30, busy(500), 300, "beta", Some("root"), 0, 'S', 2, "/usr/sbin/beta --daemon"),
            process(40, busy(500), 500, "Gamma", Some("app"), 1000, 'Z', 1, ""),
            process(50, busy(6170), 100, "delta", Some("app"), 1000, 'S', 8, "/opt/delta/run"),
        ];
        if n > 0 {
            processes.push(process(60, 90, 900, "eps\u{7}ilon", Some("root"), 0, 'D', 3, "python3 serve.py"));
        }
        listing(n, processes)
    }

    async fn tabled(env: &Env) {
        env.mock.set_processes(A, vec![MockListing::Listing(table(0)), MockListing::Listing(table(1))]);
        env.start_watching().await;
        env.seconds(5).await;
        assert_eq!(env.state().status, Live);
        assert_eq!(env.listed(), 2);
    }

    #[tokio::test(start_paused = true)]
    async fn only_a_change_of_target_restarts_the_watch() {
        let env = env().await;
        let p = &env.processes;
        p.claim("old".into(), None);
        assert!(p.owns("old".into()));
        p.claim("new".into(), Some(A.to_string()));
        let before = env.rec.changed().len();
        p.follow("old".into(), Some(A.to_string()));
        assert!(p.owns("old".into()) && p.owns("new".into()));
        p.follow("old".into(), Some(B.to_string()));
        assert!(!p.owns("old".into()));
        p.follow("new".into(), Some(A.to_string()));
        assert_eq!(env.rec.changed().len(), before);
        p.release("new".into());
        assert_eq!(p.state().connection, Some(B.to_string()));
        p.follow("old".into(), None);
        assert_eq!(p.state().status, Idle);
        p.release("old".into());
        assert!(!p.owns("old".into()));
    }

    #[tokio::test(start_paused = true)]
    async fn selection_holds_the_published_order_across_skipped_samples() {
        let env = env().await;
        tabled(&env).await;
        let p = &env.processes;
        let header = p.state();
        let page = p.rows(0, 5);
        assert_eq!(header.version, page.version);
        let id = page.rows[1].id.clone();
        let pids = || p.rows(0, 5).rows.into_iter().map(|r| r.pid).collect::<Vec<_>>();
        for (pid, cpu) in [(30, 5000), (40, 6000)] {
            let mut state = p.inner.lock();
            state.entries.iter_mut().find(|r| r.pid == pid).unwrap().cpu = Some(cpu);
            state.revision += 1;
        }
        p.select(Some(id.clone()));
        assert_eq!(p.state().selection.as_ref(), Some(&id));
        assert_eq!(pids(), [50, 20, 40, 30, 60]);
        assert_eq!(p.rows(2, 1).rows[0].cpu_permille, Some(6000));
        p.select(None);
        assert_eq!(p.state().selection, None);
        assert_eq!(pids(), [40, 30, 50, 20, 60]);
        p.select(Some(id.clone()));
        p.set_sort("pid".into(), true).await.unwrap();
        assert_eq!(p.state().selection.as_ref(), Some(&id));
        assert_eq!(pids(), [20, 30, 40, 50, 60]);
        p.set_filter("alpha".into());
        assert_eq!(p.state().selection.as_ref(), Some(&id));
        assert_eq!(pids(), [20]);
        p.inner.lock().generation += 1;
        p.inner.lock().revision += 1;
        assert_eq!(p.state().selection, None);
        p.select(Some(id));
        assert_eq!(p.state().selection, None);
        p.select(Some(p.rows(0, 1).rows[0].id.clone()));
        assert!(p.state().selection.is_some());
        p.claim("panel".into(), Some(B.to_string()));
        assert!(p.state().selection.is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn watch_polls_serially_and_unwatch_cancels_an_in_flight_listing() {
        let env = env().await;
        env.collecting(&[(A, 1)]).await;
        env.seconds(20).await;
        assert_eq!(env.listed(), 0);

        let gate = env.mock.gate(method::MONITOR_PROCESSES, 1);
        env.watch(A);
        drain().await;
        assert_eq!((env.listed(), env.said()), (1, (Loading, "Loading processes…".to_owned())));
        env.seconds(10).await;
        assert_eq!(env.listed(), 1);
        gate.release();
        drain().await;
        assert_eq!((env.listed(), env.state().status), (1, Live));
        env.seconds(4).await;
        assert_eq!(env.listed(), 1);
        env.seconds(1).await;
        assert_eq!(env.listed(), 2);
        env.seconds(10).await;
        assert_eq!(env.listed_for(A), 4, "regular polls after slow first listing");
        let state = env.state();
        assert_eq!((state.connection, state.status, state.note.as_str()), (Some(A.to_string()), Live, ""));
        assert_eq!((state.total, state.shown as usize), (13, 13));
        let gate = env.mock.gate(method::MONITOR_PROCESSES, 5);
        env.seconds(5).await;
        assert_eq!(env.listed(), 5);
        env.processes.unwatch();
        let state = env.state();
        assert_eq!((state.connection, state.status, state.note.as_str(), state.total), (None, Idle, "", 0));
        assert!(state.shown == 0);
        until("the held listing was cancelled", || env.mock.dropped(method::MONITOR_PROCESSES) == 1).await;
        gate.release();
        env.seconds(20).await;
        assert_eq!(env.listed(), 5);
        assert_eq!((env.state().status, env.rows().len()), (Idle, 0));
    }

    #[tokio::test(start_paused = true)]
    async fn new_watch_or_collector_resets_cpu_and_ids() {
        for case in ["watch", "collector"] {
            let env = env().await;
            env.start_watching().await;
            env.seconds(5).await;
            assert!(env.cpus().iter().any(|cpu| !cpu.is_empty()));
            let before = env.ids();
            if case == "watch" {
                env.processes.set_filter("nginx".into());
                assert_eq!(env.names(), ["nginx"; 3]);

                env.watch(A);
                drain().await;
                assert_eq!(env.state().filter, "");
            } else {
                env.push(&[(A, 2)]);
                drain().await;
                assert_eq!(env.state().status, Waiting);
                env.seconds(5).await;
            }
            assert_eq!((env.listed(), env.state().status, env.rows().len()), (3, Live, 13), "{case}");
            assert!(env.cpus().iter().all(String::is_empty));
            assert!(env.ids().is_disjoint(&before));
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_late_listing_of_another_connection_is_dropped() {
        let env = env().await;
        let only = listing(0, vec![process(77, 0, 1, "only-a", Some("root"), 0, 'S', 1, "")]);
        env.mock.set_processes(A, vec![MockListing::Listing(only)]);
        env.collecting(&[(A, 1), (B, 1)]).await;
        let gate = env.mock.gate(method::MONITOR_PROCESSES, 1);
        env.watch(A);
        drain().await;
        assert_eq!((env.listed_for(A), env.state().status), (1, Loading));
        env.watch(B);
        drain().await;
        assert_eq!((env.listed_for(B), env.state().status), (1, Live));
        gate.release();
        drain().await;
        let state = env.state();
        assert_eq!((state.connection, state.total), (Some(B.to_string()), 13));
        assert!(!env.names().contains(&"only-a".to_owned()));
        assert_eq!(env.mock.dropped(method::MONITOR_PROCESSES), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn a_released_collector_cancels_the_listing() {
        let env = env().await;
        env.collecting(&[(A, 1)]).await;
        let gate = env.mock.gate(method::MONITOR_PROCESSES, 1);
        env.watch(A);
        drain().await;
        assert_eq!(env.state().status, Loading);
        env.push(&[]);
        drain().await;
        let state = env.state();
        assert_eq!((state.status, state.note.as_str(), state.total), (Waiting, "Waiting for the connection", 0));
        until("the listing in flight was dropped", || env.mock.dropped(method::MONITOR_PROCESSES) == 1).await;
        gate.release();
        drain().await;
        assert_eq!(env.state(), state);

        env.collecting(&[(A, 1)]).await;
        let gate = env.mock.gate(method::MONITOR_PROCESSES, 2);
        env.seconds(4).await;
        assert_eq!((env.listed(), env.state().status), (2, Loading));
        env.monitor.set_enabled(false).await.unwrap();
        drain().await;
        let state = env.state();
        assert_eq!((state.status, state.note.as_str(), state.total), (Off, "Resource monitoring is off", 0));
        until("the listing in flight was dropped", || env.mock.dropped(method::MONITOR_PROCESSES) == 2).await;
        gate.release();
        drain().await;
        assert_eq!(env.state(), state);
    }

    #[tokio::test(start_paused = true)]
    async fn a_new_collector_recovers_an_unsupported_page() {
        let env = env().await;
        env.mock.set_processes(A, vec![MockListing::Unsupported]);
        env.start_watching().await;
        assert_eq!(env.said(), (Unsupported, "Processes cannot be listed on this host".to_owned()));
        env.seconds(10).await;
        assert_eq!((env.listed(), env.state().status), (1, Unsupported));
        env.mock.set_processes(A, Vec::new());
        env.mock.fail_next(method::MONITOR_SAMPLE, BackendError::Unavailable);
        env.seconds(1).await;
        assert_eq!(env.state().status, Waiting);
        env.seconds(9).await;
        assert_eq!((env.listed(), env.state().status), (2, Live));
    }

    #[tokio::test(start_paused = true)]
    async fn a_process_row_survives_an_edit() {
        let env = env_with(MockScenario::Populated { connections: 1, groups: 0 }).await;
        let host = env.mock.connections().await.unwrap()[0].id;
        env.app.sessions().connect(host.to_string());
        until("the collector opened", || env.live(host)).await;
        env.watch(host);
        drain().await;
        let id = env.id(1205);
        let editor = env.app.editor();
        editor.open(Some(host.to_string()), None).await.unwrap();
        editor.set_text(EditorField::Host, "new.example".into());
        editor.save(None).await.unwrap();
        env.seconds(5).await;
        assert_eq!((env.listed(), env.state().status, env.id(1205)), (2, Live, id.clone()));
        assert_eq!(env.menu(&id), BOTH);
        let target = env.target(1205);
        assert_eq!(env.signal(&id, ProcessAction::End).await, Ok(ProcessSignalled::Sent));
        assert_eq!(env.mock.signals(host), [(target, Signal::Term)]);
    }

    #[tokio::test(start_paused = true)]
    async fn an_old_row_never_reaches_the_new_line() {
        let env = env().await;
        env.start_watching().await;
        let id = env.id(1205);
        assert_eq!(env.menu(&id), BOTH);
        env.push_on(&[(A, 1)], 2);
        drain().await;
        assert_eq!(env.state().status, Waiting);
        env.seconds(5).await;
        assert_eq!((env.listed(), env.state().status), (2, Live));
        assert_eq!(env.mock.monitor_lines().last(), Some(&(A, Line(2))));
        assert_ne!(env.id(1205), id);
        assert!(env.menu(&id).is_empty());
        assert_eq!(env.signal(&id, ProcessAction::End).await, refused(ROW_GONE));
        assert_eq!(env.signalled(), 0);
        assert!(env.mock.signals(A).is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn each_state_has_its_sentence() {
        let env = env().await;
        env.monitor.set_enabled(false).await.unwrap();
        env.watch(A);
        drain().await;
        assert_eq!(env.said(), (Off, "Resource monitoring is off".to_owned()));
        env.monitor.set_enabled(true).await.unwrap();
        env.watch(A);
        drain().await;
        let waiting = (Waiting, "Waiting for the connection".to_owned());
        assert_eq!(env.said(), waiting);
        let opening = env.mock.gate(method::OPEN_MONITOR, 1);
        env.push(&[(A, 1)]);
        drain().await;
        env.watch(A);
        drain().await;
        assert_eq!(env.said(), waiting);
        env.mock.set_monitor(B, MockMonitor::Paused);
        env.mock.set_monitor(C, MockMonitor::Unsupported);
        env.push(&[(A, 1), (B, 1), (C, 1)]);
        env.seconds(1).await;
        env.watch(B);
        drain().await;
        let paused = (Paused, "Paused: the host's session limit is reached".to_owned());
        assert_eq!(env.said(), paused);
        env.seconds(1).await;
        env.watch(C);
        drain().await;
        let unsupported = (Unsupported, "Processes cannot be listed on this host".to_owned());
        assert_eq!(env.said(), unsupported);
        assert_eq!(env.listed(), 0);
        opening.release();

        env.mock.set_processes(D, vec![MockListing::Paused]);
        env.collecting(&[(D, 1)]).await;
        let gate = env.mock.gate(method::MONITOR_PROCESSES, 1);
        env.watch(D);
        drain().await;
        assert_eq!(env.said(), (Loading, "Loading processes…".to_owned()));
        gate.release();
        drain().await;
        assert_eq!(env.said(), paused);
        env.mock.set_processes(D, Vec::new());
        env.seconds(25).await;
        assert_eq!((env.listed(), env.said()), (1, paused.clone()));
        env.seconds(5).await;
        assert_eq!((env.listed(), env.said()), (2, (Live, String::new())));

        env.watch(D);
        drain().await;
        assert_eq!((env.listed(), env.state().status), (3, Live));

        let ids = env.ids();
        env.mock.set_processes(D, vec![MockListing::TooMany]);
        env.seconds(5).await;
        assert_eq!((env.listed(), env.said()), (4, (Stale, "Too many processes to list".to_owned())));
        assert_eq!(env.ids(), ids);
        env.mock.set_processes(D, vec![MockListing::Failed]);
        env.seconds(5).await;
        assert_eq!((env.listed(), env.said()), (5, (Stale, "Not available".to_owned())));
        assert_eq!(env.ids(), ids);
        env.mock.set_processes(D, Vec::new());
        env.seconds(5).await;
        assert_eq!((env.listed(), env.said()), (6, (Live, String::new())));

        env.mock.set_processes(D, vec![MockListing::TooMany]);
        env.watch(D);
        drain().await;
        assert_eq!((env.listed(), env.said()), (7, (Stale, "Too many processes to list".to_owned())));
        assert!(env.rows().is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn process_permille_uses_one_cpu_and_host_memory() {
        let env = env().await;
        let sample = |n| listing(n, vec![process(42, 6170 * n, 6 << 30, "busy", None, 0, 'R', 2, "")]);
        env.mock
            .set_processes(A, vec![MockListing::Listing(sample(0)), MockListing::Listing(sample(1))]);
        env.start_watching().await;
        assert_eq!(env.rows()[0].cpu_permille, None);
        env.seconds(5).await;
        let row = &env.rows()[0];
        assert_eq!((row.cpu_permille, row.cpu_level), (Some(1234), MonitorLevel::Alert));
        assert_eq!((row.memory_permille, row.memory_level), (Some(750), MonitorLevel::High));
    }

    #[test]
    fn memory_out_of_range_and_inaccessible_tasks() {
        let p = process(1, 0, u64::MAX, "big", None, 0, 'S', 1, "");
        let e = entry(&p, None, false);
        for total in [None, Some(0)] {
            assert_eq!(e.row(1, "en", total).memory_permille, None);
        }
        assert_eq!(e.row(1, "en", Some(1)).memory_permille, Some(1000));
        let p = process(1, 0, 0, "launchd", Some("root"), 0, 'S', 0, "launchd");
        let row = entry(&p, Some(0), true).row(1, "en", None);
        assert!(row.cpu.is_empty() && row.memory.is_empty() && row.threads.is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn process_table_sorts_filters_and_confirms_the_selected_row() {
        let env = env().await;
        tabled(&env).await;
        let state = env.state();
        assert_eq!(
            state.sort,
            SortState {
                column: "cpu".into(),
                ascending: false
            }
        );
        let columns: Vec<(&str, &str, bool)> = state.columns.iter().map(|c| (c.id.as_str(), c.title.as_str(), c.sortable)).collect();
        assert_eq!(
            columns,
            [
                ("name", "Name", true),
                ("pid", "PID", true),
                ("user", "User", true),
                ("cpu", "CPU", true),
                ("memory", "Memory", true),
                ("threads", "Threads", true),
                ("state", "State", true),
                ("command", "Command", false),
            ]
        );
        assert_eq!(env.pids(), [50, 20, 40, 30, 60]);
        assert_eq!(env.cpus(), ["123.4%", "10.0%", "10.0%", "10.0%", ""]);
        let row = &env.rows()[1];
        assert_eq!(
            [&row.user, &row.memory, &row.threads, &row.state, &row.command],
            ["1001", "500 B", "4", "Running", "alpha --Flag"]
        );
        let sorted = [
            ("cpu", true, [20, 40, 30, 50, 60]),
            ("name", true, [20, 30, 50, 60, 40]),
            ("name", false, [40, 60, 50, 30, 20]),
            ("pid", true, [20, 30, 40, 50, 60]),
            ("pid", false, [60, 50, 40, 30, 20]),
            ("user", true, [20, 40, 50, 30, 60]),
            ("user", false, [30, 60, 40, 50, 20]),
            ("memory", true, [50, 30, 20, 40, 60]),
            ("memory", false, [60, 20, 40, 30, 50]),
            ("threads", true, [40, 30, 60, 20, 50]),
            ("threads", false, [50, 20, 60, 30, 40]),
            ("state", true, [60, 20, 30, 50, 40]),
            ("state", false, [40, 30, 50, 20, 60]),
            ("cpu", false, [50, 20, 40, 30, 60]),
        ];
        for (column, ascending, pids) in sorted {
            env.processes.set_sort(column.into(), ascending).await.unwrap();
            assert_eq!(env.pids(), pids, "{column} {ascending}");
            assert_eq!(
                env.state().sort,
                SortState {
                    column: column.into(),
                    ascending
                }
            );
        }
        let refused = Err(AppError::Failed {
            message: "Column not sortable".into(),
        });
        assert_eq!(env.processes.set_sort("command".into(), true).await, refused);
        assert_eq!(env.processes.set_sort("bogus".into(), true).await, refused);
        assert_eq!(env.state().sort.column, "cpu");
        let [end, _] = env.confirmations(&env.id(60));
        assert_eq!(
            end,
            confirmation(
                "End “epsilon”?",
                "PID 60, user root. The process is asked to quit (TERM) and can clean up first."
            )
        );
        let [_, kill] = env.confirmations(&env.id(20));
        assert_eq!(
            kill,
            confirmation(
                "Force kill “alpha”?",
                "PID 20, user 1001. The process is stopped at once (KILL); anything it has not saved is lost."
            )
        );
        let filtered = |text: &str| {
            env.processes.set_filter(text.into());
            let state = env.state();
            assert_eq!((state.total, state.filter.as_str()), (5, text), "filter {text}");
            env.pids()
        };
        assert_eq!(filtered(""), [50, 20, 40, 30, 60]);
        assert_eq!(filtered("ALPHA"), [20]);
        assert_eq!(filtered("daemon"), [30]);
        assert_eq!(filtered("EPSILON"), [60]);
        assert_eq!(filtered("app"), [50, 40]);
        assert_eq!(filtered("1001"), [20]);
        assert_eq!(filtered("60"), [60]);
        assert_eq!(filtered("gamma"), [40]);
        assert_eq!(filtered("nothing"), Vec::<u32>::new());
    }

    #[tokio::test(start_paused = true)]
    async fn server_text_is_sanitized() {
        let env = env().await;
        let processes = vec![
            process(
                10,
                0,
                1,
                &format!("ev\u{1b}il\u{202E}{}", "n".repeat(100)),
                Some("ro\not"),
                0,
                'S',
                1,
                &format!("\u{2066}{}", "c".repeat(5000)),
            ),
            process(11, 0, 1, "x", Some(&format!("\u{200F}{}", "u".repeat(100))), 5, 'X', 1, "a\u{2028}b\tc"),
            process(12, 0, 1, "y", None, 7, '\u{202E}', 1, ""),
        ];
        env.mock.set_processes(A, vec![MockListing::Listing(listing(0, processes))]);
        env.start_watching().await;
        env.processes.set_sort("pid".into(), true).await.unwrap();
        let rows = env.rows();
        assert_eq!(rows[0].name, format!("evil{}", "n".repeat(60)));
        assert_eq!(rows[0].user, "root");
        assert_eq!(rows[0].command, "c".repeat(256));
        assert_eq!(
            (rows[1].user.as_str(), rows[1].state.as_str(), rows[1].command.as_str()),
            (&*"u".repeat(64), "X", "abc")
        );
        assert_eq!((rows[2].user.as_str(), rows[2].state.as_str()), ("7", ""));
    }

    #[tokio::test(start_paused = true)]
    async fn competing_sort_writes_report_one_effective_change() {
        let env = env().await;
        let barrier = std::sync::Barrier::new(2);
        let write = || {
            barrier.wait();
            SORT.set(&env.app.core, TABLE, Some("memory".into()), true, Some(("cpu", false))).unwrap()
        };
        let ((a, first), (b, second)) = std::thread::scope(|scope| {
            let other = scope.spawn(write);
            (write(), other.join().unwrap())
        });
        assert_ne!(a, b);
        settings::wait(first).await.unwrap();
        settings::wait(second).await.unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn the_sort_is_saved_under_the_processes_table() {
        let env = env().await;
        let memory = SortState {
            column: "memory".into(),
            ascending: true,
        };
        env.processes.set_sort("memory".into(), true).await.unwrap();
        assert_eq!(env.app.settings().table("processes".into()).and_then(|table| table.sort), Some(memory.clone()));
        assert_eq!(env.state().sort, memory);
        let command = SortState {
            column: "command".into(),
            ascending: true,
        };
        let written = env.app.core.settings.edit_table(TABLE, |table| table.sort = Some(command)).unwrap();
        settings::wait(written).await.unwrap();
        assert_eq!(
            env.state().sort,
            SortState {
                column: "cpu".into(),
                ascending: false
            }
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_listing_of_a_let_go_collector_is_never_written() {
        let env = env().await;
        env.start_watching().await;
        let old = env.generation(A);
        let token = env.stopped().await;
        env.push(&[(A, 2)]);
        drain().await;
        let (before, notices) = (env.state(), env.notices());
        assert_eq!(
            (before.status, before.note.as_str(), before.shown as usize, before.total),
            (Waiting, "Waiting for the connection", 0, 0)
        );
        let late = process(99, 0, 1, "late", Some("root"), 0, 'S', 1, "");
        let entries = vec![entry(&late, None, false)];
        env.processes.inner.listed(token, A, old, Arc::new(listing(0, vec![late])), entries);
        assert_eq!(env.state(), before);
        assert_eq!(env.notices(), notices);
    }

    #[tokio::test(start_paused = true)]
    async fn a_round_of_a_replaced_watch_lists_nothing() {
        let env = env().await;
        env.collecting(&[(A, 1), (B, 1)]).await;
        env.watch(A);
        drain().await;
        let token = env.processes.inner.lock().token;
        env.watch(B);
        drain().await;
        let state = env.state();
        assert_eq!((env.listed_for(A), env.listed_for(B), state.status), (1, 1, Live));
        env.processes.inner.round(token, A, &mut Round::default()).await;
        assert_eq!(env.listed_for(A), 1);
        assert_eq!(env.state(), state);
    }

    #[tokio::test(start_paused = true)]
    async fn paused_rows_resume_in_place_unless_the_collector_is_replaced() {
        for replaced in [false, true] {
            let env = env().await;
            let mut listings = vec![MockListing::Listing(table(0)), MockListing::Paused];
            if !replaced {
                listings.push(MockListing::Listing(table(1)));
            }
            env.mock.set_processes(A, listings);
            env.start_watching().await;
            let before = env.ids();
            assert_eq!((env.state().status, before.len()), (Live, 4));
            env.seconds(5).await;
            assert_eq!((env.listed(), env.state().status, env.rows().len()), (2, Paused, 0));

            assert_eq!(
                (env.listed(), env.said()),
                (2, (Paused, "Paused: the host's session limit is reached".to_owned()))
            );
            if replaced {
                env.mock.set_processes(A, Vec::new());
                env.push(&[(A, 2)]);
                drain().await;
                env.seconds(5).await;
                assert_eq!((env.listed(), env.said()), (3, (Live, String::new())), "new collector");
            } else {
                env.seconds(30).await;
                assert_eq!((env.listed(), env.state().status), (3, Live));
                assert!(before.is_subset(&env.ids()), "{before:?} {:?}", env.ids());
                assert_eq!(env.cpus(), ["123.4%", "10.0%", "10.0%", "10.0%", ""]);
            }
        }
    }

    #[tokio::test(start_paused = true)]
    async fn the_menu_offers_both_for_a_listed_row() {
        let env = env().await;
        env.collecting(&[(A, 1)]).await;
        env.refuses("1-1205-41250");
        env.watch(A);
        drain().await;
        let worker = env.id(1205);
        assert_eq!(env.menu(&worker), BOTH);
        assert_eq!(env.menu(&env.id(2)), BOTH);
        env.refuses(&env.id(1));
        env.refuses("bogus");
        env.refuses(&worker.replace("-1205-", "-1204-"));
        env.mock.set_processes(A, vec![MockListing::Failed]);
        env.seconds(5).await;
        assert_eq!((env.state().status, env.id(1205)), (Stale, worker.clone()));
        env.refuses(&worker);
        env.mock.set_processes(A, Vec::new());
        env.seconds(5).await;
        assert_eq!((env.state().status, env.menu(&worker)), (Live, BOTH.to_vec()));
        assert!(env.confirmations(&worker).iter().all(Option::is_some));
        env.push(&[]);
        drain().await;
        assert_eq!(env.state().status, Waiting);
        env.refuses(&worker);
    }

    fn confirmation(title: &str, message: &str) -> Option<ProcessConfirmation> {
        Some(ProcessConfirmation {
            title: title.into(),
            message: message.into(),
        })
    }

    #[tokio::test(start_paused = true)]
    async fn windows_processes_offer_kill_only() {
        let env = env().await;
        env.mock.set_windows(A, true);
        env.start_watching().await;
        let id = env.id(6032);
        assert_eq!(env.menu(&id), [ProcessAction::Kill]);
        let note = |action| env.processes.confirmation(id.clone(), action).unwrap().message;
        assert_eq!(note(ProcessAction::End), note(ProcessAction::Kill));
        assert_eq!(env.signal(&id, ProcessAction::Kill).await, Ok(ProcessSignalled::Sent));
    }

    #[tokio::test(start_paused = true)]
    async fn signals_target_the_selected_process_and_refresh_after_term() {
        for (pid, action, signal) in [(1205, ProcessAction::End, Signal::Term), (640, ProcessAction::Kill, Signal::Kill)] {
            let env = env().await;
            env.start_watching().await;
            if pid == 1205 {
                env.seconds(2).await;
            }
            let target = env.target(pid);
            assert_eq!(env.signal(&env.id(pid), action).await, Ok(ProcessSignalled::Sent), "{pid}");
            assert_eq!(env.mock.signals(A), [(target, signal)], "{pid}");
            if pid == 640 {
                continue;
            }
            assert_eq!(env.signalled(), 1);
            tokio::time::advance(Duration::from_millis(999)).await;
            drain().await;
            assert_eq!(env.listed(), 1);
            assert!(env.pids().contains(&1205));
            tokio::time::advance(Duration::from_millis(1)).await;
            drain().await;
            assert_eq!(env.listed(), 2);
            assert_eq!((env.state().status, env.state().total), (Live, 12));
            assert!(!env.pids().contains(&1205));
            env.seconds(1).await;
            assert_eq!(env.listed(), 2);
            env.seconds(1).await;
            assert_eq!(env.listed(), 3);
            env.seconds(4).await;
            assert_eq!(env.listed(), 3);
            env.seconds(1).await;
            assert_eq!(env.listed(), 4);
            assert_eq!(env.signalled(), 1);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn gone_refreshes_once_even_during_a_listing() {
        for case in ["idle", "listing"] {
            let env = env().await;
            env.start_watching().await;
            let pending = if case == "listing" {
                let gate = env.mock.gate(method::MONITOR_PROCESSES, 2);
                env.seconds(5).await;
                assert_eq!((env.listed(), env.state().status), (2, Live));
                Some(gate)
            } else {
                None
            };
            env.mock.set_signalled(A, MockSignalled::Answer(Signalled::Gone));
            assert_eq!(env.signal(&env.id(640), ProcessAction::End).await, Ok(ProcessSignalled::Gone));
            drain().await;
            if let Some(gate) = pending {
                assert_eq!(env.listed(), 2, "{case}");
                gate.release();
                drain().await;
            }
            assert_eq!((env.listed(), env.state().status), (2, Live), "{case}");
            env.seconds(4).await;
            assert_eq!(env.listed(), 2);
            env.seconds(1).await;
            assert_eq!(env.listed(), 3);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn each_refusal_has_its_sentence() {
        let env = env().await;
        env.start_watching().await;
        let id = env.id(1205);
        let answers = [
            (MockSignalled::Answer(Signalled::Denied), "The host did not allow ending this process", false),
            (MockSignalled::Answer(Signalled::Changed), "This is no longer the process in the list", true),
            (MockSignalled::Answer(Signalled::Foreign), "Processes cannot be ended on this host", false),
            (MockSignalled::Answer(Signalled::Unknown), "It is not known whether the signal was sent", true),
            (MockSignalled::Failed, "Not available", true),
            (MockSignalled::Paused, "Paused: the host's session limit is reached", false),
        ];
        for (n, (answer, sentence, again)) in answers.into_iter().enumerate() {
            env.mock.set_signalled(A, answer);
            let listed = env.listed();
            assert_eq!(env.signal(&id, ProcessAction::End).await, refused(sentence));
            drain().await;
            assert_eq!((env.listed(), env.signalled()), (listed + usize::from(again), n + 1), "{sentence}");
        }
        env.mock.set_signalled(A, MockSignalled::Answer(Signalled::Denied));
        let failures = [
            (
                BackendError::Manager(ManagerError::CommandLimit(CommandLimit::Deadline)),
                "Command timed out",
                true,
            ),
            (BackendError::Manager(ManagerError::Locked), "Rokan locked", false),
        ];
        for (n, (error, sentence, again)) in failures.into_iter().enumerate() {
            env.mock.fail_next(method::MONITOR_SIGNAL, error);
            let listed = env.listed();
            assert_eq!(env.signal(&id, ProcessAction::Kill).await, refused(sentence));
            drain().await;
            assert_eq!((env.listed(), env.signalled()), (listed + usize::from(again), n + 7), "{sentence}");
        }
        assert_eq!(env.menu(&id), BOTH);
    }

    #[tokio::test(start_paused = true)]
    async fn signals_refuse_disappeared_rows_and_previous_watch_ids() {
        let env = env().await;

        env.mock.set_processes(A, vec![MockListing::Listing(table(1)), MockListing::Listing(table(0))]);

        env.mock.set_processes(B, vec![MockListing::Listing(table(0))]);
        env.collecting(&[(A, 1), (B, 1)]).await;
        env.watch(A);
        drain().await;

        let id = env.id(60);
        assert_eq!(env.menu(&id), BOTH);
        env.seconds(5).await;
        assert_eq!((env.state().status, env.pids().contains(&60)), (Live, false));
        assert!(env.menu(&id).is_empty(), "after row disappearance");
        assert_eq!(env.signal(&id, ProcessAction::Kill).await, refused(ROW_GONE));
        assert_eq!(env.signalled(), 0);
        let id = env.id(20);
        assert_eq!(env.menu(&id), BOTH);
        env.watch(B);
        drain().await;
        assert_eq!((env.state().status, env.pids().contains(&20)), (Live, true));
        assert!(env.menu(&id).is_empty(), "after switching hosts");
        assert_eq!(env.signal(&id, ProcessAction::End).await, refused(ROW_GONE));
        env.watch(A);
        drain().await;
        assert_eq!((env.state().status, env.pids().contains(&20)), (Live, true));
        assert!(env.menu(&id).is_empty(), "after returning to the original host");
        assert_eq!(env.signal(&id, ProcessAction::Kill).await, refused(ROW_GONE));
        assert_eq!(env.signalled(), 0);
    }

    #[tokio::test(start_paused = true)]
    async fn a_busy_row_offers_nothing_until_the_answer() {
        let env = env().await;
        env.start_watching().await;
        env.mock.set_signalled(A, MockSignalled::Answer(Signalled::Denied));
        let gate = env.mock.gate(method::MONITOR_SIGNAL, 1);
        let id = env.id(1205);
        let held = env.sending(&id, ProcessAction::End);
        until("the signal reached the gate", || gate.reached()).await;
        assert!(env.menu(&id).is_empty());
        assert_eq!(env.menu(&env.id(640)), BOTH);
        assert_eq!(env.signal(&id, ProcessAction::Kill).await, refused("A signal to this process is on its way"));
        assert_eq!(env.signalled(), 1);
        gate.release();
        assert_eq!(answered(held).await, refused("The host did not allow ending this process"));
        assert_eq!(env.menu(&id), BOTH);
        assert_eq!(env.signalled(), 1);

        env.stopped().await;
        env.push(&[]);
        drain().await;
        env.refuses(&id);
    }

    #[tokio::test(start_paused = true)]
    async fn signals_become_stale_when_watch_or_collector_ends() {
        for case in ["watch", "collector"] {
            let env = env().await;
            env.start_watching().await;
            if case == "watch" {
                env.mock.set_signalled(A, MockSignalled::Answer(Signalled::Gone));
            }
            let gate = env.mock.gate(method::MONITOR_SIGNAL, 1);
            let held = env.sending(&env.id(1205), ProcessAction::End);
            until("the signal reached the gate", || gate.reached()).await;
            if case == "watch" {
                env.processes.unwatch();
                gate.release();
            } else {
                env.push(&[]);
            }
            assert_eq!(answered(held).await, Ok(ProcessSignalled::Stale), "{case}");
            if case == "watch" {
                env.watch(A);
                drain().await;
                assert_eq!(env.listed(), 2);
                assert_eq!(env.menu(&env.id(1205)), BOTH);
                env.seconds(4).await;
                assert_eq!(env.listed(), 2);
            } else {
                until("the signal in flight was dropped", || env.mock.dropped(method::MONITOR_SIGNAL) == 1).await;

                assert!(env.mock.signals(A).is_empty());
                gate.release();
            }
        }
    }

    #[tokio::test(start_paused = true)]
    async fn nothing_is_sent_on_a_lease_already_gone() {
        let env = env().await;
        env.mock.set_processes(A, vec![MockListing::Listing(table(0)), MockListing::Listing(table(1))]);
        env.collecting(&[(A, 1)]).await;
        let Leased::Ready(old) = env.monitor.lease(A) else {
            panic!("no collector");
        };
        env.collecting(&[(A, 2)]).await;
        assert!(!env.monitor.holds(A, old.generation));
        let target = table(0).target(20).unwrap();
        assert!(list(&env.monitor, A, old.generation, &*old.link).await.is_none());
        assert!(send(&env.monitor, A, old.generation, &*old.link, target.clone(), Signal::Term).await.is_none());
        assert_eq!((env.listed(), env.signalled()), (0, 0));

        let Leased::Ready(lease) = env.monitor.lease(A) else {
            panic!("no collector");
        };
        assert_eq!(list(&env.monitor, A, lease.generation, &*lease.link).await.unwrap().unwrap(), table(0));
        send(&env.monitor, A, lease.generation, &*lease.link, target, Signal::Term)
            .await
            .unwrap()
            .unwrap();
        assert_eq!((env.listed(), env.signalled()), (1, 1));
    }

    #[tokio::test(start_paused = true)]
    async fn a_collector_replaced_before_dispatch_sends_nothing() {
        let env = env().await;
        env.start_watching().await;
        let id = env.id(1205);
        env.stopped().await;
        env.collecting(&[(A, 2)]).await;
        assert_eq!((env.state().status, env.rows().len()), (Waiting, 0));
        assert!(env.menu(&id).is_empty());
        assert_eq!(env.signal(&id, ProcessAction::End).await, refused(ROW_GONE));
        assert_eq!(env.signalled(), 0);
    }

    #[tokio::test(start_paused = true)]
    async fn row_ids_expire_on_pid_namespace_or_boot_change() {
        for (case, other) in [
            (
                "namespace",
                Listing {
                    space: Some(4_026_531_837),
                    ..table(1)
                },
            ),
            (
                "boot",
                Listing {
                    boot: "1f8fad5b-d9cb-469f-a165-70867728950e".into(),
                    ..table(1)
                },
            ),
        ] {
            let env = env().await;
            env.mock.set_processes(A, vec![MockListing::Listing(table(0)), MockListing::Listing(other)]);
            env.start_watching().await;
            let id = env.id(20);
            assert_eq!(env.menu(&id), BOTH);
            env.seconds(5).await;
            assert_eq!((env.listed(), env.state().status, env.pids().contains(&20)), (2, Live, true));
            assert_ne!(env.id(20), id);
            assert!(env.menu(&id).is_empty());
            assert_eq!(env.signal(&id, ProcessAction::Kill).await, refused(ROW_GONE));
            assert_eq!(env.signalled(), 0, "{case}");
            assert!(env.cpus().iter().all(String::is_empty), "{:?}", env.cpus());
            assert_eq!(env.menu(&env.id(20)), BOTH);
        }
    }

    type Act = Box<dyn FnOnce(&App) + Send>;

    #[derive(Default)]
    struct Switcher {
        app: OnceLock<Weak<App>>,
        act: Mutex<Option<Act>>,
    }

    impl Listener for Switcher {
        fn changed(&self, model: ModelId) {
            let Some(app) = self.app.get().and_then(Weak::upgrade) else { return };
            if model != ModelId::Processes || app.processes().state().status != Loading {
                return;
            }
            let act = self.act.lock().unwrap().take();
            if let Some(act) = act {
                act(&app);
            }
        }

        fn clipboard(&self, _: String, _: u64, _: String) {}
    }

    async fn from_its_loading_notice(act: Act) -> (Arc<App>, Arc<MockBackend>) {
        let mock = MockBackend::new(MockScenario::FirstRun);
        let switcher = Arc::new(Switcher::default());
        let app = App::with_backend(mock.clone(), switcher.clone(), Handle::current());
        app.start(crate::testing::system("en-US"));
        until("booted", || app.state().boot != BootState::Starting).await;
        let _ = switcher.app.set(Arc::downgrade(&app));
        mock.set_processes(A, vec![MockListing::Listing(table(0)), MockListing::Listing(table(1))]);
        let monitor = app.monitor();
        monitor.sessions(1, watched(&[(A, 1), (B, 1)], 1));
        drain().await;
        tokio::time::advance(Duration::from_secs(1)).await;
        drain().await;
        until("the collectors opened", || {
            [A, B].iter().all(|host| matches!(monitor.lease(*host), Leased::Ready(_)))
        })
        .await;
        *switcher.act.lock().unwrap() = Some(act);
        app.processes().watch(A.to_string());
        drain().await;
        assert!(switcher.act.lock().unwrap().is_none());
        (app, mock)
    }

    fn listed_on(mock: &MockBackend, host: Uuid) -> usize {
        mock.calls()
            .iter()
            .filter(|call| **call == format!("{} {host}", method::MONITOR_PROCESSES))
            .count()
    }

    async fn first_answer_unused(app: &App, mock: &MockBackend) {
        app.processes().watch(A.to_string());
        drain().await;
        assert_eq!(listed_on(mock, A), 1);
        let state = app.processes().state();
        assert_eq!((state.status, state.total), (Live, 4));
    }

    #[tokio::test(start_paused = true)]
    async fn loading_notice_can_invalidate_a_listing() {
        for case in ["replace", "unwatch", "release"] {
            let (app, mock) = from_its_loading_notice(Box::new(move |app| match case {
                "replace" => app.processes().watch(B.to_string()),
                "unwatch" => app.processes().unwatch(),
                _ => app.monitor().sessions(2, watched(&[(B, 1)], 1)),
            }))
            .await;
            assert_eq!(listed_on(&mock, A), 0, "{case}");
            match case {
                "replace" => {
                    assert_eq!(listed_on(&mock, B), 1);
                    assert_eq!(app.processes().state().connection, Some(B.to_string()));
                }
                "unwatch" => {
                    assert_eq!(listed_on(&mock, B), 0);
                    assert_eq!(app.processes().state().status, Idle);
                }
                _ => {
                    assert_eq!(app.processes().state().status, Waiting);
                    app.monitor().sessions(3, watched(&[(A, 2), (B, 1)], 1));
                    tokio::time::advance(Duration::from_secs(1)).await;
                    drain().await;
                    until("the collector reopened", || matches!(app.monitor().lease(A), Leased::Ready(_))).await;
                }
            }
            first_answer_unused(&app, &mock).await;
        }
    }

    #[tokio::test(start_paused = true)]
    async fn an_unreadable_reply_after_a_good_listing_leaves_the_rows_stale() {
        let env = env().await;
        env.mock.set_processes(
            A,
            vec![MockListing::Listing(table(0)), MockListing::Unsupported, MockListing::Listing(table(1))],
        );
        env.start_watching().await;
        let id = env.id(20);
        assert_eq!(env.menu(&id), BOTH);
        env.seconds(5).await;
        assert_eq!((env.listed(), env.said()), (2, (Stale, "Not available".to_owned())));
        assert_eq!((env.state().total, env.id(20)), (4, id.clone()));
        assert!(env.menu(&id).is_empty());
        env.seconds(5).await;
        assert_eq!((env.listed(), env.state().status, env.state().total), (3, Live, 5));
        assert_eq!(env.menu(&id), BOTH);
    }
}
