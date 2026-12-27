//! What hosts and domains cost and when they expire.
//!
//! The records come from the vault once it is open, so the number that needs action is known before the page is opened.
//! Everything else on the page follows from them and from `Context`: the day, the hosts, the settings and the language.
//! `update` compares it with the last one, so whoever learns of a change only calls `refresh`, and nothing is announced
//! when nothing changed. It holds the lock of the costs while it takes those of the hosts and the settings; neither
//! calls back under its own.
//!
//! `turn` keeps reads and writes of the vault in order until their result is in place, and with them those of the file
//! of `local`, which `store` writes when it changed. A result that arrives after a lock is dropped, and `forget` leaves
//! nothing in memory but `local`. A read that fails keeps the records of the one before.
//!
//! Changes of the page itself, such as the scope or the selection, are not saved; the order of the table is.
//!
//! What is typed in the form is announced like everything else but leaves the version alone. A window whose snapshot has
//! the current one need not read the page again.

mod due;
mod form;
mod local;
pub mod lookup;
mod money;
mod remind;
mod settings;
mod view;

pub use form::{CostCycle, CostDueSource, CostField, CostForm, CostFormChange, CostFormKind, CostFormStart, CostHostChoice, CostProblem, CostResult, CostUnit};
use local::Local;
#[cfg(any(test, feature = "mock"))]
pub(crate) use local::{FaultKind, Looked};
pub(crate) use money::Currency;
use money::Rates;
pub(crate) use remind::NOTICE;
pub use settings::{CostCurrency, CurrencyChoice};
pub(crate) use settings::{CostPrefs, currency_choices, offered_reminder};
pub use view::{
    CostAction, CostBanner, CostDeletion, CostDetail, CostEmpty, CostFact, CostGroup, CostHost, CostKind, CostNote, CostRow, CostScope, CostScopeRow,
    CostSection, CostSum, CostText, CostTone, CostsSnapshot, HostCost, HostCosts,
};

use crate::app::{AppError, Core, ModelId, failed};
use crate::backend::real::write_atomically;
use crate::backend::{BResult, BackendError};
use crate::hosts::{Catalogue, Hosts};
use crate::settings::SortState;
use crate::{i18n, monitor};
use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use rokan_core::costs::Cost;
use rokan_core::zone;
use std::collections::HashSet;
use std::sync::{Arc, Mutex, MutexGuard};
use tokio::sync::{Mutex as AsyncMutex, Notify};
use uuid::Uuid;

const TABLE: &str = "costs";

#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct Costs {
    inner: Arc<Inner>,
}

struct Inner {
    core: Arc<Core>,
    hosts: Arc<Hosts>,
    turn: AsyncMutex<()>,
    wake: Arc<Notify>,
    asking: Arc<Notify>,
    dropped: Notify,
    state: Mutex<State>,
}

struct State {
    version: u64,
    loaded: bool,
    failed: bool,
    costs: Vec<Cost>,
    context: Context,
    local: Local,
    stored: Local,
    rates_failed: Option<i64>,
    asked: Vec<Uuid>,
    asking_for: Option<lookup::Question>,
    serial: u64,
    form: Option<form::Form>,
    notice: Option<remind::Notice>,
    scope: CostScope,
    todo_only: bool,
    filter: String,
    collapsed: HashSet<CostSection>,
    selected: Option<Uuid>,
}

#[derive(PartialEq)]
struct Context {
    lang: &'static str,
    zone: TimeZone,
    today: Date,
    hosts: Catalogue,
    reminder: Option<u16>,
    lookup: bool,
    home: &'static str,
    target: Option<&'static Currency>,
    sort: SortState,
    key: view::SortKey,
}

impl Context {
    fn read(core: &Core, hosts: &Hosts) -> Context {
        let zone = zone::system();
        let (home, target) = core.settings.cost_currencies(&core.locale());
        let (sort, key) = view::SORT.saved(core.settings.table(TABLE).as_ref()).unwrap_or_else(view::default_sort);
        Context {
            lang: i18n::current_tag(),
            today: today(&zone),
            zone,
            hosts: hosts.catalogue(),
            reminder: core.settings.cost_reminder(),
            lookup: core.settings.cost_lookup(),
            home,
            target,
            sort,
            key,
        }
    }

    fn window(&self) -> u16 {
        self.reminder.unwrap_or(settings::DEFAULT_REMINDER)
    }
}

impl State {
    fn blank(context: Context) -> State {
        State {
            version: 0,
            loaded: false,
            failed: false,
            costs: Vec::new(),
            context: Context {
                hosts: Catalogue::default(),
                ..context
            },
            local: Local::default(),
            stored: Local::default(),
            rates_failed: None,
            asked: Vec::new(),
            asking_for: None,
            serial: 0,
            form: None,
            notice: None,
            scope: CostScope::All,
            todo_only: false,
            filter: String::new(),
            collapsed: HashSet::new(),
            selected: None,
        }
    }

    fn clear(&mut self) {
        self.loaded = false;
        self.failed = false;
        self.costs.clear();
        self.context.hosts = Catalogue::default();
        self.asked.clear();
        self.asking_for = None;
        self.form = None;
        self.notice = None;
        self.scope = CostScope::All;
        self.todo_only = false;
        self.filter.clear();
        self.collapsed.clear();
        self.selected = None;
    }

    fn rates(&self) -> Option<&Rates> {
        self.local.rates.as_ref().map(|(_, rates)| rates)
    }

    fn settle(&mut self) {
        let known = |id: &Uuid| self.costs.iter().any(|cost| cost.id == *id);
        self.selected = self.selected.filter(known);
        self.asked.retain(known);
        self.form = self.form.take().filter(|form| form.record().is_none_or(|id| known(&id)));
        if let CostScope::Vendor { name } = &self.scope
            && !self.costs.iter().any(|cost| cost.entry.vendor == *name)
        {
            self.scope = CostScope::All;
        }
    }
}

pub(crate) fn today(zone: &TimeZone) -> Date {
    day_of(now(), zone)
}

fn day_of(at: i64, zone: &TimeZone) -> Date {
    Timestamp::from_second(at).unwrap_or_default().to_zoned_datetime(zone.clone()).date()
}

fn now() -> i64 {
    monitor::now() as i64 / 1000
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Costs {
    pub fn version(&self) -> u64 {
        self.inner.lock().version
    }

    pub fn state(&self) -> CostsSnapshot {
        self.snapshot(i18n::current_tag())
    }

    pub fn show(&self, scope: CostScope) {
        self.inner.set(|state| &mut state.scope, scope);
    }

    pub fn set_todo(&self, on: bool) {
        self.inner.set(|state| &mut state.todo_only, on);
    }

    pub fn set_filter(&self, text: String) {
        self.inner.set(|state| &mut state.filter, text);
    }

    /// Drops the text and the switch, and the scope too when it has nothing to show.
    pub fn clear_filter(&self) {
        self.inner.edit(|state| {
            state.filter.clear();
            state.todo_only = false;
            if view::snapshot(state, i18n::current_tag()).empty.is_some() {
                state.scope = CostScope::All;
            }
            true
        });
    }

    pub fn set_sort(&self, column: String, ascending: bool) {
        let (default, _) = view::default_sort();
        let default = Some((default.column.as_str(), default.ascending));
        if view::SORT.set(&self.inner.core, TABLE, Some(column), ascending, default).is_ok() {
            self.inner.edit(|_| false);
        }
    }

    pub fn toggle(&self, section: CostSection) {
        self.inner.edit(|state| state.collapsed.remove(&section) || state.collapsed.insert(section));
    }

    pub fn select(&self, id: Option<String>) {
        let id = id.and_then(|id| Uuid::parse_str(&id).ok());
        self.inner.set(|state| &mut state.selected, id);
    }

    pub async fn reload(&self) {
        let inner = self.inner.clone();
        let load = async move {
            inner.load().await;
            Ok(())
        };
        let _ = self.inner.core.exec(load).await;
    }

    pub fn look_up(&self, id: String) {
        self.inner.ask(|domain| domain.to_string() == id);
    }

    pub fn look_up_all(&self) {
        self.inner.ask(|_| true);
    }

    pub fn open_form(&self, start: CostFormStart) {
        self.inner.open_form(start);
    }

    pub fn form(&self) -> Option<CostForm> {
        self.form_in(i18n::current_tag())
    }

    pub fn edit_form(&self, change: CostFormChange) {
        self.inner.edit_form(change);
    }

    pub fn save_form(&self) {
        self.inner.save_form();
    }

    pub fn close_form(&self) {
        self.inner.edit(|state| state.form.take_if(|form| !form.saving()).is_some());
    }

    /// None until the costs were read.
    pub fn for_host(&self, connection: String) -> Option<HostCosts> {
        self.host_costs(&connection, i18n::current_tag())
    }

    pub fn deletion(&self, id: String) -> Option<CostDeletion> {
        let read = || view::deletion(&self.inner.lock(), &id, i18n::current_tag());
        self.inner.core.snapshot(read, |deletion| *deletion = None)
    }

    pub async fn delete(&self, id: String) -> Result<(), AppError> {
        let Ok(id) = Uuid::parse_str(&id) else { return Ok(()) };
        let inner = self.inner.clone();
        self.inner.core.exec(async move { inner.delete(id).await.map_err(|e| failed(&e)) }).await
    }
}

impl Costs {
    pub(crate) fn new(core: Arc<Core>, hosts: Arc<Hosts>) -> Costs {
        let state = Mutex::new(State::blank(Context::read(&core, &hosts)));
        Costs {
            inner: Arc::new(Inner {
                core,
                hosts,
                turn: AsyncMutex::new(()),
                wake: Arc::default(),
                asking: Arc::default(),
                dropped: Notify::new(),
                state,
            }),
        }
    }

    pub(crate) fn start(&self) {
        self.inner.start();
    }

    pub(crate) fn snapshot(&self, lang: &str) -> CostsSnapshot {
        self.inner.core.snapshot(
            || view::snapshot(&self.inner.lock(), lang),
            |snapshot| {
                let mut blank = State::blank(Context::read(&self.inner.core, &self.inner.hosts));
                blank.version = snapshot.version;
                *snapshot = view::snapshot(&blank, lang);
            },
        )
    }

    pub(crate) fn form_in(&self, lang: &str) -> Option<CostForm> {
        self.inner.core.snapshot(|| self.inner.lock().form(lang), |form| *form = None)
    }

    pub(crate) fn host_costs(&self, connection: &str, lang: &str) -> Option<HostCosts> {
        let read = || view::host_costs(&self.inner.lock(), connection, lang);
        self.inner.core.snapshot(read, |costs| *costs = None)
    }

    pub(crate) fn refresh(&self) -> Vec<ModelId> {
        let changed = self.inner.update(|_| false);
        if !changed.is_empty() {
            self.inner.wake.notify_one();
        }
        changed
    }

    pub(crate) async fn load(&self) {
        self.inner.load().await;
    }

    pub(crate) async fn unlist(&self, hosts: &[Uuid]) {
        let listed = |cost: &Cost| cost.entry.hosts.iter().any(|host| hosts.contains(host));
        if self.inner.lock().costs.iter().any(listed) {
            self.inner.load().await;
        }
    }

    pub(crate) fn forget(&self) {
        self.inner.edit(|state| {
            state.clear();
            true
        });
    }

    #[cfg(any(test, feature = "mock"))]
    pub(crate) fn seed(&self, rates: &[u8], failed: bool, looked: impl Iterator<Item = (Uuid, Looked)>) {
        let mut state = self.inner.lock();
        state.local.rates = Rates::parse(rates).map(|rates| (now(), rates));
        state.rates_failed = failed.then(now);
        state.local.looked = looked.collect();
    }
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    fn update(&self, edit: impl FnOnce(&mut State) -> bool) -> Vec<ModelId> {
        let mut state = self.lock();
        let asking = state.asking_for.is_some();
        let edited = edit(&mut state);
        let mut context = Context::read(&self.core, &self.hosts);
        if !state.loaded {
            context.hosts = state.context.hosts.clone();
        }
        if !edited && state.context == context {
            return Vec::new();
        }
        state.context = context;
        let wanted = state.context.lookup;
        state.asking_for.take_if(|question| !(wanted || question.by_hand));
        if asking && state.asking_for.is_none() {
            self.dropped.notify_waiters();
        }
        state.withdraw_handled();
        state.version += 1;
        let mut changed = vec![ModelId::Costs];
        if self.hosts.update_costs(view::host_texts(&state)) {
            changed.push(ModelId::Hosts);
        }
        changed
    }

    fn edit(&self, edit: impl FnOnce(&mut State) -> bool) {
        let changed = self.update(edit);
        if !changed.is_empty() {
            self.core.notify_many(&changed);
        }
    }

    fn set<T: PartialEq>(&self, field: impl FnOnce(&mut State) -> &mut T, value: T) {
        self.edit(|state| {
            let field = field(state);
            let changed = *field != value;
            *field = value;
            state.settle();
            changed
        });
    }

    fn land(&self, at: Option<u64>, loaded: BResult<(Vec<Cost>, Option<Local>)>) {
        self.edit(|state| {
            if at.is_none() || self.core.unlocked() != at {
                return false;
            }
            state.failed = loaded.is_err();
            if let Ok((costs, local)) = loaded {
                if let Some(local) = local {
                    (state.local, state.stored) = (local.clone(), local);
                    let restored = self.core.restore_record().map_or(0, |record| record.at as i64);
                    state.local.looked.retain(|_, looked| looked.at >= restored);
                }
                state.local.retain(&costs);
                state.costs = costs;
                state.loaded = true;
                state.settle();
            }
            true
        });
    }

    async fn load(&self) {
        let _turn = self.turn.lock().await;
        let at = self.core.unlocked();
        let loaded = self.read().await;
        self.land(at, loaded);
        self.store().await;
        self.wake.notify_one();
    }

    async fn read(&self) -> BResult<(Vec<Cost>, Option<Local>)> {
        let backend = &self.core.backend;
        let costs = backend.costs().await?;
        let Some(dir) = backend.cloud_dir() else { return Ok((costs, None)) };
        let vault = backend.cloud_vault().await?;
        if self.lock().local.vault == vault {
            return Ok((costs, None));
        }
        let read = self.core.runtime.spawn_blocking(move || Local::read(&dir.join(local::FILE), vault));
        Ok((costs, read.await.ok()))
    }

    async fn store(&self) {
        let Some(dir) = self.core.backend.cloud_dir() else { return };
        let local = {
            let state = self.lock();
            if state.local == state.stored {
                return;
            }
            state.local.clone()
        };
        let (working, stored) = (self.core.busy.start(), local.clone());
        let write = self.core.runtime.spawn_blocking(move || {
            let _working = working;
            let bytes = serde_json::to_vec(&local).map_err(|_| BackendError::Unavailable)?;
            write_atomically(&dir.join(local::FILE), &bytes)
        });
        if matches!(write.await, Ok(Ok(()))) {
            self.lock().stored = stored;
        }
    }

    async fn delete(&self, id: Uuid) -> BResult<()> {
        let _turn = self.turn.lock().await;
        self.core.backend.delete_cost(id).await?;
        self.edit(|state| {
            state.costs.retain(|cost| cost.id != id);
            state.local.retain(&state.costs);
            state.settle();
            true
        });
        self.store().await;
        Ok(())
    }
}

#[cfg(test)]
mod lookup_tests;
#[cfg(test)]
mod tests;
