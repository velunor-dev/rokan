//! Reserve one slot per host before starting any async work. A remote run owns only its
//! admitted status and cancellation channels, so polling can continue while the vault is locked. A finished
//! worker releases the alert hold before waiting for the next unlocked vault commit.

use crate::app::{Core, ModelId};
use crate::format::{self, DateStyle};
use crate::hosts::Hosts;
use crate::i18n::{self, Arg, Text, t, tf};
use crate::manage::ManageStatus;
use crate::monitor::{self, LOCAL, Leased, Monitor};
use rokan_bench::{Disk, Item, NetFault, Network, Outcome, Progress, Scale, Skip, Spec, Stage};
use rokan_core::ssh::{BenchFault, BenchState as Remote, Endpoint, Line};
use rokan_core::vault::secrets::BenchResult;
use rokan_core::zone;
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Notify;
use uuid::Uuid;

#[cfg(test)]
mod tests;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum BenchAvailability {
    Ready,
    NeedsAgent,
    NeedsUpdate,
    Unsupported,
    Offline,
    Running,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum BenchItem {
    Cpu,
    Memory,
    Disk,
    Net,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum BenchStage {
    Cpu,
    CpuMulti,
    Memory,
    DiskWrite,
    DiskRead,
    DiskRandom,
    NetDown,
    NetUp,
    Latency,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct BenchOptions {
    pub cpu: bool,
    pub memory: bool,
    pub disk: bool,
    pub net: bool,
    pub dir: String,
}

impl BenchOptions {
    fn stages(&self) -> Vec<BenchStage> {
        use BenchStage::*;
        let mut stages = Vec::new();
        if self.cpu {
            stages.extend([Cpu, CpuMulti]);
        }
        if self.memory {
            stages.push(Memory);
        }
        if self.disk {
            stages.extend([DiskWrite, DiskRead, DiskRandom]);
        }
        if self.net {
            stages.extend([NetDown, NetUp, Latency]);
        }
        stages
    }

    fn spec(self) -> Spec {
        let mut items = Vec::new();
        for (selected, item) in [
            (self.cpu, Item::Cpu),
            (self.memory, Item::Memory),
            (self.disk, Item::Disk),
            (self.net, Item::Net),
        ] {
            if selected {
                items.push(item);
            }
        }
        Spec {
            items,
            dir: if self.disk { self.dir.into() } else { PathBuf::new() },
        }
    }

    pub fn can_start(&self, local: bool) -> bool {
        (self.cpu || self.memory || self.disk || self.net) && (!self.disk || dir_ok(&self.dir, local && cfg!(windows)))
    }
}

fn dir_ok(dir: &str, windows: bool) -> bool {
    dir.starts_with('/')
        || dir.starts_with("~/")
        || dir == "~"
        || (windows
            && (dir.starts_with(r"~\") || dir.starts_with(r"\\") || matches!(dir.as_bytes(), [drive, b':', b'/' | b'\\', ..] if drive.is_ascii_alphabetic())))
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn bench_can_start(options: BenchOptions) -> bool {
    options.can_start(true)
}

impl BenchStage {
    fn label(self) -> &'static str {
        match self {
            Self::Cpu => "bench-single",
            Self::CpuMulti => "bench-multi",
            Self::Memory => "bench-memory",
            Self::DiskWrite => "bench-write",
            Self::DiskRead => "bench-read",
            Self::DiskRandom => "bench-random",
            Self::NetDown => "bench-net-down",
            Self::NetUp => "bench-net-up",
            Self::Latency => "bench-latency",
        }
    }

    fn seconds(self) -> f32 {
        match self {
            Self::Memory => 2.0,
            Self::DiskWrite | Self::DiskRead => 4.5,
            Self::NetDown | Self::NetUp => 5.0,
            _ => 3.0,
        }
    }
}

#[derive(Debug, Clone)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Error))]
pub enum BenchFailure {
    Busy,
    Failed { text: String },
}

impl std::fmt::Display for BenchFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Busy => f.write_str(&t("bench-busy")),
            Self::Failed { text } => f.write_str(text),
        }
    }
}
impl std::error::Error for BenchFailure {}

fn failed() -> BenchFailure {
    BenchFailure::Failed { text: t("bench-failed") }
}

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum BenchState {
    Running { stage: BenchStage, fraction: f32, stage_text: String },
    Done { record_id: i64 },
    Cancelled,
    Failed { text: String },
}

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct BenchPhase {
    pub title: String,
    pub status: String,
    pub fraction: f32,
    pub active: bool,
}

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct BenchEntry {
    pub connection: String,
    pub state: BenchState,
    pub phases: Vec<BenchPhase>,
    pub remaining: String,
}

#[derive(Debug, Default, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct BenchSnapshot {
    pub entries: Vec<BenchEntry>,
}

#[derive(Debug, Clone)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct BenchLine {
    pub item: BenchStage,
    pub label: String,
    pub value_text: String,
    pub delta_text: Option<String>,
    pub skipped_text: Option<String>,
}

#[derive(Debug, Clone)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct BenchLatency {
    pub region_text: String,
    pub ms_text: String,
}

#[derive(Debug, Clone)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct BenchRecord {
    pub id: i64,
    pub connection: String,
    pub at: i64,
    pub version: u32,
    pub current_version: bool,
    pub configuration: String,
    pub multiplier: Option<String>,
    pub lines: Vec<BenchLine>,
    pub latency: Vec<BenchLatency>,
    pub previous: Option<i64>,
}

#[derive(Debug)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct BenchHost {
    pub id: String,
    pub name: String,
    pub detail: String,
    pub record: Option<i64>,
    pub chosen: bool,
}

#[derive(Debug, Default)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct BenchComparison {
    pub hosts: Vec<BenchHost>,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct BenchRow {
    pub label: String,
    pub values: Vec<String>,
}

#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct Bench {
    inner: Arc<Inner>,
}

struct Inner {
    core: Arc<Core>,
    hosts: Arc<Hosts>,
    monitor: Arc<Monitor>,
}

#[derive(Default)]
pub(crate) struct BenchData {
    jobs: Mutex<BTreeMap<Uuid, Job>>,
    results: Mutex<Vec<BenchResult>>,
    ready: Notify,
}

impl BenchData {
    pub(crate) fn loaded(&self, results: Vec<BenchResult>) {
        *self.results.lock().unwrap() = results;
        self.ready.notify_waiters();
    }

    pub(crate) fn clear(&self) {
        self.results.lock().unwrap().clear();
    }

    pub(crate) fn remove(&self, id: Uuid) -> bool {
        let job = self.jobs.lock().unwrap().remove(&id);
        if let Some(job) = &job {
            job.stop.cancel();
        }
        let mut results = self.results.lock().unwrap();
        let before = results.len();
        results.retain(|r| r.connection != id);
        job.is_some() || results.len() != before
    }

    pub(crate) fn running(&self, id: Uuid) -> bool {
        self.jobs
            .lock()
            .unwrap()
            .get(&id)
            .is_some_and(|job| matches!(job.state, BenchState::Running { .. }))
    }
}

struct Job {
    stages: Vec<BenchStage>,
    state: BenchState,
    stop: Arc<Stop>,
}

#[derive(Default)]
struct Stop {
    cancelled: AtomicBool,
    wake: Notify,
}

impl Stop {
    fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
        self.wake.notify_one();
    }
}

pub(crate) fn availability(status: Option<ManageStatus>) -> BenchAvailability {
    use BenchAvailability::*;
    match status {
        Some(ManageStatus::NotInstalled) => NeedsAgent,
        Some(ManageStatus::Unsupported) => Unsupported,
        Some(ManageStatus::NeedsUpdate) => NeedsUpdate,
        Some(ManageStatus::Available) => Ready,
        _ => Offline,
    }
}

impl Bench {
    pub(crate) fn new(core: Arc<Core>, hosts: Arc<Hosts>, monitor: Arc<Monitor>) -> Self {
        Self {
            inner: Arc::new(Inner { core, hosts, monitor }),
        }
    }

    pub(crate) fn close(&self) {
        for job in self.inner.core.bench.jobs.lock().unwrap().values() {
            job.stop.cancel();
        }
        self.inner.core.bench.clear();
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Bench {
    pub fn availability(&self, connection: String) -> BenchAvailability {
        use BenchAvailability::*;
        let Ok(id) = Uuid::parse_str(&connection) else { return Offline };
        if self.inner.core.admit_unlocked().is_err() {
            return Offline;
        }
        if self.inner.core.bench.running(id) {
            return Running;
        }
        if id == LOCAL {
            return Ready;
        }
        if self.inner.monitor.windows(id) {
            return Unsupported;
        }
        let Some((_, status)) = self.inner.monitor.management(id) else {
            return Offline;
        };
        if status.is_none() {
            self.inner.monitor.probe_management(id);
        }
        availability(status)
    }

    pub fn default_dir(&self, connection: String) -> String {
        let local = Uuid::parse_str(&connection) == Ok(LOCAL);
        match std::env::consts::OS {
            "windows" if local => r"~\AppData\Local\Rokan\bench",
            "macos" if local => "~/Library/Caches/Rokan/bench",
            _ => "~/.cache/rokan-bench",
        }
        .into()
    }

    pub fn options(&self, connection: String, net: bool) -> BenchOptions {
        BenchOptions {
            cpu: true,
            memory: true,
            disk: true,
            net,
            dir: self.default_dir(connection),
        }
    }

    pub async fn start(&self, connection: String, items: Vec<BenchItem>, dir: String) -> Result<(), BenchFailure> {
        let options = BenchOptions {
            cpu: items.contains(&BenchItem::Cpu),
            memory: items.contains(&BenchItem::Memory),
            disk: items.contains(&BenchItem::Disk),
            net: items.contains(&BenchItem::Net),
            dir: if dir.is_empty() { self.default_dir(connection.clone()) } else { dir },
        };
        self.start_options(connection, options).await
    }

    pub async fn start_options(&self, connection: String, options: BenchOptions) -> Result<(), BenchFailure> {
        let id = Uuid::parse_str(&connection).map_err(|_| failed())?;
        if !options.can_start(id == LOCAL) {
            return Err(failed());
        }
        let stages = options.stages();
        let mut spec = options.spec();
        match self.availability(connection.clone()) {
            BenchAvailability::Ready => {}
            BenchAvailability::Running => return Err(BenchFailure::Busy),
            _ => return Err(failed()),
        };
        if id == LOCAL
            && let Ok(rest) = spec.dir.strip_prefix("~")
        {
            spec.dir = self.inner.core.backend.home().join(rest);
        }
        if spec.items.contains(&Item::Disk) && ((id == LOCAL && !spec.dir.is_absolute()) || spec.dir.as_os_str().as_encoded_bytes().contains(&0)) {
            return Err(failed());
        }
        let stage = stages[0];
        let inner = self.inner.clone();
        let line = if id == LOCAL {
            Line(0)
        } else {
            inner.monitor.management(id).ok_or_else(failed)?.0
        };
        let stop = Arc::new(Stop::default());
        {
            let mut jobs = inner.core.bench.jobs.lock().unwrap();
            if jobs.get(&id).is_some_and(|j| matches!(j.state, BenchState::Running { .. })) {
                return Err(BenchFailure::Busy);
            }
            jobs.insert(
                id,
                Job {
                    stages,
                    state: running(stage, 0.0),
                    stop: stop.clone(),
                },
            );
        }
        inner.core.notify_only(ModelId::Monitor);
        self.inner
            .core
            .spawn(async move {
                let result = inner.begin(id, line, spec, stop).await;
                if let Err(error) = &result {
                    inner.monitor.set_benching(id, None);
                    inner.update(id, BenchState::Failed { text: error.to_string() });
                }
                result
            })
            .await
            .map_err(|_| failed())?
    }

    pub fn cancel(&self, connection: String) {
        if let Ok(id) = Uuid::parse_str(&connection)
            && let Some(job) = self.inner.core.bench.jobs.lock().unwrap().get(&id)
        {
            job.stop.cancel();
        }
    }

    pub fn snapshot(&self) -> BenchSnapshot {
        self.inner.core.snapshot(
            || BenchSnapshot {
                entries: self
                    .inner
                    .core
                    .bench
                    .jobs
                    .lock()
                    .unwrap()
                    .iter()
                    .map(|(id, job)| {
                        let (phases, remaining) = phases(&job.stages, &job.state);
                        BenchEntry {
                            connection: id.to_string(),
                            state: job.state.clone(),
                            phases,
                            remaining,
                        }
                    })
                    .collect(),
            },
            |s| s.entries.clear(),
        )
    }

    pub fn history(&self, connection: String) -> Vec<BenchRecord> {
        let Ok(id) = Uuid::parse_str(&connection) else { return Vec::new() };
        let lang = i18n::current();
        self.inner.core.snapshot(
            || {
                let results = self.inner.core.bench.results.lock().unwrap();
                let mut previous = HashMap::new();
                let mut history = Vec::new();
                for result in results.iter().rev().filter(|r| r.connection == id) {
                    let older = previous.insert(result.outcome.version, result);
                    history.push(record(result, older, &lang, false));
                }
                history.reverse();
                history
            },
            Vec::clear,
        )
    }

    pub fn compare(&self, connection: String) -> BenchComparison {
        let mut targets: Vec<_> = self.inner.hosts.command_targets().into_iter().map(|host| (host.id, host.name)).collect();
        targets.push((LOCAL.to_string(), t("bench-local")));
        self.inner.core.snapshot(
            || {
                let results = self.inner.core.bench.results.lock().unwrap();
                let latest = |id: &str| results.iter().find(|r| Uuid::parse_str(id) == Ok(r.connection));
                let mut hosts: Vec<_> = targets.into_iter().map(|(id, name)| (latest(&id), id, name)).collect();
                let version = hosts.iter().filter_map(|(r, ..)| r.map(|r| r.outcome.version)).max();
                let current = |r: &Option<&BenchResult>| r.is_some_and(|r| Some(r.outcome.version) == version);
                hosts.sort_by_key(|(result, id, _)| match result {
                    None => 4,
                    Some(_) if !current(result) => 3,
                    Some(r) if r.connection == LOCAL && *id != connection => 2,
                    Some(_) => u8::from(*id != connection),
                });
                let notes = [
                    version.map(|n| tf("ui-bench-latest", &[("version", Arg::Str(n.to_string()))])),
                    hosts.iter().any(|(r, ..)| r.is_some() && !current(r)).then(|| t("ui-bench-rerun")),
                ];
                let hosts = hosts.into_iter().enumerate().map(|(i, (result, id, name))| {
                    let record = result.filter(|_| current(&result));
                    BenchHost {
                        id,
                        name,
                        detail: match (record, result) {
                            (Some(r), _) => format::display_date(r.at, DateStyle::Collected, None),
                            (_, Some(_)) => t("ui-bench-mismatch"),
                            _ => t("ui-bench-empty"),
                        },
                        chosen: record.is_some_and(|r| i < 2 || r.connection == LOCAL),
                        record: record.map(|r| r.id),
                    }
                });
                BenchComparison {
                    hosts: hosts.collect(),
                    notes: notes.into_iter().flatten().collect(),
                }
            },
            |s| *s = BenchComparison::default(),
        )
    }

    pub fn table(&self, record_ids: Vec<i64>) -> Vec<BenchRow> {
        use BenchStage::*;
        self.inner.core.snapshot(
            || {
                let results = self.inner.core.bench.results.lock().unwrap();
                let lang = i18n::current();
                let chosen = record_ids.iter().map(|id| results.iter().find(|r| r.id == *id));
                let records: Vec<_> = chosen.map(|r| Some(record(r?, None, &lang, true))).collect();
                let stages = [Cpu, CpuMulti, Memory, DiskWrite, DiskRead, DiskRandom, NetDown, NetUp].map(|stage| {
                    let line = |r: &BenchRecord| {
                        let line = r.lines.iter().find(|line| line.item == stage)?;
                        Some(line.skipped_text.as_ref().unwrap_or(&line.value_text).clone())
                    };
                    BenchRow {
                        label: t(stage.label()),
                        values: records.iter().map(|r| r.as_ref().and_then(line).unwrap_or_else(|| "—".into())).collect(),
                    }
                });
                let (hardware, net) = stages.split_at(6);
                let net = net.iter().filter(|row| row.values.iter().any(|value| value != "—"));
                let latency = regions(records.iter().flatten()).into_iter().map(|region| BenchRow {
                    values: records
                        .iter()
                        .map(|r| latency(r.as_ref().map_or(&[], |r| &r.latency), &region).to_owned())
                        .collect(),
                    label: if region == t("bench-region-cf") {
                        t("ui-bench-latency-cf")
                    } else {
                        tf("ui-bench-latency-region", &[("region", Arg::Str(region))])
                    },
                });
                hardware.iter().chain(net).cloned().chain(latency).collect()
            },
            Vec::clear,
        )
    }

    pub fn report_text(&self, record_id: i64) -> String {
        self.reports_text(vec![record_id])
    }

    pub fn reports_text(&self, record_ids: Vec<i64>) -> String {
        self.inner.core.snapshot(
            || {
                let results = self.inner.core.bench.results.lock().unwrap();
                let lang = i18n::current();
                let selected: Vec<_> = record_ids
                    .iter()
                    .filter_map(|id| results.iter().find(|r| r.id == *id))
                    .map(|r| (r, record(r, None, &lang, false)))
                    .collect();
                let show_net = selected.iter().any(|(r, _)| r.outcome.network != Network::NotRun);
                let regions = regions(selected.iter().map(|(_, r)| r));
                let mut reports = Vec::new();
                for (result, mut record) in selected {
                    if show_net && result.outcome.network == Network::NotRun {
                        record.lines.extend(net_lines(&Network::NotRun, None, &lang));
                    }
                    let name = if result.connection == LOCAL {
                        t("bench-local")
                    } else if let Some(endpoint) = self.inner.hosts.endpoint(result.connection) {
                        let name = self.inner.hosts.known(result.connection).unwrap_or_default();
                        report_name(&name, &endpoint.host, &endpoint.user, &lang)
                    } else {
                        t("bench-host")
                    };
                    let time = format::date_time(result.at, &zone::system());
                    let mut text = format!("{} · {name}\n{time} · v{}", t("bench-title"), result.outcome.version);
                    for line in record.lines {
                        text.push_str(&format!("\n{}  {}", line.label, line.skipped_text.unwrap_or(line.value_text)));
                        if line.item == BenchStage::CpuMulti
                            && let Some(ratio) = &record.multiplier
                        {
                            text.push_str(&format!(" ({ratio})"));
                        }
                        let cpu = match line.item {
                            BenchStage::Cpu => result.outcome.cpu_single,
                            BenchStage::CpuMulti => result.outcome.cpu_multi,
                            _ => None,
                        };
                        if let Some(cpu) = cpu {
                            let parts = Text::new("bench-cpu-parts")
                                .arg("integer", Arg::Str(format::count_in(cpu.integer, &lang)))
                                .arg("deflate", Arg::Str(format::count_in(cpu.deflate, &lang)))
                                .arg("sha", Arg::Str(format::count_in(cpu.sha256, &lang)))
                                .arg("matrix", Arg::Str(format::count_in(cpu.matrix, &lang)))
                                .render(&lang);
                            text.push_str(&format!("\n  {parts}"));
                        }
                    }
                    for region in &regions {
                        text.push_str(&format!("\n{region}  {}", latency(&record.latency, region)));
                    }
                    reports.push(text);
                }
                reports.join("\n\n")
            },
            String::clear,
        )
    }
}

fn regions<'a>(records: impl Iterator<Item = &'a BenchRecord>) -> Vec<String> {
    let mut regions = Vec::new();
    for sample in records.flat_map(|r| &r.latency) {
        if !regions.contains(&sample.region_text) {
            regions.push(sample.region_text.clone());
        }
    }
    regions
}

fn latency<'a>(samples: &'a [BenchLatency], region: &str) -> &'a str {
    let sample = samples.iter().find(|row| row.region_text == region);
    sample.map_or("—", |row| &row.ms_text)
}

fn phases(stages: &[BenchStage], state: &BenchState) -> (Vec<BenchPhase>, String) {
    let BenchState::Running { stage: current, fraction, .. } = state else {
        return Default::default();
    };
    let at = stages.iter().position(|stage| stage == current).unwrap_or_default();
    let mut seconds = 0.0;
    let phases = stages.iter().enumerate().map(|(i, stage)| {
        let (fraction, status) = match i.cmp(&at) {
            std::cmp::Ordering::Less => (1.0, "ui-bench-complete"),
            std::cmp::Ordering::Equal => (*fraction, "ui-in-progress"),
            std::cmp::Ordering::Greater => (0.0, "ui-bench-wait"),
        };
        seconds += stage.seconds() * (1.0 - fraction);
        BenchPhase {
            title: t(stage.label()),
            status: t(status),
            fraction,
            active: i == at,
        }
    });
    let phases = phases.collect();
    let seconds = Arg::Str(seconds.ceil().max(1.0).to_string());
    (phases, tf("ui-bench-progress", &[("seconds", seconds)]))
}

fn running(stage: BenchStage, fraction: f32) -> BenchState {
    BenchState::Running {
        stage,
        fraction,
        stage_text: t(stage.label()),
    }
}

impl Inner {
    fn update(&self, id: Uuid, state: BenchState) {
        {
            let mut jobs = self.core.bench.jobs.lock().unwrap();
            let Some(job) = jobs.get_mut(&id) else { return };
            if job.state == state {
                return;
            }
            job.state = state;
        }
        self.core.notify_only(ModelId::Monitor);
    }

    fn progress(&self, id: Uuid, progress: Progress) {
        let stage = match progress.stage {
            Stage::Cpu => BenchStage::Cpu,
            Stage::CpuMulti => BenchStage::CpuMulti,
            Stage::Memory => BenchStage::Memory,
            Stage::DiskWrite => BenchStage::DiskWrite,
            Stage::DiskRead => BenchStage::DiskRead,
            Stage::DiskRandom => BenchStage::DiskRandom,
            Stage::NetDown => BenchStage::NetDown,
            Stage::NetUp => BenchStage::NetUp,
            Stage::Latency => BenchStage::Latency,
        };
        self.update(id, running(stage, progress.fraction));
    }

    async fn begin(self: &Arc<Self>, id: Uuid, line: Line, spec: Spec, stop: Arc<Stop>) -> Result<(), BenchFailure> {
        let generation = self.core.unlocked().ok_or_else(failed)?;
        let link = match self.monitor.lease(id) {
            Leased::Ready(lease) => lease.link,
            _ => self.core.backend.open_monitor(id, line).await.map_err(|_| failed())?,
        };
        let endpoint = link.endpoint().cloned();
        let info = link.info().await.map_err(|_| failed())?;
        if self.core.unlocked() != Some(generation) || self.core.closed.load(Ordering::SeqCst) {
            return Err(failed());
        }
        if stop.cancelled.load(Ordering::Relaxed) {
            self.monitor.set_benching(id, None);
            self.update(id, BenchState::Cancelled);
            return Ok(());
        }
        let remote = if id == LOCAL {
            None
        } else {
            if self.monitor.management(id).map(|m| m.0) != Some(line) {
                return Err(failed());
            }
            Some(self.core.backend.bench_start(line, spec.clone()).await.map_err(|err| match err {
                BenchFault::Busy => BenchFailure::Busy,
                _ => failed(),
            })?)
        };
        self.monitor.set_benching(id, Some(line));
        self.core.notify_only(ModelId::Monitor);
        let inner = self.clone();
        self.core.spawn(async move {
            let outcome = if let Some(mut remote) = remote {
                loop {
                    let current = || inner.monitor.management(id).map(|m| m.0) == Some(line);
                    let status = tokio::select! {
                        biased;
                        _ = stop.wake.notified() => None,
                        _ = async {
                            while current() {
                                tokio::time::sleep(Duration::from_millis(200)).await;
                            }
                        } => None,
                        reply = async {
                            tokio::time::sleep(Duration::from_secs(1)).await;
                            remote.status().await
                        } => Some(reply),
                    };
                    let cancelled = stop.cancelled.load(Ordering::Relaxed);
                    if cancelled || !current() || !matches!(status, Some(Ok(_))) {
                        let result = remote.cancel().await;
                        break if cancelled && result.is_ok() { Ok(None) } else { Err(failed()) };
                    }
                    match status {
                        Some(Ok(Remote::Running(progress))) => inner.progress(id, progress),
                        Some(Ok(Remote::Done(outcome))) => break Ok(Some(*outcome)),
                        Some(Ok(Remote::Cancelled)) => break Ok(None),
                        _ => break Err(failed()),
                    }
                }
            } else {
                let worker = inner.clone();
                let stop = stop.clone();
                let working = worker.core.busy.start();
                tokio::task::spawn_blocking(move || {
                    let _working = working;
                    #[cfg(not(test))]
                    let scale = Scale::FULL;
                    #[cfg(test)]
                    let scale = Scale {
                        cpu: Duration::from_millis(80),
                        memory: Duration::from_millis(80),
                        disk_bytes: 1 << 20,
                        random: Duration::from_millis(80),
                        ..Scale::FULL
                    };
                    let outcome = rokan_bench::run(&spec, &scale, &stop.cancelled, &mut |p| worker.progress(id, p));
                    if outcome.is_none() && !stop.cancelled.load(Ordering::Relaxed) {
                        Err(failed())
                    } else {
                        Ok(outcome)
                    }
                })
                .await
                .unwrap_or_else(|_| Err(failed()))
            };
            inner.monitor.set_benching(id, None);
            inner.core.notify_only(ModelId::Monitor);
            let state = match outcome {
                Ok(Some(outcome)) if !stop.cancelled.load(Ordering::Relaxed) => {
                    let result = BenchResult {
                        id: 0,
                        connection: id,
                        at: (monitor::now() / 1000) as i64,
                        outcome,
                        info,
                    };
                    inner.save(result, endpoint, &stop).await
                }
                Ok(_) => BenchState::Cancelled,
                Err(e) => BenchState::Failed { text: e.to_string() },
            };
            inner.update(id, state);
        });
        Ok(())
    }

    async fn save(&self, mut result: BenchResult, endpoint: Option<Endpoint>, stop: &Stop) -> BenchState {
        let _commit = loop {
            let ready = self.core.bench.ready.notified();
            let commit = self.core.root_commit().await;
            if stop.cancelled.load(Ordering::Relaxed) || self.core.closed.load(Ordering::SeqCst) {
                return BenchState::Cancelled;
            }
            if self.core.unlocked().is_some() {
                break commit;
            }
            drop(commit);
            tokio::select! {
                _ = ready => {}
                _ = stop.wake.notified() => return BenchState::Cancelled,
            }
        };
        let Ok(Some(record_id)) = self.core.backend.save_bench_result(result.clone(), endpoint).await else {
            return BenchState::Failed { text: t("bench-save-failed") };
        };
        result.id = record_id;
        let mut results = self.core.bench.results.lock().unwrap();
        let index = results.partition_point(|r| (r.at, r.id) > (result.at, result.id));
        results.insert(index, result);
        BenchState::Done { record_id }
    }
}

fn record(result: &BenchResult, previous: Option<&BenchResult>, lang: &str, compact: bool) -> BenchRecord {
    let info = &result.info;
    let configuration = [
        Some(crate::prompts::sanitize(&info.cpu_model, false, 64)),
        info.cores_logical
            .map(|n| Text::new("bench-logical").arg("count", Arg::Str(n.to_string())).render(lang)),
        info.memory_total.map(format::bytes),
        Some(crate::prompts::sanitize(&info.os, false, 64)),
    ]
    .into_iter()
    .flatten()
    .filter(|s| !s.is_empty())
    .collect::<Vec<_>>()
    .join(" · ");
    let multiplier = result
        .outcome
        .cpu_multi
        .zip(result.outcome.cpu_single.filter(|n| n.total > 0))
        .map(|(multi, single)| format!("{}×", decimal(multi.total as f64 / single.total as f64, lang)));
    BenchRecord {
        id: result.id,
        connection: result.connection.to_string(),
        at: result.at,
        version: result.outcome.version,
        current_version: result.outcome.version == rokan_bench::BENCH_VERSION,
        configuration,
        multiplier,
        lines: lines(&result.outcome, previous.map(|r| &r.outcome), lang, compact),
        latency: match &result.outcome.network {
            Network::Measured { latency, .. } => latency.iter().filter_map(|sample| latency_row(sample, lang)).collect(),
            _ => Vec::new(),
        },
        previous: previous.map(|r| r.id),
    }
}

fn grouped(n: f64, lang: &str) -> String {
    format::count_in(n.round_ties_even() as u64, lang)
}

fn tenths(n: f64, lang: &str) -> String {
    let n = (n * 10.0).round_ties_even() as u64;
    format!("{}.{}", format::count_in(n / 10, lang), n % 10)
}

fn decimal(n: f64, lang: &str) -> String {
    format::decimal(tenths(n, lang).trim_end_matches(".0").into(), lang)
}

fn delta(n: f64, previous: Option<f64>, lang: &str) -> Option<String> {
    previous
        .filter(|old| *old > 0.0)
        .map(|old| format::decimal(format!("{:+.1}%", (n - old) * 100.0 / old), lang))
}

fn lines(result: &Outcome, previous: Option<&Outcome>, lang: &str, compact: bool) -> Vec<BenchLine> {
    use BenchStage::*;
    let value = |r: &Outcome, item| match item {
        Cpu => r.cpu_single.map(|s| s.total as f64),
        CpuMulti => r.cpu_multi.map(|s| s.total as f64),
        Memory => r.memory_gbps,
        NetDown | NetUp | Latency => None,
        DiskWrite | DiskRead | DiskRandom => match r.disk {
            Disk::Measured {
                write_mbps,
                read_mbps,
                random_iops,
            } => Some(match item {
                DiskWrite => write_mbps,
                DiskRead => read_mbps,
                _ => random_iops,
            }),
            _ => None,
        },
    };
    let mut rows: Vec<_> = [Cpu, CpuMulti, Memory, DiskWrite, DiskRead, DiskRandom]
        .into_iter()
        .filter_map(|item| {
            let n = value(result, item)?;
            let value_text = match item {
                Cpu | CpuMulti => grouped(n, lang),
                Memory => format!("{} GB/s", decimal(n, lang)),
                DiskWrite | DiskRead => format!("{} MB/s", grouped(n, lang)),
                DiskRandom if n >= 1000.0 => format!("{}k IOPS", decimal(n / 1000.0, lang)),
                DiskRandom => format!("{} IOPS", grouped(n, lang)),
                NetDown | NetUp | Latency => return None,
            };
            Some(BenchLine {
                item,
                label: Text::new(item.label()).render(lang),
                value_text,
                delta_text: delta(n, previous.and_then(|r| value(r, item)), lang),
                skipped_text: None,
            })
        })
        .collect();
    if let Disk::Skipped(reason) = result.disk {
        let (key, short) = match reason {
            Skip::NoSpace => ("bench-skip-space", "bench-skip-space-short"),
            Skip::Memory => ("bench-skip-memory", "bench-skip-memory-short"),
            Skip::Overlay => ("bench-skip-overlay", "bench-skip-overlay-short"),
            Skip::Network => ("bench-skip-network", "bench-skip-network-short"),
            Skip::FileLimit => ("bench-skip-file-limit", "bench-skip-file-limit-short"),
            Skip::Unwritable => ("bench-skip-unwritable", "bench-skip-unwritable-short"),
        };
        rows.push(BenchLine {
            item: DiskWrite,
            label: Text::new("bench-disk").render(lang),
            value_text: String::new(),
            delta_text: None,
            skipped_text: Some(Text::new(if compact { short } else { key }).render(lang)),
        });
    }
    if result.network != Network::NotRun {
        rows.extend(net_lines(&result.network, previous.map(|r| &r.network), lang));
    }
    rows
}

fn net_lines(network: &Network, previous: Option<&Network>, lang: &str) -> [BenchLine; 2] {
    use BenchStage::{NetDown, NetUp};
    [NetDown, NetUp].map(|item| {
        let speed = |network: &Network| match network {
            Network::NotRun => (None, None),
            Network::Failed(reason) => (None, Some(*reason)),
            Network::Measured { down_mbps, down_fault, .. } if item == NetDown => (*down_mbps, *down_fault),
            Network::Measured { up_mbps, up_fault, .. } => (*up_mbps, *up_fault),
        };
        let (mbps, fault) = speed(network);
        let value_text = match (mbps, fault) {
            (Some(n), _) => format!("{} Mbps", grouped(n, lang)),
            (_, Some(reason)) => Text::new(match reason {
                NetFault::Dns => "bench-net-dns",
                NetFault::Connect => "bench-net-connect",
                NetFault::Tls => "bench-net-tls",
                NetFault::Http => "bench-net-http",
                NetFault::Timeout => "bench-net-timeout",
                NetFault::Unsupported => "bench-net-unsupported",
            })
            .render(lang),
            _ => "—".into(),
        };
        BenchLine {
            item,
            label: Text::new(item.label()).render(lang),
            value_text,
            delta_text: mbps.and_then(|n| delta(n, previous.and_then(|r| speed(r).0), lang)),
            skipped_text: None,
        }
    })
}

fn latency_row(sample: &rokan_bench::Latency, lang: &str) -> Option<BenchLatency> {
    let key = match sample.region.as_str() {
        "cf" => "bench-region-cf",
        "us-west" => "bench-region-us-west",
        "us-east" => "bench-region-us-east",
        "eu" => "bench-region-eu",
        "tokyo" => "bench-region-tokyo",
        "singapore" => "bench-region-singapore",
        "hongkong" => "bench-region-hongkong",
        "hangzhou" => "bench-region-hangzhou",
        "beijing" => "bench-region-beijing",
        "shenzhen" => "bench-region-shenzhen",
        _ => return None,
    };
    let ms_text = match sample.ms {
        Some(ms) => format!("{} ms", format::decimal(tenths(ms, lang), lang)),
        None => Text::new("bench-latency-timeout").render(lang),
    };
    Some(BenchLatency {
        region_text: Text::new(key).render(lang),
        ms_text,
    })
}

fn report_name(name: &str, host: &str, user: &str, lang: &str) -> String {
    let name = name.trim();
    if name.is_empty()
        || name.contains('@')
        || name.chars().any(char::is_control)
        || [user, host]
            .iter()
            .any(|part| !part.is_empty() && name.to_lowercase().contains(&part.to_lowercase()))
        || name
            .split(|c: char| !c.is_ascii_digit() && c != '.')
            .any(|s| s.trim_matches('.').parse::<std::net::Ipv4Addr>().is_ok())
        || name
            .split(|c: char| !c.is_ascii_hexdigit() && c != ':')
            .any(|s| s.parse::<std::net::Ipv6Addr>().is_ok() || s.split_once(':').is_some_and(|(_, rest)| rest.parse::<std::net::Ipv6Addr>().is_ok()))
    {
        Text::new("bench-host").render(lang)
    } else {
        name.into()
    }
}
