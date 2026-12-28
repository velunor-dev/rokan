//! Resource sampling, history and alerts. `Sessions` and `Background` number snapshots independently.
//! Reject stale pushes within each source. A background connection takes precedence and can inherit a
//! terminal's collector on the same line. Losing it requires a fresh row. The nil UUID is local and
//! has no SSH line, overview entry or alerts.
//!
//! Hold state before settings when applying limits so samples cannot see a partial change.
//! Cancel collector tasks under the state lock, but drop `Gone` outside it to release links and
//! wake borrowers. Enable the release waiter before checking `holds`. Only the original collector
//! generation may accept a result, even if a connection leaves and returns on the same line.
//! Serialize sample, capacity and system reads on exec links because each opens a channel.
//! Bound the panel's initial wait even for a queued disk query. A timeout must not cancel
//! the overview's request. Preserve a complete panel only across a same-line agent change.
//! Bench space follows the same retained mounts as the panel until the first replacement readings.
//! Refresh the uninstall account count and, on Linux, the site, certificate and plugin inventory on the same line.
//! An older agent can lack them. Recheck the watched line, token and
//! optional collector generation before presenting the confirmation, and again when it is answered.
//!
//! Check transport trust at capacity queries. See `agent.rs` for changes and untrusted history.
//! Use only collector timestamps for alert intervals. Imported points only affect chart order.
//! Clear evicted histories in place to invalidate cursors.
//! Advance small clock regressions by one millisecond past the last sample, clearing history
//! on larger jumps. Reset rate baselines on collector changes. Gaps interrupt runs without proving
//! recovery. A new alert takes a model-wide serial that stays fixed until the alert ends.
//! Losing capacity can keep a disk alert only until its original deadline. Ending the alert
//! does not prove recovery for the activity log. Every affected mount needs a valid reading
//! within the limit, matched by raw path before display sanitization. Tracking overflows
//! after 32 distinct outstanding paths, so those readings alone cannot establish recovery.
//! The alerts of the latency monitor are judged there and join the others in `raised`, `has_alerts` and `alerting`.
//! A lost line no longer tells what a host runs, so what it ran when last seen counts too (`windows`). A Mac and
//! Windows are known by their agent, also on a host that is not monitored.
//!
//! shortcut: terminal-only collectors notice a removed host key on the next unlocked capacity query
//! (normally within a minute), wire those collectors to the host key actions if that delay matters.
//! shortcut: every line fetches the agent's whole day (about 1 MB), ask only for the points after
//! the last seen epoch and time once reconnects over slow links make it noticeable.

//! The sample and capacity request run independently. Freshness uses the scheduler tick, while
//! failures keep wall time for display. Missing counters on the first delta are not read errors.
//! Give an in-flight read one period plus two ticks of UI grace. This is separate from the
//! transport deadline and the first-read timeout. Allow at least two actual sample intervals.
//! Skip missed deadlines, but start a due read immediately after a healthy overrun. Never
//! overlap samples or replay a backlog after a stall. On serial links, give queued reads
//! a turn before starting another overdue sample. Keep normal latency out of the spinner.
//! Never expose Debug output from backend errors: it can contain connection or key material.
//!
//! shortcut: `App::mock_tick` (mock builds only) shortens the tick loop for hosted tests, read when the loop
//! starts; every build reads the length the same way, falling back to `TICK`; stale seconds, the two-interval
//! allowance and the gap limit still count one second per tick, so a shortened tick reads every sample as on
//! time; scale them too if a test needs staleness at that speed.

mod agent;
mod history;
mod info;
mod panels;
mod presentation;
pub use panels::*;
pub use presentation::*;

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn monitor_live_seconds() -> u32 {
    history::LIVE as u32
}

pub(crate) use agent::openssh_key;
pub use agent::{AgentRefusal, MonitorAgent, MonitorAgentState};
pub use history::{MonitorPoint, MonitorTier, monitor_bucket_width};
pub use info::{HostGpu, InfoGroup, InfoLine};

use crate::activity::Event;
use crate::app::{AppError, Core, ModelId, app_error};
use crate::backend::{MonitorError, MonitorLink};
use crate::containers::HostContainer;
use crate::format;
use crate::hosts::Hosts;
use crate::i18n::{self, Arg, Text};
use crate::prompts::{plain, sanitize};
use crate::settings::{self, Limits, Written};
use agent::{Agent, Change};
use history::History;
pub(crate) use history::Values;
use info::info_lines;
use rokan_core::collect::{Filesystem, Gpu, Reading, Sample, System};
use rokan_core::ssh::{Line, OpensshRemoval, OpensshSource};
use std::collections::{BTreeMap, HashMap, HashSet, btree_map};
use std::future::Future;
use std::mem;
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Duration;
use tokio::sync::Notify;
use tokio::task::AbortHandle;
use tokio::time::{MissedTickBehavior, interval, timeout};
use uuid::Uuid;

pub(crate) const LOCAL: Uuid = Uuid::nil();
pub(crate) const TICK: Duration = Duration::from_secs(1);
const FIRST_READ_TICKS: u64 = 20;
const READ_GRACE: u64 = 2;
const SLOW_EVERY: u64 = 5;
const DISKS_EVERY: u64 = 60;
const RETRY_AFTER: u64 = 5;
const SYSTEM_RETRY: u64 = 30;
const KEPT_DISK_ALERT: u64 = 3 * DISKS_EVERY;
const IDLE_HISTORIES: usize = 64;
const STEP_BACK_MS: u64 = 2000;
const NAME_CHARS: usize = 64;
const PATH_CHARS: usize = 256;
const SUSTAIN_MS: u64 = 60_000;
const ALERT_CHARS: usize = 200;
const ALERT_PATH_CHARS: usize = 160;
#[cfg(feature = "mock")]
const SEED: u64 = u64::MAX;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum MonitorStatus {
    Starting,
    Live,
    Slow,
    Paused,
    Unsupported,
    NeedsAgent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum MonitorLevel {
    Normal,
    High,
    Alert,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct HostUsage {
    pub connection: String,
    pub status: MonitorStatus,
    pub cpu: Option<u16>,
    pub memory: Option<u16>,
    pub disk: Option<u16>,
    #[cfg_attr(feature="uniffi",uniffi(default = None))]
    pub sidebar_tone: Option<crate::hosts::SidebarTone>,
    #[cfg_attr(feature = "uniffi", uniffi(default = ""))]
    pub sidebar_text: String,
    pub cpu_level: MonitorLevel,
    pub memory_level: MonitorLevel,
    pub disk_level: MonitorLevel,
    pub cpu_reading_level: MonitorLevel,
    pub memory_reading_level: MonitorLevel,
    pub disk_reading_level: MonitorLevel,
    pub cpu_text: String,
    pub memory_text: String,
    pub disk_text: String,
    pub load_text: String,
    pub network_text: String,
    pub uptime_text: String,
    pub latency: Option<u32>,
    pub latency_text: String,
    #[cfg_attr(feature = "uniffi", uniffi(default = false))]
    pub latency_high: bool,
    #[cfg_attr(feature = "uniffi", uniffi(default = ""))]
    pub os_hint: String,
    pub os_text: String,
    pub os_short_text: String,
    pub distro_id: String,
    /// The system whose logo takes the place of the name in the column of the systems, with `os_version` beside it.
    #[cfg_attr(feature = "uniffi", uniffi(default = None))]
    pub os_logo: Option<String>,
    #[cfg_attr(feature = "uniffi", uniffi(default = ""))]
    pub os_version: String,
    pub kernel_text: String,
    #[cfg_attr(feature = "uniffi", uniffi(default = false))]
    pub stale: bool,
    #[cfg_attr(feature = "uniffi", uniffi(default = ""))]
    pub failure: String,
    pub note: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum MonitorMetric {
    Cpu,
    Memory,
    Disk,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct MonitorRate {
    pub name: String,
    pub first: u64,
    pub second: u64,
    pub first_text: String,
    pub second_text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct MonitorFilesystem {
    pub display_name: String,
    pub path: String,
    pub total: u64,
    pub used: u64,
    pub available: u64,
    pub permille: Option<u16>,
    pub used_text: String,
    pub available_text: String,
    pub percent_text: String,
    pub share_text: String,
    pub level: MonitorLevel,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct MonitorCore {
    pub id: u32,
    pub permille: u16,
    pub percent_text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct MonitorText {
    pub status: String,
    pub cpu: String,
    pub load: String,
    pub memory: String,
    pub swap: String,
    pub uptime: String,
    pub rx: String,
    pub tx: String,
    pub read: String,
    pub written: String,
}

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct MonitorAxis {
    pub top: f64,
    pub top_text: String,
    pub half_text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct MonitorItem {
    pub id: String,
    pub updating: bool,
    pub stale_seconds: u64,
    pub failed_at: Option<u64>,
    pub reason: String,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct HostMonitor {
    #[cfg_attr(feature = "uniffi", uniffi(default = false))]
    pub benching: bool,
    #[cfg_attr(feature = "uniffi", uniffi(default = ""))]
    pub gpu_meta: String,
    pub gpus: Vec<HostGpu>,
    pub containers: Vec<HostContainer>,
    pub usage: HostUsage,
    pub seq: u64,
    pub at: u64,
    pub cores: Vec<MonitorCore>,
    pub memory_total: Option<u64>,
    pub memory_used: Option<u64>,
    pub swap_total: Option<u64>,
    pub swap_used: Option<u64>,
    pub load: Vec<u32>,
    pub uptime: Option<u64>,
    pub swap: Option<u16>,
    pub swap_level: MonitorLevel,
    pub rx: Option<u64>,
    pub tx: Option<u64>,
    pub read: Option<u64>,
    pub written: Option<u64>,
    pub interfaces: Vec<MonitorRate>,
    pub virtual_interfaces: Vec<MonitorRate>,
    pub disks: Vec<MonitorRate>,
    pub filesystems: Vec<MonitorFilesystem>,
    pub text: MonitorText,
    pub agent: Option<MonitorAgent>,
    pub items: Vec<MonitorItem>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct MonitorAlert {
    pub id: String,
    pub serial: u64,
    pub connection: String,
    pub title: String,
    pub body: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct MonitorDelta {
    pub points: Vec<MonitorPoint>,
    pub cursor: u64,
    pub reset: bool,
}

#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct Monitor {
    inner: Arc<Inner>,
}

struct Inner {
    core: Arc<Core>,
    hosts: Arc<Hosts>,
    prompts: Arc<crate::prompts::Prompts>,
    state: Mutex<State>,
}

#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Watched {
    pub token: u64,
    pub line: Line,
}

#[derive(Default)]
struct Versions {
    generation: u64,
    agent: u64,
    space: u64,
    attempts: HashMap<Uuid, u64>,
    openssh: HashMap<Uuid, Option<OpensshRemoval>>,
}

type Raised = (String, u64, Uuid, Text);

#[derive(Default)]
struct State {
    latency: Vec<Raised>,
    benching: HashMap<Uuid, Line>,
    firewall_pending: HashMap<Uuid, (crate::manage::PendingChange, Option<tokio::time::Instant>)>,
    panels: [panels::Panel; 2],
    overview: panels::MonitorFeed,
    versions: Versions,
    local_session: bool,
    watch_local: bool,
    wanted: HashMap<Uuid, Watched>,
    seq: u64,
    pinned: HashMap<Uuid, Watched>,
    pinned_seq: u64,
    rows: BTreeMap<Uuid, Row>,
    histories: HashMap<Uuid, History>,
    tick: u64,
    serials: u64,
    agents: HashMap<Uuid, agent::Operation>,
    unmonitored: HashMap<Uuid, (Watched, Agent)>,
    failed_upgrades: HashMap<(Uuid, Line), Text>,
    confirmed: HashMap<Uuid, (Watched, Option<u64>)>,
    dirty: bool,
    closed: bool,
    ticker: Option<AbortHandle>,
    tick_length: Option<Duration>,
}

pub(crate) enum Leased {
    Probing,
    Off,
    Absent,
    Starting,
    Paused,
    Unsupported,
    NeedsAgent,
    Ready(Lease),
}

pub(crate) struct Lease {
    pub link: Arc<dyn MonitorLink>,
    pub generation: u64,
    pub released: Arc<Notify>,
}

struct Failure {
    at: u64,
    reason: Text,
    detail: String,
}

impl Failure {
    fn changed(&self, previous: Option<&Self>) -> bool {
        previous.is_none_or(|old| old.reason != self.reason || old.detail != self.detail)
    }

    fn from(error: &MonitorError) -> Self {
        use crate::backend::BackendError;
        use rokan_core::ssh::ChannelError;
        use rokan_core::ssh::{FileError, ManagerError, SftpError};
        let (reason, detail) = match error {
            MonitorError::Failed(e) => {
                let detail = match e {
                    BackendError::File(FileError::Remote(SftpError::Failure(message) | SftpError::Protocol(message)))
                    | BackendError::Manager(ManagerError::Channel(ChannelError::Rejected(message) | ChannelError::Refused(message))) => plain(message, 512),
                    BackendError::File(FileError::Remote(error)) => format!("{error:?}"),
                    BackendError::Manager(ManagerError::Channel(error)) => format!("{error:?}"),
                    BackendError::Unavailable => "Unavailable".into(),
                    _ => String::new(),
                };
                (crate::errors::error_text(e), detail)
            }
            MonitorError::Unsupported => (Text::new("monitor-status-unsupported"), "Unsupported".into()),
            MonitorError::Paused => (Text::new("monitor-status-paused"), "Paused".into()),
        };
        Self { at: now(), reason, detail }
    }

    fn missing(source: &str) -> Self {
        Self {
            at: now(),
            reason: Text::new("monitor-no-reading"),
            detail: source.into(),
        }
    }
}

#[derive(Default)]
struct Request {
    two_intervals: u64,
    started: Option<u64>,
    last: Option<u64>,
    failure: Option<Failure>,
}

impl Request {
    fn pending(&self) -> bool {
        self.last.is_none() && self.failure.is_none()
    }

    fn finish(&mut self, tick: u64, failure: Option<Failure>) {
        self.started = None;
        if failure.is_none() {
            self.last = Some(tick);
        }
        self.failure = failure;
    }

    fn tick(&mut self, tick: u64, period: u64) -> bool {
        let Some(start) = self.started else { return false };
        if self.pending() && tick == start + FIRST_READ_TICKS {
            self.failure = Some(Failure {
                at: now(),
                reason: Text::new("monitor-read-timeout"),
                detail: String::new(),
            });
            return true;
        }
        tick == self.updating_at(start) || self.stale_seconds(tick, period) > 0
    }

    fn updating_at(&self, start: u64) -> u64 {
        (start + 1).max(self.last.unwrap_or_default() + self.two_intervals)
    }

    fn overdue(&self, tick: u64, period: u64) -> bool {
        self.started.is_some_and(|start| tick > start + period + READ_GRACE)
    }

    fn stale_seconds(&self, tick: u64, period: u64) -> u64 {
        let age = self.last.map_or(0, |last| tick.saturating_sub(last));
        if self.overdue(tick, period) && age >= (2 * period).max(self.two_intervals) {
            age * TICK.as_secs()
        } else {
            0
        }
    }

    fn item(&self, id: &str, tick: u64, period: u64, lang: &str) -> MonitorItem {
        let updating = self.started.is_some_and(|start| tick >= self.updating_at(start));
        let stale_seconds = self.stale_seconds(tick, period);
        MonitorItem {
            id: id.into(),
            updating,
            stale_seconds,
            failed_at: self.failure.as_ref().map(|f| f.at),
            reason: self.failure.as_ref().map_or_else(String::new, |f| f.reason.render(lang)),
            detail: self.failure.as_ref().map_or_else(String::new, |f| f.detail.clone()),
        }
    }
}

struct Row {
    usage_dirty: bool,
    retained: Option<Box<HostMonitor>>,
    containers: Vec<rokan_core::collect::docker::Container>,
    docker_at: u64,
    docker: Option<AbortHandle>,
    pinned: bool,
    token: u64,
    line: Line,
    generation: u64,
    status: MonitorStatus,
    link: Option<Arc<dyn MonitorLink>>,
    released: Arc<Notify>,
    previous: Option<(u64, Reading)>,
    current: Current,
    filesystems: Vec<Filesystem>,
    full_mounts: HashSet<String>,
    mounts_overflowed: bool,
    cpu: Level,
    memory: Level,
    disk: Level,
    retry: u64,
    sample: Request,
    capacity: Request,
    sample_at: u64,
    disks_at: u64,
    opening: Option<AbortHandle>,
    sampling: Option<AbortHandle>,
    querying: Option<AbortHandle>,
    recalling: Option<AbortHandle>,
    pinging: Option<AbortHandle>,
    naming: Option<AbortHandle>,
    info_task: Option<AbortHandle>,
    info_checked: Option<u64>,
    agent: Agent,
    latency: Option<u32>,
    system: Option<System>,
    system_at: u64,
}

#[derive(Default)]
struct Current {
    values: Values,
    cores: Vec<MonitorCore>,
    memory: Option<(u64, u64)>,
    swap: Option<(u64, u64)>,
    load: Vec<u32>,
    uptime: Option<u64>,
    interfaces: Vec<MonitorRate>,
    disks: Vec<MonitorRate>,
}

#[derive(Default)]
struct Level {
    above: Option<u64>,
    below: Option<u64>,
    alert: Option<u64>,
    kept: Option<u64>,
}

struct Summary {
    usage: HostUsage,
    load: Option<u32>,
    rx: Option<u64>,
    tx: Option<u64>,
    uptime: Option<u64>,
}

#[derive(Default)]
struct Gone {
    links: Vec<Arc<dyn MonitorLink>>,
    released: Vec<Arc<Notify>>,
}

impl Drop for Gone {
    fn drop(&mut self) {
        for released in &self.released {
            released.notify_waiters();
        }
    }
}

type Capacity = Option<Result<Option<Vec<Filesystem>>, MonitorError>>;

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Monitor {
    pub fn local_id(&self) -> String {
        LOCAL.to_string()
    }

    pub fn watch_local_visible(&self, visible: bool) {
        {
            let mut state = self.inner.lock();
            if state.watch_local == visible {
                return;
            }
            state.watch_local = visible;
        }
        if self.inner.apply(None) {
            self.inner.core.notify_only(ModelId::Monitor);
        }
    }

    pub fn info(&self, connection: String) -> Vec<InfoLine> {
        let Ok(id) = Uuid::parse_str(&connection) else { return Vec::new() };
        let core = &self.inner.core;
        core.snapshot(
            || {
                let info = core.while_unlocked(|| core.host_info.lock().unwrap().as_ref()?.get(&id).cloned()).flatten();
                info.map_or_else(Vec::new, |(info, _)| {
                    let arm = if id == LOCAL && info.arch == "arm64" {
                        core.backend.local_arm_cpu()
                    } else {
                        None
                    };
                    info_lines(&info, arm, &i18n::current())
                })
            },
            Vec::clear,
        )
    }

    pub fn info_at(&self, connection: String) -> Option<i64> {
        let id = Uuid::parse_str(&connection).ok()?;
        let core = &self.inner.core;
        core.while_unlocked(|| core.host_info.lock().unwrap().as_ref()?.get(&id).map(|(_, at)| *at))?
    }

    pub async fn refresh_info(&self, connection: String) -> Result<(), AppError> {
        self.inner.core.admit_unlocked()?;
        let id = Uuid::parse_str(&connection).map_err(|_| info::unavailable())?;
        let Leased::Ready(lease) = self.lease(id) else {
            return Err(info::unavailable());
        };
        let unlocked = self.inner.core.unlocked().ok_or_else(crate::app::locked)?;
        self.inner.fetch_info(id, lease.generation, unlocked, lease.link).await
    }

    pub fn agent(&self, connection: String) -> Option<MonitorAgent> {
        let id = Uuid::parse_str(&connection).ok()?;
        let agent = self.inner.lock().agent(id).cloned();
        self.agent_text(id, agent, &i18n::current())
    }

    pub fn retry_for(&self, slot: MonitorSlot, item: String, connection: String) {
        let Ok(id) = Uuid::parse_str(&connection) else { return };
        let mut guard = self.inner.lock();
        let state = &mut *guard;
        if state.closed {
            return;
        }
        if item == "agent" {
            if state
                .agent(id)
                .is_some_and(|agent| agent.management() == crate::manage::ManageStatus::ProbeFailed)
                && let Some(line) = state.watched(id).map(|watched| watched.line)
            {
                state.versions.agent += 1;
                drop(guard);
                self.inner.look_again(id, line);
                self.inner.core.notify_only(ModelId::Monitor);
                self.inner.core.notify(ModelId::Manage);
            }
            return;
        }
        if state.panels[slot as usize].target() != Some(id) || !self.inner.core.settings.monitor_enabled() {
            return;
        }
        let Some(row) = state.rows.get_mut(&id) else { return };
        match item.as_str() {
            "disk" if row.querying.is_none() => row.disks_at = state.tick,
            "host" if row.link.is_none() && row.opening.is_none() => {
                row.set_status(MonitorStatus::Starting, &mut state.versions);
                row.retry = state.tick;
            }
            "cpu" | "memory" | "network" | "io" if row.sampling.is_none() => row.sample_at = state.tick,
            _ => return,
        }
        row.usage_dirty = true;
        self.inner.start(id, row, state.tick);
        state.dirty = true;
    }

    pub fn axis(&self, peak: u64) -> MonitorAxis {
        axis(peak)
    }

    pub async fn set_enabled(&self, enabled: bool) -> Result<(), AppError> {
        let (changed, written) = self.inner.core.settings.set_monitor_enabled(enabled)?;
        if changed {
            self.reconcile();
            self.inner.core.notify(ModelId::Monitor);
        }
        settings::wait(written).await
    }

    pub async fn install_agent(&self, connection: String) -> Result<(), AppError> {
        self.inner.change(&connection, Change::Install, None)
    }

    pub async fn uninstall_agent(&self, connection: String, remove_openssh: bool) -> Result<(), AppError> {
        self.inner.change(&connection, Change::Uninstall { openssh: remove_openssh }, None)
    }

    pub async fn uninstall_confirmation(&self, connection: String) -> Option<UninstallPrompt> {
        let id = Uuid::parse_str(&connection).ok()?;
        let target = self.inner.lock().uninstall_target(id)?;
        let line = target.0.line;
        let backend = self.inner.core.backend.clone();
        let (others, retained, openssh) = self
            .inner
            .core
            .spawn(async move {
                use rokan_core::collect::{manage::ManageRequest, sites::SiteOverview};
                let fresh = backend.agent_probe(id, line).await.ok()??;
                let mut retained = None;
                let openssh = backend.line_windows(id, line) && backend.openssh_source(id, line).await == Some(OpensshSource::Rokan);
                if fresh.target.system == rokan_core::ssh::AgentSystem::Linux {
                    let count = async |request| backend.manage(id, line, request, None).await.ok();
                    let sites = count(ManageRequest::SiteList)
                        .await
                        .and_then(|bytes| crate::manage::decode::<SiteOverview>(&bytes).ok())
                        .filter(|(_, truncated)| !truncated)
                        .map(|(view, _)| view.sites.iter().filter(|site| site.name.is_some()).count());
                    let certs = count(ManageRequest::CertList)
                        .await
                        .and_then(|bytes| crate::manage::decode::<rokan_core::collect::manage::CertList>(&bytes).ok())
                        .filter(|(_, truncated)| !truncated)
                        .map(|(view, _)| view.certs.iter().filter(|cert| cert.rokan.is_some()).count());
                    let plugins = count(ManageRequest::PluginList)
                        .await
                        .and_then(|bytes| crate::manage::decode::<Vec<rokan_core::collect::plugins::InstalledPlugin>>(&bytes).ok())
                        .filter(|(_, truncated)| !truncated)
                        .map(|(list, _)| list);
                    retained = Some((sites, certs, plugins, crate::tunnels::kept(&*backend, id, line).await));
                }
                Some((fresh.others, retained, openssh))
            })
            .await
            .ok()??;
        {
            let mut state = self.inner.lock();
            if state.uninstall_target(id)? != target {
                return None;
            }
            state.confirmed.insert(id, target);
            let count = &mut state.agent_mut(id)?.info.as_mut()?.others;
            if *count != others {
                *count = others;
                state.versions.agent += 1;
                drop(state);
                self.inner.core.notify_only(ModelId::Monitor);
            }
        }
        let lang = i18n::current();
        let (mut stops, mut keeps) = (Vec::new(), Vec::new());
        let body = if self.windows(id) {
            "win-agent-uninstall-body"
        } else {
            "agent-uninstall-body"
        };
        let mut message = Text::new(body).arg("host", Arg::Str(self.inner.hosts.name(id))).render(&lang);
        if let Some((sites, certs, ..)) = retained
            && (sites.unwrap_or_default() > 0 || certs.unwrap_or_default() > 0)
        {
            let note = match (sites, certs) {
                (Some(sites), Some(certs)) => Text::new("agent-uninstall-sites")
                    .arg("sites", Arg::Str(sites.to_string()))
                    .arg("certs", Arg::Str(certs.to_string())),
                _ => Text::new("agent-uninstall-retained"),
            };
            message.push('\n');
            message.push_str(&note.render(&lang));
        }
        if let Some((_, _, plugins, tunnels)) = retained {
            use crate::i18n::list;
            use crate::plugins::{list::stored, text::line};
            let note = match plugins {
                Some(listing) if listing.is_empty() => None,
                Some(listing) => {
                    let names: Vec<_> = listing
                        .iter()
                        .map(|p| {
                            p.current
                                .as_ref()
                                .or(p.target.as_ref())
                                .and_then(stored)
                                .map_or_else(|| line(&p.id), |m| crate::plugins::text::name(&m, &lang))
                        })
                        .collect();
                    Some(Text::new("agent-uninstall-plugins").arg("names", Arg::Str(list(&names, &lang))))
                }
                None => Some(Text::new("agent-uninstall-plugins-unknown")),
            };
            let unknown = tunnels.is_err().then(|| Text::new("agent-uninstall-forwards-unknown"));
            for note in [note, unknown].into_iter().flatten() {
                message.push('\n');
                message.push_str(&note.render(&lang));
            }
            if let Ok(Some(tunnels)) = tunnels {
                (stops, keeps) = crate::tunnels::forwards_without_agent(&tunnels, &self.inner.hosts, &lang);
                let ports = crate::tunnels::opened(&tunnels);
                if !ports.is_empty() {
                    message.push('\n');
                    message.push_str(&Text::new("agent-uninstall-ports").arg("ports", Arg::Str(list(&ports, &lang))).render(&lang));
                }
            }
        }
        Some(UninstallPrompt {
            keeps_title: (!keeps.is_empty()).then(|| Text::new("agent-uninstall-keeps").render(&lang)),
            keeps,
            stops_title: (!stops.is_empty()).then(|| Text::new("agent-uninstall-forwards").render(&lang)),
            stops,
            warning: (others > 0).then(|| Text::new("agent-uninstall-others").arg("count", Arg::Num(others.into())).render(&lang)),
            title: Text::new("agent-uninstall-title").render(&lang),
            message,
            action: Text::new("monitor-agent-uninstall-action").render(&lang),
            openssh: openssh.then(|| OpensshOption {
                label: Text::new("win-openssh-remove").render(&lang),
                note: Text::new("win-openssh-remove-note").render(&lang),
            }),
        })
    }

    pub async fn set_limit(&self, metric: MonitorMetric, percent: u32) -> Result<(), AppError> {
        self.change_limits(|limits| {
            *match metric {
                MonitorMetric::Cpu => &mut limits.cpu,
                MonitorMetric::Memory => &mut limits.memory,
                MonitorMetric::Disk => &mut limits.disk,
            } = percent;
        })
        .await
    }
}

impl Monitor {
    pub(crate) fn new(core: Arc<Core>, hosts: Arc<Hosts>, prompts: Arc<crate::prompts::Prompts>) -> Monitor {
        Monitor {
            inner: Arc::new(Inner {
                core,
                hosts,
                prompts,
                state: Mutex::default(),
            }),
        }
    }

    fn agent_text(&self, id: Uuid, agent: Option<Agent>, lang: &str) -> Option<MonitorAgent> {
        let agent = agent.and_then(|agent| agent.written(lang));
        let openssh = self.inner.lock().versions.openssh.get(&id).copied();
        match openssh {
            Some(stage) => Some(agent::with_openssh(agent, stage, self.inner.hosts.name(id), lang)),
            None => agent,
        }
    }

    fn written(&self, host: HostMonitor, limit: u32, agent: Agent, lang: &str) -> HostMonitor {
        let mut host = host.written(limit, lang);
        host.agent = Uuid::parse_str(&host.usage.connection)
            .ok()
            .and_then(|id| self.agent_text(id, Some(agent), lang));
        if self.inner.core.unlocked().is_none() {
            host.containers.clear();
        }
        host
    }

    pub(crate) fn container_rows(&self) -> HashMap<Uuid, Vec<rokan_core::collect::docker::Container>> {
        self.inner
            .lock()
            .rows
            .iter()
            .filter(|(host, _)| **host != LOCAL)
            .map(|(&host, row)| (host, row.containers.clone()))
            .collect()
    }

    pub(crate) fn reconcile(&self) -> bool {
        self.inner.apply(None)
    }

    pub(crate) fn current_alerts(&self) -> Vec<MonitorAlert> {
        let raised = self.inner.lock().raised(self.inner.core.settings.monitor_limits());
        self.alerts(raised, i18n::current_tag())
    }

    pub(crate) fn has_alerts(&self) -> bool {
        let state = self.inner.lock();
        !state.latency.is_empty() || state.rows.values().any(Row::alerting)
    }

    pub(crate) fn raise_latency(&self, raised: Vec<Raised>) {
        let alerting = {
            let mut state = self.inner.lock();
            if state.latency == raised {
                return;
            }
            state.latency = raised;
            state.alerting()
        };
        if self.inner.hosts.update_alerting(alerting) {
            self.inner.core.notify(ModelId::Hosts);
        }
        self.inner.core.notify(ModelId::Monitor);
    }

    pub(crate) fn search_readings(&self) -> (HashMap<String, u32>, HashMap<String, String>) {
        let mut latency = HashMap::new();
        let mut warnings = HashMap::new();
        for (id, row) in &self.inner.lock().rows {
            if let Some(ms) = row.latency {
                latency.insert(id.to_string(), ms);
            }
            let values = &row.current.values;
            let disk = row.disk.alert.and_then(|_| row.filesystems.iter().filter_map(disk_permille).max());
            let warning = disk
                .map(|value| ("ui-search-disk", value))
                .or_else(|| Some(("ui-search-memory", row.memory.alert.and(values.memory)?)))
                .or_else(|| Some(("ui-sidebar-cpu", row.cpu.alert.and(values.cpu)?)));
            if let Some((key, value)) = warning {
                warnings.insert(id.to_string(), i18n::tf(key, &[("percent", Arg::Str(format::percent(value)))]));
            }
        }
        (latency, warnings)
    }

    fn alerts(&self, raised: Vec<Raised>, lang: &str) -> Vec<MonitorAlert> {
        let mut alerts: Vec<MonitorAlert> = raised
            .into_iter()
            .map(|(id, serial, connection, body)| MonitorAlert {
                id,
                serial,
                connection: connection.to_string(),
                title: sanitize(&self.inner.hosts.name(connection), false, ALERT_CHARS),
                body: sanitize(&body.render(lang), false, ALERT_CHARS),
            })
            .collect();
        alerts.sort_by(|a, b| a.id.cmp(&b.id));
        alerts
    }

    async fn change_limits(&self, edit: impl FnOnce(&mut Limits)) -> Result<(), AppError> {
        let (changed, written) = self.inner.set_limits(edit).map_err(|text| app_error(&text))?;
        if changed {
            self.inner.core.notify(ModelId::Monitor);
        }
        settings::wait(written).await
    }

    #[cfg(test)]
    pub(crate) fn sessions(&self, seq: u64, connected: HashMap<Uuid, Watched>) {
        let local = self.inner.lock().local_session;
        if self.update_sessions(seq, connected, local) {
            self.inner.core.notify(ModelId::Monitor);
        }
    }

    pub(crate) fn update_sessions(&self, seq: u64, connected: HashMap<Uuid, Watched>, local: bool) -> bool {
        self.inner.apply(Some((seq, connected, local)))
    }

    pub(crate) fn update_pins(&self, seq: u64, mut lines: HashMap<Uuid, Line>) -> bool {
        lines.remove(&LOCAL);
        let mut gone = Gone::default();
        let mut state = self.inner.lock();
        if state.closed || seq <= state.pinned_seq {
            return false;
        }
        state.pinned_seq = seq;
        if lines.len() == state.pinned.len() && lines.iter().all(|(id, line)| state.pinned.get(id).is_some_and(|pin| pin.line == *line)) {
            return false;
        }
        let before = state.connected();
        state.pinned.retain(|id, _| lines.contains_key(id));
        for (id, line) in lines {
            state.pinned.entry(id).or_insert(Watched { token: seq, line }).line = line;
        }
        self.inner.reconcile(&mut state, &mut gone);
        let arrived = state.arrived(&before);
        drop(state);
        self.inner.expect_agents(&arrived);
        self.inner.remember_systems(arrived);
        true
    }

    #[cfg(any(test, feature = "mock"))]
    pub(crate) fn set_tick(&self, length: Duration) {
        self.inner.lock().tick_length = Some(length);
    }

    #[cfg(feature = "mock")]
    pub(crate) fn seed(&self, connections: Vec<Uuid>) -> u32 {
        let mut gone = Gone::default();
        let (count, changed) = {
            let mut state = self.inner.lock();
            if state.closed || state.wanted.values().any(|watched| watched.token != SEED) {
                return 0;
            }
            let seeded = Watched { token: SEED, line: Line(0) };
            state.wanted = connections.into_iter().filter(|id| *id != LOCAL).map(|id| (id, seeded.clone())).collect();
            (state.wanted.len() as u32, self.inner.reconcile(&mut state, &mut gone))
        };
        drop(gone);
        if changed {
            self.inner.core.notify(ModelId::Monitor);
        }
        count
    }

    #[cfg(feature = "mock")]
    pub(crate) fn backfill(&self, connection: Uuid, points: &[(u64, bool, Values)]) {
        {
            let mut state = self.inner.lock();
            let history = state.histories.entry(connection).or_default();
            if let Some(merged) = history.merged(points) {
                *history = merged;
            }
        }
        self.inner.core.notify(ModelId::Monitor);
    }

    pub(crate) fn removed_session(&self, id: Uuid, attached: tokio::time::Instant) -> bool {
        self.inner.lock().agent(id).is_some_and(|agent| agent.removed_session(attached))
    }

    pub(crate) fn agent_on(&self, id: Uuid, line: Line) -> Option<MonitorAgent> {
        let agent = {
            let state = self.inner.lock();
            state.agent(id).filter(|_| state.reads(id, line))?.clone()
        };
        self.agent_text(id, Some(agent), &i18n::current())
    }

    pub(crate) fn install_agent_on(&self, id: Uuid, line: Line) -> Result<(), AppError> {
        self.inner.change(&id.to_string(), Change::Install, Some(line))
    }

    pub(crate) fn reads(&self, id: Uuid, line: Line) -> bool {
        self.inner.lock().reads(id, line)
    }

    pub(crate) fn missing_agent(&self, id: Uuid) -> Option<Line> {
        let state = self.inner.lock();
        state.agent(id).filter(|agent| agent.missing())?;
        state.watched(id).map(|watched| watched.line)
    }

    pub(crate) fn system(&self, host: Uuid) -> crate::manage::ManageSystem {
        use crate::manage::ManageSystem;
        use rokan_core::ssh::AgentSystem;
        if self.windows(host) {
            return ManageSystem::Windows;
        }
        match self.inner.lock().agent(host).and_then(Agent::system) {
            Some(AgentSystem::Mac) => ManageSystem::Mac,
            _ => ManageSystem::Linux,
        }
    }

    pub(crate) fn agent_details(&self, host: Uuid) -> (crate::manage::ManageSystem, Option<crate::backend::AgentInfo>, Option<String>) {
        let system = self.system(host);
        let (info, failure) = {
            let state = self.inner.lock();
            let agent = state.agent(host);
            (agent.and_then(|a| a.info.clone()), agent.and_then(Agent::message))
        };
        (system, info, failure.map(|t| t.render(&i18n::current())))
    }

    pub(crate) fn os(&self, host: Uuid) -> Option<String> {
        let running = self.inner.lock().rows.get(&host).and_then(|row| Some(row.system.as_ref()?.short.clone()));
        running.or_else(|| Some(self.inner.core.host_info.lock().unwrap().as_ref()?.get(&host)?.0.os.clone()))
    }

    pub(crate) fn runs_agent(&self, host: Uuid) -> bool {
        let state = self.inner.lock();
        state.watched(host).is_some() && state.agent(host).is_some_and(Agent::runs)
    }

    pub(crate) fn agent_needed(&self, host: Uuid, lang: &str) -> Option<String> {
        self.inner.lock().agent(host)?.needed(lang)
    }

    pub(crate) fn agent_refusal(&self, host: Uuid) -> Option<AgentRefusal> {
        self.inner.lock().agent(host)?.refusal()
    }

    pub(crate) fn installation(&self, host: Uuid) -> (u64, bool, Option<Text>) {
        let state = self.inner.lock();
        let attempts = state.versions.attempts.get(&host).copied().unwrap_or_default();
        state
            .agent(host)
            .map_or((attempts, false, None), |agent| (attempts, agent.installing(), agent.message()))
    }

    pub(crate) fn set_benching(&self, id: Uuid, line: Option<Line>) {
        let mut state = self.inner.lock();
        if let Some(line) = line {
            state.benching.insert(id, line);
        } else {
            state.benching.remove(&id);
        }
    }

    pub(crate) fn pending_firewall(&self, host: Uuid) -> Option<crate::manage::PendingChange> {
        self.inner.lock().firewall_pending.get(&host).map(|(pending, _)| pending.clone())
    }

    pub(crate) fn set_pending_firewall(&self, host: Uuid, pending: &crate::manage::PendingChange, failed: bool) {
        let deadline = (!failed).then(|| tokio::time::Instant::now() + std::time::Duration::from_secs(pending.seconds.into()));
        self.inner.lock().firewall_pending.insert(host, (pending.clone(), deadline));
    }

    pub(crate) fn clear_pending_firewall(&self, host: Uuid, id: &str) {
        let mut state = self.inner.lock();
        if state.firewall_pending.get(&host).is_some_and(|(pending, _)| pending.id == id) {
            state.firewall_pending.remove(&host);
        }
    }

    pub(crate) fn windows(&self, id: Uuid) -> bool {
        let line = self.inner.lock().watched(id).map(|watched| watched.line);
        let live = line.is_some_and(|line| self.inner.core.backend.line_windows(id, line));
        let saved = self.inner.core.host_info.lock().unwrap();
        let known = saved.as_ref().and_then(|hosts| hosts.get(&id));
        id != LOCAL && (live || known.is_some_and(|(info, _)| info::windows(info)))
    }

    pub(crate) fn distribution(&self, host: Uuid) -> Option<String> {
        let state = self.inner.lock();
        if let Some(name) = state.agent(host).and_then(Agent::distribution) {
            return Some(name.into());
        }
        let name = state.rows.get(&host)?.distribution()?;
        (!name.is_empty()).then(|| name.to_owned())
    }

    pub(crate) fn probe_management(&self, host: Uuid) {
        self.inner.probe_management(host);
    }

    pub(crate) fn unwatched(&self, host: Uuid) -> bool {
        self.inner.lock().unmonitored.get(&host).is_some_and(|(_, agent)| agent.repeats())
    }

    pub(crate) fn look_again(&self, host: Uuid, line: Line) -> bool {
        self.inner.look_again(host, line)
    }

    pub(crate) fn connected(&self) -> Vec<(Uuid, Line)> {
        self.inner.lock().connected()
    }

    pub(crate) fn management(&self, host: Uuid) -> Option<(Line, Option<crate::manage::ManageStatus>)> {
        use crate::manage::ManageStatus;
        let state = self.inner.lock();
        let watched = state.watched(host)?;
        if !self.inner.core.settings.monitor_enabled() {
            return Some((watched.line, state.unmonitored.get(&host).map(|(_, agent)| agent.management())));
        }
        let status = match state.rows.get(&host) {
            Some(row) if row.status == MonitorStatus::Paused => ManageStatus::Unsupported,
            Some(row) => row.agent.management(),
            None => ManageStatus::Checking,
        };
        Some((watched.line, Some(status)))
    }

    pub(crate) fn lease(&self, connection: Uuid) -> Leased {
        let state = self.inner.lock();
        if !self.inner.core.settings.monitor_enabled() {
            return Leased::Off;
        }
        let Some(row) = state.rows.get(&connection) else {
            return Leased::Absent;
        };
        match (&row.link, row.display_status()) {
            (_, MonitorStatus::NeedsAgent) => Leased::NeedsAgent,
            (Some(link), _) => Leased::Ready(Lease {
                link: link.clone(),
                generation: row.generation,
                released: row.released.clone(),
            }),
            (None, MonitorStatus::Paused) => Leased::Paused,
            (None, _) if row.awaiting_probe(connection) => Leased::Probing,
            (None, MonitorStatus::Unsupported) => Leased::Unsupported,
            (None, _) => Leased::Starting,
        }
    }

    pub(crate) fn memory_total(&self, connection: Uuid) -> Option<u64> {
        self.inner.lock().rows.get(&connection)?.current.memory.map(|(total, _)| total)
    }

    pub(crate) fn holds(&self, connection: Uuid, generation: u64) -> bool {
        let state = self.inner.lock();
        state
            .rows
            .get(&connection)
            .is_some_and(|row| row.generation == generation && row.link.is_some())
    }

    pub(crate) fn close(&self) {
        let mut gone = Gone::default();
        {
            let mut state = self.inner.lock();
            state.closed = true;
            state.overview.membership_changed = true;
            if let Some(ticker) = state.ticker.take() {
                ticker.abort();
            }
            state.versions.agent += u64::from(!state.rows.is_empty());
            for row in mem::take(&mut state.rows).values_mut() {
                state.versions.space += u64::from(row.has_mounts());
                row.release(&mut gone);
            }
        }
        drop(gone);
        self.inner.core.notify(ModelId::Monitor);
    }
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    fn spawn(&self, work: impl Future<Output = ()> + Send + 'static) -> AbortHandle {
        self.core.runtime.spawn(work).abort_handle()
    }

    fn apply(self: &Arc<Self>, push: Option<(u64, HashMap<Uuid, Watched>, bool)>) -> bool {
        let mut gone = Gone::default();
        let (changed, arrived) = {
            let mut state = self.lock();
            if state.closed {
                return false;
            }
            let before = state.connected();
            if let Some((seq, mut connected, local)) = push {
                if seq <= state.seq {
                    return false;
                }
                connected.remove(&LOCAL);
                state.local_session = local;
                (state.seq, state.wanted) = (seq, connected);
            }
            let version = state.versions.agent;
            let changed = self.reconcile(&mut state, &mut gone);
            let arrived = state.arrived(&before);
            (changed || state.versions.agent != version, arrived)
        };
        drop(gone);
        self.expect_agents(&arrived);
        self.remember_systems(arrived);
        changed
    }

    fn reconcile(self: &Arc<Self>, state: &mut State, gone: &mut Gone) -> bool {
        let enabled = self.core.settings.monitor_enabled();
        let State {
            wanted,
            pinned,
            rows,
            histories,
            tick,
            versions,
            ticker,
            ..
        } = state;
        state
            .failed_upgrades
            .retain(|(id, line), _| pinned.get(id).or_else(|| wanted.get(id)).is_some_and(|w| w.line == *line));
        let cached = state.unmonitored.len();
        state
            .unmonitored
            .retain(|id, (line, _)| !enabled && pinned.get(id).or_else(|| wanted.get(id)) == Some(line));
        let local = (enabled && state.local_session && state.watch_local && self.core.settings.monitor_local() && self.core.unlocked().is_some())
            .then_some(Watched { token: 0, line: Line(0) });
        let off = HashMap::new();
        let (pinned, wanted) = if enabled { (&*pinned, &*wanted) } else { (&off, &off) };
        let before = rows.len();
        rows.retain(|id, row| {
            let keep = if *id == LOCAL {
                local.is_some()
            } else if let Some(pin) = pinned.get(id) {
                let continuous = !row.pinned || row.token == pin.token;
                row.pinned = true;
                row.token = pin.token;
                continuous
            } else {
                !row.pinned && wanted.get(id).is_some_and(|terminal| terminal.token == row.token)
            };
            if !keep {
                log::info!(target: "monitor", "stopped conn={id} generation={}", row.generation);
                versions.space += u64::from(row.has_mounts());
                row.release(gone);
            }
            keep
        });
        let mut changed = rows.len() != before;
        let sources = pinned.iter().chain(wanted.iter().filter(|(id, _)| !pinned.contains_key(id)));
        for (&id, watched) in sources.chain(local.as_ref().map(|watched| (&LOCAL, watched))) {
            match rows.entry(id) {
                btree_map::Entry::Occupied(mut row) if row.get().line != watched.line => {
                    let row = row.get_mut();
                    row.line = watched.line;
                    row.agent = Agent::default();
                    (row.system, row.system_at) = (None, 0);
                    row.start_over(*tick, versions, gone);
                    log::info!(target: "monitor", "replaced conn={id} generation={}", row.generation);
                    changed = true;
                }
                btree_map::Entry::Occupied(_) => {}
                btree_map::Entry::Vacant(row) => {
                    versions.generation += 1;
                    row.insert(Row::new(watched, pinned.contains_key(&id), versions.generation));
                    changed = true;
                }
            }
        }
        let mut idle: Vec<(u64, Uuid)> = histories
            .iter()
            .filter(|(id, _)| !rows.contains_key(id))
            .filter_map(|(id, history)| Some((history.last()?, *id)))
            .collect();
        idle.sort_unstable();
        for (_, id) in &idle[..idle.len().saturating_sub(IDLE_HISTORIES)] {
            if let Some(history) = histories.get_mut(id) {
                history.clear();
            }
        }
        if !rows.is_empty() && ticker.is_none() {
            *ticker = Some(self.spawn(ticks(Arc::downgrade(self))));
        }
        state.overview.membership_changed |= changed;
        changed |= cached != state.unmonitored.len();
        if changed {
            versions.agent += 1;
        }
        changed
    }

    fn tick(self: &Arc<Self>) -> bool {
        let mut gone = Gone::default();
        let (running, notify, alerting) = {
            let mut guard = self.lock();
            let state = &mut *guard;
            if state.closed {
                return false;
            }
            let mut changed = self.reconcile(state, &mut gone);
            let dirty = mem::take(&mut state.dirty);
            let alerting = state.alerting();
            let (running, notify) = if state.rows.is_empty() {
                state.ticker = None;
                (false, changed)
            } else {
                state.tick += 1;
                for (&id, row) in &mut state.rows {
                    if row.disk.kept.is_some_and(|until| until <= state.tick) {
                        (row.disk.alert, row.disk.kept, changed) = (None, None, true);
                        row.usage_dirty = true;
                        row.clear_mounts();
                    }
                    if row.sample.tick(state.tick, row.every()) | row.capacity.tick(state.tick, DISKS_EVERY) {
                        changed = true;
                        row.usage_dirty = true;
                    }
                    row.finish_retained(&mut state.versions);
                    self.start(id, row, state.tick);
                    if id != LOCAL {
                        self.probe(id, row, state.tick, &mut state.agents, &mut state.versions);
                    }
                }
                (true, changed || dirty)
            };
            (running, notify, alerting)
        };
        drop(gone);
        if self.hosts.update_alerting(alerting) {
            self.core.notify(ModelId::Hosts);
        }
        if notify {
            self.core.notify(ModelId::Monitor);
        }
        running
    }

    fn sample_containers(self: &Arc<Self>, id: Uuid, row: &mut Row, tick: u64) {
        if id == LOCAL {
            return;
        }
        if row.docker.is_none() && tick >= row.docker_at && self.core.unlocked().is_some() {
            row.docker_at = tick + 5;
            let (inner, generation, line) = (self.clone(), row.generation, row.line);
            row.docker = Some(self.spawn(async move {
                let rows = match inner.core.backend.docker(id) {
                    _ if inner.core.backend.line_windows(id, line) => vec![],
                    Ok(link) => link.panel(line).await.unwrap_or_default(),
                    Err(_) => vec![],
                };
                let mut state = inner.lock();
                if let Some(row) = state.rows.get_mut(&id).filter(|r| r.generation == generation) {
                    row.docker = None;
                    if row.containers != rows {
                        row.containers = rows;
                        state.dirty = true;
                    }
                }
            }));
        }
    }

    fn start(self: &Arc<Self>, id: Uuid, row: &mut Row, tick: u64) {
        if row.link.is_some() {
            self.sample_containers(id, row, tick);
        }
        let (generation, line) = (row.generation, row.line);
        let Some(link) = &row.link else {
            if row.status != MonitorStatus::Unsupported && row.retry <= tick && row.opening.is_none() {
                let inner = self.clone();
                row.opening = Some(self.spawn(async move {
                    let opened = inner.core.backend.open_monitor(id, line).await.map(|link| {
                        let slow = link.slow();
                        (link, slow)
                    });
                    inner.opened(id, generation, opened);
                }));
            }
            return;
        };
        let slow = row.status == MonitorStatus::Slow;
        let queued = row.sample.last.is_some() && (row.disks_at <= tick || (row.system.is_none() && row.system_at <= tick));
        if row.sampling.is_none() && row.sample_at <= tick && !(slow && (queued || row.querying.is_some() || row.naming.is_some())) {
            let (inner, sampling) = (self.clone(), link.clone());
            row.sample.started = Some(tick);
            row.sampling = Some(self.spawn(async move {
                let sampled = sampling.sample().await;
                inner.sampled(id, generation, sampled);
            }));
            if row.pinging.is_none() {
                let (inner, pinging, within) = (self.clone(), link.clone(), TICK * row.every() as u32);
                row.pinging = Some(self.spawn(async move {
                    let latency = timeout(within, pinging.ping()).await.ok().and_then(Result::ok);
                    inner.pinged(id, generation, latency);
                }));
            }
            let period = row.every();
            row.sample_at = tick + period - (tick - row.sample_at) % period;
        }
        if row.querying.is_none() && row.disks_at <= tick && !(slow && (row.sampling.is_some() || row.naming.is_some())) {
            let (inner, link) = (self.clone(), link.clone());
            row.capacity.started.get_or_insert(tick);
            row.querying = Some(self.spawn(async move {
                let capacity = match link.current().await {
                    true => Some(link.disks().await),
                    false => None,
                };
                inner.queried(id, generation, capacity);
            }));
            row.disks_at = tick + DISKS_EVERY;
        }
        self.start_system(id, row, tick);
    }

    fn start_system(self: &Arc<Self>, id: Uuid, row: &mut Row, tick: u64) {
        let Some(link) = &row.link else { return };
        let generation = row.generation;
        let slow = row.status == MonitorStatus::Slow;
        let windows = id != LOCAL && self.core.backend.line_windows(id, row.line);
        let distribution = if windows { Some("windows") } else { row.agent.distribution() };
        if distribution.is_some_and(|name| row.system.as_ref().is_some_and(|system| system.distro_id != name)) {
            row.system = None;
            row.system_at = tick;
        }
        if row.system.is_none() && row.naming.is_none() && row.system_at <= tick && !(slow && (row.sampling.is_some() || row.querying.is_some())) {
            let (inner, link) = (self.clone(), link.clone());
            row.naming = Some(self.spawn(async move {
                let system = if let Some(name) = distribution {
                    link.info().await.ok().map(|info| System {
                        short: info.os.clone(),
                        os: info.os,
                        kernel: info.kernel,
                        distro_id: name.into(),
                    })
                } else {
                    link.system().await.ok()
                };
                inner.named(id, generation, system);
            }));
            row.system_at = tick + SYSTEM_RETRY;
        }
    }

    fn opened(self: &Arc<Self>, id: Uuid, generation: u64, opened: Result<(Arc<dyn MonitorLink>, bool), MonitorError>) {
        let mut gone = Gone::default();
        {
            let mut guard = self.lock();
            let state = &mut *guard;
            match (state.rows.get_mut(&id).filter(|row| row.generation == generation), opened) {
                (None, opened) => gone.links.extend(opened.ok().map(|(link, _)| link)),
                (Some(row), Ok((link, slow))) => {
                    log::info!(target: "monitor", "started conn={id} generation={generation} slow={slow}");
                    row.opening = None;
                    if id != LOCAL && !row.agent.asked {
                        row.agent.asked = true;
                        let (inner, link) = (self.clone(), link.clone());
                        row.recalling = Some(self.spawn(async move {
                            let past = link.past().await;
                            inner.recalled(id, generation, past);
                        }));
                    }
                    row.link = Some(link);
                    self.sample_containers(id, row, state.tick);
                    row.sample.failure = None;
                    row.set_status(if slow { MonitorStatus::Slow } else { MonitorStatus::Live }, &mut state.versions);
                    (row.sample_at, row.disks_at) = (state.tick + 1, state.tick + 1);
                    if slow {
                        row.capacity.started = Some(row.disks_at);
                    }
                    row.usage_dirty = true;
                    state.dirty = true;
                }
                (Some(row), Err(e)) => {
                    let failure = Failure::from(&e);
                    if failure.changed(row.sample.failure.as_ref()) {
                        match e {
                            MonitorError::Unsupported => log::error!(target: "monitor", "unsupported conn={id} generation={generation}"),
                            MonitorError::Paused => log::warn!(target: "monitor", "paused conn={id} generation={generation}"),
                            MonitorError::Failed(_) => log::warn!(target: "monitor", "open failed conn={id} generation={generation} retry_ticks={RETRY_AFTER}"),
                        }
                    }
                    row.opening = None;
                    row.let_go(status(&e), state.tick, RETRY_AFTER, &mut state.versions, &mut gone);
                    row.sample.failure = Some(failure);
                    row.usage_dirty = true;
                    state.dirty = true;
                }
            }
        }
        drop(gone);
    }

    fn crossing(
        &self,
        id: Uuid,
        metric: MonitorMetric,
        (before, after): (Option<u64>, Option<u64>),
        measured: bool,
        value: Option<u16>,
        mount: Option<&str>,
    ) -> bool {
        if before == after {
            return false;
        }
        let (event, detail) = match (after, value, mount) {
            (Some(_), Some(permille), Some(path)) => (
                Event::DiskUsage {
                    path: sanitize(path, false, ALERT_PATH_CHARS),
                    percent: format::percent(permille),
                },
                Some(Text::new("activity-detail-alert")),
            ),
            (Some(_), _, _) => (
                Event::Raised(metric),
                value.map(|permille| Text::new("activity-detail-usage").arg("percent", Arg::Str(format::percent(permille)))),
            ),
            (None, _, _) if measured => (Event::Cleared(metric), None),
            _ => return false,
        };
        self.core.record(event, Some((id, self.hosts.name(id))), None, detail)
    }

    fn sampled(self: &Arc<Self>, id: Uuid, generation: u64, sampled: Result<Reading, MonitorError>) {
        let now = now();
        let mut gone = Gone::default();
        let mut activity = false;
        {
            let mut guard = self.lock();
            let state = &mut *guard;
            let Some(row) = state.rows.get_mut(&id).filter(|row| row.generation == generation) else {
                return;
            };
            row.sampling = None;
            match sampled {
                Ok(reading) if reading.is_empty() => {
                    row.let_go(MonitorStatus::Starting, state.tick, RETRY_AFTER, &mut state.versions, &mut gone);
                    row.sample.failure = Some(Failure::missing(""));
                }
                Ok(reading) => {
                    let due = row.sample_at <= state.tick && !row.sample.overdue(state.tick, row.every());
                    let (cpu, memory) = (row.cpu.alert, row.memory.alert);
                    row.record(
                        now,
                        state.tick,
                        reading,
                        state.histories.entry(id).or_default(),
                        (id != LOCAL && state.benching.get(&id) != Some(&row.line)).then(|| self.core.settings.monitor_limits()),
                        &mut state.serials,
                    );
                    if due {
                        self.start(id, row, state.tick);
                    }
                    self.check_info(id, row);
                    let values = &row.current.values;
                    activity |= self.crossing(id, MonitorMetric::Cpu, (cpu, row.cpu.alert), true, values.cpu, None);
                    activity |= self.crossing(id, MonitorMetric::Memory, (memory, row.memory.alert), true, values.memory, None);
                }
                Err(e) => {
                    row.let_go(status(&e), state.tick, RETRY_AFTER, &mut state.versions, &mut gone);
                    row.sample.failure = Some(Failure::from(&e));
                }
            }
            row.finish_retained(&mut state.versions);
            row.usage_dirty = true;
            state.dirty = true;
        }
        drop(gone);
        if activity {
            self.core.notify(ModelId::Activity);
        }
    }

    fn pinged(&self, id: Uuid, generation: u64, latency: Option<Duration>) {
        let mut guard = self.lock();
        let state = &mut *guard;
        if let Some(row) = state.rows.get_mut(&id).filter(|row| row.generation == generation) {
            row.pinging = None;
            let latency = latency.map(|latency| u32::try_from(latency.as_micros().div_ceil(1000)).unwrap_or(u32::MAX));
            if mem::replace(&mut row.latency, latency) != latency {
                row.usage_dirty = true;
                state.dirty = true;
            }
        }
    }

    fn named(&self, id: Uuid, generation: u64, system: Option<System>) {
        let mut guard = self.lock();
        let state = &mut *guard;
        if let Some(row) = state.rows.get_mut(&id).filter(|row| row.generation == generation) {
            row.naming = None;
            if let Some(system) = system {
                row.system = Some(System {
                    os: plain(&system.os, NAME_CHARS),
                    distro_id: plain(&system.distro_id, NAME_CHARS),
                    short: plain(&system.short, NAME_CHARS),
                    kernel: plain(&system.kernel, NAME_CHARS),
                });
                row.usage_dirty = true;
                state.dirty = true;
            }
        }
    }

    fn queried(self: &Arc<Self>, id: Uuid, generation: u64, capacity: Capacity) {
        let mut gone = Gone::default();
        let mut activity = false;
        {
            let mut guard = self.lock();
            let state = &mut *guard;
            let Some(row) = state.rows.get_mut(&id).filter(|row| row.generation == generation) else {
                return;
            };
            row.querying = None;
            match capacity {
                None => row.start_over(state.tick, &mut state.versions, &mut gone),
                Some(Err(MonitorError::Paused)) => {
                    row.let_go(MonitorStatus::Paused, state.tick, RETRY_AFTER, &mut state.versions, &mut gone);
                    row.sample.failure = Some(Failure::from(&MonitorError::Paused));
                }
                Some(Err(e)) => row.capacity.finish(state.tick, Some(Failure::from(&e))),
                Some(Ok(filesystems)) => {
                    row.capacity.finish(state.tick, filesystems.is_none().then(|| Failure::missing("df")));
                    let before = row.disk.alert;
                    let filesystems = filesystems.unwrap_or_default();
                    if row.retained.is_none() && row.filesystems != filesystems {
                        state.versions.space += 1;
                    }
                    row.filesystems = filesystems;
                    if id != LOCAL && state.benching.get(&id) != Some(&row.line) {
                        let limit = self.core.settings.monitor_limits().disk;
                        let recovered = row.judge_disks(limit, &mut state.serials);
                        let fullest = fullest(&row.filesystems, limit);
                        activity = self.crossing(
                            id,
                            MonitorMetric::Disk,
                            (before, row.disk.alert),
                            recovered,
                            fullest.map(|v| v.0),
                            fullest.map(|v| v.1),
                        );
                    }
                }
            }
            if row.status == MonitorStatus::Slow {
                self.start_system(id, row, state.tick);
            }
            row.finish_retained(&mut state.versions);
            row.usage_dirty = true;
            state.dirty = true;
        }
        drop(gone);
        if activity {
            self.core.notify(ModelId::Activity);
        }
    }

    fn set_limits(&self, edit: impl FnOnce(&mut Limits)) -> Result<(bool, Written), Text> {
        let mut guard = self.lock();
        let state = &mut *guard;
        let (before, limits, written) = self.core.settings.edit_monitor_limits(edit)?;
        if before == limits {
            return Ok((false, written));
        }
        let mut activity = false;
        for (&id, row) in &mut state.rows {
            if id == LOCAL || state.benching.get(&id) == Some(&row.line) {
                continue;
            }
            row.usage_dirty = true;
            if limits.cpu != before.cpu {
                row.cpu.changed(over(row.current.values.cpu, limits.cpu));
            }
            if limits.memory != before.memory {
                row.memory.changed(over(row.current.values.memory, limits.memory));
            }
            if limits.disk != before.disk {
                let serial = row.disk.alert;
                row.judge_disks(limits.disk, &mut state.serials);
                let fullest = fullest(&row.filesystems, limits.disk);
                activity |= self.crossing(
                    id,
                    MonitorMetric::Disk,
                    (serial, row.disk.alert),
                    false,
                    fullest.map(|v| v.0),
                    fullest.map(|v| v.1),
                );
            }
        }
        drop(guard);
        if activity {
            self.core.notify(ModelId::Activity);
        }
        Ok((true, written))
    }
}

async fn ticks(model: Weak<Inner>) {
    let Some(length) = model.upgrade().map(|inner| inner.lock().tick_length.unwrap_or(TICK)) else {
        return;
    };
    let mut ticks = interval(length);
    ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        ticks.tick().await;
        let Some(inner) = model.upgrade() else { return };
        if !inner.tick() {
            return;
        }
    }
}

impl State {
    fn connected(&self) -> Vec<(Uuid, Line)> {
        self.pinned
            .iter()
            .chain(self.wanted.iter().filter(|(id, _)| !self.pinned.contains_key(id)))
            .filter(|(id, _)| **id != LOCAL)
            .map(|(&id, watched)| (id, watched.line))
            .collect()
    }

    fn arrived(&mut self, before: &[(Uuid, Line)]) -> Vec<(Uuid, Line)> {
        let mut lines = self.connected();
        lines.retain(|line| !before.contains(line));
        let Versions { openssh, agent, .. } = &mut self.versions;
        let removals = openssh.len();
        openssh.retain(|id, stage| stage.is_none() || lines.iter().all(|(host, _)| host != id));
        *agent += u64::from(openssh.len() != removals);
        lines
    }

    fn watched(&self, id: Uuid) -> Option<&Watched> {
        self.pinned.get(&id).or_else(|| self.wanted.get(&id))
    }

    fn reads(&self, id: Uuid, line: Line) -> bool {
        self.watched(id).is_some_and(|watched| watched.line == line)
    }

    fn agent(&self, id: Uuid) -> Option<&Agent> {
        self.rows
            .get(&id)
            .map(|row| &row.agent)
            .or_else(|| self.unmonitored.get(&id).map(|(_, agent)| agent))
    }

    fn agent_mut(&mut self, id: Uuid) -> Option<&mut Agent> {
        self.rows
            .get_mut(&id)
            .map(|row| &mut row.agent)
            .or_else(|| self.unmonitored.get_mut(&id).map(|(_, agent)| agent))
    }

    fn uninstall_target(&self, id: Uuid) -> Option<(Watched, Option<u64>)> {
        if self.agents.contains_key(&id) {
            return None;
        }
        self.agent(id)?.uninstall(false)?;
        if let Some(row) = self.rows.get(&id) {
            Some((
                Watched {
                    token: row.token,
                    line: row.line,
                },
                Some(row.generation),
            ))
        } else {
            Some((self.unmonitored.get(&id)?.0.clone(), None))
        }
    }

    fn alerting(&self) -> HashSet<Uuid> {
        let rows = self.rows.iter().filter(|(_, row)| row.alerting()).map(|(id, _)| *id);
        rows.chain(self.latency.iter().map(|alert| alert.2)).collect()
    }

    fn raised(&self, limits: Limits) -> Vec<Raised> {
        self.rows
            .iter()
            .filter(|(id, row)| **id != LOCAL && row.alerting())
            .flat_map(|(id, row)| row.alerts(*id, limits))
            .chain(self.latency.iter().cloned())
            .collect()
    }
}

impl Row {
    fn new(watched: &Watched, pinned: bool, generation: u64) -> Row {
        Row {
            usage_dirty: true,
            retained: None,
            containers: vec![],
            docker_at: 0,
            docker: None,
            pinned,
            token: watched.token,
            line: watched.line,
            generation,
            status: MonitorStatus::Starting,
            link: None,
            released: Arc::default(),
            previous: None,
            current: Current::default(),
            filesystems: Vec::new(),
            full_mounts: HashSet::new(),
            mounts_overflowed: false,
            cpu: Level::default(),
            memory: Level::default(),
            disk: Level::default(),
            retry: 0,
            sample: Request::default(),
            capacity: Request::default(),
            sample_at: 0,
            disks_at: 0,
            opening: None,
            sampling: None,
            querying: None,
            recalling: None,
            pinging: None,
            naming: None,
            info_task: None,
            info_checked: None,
            agent: Agent::default(),
            latency: None,
            system: None,
            system_at: 0,
        }
    }

    fn alerting(&self) -> bool {
        self.cpu.alert.is_some() || self.memory.alert.is_some() || self.disk.alert.is_some()
    }

    fn every(&self) -> u64 {
        match self.status {
            MonitorStatus::Slow => SLOW_EVERY,
            _ => 1,
        }
    }

    fn set_status(&mut self, status: MonitorStatus, versions: &mut Versions) {
        versions.agent += u64::from((self.status == MonitorStatus::Paused) != (status == MonitorStatus::Paused));
        self.status = status;
    }

    fn has_mounts(&self) -> bool {
        self.retained
            .as_ref()
            .map_or_else(|| !self.filesystems.is_empty(), |panel| !panel.filesystems.is_empty())
    }

    fn finish_retained(&mut self, versions: &mut Versions) {
        if self.retained.is_some()
            && (!self.waiting_for_readings() || self.sample.failure.is_some())
            && let Some(panel) = self.retained.take()
        {
            let old = panel.filesystems.iter().map(|fs| (&fs.path, fs.available, fs.total));
            let current = self.filesystems.iter().map(|fs| (&fs.path, fs.available, fs.total));
            versions.space += u64::from(old.ne(current));
        }
    }

    fn release(&mut self, gone: &mut Gone) {
        for task in [
            self.docker.take(),
            self.opening.take(),
            self.sampling.take(),
            self.querying.take(),
            self.recalling.take(),
            self.pinging.take(),
            self.naming.take(),
            self.info_task.take(),
        ]
        .into_iter()
        .flatten()
        {
            task.abort();
        }
        self.info_checked = None;
        self.containers.clear();
        self.docker_at = 0;
        gone.links.extend(self.link.take());
        gone.released.push(mem::take(&mut self.released));
        self.retained = None;
        self.previous = None;
        self.sample = Request::default();
        self.capacity = Request::default();
        self.current = Current::default();
        self.latency = None;
        self.usage_dirty = true;
        self.filesystems.clear();
        self.cpu.restart();
        self.memory.restart();
    }

    fn let_go(&mut self, status: MonitorStatus, tick: u64, after: u64, versions: &mut Versions, gone: &mut Gone) {
        versions.space += u64::from(self.has_mounts());
        self.release(gone);
        self.set_status(status, versions);
        if status == MonitorStatus::Unsupported {
            self.disk.alert = None;
            self.clear_mounts();
        }
        self.disk.kept = self.disk.alert.and(self.disk.kept.or(Some(tick + KEPT_DISK_ALERT)));
        versions.generation += 1;
        (self.generation, self.retry) = (versions.generation, tick + after);
    }

    fn start_over(&mut self, tick: u64, versions: &mut Versions, gone: &mut Gone) {
        self.let_go(MonitorStatus::Starting, tick, 1, versions, gone);
        (self.cpu, self.memory, self.disk) = Default::default();
        self.clear_mounts();
    }

    fn record(&mut self, now: u64, tick: u64, reading: Reading, history: &mut History, limits: Option<Limits>, serials: &mut u64) {
        let mut at = now;
        if let Some(last) = history.last()
            && at <= last
        {
            if last - at < STEP_BACK_MS {
                at = last + 1;
            } else {
                history.clear();
            }
        }
        let period = self.every();
        let limit = self.sample.two_intervals.max(2 * period + READ_GRACE + 1);
        let elapsed = self.previous.as_ref().and_then(|(last, _)| at.checked_sub(*last));
        let missed = self.sample.stale_seconds(tick, period) > 0 || history.last().is_none();
        let gap = missed || elapsed.is_none_or(|ms| ms >= limit * TICK.as_millis() as u64);
        self.sample.two_intervals = elapsed.filter(|_| !gap).map_or(0, |ms| (2 * ms).div_ceil(TICK.as_millis() as u64));
        self.sample.finish(tick, None);
        self.current = current(rokan_core::collect::sample(self.previous.as_ref().map(|(_, reading)| reading), &reading));
        self.current.values.gpu = reading.gpu.iter().flatten().filter_map(|g| g.busy.map(permille)).max();
        self.previous = Some((at, reading));
        history.push(at, gap, &self.current.values);
        let Some(limits) = limits else {
            for level in [&mut self.cpu, &mut self.memory] {
                if gap {
                    level.restart();
                } else if let Some(ms) = elapsed {
                    for start in [&mut level.above, &mut level.below].into_iter().flatten() {
                        *start += ms;
                    }
                }
            }
            return;
        };
        let Values { cpu, memory, .. } = self.current.values;
        self.cpu.sample(cpu, limits.cpu, at, gap, serials);
        self.memory.sample(memory, limits.memory, at, gap, serials);
    }

    fn clear_mounts(&mut self) {
        self.full_mounts.clear();
        self.mounts_overflowed = false;
    }

    fn judge_disks(&mut self, limit: u32, serials: &mut u64) -> bool {
        let mut above = false;
        for mount in &self.filesystems {
            if full(mount.used, mount.available, limit) {
                above = true;
                if self.full_mounts.len() < 32 {
                    self.full_mounts.insert(mount.path.clone());
                } else if !self.full_mounts.contains(&mount.path) {
                    self.mounts_overflowed = true;
                }
            } else if mount.used != 0 || mount.available != 0 {
                self.full_mounts.remove(&mount.path);
            }
        }
        self.disk.judge(above, serials);
        let recovered = self.full_mounts.is_empty() && !self.mounts_overflowed;
        if !above {
            self.clear_mounts();
        }
        recovered
    }

    fn alerts(&self, id: Uuid, limits: Limits) -> impl Iterator<Item = Raised> {
        let above = |message: &'static str, limit: u32| Some(Text::new(message).arg("limit", Arg::Num(limit.into())));
        let disk = Some(fullest(&self.filesystems, limits.disk).map_or_else(
            || Text::new("monitor-alert-disk-full"),
            |(permille, path)| {
                Text::new("monitor-alert-disk")
                    .arg("path", Arg::Str(sanitize(path, false, ALERT_PATH_CHARS)))
                    .arg("percent", Arg::Num(format::rounded_percent(permille).into()))
            },
        ));
        [
            ("cpu", self.cpu.alert, above("monitor-alert-cpu", limits.cpu)),
            ("memory", self.memory.alert, above("monitor-alert-memory", limits.memory)),
            ("disk", self.disk.alert, disk),
        ]
        .into_iter()
        .filter_map(move |(kind, serial, body)| Some((format!("{kind}-{id}"), serial?, id, body?)))
    }

    fn awaiting_probe(&self, id: Uuid) -> bool {
        id != LOCAL && self.status == MonitorStatus::Unsupported && !self.agent.checked
    }

    fn display_status(&self) -> MonitorStatus {
        if self.agent.needs_agent() { MonitorStatus::NeedsAgent } else { self.status }
    }

    fn usage(&self, id: Uuid, tick: u64, lang: &str) -> Summary {
        let values = &self.current.values;
        Summary {
            usage: HostUsage {
                connection: id.to_string(),
                status: self.display_status(),
                cpu: values.cpu,
                memory: values.memory,
                disk: self.filesystems.iter().filter_map(disk_permille).max(),
                sidebar_tone: None,
                sidebar_text: String::new(),
                cpu_level: self.cpu.level(),
                memory_level: self.memory.level(),
                disk_level: self.disk.level(),
                cpu_reading_level: MonitorLevel::Normal,
                memory_reading_level: MonitorLevel::Normal,
                disk_reading_level: MonitorLevel::Normal,
                cpu_text: String::new(),
                memory_text: String::new(),
                disk_text: String::new(),
                load_text: String::new(),
                network_text: String::new(),
                uptime_text: String::new(),
                latency: self.latency,
                latency_text: String::new(),
                latency_high: false,
                os_hint: String::new(),
                os_logo: None,
                os_version: String::new(),
                os_text: self.system.as_ref().map(|system| system.os.clone()).unwrap_or_default(),
                distro_id: self.distribution().unwrap_or_default().into(),
                os_short_text: self.system.as_ref().map(|system| system.short.clone()).unwrap_or_default(),
                kernel_text: self.system.as_ref().map(|system| system.kernel.clone()).unwrap_or_default(),
                stale: self.sample.stale_seconds(tick, self.every()) > 0 || self.capacity.stale_seconds(tick, DISKS_EVERY) > 0,
                failure: self
                    .sample
                    .failure
                    .as_ref()
                    .filter(|_| !self.awaiting_probe(id) && !self.agent.needs_agent())
                    .map_or_else(String::new, |f| f.reason.render(lang)),
                note: self.agent.needed(lang).unwrap_or_default(),
            },
            load: values.load,
            rx: values.rx,
            tx: values.tx,
            uptime: self.current.uptime,
        }
    }

    fn distribution(&self) -> Option<&str> {
        self.agent.distribution().or_else(|| Some(self.system.as_ref()?.distro_id.as_str()))
    }

    fn waiting_for_readings(&self) -> bool {
        self.sample.pending() || self.capacity.pending()
    }

    fn panel_status(&self, id: Uuid, usage: &mut HostUsage) -> bool {
        let probing = self.awaiting_probe(id);
        if probing || matches!(usage.status, MonitorStatus::Live | MonitorStatus::Slow) && self.waiting_for_readings() {
            usage.status = MonitorStatus::Starting;
        }
        probing
    }

    fn monitor(&self, id: Uuid, history: Option<&History>, tick: u64, lang: &str, benching: bool) -> HostMonitor {
        let mut usage = self.usage(id, tick, lang).usage;
        let probing = self.panel_status(id, &mut usage);
        if usage.status == MonitorStatus::Starting
            && self.sample.failure.is_none()
            && let Some(panel) = self.retained.as_deref()
        {
            return HostMonitor {
                seq: history.map_or(0, History::cursor),
                at: history.and_then(History::last).unwrap_or(0),
                benching,
                ..panel.clone()
            };
        }
        let linux = id != LOCAL && self.agent.distribution().is_none();
        let mut items = Vec::new();
        if self.sample.failure.is_some() {
            if !probing {
                items.push(self.sample.item("host", tick, self.every(), lang));
            }
        } else {
            for (item_id, source, missing) in [
                ("cpu", "/proc/stat", self.previous.as_ref().is_some_and(|(_, r)| r.cpu.is_none())),
                ("memory", "/proc/meminfo", self.previous.is_some() && self.current.memory.is_none()),
                (
                    "network",
                    "/proc/net/dev",
                    self.previous.as_ref().is_some_and(|(_, r)| r.net.is_none() || r.uptime.is_none()),
                ),
                (
                    "io",
                    "/proc/diskstats",
                    self.previous.as_ref().is_some_and(|(_, r)| r.io.is_none() || r.uptime.is_none()),
                ),
            ] {
                let mut item = self.sample.item(item_id, tick, self.every(), lang);
                if missing {
                    item.failed_at = history.and_then(History::last);
                    item.reason = Text::new("monitor-no-reading").render(lang);
                    if linux {
                        item.detail = source.into();
                    }
                }
                items.push(item);
            }
            items.push(self.capacity.item("disk", tick, DISKS_EVERY, lang));
        }
        let current = &self.current;
        let (mut interfaces, virtual_interfaces): (Vec<_>, Vec<_>) = current
            .interfaces
            .iter()
            .cloned()
            .partition(|i| !rokan_core::collect::virtual_interface(&i.name));
        interfaces.sort_by_key(|i| std::cmp::Reverse(i.first.saturating_add(i.second)));
        HostMonitor {
            benching,
            gpu_meta: String::new(),
            gpus: self
                .previous
                .as_ref()
                .and_then(|(_, r)| r.gpu.as_ref())
                .into_iter()
                .flatten()
                .map(|gpu| HostGpu::new(gpu, !linux, lang))
                .collect(),
            containers: self.containers.iter().map(|raw| HostContainer::new(raw, lang)).collect(),
            items,
            usage,
            seq: history.map_or(0, History::cursor),
            at: history.and_then(History::last).unwrap_or(0),
            cores: current.cores.clone(),
            memory_total: current.memory.map(|(total, _)| total),
            memory_used: current.memory.map(|(_, used)| used),
            swap_total: current.swap.map(|(total, _)| total),
            swap_used: current.swap.map(|(_, used)| used),
            load: current.load.clone(),
            uptime: current.uptime,
            swap: current.values.swap,
            swap_level: MonitorLevel::Normal,
            rx: current.values.rx,
            tx: current.values.tx,
            read: current.values.read,
            written: current.values.written,
            interfaces,
            virtual_interfaces,
            disks: current.disks.clone(),
            filesystems: self.filesystems.iter().map(filesystem).collect(),
            text: MonitorText::default(),
            agent: None,
        }
    }
}

impl HostMonitor {
    fn written(mut self, disk_limit: u32, lang: &str) -> HostMonitor {
        self.usage = Summary {
            usage: self.usage,
            load: self.load.first().copied(),
            rx: self.rx,
            tx: self.tx,
            uptime: self.uptime,
        }
        .written(lang);
        for rate in self.interfaces.iter_mut().chain(&mut self.virtual_interfaces).chain(&mut self.disks) {
            (rate.first_text, rate.second_text) = (format::rate(rate.first), format::rate(rate.second));
        }
        for core in &mut self.cores {
            core.percent_text = format::percent(core.permille);
        }
        for f in &mut self.filesystems {
            f.used_text = format::short_size(f.used, f.total);
            f.available_text = format::short_size(f.available, f.total);
            f.percent_text = f.permille.map(format::percent).unwrap_or_default();
            f.share_text = format::share(f.used, f.total);
            f.level = if full(f.used, f.available, disk_limit) {
                MonitorLevel::Alert
            } else {
                MonitorLevel::Normal
            };
        }
        self.text = MonitorText {
            status: self.usage.note.clone(),
            cpu: self.usage.cpu_text.clone(),
            load: self.load.iter().copied().map(|n| two_decimals(n, lang)).collect::<Vec<_>>().join(" "),
            memory: self
                .memory_used
                .zip(self.memory_total)
                .map(|(used, total)| format::memory_share(used, total))
                .unwrap_or_default(),
            swap: self
                .swap_used
                .zip(self.swap_total)
                .map(|(used, total)| format::share(used, total))
                .unwrap_or_default(),
            uptime: self.usage.uptime_text.clone(),
            rx: self.rx.map(format::rate).unwrap_or_default(),
            tx: self.tx.map(format::rate).unwrap_or_default(),
            read: self.read.map(format::rate).unwrap_or_default(),
            written: self.written.map(format::rate).unwrap_or_default(),
        };
        self
    }
}

impl Summary {
    fn written(self, lang: &str) -> HostUsage {
        let Summary { usage, load, rx, tx, uptime } = self;
        let percent = |value: Option<u16>| value.map(format::percent).unwrap_or_default();
        let note = match usage.status {
            MonitorStatus::Starting => Some("monitor-status-starting"),
            MonitorStatus::Live => None,
            MonitorStatus::Slow => Some("monitor-status-slow"),
            MonitorStatus::Paused => Some("monitor-status-paused"),
            MonitorStatus::Unsupported => Some("monitor-status-unsupported"),
            MonitorStatus::NeedsAgent => Some("monitor-status-needs-agent"),
        };
        HostUsage {
            cpu_text: percent(usage.cpu),
            memory_text: percent(usage.memory),
            disk_text: percent(usage.disk),
            load_text: load.map(|n| two_decimals(n, lang)).unwrap_or_default(),
            network_text: rx
                .zip(tx)
                .map(|(rx, tx)| format!("{} / {}", format::short_rate(rx), format::short_rate(tx)))
                .unwrap_or_default(),
            uptime_text: uptime.map(|secs| format::uptime(secs, lang)).unwrap_or_default(),
            latency_text: usage
                .latency
                .map(|ms| Text::new("monitor-latency").arg("ms", Arg::Num(ms.into())).render(lang))
                .unwrap_or_default(),
            note: match usage.status {
                MonitorStatus::NeedsAgent if !usage.note.is_empty() => usage.note,
                _ => note.map(|id| Text::new(id).render(lang)).unwrap_or_default(),
            },
            ..usage
        }
    }
}

impl Level {
    fn level(&self) -> MonitorLevel {
        match (self.alert, self.above) {
            (Some(_), _) => MonitorLevel::Alert,
            (None, Some(_)) => MonitorLevel::High,
            (None, None) => MonitorLevel::Normal,
        }
    }

    fn restart(&mut self) {
        (self.above, self.below) = (None, None);
    }

    fn changed(&mut self, over: bool) {
        self.restart();
        if !over {
            self.alert = None;
        }
    }

    fn judge(&mut self, above: bool, serials: &mut u64) {
        self.kept = None;
        if !above {
            self.alert = None;
        } else if self.alert.is_none() {
            *serials += 1;
            self.alert = Some(*serials);
        }
    }

    fn sample(&mut self, value: Option<u16>, limit: u32, at: u64, gap: bool, serials: &mut u64) {
        if value.is_none() || limit == 0 {
            return self.restart();
        }
        let since = |start: Option<u64>| Some(start.filter(|_| !gap).unwrap_or(at));
        if over(value, limit) {
            (self.above, self.below) = (since(self.above), None);
            if self.above.is_some_and(|start| at - start >= SUSTAIN_MS) {
                self.judge(true, serials);
            }
        } else {
            (self.above, self.below) = (None, since(self.below));
            if self.below.is_some_and(|start| at - start >= SUSTAIN_MS) {
                self.alert = None;
            }
        }
    }
}

fn over(value: Option<u16>, limit: u32) -> bool {
    limit > 0 && value.is_some_and(|value| u32::from(value) > limit * 10)
}

fn full(used: u64, available: u64, limit: u32) -> bool {
    limit > 0 && u128::from(used) * 100 > u128::from(limit) * (u128::from(used) + u128::from(available))
}

fn fullest(filesystems: &[Filesystem], limit: u32) -> Option<(u16, &str)> {
    filesystems
        .iter()
        .filter(|f| full(f.used, f.available, limit))
        .filter_map(|f| Some((disk_permille(f)?, f.display_name.as_deref().unwrap_or(&f.path))))
        .max()
}

fn axis(peak: u64) -> MonitorAxis {
    let mut unit = 1.0;
    let mut suffix = "B";
    let want = peak as f64 / 0.8;
    for next in ["K", "M", "G", "T", "P", "E"] {
        if want <= 500.0 * unit {
            break;
        }
        unit *= 1024.0;
        suffix = next;
    }
    let mut base = 1.0;
    while want > base * 10.0 * unit {
        base *= 10.0;
    }
    let step = [1.0, 1.5, 2.0, 3.0, 5.0].into_iter().find(|n| n * base * unit >= want).unwrap_or(10.0);
    let top = step * base;
    MonitorAxis {
        top: top * unit,
        top_text: format!("{top}{suffix}"),
        half_text: format!("{}{suffix}", top / 2.0),
    }
}

fn status(error: &MonitorError) -> MonitorStatus {
    match error {
        MonitorError::Paused => MonitorStatus::Paused,
        MonitorError::Unsupported => MonitorStatus::Unsupported,
        MonitorError::Failed(_) => MonitorStatus::Starting,
    }
}

fn current(sample: Sample) -> Current {
    let summary = rokan_core::collect::summary(&sample);
    let memory = sample
        .memory
        .as_ref()
        .filter(|m| m.total > 0)
        .map(|m| (m.total, m.total.saturating_sub(m.available)));
    let swap = sample
        .memory
        .as_ref()
        .filter(|m| m.swap_total > 0)
        .map(|m| (m.swap_total, m.swap_total.saturating_sub(m.swap_free)));
    let load: Vec<u32> = sample.load.map(|load| load.map(|l| (l * 100.0).round() as u32).to_vec()).unwrap_or_default();
    let interfaces: Option<Vec<MonitorRate>> = sample.net.map(|net| net.iter().map(|i| rate(&i.name, i.received, i.sent)).collect());
    let disks: Option<Vec<MonitorRate>> = sample.io.map(|io| io.iter().map(|d| rate(&d.name, d.read, d.written)).collect());
    Current {
        values: Values::from(&summary),
        cores: sample.cores.unwrap_or_default().into_iter().map(core).collect(),
        memory,
        swap,
        load,
        uptime: sample.uptime,
        interfaces: interfaces.unwrap_or_default(),
        disks: disks.unwrap_or_default(),
    }
}

fn core((id, share): (u32, f32)) -> MonitorCore {
    MonitorCore {
        id,
        permille: permille(share),
        percent_text: String::new(),
    }
}

fn two_decimals(hundredths: u32, lang: &str) -> String {
    format::decimal(format!("{}.{:02}", hundredths / 100, hundredths % 100), lang)
}

fn axis_ticks_in(top: f64, lang: &str) -> Vec<String> {
    [top, top / 2.0].map(|value| format::decimal(format!("{value:.2}"), lang)).into()
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn axis_ticks(top: f64) -> Vec<String> {
    axis_ticks_in(top, i18n::current_tag())
}

fn permille(share: f32) -> u16 {
    (share * 1000.0).round().clamp(0.0, 1000.0) as u16
}

pub(crate) fn ratio(part: u128, whole: u128) -> Option<u16> {
    (whole > 0).then(|| ((part * 1000 + whole / 2) / whole) as u16)
}

fn rate(name: &str, first: u64, second: u64) -> MonitorRate {
    MonitorRate {
        name: sanitize(name, false, NAME_CHARS),
        first,
        second,
        first_text: String::new(),
        second_text: String::new(),
    }
}

fn disk_permille(f: &Filesystem) -> Option<u16> {
    ratio(f.used.into(), u128::from(f.used) + u128::from(f.available))
}

fn filesystem(f: &Filesystem) -> MonitorFilesystem {
    MonitorFilesystem {
        path: sanitize(&f.path, false, PATH_CHARS),
        display_name: sanitize(f.display_name.as_deref().unwrap_or(&f.path), false, PATH_CHARS),
        total: f.total,
        used: f.used,
        available: f.available,
        permille: disk_permille(f),
        used_text: String::new(),
        available_text: String::new(),
        percent_text: String::new(),
        share_text: String::new(),
        level: MonitorLevel::Normal,
    }
}

pub(crate) fn now() -> u64 {
    #[cfg(test)]
    if let Some(now) = crate::testing::clock() {
        return now;
    }
    u64::try_from(jiff::Timestamp::now().as_millisecond()).unwrap_or(0)
}

#[cfg(test)]
pub(crate) mod tests;
