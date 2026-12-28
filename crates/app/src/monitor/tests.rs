use super::*;
use crate::app::{App, ModelId};
use crate::backend::mock::{MockAgent, MockBackend, MockMonitor, MockScenario, SHOWCASE_HOSTS, method};
use crate::backend::{AgentFault, AgentInfo, Backend, BackendError, Installed};
use crate::editor::EditorField;
use crate::prompts::{PromptKind, SudoAction};
use crate::sessions::SessionStatus;
use crate::testing::{Recorder, make, set_clock, start, until};
use MonitorLevel::{Alert, High, Normal};
use rokan_core::collect::{Cpu, CpuTimes, Disk, Filesystem, Interface, Memory, Past, Point, Reading, Summary};
use rokan_core::connections::{AuthRef, ConnectionDraft, SecretChange};
use rokan_core::ssh::{AgentArch, AgentFailure, AgentSystem, AgentTarget};
use rokan_core::ssh::{AgentProbe, AgentRun, RootAccess};
use std::cell::Cell;
use std::collections::HashMap;
use std::sync::Arc;
use tokio::task::yield_now;
use uuid::Uuid;

mod windows;

const T0: u64 = 1_800_000_000_000;
pub(crate) const A: Uuid = Uuid::from_u128(1);
const B: Uuid = Uuid::from_u128(2);
const C: Uuid = Uuid::from_u128(3);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MonitorSnapshot {
    pub enabled: bool,
    pub cpu_limit: u32,
    pub memory_limit: u32,
    pub disk_limit: u32,
    pub hosts: Vec<HostUsage>,
    pub alerts: Vec<MonitorAlert>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MonitorHistory {
    pub points: Vec<MonitorPoint>,
    pub cursor: u64,
}

impl State {
    fn history(&self, connection: &str) -> Option<&History> {
        self.histories.get(&Uuid::parse_str(connection).ok()?)
    }
}

impl Monitor {
    pub(crate) fn state(&self) -> MonitorSnapshot {
        self.snapshot(&i18n::current())
    }

    pub(crate) fn host(&self, connection: String) -> Option<HostMonitor> {
        let id = Uuid::parse_str(&connection).ok()?;
        let lang = i18n::current();
        let (host, agent, limit) = {
            let state = self.inner.lock();
            let row = state.rows.get(&id)?;
            (
                row.monitor(id, state.histories.get(&id), state.tick, &lang, state.benching.get(&id) == Some(&row.line)),
                row.agent.clone(),
                self.inner.core.settings.monitor_limits().disk,
            )
        };
        Some(self.written(host, limit, agent, &lang))
    }

    pub(crate) fn history(&self, connection: String, tier: MonitorTier) -> MonitorHistory {
        let state = self.inner.lock();
        state
            .history(&connection)
            .map_or(MonitorHistory { points: Vec::new(), cursor: 0 }, |history| MonitorHistory {
                points: history.points(tier),
                cursor: history.cursor(),
            })
    }

    pub(crate) fn since(&self, connection: String, cursor: u64) -> MonitorDelta {
        let state = self.inner.lock();
        let Some(history) = state.history(&connection) else {
            return MonitorDelta {
                points: Vec::new(),
                cursor: 0,
                reset: true,
            };
        };
        let (points, reset) = match history.since(cursor) {
            Some(points) => (points, false),
            None => (history.points(MonitorTier::Live), true),
        };
        MonitorDelta {
            points,
            cursor: history.cursor(),
            reset,
        }
    }

    pub(crate) async fn set_limits(&self, cpu: u32, memory: u32, disk: u32) -> Result<(), AppError> {
        self.change_limits(|limits| *limits = Limits { cpu, memory, disk }).await
    }

    fn snapshot(&self, lang: &str) -> MonitorSnapshot {
        let store = &self.inner.core.settings;
        let (enabled, limits, hosts, raised) = {
            let state = self.inner.lock();
            let (enabled, limits) = (store.monitor_enabled(), store.monitor_limits());
            let remote = state.rows.iter().filter(|(id, _)| **id != LOCAL);
            let hosts: Vec<super::Summary> = remote.map(|(id, row)| row.usage(*id, state.tick, lang)).collect();
            let raised = state.raised(limits);
            (enabled, limits, hosts, raised)
        };
        let alerts = self.alerts(raised, lang);
        MonitorSnapshot {
            enabled,
            cpu_limit: limits.cpu,
            memory_limit: limits.memory,
            disk_limit: limits.disk,
            hosts: hosts.into_iter().map(|summary| summary.written(lang)).collect(),
            alerts,
        }
    }
}

pub(crate) type Env = crate::testing::Env<Fixture>;

pub(crate) struct Fixture {
    pub(crate) monitor: Arc<Monitor>,
    seq: Cell<u64>,
}

pub(crate) async fn env() -> Env {
    let (app, mock, rec) = make(MockScenario::FirstRun).await;
    env_of(app, mock, rec)
}

fn env_of(app: Arc<App>, mock: Arc<MockBackend>, rec: Arc<Recorder>) -> Env {
    set_clock(T0);
    Env {
        fixture: Fixture {
            monitor: app.monitor(),
            seq: Cell::new(0),
        },
        app,
        mock,
        rec,
    }
}

impl Env {
    fn watch_local(&self) {
        self.monitor.inner.lock().local_session = true;
        self.monitor.watch_local_visible(true);
    }

    fn push(&self, hosts: &[(Uuid, u64)]) {
        self.push_on(&hosts.iter().map(|&(host, token)| (host, token, 1)).collect::<Vec<_>>());
    }

    fn push_on(&self, hosts: &[(Uuid, u64, u64)]) {
        self.seq.set(self.seq.get() + 1);
        self.monitor.sessions(self.seq.get(), watched(hosts));
    }

    fn row<T>(&self, host: Uuid, read: impl FnOnce(&Row) -> T) -> T {
        read(&self.monitor.inner.lock().rows[&host])
    }

    fn generation(&self, host: Uuid) -> u64 {
        self.row(host, |row| row.generation)
    }

    async fn live_on(&self, host: Uuid) {
        until("the collector opened", || self.row(host, |row| row.status == MonitorStatus::Live)).await;
    }

    fn calls(&self, op: &str) -> usize {
        self.mock.calls().iter().filter(|call| call.split(' ').next() == Some(op)).count()
    }

    fn calls_for(&self, op: &str, host: Uuid) -> usize {
        self.mock.calls().iter().filter(|call| **call == format!("{op} {host}")).count()
    }

    fn host(&self, host: Uuid) -> HostMonitor {
        self.monitor.host(host.to_string()).unwrap()
    }

    fn seq(&self, host: Uuid) -> u64 {
        self.monitor.host(host.to_string()).map_or(0, |h| h.seq)
    }

    fn live(&self, host: Uuid) -> Vec<MonitorPoint> {
        self.monitor.history(host.to_string(), MonitorTier::Live).points
    }

    fn notices(&self) -> usize {
        self.rec.changed().iter().filter(|model| **model == ModelId::Monitor).count()
    }

    async fn tick(&self) {
        tokio::time::advance(TICK).await;
        drain().await;
    }

    pub(crate) async fn ticks(&self, n: usize) {
        for _ in 0..n {
            self.tick().await;
        }
    }

    async fn started(&self, hosts: &[(Uuid, u64)]) {
        self.push(hosts);
        until("the collectors opened", || {
            hosts.iter().all(|(host, _)| self.row(*host, |row| row.status != MonitorStatus::Starting))
        })
        .await;
    }
}

async fn drain() {
    for _ in 0..100 {
        yield_now().await;
    }
}

fn watched(hosts: &[(Uuid, u64, u64)]) -> HashMap<Uuid, Watched> {
    hosts.iter().map(|&(host, token, line)| (host, Watched { token, line: Line(line) })).collect()
}

fn times(idle: u64, total: u64) -> CpuTimes {
    CpuTimes { idle, total }
}

fn reading(n: u64) -> Reading {
    Reading {
        gpu: None,
        uptime: Some(10_000 + 100 * n),
        cpu: Some(Cpu {
            all: times(75 * n, 100 * n),
            cores: vec![(0, times(50 * n, 100 * n))],
        }),
        memory: Some(Memory {
            total: 1000,
            available: 400,
            swap_total: 0,
            swap_free: 0,
        }),
        load: Some([0.5, 0.25, 0.125]),
        net: Some(vec![Interface {
            name: "eth0".into(),
            received: 1000 * n,
            sent: 100 * n,
        }]),
        io: None,
    }
}

fn script(slow: bool) -> MockMonitor {
    MockMonitor::Script {
        readings: (0..1000).map(reading).collect(),
        slow,
    }
}

pub(crate) fn filesystem(path: &str, total: u64, used: u64, available: u64) -> Filesystem {
    Filesystem {
        display_name: None,
        path: path.into(),
        total,
        used,
        available,
    }
}

#[tokio::test(start_paused = true)]
async fn full_mounts_overflow_past_32_is_marked_and_cleared() {
    let env = env().await;
    env.push(&[(A, 1)]);
    let mut serials = 0;
    let mounts = |start: usize, used: u64| (start..start + 40).map(|i| filesystem(&format!("/{i}"), 100, used, 100 - used)).collect();
    {
        let mut state = env.monitor.inner.lock();
        let row = state.rows.get_mut(&A).unwrap();
        for start in [0, 20, 40] {
            row.filesystems = mounts(start, 99);
            assert!(!row.judge_disks(90, &mut serials));
            assert_eq!(row.full_mounts.len(), 32);
        }
        row.filesystems = mounts(0, 20);
        assert!(!row.judge_disks(90, &mut serials));
        assert!(row.disk.alert.is_none());
        row.filesystems = vec![filesystem("/next", 100, 99, 1)];
        assert!(!row.judge_disks(90, &mut serials));
        assert_eq!(row.disk.alert, Some(2));
        row.filesystems = vec![filesystem("/next", 100, 20, 80)];
        assert!(row.judge_disks(90, &mut serials));
        row.filesystems = mounts(0, 99);
        row.judge_disks(90, &mut serials);
    }
    env.push_on(&[(A, 1, 2)]);
    assert!(env.row(A, |row| row.full_mounts.is_empty()));
    env.push(&[]);
    assert!(env.monitor.inner.lock().rows.is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_host_is_sampled_every_tick() {
    let env = env().await;
    env.mock.set_monitor(A, script(false));
    env.started(&[(A, 1)]).await;
    let mut seqs = Vec::new();
    for _ in 0..4 {
        env.tick().await;
        seqs.push(env.seq(A));
    }
    assert_eq!(seqs, [1, 2, 3, 4]);
    let state = env.monitor.state();
    assert!(state.enabled);
    assert_eq!(state.hosts.len(), 1);
    assert_eq!(
        (state.hosts[0].connection.as_str(), state.hosts[0].status),
        (A.to_string().as_str(), MonitorStatus::Live)
    );
    assert_eq!(state.hosts[0].cpu, Some(250));
    assert!(state.alerts.is_empty());
    assert_eq!(env.calls(method::OPEN_MONITOR), 1);
}

fn cpu(all: CpuTimes, cores: Vec<(u32, CpuTimes)>) -> Option<Cpu> {
    Some(Cpu { all, cores })
}

fn interface(name: &str, received: u64, sent: u64) -> Interface {
    Interface {
        name: name.into(),
        received,
        sent,
    }
}

fn disk(name: &str, read: u64, written: u64) -> Disk {
    Disk {
        name: name.into(),
        read,
        written,
    }
}

fn memory(total: u64, available: u64, swap_total: u64, swap_free: u64) -> Option<Memory> {
    Some(Memory {
        total,
        available,
        swap_total,
        swap_free,
    })
}

fn rate(name: &str, first: u64, second: u64) -> MonitorRate {
    MonitorRate {
        name: name.into(),
        first,
        second,
        first_text: format::rate(first),
        second_text: format::rate(second),
    }
}

#[tokio::test(start_paused = true)]
async fn values_are_converted() {
    let env = env().await;
    let long = format!("\u{1b}{}", "x".repeat(100));
    let first = Reading {
        gpu: None,
        uptime: Some(1000),
        cpu: cpu(times(0, 0), vec![(0, times(0, 0)), (1, times(0, 0)), (3, times(0, 0))]),
        memory: memory(8000, 2001, 3000, 1999),
        load: Some([1.25, 0.5, 0.125]),
        net: Some(vec![interface("eth0", 0, 0), interface("docker0", 0, 0), interface(&long, 0, 0)]),
        io: Some(vec![disk("sda", 0, 0), disk("nv\tme0n1", 0, 0)]),
    };
    let second = Reading {
        uptime: Some(1100),
        cpu: cpu(times(750, 1000), vec![(0, times(50, 100)), (1, times(200, 300)), (3, times(100, 300))]),
        net: Some(vec![interface("eth0", 1000, 500), interface("docker0", 9000, 9000), interface(&long, 3000, 0)]),
        io: Some(vec![disk("sda", 4096, 8192), disk("nv\tme0n1", 1024, 0)]),
        ..first.clone()
    };
    env.mock.set_monitor(
        A,
        MockMonitor::Script {
            readings: vec![first.clone(), second.clone()],
            slow: false,
        },
    );
    let empty = |reading: &Reading| Reading {
        memory: memory(0, 0, 0, 0),
        net: None,
        ..reading.clone()
    };
    env.mock.set_monitor(
        B,
        MockMonitor::Script {
            readings: vec![empty(&first), empty(&second)],
            slow: false,
        },
    );
    let half = u64::MAX / 2 + 1;
    let odd = Reading {
        memory: memory(1000, 2000, 100, 500),
        net: Some(vec![interface("a", 0, 0), interface("b", 0, 0)]),
        ..first.clone()
    };
    let overflowing = Reading {
        uptime: Some(1100),
        net: Some(vec![interface("a", half, 0), interface("b", half, 0)]),
        ..odd.clone()
    };
    env.mock.set_monitor(
        C,
        MockMonitor::Script {
            readings: vec![odd, overflowing],
            slow: false,
        },
    );
    env.started(&[(A, 1), (B, 1), (C, 1)]).await;
    env.ticks(2).await;

    let a = env.host(A);
    assert_eq!(a.seq, 2);
    assert_eq!((a.usage.cpu, a.usage.memory), (Some(250), Some(750)));
    assert_eq!(
        a.cores.iter().map(|c| (c.id, c.permille, c.percent_text.as_str())).collect::<Vec<_>>(),
        [(0, 500, "50%"), (1, 333, "33%"), (3, 667, "67%")]
    );
    assert_eq!((a.memory_total, a.memory_used), (Some(8000), Some(5999)));
    assert_eq!((a.swap, a.swap_total, a.swap_used), (Some(334), Some(3000), Some(1001)));
    assert_eq!(a.load, [125, 50, 13]);
    assert_eq!(a.uptime, Some(11));
    assert_eq!((a.rx, a.tx, a.read, a.written), (Some(4000), Some(500), Some(5120), Some(8192)));
    assert_eq!(a.interfaces, [rate(&"x".repeat(64), 3000, 0), rate("eth0", 1000, 500)]);
    assert_eq!(a.virtual_interfaces, [rate("docker0", 9000, 9000)]);
    assert_eq!(a.disks, [rate("sda", 4096, 8192), rate("nvme0n1", 1024, 0)]);
    let text = &a.text;
    assert_eq!(text.cpu, "25%");
    assert_eq!((text.memory.as_str(), text.swap.as_str()), ("5.9 / 7.8 KB", "1.0 / 2.9 KB"));
    assert_eq!((text.load.as_str(), text.uptime.as_str()), ("1.25 0.50 0.13", "11s"));
    assert_eq!([&text.rx, &text.tx, &text.read, &text.written], ["3.9 KB/s", "500 B/s", "5.0 KB/s", "8.0 KB/s"]);
    let point = env.live(A).pop().unwrap();
    assert_eq!(
        (point.cpu, point.memory, point.swap, point.load, point.rx, point.tx, point.read, point.written),
        (Some(250), Some(750), Some(334), Some(125), Some(4000), Some(500), Some(5120), Some(8192))
    );

    let b = env.host(B);
    assert_eq!((b.usage.memory, b.memory_total, b.memory_used), (None, None, None));
    assert_eq!((b.swap, b.swap_total, b.swap_used), (None, None, None));
    assert_eq!((b.rx, b.tx), (None, None));
    assert!(b.interfaces.is_empty());
    assert_eq!(b.usage.cpu, Some(250));
    assert_eq!([&b.text.memory, &b.text.swap, &b.text.rx, &b.text.tx], [""; 4]);

    let c = env.host(C);
    assert_eq!((c.usage.memory, c.memory_total, c.memory_used), (Some(0), Some(1000), Some(0)));
    assert_eq!((c.swap, c.swap_used), (Some(0), Some(0)));
    assert_eq!((c.rx, c.tx), (Some(u64::MAX), Some(0)));
}

#[tokio::test(start_paused = true)]
async fn panel_waits_for_the_first_sample_and_capacity_on_each_line() {
    let env = env().await;
    let disks = env.mock.gate(method::MONITOR_DISKS, 1);
    env.started(&[(A, 1)]).await;
    assert_eq!(env.monitor.state().hosts[0].status, MonitorStatus::Live);
    assert_eq!(env.host(A).usage.status, MonitorStatus::Starting);
    assert_eq!(env.host(A).text.status, "Reading…");
    env.tick().await;
    assert!(env.monitor.state().hosts[0].memory.is_some());
    assert_eq!(env.host(A).text.status, "Reading…");
    disks.release();
    drain().await;
    assert_eq!(env.host(A).text.status, "");
    let refresh = env.mock.gate(method::MONITOR_DISKS, 2);
    env.monitor.claim(MonitorSlot::Dock, "panel".into(), Some(A.to_string()));
    env.monitor.retry_for(MonitorSlot::Pin, "disk".into(), A.to_string());
    assert!(env.row(A, |r| r.querying.is_none()));
    env.monitor.retry_for(MonitorSlot::Dock, "disk".into(), A.to_string());
    env.tick().await;
    assert_eq!(env.host(A).text.status, "");
    refresh.release();
    let sample = env.mock.gate(method::MONITOR_SAMPLE, 3);
    env.push_on(&[(A, 1, 2)]);
    env.ticks(2).await;
    assert!(!env.host(A).filesystems.is_empty());
    assert_eq!(env.host(A).text.status, "Reading…");
    sample.release();
    drain().await;
    assert_eq!(env.host(A).text.status, "");
}

#[tokio::test(start_paused = true)]
async fn panel_shows_a_failed_first_capacity_query() {
    let env = env().await;
    env.mock.set_monitor(A, script(true));
    env.mock.fail_next(method::MONITOR_DISKS, BackendError::Unavailable);
    env.started(&[(A, 1)]).await;
    env.tick().await;
    assert_eq!(env.host(A).text.status, "Reading…");
    env.tick().await;
    let host = env.host(A);
    assert_eq!(host.text.status, "Every 5 s");
    assert!(host.items.iter().any(|item| item.id == "disk" && item.failed_at.is_some()));
}

#[tokio::test(start_paused = true)]
async fn panel_stops_waiting_for_a_stuck_first_read() {
    for (method, item) in [(method::MONITOR_DISKS, "disk"), (method::MONITOR_SAMPLE, "host")] {
        let env = env().await;
        let gate = env.mock.gate(method, 1);
        env.started(&[(A, 1)]).await;
        env.ticks(21).await;
        assert!(env.host(A).items.iter().any(|i| i.id == item && i.failed_at.is_some()));
        assert_eq!(!env.monitor.state().hosts[0].failure.is_empty(), item == "host");
        assert_eq!(env.monitor.state().hosts[0].status, MonitorStatus::Live);
        gate.release();
        drain().await;
        assert!(env.host(A).items.iter().all(|i| i.id != item || i.failed_at.is_none()));
        assert!(env.host(A).usage.disk.is_some() && env.host(A).usage.memory.is_some());
    }
}

#[tokio::test(start_paused = true)]
async fn capacity_is_asked_after_opening_and_every_minute() {
    let env = env().await;
    let long = format!("/{}", "p".repeat(300));
    env.mock.set_filesystems(
        A,
        Some(vec![
            filesystem("/", 100, 50, 50),
            filesystem("/da\u{7}ta", 1000, 900, 100),
            filesystem("/empty", 0, 0, 0),
            filesystem(&long, 10, 1, 9),
        ]),
    );
    env.started(&[(A, 1)]).await;
    assert_eq!(env.calls(method::MONITOR_DISKS), 0);
    env.tick().await;
    assert_eq!((env.calls(method::MONITOR_SAMPLE), env.calls(method::MONITOR_DISKS)), (1, 1));
    let a = env.host(A);
    let summary: Vec<(String, u64, u64, u64, Option<u16>)> = a
        .filesystems
        .iter()
        .map(|f| (f.path.clone(), f.total, f.used, f.available, f.permille))
        .collect();
    assert_eq!(
        summary,
        [
            ("/".into(), 100, 50, 50, Some(500)),
            ("/data".into(), 1000, 900, 100, Some(900)),
            ("/empty".into(), 0, 0, 0, None),
            (long[..256].to_owned(), 10, 1, 9, Some(100)),
        ]
    );
    assert_eq!(a.usage.disk, Some(900));
    env.ticks(59).await;
    assert_eq!(env.calls(method::MONITOR_DISKS), 1);
    env.tick().await;
    assert_eq!(env.calls(method::MONITOR_DISKS), 2);
}

#[tokio::test(start_paused = true)]
async fn a_host_without_capacity_keeps_its_readings() {
    let env = env().await;
    env.mock.set_filesystems(A, None);
    env.started(&[(A, 1)]).await;
    env.ticks(3).await;
    let a = env.host(A);
    assert!(a.filesystems.is_empty());
    assert_eq!(a.usage.disk, None);
    assert_eq!(a.seq, 3);
    assert_eq!((env.calls(method::OPEN_MONITOR), env.mock.monitors_dropped()), (1, 0));
}

#[test]
fn remote_error_details_are_bounded_and_control_free() {
    use rokan_core::ssh::{FileError, SftpError};
    let message = format!("denied\n\u{202e}{}", "x".repeat(600));
    let error = MonitorError::Failed(BackendError::File(FileError::Remote(SftpError::Failure(message))));
    let failure = Failure::from(&error);
    assert_eq!(failure.detail, format!("denied{}", "x".repeat(506)));
}

#[tokio::test(start_paused = true)]
async fn a_failed_capacity_query_keeps_the_last_values() {
    let env = env().await;
    env.mock.set_filesystems(A, Some(vec![filesystem("/", 100, 50, 50)]));
    env.started(&[(A, 1)]).await;
    env.tick().await;
    let before = env.host(A).filesystems;
    assert_eq!(before.len(), 1);
    env.mock.fail_next(method::MONITOR_DISKS, BackendError::Unavailable);
    env.ticks(60).await;
    assert_eq!(env.calls(method::MONITOR_DISKS), 2);
    let a = env.host(A);
    assert_eq!(a.filesystems, before);
    assert_eq!(a.usage.disk, Some(500));
    assert_eq!(a.seq, 61);
    let disk = a.items.iter().find(|item| item.id == "disk").unwrap();
    assert!(disk.failed_at.is_some() && !disk.reason.is_empty());
    assert_eq!(disk.detail, "Unavailable");
    assert!(a.items.iter().filter(|item| item.id != "disk").all(|item| item.failed_at.is_none()));
    env.monitor.claim(MonitorSlot::Dock, "panel".into(), Some(A.to_string()));
    env.monitor.retry_for(MonitorSlot::Dock, "disk".into(), A.to_string());
    drain().await;
    assert_eq!(env.calls(method::MONITOR_DISKS), 3);
    assert!(env.host(A).items.iter().all(|item| item.failed_at.is_none()));
    assert_eq!((env.calls(method::OPEN_MONITOR), env.mock.monitors_dropped()), (1, 0));
}

#[tokio::test(start_paused = true)]
async fn a_slow_host_is_sampled_every_five_ticks() {
    let env = env().await;
    env.mock.set_monitor(A, script(true));
    env.started(&[(A, 1)]).await;
    assert_eq!(env.monitor.state().hosts[0].status, MonitorStatus::Slow);
    env.ticks(20).await;
    assert_eq!(env.calls(method::MONITOR_SAMPLE), 4);
    let live = env.live(A);
    assert_eq!(live.len(), 4);
    assert!(live.windows(2).all(|w| w[1].at - w[0].at == 5000 && !w[1].gap), "{live:?}");
    let usage = env.host(A).usage;
    assert_eq!((usage.status, usage.note.as_str()), (MonitorStatus::Slow, "Every 5 s"));
}

#[tokio::test(start_paused = true)]
async fn missing_cpu_is_distinct_from_the_first_delta_and_does_not_fail_memory() {
    let env = env().await;
    let mut missing = reading(2);
    missing.cpu = None;
    env.mock.set_monitor(A, scripted(vec![reading(1), missing, reading(3)]));
    env.started(&[(A, 1)]).await;
    env.tick().await;
    let first = env.host(A);
    assert_eq!(first.usage.cpu, None);
    assert!(first.items.iter().any(|i| i.id == "cpu" && i.failed_at.is_none()));
    env.tick().await;
    let next = env.host(A);
    assert!(next.items.iter().any(|i| i.id == "cpu" && i.failed_at.is_some()));
    assert!(next.items.iter().any(|i| i.id == "memory" && i.failed_at.is_none()));
    env.monitor.claim(MonitorSlot::Dock, "panel".into(), Some(A.to_string()));
    env.monitor.retry_for(MonitorSlot::Dock, "cpu".into(), A.to_string());
    drain().await;
    assert!(env.host(A).items.iter().any(|i| i.id == "cpu" && i.failed_at.is_none()));
}

#[tokio::test(start_paused = true)]
async fn a_late_reading_inside_the_grace_period_does_not_split_the_line() {
    let env = env().await;
    env.mock.set_monitor(A, script(false));
    let gate = env.mock.gate(method::MONITOR_SAMPLE, 3);
    let next = env.mock.gate(method::MONITOR_SAMPLE, 4);
    env.started(&[(A, 1)]).await;
    env.ticks(4).await;
    tokio::time::advance(Duration::from_millis(800)).await;
    gate.release();
    drain().await;
    let live = env.live(A);
    assert_eq!(live[2].at - live[1].at, 2800);
    assert!(!live[2].gap);
    assert!(next.reached());
    env.ticks(4).await;
    assert!(!env.host(A).usage.stale);
    next.release();
}

#[tokio::test(start_paused = true)]
async fn continuous_delayed_samples_stay_fresh_until_the_link_stalls() {
    let env = env().await;
    env.mock.set_monitor(A, script(false));
    env.mock.set_latency(A, Duration::from_millis(230));
    let gates: Vec<_> = (1..=24).map(|n| env.mock.gate(method::MONITOR_SAMPLE, n)).collect();
    env.started(&[(A, 1)]).await;
    env.tick().await;
    let mut elapsed = 0;
    let mut next = 0;
    let mut stale = Vec::new();
    for step in 1..=300 {
        if gates[next].reached() {
            elapsed += 1;
        }
        tokio::time::advance(Duration::from_millis(100)).await;
        drain().await;
        if elapsed == 14 {
            gates[next].release();
            next += 1;
            elapsed = 0;
            drain().await;
        }
        let host = env.host(A);
        if next >= 2 {
            assert!(!host.items.iter().any(|item| item.updating), "a healthy sample still shows a spinner at {step}");
        }
        if host.usage.stale || host.items.iter().any(|item| item.stale_seconds != 0) {
            stale.push(step);
        }
    }
    let live = env.live(A);
    assert!(stale.is_empty(), "stale at {stale:?}");
    assert_eq!(env.host(A).usage.latency, Some(230));
    assert_eq!(live.len(), 21);
    assert!(live.windows(2).all(|w| w[1].at - w[0].at == 1400 && !w[1].gap && w[1].cpu.is_some()));
    assert!(gates[next].reached());
    let mut ages = Vec::new();
    for _ in 0..5 {
        let before = env.notices();
        env.tick().await;
        let host = env.host(A);
        let age = host.items.iter().find(|i| i.id == "cpu").unwrap().stale_seconds;
        assert_eq!(host.usage.stale, age > 0);
        if age > 0 {
            assert_eq!(env.notices() - before, 1);
            ages.push(age);
        }
    }
    assert_eq!(ages, [4, 5, 6]);
    assert_eq!(env.calls(method::MONITOR_SAMPLE), next + 1);
    gates[next].release();
    drain().await;
    assert!(env.host(A).items.iter().all(|i| i.stale_seconds == 0));
    assert!(env.live(A).last().unwrap().gap);
}

#[tokio::test(start_paused = true)]
async fn a_sample_in_flight_is_not_doubled() {
    let env = env().await;
    env.mock.set_monitor(A, script(false));
    let gate = env.mock.gate(method::MONITOR_SAMPLE, 3);
    env.started(&[(A, 1)]).await;
    env.ticks(3).await;
    assert_eq!(env.calls(method::MONITOR_SAMPLE), 3);
    assert_eq!(env.seq(A), 2);
    let before = env.live(A).pop().unwrap();
    assert!(env.host(A).items.iter().all(|i| !i.updating && i.stale_seconds == 0));
    env.tick().await;
    let held = env.host(A);
    let cpu = held.items.iter().find(|i| i.id == "cpu").unwrap();
    assert!(cpu.updating && cpu.stale_seconds == 0);
    assert!(!env.monitor.state().hosts[0].stale);
    assert!(held.items.iter().any(|i| i.id == "disk" && i.stale_seconds == 0 && !i.updating));
    env.ticks(4).await;
    assert_eq!(env.calls(method::MONITOR_SAMPLE), 3);
    gate.release();
    until("the held sample was written", || env.seq(A) == 3).await;
    let after = env.live(A).pop().unwrap();
    assert_eq!(after.at - before.at, 6000);
    assert!(after.gap);
    env.ticks(3).await;
    assert_eq!(env.calls(method::MONITOR_SAMPLE), 6);
}

#[tokio::test(start_paused = true)]
async fn a_stuck_host_does_not_hold_the_others() {
    let env = env().await;
    let _gate = env.mock.gate(method::MONITOR_SAMPLE, 1);
    env.started(&[(A, 1), (B, 1)]).await;
    env.ticks(4).await;
    assert_eq!(env.calls_for(method::MONITOR_SAMPLE, A), 1);
    assert_eq!((env.seq(A), env.seq(B)), (0, 4));
}

#[tokio::test(start_paused = true)]
async fn a_host_that_leaves_drops_its_work() {
    for op in [method::OPEN_MONITOR, method::MONITOR_SAMPLE, method::MONITOR_DISKS] {
        let env = env().await;
        let ordinal = if op == method::MONITOR_SAMPLE { 3 } else { 1 };
        let gate = env.mock.gate(op, ordinal);
        env.push(&[(A, 1)]);
        drain().await;
        env.ticks(3).await;
        assert_eq!(env.calls(op), ordinal as usize, "{op}");
        let points = env.live(A).len();
        let dropped = env.mock.monitors_dropped();
        env.push(&[]);
        assert!(env.monitor.state().hosts.is_empty(), "{op}");
        assert!(env.monitor.host(A.to_string()).is_none(), "{op}");
        until("the held call was dropped", || env.mock.dropped(op) == 1).await;
        let linked = usize::from(op != method::OPEN_MONITOR);
        assert_eq!(env.mock.monitors_dropped(), dropped + linked, "{op}");
        assert_eq!(env.live(A).len(), points, "{op}");
        let expected = match op {
            method::OPEN_MONITOR => 0,
            method::MONITOR_SAMPLE => 2,
            _ => 3,
        };
        assert_eq!(points, expected, "{op}");
        gate.release();
        let calls = env.mock.calls().len();
        env.ticks(10).await;
        assert_eq!(env.mock.calls().len(), calls, "{op}");
        assert_eq!(env.live(A).len(), points, "{op}");
        assert!(env.monitor.host(A.to_string()).is_none(), "{op}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_missed_departure_shows_as_a_new_token() {
    let env = env().await;
    env.started(&[(A, 1)]).await;
    env.ticks(3).await;
    env.push(&[(A, 2)]);
    until("the old link was dropped", || env.mock.monitors_dropped() == 1).await;
    env.tick().await;
    assert_eq!(env.calls(method::OPEN_MONITOR), 2);
    let seq = env.seq(A);
    env.tick().await;
    let a = env.host(A);
    assert_eq!(a.seq, seq + 1);
    assert_eq!(a.usage.cpu, None);
    assert!(a.usage.memory.is_some());
    assert!(env.live(A).pop().unwrap().gap);
    env.tick().await;
    assert!(env.host(A).usage.cpu.is_some());
    assert!(!env.live(A).pop().unwrap().gap);
}

#[tokio::test(start_paused = true)]
async fn an_old_push_is_ignored() {
    let env = env().await;
    env.monitor.sessions(5, watched(&[(A, 1, 1)]));
    env.monitor.sessions(4, HashMap::new());
    assert_eq!(env.monitor.state().hosts.len(), 1);
    env.tick().await;
    assert!(env.monitor.host(A.to_string()).is_some());
    env.monitor.sessions(3, watched(&[(A, 1, 2)]));
    assert_eq!(env.row(A, |row| row.line), Line(1));
}

#[tokio::test(start_paused = true)]
async fn a_new_line_under_the_same_token_starts_over() {
    let env = env().await;
    env.limits(90, 90, 90).await;
    env.mock.set_monitor(A, scripted(cpus(&[950; 200])));
    env.push_on(&[(A, 1, 1)]);
    env.live_on(A).await;
    env.ticks(62).await;
    assert!(env.host(A).usage.cpu.is_some());
    assert_eq!(env.alerts().len(), 1);
    let (generation, dropped, opened) = (env.generation(A), env.mock.monitors_dropped(), env.calls(method::OPEN_MONITOR));
    env.push_on(&[(A, 1, 2)]);
    assert_eq!(env.host(A).usage.status, MonitorStatus::Starting);
    assert!(env.alerts().is_empty());
    assert!(!env.monitor.holds(A, generation));
    assert_eq!(env.row(A, |row| row.token), 1);
    until("the old link was dropped", || env.mock.monitors_dropped() == dropped + 1).await;
    env.tick().await;
    assert_eq!(env.calls(method::OPEN_MONITOR), opened + 1);
    assert_eq!(env.mock.monitor_lines().last(), Some(&(A, Line(2))));
    let seq = env.seq(A);
    env.tick().await;
    assert_eq!(env.seq(A), seq + 1);
    assert!(env.live(A).pop().unwrap().gap);
}

#[tokio::test(start_paused = true)]
async fn an_unsupported_host_is_tried_again_on_a_new_line() {
    let env = env().await;
    env.mock.set_monitor(A, MockMonitor::Unsupported);
    env.push_on(&[(A, 1, 1)]);
    until("the open was refused", || env.row(A, |row| row.status == MonitorStatus::Unsupported)).await;
    env.ticks(10).await;
    assert_eq!(env.calls(method::OPEN_MONITOR), 1);
    env.mock.set_monitor(A, MockMonitor::Demo);
    env.push_on(&[(A, 1, 2)]);
    env.tick().await;
    assert_eq!(env.calls(method::OPEN_MONITOR), 2);
    assert_eq!(env.monitor.state().hosts[0].status, MonitorStatus::Live);
}

#[tokio::test(start_paused = true)]
async fn the_same_line_pushed_again_changes_nothing() {
    let env = env().await;
    env.push_on(&[(A, 1, 1)]);
    env.live_on(A).await;
    let (generation, opened, notices) = (env.generation(A), env.calls(method::OPEN_MONITOR), env.notices());
    env.push_on(&[(A, 1, 1)]);
    assert_eq!((env.calls(method::OPEN_MONITOR), env.notices()), (opened, notices));
    assert!(env.monitor.holds(A, generation));
    env.ticks(3).await;
    assert_eq!(env.calls(method::OPEN_MONITOR), opened);
    assert!(env.monitor.holds(A, generation));
}

#[test]
fn open_failure_changes_ignore_time_but_include_reason_and_detail() {
    let mut previous = Failure::from(&MonitorError::Paused);
    let failure = Failure::from(&MonitorError::Paused);
    previous.at = failure.at + 1;
    assert!(failure.changed(None));
    assert!(!failure.changed(Some(&previous)));
    previous.detail.clear();
    assert!(failure.changed(Some(&previous)));
    previous.detail.clone_from(&failure.detail);
    previous.reason = Text::new("monitor-status-unsupported");
    assert!(failure.changed(Some(&previous)));
}

#[tokio::test(start_paused = true)]
async fn paused_waits_five_ticks() {
    let env = env().await;
    env.mock.set_filesystems(A, Some(vec![filesystem("/", 100, 60, 40)]));
    env.mock.set_monitor(A, MockMonitor::Paused);
    env.push(&[(A, 1)]);
    until("the first open", || env.calls(method::OPEN_MONITOR) == 1).await;
    drain().await;
    assert_eq!(env.host(A).usage.status, MonitorStatus::Paused);
    env.ticks(4).await;
    assert_eq!(env.calls(method::OPEN_MONITOR), 1);
    env.tick().await;
    assert_eq!(env.calls(method::OPEN_MONITOR), 2);
    env.ticks(4).await;
    assert_eq!(env.calls(method::OPEN_MONITOR), 2);
    env.mock.set_monitor(A, MockMonitor::Demo);
    env.tick().await;
    assert_eq!(env.calls(method::OPEN_MONITOR), 3);
    assert_eq!(env.monitor.state().hosts[0].status, MonitorStatus::Live);

    env.tick().await;
    assert_eq!(env.seq(A), 1);
    let live = env.monitor.summary();
    assert!(env.monitor.available_space(A.to_string(), "/".into()).is_some());
    env.mock.set_monitor(A, MockMonitor::Paused);
    env.tick().await;
    assert_eq!(env.host(A).usage.status, MonitorStatus::Paused);
    assert_eq!(env.host(A).usage.cpu, None);
    let paused = env.monitor.summary();
    assert!(paused.agent_version > live.agent_version && paused.space_version > live.space_version);
    assert!(env.monitor.available_space(A.to_string(), "/".into()).is_none());
    let notices = env.notices();
    env.mock.set_monitor(A, MockMonitor::Demo);
    env.ticks(4).await;
    assert_eq!(env.calls(method::OPEN_MONITOR), 3);
    env.tick().await;
    assert_eq!(env.calls(method::OPEN_MONITOR), 4);
    assert_eq!(env.monitor.state().hosts[0].status, MonitorStatus::Live);
    assert!(env.monitor.summary().agent_version > paused.agent_version);
    assert!(env.notices() > notices);
}

#[tokio::test(start_paused = true)]
async fn unsupported_is_not_tried_again() {
    let env = env().await;
    env.mock.set_monitor(A, MockMonitor::Unsupported);
    env.started(&[(A, 1)]).await;
    env.ticks(20).await;
    assert_eq!(env.host(A).usage.status, MonitorStatus::Unsupported);
    assert_eq!(env.calls(method::OPEN_MONITOR), 1);
    assert_eq!(env.monitor.state().hosts[0].status, MonitorStatus::Unsupported);
    env.push(&[(A, 2)]);
    env.tick().await;
    assert_eq!(env.calls(method::OPEN_MONITOR), 2);
    env.ticks(5).await;
    assert_eq!(env.calls(method::OPEN_MONITOR), 2);
}

#[tokio::test(start_paused = true)]
async fn a_failure_waits_five_ticks() {
    let env = env().await;
    env.started(&[(A, 1)]).await;
    env.ticks(3).await;
    assert!(env.host(A).usage.cpu.is_some());
    env.mock.fail_next(method::MONITOR_SAMPLE, BackendError::Unavailable);
    env.tick().await;
    let a = env.host(A);
    assert_eq!(a.usage.status, MonitorStatus::Starting);
    assert_eq!((a.usage.cpu, a.usage.memory, a.memory_total, a.uptime), (None, None, None, None));
    assert!(a.cores.is_empty() && a.filesystems.is_empty() && a.load.is_empty());
    env.ticks(4).await;
    assert_eq!(env.calls(method::OPEN_MONITOR), 1);
    env.tick().await;
    assert_eq!(env.calls(method::OPEN_MONITOR), 2);
    assert_eq!(env.monitor.state().hosts[0].status, MonitorStatus::Live);
}

#[tokio::test(start_paused = true)]
async fn the_switch_stops_and_resumes() {
    let env = env().await;
    env.started(&[(A, 1)]).await;
    env.ticks(3).await;
    let points = env.live(A).len();
    env.monitor.set_enabled(false).await.unwrap();
    let state = env.monitor.state();
    assert!(!state.enabled);
    assert!(state.hosts.is_empty());
    assert!(env.monitor.host(A.to_string()).is_none());
    until("the link was dropped", || env.mock.monitors_dropped() == 1).await;
    let calls = env.mock.calls().len();
    env.ticks(5).await;
    assert_eq!(env.mock.calls().len(), calls);
    assert_eq!(env.live(A).len(), points);
    assert!(!env.app.core.settings.monitor_enabled());

    env.monitor.set_enabled(true).await.unwrap();
    until("reopened", || env.calls(method::OPEN_MONITOR) == 2).await;
    assert!(env.monitor.state().enabled);
    assert_eq!(env.monitor.state().hosts.len(), 1);

    env.monitor.set_limits(95, 0, 150).await.unwrap();
    let state = env.monitor.state();
    assert_eq!((state.cpu_limit, state.memory_limit, state.disk_limit), (95, 0, 99));
    let limits = env.app.core.settings.monitor_limits();
    assert_eq!((limits.cpu, limits.memory, limits.disk), (95, 0, 99));
}

#[tokio::test(start_paused = true)]
async fn a_persisted_off_switch_is_honoured() {
    let mock = MockBackend::new(MockScenario::FirstRun);
    mock.set_settings(Some(serde_json::to_vec(&serde_json::json!({"format": 1, "monitor_enabled": false})).unwrap()));
    let (app, rec) = start(mock.clone(), "en-US").await;
    let env = env_of(app, mock, rec);
    env.push(&[(A, 1)]);
    env.ticks(5).await;
    assert_eq!(env.calls(method::OPEN_MONITOR), 0);
    let state = env.monitor.state();
    assert!(!state.enabled && state.hosts.is_empty());
}

#[tokio::test(start_paused = true)]
async fn one_notice_a_tick() {
    let env = env().await;
    let hosts: Vec<(Uuid, u64)> = (0..100).map(|i| (Uuid::from_u128(0xabc0_0000 + i * 7919), 1)).collect();
    env.started(&hosts).await;
    for i in 1..=5 {
        let before = env.notices();
        tokio::time::advance(TICK).await;
        until("every host sampled", || hosts.iter().all(|(host, _)| env.seq(*host) == i)).await;
        drain().await;
        assert_eq!(env.calls(method::MONITOR_SAMPLE), 100 * i as usize);
        assert_eq!(env.notices() - before, 1, "tick {i}");
    }
    let gates: Vec<_> = (501..=600).map(|n| env.mock.gate(method::MONITOR_SAMPLE, n)).collect();
    let before = env.notices();
    env.tick().await;
    assert_eq!(env.calls(method::MONITOR_SAMPLE), 600);
    assert_eq!(env.notices() - before, 1);
    for expected in [1, 0, 0, 1, 1] {
        let before = env.notices();
        env.tick().await;
        assert_eq!(env.notices() - before, expected, "notify while the stale age changes");
    }
    drop(gates);
}

#[tokio::test(start_paused = true)]
async fn history_and_since_follow_the_samples() {
    let env = env().await;
    env.started(&[(A, 1)]).await;
    env.ticks(10).await;
    let history = env.monitor.history(A.to_string(), MonitorTier::Live);
    assert_eq!(history.points.len(), 10);
    assert!(history.points.windows(2).all(|w| w[1].at - w[0].at == 1000));
    assert_eq!(history.points[0].at, T0 + 1000);
    assert_eq!(history.cursor, env.host(A).seq);
    assert_eq!(env.host(A).at, history.points[9].at);
    let delta = env.monitor.since(A.to_string(), history.cursor);
    assert_eq!((delta.points.len(), delta.cursor, delta.reset), (0, history.cursor, false));
    let hour = env.monitor.history(A.to_string(), MonitorTier::Hour);
    assert_eq!(hour.cursor, history.cursor);
    assert!(!hour.points.is_empty());

    let unknown = Uuid::from_u128(99).to_string();
    assert!(env.monitor.host(unknown.clone()).is_none());
    let empty = env.monitor.history(unknown.clone(), MonitorTier::Live);
    assert_eq!((empty.points.len(), empty.cursor), (0, 0));
    let delta = env.monitor.since(unknown, 3);
    assert_eq!((delta.points.len(), delta.cursor, delta.reset), (0, 0, true));
    let delta = env.monitor.since("not an id".into(), 0);
    assert!(delta.reset && delta.points.is_empty());
}

#[tokio::test(start_paused = true)]
async fn two_samples_between_reads_are_both_delivered() {
    let env = env().await;
    env.started(&[(A, 1)]).await;
    env.ticks(3).await;
    let cursor = env.host(A).seq;
    env.ticks(2).await;
    let delta = env.monitor.since(A.to_string(), cursor);
    assert!(!delta.reset);
    assert_eq!(delta.points.len(), 2);
    assert_eq!(delta.cursor, cursor + 2);
    assert_eq!(delta.points, env.live(A)[3..]);
}

#[tokio::test(start_paused = true)]
async fn an_old_cursor_gets_everything() {
    let env = env().await;
    env.started(&[(A, 1)]).await;
    env.ticks(2).await;
    let cursor = env.host(A).seq;
    env.ticks(400).await;
    let delta = env.monitor.since(A.to_string(), cursor);
    assert!(delta.reset);
    assert_eq!(delta.points.len(), 180);
    assert_eq!(delta.cursor, env.host(A).seq);
}

#[tokio::test(start_paused = true)]
async fn a_small_step_back_keeps_order() {
    let env = env().await;
    env.started(&[(A, 1)]).await;
    env.ticks(3).await;
    let last = env.live(A).pop().unwrap().at;
    set_clock(last - 1500);
    env.tick().await;
    let point = env.live(A).pop().unwrap();
    assert_eq!(point.at, last + 1);
    assert!(!point.gap);
    assert_eq!(env.live(A).len(), 4);
}

#[tokio::test(start_paused = true)]
async fn a_clock_set_back_starts_the_history_over() {
    let env = env().await;
    env.started(&[(A, 1)]).await;
    env.ticks(3).await;
    let cursor = env.host(A).seq;
    let last = env.live(A).pop().unwrap().at;
    set_clock(last - 3_600_000 - 1000);
    env.tick().await;
    let live = env.live(A);
    assert_eq!(live.len(), 1);
    assert_eq!(live[0].at, last - 3_600_000);
    assert!(env.monitor.since(A.to_string(), cursor).reset);
    assert_eq!(env.monitor.history(A.to_string(), MonitorTier::Hour).points.len(), 1);
}

#[tokio::test(start_paused = true)]
async fn an_empty_reading_lets_the_collector_go() {
    let env = env().await;
    let empty = Reading {
        gpu: None,
        uptime: None,
        cpu: None,
        memory: None,
        load: None,
        net: None,
        io: None,
    };
    env.mock.set_monitor(A, scripted(vec![reading(0), empty]));
    env.started(&[(A, 1)]).await;
    env.tick().await;
    assert_eq!((env.seq(A), env.host(A).usage.status), (1, MonitorStatus::Live));
    env.tick().await;
    assert_eq!(env.calls(method::MONITOR_SAMPLE), 2);
    assert_eq!(env.host(A).usage.status, MonitorStatus::Starting);
    assert_eq!(env.monitor.history(A.to_string(), MonitorTier::Live).cursor, 1);
    assert_eq!(env.live(A).len(), 1);
    env.ticks(4).await;
    assert_eq!((env.calls(method::MONITOR_SAMPLE), env.calls(method::OPEN_MONITOR)), (2, 1));
    env.tick().await;
    assert_eq!(env.calls(method::OPEN_MONITOR), 2);
}

#[tokio::test(start_paused = true)]
async fn a_slow_host_asks_capacity_after_its_first_reading() {
    let env = env().await;
    env.mock.set_monitor(
        A,
        MockMonitor::Script {
            readings: cpus(&[500; 20]),
            slow: true,
        },
    );
    let gate = env.mock.gate(method::MONITOR_SAMPLE, 1);
    env.started(&[(A, 1)]).await;
    env.ticks(21).await;
    assert_eq!((env.calls(method::MONITOR_SAMPLE), env.calls(method::MONITOR_DISKS)), (1, 0));
    gate.release();
    until("the held reading was written", || env.seq(A) == 1).await;
    assert_eq!(env.calls(method::MONITOR_DISKS), 0);
    assert_eq!(env.host(A).usage.status, MonitorStatus::Slow);
    assert!(env.host(A).items.iter().any(|i| i.id == "disk" && i.failed_at.is_some()));
    env.ticks(2).await;
    assert_eq!((env.calls(method::MONITOR_SAMPLE), env.calls(method::MONITOR_DISKS)), (2, 1));
    assert!(env.host(A).items.iter().any(|i| i.id == "disk" && i.failed_at.is_none()));
}

#[tokio::test(start_paused = true)]
async fn a_late_disk_dispatch_keeps_the_serial_queue_deadline() {
    let env = env().await;
    env.mock.set_monitor(A, script(true));
    let sample = env.mock.gate(method::MONITOR_SAMPLE, 1);
    let disk = env.mock.gate(method::MONITOR_DISKS, 1);
    env.started(&[(A, 1)]).await;
    env.ticks(18).await;
    sample.release();
    env.ticks(2).await;
    disk.entered().await;
    assert_eq!(env.host(A).usage.status, MonitorStatus::Starting);
    env.tick().await;
    assert_eq!(env.host(A).usage.status, MonitorStatus::Slow);
    assert!(env.host(A).items.iter().any(|i| i.id == "disk" && i.failed_at.is_some()));
    disk.release();
    drain().await;
    assert!(env.host(A).items.iter().any(|i| i.id == "disk" && i.failed_at.is_none()));
}

#[tokio::test(start_paused = true)]
async fn long_serial_samples_leave_room_for_disks_and_system() {
    let env = env().await;
    env.mock.set_monitor(A, script(true));
    env.started(&[(A, 1)]).await;
    for n in 1..=3 {
        let gate = env.mock.gate(method::MONITOR_SAMPLE, n);
        for _ in 0..5 {
            env.tick().await;
            if gate.reached() {
                break;
            }
        }
        assert!(gate.reached());
        env.ticks(8).await;
        gate.release();
        drain().await;
    }
    assert_eq!(env.calls(method::MONITOR_DISKS), 1);
    assert!(env.row(A, |row| row.system.is_some()));
    assert!(!env.host(A).filesystems.is_empty());
}

#[tokio::test(start_paused = true)]
async fn an_overrunning_serial_sample_yields_to_queued_capacity() {
    let env = env().await;
    env.mock.set_monitor(A, script(true));
    let sample = env.mock.gate(method::MONITOR_SAMPLE, 1);
    let disk = env.mock.gate(method::MONITOR_DISKS, 1);
    env.started(&[(A, 1)]).await;
    env.ticks(6).await;
    sample.release();
    drain().await;
    assert!(disk.reached());
    assert_eq!(env.calls(method::MONITOR_SAMPLE), 1);
    disk.release();
    drain().await;
    env.tick().await;
    assert_eq!(env.calls(method::MONITOR_SAMPLE), 2);
}

#[tokio::test(start_paused = true)]
async fn a_slow_host_holds_its_reading_while_capacity_is_asked() {
    let env = env().await;
    env.mock.set_monitor(
        A,
        MockMonitor::Script {
            readings: cpus(&[500; 20]),
            slow: true,
        },
    );
    let gate = env.mock.gate(method::MONITOR_DISKS, 1);
    env.started(&[(A, 1)]).await;
    env.tick().await;
    assert_eq!((env.calls(method::MONITOR_SAMPLE), env.calls(method::MONITOR_DISKS)), (1, 0));
    env.tick().await;
    assert_eq!(env.calls(method::MONITOR_DISKS), 1);
    env.ticks(6).await;
    assert_eq!(env.calls(method::MONITOR_SAMPLE), 1);
    gate.release();
    until("the held capacity was written", || !env.host(A).filesystems.is_empty()).await;
    assert_eq!(env.calls(method::MONITOR_SAMPLE), 1);
    env.tick().await;
    assert_eq!(env.calls(method::MONITOR_SAMPLE), 2);
    env.tick().await;
    assert_eq!(env.calls(method::MONITOR_SAMPLE), 2);
    env.tick().await;
    assert_eq!(env.calls(method::MONITOR_SAMPLE), 3);
}

#[tokio::test(start_paused = true)]
async fn an_evicted_history_does_not_reuse_its_cursors() {
    let host = Uuid::from_u128(1000);
    let env = env().await;
    env.started(&[(host, 1)]).await;
    env.ticks(3).await;
    let cursor = env.seq(host);
    assert_eq!(cursor, 3);
    env.push(&[]);
    env.tick().await;
    let others: Vec<(Uuid, u64)> = (1..=IDLE_HISTORIES as u128).map(|i| (Uuid::from_u128(i), 1)).collect();
    env.started(&others).await;
    env.tick().await;
    env.push(&[]);
    env.tick().await;
    assert!(env.live(host).is_empty());
    assert!(others.iter().all(|(other, _)| !env.live(*other).is_empty()));
    env.started(&[(host, 2)]).await;
    env.ticks(4).await;
    let delta = env.monitor.since(host.to_string(), cursor);
    assert!(delta.reset);
    assert_eq!(delta.points.len(), 4);
    assert_eq!(delta.points, env.live(host));
}

#[tokio::test(start_paused = true)]
async fn nothing_runs_after_shutdown() {
    let env = env().await;
    let opening = env.mock.gate(method::OPEN_MONITOR, 1);
    let sampling = env.mock.gate(method::MONITOR_SAMPLE, 1);
    let querying = env.mock.gate(method::MONITOR_DISKS, 2);
    env.push(&[(A, 1), (B, 1), (C, 1)]);
    drain().await;
    env.tick().await;
    assert_eq!(
        (
            env.calls(method::OPEN_MONITOR),
            env.calls(method::MONITOR_SAMPLE),
            env.calls(method::MONITOR_DISKS)
        ),
        (1 + 2, 2, 2)
    );
    assert_eq!((env.calls_for(method::MONITOR_SAMPLE, B), env.calls_for(method::MONITOR_DISKS, C)), (1, 1));
    let app = env.app.clone();
    tokio::task::spawn_blocking(move || app.shutdown()).await.unwrap();
    let state = env.monitor.state();
    let calls = env.mock.calls().len();
    for gate in [opening, sampling, querying] {
        gate.release();
    }
    env.ticks(10).await;
    assert_eq!(env.mock.calls().len(), calls);
    assert_eq!(env.monitor.state(), state);
    env.monitor.sessions(100, watched(&[(A, 7, 1), (B, 7, 1)]));
    env.ticks(3).await;
    assert_eq!(env.mock.calls().len(), calls);
    assert_eq!(env.monitor.state(), state);
    assert!(env.monitor.host(B.to_string()).is_none());
}

async fn connected(env: &Env, connection: Uuid) -> String {
    let sessions = env.app.sessions();
    let id = sessions.connect(connection.to_string());
    until("the terminal connected", || {
        sessions.state().sessions.iter().any(|s| s.id == id && s.status == SessionStatus::Connected)
    })
    .await;
    id
}

async fn pinned_env() -> (Env, Uuid) {
    let env = env().await;
    let host = named(&env, "pin").await;
    env.app.pins().pin(host.to_string()).await.unwrap();
    (env, host)
}

#[tokio::test(start_paused = true)]
async fn pinned_host_is_collected_without_a_terminal() {
    let (env, host) = pinned_env().await;
    env.ticks(3).await;
    assert_eq!(env.mock.monitor_lines(), [(host, env.mock.line(host))]);
    assert!(env.seq(host) > 0);
}

#[tokio::test(start_paused = true)]
async fn repinning_on_the_same_line_rebuilds_the_row_before_unpin_notifies() {
    let (env, host) = pinned_env().await;
    connected(&env, host).await;
    env.mock.set_filesystems(host, Some(vec![filesystem("/", 100, 99, 1)]));
    env.limits(90, 90, 90).await;
    env.ticks(3).await;
    assert_eq!(env.levels(host).2, Alert);
    let before = env.row(host, |row| (row.token, row.line, row.generation));
    let (resume, wait) = tokio::sync::oneshot::channel();
    crate::testing::BEFORE_UNPIN_NOTIFY.set(Some(wait));
    let unpin = tokio::spawn({
        let pins = env.app.pins();
        async move { pins.unpin(host.to_string()).await }
    });
    until("pin membership removed", || env.app.pins().count() == 0).await;
    let fallback = env.row(host, |row| !row.pinned);
    env.app.pins().pin(host.to_string()).await.unwrap();
    resume.send(()).unwrap();
    unpin.await.unwrap().unwrap();
    let after = env.row(host, |row| (row.token, row.line, row.generation));
    assert_eq!(after.1, before.1);
    assert_ne!(after.0, before.0);
    assert_ne!(after.2, before.2);
    assert!(fallback);
    assert!(env.alerts().is_empty());
}

#[tokio::test(start_paused = true)]
async fn terminal_open_and_close_do_not_reset_a_pinned_row() {
    let (env, host) = pinned_env().await;
    env.mock.set_filesystems(host, Some(vec![filesystem("/", 1000, 995, 5)]));
    env.limits(90, 90, 90).await;
    env.ticks(3).await;
    let alerts = env.alerts();
    assert!(alerts.iter().any(|alert| alert.body == "/ is 100% full"), "{alerts:?}");
    assert_eq!(env.levels(host).2, Alert);
    let generation = env.generation(host);
    let terminal = connected(&env, host).await;
    env.app.sessions().close_session(terminal);
    env.ticks(2).await;
    assert!(env.monitor.host(host.to_string()).is_some());
    assert_eq!(env.generation(host), generation);
    assert_eq!(env.levels(host).2, Alert);
    assert_eq!(env.alerts(), alerts);
    assert_eq!(env.calls(method::OPEN_MONITOR), 1);
}

#[tokio::test(start_paused = true)]
async fn unpinning_without_a_terminal_drops_the_row() {
    let (env, host) = pinned_env().await;
    assert!(env.monitor.host(host.to_string()).is_some());
    env.app.pins().unpin(host.to_string()).await.unwrap();
    assert!(env.monitor.state().hosts.is_empty());
}

#[tokio::test(start_paused = true)]
async fn unpinning_with_a_terminal_rebuilds_once() {
    let (env, host) = pinned_env().await;
    connected(&env, host).await;
    env.ticks(2).await;
    env.app.pins().unpin(host.to_string()).await.unwrap();
    env.ticks(3).await;
    let line = env.mock.line(host);
    assert_eq!(env.mock.monitor_lines(), [(host, line), (host, line)]);
}

#[tokio::test(start_paused = true)]
async fn pinned_line_same_as_terminal_restarts_zero_times() {
    let env = env().await;
    let host = named(&env, "terminal").await;
    connected(&env, host).await;
    env.ticks(2).await;
    let generation = env.generation(host);
    env.app.pins().pin(host.to_string()).await.unwrap();
    env.app.sessions().close_session(env.app.sessions().state().sessions[0].id.clone());
    env.ticks(2).await;
    assert!(env.monitor.host(host.to_string()).is_some());
    assert_eq!(env.generation(host), generation);
    assert_eq!(env.calls(method::OPEN_MONITOR), 1);
}

#[tokio::test(start_paused = true)]
async fn taking_over_the_terminal_line_publishes_one_ordered_batch() {
    let (env, host) = pinned_env().await;
    connected(&env, host).await;
    let link = &env.mock.pin_links()[0];
    link.emit(rokan_core::ssh::SessionEvent::Disconnected(rokan_core::ssh::Disconnect::Local));
    let before = env.rec.changed().len();
    let generation = env.generation(host);
    link.emit(rokan_core::ssh::SessionEvent::Bound(env.mock.line(host)));
    assert_eq!(env.generation(host), generation);
    assert_eq!(&env.rec.changed()[before..], &[ModelId::Pins, ModelId::Monitor, ModelId::Tray]);
}

#[tokio::test(start_paused = true)]
async fn pinned_line_change_restarts_once() {
    let (env, host) = pinned_env().await;
    env.ticks(2).await;
    for _ in 0..2 {
        env.mock.pin_links()[0].emit(rokan_core::ssh::SessionEvent::Bound(Line(200)));
        env.ticks(2).await;
    }
    assert_eq!(env.mock.monitor_lines(), [(host, env.mock.line(host)), (host, Line(200))]);
}

#[tokio::test(start_paused = true)]
async fn fallback_and_back_restarts_twice() {
    let (env, host) = pinned_env().await;
    connected(&env, host).await;
    env.mock.set_agent(host, agent(Ok(None)));
    let link = &env.mock.pin_links()[0];
    link.emit(rokan_core::ssh::SessionEvent::Bound(Line(200)));
    env.mock.set_filesystems(host, Some(vec![filesystem("/", 100, 99, 1)]));
    env.limits(90, 90, 90).await;
    env.ticks(3).await;
    let past = env.calls(method::MONITOR_PAST);
    let opens = env.calls(method::OPEN_MONITOR);
    assert_eq!(env.levels(host).2, Alert);
    for event in [
        rokan_core::ssh::SessionEvent::Disconnected(rokan_core::ssh::Disconnect::Local),
        rokan_core::ssh::SessionEvent::Bound(Line(201)),
    ] {
        link.emit(event);
        assert!(env.alerts().is_empty());
        env.ticks(3).await;
        assert_eq!(env.levels(host).2, Alert);
    }
    assert_eq!(&env.mock.monitor_lines()[opens..], [(host, env.mock.line(host)), (host, Line(201))]);
    assert_eq!(env.calls(method::MONITOR_PAST), past + 2);
}

#[tokio::test(start_paused = true)]
async fn delayed_pin_tables_cannot_overwrite_newer_pins_or_terminals() {
    let env = env().await;
    env.monitor.sessions(20, watched(&[(B, 1, 9)]));
    assert!(env.monitor.update_pins(3, HashMap::from([(A, Line(8))])));
    assert!(!env.monitor.update_pins(2, HashMap::new()));
    assert_eq!(env.row(A, |row| row.line), Line(8));
    env.monitor.sessions(21, watched(&[(A, 3, 7), (B, 1, 9)]));
    assert!(env.monitor.update_pins(4, HashMap::new()));
    assert!(!env.monitor.update_pins(3, HashMap::from([(A, Line(8))])));
    assert_eq!(env.row(A, |row| row.line), Line(7));
    assert_eq!(env.row(B, |row| row.line), Line(9));
}

#[cfg(feature = "mock")]
#[tokio::test(start_paused = true)]
async fn seed_ignores_pins() {
    let (env, host) = pinned_env().await;
    assert_eq!(env.monitor.seed(vec![A, B]), 2);
    assert_eq!(env.monitor.seed(vec![]), 0);
    assert!(env.monitor.host(host.to_string()).is_some());
    env.push(&[(B, 7)]);
    assert_eq!(env.monitor.seed(vec![A]), 0);
}

#[tokio::test(start_paused = true)]
async fn monitoring_off_drops_pinned_rows() {
    let (env, host) = pinned_env().await;
    assert!(env.monitor.host(host.to_string()).is_some());
    env.monitor.set_enabled(false).await.unwrap();
    assert!(env.monitor.state().hosts.is_empty());
    env.monitor.set_enabled(true).await.unwrap();
    assert!(env.monitor.host(host.to_string()).is_some());
    assert_eq!(env.mock.pin_links()[0].stops(), 0);
}

#[tokio::test(start_paused = true)]
async fn editing_keeps_a_terminal_on_the_old_line() {
    let (env, host) = pinned_env().await;
    connected(&env, host).await;
    let old = env.mock.line(host);
    env.ticks(2).await;
    edited(&env, host).await;
    env.ticks(2).await;
    env.app.pins().unpin(host.to_string()).await.unwrap();
    env.ticks(2).await;
    assert_eq!(env.mock.monitor_lines(), [(host, old), (host, env.mock.line(host)), (host, old)]);
}

#[tokio::test(start_paused = true)]
async fn a_connected_terminal_starts_collection_and_its_end_stops_it() {
    let (app, mock, rec) = make(MockScenario::Showcase).await;
    let env = env_of(app, mock, rec);
    let host = SHOWCASE_HOSTS[0];
    let first = connected(&env, host).await;
    until("collection started", || env.calls(method::OPEN_MONITOR) == 1).await;
    let second = connected(&env, host).await;
    env.ticks(3).await;
    assert_eq!(env.calls(method::OPEN_MONITOR), 1);
    assert_eq!(env.seq(host), 3);
    env.app.sessions().close_session(first);
    env.ticks(2).await;
    assert_eq!(env.calls(method::OPEN_MONITOR), 1);
    assert_eq!(env.seq(host), 5);
    assert_eq!(env.monitor.state().hosts.len(), 1);
    env.app.sessions().close_session(second);
    until("collection stopped", || env.monitor.state().hosts.is_empty()).await;
    let samples = env.calls(method::MONITOR_SAMPLE);
    env.ticks(3).await;
    assert_eq!(env.calls(method::MONITOR_SAMPLE), samples);
}

#[tokio::test(start_paused = true)]
async fn a_reconnect_starts_a_new_collector() {
    let (app, mock, rec) = make(MockScenario::Showcase).await;
    let env = env_of(app, mock, rec);
    let host = SHOWCASE_HOSTS[0];
    connected(&env, host).await;
    until("collection started", || env.calls(method::OPEN_MONITOR) == 1).await;
    env.ticks(2).await;
    env.mock
        .emit_session(0, rokan_core::ssh::SessionEvent::Disconnected(rokan_core::ssh::Disconnect::Io("reset".into())));
    until("collection stopped", || env.monitor.state().hosts.is_empty()).await;
    env.mock.emit_session(0, rokan_core::ssh::SessionEvent::Reconnected);
    until("the host is wanted again", || env.monitor.state().hosts.len() == 1).await;
    env.tick().await;
    assert_eq!(env.calls(method::OPEN_MONITOR), 2);
    assert_eq!(env.monitor.state().hosts[0].status, MonitorStatus::Live);
}

#[derive(Debug, PartialEq)]
struct Kept {
    due: u64,
    generation: u64,
    serial: Option<u64>,
}

impl Env {
    fn kept(&self, host: Uuid) -> Kept {
        Kept {
            due: self.row(host, |row| row.disks_at),
            generation: self.generation(host),
            serial: self.serial(&format!("cpu-{host}")),
        }
    }

    fn asked(&self) -> (usize, usize) {
        (self.calls(method::MONITOR_CURRENT), self.calls(method::MONITOR_DISKS))
    }
}

async fn alerting(env: &Env) -> Uuid {
    env.limits(90, 90, 90).await;
    let host = named(env, "web").await;
    env.mock.set_monitor(host, scripted(cpus(&[950; 400])));
    connected(env, host).await;
    env.live_on(host).await;
    env.ticks(62).await;
    assert_eq!(env.levels(host).0, Alert);
    host
}

async fn edited(env: &Env, host: Uuid) {
    let line = env.mock.line(host);
    let editor = env.app.editor();
    editor.open(Some(host.to_string()), None).await.unwrap();
    editor.set_text(EditorField::Host, "new.example".into());
    editor.save(None).await.unwrap();
    assert_ne!(env.mock.line(host), line);
}

async fn keeps_its_collector(env: &Env, host: Uuid, before: Kept) {
    assert_eq!(env.kept(host), before);
    let asked = env.asked();
    let now = env.monitor.inner.lock().tick;
    env.ticks((before.due - now - 1) as usize).await;
    assert_eq!(env.asked(), asked);
    let seq = env.seq(host);
    env.tick().await;
    assert_eq!(env.asked(), (asked.0 + 1, asked.1 + 1));
    assert_eq!(env.seq(host), seq + 1);
    assert_eq!(env.calls(method::OPEN_MONITOR), 1);
    assert_eq!((env.generation(host), env.serial(&format!("cpu-{host}"))), (before.generation, before.serial));
}

#[tokio::test(start_paused = true)]
async fn an_edited_connection_keeps_its_collector() {
    let env = env().await;
    let host = alerting(&env).await;
    let before = env.kept(host);
    edited(&env, host).await;
    keeps_its_collector(&env, host, before).await;
}

#[tokio::test(start_paused = true)]
async fn a_deployed_key_keeps_the_collector() {
    let env = env().await;
    let host = alerting(&env).await;
    let before = env.kept(host);
    let line = env.mock.line(host);
    let key = env.mock.generate_key("k".into()).await.unwrap();
    let keys = env.app.keys();
    keys.reload().await.unwrap();
    keys.deploy(key.id.to_string(), host.to_string(), "root@web.example:22".into()).await.unwrap();
    assert_ne!(env.mock.line(host), line);
    keeps_its_collector(&env, host, before).await;
}

#[tokio::test(start_paused = true)]
async fn a_deleted_connection_keeps_its_collector() {
    let env = env().await;
    let host = alerting(&env).await;
    let before = env.kept(host);
    let editor = env.app.editor();
    editor.open(Some(host.to_string()), None).await.unwrap();
    editor.delete(Vec::new()).await.unwrap();
    keeps_its_collector(&env, host, before).await;
}

async fn moved_to_a_newer_terminal(env: &Env) -> (Uuid, String, Line, Line) {
    let host = named(env, "web").await;
    connected(env, host).await;
    env.live_on(host).await;
    edited(env, host).await;
    let newer = connected(env, host).await;
    env.tick().await;
    let lines = env.mock.monitor_lines();
    assert_eq!(lines.len(), 2);
    let ((first, a), (second, b)) = (lines[0], lines[1]);
    assert_eq!((first, second), (host, host));
    assert_ne!(a, b);
    assert!(env.monitor.host(host.to_string()).is_some());
    (host, newer, a, b)
}

#[tokio::test(start_paused = true)]
async fn closing_the_newer_terminal_returns_to_the_older_line() {
    let env = env().await;
    let (host, newer, a, b) = moved_to_a_newer_terminal(&env).await;
    env.app.sessions().close_session(newer);
    env.tick().await;
    assert_eq!(env.mock.monitor_lines(), [(host, a), (host, b), (host, a)]);
}

fn readings(values: &[(u16, u16)]) -> Vec<Reading> {
    let mut idle = 0;
    values
        .iter()
        .enumerate()
        .map(|(i, &(cpu, used))| {
            let i = i as u64;
            if i > 0 {
                idle += 1000 - u64::from(cpu);
            }
            Reading {
                gpu: None,
                uptime: Some(10_000 + 100 * i),
                cpu: Some(Cpu {
                    all: times(idle, 1000 * i),
                    cores: Vec::new(),
                }),
                memory: memory(1000, 1000 - u64::from(used), 0, 0),
                load: None,
                net: None,
                io: None,
            }
        })
        .collect()
}

fn cpus(values: &[u16]) -> Vec<Reading> {
    readings(&values.iter().map(|&cpu| (cpu, 500)).collect::<Vec<_>>())
}

fn scripted(readings: Vec<Reading>) -> MockMonitor {
    MockMonitor::Script { readings, slow: false }
}

async fn named(env: &Env, name: &str) -> Uuid {
    let draft = ConnectionDraft {
        name: name.into(),
        host: "web.example".into(),
        port: 22,
        user: "root".into(),
        auth: vec![AuthRef::Agent],
        jump: Vec::new(),
        proxy: None,
        known_hosts: None,
        group: None,
        notes: String::new(),
        incomplete: Vec::new(),
        tags: Vec::new(),
        favorite: false,
        options: Default::default(),
    };
    let id = env
        .mock
        .save_connection(None, draft, None, SecretChange::Keep, SecretChange::Keep)
        .await
        .unwrap()
        .id;
    env.app.hosts().reload().await.unwrap();
    id
}

impl Env {
    fn levels(&self, host: Uuid) -> (MonitorLevel, MonitorLevel, MonitorLevel) {
        let usage = self.host(host).usage;
        (usage.cpu_level, usage.memory_level, usage.disk_level)
    }

    fn alerts(&self) -> Vec<MonitorAlert> {
        self.monitor.state().alerts
    }

    fn serial(&self, id: &str) -> Option<u64> {
        self.alerts().iter().find(|alert| alert.id == id).map(|alert| alert.serial)
    }

    async fn limits(&self, cpu: u32, memory: u32, disk: u32) {
        self.monitor.set_limits(cpu, memory, disk).await.unwrap();
    }
}

#[tokio::test(start_paused = true)]
async fn under_a_minute_is_only_high() {
    let env = env().await;
    let host = named(&env, "web").await;
    env.limits(90, 90, 90).await;
    env.mock.set_monitor(host, scripted(cpus(&[950; 100])));
    env.started(&[(host, 1)]).await;
    env.tick().await;
    assert_eq!(env.levels(host), (Normal, Normal, Normal));
    for with_cpu in 1..=60 {
        env.tick().await;
        assert_eq!(env.levels(host), (High, Normal, Normal), "{with_cpu}");
        assert!(env.alerts().is_empty(), "{with_cpu}");
    }
    env.tick().await;
    assert_eq!(env.levels(host), (Alert, Normal, Normal));
    let alerts = env.alerts();
    assert_eq!(alerts.len(), 1);
    let alert = &alerts[0];
    assert_eq!(
        (alert.id.clone(), alert.connection.clone(), alert.title.as_str()),
        (format!("cpu-{host}"), host.to_string(), "web")
    );
    assert!(alert.body.contains("90"), "{alert:?}");
}

#[tokio::test(start_paused = true)]
async fn exactly_at_the_limit_is_not_above() {
    let env = env().await;
    env.limits(90, 90, 90).await;
    env.mock.set_monitor(A, scripted(cpus(&[900; 100])));
    env.started(&[(A, 1)]).await;
    for tick in 1..=80 {
        env.tick().await;
        assert_eq!(env.host(A).usage.cpu, (tick > 1).then_some(900));
        assert_eq!(env.levels(A), (Normal, Normal, Normal), "{tick}");
    }
    assert!(env.alerts().is_empty());
}

async fn never_alerts(env: &Env, ticks: usize) {
    for tick in 1..=ticks {
        env.tick().await;
        assert!(env.alerts().is_empty(), "{tick}");
        assert_ne!(env.host(A).usage.cpu_level, Alert, "{tick}");
    }
}

#[tokio::test(start_paused = true)]
async fn one_sample_below_starts_over() {
    let env = env().await;
    env.limits(90, 90, 90).await;
    env.mock.set_monitor(A, scripted(cpus(&[vec![950; 41], vec![500], vec![950; 40]].concat())));
    env.started(&[(A, 1)]).await;
    never_alerts(&env, 82).await;
    assert_eq!(env.levels(A), (High, Normal, Normal));
}

#[tokio::test(start_paused = true)]
async fn a_sample_without_the_value_starts_over() {
    let env = env().await;
    env.limits(90, 90, 90).await;
    let mut readings = cpus(&[950; 83]);
    readings[41].cpu = None;
    env.mock.set_monitor(A, scripted(readings));
    env.started(&[(A, 1)]).await;
    never_alerts(&env, 41).await;
    env.ticks(2).await;
    assert_eq!(env.host(A).usage.cpu, None);
    assert_eq!(env.levels(A), (Normal, Normal, Normal));
    never_alerts(&env, 40).await;
    assert_eq!(env.levels(A), (High, Normal, Normal));
}

#[tokio::test(start_paused = true)]
async fn a_gap_starts_over() {
    let env = env().await;
    env.limits(90, 90, 90).await;
    env.mock.set_monitor(A, scripted(cpus(&[950; 82])));
    let gate = env.mock.gate(method::MONITOR_SAMPLE, 42);
    env.started(&[(A, 1)]).await;
    never_alerts(&env, 41).await;
    never_alerts(&env, 5).await;
    assert_eq!((env.calls(method::MONITOR_SAMPLE), env.seq(A)), (42, 41));
    gate.release();
    until("the held sample was written", || env.seq(A) == 42).await;
    assert!(env.live(A).pop().unwrap().gap);
    assert_eq!(env.levels(A), (High, Normal, Normal));
    never_alerts(&env, 39).await;
    assert_eq!(env.levels(A), (High, Normal, Normal));
}

#[tokio::test(start_paused = true)]
async fn imported_history_cannot_bridge_a_sampling_gap() {
    let env = env().await;
    env.limits(90, 90, 90).await;
    env.mock.set_monitor(A, scripted(cpus(&[950; 102])));
    env.mock.set_agent(
        A,
        MockAgent {
            past: Some(past(10, 1)),
            ..agent(Ok(None))
        },
    );
    let history = env.mock.gate(method::MONITOR_PAST, 1);
    let sample = env.mock.gate(method::MONITOR_SAMPLE, 42);
    env.started(&[(A, 1)]).await;
    never_alerts(&env, 41).await;
    let last = env.live(A).last().unwrap().at;
    never_alerts(&env, 25).await;
    history.release();
    drain().await;
    assert!(env.live(A).last().unwrap().at > last);
    sample.release();
    drain().await;
    let resumed = env.live(A).pop().unwrap();
    assert!(resumed.gap);
    assert!(env.alerts().is_empty());
    set_clock(resumed.at);
    never_alerts(&env, 59).await;
    env.tick().await;
    assert_eq!(env.live(A).last().unwrap().at - resumed.at, SUSTAIN_MS);
    assert_eq!(env.levels(A), (Alert, Normal, Normal));
    assert_eq!(env.alerts().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_new_collector_starts_over() {
    let env = env().await;
    env.limits(90, 90, 90).await;
    env.mock.set_monitor(A, scripted(cpus(&[950; 100])));
    env.started(&[(A, 1)]).await;
    never_alerts(&env, 41).await;
    env.mock.fail_next(method::MONITOR_SAMPLE, BackendError::Unavailable);
    env.tick().await;
    assert_eq!(env.host(A).usage.status, MonitorStatus::Starting);
    assert_eq!(env.levels(A), (Normal, Normal, Normal));
    env.ticks(5).await;
    assert_eq!(env.calls(method::OPEN_MONITOR), 2);
    env.tick().await;
    assert_eq!(env.host(A).usage.cpu, None);
    never_alerts(&env, 40).await;
    assert_eq!(env.levels(A), (High, Normal, Normal));
}

#[tokio::test(start_paused = true)]
async fn a_slow_host_alerts_after_a_minute_too() {
    let env = env().await;
    env.limits(90, 90, 90).await;
    env.mock.set_monitor(
        A,
        MockMonitor::Script {
            readings: cpus(&[950; 100]),
            slow: true,
        },
    );
    env.started(&[(A, 1)]).await;
    env.ticks(61).await;
    assert_eq!(env.calls(method::MONITOR_SAMPLE), 13);
    assert_eq!(env.levels(A), (High, Normal, Normal));
    assert!(env.alerts().is_empty());
    env.ticks(5).await;
    assert_eq!(env.calls(method::MONITOR_SAMPLE), 14);
    assert_eq!(env.levels(A), (Alert, Normal, Normal));
    assert!(env.serial(&format!("cpu-{A}")).is_some());
}

#[tokio::test(start_paused = true)]
async fn an_alert_survives_a_dip() {
    let env = env().await;
    env.limits(90, 90, 90).await;
    env.mock.set_monitor(A, scripted(cpus(&[vec![950; 62], vec![500; 30], vec![950; 10]].concat())));
    env.started(&[(A, 1)]).await;
    env.ticks(62).await;
    let id = format!("cpu-{A}");
    let serial = env.serial(&id).unwrap();
    for tick in 1..=40 {
        env.tick().await;
        assert_eq!(env.levels(A), (Alert, Normal, Normal), "{tick}");
        assert_eq!(env.serial(&id), Some(serial), "{tick}");
    }
}

#[tokio::test(start_paused = true)]
async fn an_alert_survives_missing_data() {
    let env = env().await;
    env.limits(90, 90, 90).await;
    env.mock.set_monitor(A, scripted(cpus(&[950; 100])));
    let _gate = env.mock.gate(method::MONITOR_SAMPLE, 63);
    env.started(&[(A, 1)]).await;
    env.ticks(62).await;
    let id = format!("cpu-{A}");
    let serial = env.serial(&id).unwrap();
    env.ticks(90).await;
    assert_eq!(env.calls(method::MONITOR_SAMPLE), 63);
    assert_eq!(env.levels(A), (Alert, Normal, Normal));
    assert_eq!(env.serial(&id), Some(serial));
}

#[tokio::test(start_paused = true)]
async fn an_alert_ends_after_a_minute_below_and_fires_anew() {
    let env = env().await;
    env.limits(90, 90, 90).await;
    env.mock.set_monitor(A, scripted(cpus(&[vec![950; 62], vec![500; 61], vec![950; 61]].concat())));
    env.started(&[(A, 1)]).await;
    env.ticks(62).await;
    let id = format!("cpu-{A}");
    let first = env.serial(&id).unwrap();
    env.ticks(60).await;
    assert_eq!(env.levels(A), (Alert, Normal, Normal));
    assert_eq!(env.serial(&id), Some(first));
    env.tick().await;
    assert_eq!(env.levels(A), (Normal, Normal, Normal));
    assert!(env.alerts().is_empty());
    env.ticks(60).await;
    assert_eq!(env.levels(A), (High, Normal, Normal));
    assert!(env.alerts().is_empty());
    env.tick().await;
    assert_eq!(env.levels(A), (Alert, Normal, Normal));
    assert!(env.serial(&id).unwrap() > first);
    use crate::activity::ActivityKind::{AlertCleared, AlertRaised};
    let history = env.app.activity().state();
    assert_eq!(
        history.entries.iter().map(|entry| entry.kind).collect::<Vec<_>>(),
        [AlertRaised, AlertCleared, AlertRaised]
    );
    assert_eq!(history.unread_alerts, 2);
}

#[tokio::test(start_paused = true)]
async fn memory_alerts_like_cpu() {
    let env = env().await;
    env.limits(90, 90, 90).await;
    env.mock.set_monitor(A, scripted(readings(&[(500, 950); 100])));
    env.started(&[(A, 1)]).await;
    env.ticks(60).await;
    assert_eq!(env.levels(A), (Normal, High, Normal));
    assert!(env.alerts().is_empty());
    env.tick().await;
    assert_eq!(env.levels(A), (Normal, Alert, Normal));
    let alerts = env.alerts();
    assert_eq!(alerts.len(), 1);
    assert_eq!(alerts[0].id, format!("memory-{A}"));
    assert!(alerts[0].body.contains("90"), "{alerts:?}");
    assert_eq!(
        env.monitor.snapshot("en").alerts[0].body,
        Text::new("monitor-alert-memory").arg("limit", Arg::Num(90)).render("en")
    );
}

#[tokio::test(start_paused = true)]
async fn a_full_disk_alerts_at_once() {
    let env = env().await;
    env.limits(90, 90, 90).await;
    env.mock
        .set_filesystems(A, Some(vec![filesystem("/", 100, 50, 50), filesystem("/data", 100, 95, 5)]));
    env.started(&[(A, 1)]).await;
    env.tick().await;
    assert_eq!(env.levels(A).2, Alert);
    let alerts = env.alerts();
    assert_eq!(alerts.len(), 1);
    assert_eq!(alerts[0].id, format!("disk-{A}"));
    assert!(alerts[0].body.contains("/data") && alerts[0].body.contains("95"), "{alerts:?}");
    env.mock
        .set_filesystems(A, Some(vec![filesystem("/", 100, 50, 50), filesystem("/data", 100, 50, 50)]));
    env.ticks(59).await;
    assert_eq!(env.levels(A).2, Alert);
    env.tick().await;
    assert_eq!(env.calls(method::MONITOR_DISKS), 2);
    assert_eq!(env.levels(A).2, Normal);
    assert!(env.alerts().is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_disk_just_under_the_limit_is_normal() {
    let env = env().await;
    env.limits(90, 90, 90).await;
    env.mock
        .set_filesystems(A, Some(vec![filesystem("/empty", 0, 0, 0), filesystem("/data", 1000, 900, 100)]));
    env.started(&[(A, 1)]).await;
    env.tick().await;
    assert_eq!(env.levels(A).2, Normal);
    assert!(env.alerts().is_empty());
    env.mock
        .set_filesystems(A, Some(vec![filesystem("/empty", 0, 0, 0), filesystem("/data", 1000, 901, 99)]));
    env.ticks(60).await;
    assert_eq!(env.levels(A).2, Alert);
    let alerts = env.alerts();
    assert!(alerts[0].body.contains("/data") && alerts[0].body.contains("90"), "{alerts:?}");
    env.mock.set_filesystems(A, Some(vec![filesystem("/empty", 0, 0, 0)]));
    env.ticks(60).await;
    assert_eq!(env.levels(A).2, Normal);
    assert!(env.alerts().is_empty());
    env.mock.set_filesystems(A, Some(vec![filesystem("/data", 10_000, 9001, 999)]));
    env.ticks(60).await;
    assert_eq!(env.host(A).filesystems[0].permille, Some(900));
    assert_eq!(env.levels(A).2, Alert);
}

#[tokio::test(start_paused = true)]
async fn a_disk_alert_names_the_fullest_filesystem_now() {
    let env = env().await;
    env.limits(90, 90, 90).await;
    env.mock
        .set_filesystems(A, Some(vec![filesystem("/", 100, 50, 50), filesystem("/data", 100, 95, 5)]));
    env.started(&[(A, 1)]).await;
    env.tick().await;
    let id = format!("disk-{A}");
    let serial = env.serial(&id).unwrap();
    assert_eq!(env.monitor.snapshot("en").alerts[0].body, "/data is 95% full");
    env.mock
        .set_filesystems(A, Some(vec![filesystem("/", 100, 97, 3), filesystem("/data", 100, 91, 9)]));
    env.ticks(60).await;
    assert_eq!(env.calls(method::MONITOR_DISKS), 2);
    assert_eq!(env.serial(&id), Some(serial));
    assert_eq!(env.monitor.snapshot("en").alerts[0].body, "/ is 97% full");
}

#[tokio::test(start_paused = true)]
async fn a_disk_alert_stays_listed_while_its_collector_is_rebuilt() {
    let env = env().await;
    env.limits(90, 90, 90).await;
    env.mock.set_filesystems(A, Some(vec![filesystem("/data", 100, 95, 5)]));
    env.started(&[(A, 1)]).await;
    env.tick().await;
    let id = format!("disk-{A}");
    let serial = env.serial(&id).unwrap();
    let bodies = || -> Vec<(String, u64, String)> {
        env.monitor
            .snapshot("en")
            .alerts
            .into_iter()
            .map(|alert| (alert.id, alert.serial, alert.body))
            .collect()
    };
    assert_eq!(bodies(), [(id.clone(), serial, "/data is 95% full".to_owned())]);
    env.mock.fail_next(method::MONITOR_SAMPLE, BackendError::Unavailable);
    env.tick().await;
    assert_eq!(env.host(A).usage.status, MonitorStatus::Starting);
    assert!(env.host(A).filesystems.is_empty());
    assert_eq!(env.levels(A).2, Alert);
    assert_eq!(bodies(), [(id.clone(), serial, "A disk is over the alert limit".to_owned())]);
    env.ticks(6).await;
    assert_eq!((env.calls(method::OPEN_MONITOR), env.calls(method::MONITOR_DISKS)), (2, 2));
    assert_eq!(bodies(), [(id, serial, "/data is 95% full".to_owned())]);
}

#[tokio::test(start_paused = true)]
async fn search_shows_the_latency_and_the_first_alert_with_a_reading() {
    let env = env().await;
    let host = named(&env, "web").await;
    let status = crate::hosts::HostStatus::Connected { sessions: 1 };
    env.app.hosts().set_sessions(1, HashMap::from([(host, status)]));
    env.push(&[(host, 1)]);
    let edit = |edit: fn(&mut Row)| edit(env.monitor.inner.lock().rows.get_mut(&host).unwrap());
    let detail = |key, percent: &str| {
        let hit = env.app.global_search("web".into(), None).remove(0);
        assert_eq!((hit.latency, hit.detail), (Some(7), i18n::tf(key, &[("percent", Arg::Str(percent.into()))])));
    };
    edit(|row| {
        row.latency = Some(7);
        (row.disk.alert, row.memory.alert, row.cpu.alert) = (Some(1), Some(2), Some(3));
        (row.current.values.memory, row.current.values.cpu) = (Some(920), Some(910));
        row.filesystems = vec![filesystem("/", 100, 95, 5)];
    });
    detail("ui-search-disk", "95%");
    edit(|row| row.filesystems.clear());
    detail("ui-search-memory", "92%");
    edit(|row| row.memory.alert = None);
    detail("ui-sidebar-cpu", "91%");
    edit(|row| row.current.values.cpu = None);
    detail("ui-host-status-connected", "");
}

#[tokio::test(start_paused = true)]
async fn the_sidebar_tone_follows_the_alarm_of_the_shown_reading() {
    use crate::hosts::SidebarTone;
    let env = env().await;
    env.limits(90, 90, 90).await;
    env.push(&[(A, 1)]);
    for (cpu, above, alert, disk, full, tone, text) in [
        (None, false, false, None, false, SidebarTone::Normal, ""),
        (Some(800), false, false, Some(80), false, SidebarTone::Normal, "CPU 80%"),
        (Some(950), true, false, Some(95), false, SidebarTone::High, "CPU 95%"),
        (Some(950), true, true, None, false, SidebarTone::Alert, "CPU 95%"),
        (Some(230), false, false, Some(95), true, SidebarTone::Alert, "Disk 95%"),
        (Some(230), false, false, None, true, SidebarTone::Normal, "CPU 23%"),
    ] {
        {
            let mut state = env.monitor.inner.lock();
            let row = state.rows.get_mut(&A).unwrap();
            row.current.values.cpu = cpu;
            (row.cpu.above, row.cpu.alert, row.disk.alert) = (above.then_some(0), alert.then_some(1), full.then_some(2));
            row.filesystems = disk.map(|used| filesystem("/", 100, used, 100 - used)).into_iter().collect();
            row.usage_dirty = true;
        }
        let usage = env.monitor.usage_since(None).changed.remove(0);
        assert_eq!(
            (usage.sidebar_tone, usage.sidebar_text.as_str()),
            (Some(tone), text),
            "{cpu:?} {above} {alert} {disk:?} {full}"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn the_details_of_a_host_mark_what_is_missing() {
    let env = env().await;
    let host = named(&env, "web").await;
    env.push(&[(host, 1)]);
    let mut row = env.app.hosts().row(host.to_string()).unwrap();
    (row.jump, row.tags, row.last_used) = (String::new(), vec!["db".into(), "eu".into()], String::new());
    let mut usage = env.monitor.usage_since(None).changed.remove(0);
    usage.os_text = "Ubuntu 24.04 LTS".into();
    usage.kernel_text = "6.8.0-48".into();
    for (short, uptime, summary) in [
        ("Ubuntu 24.04", "41 d 6 h", "Ubuntu 24.04 · Up for 41 d 6 h"),
        ("", "41 d 6 h", "Up for 41 d 6 h"),
        ("Ubuntu 24.04", "", "Ubuntu 24.04"),
    ] {
        (usage.os_short_text, usage.uptime_text) = (short.into(), uptime.into());
        assert_eq!(host_details(row.clone(), Some(usage.clone())).summary, summary);
    }
    let shown = |usage| {
        let lines = host_details(row.clone(), usage).lines;
        lines.into_iter().map(|line| (line.id, line.value, line.mono)).collect::<Vec<_>>()
    };
    let expect = |os: &str, kernel: &str| {
        [
            ("os", os, false),
            ("kernel", kernel, true),
            ("uptime", "—", false),
            ("auth", &row.auth, false),
            ("jump", "None", false),
            ("tags", "db · eu", false),
            ("last-used", "—", false),
        ]
        .map(|(id, value, mono)| (id.to_owned(), value.to_owned(), mono))
    };
    assert_eq!(shown(Some(usage)), expect("Ubuntu 24.04 LTS", "6.8.0-48"));
    assert_eq!(shown(None), expect("—", "—"));
}

pub(crate) async fn kept_disk_alert(env: &Env) -> (String, u64) {
    env.limits(90, 90, 90).await;
    env.mock.set_filesystems(A, Some(vec![filesystem("/data", 100, 95, 5)]));
    env.started(&[(A, 1)]).await;
    env.tick().await;
    let id = format!("disk-{A}");
    let serial = env.serial(&id).unwrap();
    (id, serial)
}

#[tokio::test(start_paused = true)]
async fn a_kept_disk_alert_ends_when_the_host_turns_unsupported() {
    let env = env().await;
    let (id, serial) = kept_disk_alert(&env).await;
    env.mock.set_monitor(A, MockMonitor::Unsupported);
    env.tick().await;
    assert_eq!(env.host(A).usage.status, MonitorStatus::Starting);
    assert_eq!((env.levels(A).2, env.serial(&id)), (Alert, Some(serial)));
    env.ticks(4).await;
    assert_eq!(env.calls(method::OPEN_MONITOR), 1);
    env.tick().await;
    assert_eq!(env.calls(method::OPEN_MONITOR), 2);
    assert_eq!(env.host(A).usage.status, MonitorStatus::Unsupported);
    assert_eq!(env.levels(A).2, Normal);
    assert!(env.alerts().is_empty());
    let before = env.notices();
    env.tick().await;
    assert_eq!(env.notices() - before, 1);
}

#[tokio::test(start_paused = true)]
async fn a_kept_disk_alert_ends_after_three_minutes_without_capacity() {
    let env = env().await;
    let (id, serial) = kept_disk_alert(&env).await;
    env.mock.set_monitor(A, MockMonitor::Paused);
    env.tick().await;
    assert_eq!(env.host(A).usage.status, MonitorStatus::Paused);
    for tick in 1..180 {
        env.tick().await;
        assert_eq!((env.levels(A).2, env.serial(&id)), (Alert, Some(serial)), "{tick}");
    }
    assert_eq!(env.calls(method::MONITOR_DISKS), 1);
    let before = env.notices();
    env.tick().await;
    assert_eq!(env.notices() - before, 1);
    assert_eq!(env.levels(A).2, Normal);
    assert!(env.alerts().is_empty());
    env.mock.set_monitor(A, MockMonitor::Demo);
    env.ticks(6).await;
    assert_eq!(env.host(A).usage.status, MonitorStatus::Live);
    assert_eq!(env.calls(method::MONITOR_DISKS), 2);
    assert!(env.serial(&id).unwrap() > serial);
}

#[tokio::test(start_paused = true)]
async fn set_limit_before_the_settings_are_read_is_refused_with_its_text() {
    set_clock(T0);
    let rec = Arc::new(Recorder::default());
    let app = App::with_backend(MockBackend::new(MockScenario::FirstRun), rec, tokio::runtime::Handle::current());
    let refused = Err(AppError::Failed {
        message: crate::errors::error_text(&BackendError::Unavailable).render("en"),
    });
    assert_eq!(app.monitor().set_limit(MonitorMetric::Disk, 50).await, refused);
    assert_eq!(app.monitor().set_limits(10, 20, 30).await, refused);
    assert_eq!(app.monitor().state().disk_limit, 85);
}

#[tokio::test(start_paused = true)]
async fn lowering_the_disk_limit_alerts_at_once() {
    let env = env().await;
    env.limits(90, 90, 90).await;
    env.mock.set_filesystems(A, Some(vec![filesystem("/data", 100, 85, 15)]));
    env.started(&[(A, 1)]).await;
    env.tick().await;
    assert_eq!(env.levels(A).2, Normal);
    env.limits(90, 90, 80).await;
    assert_eq!(env.levels(A).2, Alert);
    let id = format!("disk-{A}");
    let first = env.serial(&id).unwrap();
    assert_eq!(env.monitor.snapshot("en").alerts[0].body, "/data is 85% full");
    env.limits(90, 90, 90).await;
    assert_eq!(env.levels(A).2, Normal);
    assert!(env.alerts().is_empty());
    env.limits(90, 90, 84).await;
    assert!(env.serial(&id).unwrap() > first);
    assert_eq!(env.calls(method::MONITOR_DISKS), 1);
}

#[tokio::test(start_paused = true)]
async fn a_distrusted_line_clears_the_alerts() {
    let env = env().await;
    env.limits(90, 90, 90).await;
    env.mock.set_monitor(A, scripted(cpus(&[950; 300])));
    env.mock.set_filesystems(A, Some(vec![filesystem("/data", 100, 95, 5)]));
    env.started(&[(A, 1)]).await;
    env.ticks(62).await;
    assert_eq!(env.levels(A), (Alert, Normal, Alert));
    let disk = format!("disk-{A}");
    let first = env.serial(&disk).unwrap();
    env.mock.set_monitor_current(A, false);
    env.ticks(58).await;
    assert_eq!(env.alerts().len(), 2);
    env.tick().await;
    assert_eq!((env.calls(method::MONITOR_CURRENT), env.calls(method::MONITOR_DISKS)), (3, 2));
    assert_eq!(env.host(A).usage.status, MonitorStatus::Starting);
    until("the stale link was dropped", || env.mock.monitors_dropped() == 1).await;
    assert_eq!(env.levels(A), (Normal, Normal, Normal));
    assert!(env.alerts().is_empty());
    env.mock.set_monitor_current(A, true);
    env.mock.set_filesystems(A, Some(vec![filesystem("/new", 100, 96, 4)]));
    env.tick().await;
    assert_eq!(env.calls(method::OPEN_MONITOR), 2);
    env.tick().await;
    assert_eq!(env.levels(A), (Normal, Normal, Alert));
    assert!(env.serial(&disk).unwrap() > first);
    assert_eq!(env.monitor.snapshot("en").alerts[0].body, "/new is 96% full");
}

#[tokio::test(start_paused = true)]
async fn losing_capacity_clears_the_disk_alert() {
    let env = env().await;
    env.limits(90, 90, 90).await;
    env.mock.set_filesystems(A, Some(vec![filesystem("/data", 100, 95, 5)]));
    env.started(&[(A, 1)]).await;
    env.tick().await;
    let id = format!("disk-{A}");
    let serial = env.serial(&id).unwrap();
    env.mock.fail_next(method::MONITOR_DISKS, BackendError::Unavailable);
    env.ticks(60).await;
    assert_eq!(env.calls(method::MONITOR_DISKS), 2);
    assert_eq!(env.levels(A).2, Alert);
    assert_eq!(env.serial(&id), Some(serial));
    env.mock.set_filesystems(A, None);
    env.ticks(60).await;
    assert_eq!(env.calls(method::MONITOR_DISKS), 3);
    assert_eq!(env.levels(A).2, Normal);
    assert!(env.alerts().is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_limit_of_zero_is_off() {
    let env = env().await;
    env.limits(90, 90, 90).await;
    env.mock.set_monitor(A, scripted(cpus(&[950; 200])));
    env.mock.set_filesystems(A, Some(vec![filesystem("/data", 100, 95, 5)]));
    env.started(&[(A, 1)]).await;
    env.ticks(62).await;
    assert_eq!(env.levels(A), (Alert, Normal, Alert));
    assert_eq!(env.alerts().len(), 2);
    env.limits(0, 90, 0).await;
    assert_eq!(env.levels(A), (Normal, Normal, Normal));
    assert!(env.alerts().is_empty());
    for tick in 1..=70 {
        env.tick().await;
        assert_eq!(env.levels(A), (Normal, Normal, Normal), "{tick}");
    }
    assert_eq!(env.calls(method::MONITOR_DISKS), 3);
    assert!(env.alerts().is_empty());
}

#[tokio::test(start_paused = true)]
async fn changing_a_limit_judges_again() {
    let env = env().await;
    env.limits(90, 90, 90).await;
    env.mock.set_monitor(A, scripted(cpus(&[850; 200])));
    env.mock.set_monitor(B, scripted(cpus(&[950; 200])));
    env.started(&[(A, 1), (B, 1)]).await;
    env.ticks(10).await;
    assert_eq!((env.levels(A).0, env.levels(B).0), (Normal, High));
    env.limits(80, 90, 90).await;
    assert_eq!((env.levels(A).0, env.levels(B).0), (Normal, Normal));
    env.tick().await;
    assert_eq!((env.levels(A).0, env.levels(B).0), (High, High));
    env.ticks(59).await;
    assert_eq!((env.levels(A).0, env.levels(B).0), (High, High));
    assert!(env.alerts().is_empty());
    env.tick().await;
    assert_eq!((env.levels(A).0, env.levels(B).0), (Alert, Alert));
    let (a, b) = (format!("cpu-{A}"), format!("cpu-{B}"));
    let serial = env.serial(&b).unwrap();
    assert!(env.serial(&a).is_some());
    env.limits(92, 90, 90).await;
    assert_eq!((env.levels(A).0, env.levels(B).0), (Normal, Alert));
    assert_eq!((env.serial(&a), env.serial(&b)), (None, Some(serial)));
    assert_eq!(
        env.monitor.snapshot("en").alerts[0].body,
        Text::new("monitor-alert-cpu").arg("limit", Arg::Num(92)).render("en")
    );
    env.limits(97, 90, 90).await;
    assert_eq!(env.levels(B).0, Normal);
    assert!(env.alerts().is_empty());
}

#[tokio::test(start_paused = true)]
async fn leaving_clears_the_alert() {
    let env = env().await;
    env.limits(90, 90, 90).await;
    env.mock.set_monitor(A, scripted(cpus(&[950; 300])));
    env.mock.set_filesystems(A, Some(vec![filesystem("/data", 100, 95, 5)]));
    env.started(&[(A, 1)]).await;
    env.ticks(62).await;
    assert_eq!(env.alerts().len(), 2);
    let disk = format!("disk-{A}");
    let first = env.serial(&disk).unwrap();
    env.push(&[]);
    assert!(env.alerts().is_empty());
    env.push(&[(A, 2)]);
    assert!(env.alerts().is_empty());
    env.tick().await;
    assert_eq!(env.monitor.state().hosts[0].status, MonitorStatus::Live);
    env.tick().await;
    assert_eq!(env.levels(A), (Normal, Normal, Alert));
    let second = env.serial(&disk).unwrap();
    assert!(second > first);
    env.monitor.set_enabled(false).await.unwrap();
    assert!(env.alerts().is_empty());
    env.monitor.set_enabled(true).await.unwrap();
    env.tick().await;
    assert_eq!(env.calls(method::OPEN_MONITOR), 3);
    assert!(env.alerts().is_empty());
    env.tick().await;
    assert!(env.serial(&disk).unwrap() > second);
}

#[tokio::test(start_paused = true)]
async fn alert_text_is_clean() {
    let env = env().await;
    env.limits(90, 90, 90).await;
    let host = named(&env, "we\u{7}b\u{1b}").await;
    let path = format!("/\u{7}{}", "p".repeat(300));
    env.mock.set_filesystems(host, Some(vec![filesystem(&path, 100, 95, 5)]));
    env.started(&[(host, 1)]).await;
    env.tick().await;
    assert_eq!(env.host(host).filesystems[0].path.chars().count(), 256);
    let alerts = env.monitor.snapshot("en").alerts;
    assert_eq!(alerts.len(), 1);
    let alert = &alerts[0];
    assert_eq!(alert.title, "web");
    assert!(!alert.title.contains(char::is_control) && !alert.body.contains(char::is_control));
    assert!(alert.body.chars().count() <= 200);
    assert!(alert.body.contains("95%"), "{}", alert.body);
    assert_eq!(alert.body, format!("/{} is 95% full", "p".repeat(159)));
}

#[tokio::test(start_paused = true)]
async fn alert_text_follows_the_language() {
    let env = env().await;
    env.limits(90, 90, 90).await;
    env.mock.set_monitor(A, scripted(cpus(&[950; 100])));
    env.mock.set_filesystems(A, Some(vec![filesystem("/data", 100, 95, 5)]));
    env.started(&[(A, 1)]).await;
    env.ticks(62).await;
    let bodies = |lang: &str| -> Vec<String> { env.monitor.snapshot(lang).alerts.into_iter().map(|alert| alert.body).collect() };
    assert_eq!(bodies("zh-Hans"), ["CPU 使用率持续 1 分钟超过 90%", "/data 已用 95%"]);
    assert_eq!(bodies("en"), ["CPU has been above 90% for a minute", "/data is 95% full"]);
}

#[tokio::test(start_paused = true)]
async fn a_live_host_carries_its_usage_texts() {
    let env = env().await;
    env.started(&[(A, 1)]).await;
    env.ticks(2).await;
    until("a sample with CPU and capacity", || {
        let usage = env.host(A).usage;
        usage.cpu.is_some() && usage.disk.is_some()
    })
    .await;
    let a = env.host(A);
    let usage = &a.usage;
    assert_eq!(usage.cpu_text, format::percent(usage.cpu.unwrap()));
    assert_eq!(usage.memory_text, format::percent(usage.memory.unwrap()));
    assert_eq!(usage.disk_text, format::percent(usage.disk.unwrap()));
    let (whole, fraction) = usage.load_text.split_once('.').unwrap();
    assert!(
        !whole.is_empty() && whole.chars().all(|c| c.is_ascii_digit()) && fraction.len() == 2 && fraction.chars().all(|c| c.is_ascii_digit()),
        "{}",
        usage.load_text
    );
    assert_eq!(
        usage.network_text,
        format!("{} / {}", format::short_rate(a.rx.unwrap()), format::short_rate(a.tx.unwrap()))
    );
    assert_eq!(usage.uptime_text, format::uptime(a.uptime.unwrap(), "en"));
    assert_eq!(usage.note, "");
    assert_eq!(env.monitor.state().hosts, [a.usage]);
}

#[tokio::test(start_paused = true)]
async fn a_host_without_values_has_empty_texts_and_a_note() {
    let env = env().await;
    let (starting, first) = (Uuid::from_u128(5), Uuid::from_u128(6));
    let _opening = env.mock.gate(method::OPEN_MONITOR, 1);
    let _querying = env.mock.gate(method::MONITOR_DISKS, 1);
    env.push(&[(starting, 1)]);
    drain().await;
    env.mock.set_monitor(B, MockMonitor::Paused);
    env.mock.set_monitor(C, MockMonitor::Unsupported);
    env.push(&[(starting, 1), (B, 1), (C, 1)]);
    env.tick().await;
    let texts = |usage: &HostUsage| {
        [
            &usage.cpu_text,
            &usage.memory_text,
            &usage.disk_text,
            &usage.load_text,
            &usage.network_text,
            &usage.uptime_text,
        ]
        .map(String::clone)
    };
    let notes: Vec<(MonitorStatus, [String; 6], String)> = env
        .monitor
        .snapshot("en")
        .hosts
        .iter()
        .map(|usage| (usage.status, texts(usage), usage.note.clone()))
        .collect();
    let empty = || [""; 6].map(String::from);
    assert_eq!(
        notes,
        [
            (MonitorStatus::Paused, empty(), "Paused: the host's session limit is reached".to_owned()),
            (MonitorStatus::Unsupported, empty(), "Not supported on this host".to_owned()),
            (MonitorStatus::Starting, empty(), "Reading…".to_owned()),
        ]
    );
    env.push(&[(starting, 1), (B, 1), (C, 1), (first, 1)]);
    env.tick().await;
    env.live_on(first).await;
    env.tick().await;
    let usage = env
        .monitor
        .snapshot("en")
        .hosts
        .into_iter()
        .find(|usage| usage.connection == first.to_string())
        .unwrap();
    assert_eq!(env.seq(first), 1);
    assert_eq!((usage.cpu_text.as_str(), usage.disk_text.as_str(), usage.network_text.as_str()), ("", "", ""));
    assert_eq!(usage.memory_text, format::percent(usage.memory.unwrap()));
}

#[tokio::test(start_paused = true)]
async fn the_system_is_read_once_a_line_and_the_latency_every_sample() {
    let env = env().await;
    let system = |os: &str, kernel: &str| rokan_core::collect::System {
        os: os.into(),
        short: format!("{os} short"),
        distro_id: "custom\u{202E}".into(),
        kernel: kernel.into(),
    };
    env.mock.set_system(A, system("Ubuntu\u{202E} 24.04\u{7}", "6.8.0-48\n"));
    env.mock.set_latency(A, std::time::Duration::from_micros(31_600));
    env.started(&[(A, 1)]).await;
    env.ticks(2).await;
    let texts = |env: &Env| {
        let usage = env.host(A).usage;
        (usage.os_text, usage.os_short_text, usage.kernel_text, usage.latency, usage.latency_text)
    };
    assert_eq!(env.host(A).usage.distro_id, "custom");
    let ubuntu: (String, String, String) = ("Ubuntu 24.04".into(), "Ubuntu 24.04 short".into(), "6.8.0-48".into());
    assert_eq!(texts(&env), (ubuntu.0.clone(), ubuntu.1.clone(), ubuntu.2.clone(), Some(32), "32 ms".into()));
    env.mock.set_system(A, system("Debian 12", "6.1.0"));
    env.mock.set_latency(A, std::time::Duration::from_millis(118));
    env.ticks(DISKS_EVERY as usize + 1).await;
    assert_eq!(texts(&env), (ubuntu.0, ubuntu.1, ubuntu.2, Some(118), "118 ms".into()));
    env.push_on(&[(A, 1, 2)]);
    assert_eq!(texts(&env), (String::new(), String::new(), String::new(), None, String::new()));
    env.ticks(3).await;
    assert_eq!(
        texts(&env),
        ("Debian 12".into(), "Debian 12 short".into(), "6.1.0".into(), Some(118), "118 ms".into())
    );
    assert_eq!(env.monitor.state().hosts, [env.host(A).usage]);
}

#[tokio::test(start_paused = true)]
async fn a_ping_without_an_answer_holds_back_no_sample() {
    let env = env().await;
    let _held = env.mock.gate(method::MONITOR_PING, 1);
    env.started(&[(A, 1)]).await;
    env.ticks(1).await;
    assert!(env.host(A).usage.memory.is_some());
    assert_eq!((env.host(A).usage.latency, env.live(A).len()), (None, 1));
    env.ticks(2).await;
    assert_eq!((env.host(A).usage.latency, env.live(A).len()), (Some(32), 3));
}

#[tokio::test(start_paused = true)]
async fn the_system_is_read_apart_from_the_disks_and_again_after_a_failure() {
    let env = env().await;
    env.mock.fail_next(method::MONITOR_DISKS, BackendError::Unavailable);
    env.started(&[(A, 1)]).await;
    env.ticks(1).await;
    assert_eq!(env.host(A).usage.kernel_text, "6.8.0-48-generic");
    env.mock.fail_next(method::MONITOR_SYSTEM, BackendError::Unavailable);
    env.push_on(&[(A, 1, 2)]);
    env.ticks(3).await;
    assert!(env.host(A).usage.memory.is_some());
    assert_eq!(env.host(A).usage.kernel_text, "");
    env.ticks(SYSTEM_RETRY as usize).await;
    assert_eq!(env.host(A).usage.kernel_text, "6.8.0-48-generic");
}

#[tokio::test(start_paused = true)]
async fn alerting_hosts_reach_the_host_table() {
    let (app, mock, rec) = make(MockScenario::Showcase).await;
    app.hosts().reload().await.unwrap();
    let env = env_of(app, mock, rec);
    let host = SHOWCASE_HOSTS[0];
    env.limits(90, 90, 90).await;
    env.mock.set_filesystems(host, Some(vec![filesystem("/data", 100, 95, 5)]));
    env.started(&[(host, 1)]).await;
    env.tick().await;
    let hosts_notices = || env.rec.changed().iter().filter(|model| **model == ModelId::Hosts).count();
    let before = hosts_notices();
    env.tick().await;
    assert_eq!(env.app.hosts().state().alerting, 1);
    assert_eq!(hosts_notices(), before + 1);
    env.ticks(3).await;
    assert_eq!(hosts_notices(), before + 1);
    env.push(&[]);
    env.tick().await;
    assert_eq!(env.app.hosts().state().alerting, 0);
}

#[cfg(feature = "mock")]
async fn seeded_env() -> Env {
    let (app, mock, rec) = make(MockScenario::Showcase).await;
    let _ = app.mock.set(mock.clone());
    app.hosts().reload().await.unwrap();
    env_of(app, mock, rec)
}

#[cfg(feature = "mock")]
impl Env {
    fn rows(&self, count: u32) -> Vec<String> {
        self.app.hosts().rows(0, count).rows.into_iter().map(|row| row.id).collect()
    }

    fn collected(&self) -> Vec<String> {
        let mut hosts: Vec<String> = self.monitor.state().hosts.into_iter().map(|usage| usage.connection).collect();
        hosts.sort();
        hosts
    }
}

#[cfg(feature = "mock")]
fn sorted(mut ids: Vec<String>) -> Vec<String> {
    ids.sort();
    ids
}

#[cfg(feature = "mock")]
#[tokio::test(start_paused = true)]
async fn a_seed_clamps_repeats_shrinks_and_clears() {
    let env = seeded_env().await;
    let all = env.rows(100);
    assert_eq!(all.len(), SHOWCASE_HOSTS.len());
    assert_eq!(env.app.mock_monitor_hosts(100), all.len() as u32);
    env.ticks(2).await;
    assert_eq!(env.calls(method::OPEN_MONITOR), all.len());
    assert_eq!(env.app.mock_monitor_hosts(all.len() as u32), all.len() as u32);
    env.ticks(2).await;
    assert_eq!(env.calls(method::OPEN_MONITOR), all.len());
    assert_eq!(env.app.mock_monitor_hosts(2), 2);
    assert_eq!(env.collected(), sorted(env.rows(2)));
    assert_eq!(env.app.mock_monitor_hosts(0), 0);
    assert!(env.collected().is_empty());
}

#[cfg(feature = "mock")]
#[tokio::test(start_paused = true)]
async fn a_seed_is_inert_while_monitoring_is_off() {
    let env = seeded_env().await;
    env.monitor.set_enabled(false).await.unwrap();
    assert_eq!(env.app.mock_monitor_hosts(3), 3);
    assert!(env.collected().is_empty());
    env.ticks(2).await;
    assert_eq!(env.calls(method::OPEN_MONITOR), 0);
    env.monitor.set_enabled(true).await.unwrap();
    assert_eq!(env.collected(), sorted(env.rows(3)));
}

#[cfg(feature = "mock")]
#[tokio::test(start_paused = true)]
async fn a_real_session_replaces_the_seed() {
    let env = seeded_env().await;
    let plain: Vec<String> = [0, 7, 8, 9, 10, 11].map(|n| SHOWCASE_HOSTS[n].to_string()).to_vec();
    let seeded = env.rows(3);
    let inside = Uuid::parse_str(seeded.iter().find(|id| plain.contains(id)).unwrap()).unwrap();
    let outside = Uuid::parse_str(env.rows(100).iter().find(|id| plain.contains(id) && !seeded.contains(id)).unwrap()).unwrap();
    assert_eq!(env.app.mock_monitor_hosts(3), 3);
    env.ticks(2).await;
    assert_eq!(env.calls_for(method::OPEN_MONITOR, inside), 1);
    let first = connected(&env, inside).await;
    until("the session replaced the seed", || env.collected() == [inside.to_string()]).await;
    env.tick().await;
    assert_eq!(env.calls_for(method::OPEN_MONITOR, inside), 2);
    env.app.sessions().close_session(first);
    until("the session ended", || env.collected().is_empty()).await;
    assert_eq!(env.app.mock_monitor_hosts(3), 3);
    assert_eq!(env.collected(), sorted(seeded));
    let second = connected(&env, outside).await;
    until("the session replaced the seed", || env.collected() == [outside.to_string()]).await;
    assert_eq!(env.app.mock_monitor_hosts(3), 0);
    assert_eq!(env.collected(), [outside.to_string()]);
    assert!(env.app.mock_disconnect(second.clone()));
    until("the session dropped", || env.collected().is_empty()).await;
    assert!(env.app.mock_reconnected(second));
    until("the session came back", || env.collected() == [outside.to_string()]).await;
}

#[tokio::test(start_paused = true)]
async fn a_filesystem_over_the_limit_is_marked() {
    let env = env().await;
    env.limits(90, 90, 50).await;
    env.mock
        .set_filesystems(A, Some(vec![filesystem("/", 1000, 400, 600), filesystem("/data", 4096, 3277, 819)]));
    env.started(&[(A, 1)]).await;
    env.tick().await;
    let levels = || -> Vec<MonitorLevel> { env.host(A).filesystems.iter().map(|f| f.level).collect() };
    assert_eq!(levels(), [Normal, Alert]);
    for f in env.host(A).filesystems {
        assert_eq!(f.percent_text, format::percent(f.permille.unwrap()));
        assert_eq!(
            (f.used_text, f.available_text),
            (format::short_size(f.used, f.total), format::short_size(f.available, f.total))
        );
    }
    let data = &env.host(A).filesystems[1];
    assert_eq!((data.percent_text.as_str(), data.used_text.as_str()), ("80%", "3.2 K"));
    assert_eq!(data.share_text, "3.2 / 4.0 KB");
    env.monitor.set_limit(MonitorMetric::Disk, 0).await.unwrap();
    assert_eq!(levels(), [Normal, Normal]);
    env.monitor.set_limit(MonitorMetric::Disk, 30).await.unwrap();
    assert_eq!(levels(), [Alert, Alert]);
    assert_eq!(env.calls(method::MONITOR_DISKS), 1);
}

#[tokio::test(start_paused = true)]
async fn a_filesystem_without_a_permille_has_no_percent_text() {
    let env = env().await;
    env.mock.set_filesystems(A, Some(vec![filesystem("/empty", 0, 0, 0)]));
    env.started(&[(A, 1)]).await;
    env.tick().await;
    let empty = &env.host(A).filesystems[0];
    assert_eq!((empty.permille, empty.percent_text.as_str(), empty.level), (None, "", Normal));
}

#[tokio::test(start_paused = true)]
async fn set_limit_changes_only_its_metric() {
    let env = env().await;
    let limits = || {
        let state = env.monitor.state();
        (state.cpu_limit, state.memory_limit, state.disk_limit)
    };
    env.limits(80, 70, 60).await;
    env.monitor.set_limit(MonitorMetric::Memory, 55).await.unwrap();
    assert_eq!(limits(), (80, 55, 60));
    env.monitor.set_limit(MonitorMetric::Cpu, 85).await.unwrap();
    assert_eq!(limits(), (85, 55, 60));
    env.limits(10, 20, 30).await;
    assert_eq!(limits(), (10, 20, 30));
    env.limits(10, 20, 150).await;
    assert_eq!(limits(), (10, 20, 99));
    env.monitor.set_limit(MonitorMetric::Cpu, 150).await.unwrap();
    assert_eq!(limits(), (99, 20, 99));
    let stored = env.app.core.settings.monitor_limits();
    assert_eq!((stored.cpu, stored.memory, stored.disk), (99, 20, 99));
}

#[test]
fn the_axis_steps_through_the_ladder() {
    for (peak, top) in [
        (8, 10),
        (9, 15),
        (12, 15),
        (13, 20),
        (16, 20),
        (17, 30),
        (24, 30),
        (25, 50),
        (40, 50),
        (41, 100),
    ] {
        assert_eq!(axis(peak).top, f64::from(top));
        assert_eq!(axis(peak * 1024).top, f64::from(top) * 1024.0);
    }
    assert!(axis(u64::MAX).top >= u64::MAX as f64 / 0.8);
}

#[test]
fn a_plain_axis_marks_its_top_and_half_in_the_language() {
    for (top, lang, ticks) in [(1.5, "en", ["1.50", "0.75"]), (1.5, "ru", ["1,50", "0,75"]), (0., "zh-Hans", ["0.00", "0.00"])] {
        assert_eq!(axis_ticks_in(top, lang), ticks);
    }
}

#[test]
fn the_axis_writes_its_texts() {
    let labels = |peak| {
        let axis = axis(peak);
        (axis.top_text, axis.half_text)
    };
    assert_eq!(labels(0), ("1B".into(), "0.5B".into()));
    assert_eq!(labels(1), ("1.5B".into(), "0.75B".into()));
    assert_eq!(labels(1024), ("1.5K".into(), "0.75K".into()));
    assert_eq!(labels(2 * 1024 * 1024), ("3M".into(), "1.5M".into()));
}

struct Probe {
    monitor: Arc<Monitor>,
    free: Mutex<Vec<bool>>,
}

impl std::task::Wake for Probe {
    fn wake(self: Arc<Self>) {
        let free = self.monitor.inner.state.try_lock().is_ok();
        self.free.lock().unwrap().push(free);
    }
}

#[tokio::test(start_paused = true)]
async fn lease_waiters_are_woken_after_the_lock_is_released() {
    for case in 0..5 {
        let env = env().await;
        env.started(&[(A, 1)]).await;
        let Leased::Ready(lease) = env.monitor.lease(A) else {
            panic!("no collector");
        };
        let probe = Arc::new(Probe {
            monitor: env.monitor.clone(),
            free: Mutex::default(),
        });
        let waker = std::task::Waker::from(probe.clone());
        let mut notified = std::pin::pin!(lease.released.notified());
        assert!(notified.as_mut().poll(&mut std::task::Context::from_waker(&waker)).is_pending());
        match case {
            0 => env.push(&[]),
            1 => env.push(&[(A, 2)]),
            2 => {
                env.mock.fail_next(method::MONITOR_SAMPLE, BackendError::Unavailable);
                env.tick().await;
            }
            3 => env.monitor.set_enabled(false).await.unwrap(),
            _ => env.monitor.close(),
        }
        assert_eq!(*probe.free.lock().unwrap(), [true], "case {case}");
    }
}

type Probed = Result<Option<AgentInfo>, AgentFault>;

const SERVER_NOW: u64 = 1_765_000_000;

const MAC: AgentTarget = AgentTarget {
    system: AgentSystem::Mac,
    arch: AgentArch::Aarch64,
};

fn detected(target: AgentTarget, installed: Installed) -> MockAgent {
    agent(Ok(Some(AgentInfo {
        target,
        ..AgentInfo::linux(installed)
    })))
}

pub(crate) fn probed(installed: Installed) -> Probed {
    Ok(Some(AgentInfo::linux(installed)))
}

pub(crate) fn agent(probe: Probed) -> MockAgent {
    MockAgent {
        probe,
        install: Ok(()),
        uninstall: Ok(()),
        upgrade: Ok(()),
        root_check: Ok(()),
        past: None,
    }
}

fn shown(state: MonitorAgentState, text: &'static str, note: Option<&'static str>) -> Option<MonitorAgent> {
    Some(MonitorAgent {
        state,
        text: if state == MonitorAgentState::Running && note.is_none() {
            format!("Running · {}", rokan_core::collect::AGENT_VERSION)
        } else {
            Text::new(text).render("en")
        },
        detail: matches!(state, MonitorAgentState::Absent | MonitorAgentState::Denied | MonitorAgentState::Installing)
            .then(|| Text::new("monitor-agent-root-note").render("en")),
        purpose: Some(Text::new("monitor-needs-agent-detail").render("en")),
        note: note.map(|id| Text::new(id).render("en")).unwrap_or_default(),
        failed: note.is_some(),
        others: 0,
    })
}

fn past(seconds: u64, step: u64) -> Past {
    Past {
        now: SERVER_NOW,
        epoch: 1,
        points: (0..seconds / step)
            .map(|i| Point {
                at: SERVER_NOW - seconds + step + i * step,
                summary: Summary {
                    cpu: Some(100 + (i % 7) as u16),
                    ..Summary::default()
                },
            })
            .collect(),
    }
}

fn busy(result: Result<(), AppError>) -> bool {
    matches!(result, Err(AppError::Failed { message }) if message == Text::new("monitor-agent-busy").render("en"))
}

impl Env {
    fn agent(&self, host: Uuid) -> Option<MonitorAgent> {
        self.host(host).agent
    }

    fn reserved(&self, host: Uuid) -> bool {
        self.monitor.inner.lock().agents.contains_key(&host)
    }

    fn tier(&self, host: Uuid, tier: MonitorTier) -> usize {
        self.monitor.history(host.to_string(), tier).points.len()
    }
}

#[tokio::test(start_paused = true)]
async fn freebsd_probe_is_unsupported() {
    let env = env().await;
    env.mock.set_monitor(A, MockMonitor::Unsupported);
    env.mock.set_agent(A, agent(Err(AgentFault::Failed(AgentFailure::UnsupportedSystem))));
    env.started(&[(A, 1)]).await;
    env.ticks(2).await;
    assert_eq!(env.agent(A), shown(MonitorAgentState::Unsupported, "monitor-agent-unsupported-system", None));
    assert!(matches!(env.monitor.install_agent(A.to_string()).await, Err(AppError::Failed { message })
        if message == Text::new("monitor-agent-unsupported-system").render("en")));
    assert_eq!((env.calls(method::AGENT_PROBE), env.calls(method::AGENT_INSTALL)), (1, 0));
}

#[tokio::test(start_paused = true)]
async fn a_mac_without_ssh_monitoring_can_install_the_agent() {
    let env = env().await;
    env.mock.set_monitor(A, MockMonitor::Unsupported);
    env.mock.set_agent(A, detected(MAC, Installed::Absent));
    env.started(&[(A, 1)]).await;
    env.ticks(2).await;
    assert_eq!(env.agent(A), shown(MonitorAgentState::Absent, "monitor-agent-absent", None));
    env.monitor.install_agent(A.to_string()).await.unwrap();
    env.tick().await;
    assert_eq!(env.calls(method::AGENT_INSTALL), 1);
}

#[tokio::test(start_paused = true)]
async fn a_live_host_is_probed_once_and_an_absent_agent_waits_for_the_user() {
    let env = env().await;
    env.mock.set_agent(A, agent(probed(Installed::Absent)));
    env.started(&[(A, 1)]).await;
    env.ticks(2).await;
    assert_eq!(env.calls(method::AGENT_PROBE), 1);
    assert_eq!(env.agent(A), shown(MonitorAgentState::Absent, "monitor-agent-absent", None));
    env.mock.fail_next(method::MONITOR_SAMPLE, BackendError::Unavailable);
    env.ticks(8).await;
    assert_eq!(env.calls(method::OPEN_MONITOR), 2);
    assert_eq!(env.host(A).usage.status, MonitorStatus::Live);
    assert_eq!((env.calls(method::AGENT_PROBE), env.calls(method::AGENT_INSTALL)), (1, 0));
    assert_eq!(env.agent(A), shown(MonitorAgentState::Absent, "monitor-agent-absent", None));
}

#[tokio::test(start_paused = true)]
async fn agent_actions_while_locked() {
    let (app, mock, rec) = make(MockScenario::Locked).await;
    let env = env_of(app, mock, rec);
    env.mock.set_agent(A, agent(probed(Installed::Absent)));
    env.started(&[(A, 1)]).await;
    env.ticks(2).await;
    let probes = env.calls(method::AGENT_PROBE);
    assert!(probes >= 1);
    assert_eq!(env.agent(A), None);
    env.tick().await;
    assert!(env.calls(method::AGENT_PROBE) > probes);
    env.app.unlock(crate::backend::mock::TEST_PASSWORD.into()).await;
    assert!(!env.app.state().lock.locked);
    env.tick().await;
    assert_eq!(env.agent(A), shown(MonitorAgentState::Absent, "monitor-agent-absent", None));
}

#[tokio::test(start_paused = true)]
async fn exec_only_hosts_can_probe_without_sftp() {
    let env = env().await;
    env.mock.set_monitor(A, MockMonitor::SlowDemo);
    env.mock.set_agent(A, agent(probed(Installed::Absent)));
    env.mock.set_agent(B, agent(Ok(None)));
    env.mock.set_agent(C, agent(Err(AgentFault::Other)));
    env.started(&[(A, 1), (B, 1), (C, 1)]).await;
    env.ticks(10).await;
    assert_eq!(env.host(A).usage.status, MonitorStatus::Slow);
    assert_eq!(
        (
            env.calls_for(method::AGENT_PROBE, A),
            env.calls_for(method::AGENT_PROBE, B),
            env.calls_for(method::AGENT_PROBE, C)
        ),
        (1, 1, 1)
    );
    assert_eq!(env.agent(A).unwrap().state, MonitorAgentState::Absent);
    assert_eq!([B, C].map(|host| env.agent(host)), [None, None]);
}

#[tokio::test(start_paused = true)]
async fn a_failed_probe_is_repeated_until_the_agent_answers() {
    use crate::manage::ManageStatus::{Available, Unsupported};
    let no_system = Err(AgentFault::Failed(AgentFailure::UnsupportedSystem));
    for (answer, status) in [(probed(Installed::Running), Available), (no_system, Unsupported)] {
        let env = env().await;
        env.mock.set_agent(A, agent(Err(AgentFault::Paused)));
        env.started(&[(A, 1)]).await;
        env.ticks(3).await;
        let seen = || (env.monitor.management(A), env.monitor.summary().agent_version);
        let before = seen();
        assert_eq!(env.calls(method::AGENT_PROBE), 1);
        env.ticks(26).await;
        assert_eq!(env.calls(method::AGENT_PROBE), 1);
        let gate = env.mock.gate(method::AGENT_PROBE, 2);
        env.ticks(6).await;
        gate.entered().await;
        assert_eq!(seen(), before, "a repeated probe does not show");
        gate.release();
        drain().await;
        assert_eq!((env.calls(method::AGENT_PROBE), seen()), (2, before));
        env.mock.set_agent(A, agent(answer));
        env.ticks(28).await;
        assert_eq!(env.calls(method::AGENT_PROBE), 2);
        env.ticks(70).await;
        assert_eq!(env.calls(method::AGENT_PROBE), 3);
        assert_eq!(env.monitor.management(A).unwrap().1, Some(status));
    }
}

#[tokio::test(start_paused = true)]
async fn a_server_that_refuses_commands_is_probed_again_only_when_asked() {
    let env = env().await;
    env.mock.set_agent(A, agent(Err(AgentFault::Rejected)));
    env.started(&[(A, 1)]).await;
    env.ticks(100).await;
    assert_eq!(env.calls(method::AGENT_PROBE), 1);
    env.mock.set_agent(A, agent(probed(Installed::Running)));
    assert!(env.monitor.look_again(A, env.monitor.management(A).unwrap().0));
    drain().await;
    assert_eq!(env.calls(method::AGENT_PROBE), 2);
    assert_eq!(env.monitor.management(A).unwrap().1, Some(crate::manage::ManageStatus::Available));
}

#[tokio::test(start_paused = true)]
async fn a_failed_probe_is_not_repeated_while_locked_or_disconnected() {
    for locked in [true, false] {
        let (app, mock, rec) = make(MockScenario::Locked).await;
        let env = env_of(app, mock, rec);
        env.app.unlock(crate::backend::mock::TEST_PASSWORD.into()).await;
        env.mock.set_agent(A, agent(Err(AgentFault::Other)));
        env.started(&[(A, 1)]).await;
        env.ticks(3).await;
        if locked {
            env.app.lock().await;
            assert!(env.app.state().lock.locked);
        } else {
            env.push(&[]);
        }
        env.mock.set_agent(A, agent(probed(Installed::Running)));
        env.ticks(70).await;
        assert_eq!(env.calls(method::AGENT_PROBE), 1, "{locked}");
        if locked {
            env.app.unlock(crate::backend::mock::TEST_PASSWORD.into()).await;
            env.ticks(3).await;
            assert_eq!(env.calls(method::AGENT_PROBE), 2);
        }
    }
}

#[tokio::test(start_paused = true)]
async fn stopped_requires_manual_reinstall() {
    let env = env().await;
    env.mock.set_agent(A, agent(probed(Installed::Stopped)));
    env.started(&[(A, 1)]).await;
    env.ticks(4).await;
    assert_eq!(env.calls(method::AGENT_INSTALL), 0);
    assert_eq!(env.agent(A).unwrap().state, MonitorAgentState::Stopped);
    env.monitor.install_agent(A.to_string()).await.unwrap();
    env.ticks(2).await;
    assert_eq!(env.agent(A).unwrap().state, MonitorAgentState::Running);
}

#[tokio::test(start_paused = true)]
async fn no_init_is_explained_even_without_a_collector() {
    let env = env().await;
    env.mock.set_monitor(A, MockMonitor::Unsupported);
    env.mock.set_agent(
        A,
        agent(Ok(Some(AgentInfo {
            init: false,
            ..AgentInfo::linux(Installed::Absent)
        }))),
    );
    env.started(&[(A, 1)]).await;
    env.ticks(3).await;
    assert_eq!(env.agent(A), shown(MonitorAgentState::Unsupported, "monitor-agent-no-init", None));
}

#[tokio::test(start_paused = true)]
async fn mac_with_higher_protocol_requires_an_app_update() {
    let env = env().await;
    env.mock.set_monitor(A, MockMonitor::Unsupported);
    env.mock.set_agent(A, detected(MAC, Installed::AppOutdated));
    env.started(&[(A, 1)]).await;
    env.ticks(3).await;
    assert_eq!(env.agent(A).unwrap().state, MonitorAgentState::AppOutdated);
    assert_eq!(env.host(A).usage.status, MonitorStatus::NeedsAgent);
    assert!(env.monitor.missing_agent(A).is_none());
}

#[tokio::test(start_paused = true)]
async fn states_follow_the_probe() {
    use MonitorAgentState as S;
    for (installed, init, state) in [
        (Installed::Absent, false, S::Unsupported),
        (Installed::Absent, true, S::Absent),
        (Installed::Running, true, S::Running),
        (Installed::Stopped, true, S::Stopped),
        (Installed::Denied, true, S::Denied),
        (Installed::AppOutdated, true, S::AppOutdated),
    ] {
        let env = env().await;
        env.mock.set_agent(
            A,
            agent(Ok(Some(AgentInfo {
                init,
                others: 3,
                ..AgentInfo::linux(installed)
            }))),
        );
        env.started(&[(A, 1)]).await;
        env.ticks(3).await;
        let row = env.agent(A).unwrap();
        assert_eq!((row.state, row.others), (state, 3));
        assert_eq!(env.calls(method::AGENT_INSTALL), 0);
        assert_eq!(env.monitor.missing_agent(A).is_some(), installed == Installed::Absent);
    }
}

fn versioned(protocol: u32, version: &str) -> Installed {
    let probe = AgentProbe {
        foreign: false,
        target: Some(MAC),
        init: true,
        root: RootAccess::None,
        others: 0,
        version: Some(version.into()),
        sum: Some([1; 32]),
        run: AgentRun::Running { protocol },
    };
    Installed::classify(&probe, [2; 32])
}

#[test]
fn newer_agent_same_protocol_is_running() {
    assert_eq!(versioned(1, "99.0.0"), Installed::Running);
    assert_eq!(versioned(1, "0.0.1"), Installed::Outdated);
    assert_eq!(versioned(1, rokan_core::collect::AGENT_VERSION), Installed::Outdated);
}

#[tokio::test(start_paused = true)]
async fn higher_protocol_is_app_outdated() {
    let env = env().await;
    env.mock.set_agent(A, agent(probed(versioned(2, "0.0.1"))));
    env.started(&[(A, 1)]).await;
    env.ticks(3).await;
    assert_eq!(env.agent(A).unwrap().state, MonitorAgentState::AppOutdated);
    assert!(env.monitor.install_agent(A.to_string()).await.is_err());
    assert_eq!(env.calls(method::AGENT_UPGRADE), 0);
}

#[tokio::test(start_paused = true)]
async fn lower_protocol_upgrades_automatically() {
    let env = env().await;
    env.mock.set_agent(
        A,
        agent(Ok(Some(AgentInfo {
            root: RootAccess::None,
            ..AgentInfo::linux(versioned(0, "0.1.0"))
        }))),
    );
    let gate = env.mock.gate(method::AGENT_UPGRADE, 1);
    env.started(&[(A, 1)]).await;
    env.ticks(2).await;
    assert_eq!(env.agent(A).unwrap().state, MonitorAgentState::Upgrading);
    gate.release();
    env.ticks(3).await;
    assert_eq!(env.agent(A).unwrap().state, MonitorAgentState::Running);
    assert_eq!(env.calls(method::AGENT_INSTALL), 0);
    assert_eq!(env.calls(method::AGENT_UPGRADE), 1);
}

#[tokio::test(start_paused = true)]
async fn failed_upgrade_is_not_retried_automatically() {
    let env = env().await;
    env.mock.set_agent(
        A,
        MockAgent {
            upgrade: Err(AgentFault::Failed(AgentFailure::Checksum)),
            ..agent(probed(Installed::Outdated))
        },
    );
    env.started(&[(A, 1)]).await;
    env.ticks(24).await;
    assert_eq!(env.calls(method::AGENT_UPGRADE), 1);
    assert_eq!(
        env.agent(A),
        shown(MonitorAgentState::Upgrading, "monitor-agent-running", Some("monitor-agent-failed-checksum"))
    );
    assert!(!env.reserved(A));
    assert!(env.monitor.uninstall_confirmation(A.to_string()).await.is_some());
    env.mock.set_agent(A, agent(probed(Installed::Outdated)));
    env.monitor.install_agent(A.to_string()).await.unwrap();
    env.tick().await;
    assert_eq!(env.calls(method::AGENT_UPGRADE), 2);
    assert_eq!(env.agent(A).unwrap().state, MonitorAgentState::Running);
}

#[tokio::test(start_paused = true)]
async fn failed_restart_allows_reinstallation_even_if_the_probe_fails() {
    let env = env().await;
    env.mock.set_agent(
        A,
        MockAgent {
            upgrade: Err(AgentFault::Failed(AgentFailure::Start)),
            ..agent(probed(Installed::Outdated))
        },
    );
    let gate = env.mock.gate(method::AGENT_PROBE, 2);
    env.started(&[(A, 1)]).await;
    env.ticks(3).await;
    gate.entered().await;
    env.mock.set_agent(A, agent(Err(AgentFault::Paused)));
    gate.release();
    env.tick().await;
    assert_eq!(
        env.agent(A),
        shown(MonitorAgentState::Stopped, "monitor-agent-stopped", Some("monitor-agent-fail-start"))
    );
    env.monitor.install_agent(A.to_string()).await.unwrap();
    env.tick().await;
    assert_eq!(env.calls(method::AGENT_INSTALL), 1);
}

async fn sudo_env(installed: Installed, root: RootAccess) -> Env {
    let env = env().await;
    env.mock.set_agent(
        A,
        agent(Ok(Some(AgentInfo {
            root,
            ..AgentInfo::linux(installed)
        }))),
    );
    env.started(&[(A, 1)]).await;
    env.ticks(2).await;
    env
}

async fn answer_sudo(env: &Env, action: SudoAction, wrong: bool, answer: Option<&str>) {
    let prompts = env.app.prompts();
    until("sudo prompt", || !prompts.state().pending.is_empty()).await;
    let prompt = prompts.state().pending.remove(0);
    assert!(matches!(prompt.kind,PromptKind::Sudo{action:a,wrong:w,..} if a==action && w==wrong));
    prompts.answer_password(prompt.id, answer.map(str::to_owned)).unwrap();
}

#[tokio::test(start_paused = true)]
async fn password_root_access_prompts_and_wrong_answer_prompts_again() {
    let env = sudo_env(Installed::Absent, RootAccess::Password).await;
    env.monitor.install_agent(A.to_string()).await.unwrap();
    env.mock.set_agent(
        A,
        MockAgent {
            install: Err(AgentFault::Failed(AgentFailure::Password)),
            ..agent(probed(Installed::Absent))
        },
    );
    answer_sudo(&env, SudoAction::Install, false, Some("wrong")).await;
    env.tick().await;
    env.mock.set_agent(A, agent(probed(Installed::Absent)));
    answer_sudo(&env, SudoAction::Install, true, Some("fixture")).await;
    env.ticks(2).await;
    assert_eq!(env.agent(A).unwrap().state, MonitorAgentState::Running);
    assert_eq!(env.calls(method::AGENT_INSTALL), 2);
    assert!(env.mock.calls().iter().all(|call| !call.contains("fixture")));
}

#[tokio::test(start_paused = true)]
async fn cancelled_sudo_prompt_leaves_agent_installed() {
    let env = sudo_env(Installed::Running, RootAccess::Password).await;
    let before = env.agent(A);
    env.monitor.uninstall_agent(A.to_string(), false).await.unwrap();
    drain().await;
    assert!(!env.monitor.removed_session(A, tokio::time::Instant::now()));
    answer_sudo(&env, SudoAction::Uninstall, false, None).await;
    env.tick().await;
    assert_eq!(env.agent(A), before);
    assert_eq!(env.calls(method::AGENT_UNINSTALL), 0);
    assert_eq!(env.calls(method::AGENT_ROOT_CHECK), 0);
}

#[tokio::test(start_paused = true)]
async fn no_root_access_fails_without_prompt() {
    let env = sudo_env(Installed::Denied, RootAccess::None).await;
    env.monitor.install_agent(A.to_string()).await.unwrap();
    env.tick().await;
    assert_eq!(
        env.agent(A),
        shown(MonitorAgentState::Denied, "monitor-agent-denied", Some("monitor-agent-fail-root"))
    );
    assert_eq!(env.calls(method::AGENT_INSTALL), 0);
    assert!(env.app.prompts().state().pending.is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_windows_account_without_admin_fails_with_root() {
    let env = env().await;
    let target = AgentTarget {
        system: AgentSystem::Windows,
        arch: AgentArch::X86_64,
    };
    let info = AgentInfo {
        target,
        root: RootAccess::None,
        ..AgentInfo::linux(Installed::Absent)
    };
    env.mock.set_agent(A, agent(Ok(Some(info))));
    env.started(&[(A, 1)]).await;
    env.ticks(2).await;
    env.monitor.install_agent(A.to_string()).await.unwrap();
    env.tick().await;
    assert_eq!(
        env.agent(A),
        shown(MonitorAgentState::Absent, "monitor-agent-absent", Some("monitor-agent-fail-root"))
    );
    assert_eq!(env.calls(method::AGENT_INSTALL), 0);
    assert!(env.app.prompts().state().pending.is_empty());
}

#[tokio::test(start_paused = true)]
async fn uninstall_checks_root_before_ending_sessions() {
    let env = sudo_env(Installed::Running, RootAccess::Password).await;
    let gate = env.mock.gate(method::AGENT_ROOT_CHECK, 1);
    env.monitor.uninstall_agent(A.to_string(), false).await.unwrap();
    answer_sudo(&env, SudoAction::Uninstall, false, Some("fixture")).await;
    gate.entered().await;
    assert_eq!(env.calls(method::AGENT_UNINSTALL), 0);
    gate.release();
    env.ticks(2).await;
    assert_eq!(env.calls(method::AGENT_UNINSTALL), 1);
    assert_eq!(env.agent(A).unwrap().state, MonitorAgentState::Absent);
}

#[tokio::test(start_paused = true)]
async fn uninstall_explains_only_kept_session_exits_on_that_host() {
    use crate::sessions::session_status_text;
    use rokan_core::ssh::SessionEvent;
    for during in [true, false] {
        let (app, mock, rec) = make(MockScenario::Showcase).await;
        let env = env_of(app, mock, rec);
        let host = SHOWCASE_HOSTS[11];
        env.app.hosts().reload().await.unwrap();
        env.mock.set_keep(host, true);
        let kept = connected(&env, host).await;
        env.mock.set_keep(host, false);
        let plain = connected(&env, host).await;
        let other = SHOWCASE_HOSTS[0];
        env.mock.set_keep(other, true);
        let unrelated = connected(&env, other).await;
        env.ticks(3).await;
        let sessions = env.app.sessions();
        let view = |id: &str| sessions.state().sessions.into_iter().find(|s| s.id == id).unwrap();
        assert!(view(&kept).keeping && !view(&plain).keeping && view(&unrelated).keeping);
        let gate = env.mock.gate(method::AGENT_UNINSTALL, 1);
        env.monitor.uninstall_agent(host.to_string(), false).await.unwrap();
        gate.entered().await;
        if !during {
            gate.release();
            drain().await;
        }
        env.mock.emit_session(0, SessionEvent::Exited(Some(1)));
        env.mock.emit_session(1, SessionEvent::Exited(Some(1)));
        env.mock.emit_session(2, SessionEvent::Exited(Some(1)));
        drain().await;
        if during {
            gate.release();
            drain().await;
        }
        assert_eq!(session_status_text(view(&plain).status), "Exited · code 1");
        assert_eq!(session_status_text(view(&unrelated).status), "Exited · code 1");
        assert!(view(&kept).can_reconnect);
        assert_eq!(session_status_text(view(&kept).status), "Session ended: agent uninstalled");
    }
}

#[tokio::test(start_paused = true)]
async fn keep_is_refused_while_uninstalling() {
    let (app, mock, rec) = make(MockScenario::Showcase).await;
    let env = env_of(app, mock, rec);
    let host = SHOWCASE_HOSTS[11];
    env.mock.set_keep(host, true);
    env.app.hosts().reload().await.unwrap();
    env.started(&[(host, 1)]).await;
    env.ticks(2).await;
    let gate = env.mock.gate(method::AGENT_UNINSTALL, 1);
    assert!(env.monitor.missing_agent(host).is_none());
    env.monitor.uninstall_agent(host.to_string(), false).await.unwrap();
    gate.entered().await;
    assert_eq!(env.agent(host).unwrap().state, MonitorAgentState::Removing);
    let sessions = env.app.sessions();
    let id = sessions.connect(host.to_string());
    until("plain session connected", || {
        sessions.state().sessions.iter().any(|s| s.id == id && s.status == SessionStatus::Connected)
    })
    .await;
    assert!(env.mock.kept_opens().is_empty());
    assert!(sessions.state().sessions[0].keep_notice.is_some());
    gate.release();
}

#[tokio::test(start_paused = true)]
async fn changing_agent_source_keeps_the_layout_until_both_new_readings_arrive() {
    for installed in [Installed::Absent, Installed::Outdated, Installed::Running] {
        let env = env().await;
        env.mock.set_agent(A, agent(probed(installed)));
        let upgrade = env.mock.gate(method::AGENT_UPGRADE, 1);
        env.started(&[(A, 1)]).await;
        env.ticks(2).await;
        let before = env.host(A);
        assert_eq!(before.usage.status, MonitorStatus::Live);
        assert!(!before.filesystems.is_empty());
        let disks = env.mock.gate(method::MONITOR_DISKS, 2);
        env.mock.set_filesystems(A, Some(vec![filesystem("/new", 100, 40, 60)]));
        match installed {
            Installed::Absent => env.monitor.install_agent(A.to_string()).await.unwrap(),
            Installed::Running => env.monitor.uninstall_agent(A.to_string(), false).await.unwrap(),
            _ => upgrade.release(),
        }
        drain().await;
        for _ in 0..3 {
            let current = env.host(A);
            assert_eq!(current.usage.status, MonitorStatus::Live);
            assert_eq!(current.filesystems, before.filesystems);
            assert_eq!(current.memory_total, before.memory_total);
            assert_eq!(current.seq, env.monitor.history(A.to_string(), MonitorTier::Live).cursor);
            env.tick().await;
        }
        disks.release();
        drain().await;
        assert_eq!(env.host(A).filesystems[0].path, "/new");
        env.push_on(&[(A, 1, 2)]);
        assert_eq!(env.host(A).usage.status, MonitorStatus::Starting);
        assert!(env.host(A).filesystems.is_empty());
    }
}

#[tokio::test(start_paused = true)]
async fn installing_by_hand_restarts_the_collector() {
    let env = env().await;
    env.mock.set_filesystems(A, Some(vec![filesystem("/", 100, 60, 40)]));
    let space = || env.monitor.available_space(A.to_string(), "/bench".into());
    env.mock.set_agent(
        A,
        MockAgent {
            install: Ok(()),
            ..agent(probed(Installed::Absent))
        },
    );
    env.started(&[(A, 1)]).await;
    env.ticks(2).await;
    assert_eq!(env.agent(A), shown(MonitorAgentState::Absent, "monitor-agent-absent", None));
    let generation = env.generation(A);
    let gate = env.mock.gate(method::AGENT_INSTALL, 1);
    env.monitor.install_agent(A.to_string()).await.unwrap();
    gate.entered().await;
    assert_eq!(env.agent(A), shown(MonitorAgentState::Installing, "monitor-agent-installing", None));
    assert!(env.monitor.holds(A, generation));
    let before = space().unwrap();
    let version = env.monitor.summary().space_version;
    gate.release();
    env.tick().await;
    assert!(!env.monitor.holds(A, generation));
    assert_eq!(space(), Some(before));
    assert_eq!(env.monitor.summary().space_version, version);
    assert_eq!(env.agent(A), shown(MonitorAgentState::Running, "monitor-agent-running", None));
    env.tick().await;
    assert_eq!(env.calls(method::OPEN_MONITOR), 2);
    assert_eq!(env.host(A).usage.status, MonitorStatus::Live);
    assert_eq!((env.calls(method::AGENT_PROBE), env.calls(method::AGENT_INSTALL)), (2, 1));
}

#[tokio::test(start_paused = true)]
async fn a_failed_first_install_stays_absent_with_its_reason() {
    let env = env().await;
    env.mock.set_agent(
        A,
        MockAgent {
            install: Err(AgentFault::Failed(AgentFailure::Start)),
            ..agent(probed(Installed::Absent))
        },
    );
    env.started(&[(A, 1)]).await;
    env.ticks(2).await;
    env.monitor.install_agent(A.to_string()).await.unwrap();
    env.tick().await;
    assert_eq!(
        env.agent(A),
        shown(MonitorAgentState::Absent, "monitor-agent-absent", Some("monitor-agent-fail-start"))
    );
    assert_eq!((env.calls(method::AGENT_PROBE), env.calls(method::OPEN_MONITOR)), (2, 1));
}

#[tokio::test(start_paused = true)]
async fn uninstalling_returns_to_absent_and_restarts_the_collector() {
    let env = env().await;
    env.mock.set_agent(A, agent(probed(Installed::Running)));
    env.started(&[(A, 1)]).await;
    env.ticks(2).await;
    assert_eq!(env.agent(A), shown(MonitorAgentState::Running, "monitor-agent-running", None));
    let generation = env.generation(A);
    let gate = env.mock.gate(method::AGENT_UNINSTALL, 1);
    env.monitor.uninstall_agent(A.to_string(), false).await.unwrap();
    gate.entered().await;
    assert_eq!(env.agent(A), shown(MonitorAgentState::Removing, "monitor-agent-removing", None));
    gate.release();
    env.tick().await;
    assert!(!env.monitor.holds(A, generation));
    assert_eq!(env.agent(A), shown(MonitorAgentState::Absent, "monitor-agent-absent", None));
    env.tick().await;
    assert_eq!(env.calls(method::OPEN_MONITOR), 2);
    assert_eq!((env.calls(method::AGENT_PROBE), env.calls(method::AGENT_UNINSTALL)), (1, 1));
}

#[tokio::test(start_paused = true)]
async fn a_failed_uninstall_keeps_what_the_next_probe_finds() {
    let env = env().await;
    env.mock.set_agent(
        A,
        MockAgent {
            install: Ok(()),
            uninstall: Err(AgentFault::Failed(AgentFailure::Stop)),
            ..agent(probed(Installed::Absent))
        },
    );
    env.started(&[(A, 1)]).await;
    env.ticks(2).await;
    env.monitor.install_agent(A.to_string()).await.unwrap();
    env.tick().await;
    assert_eq!(env.agent(A), shown(MonitorAgentState::Running, "monitor-agent-running", None));
    env.monitor.uninstall_agent(A.to_string(), false).await.unwrap();
    env.tick().await;
    assert_eq!(
        env.agent(A),
        shown(MonitorAgentState::Running, "monitor-agent-running", Some("monitor-agent-failed-stop"))
    );
    assert_eq!((env.calls(method::AGENT_PROBE), env.calls(method::AGENT_UNINSTALL)), (3, 1));
    let gate = env.mock.gate(method::AGENT_UNINSTALL, 2);
    env.monitor.uninstall_agent(A.to_string(), false).await.unwrap();
    gate.entered().await;
    assert_eq!(env.row(A, |row| row.agent.message()), None);
    assert_eq!(env.agent(A), shown(MonitorAgentState::Removing, "monitor-agent-removing", None));
    gate.release();
}

#[tokio::test(start_paused = true)]
async fn uninstalling_asks_first_with_the_host_name() {
    let env = env().await;
    env.mock.set_agent(A, agent(probed(Installed::Running)));
    env.mock.set_agent(B, agent(probed(Installed::Absent)));
    env.mock.set_agent(C, agent(probed(Installed::Stopped)));
    env.started(&[(A, 1), (B, 1), (C, 1)]).await;
    env.ticks(2).await;
    let asked = |host: Uuid| UninstallPrompt {
        warning: None,
        stops_title: None,
        stops: Vec::new(),
        keeps_title: None,
        keeps: Vec::new(),
        title: Text::new("agent-uninstall-title").render("en"),
        message: Text::new("agent-uninstall-body").arg("host", Arg::Str(host.to_string())).render("en"),
        action: Text::new("monitor-agent-uninstall-action").render("en"),
        openssh: None,
    };
    assert_eq!(env.monitor.uninstall_confirmation(A.to_string()).await, Some(asked(A)));
    assert_eq!(env.monitor.uninstall_confirmation(C.to_string()).await, None);
    assert_eq!(env.monitor.uninstall_confirmation(B.to_string()).await, None);
    assert_eq!(env.monitor.uninstall_confirmation("not an id".into()).await, None);
    let gate = env.mock.gate(method::AGENT_UNINSTALL, 1);
    env.monitor.uninstall_agent(A.to_string(), false).await.unwrap();
    gate.entered().await;
    assert_eq!(env.monitor.uninstall_confirmation(A.to_string()).await, None);
    gate.release();
    env.monitor.set_enabled(false).await.unwrap();
    assert_eq!(env.monitor.uninstall_confirmation(C.to_string()).await, None);
}

#[tokio::test(start_paused = true)]
async fn an_update_of_a_running_agent_looks_at_it_first() {
    let env = env().await;
    env.mock.set_agent(A, agent(probed(Installed::Running)));
    env.started(&[(A, 1)]).await;
    env.ticks(2).await;
    for (replaced, upgrades) in [(Installed::Running, 0), (Installed::Outdated, 1)] {
        env.mock.set_agent(A, agent(probed(replaced)));
        let probes = env.calls(method::AGENT_PROBE);
        env.monitor.install_agent(A.to_string()).await.unwrap();
        assert!(busy(env.monitor.install_agent(A.to_string()).await));
        env.ticks(2).await;
        assert_eq!(env.calls(method::AGENT_UPGRADE), upgrades, "{replaced:?}");
        assert_eq!(env.calls(method::AGENT_PROBE), probes + 1 + upgrades, "{replaced:?}");
        assert_eq!(env.agent(A).unwrap().state, MonitorAgentState::Running);
    }
}

#[tokio::test(start_paused = true)]
async fn only_one_agent_task_runs_per_connection() {
    let env = env().await;
    env.mock.set_agent(A, agent(probed(Installed::Absent)));
    env.mock.set_agent(B, agent(probed(Installed::Running)));
    env.started(&[(A, 1), (B, 1)]).await;
    env.ticks(2).await;
    assert!(busy(env.monitor.uninstall_agent(A.to_string(), false).await));
    let gate = env.mock.gate(method::AGENT_INSTALL, 1);
    env.monitor.install_agent(A.to_string()).await.unwrap();
    gate.entered().await;
    assert!(busy(env.monitor.install_agent(A.to_string()).await));
    assert!(busy(env.monitor.uninstall_agent(A.to_string(), false).await));
    gate.release();
    env.tick().await;
    assert_eq!(env.calls(method::AGENT_INSTALL), 1);
    assert!(busy(env.monitor.install_agent(C.to_string()).await));
    assert!(busy(env.monitor.install_agent("not an id".into()).await));
    env.monitor.set_enabled(false).await.unwrap();
    assert!(busy(env.monitor.uninstall_agent(B.to_string(), false).await));
    assert_eq!(env.calls(method::AGENT_UNINSTALL), 0);
}

#[tokio::test(start_paused = true)]
async fn an_agent_answer_for_another_row_is_dropped_and_the_reservation_outlives_the_row() {
    for returns in [false, true] {
        let env = env().await;
        env.mock.set_agent(A, agent(probed(Installed::Absent)));
        env.push_on(&[(A, 1, 1)]);
        env.live_on(A).await;
        env.ticks(2).await;
        let gate = env.mock.gate(method::AGENT_INSTALL, 1);
        env.monitor.install_agent(A.to_string()).await.unwrap();
        gate.entered().await;
        if returns {
            env.monitor.set_enabled(false).await.unwrap();
            env.monitor.set_enabled(true).await.unwrap();
        } else {
            env.push_on(&[(A, 1, 2)]);
        }
        env.ticks(3).await;
        assert_eq!(env.host(A).usage.status, MonitorStatus::Live, "{returns}");
        assert_eq!((env.calls(method::AGENT_PROBE), env.agent(A)), (1, None), "{returns}");
        assert!(env.reserved(A), "{returns}");
        gate.release();
        drain().await;
        assert_eq!(env.agent(A), None, "{returns}");
        assert!(!env.reserved(A), "{returns}");
        assert_eq!(env.calls(method::OPEN_MONITOR), 2, "{returns}");
        env.tick().await;
        assert_eq!(env.calls(method::AGENT_PROBE), 3, "{returns}");
        assert_eq!(env.agent(A), shown(MonitorAgentState::Running, "monitor-agent-running", None), "{returns}");
    }
}

#[tokio::test(start_paused = true)]
async fn every_agent_failure_has_its_sentence() {
    let env = env().await;
    let failures = [
        (AgentFault::Failed(AgentFailure::Upload), "monitor-agent-failed-upload"),
        (AgentFault::Failed(AgentFailure::Checksum), "monitor-agent-failed-checksum"),
        (AgentFault::Failed(AgentFailure::Execute), "monitor-agent-failed-execute"),
        (AgentFault::Failed(AgentFailure::Blocked), "monitor-agent-failed-execute"),
        (AgentFault::Failed(AgentFailure::Stop), "monitor-agent-failed-stop"),
        (AgentFault::Failed(AgentFailure::Foreign), "monitor-agent-fail-foreign"),
        (AgentFault::Failed(AgentFailure::Start), "monitor-agent-fail-start"),
        (AgentFault::Failed(AgentFailure::Remove), "monitor-agent-failed-remove"),
        (AgentFault::Failed(AgentFailure::Unknown), "monitor-agent-failed-other"),
        (AgentFault::Paused, "monitor-agent-failed-paused"),
        (AgentFault::Locked, "monitor-agent-failed-locked"),
        (AgentFault::Other, "monitor-agent-failed-other"),
    ];
    let hosts: Vec<Uuid> = (0..failures.len() as u128).map(|n| Uuid::from_u128(100 + n)).collect();
    for (host, (fault, _)) in hosts.iter().zip(failures) {
        env.mock.set_agent(
            *host,
            MockAgent {
                install: Err(fault),
                ..agent(probed(Installed::Absent))
            },
        );
    }
    env.started(&hosts.iter().map(|host| (*host, 1)).collect::<Vec<_>>()).await;
    env.ticks(2).await;
    for host in &hosts {
        env.monitor.install_agent(host.to_string()).await.unwrap();
    }
    env.tick().await;
    for (host, (_, id)) in hosts.iter().zip(failures) {
        assert_eq!(env.agent(*host), shown(MonitorAgentState::Absent, "monitor-agent-absent", Some(id)), "{id}");
    }
}

#[tokio::test(start_paused = true)]
async fn an_agents_history_fills_the_charts_once_per_line() {
    let env = env().await;
    env.mock.set_agent(
        A,
        MockAgent {
            past: Some(past(86_400, 10)),
            ..agent(Ok(None))
        },
    );
    let gate = env.mock.gate(method::MONITOR_PAST, 1);
    env.push_on(&[(A, 1, 1)]);
    env.live_on(A).await;
    gate.entered().await;
    env.ticks(3).await;
    let (cursor, at) = (env.seq(A), env.host(A).at);
    assert_eq!(env.tier(A, MonitorTier::Day), 1);
    gate.release();
    drain().await;
    assert_eq!(env.calls(method::MONITOR_PAST), 1);
    assert_eq!(env.tier(A, MonitorTier::Day), 49);
    assert_eq!(env.tier(A, MonitorTier::Hour), 62);
    assert_eq!(env.host(A).at, at);
    assert!(env.seq(A) > cursor);
    assert!(env.monitor.since(A.to_string(), cursor).reset);
    env.mock.fail_next(method::MONITOR_SAMPLE, BackendError::Unavailable);
    env.ticks(8).await;
    assert_eq!((env.calls(method::OPEN_MONITOR), env.calls(method::MONITOR_PAST)), (2, 1));
    assert_eq!(env.tier(A, MonitorTier::Day), 49);
    env.push_on(&[(A, 1, 2)]);
    env.ticks(2).await;
    assert_eq!((env.calls(method::OPEN_MONITOR), env.calls(method::MONITOR_PAST)), (3, 2));
}

#[tokio::test(start_paused = true)]
async fn an_import_the_host_already_holds_keeps_the_cursor() {
    let env = env().await;
    env.mock.set_agent(
        A,
        MockAgent {
            past: Some(past(10, 10)),
            ..agent(Ok(None))
        },
    );
    let gate = env.mock.gate(method::MONITOR_PAST, 1);
    env.started(&[(A, 1)]).await;
    env.ticks(10).await;
    let before = (env.seq(A), env.live(A), env.tier(A, MonitorTier::Hour), env.tier(A, MonitorTier::Day));
    gate.release();
    drain().await;
    assert_eq!(env.calls(method::MONITOR_PAST), 1);
    assert_eq!((env.seq(A), env.live(A), env.tier(A, MonitorTier::Hour), env.tier(A, MonitorTier::Day)), before);
    assert!(!env.monitor.since(A.to_string(), before.0).reset);
}

#[tokio::test(start_paused = true)]
async fn an_import_newer_than_stale_live_points_fills_the_time_since() {
    let env = env().await;
    env.started(&[(A, 1)]).await;
    env.ticks(3).await;
    let stale = env.live(A);
    assert_eq!(stale.len(), 3);
    env.push(&[]);
    env.tick().await;
    let back = T0 + 3 * 3_600_000;
    set_clock(back);
    env.mock.set_agent(
        A,
        MockAgent {
            past: Some(past(86_400, 10)),
            ..agent(Ok(None))
        },
    );
    env.started(&[(A, 2)]).await;
    drain().await;
    assert_eq!((env.calls(method::MONITOR_PAST), env.calls(method::MONITOR_SAMPLE)), (1, 3));
    let live = env.live(A);
    assert_eq!(live.len(), 18);
    assert!(live.iter().all(|p| p.at > stale[2].at && p.cpu.is_some_and(|cpu| cpu >= 100)), "{live:?}");
    let newest = live.last().unwrap().at;
    assert!((back..back + 1000).contains(&newest), "{newest}");
    let hour = env.monitor.history(A.to_string(), MonitorTier::Hour).points;
    assert_eq!(hour.len(), 62);
    assert_eq!(hour[61].at, newest / 60_000 * 60_000);
    assert_eq!(hour[0].at, hour[61].at - 61 * 60_000);
    let seq = env.seq(A);
    env.tick().await;
    assert_eq!(env.seq(A), seq + 1);
    let sampled = env.live(A).pop().unwrap();
    assert!(sampled.at > newest && sampled.gap);
    assert_eq!(env.host(A).at, sampled.at);
}

#[tokio::test(start_paused = true)]
async fn a_probe_waits_for_the_capacity_query() {
    let env = env().await;
    env.mock.set_agent(A, agent(probed(Installed::Absent)));
    let gate = env.mock.gate(method::MONITOR_DISKS, 1);
    env.started(&[(A, 1)]).await;
    env.ticks(5).await;
    gate.entered().await;
    assert_eq!((env.calls(method::MONITOR_SAMPLE), env.calls(method::AGENT_PROBE)), (5, 0));
    assert_eq!(env.agent(A), None);
    gate.release();
    drain().await;
    env.tick().await;
    assert_eq!(env.calls(method::AGENT_PROBE), 1);
    assert_eq!(env.agent(A), shown(MonitorAgentState::Absent, "monitor-agent-absent", None));
}

#[tokio::test(start_paused = true)]
async fn a_failed_or_empty_history_changes_nothing_and_is_not_asked_again() {
    for case in ["failed", "none", "empty"] {
        let env = env().await;
        let answer = match case {
            "none" => None,
            "empty" => Some(past(0, 10)),
            _ => Some(past(86_400, 10)),
        };
        env.mock.set_agent(
            A,
            MockAgent {
                past: answer,
                ..agent(Ok(None))
            },
        );
        if case == "failed" {
            env.mock.fail_next(method::MONITOR_PAST, BackendError::Unavailable);
        }
        let gate = env.mock.gate(method::MONITOR_PAST, 1);
        env.started(&[(A, 1)]).await;
        env.ticks(3).await;
        let (cursor, sampled) = (env.seq(A), env.calls(method::MONITOR_SAMPLE));
        gate.release();
        drain().await;
        assert_eq!(env.seq(A), cursor, "{case}");
        assert_eq!(env.tier(A, MonitorTier::Day), 1, "{case}");
        env.ticks(30).await;
        assert_eq!(env.calls(method::MONITOR_PAST), 1, "{case}");
        assert_eq!(env.calls(method::MONITOR_SAMPLE), sampled + 30, "{case}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_history_for_a_collector_that_was_let_go_is_dropped() {
    let env = env().await;
    env.mock.set_agent(
        A,
        MockAgent {
            past: Some(past(86_400, 10)),
            ..agent(Ok(None))
        },
    );
    let gate = env.mock.gate(method::MONITOR_PAST, 1);
    env.started(&[(A, 1)]).await;
    env.ticks(2).await;
    env.mock.fail_next(method::MONITOR_SAMPLE, BackendError::Unavailable);
    env.tick().await;
    assert_eq!(env.host(A).usage.status, MonitorStatus::Starting);
    let before = (env.seq(A), env.tier(A, MonitorTier::Day), env.live(A));
    gate.release();
    drain().await;
    assert_eq!((env.seq(A), env.tier(A, MonitorTier::Day), env.live(A)), before);
    env.ticks(6).await;
    assert_eq!((env.calls(method::OPEN_MONITOR), env.calls(method::MONITOR_PAST)), (2, 1));
}

#[tokio::test(start_paused = true)]
async fn live_samples_that_arrive_before_the_history_are_kept() {
    let env = env().await;
    env.mock.set_agent(
        A,
        MockAgent {
            past: Some(past(86_400, 10)),
            ..agent(Ok(None))
        },
    );
    let gate = env.mock.gate(method::MONITOR_PAST, 1);
    env.started(&[(A, 1)]).await;
    env.ticks(3).await;
    let before = env.live(A);
    assert_eq!(before.len(), 3);
    gate.release();
    drain().await;
    let live = env.live(A);
    assert!(live.len() > 3);
    assert_eq!(live[live.len() - 3..], before[..]);
    env.tick().await;
    let after = env.live(A);
    assert_eq!(after.len(), live.len() + 1);
    assert_eq!(after[after.len() - 1].at, before[2].at + 1000);
    assert!(!after[after.len() - 1].gap);
}

#[tokio::test(start_paused = true)]
async fn update_accepts_outdated_agent() {
    let env = env().await;
    let stale = probed(Installed::Outdated);
    env.mock.set_agent(
        A,
        MockAgent {
            upgrade: Err(AgentFault::Other),
            ..agent(stale.clone())
        },
    );
    env.started(&[(A, 1)]).await;
    env.ticks(3).await;
    assert!(env.agent(A).unwrap().failed);
    env.mock.set_agent(A, agent(stale));
    let gate = env.mock.gate(method::AGENT_UPGRADE, 2);
    env.monitor.install_agent(A.to_string()).await.unwrap();
    gate.entered().await;
    assert!(busy(env.monitor.install_agent(A.to_string()).await));
    gate.release();
    env.tick().await;
    assert_eq!(env.calls(method::AGENT_UPGRADE), 2);
    assert_eq!(env.monitor.management(A), Some((Line(1), Some(crate::manage::ManageStatus::Available))));
}

#[tokio::test(start_paused = true)]
async fn uninstall_works_with_monitoring_off() {
    let env = env().await;
    env.monitor.set_enabled(false).await.unwrap();
    env.mock.set_agent(A, agent(probed(Installed::Running)));
    env.push(&[(A, 1)]);
    env.monitor.probe_management(A);
    drain().await;
    let state = || env.monitor.agent(A.to_string()).unwrap().state;
    assert_eq!(state(), MonitorAgentState::Running);
    env.mock.set_agent(
        A,
        agent(Ok(Some(AgentInfo {
            others: 2,
            ..AgentInfo::linux(Installed::Running)
        }))),
    );
    let ask = env.monitor.uninstall_confirmation(A.to_string()).await.expect("uninstall confirmation");
    assert!(ask.warning.unwrap().contains('2'));
    assert_eq!(env.monitor.agent(A.to_string()).unwrap().others, 2);
    let gate = env.mock.gate(method::AGENT_UNINSTALL, 1);
    env.monitor.uninstall_agent(A.to_string(), false).await.unwrap();
    gate.entered().await;
    assert_eq!(state(), MonitorAgentState::Removing);
    assert!(env.monitor.uninstall_confirmation(A.to_string()).await.is_none());
    assert!(busy(env.monitor.uninstall_agent(A.to_string(), false).await));
    gate.release();
    drain().await;
    assert_eq!(state(), MonitorAgentState::Absent);
    assert_eq!(env.calls(method::OPEN_MONITOR), 0);
    assert_eq!(env.calls(method::AGENT_UNINSTALL), 1);
    let version = env.monitor.summary().agent_version;
    let notices = env.notices();
    env.push(&[]);
    assert_eq!(env.monitor.summary().agent_version, version + 1);
    assert!(env.monitor.agent(A.to_string()).is_none());
    env.push(&[]);
    assert_eq!(env.notices(), notices + 1);
}

#[tokio::test(start_paused = true)]
async fn update_works_with_monitoring_off() {
    use crate::manage::ManageStatus;
    let env = env().await;
    env.monitor.set_enabled(false).await.unwrap();
    env.mock.set_agent(
        A,
        MockAgent {
            upgrade: Err(AgentFault::Other),
            ..agent(probed(Installed::Outdated))
        },
    );
    env.push(&[(A, 1)]);
    let manage = env.app.manage();
    manage.watch(A.to_string());
    until("outdated", || manage.state().status == ManageStatus::NeedsUpdate).await;
    assert!(env.monitor.host(A.to_string()).is_none());
    env.tick().await;
    assert!(manage.state().agent_error.is_some());
    env.mock.set_agent(A, agent(probed(Installed::Outdated)));
    let gate = env.mock.gate(method::AGENT_UPGRADE, 2);
    env.monitor.install_agent(A.to_string()).await.unwrap();
    gate.entered().await;
    assert!(env.reserved(A));
    assert!(busy(env.monitor.install_agent(A.to_string()).await));
    gate.release();
    env.ticks(2).await;
    assert_eq!(manage.state().status, ManageStatus::Available);
    assert!(!env.reserved(A));
    assert!(manage.state().agent_error.is_none());
    assert_eq!(env.calls(method::AGENT_UPGRADE), 2);
    assert_eq!(env.calls(method::OPEN_MONITOR), 0);
    assert!(env.monitor.host(A.to_string()).is_none());
}

#[tokio::test(start_paused = true)]
async fn update_without_a_monitor_row_reserves_the_probe_and_drops_a_replaced_line() {
    let env = env().await;
    env.monitor.set_enabled(false).await.unwrap();
    env.mock.set_agent(A, agent(probed(Installed::Outdated)));
    env.push(&[(A, 1)]);
    let gate = env.mock.gate(method::AGENT_PROBE, 1);
    env.monitor.install_agent(A.to_string()).await.unwrap();
    gate.entered().await;
    assert!(busy(env.monitor.install_agent(A.to_string()).await));
    env.push_on(&[(A, 2, 2)]);
    env.app.manage().watch(A.to_string());
    let notices = env.notices();
    gate.release();
    drain().await;
    assert!(!env.reserved(A));
    assert_eq!((env.calls(method::AGENT_UPGRADE), env.notices()), (0, notices + 1));
    env.ticks(2).await;
    assert_eq!(env.calls(method::AGENT_UPGRADE), 1);
}

#[test]
fn uninstall_warning_names_the_host_and_counts_other_accounts() {
    for lang in ["en", "zh-Hans"] {
        assert!(
            Text::new("agent-uninstall-body")
                .arg("host", Arg::Str("example.org".into()))
                .render(lang)
                .contains("example.org")
        );
        assert!(Text::new("agent-uninstall-others").arg("count", Arg::Num(7)).render(lang).contains('7'));
    }
}

#[tokio::test(start_paused = true)]
async fn management_retries_busy_probe_when_monitoring_off() {
    let env = env().await;
    env.monitor.set_enabled(false).await.unwrap();
    env.mock.set_agent(A, agent(Err(AgentFault::Paused)));
    env.push(&[(A, 1)]);
    let model = env.app.manage();
    model.watch(A.to_string());
    env.ticks(2).await;
    assert_eq!(model.state().status, crate::manage::ManageStatus::Checking);
    env.mock.set_agent(A, agent(probed(Installed::Absent)));
    env.ticks(2).await;
    assert_eq!(model.state().status, crate::manage::ManageStatus::NotInstalled);
}

#[tokio::test(start_paused = true)]
async fn local_row_exists_only_while_watched_and_enabled() {
    let env = env().await;
    let settings = env.app.settings();
    assert!(settings.monitor_local());
    assert_eq!(env.monitor.local_id(), LOCAL.to_string());
    env.monitor.watch_local_visible(true);
    assert!(env.monitor.host(LOCAL.to_string()).is_none());
    let session = env.app.sessions().open_local();
    env.live_on(LOCAL).await;
    env.ticks(2).await;
    assert_eq!(env.seq(LOCAL), 2);
    assert!(env.host(LOCAL).usage.cpu.is_some());
    for switch in 0..3 {
        match switch {
            0 => env.monitor.watch_local_visible(false),
            1 => settings.set_monitor_local(false).await.unwrap(),
            _ => env.monitor.set_enabled(false).await.unwrap(),
        }
        assert!(env.monitor.host(env.monitor.local_id()).is_none());
        let before = env.calls_for(method::MONITOR_SAMPLE, LOCAL);
        env.ticks(5).await;
        assert_eq!(env.calls_for(method::MONITOR_SAMPLE, LOCAL), before);
        match switch {
            0 => env.monitor.watch_local_visible(true),
            1 => settings.set_monitor_local(true).await.unwrap(),
            _ => env.monitor.set_enabled(true).await.unwrap(),
        }
        env.live_on(LOCAL).await;
        env.tick().await;
        assert!(env.live(LOCAL).last().unwrap().gap);
        assert_eq!(env.calls_for(method::MONITOR_SAMPLE, LOCAL), before + 1);
    }
    env.app.sessions().close_session(session);
    assert!(env.monitor.host(LOCAL.to_string()).is_none());
}

#[tokio::test(start_paused = true)]
async fn local_row_stays_out_of_overview_and_alerts() {
    let env = env().await;
    env.limits(90, 90, 90).await;
    env.mock.set_monitor(LOCAL, scripted(cpus(&[990; 100])));
    env.watch_local();
    env.live_on(LOCAL).await;
    env.ticks(65).await;
    assert_eq!(env.host(LOCAL).usage.cpu, Some(990));
    assert_eq!(env.app.hosts().state().connected, 0);
    assert!(env.monitor.management(LOCAL).is_none());
    let state = env.monitor.state();
    assert!(state.hosts.is_empty());
    assert!(state.alerts.is_empty());
    assert!(!env.monitor.has_alerts());
    assert_eq!(env.calls(method::AGENT_PROBE), 0);
}

#[tokio::test(start_paused = true)]
async fn gpu_rows_follow_the_reading() {
    let env = env().await;
    let mut first = reading(1);
    first.gpu = Some(vec![
        Gpu {
            name: "A".into(),
            busy: Some(0.37),
            vram_used: Some(2 << 30),
            vram_total: Some(8 << 30),
        },
        Gpu {
            name: "B".into(),
            busy: Some(0.58),
            vram_used: None,
            vram_total: None,
        },
    ]);
    env.mock.set_monitor(A, scripted(vec![first, reading(2)]));
    env.started(&[(A, 1)]).await;
    env.tick().await;
    let gpus = env.host(A).gpus;
    assert_eq!(gpus.len(), 2);
    assert_eq!(gpus[0].busy_text, "37%");
    assert_eq!(gpus[0].vram_text, "2.0 GB / 8.0 GB");
    assert_eq!(env.live(A)[0].gpu, Some(580));
    env.tick().await;
    assert!(env.host(A).gpus.is_empty());
    assert_eq!(env.live(A)[1].gpu, None);
}

#[tokio::test(start_paused = true)]
async fn endpoint_edits_drop_cached_info_and_late_replies() {
    let env = env().await;
    let id = named(&env, "web").await;
    let editor = env.app.editor();
    editor.open(Some(id.to_string()), None).await.unwrap();
    env.started(&[(id, 1)]).await;
    env.ticks(2).await;
    let saved = env.monitor.info(id.to_string());
    assert!(!saved.is_empty());
    let version = env.monitor.summary().info_version;
    editor.set_text(EditorField::Name, "renamed".into());
    editor.save(None).await.unwrap();
    assert_eq!(env.monitor.summary().info_version, version);
    assert_eq!(env.monitor.info(id.to_string()), saved);
    assert!(env.mock.host_info().await.unwrap().contains_key(&id));
    for (n, field, value) in [(2, EditorField::Host, "new.example"), (3, EditorField::Port, "2222")] {
        let gate = env.mock.gate(method::MONITOR_INFO, env.calls(method::MONITOR_INFO) as u32 + 1);
        let monitor = env.monitor.clone();
        let late = tokio::spawn(async move { monitor.refresh_info(id.to_string()).await });
        gate.entered().await;
        let version = env.monitor.summary().info_version;
        editor.set_text(field, value.into());
        editor.save(None).await.unwrap();
        gate.release();
        assert_eq!(env.monitor.summary().info_version, version + 1);
        assert!(env.monitor.info(id.to_string()).is_empty());
        assert!(late.await.unwrap().is_err());
        assert!(env.monitor.refresh_info(id.to_string()).await.is_err());
        assert!(!env.mock.host_info().await.unwrap().contains_key(&id));
        env.push_on(&[(id, n, n)]);
        env.tick().await;
        env.live_on(id).await;
        env.ticks(2).await;
        assert!(!env.monitor.info(id.to_string()).is_empty());
    }
}

#[tokio::test(start_paused = true)]
async fn info_is_fetched_once_and_kept() {
    let env = env().await;
    let id = named(&env, "web").await;
    assert!(env.monitor.info(id.to_string()).is_empty());
    assert_eq!(env.monitor.info_at(id.to_string()), None);
    env.started(&[(id, 1)]).await;
    env.ticks(3).await;
    let info = env.monitor.info(id.to_string());
    let at = env.monitor.info_at(id.to_string()).unwrap();
    assert!(!info.is_empty());
    env.push(&[]);
    env.tick().await;
    assert_eq!(env.monitor.info(id.to_string()), info);
    env.started(&[(id, 2)]).await;
    env.ticks(2).await;
    assert_eq!(env.calls(method::MONITOR_INFO), 1);
    assert_eq!(env.monitor.info_at(id.to_string()), Some(at));
    env.monitor.refresh_info(id.to_string()).await.unwrap();
    assert!(env.monitor.info_at(id.to_string()).unwrap() > at);
    assert_eq!(env.calls(method::MONITOR_INFO), 2);
}

#[tokio::test(start_paused = true)]
async fn local_watch_pauses_across_lock_and_resumes() {
    let (app, mock, rec) = make(MockScenario::Locked).await;
    let env = env_of(app, mock, rec);
    env.watch_local();
    env.ticks(3).await;
    assert_eq!(env.calls_for(method::OPEN_MONITOR, LOCAL), 0);
    env.app.unlock(crate::backend::mock::TEST_PASSWORD.into()).await;
    env.live_on(LOCAL).await;
    env.ticks(2).await;
    env.app.lock().await;
    let before = env.calls_for(method::MONITOR_SAMPLE, LOCAL);
    assert!(before > 0);
    env.ticks(2).await;
    env.monitor.watch_local_visible(false);
    env.watch_local();
    env.ticks(3).await;
    assert_eq!(env.calls_for(method::OPEN_MONITOR, LOCAL), 1);
    assert_eq!(env.calls_for(method::MONITOR_SAMPLE, LOCAL), before);
    env.app.unlock(crate::backend::mock::TEST_PASSWORD.into()).await;
    env.live_on(LOCAL).await;
    env.ticks(2).await;
    assert!(env.calls_for(method::MONITOR_SAMPLE, LOCAL) > before);
}

#[tokio::test(start_paused = true)]
async fn darwin_tunnels_and_loopback_stay_out_of_totals() {
    let env = env().await;
    let mut readings = cpus(&[100, 200]);
    for (n, reading) in readings.iter_mut().enumerate() {
        let n = n as u64;
        reading.net = Some(vec![
            interface("lo0", n * 9000, n * 8000),
            interface("utun0", n * 5000, n * 4000),
            interface("en0", n * 200, n * 100),
        ]);
    }
    env.mock.set_monitor(LOCAL, scripted(readings));
    env.watch_local();
    env.live_on(LOCAL).await;
    env.ticks(2).await;
    let host = env.host(LOCAL);
    assert_eq!((host.rx, host.tx), (Some(200), Some(100)));
    assert_eq!(host.interfaces, [rate("en0", 200, 100)]);
    assert_eq!(host.virtual_interfaces.len(), 2);
}

#[tokio::test(start_paused = true)]
async fn info_is_not_read_or_written_while_locked() {
    let (app, mock, rec) = make(MockScenario::Locked).await;
    let env = env_of(app, mock, rec);
    let id = env.monitor.local_id();
    env.watch_local();
    env.ticks(2).await;
    assert_eq!(env.calls(method::MONITOR_INFO), 0);
    assert!(env.monitor.refresh_info(id.clone()).await.is_err());
    let gate = env.mock.gate(method::MONITOR_INFO, 1);
    env.app.unlock(crate::backend::mock::TEST_PASSWORD.into()).await;
    env.live_on(LOCAL).await;
    env.ticks(2).await;
    assert_eq!(env.calls(method::MONITOR_INFO), 1);
    env.app.lock().await;
    gate.release();
    drain().await;
    env.app.unlock(crate::backend::mock::TEST_PASSWORD.into()).await;
    assert!(env.monitor.info(id.clone()).is_empty());
    env.ticks(2).await;
    let saved = env.monitor.info(id.clone());
    assert!(!saved.is_empty());
    env.app.lock().await;
    assert!(env.monitor.info(id.clone()).is_empty());
    assert!(env.monitor.refresh_info(id.clone()).await.is_err());
    env.app.unlock(crate::backend::mock::TEST_PASSWORD.into()).await;
    assert_eq!(env.monitor.info(id), saved);
    assert_eq!(env.calls(method::MONITOR_INFO), 2);
}

#[tokio::test(start_paused = true)]
async fn local_arm64_configuration_shows_split_cores_and_instruction_set() {
    let env = env().await;
    env.watch_local();
    env.live_on(LOCAL).await;
    env.ticks(2).await;
    let lines = env.monitor.info(env.monitor.local_id());
    assert!(lines.iter().any(|line| line.value == "12 · 6 performance + 6 efficiency"));
    assert!(lines.iter().any(|line| line.value == "ARMv8.6"));
    let info = crate::backend::mock::demo_info(LOCAL);
    let zh = info_lines(&info, env.mock.local_arm_cpu(), "zh-Hans");
    assert!(zh.iter().any(|line| line.label == "核心" && line.value == "12 · 6 性能 + 6 能效"));
    assert!(
        !lines
            .iter()
            .any(|line| matches!(line.label.as_str(), "AES instructions" | "Virtualization extensions"))
    );
}

#[test]
fn info_lines_in_both_languages() {
    use rokan_core::collect::Virtualization::*;
    let mut info = crate::backend::mock::demo_info(LOCAL);
    info.gpus[0].name = "Intel GPU 0x46a6".into();
    for kind in [Physical, Kvm, Xen, VMware, HyperV, Lxc, OpenVz, Docker, Other("Custom".into()), Unknown] {
        info.virtualization = kind;
        let en = info_lines(&info, None, "en");
        let zh = info_lines(&info, None, "zh-Hans");
        for group in [InfoGroup::Cpu, InfoGroup::Memory, InfoGroup::System] {
            assert!(en.iter().zip(&zh).any(|(a, b)| a.group == group && a.label != b.label && !b.label.is_empty()));
        }
        for (lines, label) in [(&en, "Virtualization"), (&zh, "虚拟化")] {
            assert!(lines.iter().any(|line| line.label == label && !line.value.is_empty()));
        }
        assert!(zh.iter().any(|line| line.label.contains("英特尔") && line.label.contains("0x46a6")));
    }
}

#[tokio::test(start_paused = true)]
async fn showcase_has_local_and_remote_gpu_configuration() {
    let (app, mock, rec) = make(MockScenario::Showcase).await;
    let env = env_of(app, mock, rec);
    let remote = SHOWCASE_HOSTS[0];
    env.watch_local();
    env.started(&[(remote, 1)]).await;
    env.ticks(3).await;
    assert_eq!(env.host(LOCAL).filesystems[0].path, "/");
    let volume = &env.host(LOCAL).filesystems[0].display_name;
    assert_eq!(volume, "Macintosh HD");
    assert!(env.monitor.info(env.monitor.local_id()).iter().any(|line| &line.label == volume));
    assert_eq!(env.host(LOCAL).gpus.len(), 1);
    assert!(env.host(LOCAL).gpus[0].vram_text.contains("GB"));
    assert_eq!(env.host(remote).gpus.len(), 2);
    assert_eq!(env.monitor.state().hosts.len(), 1);
    assert!(env.monitor.info(env.monitor.local_id()).iter().any(|line| line.value.contains("Apple M")));
    assert_eq!(
        env.monitor.info(remote.to_string()).iter().filter(|line| line.label.contains("NVIDIA")).count(),
        2
    );
}

#[tokio::test(start_paused = true)]
async fn unsupported_waits_for_a_non_mac_probe_or_probe_failure() {
    for probe in [probed(Installed::Absent), Err(AgentFault::Other)] {
        let env = env().await;
        env.mock.set_monitor(A, MockMonitor::Unsupported);
        env.mock.set_agent(A, agent(probe));
        let gate = env.mock.gate(method::AGENT_PROBE, 1);
        env.started(&[(A, 1)]).await;
        env.tick().await;
        gate.entered().await;
        let pending = env.host(A);
        assert_eq!(pending.usage.status, MonitorStatus::Starting);
        assert!(!pending.items.iter().any(|i| i.id == "host"));
        gate.release();
        drain().await;
        let host = env.host(A);
        assert_eq!(host.usage.status, MonitorStatus::Unsupported);
        assert!(host.items.iter().any(|i| i.id == "host" && i.failed_at.is_some()));
    }
}

#[tokio::test(start_paused = true)]
async fn both_panels_wait_for_the_mac_probe_while_the_overview_does_not() {
    use crate::processes::ProcessesStatus;
    let env = env().await;
    env.mock.set_monitor(A, MockMonitor::Unsupported);
    env.mock.set_agent(A, detected(MAC, Installed::Absent));
    let gate = env.mock.gate(method::AGENT_PROBE, 1);
    env.started(&[(A, 1)]).await;
    env.tick().await;
    gate.entered().await;
    let processes = env.app.processes();
    processes.claim("monitor".into(), Some(A.to_string()));
    env.ticks(5).await;
    assert_eq!(env.monitor.state().hosts[0].status, MonitorStatus::Unsupported);
    assert_eq!(env.host(A).usage.status, MonitorStatus::Starting);
    assert_eq!(processes.state().status, ProcessesStatus::Loading);
    assert_eq!(processes.state().note, Text::new("processes-status-loading").render("en"));
    gate.release();
    env.ticks(5).await;
    assert_eq!(env.host(A).usage.status, MonitorStatus::NeedsAgent);
    assert_eq!(processes.state().status, ProcessesStatus::NeedsAgent);
}

#[tokio::test(start_paused = true)]
async fn mac_without_agent_needs_agent() {
    crate::i18n::tests::assert_complete(&Text::new("monitor-needs-agent-detail"));
    let env = env().await;
    env.mock.set_monitor(A, MockMonitor::Unsupported);
    env.mock.set_agent(A, detected(MAC, Installed::Absent));
    env.started(&[(A, 1)]).await;
    let pending = env.host(A);
    assert_eq!(pending.usage.status, MonitorStatus::Starting);
    assert!(!pending.items.iter().any(|i| i.id == "host"));
    env.ticks(2).await;
    let processes = env.app.processes();
    processes.claim("monitor".into(), Some(A.to_string()));
    drain().await;
    let usage = env.host(A).usage;
    assert_eq!(usage.status, MonitorStatus::NeedsAgent);
    assert_eq!(usage.note, Text::new("monitor-status-needs-agent").render("en"));
    assert_eq!(env.monitor.usage_since(None).changed.remove(0).failure, "");
    assert_eq!(processes.state().status, crate::processes::ProcessesStatus::NeedsAgent);
    assert_eq!(processes.state().note, Text::new("processes-status-needs-agent").render("en"));
    let purpose = env.monitor.agent(A.to_string()).unwrap().purpose;
    assert_eq!(purpose, Some(Text::new("monitor-needs-agent-detail").render("en")));
}

#[tokio::test(start_paused = true)]
async fn windows_without_agent_needs_agent() {
    use crate::manage::{ManageStatus, ManageSystem};
    let env = env().await;
    env.mock.set_monitor(A, MockMonitor::Unsupported);
    env.mock.set_agent(A, agent(probed(Installed::Absent)));
    env.mock.set_windows(A, true);
    env.started(&[(A, 1)]).await;
    env.ticks(2).await;
    let (processes, manage) = (env.app.processes(), env.app.manage());
    processes.claim("monitor".into(), Some(A.to_string()));
    manage.watch(A.to_string());
    drain().await;
    let usage = env.host(A).usage;
    assert_eq!((usage.status, usage.distro_id.as_str()), (MonitorStatus::NeedsAgent, "windows"));
    assert_eq!(env.monitor.agent(A.to_string()).unwrap().purpose, None, "its text says it");
    let needed = Text::new("win-agent-absent").render("en");
    assert_eq!((&usage.note, &env.host(A).text.status), (&needed, &needed));
    let listed = processes.state();
    assert_eq!((listed.status, &listed.note), (crate::processes::ProcessesStatus::NeedsAgent, &needed));
    let state = manage.state();
    assert_eq!((state.system, state.status), (ManageSystem::Windows, ManageStatus::NotInstalled));
    let notes = ["win-manage-install-note", "win-agent-root-note"].map(|key| Text::new(key).render("en"));
    assert_eq!(state.empty.unwrap().detail, notes.join("\n"));
    env.monitor.install_agent(A.to_string()).await.unwrap();
    env.ticks(8).await;
    let usage = env.host(A).usage;
    assert_eq!((usage.status, usage.kernel_text.as_str()), (MonitorStatus::Live, "10.0.20348"));
    assert_eq!(manage.state().status, ManageStatus::Available);
}

#[tokio::test(start_paused = true)]
async fn windows_is_named_before_its_agent_was_probed() {
    let env = env().await;
    env.mock.set_agent(A, agent(probed(Installed::Running)));
    env.mock.set_windows(A, true);
    let gate = env.mock.gate(method::AGENT_PROBE, 1);
    env.started(&[(A, 1)]).await;
    env.ticks(4).await;
    let usage = env.host(A).usage;
    assert_eq!((usage.distro_id.as_str(), usage.kernel_text.as_str()), ("windows", "10.0.20348"));
    gate.release();
}

#[tokio::test(start_paused = true)]
async fn this_computer_is_never_named_after_a_windows_line() {
    let env = env().await;
    env.mock.set_windows(LOCAL, true);
    env.monitor.watch_local_visible(true);
    let _session = env.app.sessions().open_local();
    env.live_on(LOCAL).await;
    env.ticks(4).await;
    assert_eq!(env.host(LOCAL).usage.distro_id, "macos");
}

#[tokio::test(start_paused = true)]
async fn a_windows_agent_that_runs_again_restarts_the_monitor() {
    let env = env().await;
    env.mock.set_monitor(A, MockMonitor::Unsupported);
    env.mock.set_agent(A, agent(probed(Installed::Stopped)));
    env.mock.set_windows(A, true);
    env.started(&[(A, 1)]).await;
    env.ticks(3).await;
    assert_eq!(env.host(A).usage.status, MonitorStatus::NeedsAgent);
    env.mock.set_monitor(A, MockMonitor::Demo);
    env.mock.set_agent(A, agent(probed(Installed::Running)));
    env.mock.set_windows(A, true);
    env.ticks(40).await;
    assert_eq!(env.calls_for(method::OPEN_MONITOR, A), 1);
    let line = env.monitor.management(A).unwrap().0;
    assert!(env.monitor.look_again(A, line));
    env.ticks(3).await;
    assert_eq!((env.host(A).usage.status, env.calls_for(method::OPEN_MONITOR, A)), (MonitorStatus::Live, 2));
}

#[tokio::test(start_paused = true)]
async fn a_host_that_became_windows_drops_the_old_system() {
    let env = env().await;
    let id = named(&env, "web").await;
    env.mock.set_agent(id, agent(probed(Installed::Running)));
    let saved = || {
        env.app
            .core
            .host_info
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .get(&id)
            .map(|(info, _)| info.os.clone())
    };
    env.started(&[(id, 1)]).await;
    env.ticks(5).await;
    assert_eq!(env.host(id).usage.distro_id, "ubuntu");
    assert!(!env.monitor.windows(id) && saved().is_some_and(|os| !os.starts_with("Windows")));

    let gate = env.mock.gate(method::MONITOR_INFO, env.calls(method::MONITOR_INFO) as u32 + 1);
    assert!(env.tier(id, MonitorTier::Live) > 0);
    env.mock.set_windows(id, true);
    env.push_on(&[(id, 2, 2)]);
    assert_eq!(env.tier(id, MonitorTier::Live), 0);
    assert_eq!(saved().as_deref(), Some("Windows"));
    gate.release();
    env.ticks(8).await;
    assert_eq!(env.host(id).usage.distro_id, "windows");
    assert_eq!(saved().as_deref(), Some("Windows Server 2022 Datacenter"));
    env.push(&[]);
    env.tick().await;
    assert!(env.monitor.windows(id), "known after the line is gone");

    env.mock.set_windows(id, false);
    env.push_on(&[(id, 3, 3)]);
    assert!(!env.monitor.windows(id) && saved().is_none());
}

#[tokio::test(start_paused = true)]
async fn showcase_has_every_agent_state() {
    use MonitorAgentState::*;
    let (app, mock, rec) = make(MockScenario::Showcase).await;
    let env = env_of(app, mock, rec);
    let hosts = &SHOWCASE_HOSTS[11..];
    env.started(&hosts.iter().map(|&id| (id, 1)).collect::<Vec<_>>()).await;
    env.ticks(3).await;
    assert_eq!(
        hosts.iter().map(|&id| env.agent(id).unwrap().state).collect::<Vec<_>>(),
        [Running, Absent, Stopped, Denied, AppOutdated, Unsupported, Installing, Upgrading, Removing]
    );
    let running = env.agent(hosts[0]).unwrap();
    assert_eq!(running.text, format!("Running · {}", rokan_core::collect::AGENT_VERSION));
    assert!(running.note.is_empty());
    let confirmation = env.monitor.uninstall_confirmation(hosts[0].to_string()).await.unwrap();
    let sites = Text::new("agent-uninstall-sites")
        .arg("sites", Arg::Str("3".into()))
        .arg("certs", Arg::Str("1".into()))
        .render("en");
    let others = Text::new("agent-uninstall-others").arg("count", Arg::Num(2)).render("en");
    assert_eq!(confirmation.message.lines().skip(1).collect::<Vec<_>>(), [sites]);
    assert_eq!(confirmation.warning, Some(others));
}

#[tokio::test(start_paused = true)]
async fn showcase_authorization_prompts_for_the_login_account() {
    let (app, mock, rec) = make(MockScenario::Showcase).await;
    let env = env_of(app, mock, rec);
    env.app.hosts().reload().await.unwrap();
    let host = SHOWCASE_HOSTS[14];
    env.started(&[(host, 1)]).await;
    env.ticks(2).await;
    env.monitor.install_agent(host.to_string()).await.unwrap();
    let prompts = env.app.prompts();
    until("authorization prompt", || !prompts.state().pending.is_empty()).await;
    let prompt = prompts.state().pending.remove(0);
    assert_eq!(prompt.name, "ops-01");
    assert_eq!(env.agent(host).unwrap().text, "Authorizing this account…");
    assert_eq!(
        prompt.kind,
        PromptKind::Sudo {
            user: "deploy".into(),
            action: SudoAction::Authorize,
            wrong: false
        }
    );
    prompts.answer_password(prompt.id, None).unwrap();
    env.tick().await;
    assert_eq!(env.agent(host).unwrap().state, MonitorAgentState::Denied);
}

#[tokio::test(start_paused = true)]
async fn showcase_has_linux_and_mac_agents() {
    let (app, mock, rec) = make(MockScenario::Showcase).await;
    let env = env_of(app, mock, rec);
    let (linux, mac) = (SHOWCASE_HOSTS[11], SHOWCASE_HOSTS[12]);
    env.started(&[(linux, 1), (mac, 1)]).await;
    env.ticks(2).await;
    assert_eq!(env.host(mac).usage.status, MonitorStatus::NeedsAgent);
    assert_eq!(env.agent(mac).unwrap().state, MonitorAgentState::Absent);
    assert_eq!(env.agent(linux).unwrap().state, MonitorAgentState::Running);
    env.monitor.install_agent(mac.to_string()).await.unwrap();
    env.ticks(3).await;
    assert_eq!(env.host(mac).usage.status, MonitorStatus::Live);
    env.monitor.uninstall_agent(mac.to_string(), false).await.unwrap();
    env.ticks(3).await;
    assert_eq!(env.host(mac).usage.status, MonitorStatus::NeedsAgent);
}

#[tokio::test(start_paused = true)]
async fn remote_mac_overview_uses_agent_info() {
    let env = env().await;
    env.mock.set_monitor(A, scripted(vec![reading(1), reading(2)]));
    env.mock.set_system(
        A,
        System {
            os: "macOS 15.4".into(),
            kernel: "24.4.0".into(),
            ..Default::default()
        },
    );

    env.mock.set_agent(A, detected(MAC, Installed::Running));
    env.started(&[(A, 1)]).await;
    env.ticks(3).await;
    let usage = env.host(A).usage;
    assert_eq!(usage.distro_id, "macos");
    assert_eq!(usage.os_text, "macOS 15.4");
    assert_eq!(usage.os_short_text, usage.os_text);
    assert_eq!(usage.kernel_text, "24.4.0");
    assert!(env.calls(method::MONITOR_INFO) > 0);
}

#[tokio::test(start_paused = true)]
async fn remote_mac_uses_shared_memory_and_omits_proc_paths() {
    let env = env().await;
    let mut sample = reading(1);
    sample.io = None;
    sample.gpu = Some(vec![Gpu {
        name: "Apple".into(),
        busy: Some(0.3),
        vram_used: Some(2 << 30),
        vram_total: None,
    }]);
    env.mock.set_monitor(A, scripted(vec![sample; 4]));
    env.mock.set_agent(A, detected(MAC, Installed::Running));
    env.started(&[(A, 1)]).await;
    env.ticks(3).await;
    let host = env.host(A);
    assert!(host.gpus[0].vram_text.contains("GB"));
    let io = host.items.iter().find(|item| item.id == "io").unwrap();
    assert!(!io.reason.is_empty() && io.detail.is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_new_attach_after_uninstall_exits_normally() {
    use rokan_core::ssh::{Kept, Open, SessionEvent};
    let (app, mock, rec) = make(MockScenario::Showcase).await;
    let env = env_of(app, mock, rec);
    let host = SHOWCASE_HOSTS[11];
    env.app.hosts().reload().await.unwrap();
    env.mock.set_keep(host, false);
    connected(&env, host).await;
    let before = tokio::time::Instant::now();
    env.ticks(3).await;
    env.monitor.uninstall_agent(host.to_string(), false).await.unwrap();
    drain().await;
    assert_eq!(env.agent(host).unwrap().state, MonitorAgentState::Absent);
    assert!(env.monitor.removed_session(host, before));
    let name = Uuid::from_u128(87);
    env.mock.set_keep(host, true);
    env.mock.set_kept(
        host,
        vec![Kept {
            session: name,
            created: 1,
            attached: 0,
        }],
    );
    let id = connected(&env, host).await;
    let view = || env.app.sessions().state().sessions.into_iter().find(|s| s.id == id).unwrap();
    assert!(view().keeping);
    assert_eq!(env.mock.kept_opens(), [(name, Open::Attach)]);
    env.mock.emit_session(1, SessionEvent::Exited(Some(1)));
    drain().await;
    assert_eq!(crate::sessions::session_status_text(view().status), "Exited · code 1");
    env.ticks(5).await;
    assert!(!env.monitor.removed_session(host, before));
}

#[tokio::test(start_paused = true)]
async fn uninstall_allows_attach_and_plain_duplicates_without_notices() {
    let (app, mock, rec) = make(MockScenario::Showcase).await;
    let env = env_of(app, mock, rec);
    let host = SHOWCASE_HOSTS[11];
    let name = Uuid::from_u128(86);
    env.mock.set_keep(host, true);
    env.mock.set_kept(
        host,
        vec![rokan_core::ssh::Kept {
            session: name,
            created: 1,
            attached: 0,
        }],
    );
    env.app.hosts().reload().await.unwrap();
    env.started(&[(host, 1)]).await;
    env.ticks(2).await;
    let gate = env.mock.gate(method::AGENT_UNINSTALL, 1);
    env.monitor.uninstall_agent(host.to_string(), false).await.unwrap();
    gate.entered().await;
    let sessions = env.app.sessions();
    let id = sessions.connect(host.to_string());
    until("attached", || {
        sessions.state().sessions.iter().any(|s| s.id == id && s.status == SessionStatus::Connected)
    })
    .await;
    env.mock.set_keep(host, false);
    let copy = sessions.duplicate(id).unwrap();
    until("duplicate", || {
        sessions.state().sessions.iter().any(|s| s.id == copy && s.status == SessionStatus::Connected)
    })
    .await;
    assert!(sessions.state().sessions.iter().all(|s| s.keep_notice.is_none()));
    assert_eq!(env.mock.kept_opens(), [(name, rokan_core::ssh::Open::Attach)]);
    gate.release();
}

#[tokio::test(start_paused = true)]
async fn authorization_reprobes_the_newer_agent_as_the_login_account() {
    for (protocol, expected) in [(1, MonitorAgentState::Running), (2, MonitorAgentState::AppOutdated)] {
        let env = sudo_env(Installed::Denied, RootAccess::Sudo).await;
        let gate = env.mock.gate_after(method::AGENT_INSTALL, 1);
        env.monitor.install_agent(A.to_string()).await.unwrap();
        gate.entered().await;
        env.mock.set_agent(
            A,
            agent(Ok(Some(AgentInfo {
                version: Some("99.0.0".into()),
                ..AgentInfo::linux(versioned(protocol, "99.0.0"))
            }))),
        );
        gate.release();
        env.ticks(2).await;
        let row = env.agent(A).unwrap();
        assert_eq!(row.state, expected);
        assert!(row.note.is_empty());
        if protocol == 1 {
            assert_eq!(row.text, "Running · 99.0.0");
        }
        assert_eq!(env.calls(method::AGENT_PROBE), 2);
    }
}

#[tokio::test(start_paused = true)]
async fn sudoer_and_tty_messages_name_the_reason() {
    let (app, mock, rec) = make(MockScenario::Showcase).await;
    let env = env_of(app, mock, rec);
    let host = SHOWCASE_HOSTS[14];
    env.app.hosts().reload().await.unwrap();
    env.mock.set_agent(host, agent(probed(Installed::Absent)));
    env.started(&[(host, 1)]).await;
    env.ticks(3).await;
    for (failure, key) in [
        (AgentFailure::Sudoer, "monitor-agent-fail-sudoer"),
        (AgentFailure::Tty, "monitor-agent-fail-tty"),
    ] {
        env.mock.set_agent(
            host,
            MockAgent {
                install: Err(AgentFault::Failed(failure)),
                ..agent(probed(Installed::Absent))
            },
        );
        env.monitor.install_agent(host.to_string()).await.unwrap();
        env.ticks(2).await;
        let expected = Text::new(key).arg("user", Arg::Str("deploy".into())).render("en");
        assert_eq!(env.agent(host).unwrap().note, expected);
        if failure == AgentFailure::Sudoer {
            assert!(expected.contains("deploy"));
        }
    }
}

#[tokio::test(start_paused = true)]
async fn uninstall_rejected_password_then_cancel_keeps_sessions() {
    let env = sudo_env(Installed::Running, RootAccess::Password).await;
    env.mock.set_agent(
        A,
        MockAgent {
            root_check: Err(AgentFault::Failed(AgentFailure::Password)),
            ..agent(probed(Installed::Running))
        },
    );
    env.monitor.uninstall_agent(A.to_string(), false).await.unwrap();
    answer_sudo(&env, SudoAction::Uninstall, false, Some("wrong")).await;
    answer_sudo(&env, SudoAction::Uninstall, true, None).await;
    env.tick().await;
    assert_eq!(env.calls(method::AGENT_ROOT_CHECK), 1);
    assert_eq!(env.calls(method::AGENT_UNINSTALL), 0);
    assert_eq!(env.agent(A).unwrap().state, MonitorAgentState::Running);
}

#[tokio::test(start_paused = true)]
async fn foreign_agent_is_absent_with_a_visible_reason() {
    let env = env().await;
    env.mock.set_agent(
        A,
        agent(Ok(Some(AgentInfo {
            foreign: true,
            ..AgentInfo::linux(Installed::Absent)
        }))),
    );
    env.started(&[(A, 1)]).await;
    env.ticks(3).await;
    assert_eq!(
        env.agent(A),
        shown(MonitorAgentState::Absent, "monitor-agent-absent", Some("monitor-agent-fail-foreign"))
    );
}

#[tokio::test(start_paused = true)]
async fn upgrade_failure_follows_the_line_across_monitor_and_management() {
    let env = env().await;
    env.mock.set_agent(
        A,
        MockAgent {
            upgrade: Err(AgentFault::Failed(AgentFailure::Checksum)),
            ..agent(probed(Installed::Outdated))
        },
    );
    env.started(&[(A, 1)]).await;
    env.ticks(4).await;
    env.monitor.set_enabled(false).await.unwrap();
    let model = env.app.manage();
    model.watch(A.to_string());
    env.ticks(4).await;
    assert_eq!(env.calls(method::AGENT_UPGRADE), 1);
    assert!(model.state().agent_error.is_some());
    env.monitor.set_enabled(true).await.unwrap();
    env.ticks(4).await;
    assert!(env.agent(A).unwrap().failed);
    assert_eq!(env.calls(method::AGENT_UPGRADE), 1);
    env.push_on(&[(A, 2, 2)]);
    env.ticks(4).await;
    assert_eq!(env.calls(method::AGENT_UPGRADE), 2);
}

#[tokio::test(start_paused = true)]
async fn uninstall_warning_refreshes_the_account_count() {
    let env = sudo_env(Installed::Running, RootAccess::Sudo).await;
    for others in [7, 7, 0] {
        env.mock.set_agent(
            A,
            agent(Ok(Some(AgentInfo {
                others,
                ..AgentInfo::linux(Installed::Running)
            }))),
        );
        let changed = env.monitor.agent(A.to_string()).unwrap().others != others;
        let before = env.monitor.summary().agent_version;
        let notices = env.notices();
        let ask = env.monitor.uninstall_confirmation(A.to_string()).await.unwrap();
        assert_eq!(env.monitor.summary().agent_version, before + u64::from(changed));
        assert_eq!(env.notices(), notices + usize::from(changed));
        assert_eq!(ask.warning.is_some(), others == 7);
        if others == 7 {
            assert!(ask.warning.unwrap().contains('7'));
        }
    }
}

#[tokio::test(start_paused = true)]
async fn management_exhausted_probe_can_be_retried() {
    let env = env().await;
    env.monitor.set_enabled(false).await.unwrap();
    env.mock.set_agent(A, agent(Err(AgentFault::Paused)));
    env.push(&[(A, 1)]);
    let model = env.app.manage();
    model.watch(A.to_string());
    env.ticks(8).await;
    assert_eq!(env.calls(method::AGENT_PROBE), 3);
    assert_eq!(model.state().status, crate::manage::ManageStatus::ProbeFailed);
    assert_eq!(model.state().empty.unwrap().action, crate::i18n::t("ui-retry"));
    assert!(model.state().agent_error.is_some());
    env.mock.set_agent(A, agent(probed(Installed::Running)));
    env.monitor.retry_for(MonitorSlot::Dock, "agent".into(), A.to_string());
    env.ticks(4).await;
    assert_eq!(model.state().status, crate::manage::ManageStatus::Available);
}

#[tokio::test(start_paused = true)]
async fn detail_tracks_the_top_owner_and_resets_across_equal_sequences() {
    use MonitorSlot::{Dock, Pin};
    let env = env().await;
    env.push(&[(A, 1), (B, 1)]);
    let m = &env.monitor;
    for (id, at) in [(A, T0), (B, T0 + 1000)] {
        m.inner.lock().histories.entry(id).or_default().push(at, false, &Values::default());
    }
    let before = env.rec.changed().len();
    m.claim(Dock, "first".into(), Some(A.to_string()));
    let a = m.detail(Dock, None);
    assert!(a.delta.reset);
    assert_eq!(a.delta.points[0].at, T0);
    m.claim(Dock, "second".into(), Some(A.to_string()));
    m.follow(Dock, "first".into(), Some(B.to_string()));
    m.release(Dock, "missing".into());
    assert_eq!(&env.rec.changed()[before..], &[ModelId::Monitor]);
    let same = m.detail(Dock, Some(a.delta.cursor));
    assert!(!same.delta.reset && same.delta.points.is_empty());
    m.claim(Pin, "pin".into(), Some(A.to_string()));
    let pin = m.detail(Pin, None);
    m.release(Dock, "second".into());
    let b = m.detail(Dock, Some(a.delta.cursor));
    assert_eq!(b.connection, Some(B.to_string()));
    assert!(b.delta.reset);
    assert_eq!(b.delta.points[0].at, T0 + 1000);
    assert_eq!(b.host.unwrap().seq, a.host.unwrap().seq);
    let mut replacement = History::default();
    replacement.push(T0 + 3000, false, &Values::default());
    m.inner.lock().histories.insert(B, replacement);
    let replaced = m.detail(Dock, Some(b.delta.cursor));
    assert!(replaced.delta.reset);
    assert_eq!(replaced.delta.points[0].at, T0 + 3000);
    m.set_tier(Dock, MonitorTier::Hour);
    let hour = m.detail(Dock, Some(replaced.delta.cursor));
    assert!(hour.delta.reset && hour.delta.points.is_empty());
    assert!(!m.detail(Pin, Some(pin.delta.cursor)).delta.reset);
    m.follow(Dock, "first".into(), None);
    let empty = m.detail(Dock, Some(hour.delta.cursor));
    assert!(empty.connection.is_none() && empty.host.is_none() && empty.delta.reset);
}

#[tokio::test(start_paused = true)]
async fn detail_advances_empty_cursors_trims_live_and_plots_only_closed_peaks() {
    let env = env().await;
    env.push(&[(A, 1)]);
    let m = &env.monitor;
    let slot = MonitorSlot::Dock;
    m.claim(slot, "owner".into(), Some(A.to_string()));
    let read = |cursor| m.detail(slot, Some(cursor));
    let mut d = m.detail(slot, None);
    assert!(d.delta.reset && d.delta.points.is_empty());
    assert!(!read(d.delta.cursor).delta.reset);
    for step in [500, 1000] {
        let mut state = m.inner.lock();
        let h = state.histories.entry(A).or_default();
        h.clear();
        for i in 0..180 {
            h.push(
                T0 + i * step,
                false,
                &Values {
                    rx: Some(9000),
                    written: Some(7),
                    ..Default::default()
                },
            );
        }
        drop(state);
        d = read(d.delta.cursor);
        assert!(d.delta.reset);
        assert_eq!((d.delta.points.len(), d.network, d.io), (180, axis(9000), axis(7)));
        m.inner.lock().histories.get_mut(&A).unwrap().push(T0 + 180 * step, false, &Values::default());
        d = read(d.delta.cursor);
        assert!(!d.delta.reset);
        assert_eq!((d.drop_front, d.delta.points.len()), (1, 1));
    }
    for (tier, width) in [(MonitorTier::Hour, 60_000), (MonitorTier::Day, 1_800_000)] {
        m.set_tier(slot, tier);
        let mut state = m.inner.lock();
        let h = state.histories.get_mut(&A).unwrap();
        h.clear();
        for (offset, tx) in [(0, 20_000), (1, 0), (width, 9_000_000)] {
            h.push(
                T0 + offset,
                false,
                &Values {
                    tx: Some(tx),
                    ..Default::default()
                },
            );
        }
        drop(state);
        d = read(d.delta.cursor);
        assert!(d.delta.reset);
        assert_eq!(d.delta.points.len(), 1);
        assert_eq!(d.delta.points[0].at, T0 + width);
        assert_eq!(d.network, axis(20_000));
        assert!(!read(d.delta.cursor).delta.reset);
    }
}

#[tokio::test(start_paused = true)]
async fn usage_resets_and_changes_have_content_versions() {
    let env = env().await;
    env.push(&[(A, 1), (B, 1)]);
    let m = &env.monitor;
    let v = m.summary().usage_version;
    let reset = m.usage_since(None);
    assert!(reset.reset);
    assert_eq!(reset.version, v);
    assert_eq!(
        reset.changed.iter().map(|u| u.connection.clone()).collect::<Vec<_>>(),
        [A.to_string(), B.to_string()]
    );
    assert!(m.usage_since(Some(v)).changed.is_empty());
    env.push(&[(B, 1), (C, 1)]);
    let delta = m.usage_since(Some(v));
    assert!(!delta.reset);
    assert_eq!(delta.removed, [A.to_string()]);
    assert_eq!(delta.changed.len(), 1);
    assert_eq!(delta.changed[0].connection, C.to_string());
    assert_eq!(m.summary().usage_version, delta.version);
}

#[tokio::test(start_paused = true)]
async fn available_space_matches_the_longest_mount_at_a_directory_boundary() {
    let env = env().await;
    env.push(&[(A, 1)]);
    env.monitor.inner.lock().rows.get_mut(&A).unwrap().filesystems = vec![filesystem("/", 100, 50, 50), filesystem("/Volumes/Work", 100, 90, 10)];
    let mounts = env.host(A).filesystems;
    for (dir, path) in [
        ("/Volumes/Work", "/Volumes/Work"),
        ("/Volumes/Work/bench", "/Volumes/Work"),
        ("/Volumes/Work2", "/"),
        ("/tmp", "/"),
    ] {
        assert_eq!(
            env.monitor.available_space(A.to_string(), dir.into()),
            Some(mounts.iter().find(|v| v.path == path).unwrap().available_text.clone())
        );
    }
    assert_eq!(env.monitor.available_space(A.to_string(), "~/bench".into()), None);
}

#[tokio::test(start_paused = true)]
async fn unchanged_monitor_preferences_do_not_notify() {
    let env = env().await;
    let m = &env.monitor;
    let s = m.summary();
    let before = env.notices();
    m.set_enabled(s.enabled).await.unwrap();
    m.set_limits(s.limits.cpu, s.limits.memory, s.limits.disk).await.unwrap();
    assert_eq!(env.notices(), before);
}

#[tokio::test(start_paused = true)]
async fn monitor_click_rechecks_the_live_alert_focus_and_pin() {
    use crate::app::{AppPage, MonitorRoute, NoticeSource};
    let env = env().await;
    let app = &env.app;
    let host = alerting(&env).await;
    let id = format!("cpu-{host}");
    let diff = app.notice_diff(NoticeSource::Monitor, false);
    let alert = &env.alerts()[0];
    let notice = &diff.post[0];
    assert_eq!(
        (&notice.id, notice.serial, &notice.title, &notice.body),
        (&id, alert.serial, &alert.title, &alert.body)
    );
    assert!(notice.subtitle.is_empty());
    let sessions = app.sessions();
    let first = sessions.state().focused.unwrap();
    let second = connected(&env, host).await;
    assert_eq!(app.monitor_route(id.clone()), MonitorRoute::Terminal { focus: None });
    sessions.open_local();
    assert_eq!(app.monitor_route(id.clone()), MonitorRoute::Terminal { focus: Some(first.clone()) });
    app.navigate(AppPage::Settings);
    app.open_monitor_notice(id.clone());
    assert_eq!(app.state().page, AppPage::Terminal);
    assert_eq!(sessions.state().focused, Some(first.clone()));
    sessions.focus(second);
    env.mock.emit_session(
        1,
        rokan_core::ssh::SessionEvent::Reconnecting {
            attempt: 1,
            delay: std::time::Duration::from_secs(2),
        },
    );
    env.settle().await;
    assert_eq!(app.monitor_route(id.clone()), MonitorRoute::Terminal { focus: Some(first) });
    app.navigate(AppPage::Settings);
    env.limits(100, 100, 100).await;
    for prefix in ["cpu-", "memory-", "disk-"] {
        assert_eq!(app.monitor_route(format!("{prefix}{host}")), MonitorRoute::Raise);
    }
    for other in ["edit-asked-1", "unknown"] {
        assert_eq!(app.monitor_route(other.into()), MonitorRoute::Unknown);
    }
    app.open_monitor_notice(id.clone());
    assert_eq!(app.state().page, AppPage::Settings);
    assert_eq!(app.notice_diff(NoticeSource::Monitor, false).withdraw, [id]);
}

#[tokio::test(start_paused = true)]
async fn only_an_alert_from_a_background_connection_opens_a_new_terminal() {
    use crate::app::{AppPage, MonitorRoute};
    let env = env().await;
    let (id, _) = kept_disk_alert(&env).await;
    assert_eq!(env.app.monitor_route(id), MonitorRoute::Terminal { focus: None });

    let (env, host) = pinned_env().await;
    env.mock.set_filesystems(host, Some(vec![filesystem("/data", 100, 99, 1)]));
    env.ticks(4).await;
    let id = format!("disk-{host}");
    let connect = MonitorRoute::Connect { connection: host.to_string() };
    assert_eq!(env.app.monitor_route(id.clone()), connect);
    env.app.background().ask(host.to_string()).await.unwrap();
    env.app.pins().unpin(host.to_string()).await.unwrap();
    assert_eq!(env.app.monitor_route(id.clone()), connect);
    env.app.open_monitor_notice(id.clone());
    assert_eq!(env.app.state().page, AppPage::Terminal);
    assert_eq!(env.app.sessions().state().sessions.len(), 1);
    env.app.disconnect_host(host.to_string());
    env.ticks(1).await;
    assert!(!matches!(env.app.monitor_route(id), MonitorRoute::Connect { .. }));
}

#[test]
fn local_watch_requires_a_visible_consumer() {
    use crate::app::{AppPage::*, BootScreen::Shell};
    for (visible, page, local, id, watch) in [
        (true, Terminal, true, "monitor", true),
        (true, Terminal, true, "processes", true),
        (true, Terminal, true, "system", true),
        (true, Terminal, true, "commands", false),
        (true, Terminal, false, "monitor", false),
        (false, Terminal, true, "monitor", false),
        (true, Overview, true, "hosts", false),
        (true, Settings, true, "monitor", false),
    ] {
        assert_eq!(local_watch(visible, Shell, page, local, local_readings(id)), watch);
    }
}
#[test]
fn all_readings_use_the_same_warning_thresholds() {
    assert_eq!([749, 750, 850, 3000].map(process_level), [Normal, High, Alert, Alert]);
    for (value, limit, reported, expected) in [
        (749, 90, Normal, Normal),
        (750, 90, Normal, High),
        (899, 90, Normal, High),
        (900, 90, Normal, Alert),
        (100, 85, Alert, Alert),
        (300, 90, High, Normal),
        (800, 90, High, High),
        (950, 0, Normal, Normal),
    ] {
        assert_eq!(level_for(Some(value), limit, reported), expected)
    }
}
#[test]
fn first_gpu_wins_ties_and_missing_ranks_last() {
    let gpu = |name: &str, busy| HostGpu {
        name: name.into(),
        busy,
        level: Normal,
        busy_text: name.into(),
        vram_used: None,
        vram_total: None,
        vram_text: String::new(),
    };
    let gpus = [gpu("missing", None), gpu("first", Some(0)), gpu("second", Some(0))];
    assert_eq!(busiest_gpu(&gpus), Some(&gpus[1]));
}
#[test]
fn stale_text_uses_elapsed_seconds_and_relative_age() {
    for n in [1, 60, 3600] {
        let stale = stale_reading(n);
        assert!(stale.hint.contains(&i18n::t("ui-monitor-stale")));
        assert!(stale.stopped.contains(&n.to_string()));
    }
}
#[test]
fn unavailable_is_reserved_for_load() {
    assert_eq!(missing_widget("latency"), "—");
    assert_eq!(missing_widget("load"), i18n::t("ui-monitor-unavailable"));
}
#[test]
fn usage_hints_and_empty_readings() {
    assert_eq!(os_hint("Linux", "note"), "Linux\nnote");
    assert_eq!(os_hint("", "note"), "note");
    assert_eq!(reading_level("", Some(999), 85, Alert), (None, Normal));
    for (id, short, logo, version) in [
        ("debian", "Debian 12", Some("debian"), "12"),
        ("arch", "Arch Linux", Some("arch"), "Arch Linux"),
        ("windows", "Windows Server 2022", None, "2022"),
        ("", "Linux 6", None, "6"),
        ("debian", "", None, ""),
    ] {
        assert_eq!(os_cell(id, short), (logo.map(String::from), version.into()), "{id} {short}");
    }
}

#[tokio::test(start_paused = true)]
async fn only_a_fresh_latency_is_high() {
    let env = env().await;
    env.started(&[(A, 1)]).await;
    let limits = env.monitor.inner.core.settings.monitor_limits();
    for (latency, stale, high) in [(99, false, false), (100, false, true), (100, true, false)] {
        let usage = HostUsage {
            latency: Some(latency),
            latency_text: "ms".into(),
            stale,
            ..env.host(A).usage
        };
        assert_eq!(usage.displayed(limits).latency_high, high, "{latency} {stale}");
    }
}
#[test]
fn panel_requires_the_current_host() {
    use PanelState::*;
    for (target, enabled, local, matched, status, failed, want) in [
        (false, true, true, false, None, false, Empty),
        (true, false, true, false, None, false, Off),
        (true, true, false, false, None, false, LocalOff),
        (true, true, true, false, Some(MonitorStatus::Live), false, Waiting),
        (true, true, true, true, Some(MonitorStatus::NeedsAgent), true, NeedsAgent),
        (true, true, true, true, Some(MonitorStatus::Starting), false, Waiting),
        (true, true, true, true, Some(MonitorStatus::Paused), false, Status),
        (true, true, true, true, Some(MonitorStatus::Live), true, Failure),
        (true, true, true, true, Some(MonitorStatus::Live), false, Live),
    ] {
        assert_eq!(panel_state(target, enabled, local, matched, status, failed, false), want)
    }
}
#[test]
fn configuration_uses_cpu_identity() {
    for (model, expected) in [
        ("AMD Ryzen", "AES-NI · AMD-V"),
        ("Intel Core", "AES-NI · VT-x"),
        ("ARM", "AES · Virtualization"),
    ] {
        let mut info = crate::backend::mock::demo_info(LOCAL);
        info.cpu_model = model.into();
        info.aes = true;
        info.virt_ext = true;
        let rows = info_lines(&info, None, "en");
        assert!(rows.iter().any(|line| line.value == expected), "{model}");
    }
}

#[test]
fn agent_choices_depend_on_progress() {
    use MonitorAction::*;
    use MonitorAgentState::*;
    for (state, failed, keys, busy) in [
        (Absent, false, vec![Install], false),
        (Stopped, false, vec![Reinstall], false),
        (Denied, false, vec![Authorize], false),
        (Running, false, vec![Uninstall], false),
        (Upgrading, true, vec![Retry, Uninstall], false),
        (Upgrading, false, vec![], true),
        (Installing, false, vec![], true),
        (Unsupported, false, vec![], false),
        (Removing, false, vec![], true),
        (AppOutdated, false, vec![], false),
    ] {
        assert_eq!(agent_actions(state, failed), keys);
        assert_eq!(agent_busy(state, failed), busy)
    }
}

#[test]
fn configuration_combines_core_counts() {
    let mut info = crate::backend::mock::demo_info(LOCAL);
    info.cores_physical = Some(4);
    info.cores_logical = Some(8);
    assert!(
        info_lines(&info, None, "zh-Hans")
            .iter()
            .any(|line| line.label == "核心" && line.value == "物理 4 · 逻辑 8")
    );
}

#[test]
fn monitor_section_order_and_visibility() {
    use crate::processes::ProcessesStatus;
    use crate::settings::{MonitorWidget, WidgetStyle};
    let items = ["cpu", "memory", "network", "processes"].map(|id| MonitorWidget {
        id: id.into(),
        style: WidgetStyle::Value,
    });
    for count in 0..=4 {
        let rows = monitor_sections(&items[..count]);
        assert_eq!(rows[count.min(2)].id, "gpu");
        assert_eq!(rows.last().unwrap().id, "containers");
        assert_eq!(
            rows.iter().filter(|r| r.collapsed).map(|r| r.id.as_str()).collect::<Vec<_>>(),
            ["gpu", "targets", "containers"]
        );
        let targets = rows.iter().position(|row| row.id == "targets").unwrap();
        let last = rows.iter().position(|row| row.id == "network").unwrap_or(rows.len() - 3);
        assert_eq!(targets, last + 1);
    }
    assert!(hidden_sections(false, true, true, ProcessesStatus::Stale, true).is_empty());
    assert_eq!(
        hidden_sections(true, false, false, ProcessesStatus::Live, true),
        ["processes", "gpu", "targets", "containers"]
    );
    assert_eq!(hidden_sections(false, true, true, ProcessesStatus::Live, false), ["processes"]);
}

#[tokio::test(start_paused = true)]
async fn published_usage_keeps_the_alarm_apart_from_the_reading() {
    let env = env().await;
    env.limits(90, 90, 90).await;
    env.mock.set_monitor(A, scripted(cpus(&[vec![800; 3], vec![950; 62], vec![100; 3]].concat())));
    env.started(&[(A, 1)]).await;
    env.monitor.claim(MonitorSlot::Dock, "panel".into(), Some(A.to_string()));
    for (ticks, cpu, alarm, reading) in [(2, 800, Normal, High), (2, 950, High, Alert), (60, 950, Alert, Alert), (2, 100, Alert, Alert)] {
        env.ticks(ticks).await;
        let detail = env.monitor.detail(MonitorSlot::Dock, None).host.unwrap().usage;
        let overview = env.monitor.usage_since(None).changed.remove(0);
        for usage in [detail, overview] {
            assert_eq!((usage.cpu, usage.cpu_level, usage.cpu_reading_level), (Some(cpu), alarm, reading));
        }
    }
}

#[tokio::test(start_paused = true)]
async fn published_snapshot_carries_the_reading_levels_and_the_first_busiest_gpu() {
    use rokan_core::collect::Gpu;
    let env = env().await;
    env.limits(90, 60, 90).await;
    let gpu = |name: &str, busy: Option<f32>| Gpu {
        name: name.into(),
        busy,
        vram_used: None,
        vram_total: None,
    };
    let mut readings = readings(&[(800, 700); 5]);
    for reading in &mut readings {
        reading.memory = memory(1000, 300, 1000, 200);
        reading.gpu = Some(vec![gpu("missing", None), gpu("first", Some(0.95)), gpu("second", Some(0.95))]);
    }
    env.mock.set_monitor(A, scripted(readings));
    env.mock
        .set_filesystems(A, Some(vec![filesystem("/", 100, 80, 20), filesystem("/data", 100, 90, 10)]));
    env.started(&[(A, 1)]).await;
    env.monitor.claim(MonitorSlot::Dock, "panel".into(), Some(A.to_string()));
    env.ticks(3).await;
    let host = env.monitor.detail(MonitorSlot::Dock, None).host.unwrap();
    let overview = env.monitor.usage_since(None).changed.remove(0);
    for usage in [&host.usage, &overview] {
        assert_eq!(
            (usage.cpu_reading_level, usage.memory_reading_level, usage.disk_reading_level),
            (High, Alert, Alert)
        );
    }
    assert_eq!(host.swap_level, Alert);
    assert_eq!(host.filesystems.iter().map(|fs| fs.level).collect::<Vec<_>>(), [High, Alert]);
    assert_eq!(host.gpus.iter().map(|gpu| gpu.level).collect::<Vec<_>>(), [Normal, Alert, Alert]);
    assert_eq!(busiest_gpu(&host.gpus), Some(&host.gpus[1]));
    assert_eq!(host.gpu_meta, i18n::tf("ui-monitor-gpu-max", &[("value", Arg::Str("95%".into()))]));
    let mut unread = host.clone();
    for gpu in &mut unread.gpus {
        (gpu.busy, gpu.busy_text) = (None, String::new());
    }
    assert_eq!(unread.displayed(Limits { cpu: 90, memory: 90, disk: 90 }).gpu_meta, "");
}

#[tokio::test(start_paused = true)]
async fn a_reader_two_versions_behind_gets_the_whole_publication() {
    let env = env().await;
    env.push(&[(A, 1), (B, 1)]);
    let m = &env.monitor;
    let seen = m.usage_since(None).version;
    for hosts in [&[(B, 1), (C, 1)][..], &[(C, 1)][..]] {
        env.push(hosts);
        m.summary();
    }
    let delta = m.usage_since(Some(seen));
    assert_eq!((delta.version, delta.reset), (seen + 2, true));
    assert_eq!(delta.changed.iter().map(|u| u.connection.clone()).collect::<Vec<_>>(), [C.to_string()]);
    assert!(delta.removed.is_empty());
}

#[test]
fn the_level_hint_claims_a_minute_only_for_a_sustained_alarm() {
    for (reading, alarm, key) in [
        (Normal, Normal, None),
        (High, Normal, Some("ui-tip-bar-high")),
        (Alert, Normal, Some("ui-tip-bar-alert")),
        (Alert, High, Some("ui-tip-bar-alert")),
        (Alert, Alert, Some("ui-tip-level-alert")),
    ] {
        assert_eq!(level_hint(reading, alarm), key.map(i18n::t), "{reading:?} {alarm:?}");
    }
}

#[test]
fn the_system_panel_shows_a_working_or_leaving_agent() {
    use MonitorAgentState::*;
    for (state, failed, shown) in [
        (Running, false, true),
        (Running, true, false),
        (Removing, false, true),
        (Removing, true, true),
        (Absent, false, false),
        (Upgrading, true, false),
    ] {
        assert_eq!(show_system_agent(state, failed), shown, "{state:?} {failed}");
    }
}

#[test]
fn configuration_keeps_devices_apart_and_omits_what_is_missing() {
    use rokan_core::collect::InfoDisk;
    let mut info = crate::backend::mock::demo_info(LOCAL);
    (info.aes, info.virt_ext) = (false, false);
    info.disks = [("disk0", 1, None), ("disk1", 2, Some(true))]
        .map(|(name, size, ssd)| InfoDisk {
            name: name.into(),
            size: size << 40,
            model: None,
            ssd,
        })
        .into();
    info.gpus = [("A", None), ("B", Some(8 << 30))]
        .map(|(name, vram_total)| Gpu {
            name: name.into(),
            busy: None,
            vram_used: None,
            vram_total,
        })
        .into();
    let lines = info_lines(&info, None, "en");
    let rows = |group| {
        let rows = lines.iter().filter(|line| line.group == group);
        rows.map(|line| (line.label.as_str(), line.value.as_str())).collect::<Vec<_>>()
    };
    assert_eq!(rows(InfoGroup::Disk), [("disk0", "1.0 TB"), ("disk1", "2.0 TB · SSD")]);
    assert_eq!(rows(InfoGroup::Gpu), [("A", ""), ("B", "8.0 GB")]);
    assert!(!lines.iter().any(|line| line.key == "ui-system-instructions"));
}
