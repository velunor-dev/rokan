//! Chart shots use smooth cumulative counters. The demo's modular jitter wraps every
//! few ticks and creates one-sample troughs when the collector differences those counters.
//! Per-connection monitor, process and agent fixtures. Record the opening line and reserve
//! scripted process replies at call time so gates cannot reorder them. Existing collectors
//! read updated scripts. An unsupported script fails reads until a new open reports it as
//! unsupported. Without an agent script, probes and history return no data without counting
//! as calls.

use super::*;
use rokan_core::collect::{Cpu, CpuTimes, Disk, Gpu, InfoDisk, Interface, Memory, Past, Point, Process, Summary, Target, Virtualization};

#[derive(Default)]
pub enum MockMonitor {
    #[default]
    Demo,
    SlowDemo,
    Script {
        readings: Vec<Reading>,
        slow: bool,
    },
    Steady(MockUsage),
    Paused,
    Unsupported,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MockUsage {
    pub cpu: u64,
    pub memory: u64,
    pub swap: u64,
    pub load: u32,
    pub rx: u64,
    pub tx: u64,
}

impl AgentInfo {
    pub(crate) fn linux(installed: Installed) -> Self {
        Self {
            foreign: false,
            target: LINUX_X86_64,
            version: (installed != Installed::Absent).then(|| rokan_core::collect::AGENT_VERSION.into()),
            installed,
            root: rokan_core::ssh::RootAccess::Sudo,
            init: true,
            others: 0,
        }
    }
}

#[derive(Clone)]
pub struct MockAgent {
    pub probe: Result<Option<AgentInfo>, AgentFault>,
    pub install: Result<(), AgentFault>,
    pub upgrade: Result<(), AgentFault>,
    pub root_check: Result<(), AgentFault>,
    pub uninstall: Result<(), AgentFault>,
    pub past: Option<Past>,
}

#[derive(Clone)]
pub enum MockListing {
    Listing(Listing),
    Paused,
    Unsupported,
    TooMany,
    Failed,
}

#[derive(Clone)]
pub enum MockSignalled {
    Answer(Signalled),
    Paused,
    Failed,
}

pub(super) const NO_READING: Reading = Reading {
    gpu: None,
    uptime: None,
    cpu: None,
    memory: None,
    load: None,
    net: None,
    io: None,
};

#[derive(Default)]
pub(super) struct Monitored {
    pub(super) script: MockMonitor,
    taken: usize,
    chart: bool,
    pub(super) filesystems: Option<Option<Vec<Filesystem>>>,
    pub(super) system: Option<System>,
    pub(super) latency: Option<Duration>,
    stale: bool,
    listings: Vec<MockListing>,
    listed: usize,
    signalled: Option<MockSignalled>,
    signals: Vec<(Target, Signal)>,
    killed: Vec<Target>,
    pub(super) agent: Option<MockAgent>,
}

impl Monitored {
    fn windows(&self) -> bool {
        self.system.as_ref().is_some_and(|system| system.distro_id == "windows")
    }

    fn processes(&mut self) -> MockListing {
        let answer = match self.listings.get(self.listed).or(self.listings.last()) {
            Some(answer) => answer.clone(),
            None => MockListing::Listing(demo_listing(self.listed as u64, &self.killed, self.windows())),
        };
        self.listed += 1;
        answer
    }

    fn signal(&mut self, target: Target, signal: Signal, answer: MockSignalled) -> MockSignalled {
        if matches!(answer, MockSignalled::Answer(Signalled::Sent)) {
            self.killed.push(target.clone());
        }
        self.signals.push((target, signal));
        answer
    }

    fn refusal(&self) -> Option<MonitorError> {
        match self.script {
            MockMonitor::Paused => Some(MonitorError::Paused),
            MockMonitor::Unsupported => Some(MonitorError::Failed(BackendError::Unavailable)),
            MockMonitor::Demo | MockMonitor::SlowDemo | MockMonitor::Script { .. } | MockMonitor::Steady(_) => None,
        }
    }

    fn sample(&mut self, connection: Uuid) -> Reading {
        let mut reading = match &self.script {
            MockMonitor::Script { readings, .. } => readings.get(self.taken).or(readings.last()).cloned().unwrap_or(NO_READING),
            MockMonitor::Steady(usage) => steady_reading(usage, self.taken as u64),
            _ => demo_reading(connection, self.taken as u64, if self.chart { chart_counter } else { grow }),
        };
        if matches!(self.script, MockMonitor::Demo | MockMonitor::Steady(_)) {
            reading.gpu = demo_gpus(connection, self.taken as u64);
        }
        if self.windows() {
            reading.load = None;
        }
        self.taken += 1;
        reading
    }
}

fn demo_gpus(connection: Uuid, n: u64) -> Option<Vec<Gpu>> {
    let busy = |offset| Some(((n * 7 + offset) % 90 + 5) as f32 / 100.0);
    if connection.is_nil() {
        return Some(vec![Gpu {
            name: "Apple M3 Pro".into(),
            busy: busy(12u64),
            vram_used: Some((3100 + n % 128) << 20),
            vram_total: None,
        }]);
    }
    (connection == SHOWCASE_HOSTS[0]).then(|| {
        [(0, 82u64), (1, 29)]
            .map(|(index, offset)| Gpu {
                name: format!("NVIDIA L4 #{index}"),
                busy: busy(offset),
                vram_used: Some(((offset + n) % 16 + 4) << 30),
                vram_total: Some(24 << 30),
            })
            .into()
    })
}

pub(crate) fn demo_info(connection: Uuid) -> Info {
    let local = connection.is_nil();
    Info {
        cpu_model: if local { "Apple M3 Pro" } else { "AMD EPYC 7543" }.into(),
        cores_physical: Some(if local { 12 } else { 4 }),
        cores_logical: Some(if local { 12 } else { 4 }),
        base_mhz: (!local).then_some(2800),
        aes: true,
        virt_ext: true,
        memory_total: Some(if local { 36 } else { 8 } << 30),
        swap_total: Some(2 << 30),
        disks: vec![InfoDisk {
            name: if local { "Macintosh HD" } else { "nvme0n1" }.into(),
            model: (!local).then(|| "Samsung SSD 980".into()),
            size: if local { 994 } else { 512 } << 30,
            ssd: (!local).then_some(true),
        }],
        gpus: demo_gpus(connection, 0).unwrap_or_default(),
        os: if local { "macOS 15.4" } else { "Ubuntu 24.04 LTS" }.into(),
        kernel: if local { "Darwin 24.4.0" } else { "6.8.0-48-generic" }.into(),
        arch: if local { "arm64" } else { "x86_64" }.into(),
        virtualization: Virtualization::Physical,
    }
}

fn grow(n: u64, step: u64, salt: u64) -> u64 {
    n * step + (n * 7919 + salt) % (step / 2)
}

#[cfg(feature = "mock")]
impl App {
    pub fn mock_chart(&self, connection: &str) {
        if let (Some(mock), Ok(id)) = (self.mock.get(), Uuid::parse_str(connection)) {
            mock.lock().monitor(id).chart = true;
        }
    }
}

fn chart_counter(n: u64, step: u64, salt: u64) -> u64 {
    let phase = n as f64 / 10. + salt as f64;
    n * step + (step as f64 * (1. + phase.sin()) * 0.75).round() as u64
}

fn demo_reading(connection: Uuid, n: u64, counter: fn(u64, u64, u64) -> u64) -> Reading {
    let salt = (connection.as_u128() % 1000) as u64;
    let cores: Vec<(u32, CpuTimes)> = (0..if connection.is_nil() { 12 } else { 4 })
        .map(|core| {
            let total = 1_000_000 + 100 * n;
            let idle = total - counter(n, 40, salt + 11 * u64::from(core));
            (core, CpuTimes { idle, total })
        })
        .collect();
    let all = CpuTimes {
        idle: cores.iter().map(|(_, times)| times.idle).sum(),
        total: cores.iter().map(|(_, times)| times.total).sum(),
    };
    let total = if connection.is_nil() { 36 } else { 8 } << 30;
    let used = (if connection.is_nil() { 21 << 10 } else { 2048 } + (n * 37 + salt) % 4096) << 20;
    let swapped = ((n + salt) % 16) << 24;
    let load = |minutes: u64| ((n * 13 / minutes + salt) % 300) as f32 / 100.0;
    let interface = |name: &str, scale: u64, salt: u64| Interface {
        name: name.into(),
        received: counter(n, 125_000 / scale, salt),
        sent: counter(n, 40_000 / scale, salt),
    };
    let disk = |name: &str, salt: u64| Disk {
        name: name.into(),
        read: counter(n, 262_144, salt),
        written: counter(n, 524_288, salt),
    };
    Reading {
        gpu: None,
        uptime: Some((86_400 + salt * 3_600 + n) * 100),
        cpu: Some(Cpu { all, cores }),
        memory: Some(Memory {
            total,
            available: total - used,
            swap_total: 2 << 30,
            swap_free: (2 << 30) - swapped,
        }),
        load: Some([load(1), load(5), load(15)]),
        net: Some(if connection.is_nil() {
            vec![interface("en0", 1, salt)]
        } else {
            vec![interface("eth0", 1, salt), interface("eth1", 10, salt + 1)]
        }),
        io: Some(if connection.is_nil() {
            vec![disk("disk0", salt)]
        } else {
            vec![disk("sda", salt), disk("nvme0n1", salt + 1)]
        }),
    }
}

fn steady_reading(usage: &MockUsage, n: u64) -> Reading {
    let core = CpuTimes {
        idle: (1000 - usage.cpu.min(1000)) * n,
        total: 1000 * n,
    };
    let total = 8u64 << 30;
    let load = |share: u32| (usage.load * share) as f32 / 1000.0;
    Reading {
        gpu: None,
        uptime: Some((86_400 + n) * 100),
        cpu: Some(Cpu {
            all: CpuTimes {
                idle: core.idle * 4,
                total: core.total * 4,
            },
            cores: (0..4).map(|id| (id, core.clone())).collect(),
        }),
        memory: Some(Memory {
            total,
            available: total - total / 1000 * usage.memory.min(1000),
            swap_total: 2 << 30,
            swap_free: (2 << 30) - (2 << 30) / 1000 * usage.swap.min(1000),
        }),
        load: Some([load(10), load(8), load(7)]),
        net: Some(vec![Interface {
            name: "eth0".into(),
            received: usage.rx * n,
            sent: usage.tx * n,
        }]),
        io: Some(vec![Disk {
            name: "sda".into(),
            read: n << 20,
            written: n << 21,
        }]),
    }
}

fn demo_filesystems() -> Option<Vec<Filesystem>> {
    let gib = 1 << 30;
    let filesystem = |path: &str, total: u64, used: u64, available: u64| Filesystem {
        display_name: None,
        path: path.into(),
        total: total * gib,
        used: used * gib,
        available: available * gib,
    };
    Some(vec![filesystem("/", 64, 23, 38), filesystem("/data", 512, 371, 141)])
}

pub(super) fn demo_past() -> Past {
    let now = NOW as u64;
    let points = (0..8640u64)
        .map(|i| (i, now - 86_390 + i * 10))
        .filter(|(_, at)| !(now - 7_200..now - 3_600).contains(at))
        .map(|(i, at)| Point {
            at,
            summary: Summary {
                cpu: Some((200 + (i * 7) % 500) as u16),
                memory: Some((400 + (i * 3) % 300) as u16),
                swap: Some((i % 50) as u16),
                load: Some((50 + (i * 11) % 250) as u32),
                rx: Some(grow(1, 125_000, i)),
                tx: Some(grow(1, 40_000, i)),
                read: Some(grow(1, 262_144, i)),
                written: Some(grow(1, 524_288, i)),
            },
        })
        .collect();
    Past { now, epoch: 1, points }
}

type Row = (u32, u32, u32, char, u32, u64, u64, u64, &'static str, &'static str);

const LINUX: &[Row] = &[
    (1, 0, 0, 'S', 1, 12, 0, 15, "systemd", "/sbin/init"),
    (2, 0, 0, 'S', 1, 0, 0, 15, "kthreadd", ""),
    (
        412,
        1,
        0,
        'S',
        1,
        6,
        0,
        1_820,
        "sshd",
        "sshd: /usr/sbin/sshd -D [listener] 0 of 10-100 startups",
    ),
    (
        640,
        1,
        0,
        'S',
        18,
        96,
        12,
        2_310,
        "dockerd",
        "/usr/bin/dockerd -H fd:// --containerd=/run/containerd/containerd.sock",
    ),
    (
        702,
        1,
        0,
        'S',
        1,
        2,
        0,
        3_050,
        "nginx",
        "nginx: master process /usr/sbin/nginx -g daemon on; master_process on;",
    ),
    (703, 702, 33, 'S', 1, 8, 6, 3_052, "nginx", "nginx: worker process"),
    (704, 702, 33, 'S', 1, 8, 4, 3_052, "nginx", "nginx: worker process"),
    (811, 1, 1000, 'S', 5, 64, 20, 2_940, "redis-server", "/usr/bin/redis-server 127.0.0.1:6379"),
    (
        1204,
        1,
        1000,
        'S',
        12,
        512,
        85,
        4_120,
        "app-web",
        "/srv/app/bin/app-web --port 8080 --workers 4",
    ),
    (1205, 1, 1000, 'R', 6, 256, 160, 4_125, "app-worker", "/srv/app/bin/app-worker --queue default"),
    (1890, 412, 0, 'S', 1, 7, 0, 8_402_315, "sshd", "sshd: app [priv]"),
    (1902, 1890, 1000, 'S', 1, 5, 0, 8_402_390, "bash", "-bash"),
    (2210, 1205, 1000, 'Z', 1, 0, 0, 8_639_870, "convert", ""),
];

const WINDOWS: &[Row] = &[
    (4, 0, 0, 'S', 212, 1, 2, 15, "System", ""),
    (
        1284,
        960,
        0,
        'S',
        18,
        42,
        3,
        1_420,
        "svchost.exe",
        r"C:\Windows\System32\svchost.exe -k netsvcs -p",
    ),
    (1932, 960, 0, 'S', 31, 268, 11, 1_860, "MsMpEng.exe", ""),
    (2764, 812, 0, 'S', 24, 134, 24, 2_110, "dwm.exe", ""),
    (4188, 4120, 1000, 'S', 96, 212, 8, 6_240, "explorer.exe", r"C:\Windows\explorer.exe"),
    (6032, 4188, 1000, 'R', 22, 486, 62, 9_310, "node.exe", r"C:\Tools\node\node.exe server.js"),
    (
        6420,
        4188,
        1000,
        'S',
        14,
        96,
        5,
        9_870,
        "powershell.exe",
        r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe",
    ),
];

fn demo_listing(n: u64, killed: &[Target], windows: bool) -> Listing {
    let rows = if windows { WINDOWS } else { LINUX };
    let user = |uid| match uid {
        0 if windows => "SYSTEM",
        1000 if windows => "alex",
        0 => "root",
        33 => "www-data",
        _ => "app",
    };
    let processes = rows
        .iter()
        .map(|&(pid, parent, uid, state, threads, mib, busy, start_cs, name, command)| Process {
            pid,
            parent,
            uid,
            user: Some(user(uid).into()),
            state,
            threads,
            resident: mib << 20,
            cpu_ms: (u64::from(pid) * 13 + if busy == 0 { 0 } else { grow(n, busy, u64::from(pid)) }) * 10,
            started_ms: start_cs * 10,
            name: name.into(),
            command: command.into(),
        });
    let mut listing = Listing {
        boot: "6a3c1f9e-52b4-4d7a-9e81-0c2d4b6f8a17".into(),
        uptime_ms: 86_400_000 + 5000 * n,
        space: Some(4_026_531_836),
        processes: processes.collect(),
    };
    let gone: Vec<u32> = listing
        .processes
        .iter()
        .map(|process| process.pid)
        .filter(|&pid| listing.target(pid).is_some_and(|target| killed.contains(&target)))
        .collect();
    listing.processes.retain(|process| !gone.contains(&process.pid));
    listing
}

pub(super) struct MockMonitorLink {
    pub(super) endpoint: Option<Endpoint>,
    pub(super) mock: Arc<MockBackend>,
    pub(super) connection: Uuid,
}

impl MockMonitorLink {
    fn run<'a, T: Send + 'a>(&'a self, op: &'static str, work: impl FnOnce(&mut Monitored) -> T + Send + 'a) -> BoxFuture<'a, Result<T, MonitorError>> {
        self.claimed(op, |_| (), move |monitored, ()| work(monitored))
    }

    fn claimed<'a, Q: Send + 'a, T: Send + 'a>(
        &'a self,
        op: &'static str,
        take: impl FnOnce(&mut Monitored) -> Q,
        work: impl FnOnce(&mut Monitored, Q) -> T + Send + 'a,
    ) -> BoxFuture<'a, Result<T, MonitorError>> {
        let connection = self.connection;
        let (call, claimed) = self.mock.claim(op, Some(format!("{op} {connection}")), |state| take(state.monitor(connection)));
        let call = self.mock.finish(call, move |state| {
            let monitored = state.monitor(connection);
            Ok(match monitored.refusal() {
                Some(refusal) => Err(refusal),
                None => Ok(work(monitored, claimed)),
            })
        });
        Box::pin(async move { call.await.map_err(MonitorError::Failed)? })
    }

    fn quiet<'a, T: Send + 'a>(&'a self, op: &'static str, work: impl FnOnce(&mut Monitored) -> T + Send + 'a) -> BoxFuture<'a, Result<T, MonitorError>> {
        let connection = self.connection;
        let call = self.mock.finish(self.mock.quiet(op), move |state| Ok(work(state.monitor(connection))));
        Box::pin(async move { call.await.map_err(MonitorError::Failed) })
    }
}

impl MonitorLink for MockMonitorLink {
    fn endpoint(&self) -> Option<&Endpoint> {
        self.endpoint.as_ref()
    }

    fn info(&self) -> BoxFuture<'_, Result<Info, MonitorError>> {
        let id = self.connection;
        self.run(method::MONITOR_INFO, move |monitored| {
            let mut info = demo_info(id);
            if let Some(system) = &monitored.system {
                info.os.clone_from(&system.os);
                info.kernel.clone_from(&system.kernel);
            }
            info
        })
    }

    fn system(&self) -> BoxFuture<'_, Result<System, MonitorError>> {
        if self.connection.is_nil() {
            let info = demo_info(self.connection);
            return Box::pin(ready(Ok(System {
                os: info.os,
                short: "macOS 15".into(),
                kernel: info.kernel,
                distro_id: "macos".into(),
            })));
        }
        if self.mock.lock().windows.contains(&self.connection) {
            return Box::pin(ready(Err(MonitorError::Unsupported)));
        }
        self.quiet(method::MONITOR_SYSTEM, |monitored| {
            monitored.system.clone().unwrap_or_else(|| System {
                os: "Ubuntu 24.04 LTS".into(),
                short: "Ubuntu 24.04".into(),
                distro_id: "ubuntu".into(),
                kernel: "6.8.0-48-generic".into(),
            })
        })
    }

    fn ping(&self) -> BoxFuture<'_, Result<Duration, MonitorError>> {
        if self.connection.is_nil() {
            return Box::pin(ready(Err(MonitorError::Unsupported)));
        }
        self.quiet(method::MONITOR_PING, |monitored| monitored.latency.unwrap_or(Duration::from_millis(32)))
    }

    fn slow(&self) -> bool {
        matches!(
            self.mock.lock().monitor(self.connection).script,
            MockMonitor::SlowDemo | MockMonitor::Script { slow: true, .. }
        )
    }

    fn current(&self) -> BoxFuture<'_, bool> {
        let connection = self.connection;
        let call = self.mock.run_with(
            method::MONITOR_CURRENT,
            Some(format!("{} {connection}", method::MONITOR_CURRENT)),
            move |state| Ok(!state.monitor(connection).stale),
        );
        Box::pin(async move { call.await.unwrap_or(false) })
    }

    fn sample(&self) -> BoxFuture<'_, Result<Reading, MonitorError>> {
        let connection = self.connection;
        self.run(method::MONITOR_SAMPLE, move |monitored| monitored.sample(connection))
    }

    fn disks(&self) -> BoxFuture<'_, Result<Option<Vec<Filesystem>>, MonitorError>> {
        let local = self.connection.is_nil();
        self.run(method::MONITOR_DISKS, move |monitored| {
            monitored.filesystems.clone().unwrap_or_else(|| {
                if local {
                    Some(vec![Filesystem {
                        display_name: Some("Macintosh HD".into()),
                        path: "/".into(),
                        total: 994 << 30,
                        used: 412 << 30,
                        available: 582 << 30,
                    }])
                } else {
                    demo_filesystems()
                }
            })
        })
    }

    fn processes(&self) -> BoxFuture<'_, Result<Listing, MonitorError>> {
        let call = self.claimed(method::MONITOR_PROCESSES, Monitored::processes, |_, answer| answer);
        Box::pin(async move {
            match call.await? {
                MockListing::Listing(listing) => Ok(listing),
                MockListing::Paused => Err(MonitorError::Paused),
                MockListing::Unsupported => Err(MonitorError::Unsupported),
                MockListing::TooMany => Err(MonitorError::Failed(BackendError::Manager(ManagerError::CommandLimit(CommandLimit::Output)))),
                MockListing::Failed => Err(MonitorError::Failed(BackendError::Unavailable)),
            }
        })
    }

    fn past(&self) -> BoxFuture<'_, Result<Option<Past>, MonitorError>> {
        if self.mock.lock().monitor(self.connection).agent.is_none() {
            return Box::pin(ready(Ok(None)));
        }
        self.run(method::MONITOR_PAST, |monitored| monitored.agent.as_ref().and_then(|agent| agent.past.clone()))
    }

    fn signal(&self, target: Target, signal: Signal) -> BoxFuture<'_, Result<Signalled, MonitorError>> {
        let call = self.claimed(
            method::MONITOR_SIGNAL,
            |monitored| monitored.signalled.clone().unwrap_or(MockSignalled::Answer(Signalled::Sent)),
            move |monitored, answer| monitored.signal(target, signal, answer),
        );
        Box::pin(async move {
            match call.await? {
                MockSignalled::Answer(signalled) => Ok(signalled),
                MockSignalled::Paused => Err(MonitorError::Paused),
                MockSignalled::Failed => Err(MonitorError::Failed(BackendError::Unavailable)),
            }
        })
    }
}

impl Drop for MockMonitorLink {
    fn drop(&mut self) {
        self.mock.lock().monitors_dropped += 1;
    }
}

impl MockBackend {
    pub fn set_monitor(&self, connection: Uuid, script: MockMonitor) {
        let mut state = self.lock();
        let monitored = state.monitor(connection);
        monitored.script = script;
        monitored.taken = 0;
    }

    pub fn set_filesystems(&self, connection: Uuid, filesystems: Option<Vec<Filesystem>>) {
        self.lock().monitor(connection).filesystems = Some(filesystems);
    }

    pub fn set_system(&self, connection: Uuid, system: System) {
        self.lock().monitor(connection).system = Some(system);
    }

    pub fn set_latency(&self, connection: Uuid, latency: Duration) {
        self.lock().monitor(connection).latency = Some(latency);
    }

    pub fn set_monitor_current(&self, connection: Uuid, current: bool) {
        self.lock().monitor(connection).stale = !current;
    }

    pub fn monitors_dropped(&self) -> usize {
        self.lock().monitors_dropped
    }

    pub fn line(&self, connection: Uuid) -> Line {
        self.lock().line(connection)
    }

    /// The files on the host that `upload` left and `remove_upload` has not taken away.
    pub fn uploads(&self, connection: Uuid) -> Vec<(Upload, Arc<[u8]>)> {
        let state = self.lock();
        let held = state.uploads.iter().filter(|(on, ..)| *on == connection);
        held.map(|(_, upload, bytes)| (upload.clone(), bytes.clone())).collect()
    }

    pub fn monitor_lines(&self) -> Vec<(Uuid, Line)> {
        self.lock().monitor_lines.clone()
    }

    /// The agent of a Windows host becomes one for Windows.
    pub fn set_agent(&self, connection: Uuid, mut agent: MockAgent) {
        let mut state = self.lock();
        if state.windows.contains(&connection)
            && let Ok(Some(info)) = &mut agent.probe
        {
            info.target.system = AgentSystem::Windows;
        }
        state.monitor(connection).agent = Some(agent);
    }

    pub fn set_windows_agent(&self, available: bool) {
        self.lock().without_windows_agent = !available;
    }

    /// Makes `line` lead to the computer that the connection names now, whatever is saved later.
    pub fn set_line(&self, line: Line, connection: Uuid) {
        let mut state = self.lock();
        let server = state.server(connection);
        state.servers.insert(line, server);
    }

    pub fn set_openssh(&self, connection: Uuid, source: OpensshSource) {
        self.lock().openssh.insert(connection, source);
    }

    /// What a removal of the OpenSSH server ends with. Without a word of it, it is `Removed`.
    pub fn set_openssh_removal(&self, connection: Uuid, removal: OpensshRemoval) {
        self.lock().openssh_removals.insert(connection, removal);
    }

    /// Switches the greeting, the agent's target, the system, the services and the files of the host together.
    pub fn set_windows(&self, connection: Uuid, on: bool) {
        self.remote(connection).windows(on);
        let mut state = self.lock();
        if on {
            state.windows.insert(connection);
        } else {
            state.windows.remove(&connection);
        }
        state.management.entry(connection).or_default().set_windows(on);
        let monitored = state.monitor(connection);
        monitored.system = on.then(|| System {
            os: "Windows Server 2022 Datacenter".into(),
            short: "Windows Server 2022 Datacenter".into(),
            distro_id: "windows".into(),
            kernel: "10.0.20348".into(),
        });
        let agent = monitored.agent.get_or_insert_with(|| MockAgent {
            probe: Ok(Some(AgentInfo::linux(Installed::Running))),
            install: Ok(()),
            upgrade: Ok(()),
            root_check: Ok(()),
            uninstall: Ok(()),
            past: None,
        });
        if let Ok(Some(info)) = &mut agent.probe {
            info.target.system = if on { AgentSystem::Windows } else { AgentSystem::Linux };
        }
    }

    pub(super) fn agent_call<'a, T: Send + 'a>(
        &'a self,
        op: &'static str,
        connection: Uuid,
        work: impl FnOnce(&mut MockAgent, &mut MockMonitor) -> Result<T, AgentFault> + Send + 'a,
    ) -> BoxFuture<'a, Result<T, AgentFault>> {
        let call = self.run_with(op, Some(format!("{op} {connection}")), move |state| {
            state.unlocked()?;
            let taken = matches!(op, method::AGENT_UPGRADE | method::AGENT_UNINSTALL);
            if taken && state.management.get_mut(&connection).is_some_and(|fixture| fixture.plugin_running()) {
                return Ok(Err(AgentFault::Failed(rokan_core::ssh::AgentFailure::Busy)));
            }
            let monitor = state.monitor(connection);
            let result = monitor.agent.as_mut().map_or(Err(AgentFault::Other), |agent| work(agent, &mut monitor.script));
            if taken
                && result.is_ok()
                && let Some(fixture) = state.management.get_mut(&connection)
            {
                fixture.agent_replaced(op == method::AGENT_UNINSTALL);
            }
            Ok(result)
        });
        Box::pin(async move {
            call.await.map_err(|e| match e {
                BackendError::Vault(VaultError::Locked) => AgentFault::Locked,
                _ => AgentFault::Other,
            })?
        })
    }

    pub fn set_processes(&self, connection: Uuid, listings: Vec<MockListing>) {
        let mut state = self.lock();
        let monitored = state.monitor(connection);
        monitored.listings = listings;
        monitored.listed = 0;
    }

    pub fn set_signalled(&self, connection: Uuid, signalled: MockSignalled) {
        self.lock().monitor(connection).signalled = Some(signalled);
    }

    pub fn signals(&self, connection: Uuid) -> Vec<(Target, Signal)> {
        self.lock().monitor(connection).signals.clone()
    }
}

impl State {
    pub(super) fn monitor(&mut self, connection: Uuid) -> &mut Monitored {
        self.monitors.entry(connection).or_default()
    }

    pub(super) fn line(&mut self, connection: Uuid) -> Line {
        let lookup = |id| self.connections.iter().find(|p| p.id == id);
        let route = lookup(connection).map_or_else(|| vec![(connection, 0)], |profile| crate::pins::route(profile, lookup));
        let next = Line(self.lines.len() as u64 + 1);
        let line = *self.lines.entry(route).or_insert(next);
        let server = self.server(connection);
        self.servers.entry(line).or_insert(server);
        line
    }

    pub(super) fn wants_agent_install(&self, connection: Uuid, line: Line) -> BResult<bool> {
        let asks = self.connections[self.connection_index(connection)?].options.install_agent;
        Ok(asks && self.servers.get(&line).is_none_or(|server| *server == self.server(connection)))
    }

    pub(super) fn server(&self, connection: Uuid) -> (String, Endpoint) {
        let profile = self.connections.iter().find(|p| p.id == connection);
        profile.map_or_else(
            || {
                let unknown = Endpoint {
                    host: connection.to_string(),
                    port: 22,
                };
                (String::new(), unknown)
            },
            |p| (p.user.clone(), connections::endpoint_of(p)),
        )
    }
}

pub(super) fn demo_network(down: f64, up: f64, local: bool) -> rokan_bench::Network {
    let latency = [
        ("cf", Some(8.0), 5.7),
        ("us-west", Some(142.3), 155.6),
        ("us-east", Some(209.1), 226.3),
        ("eu", Some(186.2), 201.8),
        ("tokyo", Some(36.5), 47.2),
        ("singapore", Some(49.7), 62.4),
        ("hongkong", Some(19.4), 27.9),
        ("hangzhou", None, 55.2),
        ("beijing", Some(72.1), 88.6),
        ("shenzhen", Some(28.3), 36.1),
    ];
    rokan_bench::Network::Measured {
        down_mbps: Some(down),
        up_mbps: Some(up),
        down_fault: None,
        up_fault: None,
        latency: latency
            .into_iter()
            .map(|(region, remote, here)| rokan_bench::Latency {
                region: region.into(),
                ms: if local { Some(here) } else { remote },
            })
            .collect(),
    }
}

pub(super) fn demo_bench(items: &[rokan_bench::Item], version: u32, single: u64, score: f64) -> rokan_bench::Outcome {
    use rokan_bench::{Disk, Item, Network};
    let cpu = items.contains(&Item::Cpu);
    let parts = |total| rokan_bench::CpuScore {
        integer: total + 10,
        deflate: total - 10,
        sha256: total + 15,
        matrix: total - 15,
        total,
    };
    rokan_bench::Outcome {
        version,
        cpu_single: cpu.then_some(parts(single)),
        cpu_multi: cpu.then_some(parts(single * 37 / 10)),
        threads: if cpu { 4 } else { 0 },
        memory_gbps: items.contains(&Item::Memory).then_some(score / 35.0),
        network: if items.contains(&Item::Net) {
            demo_network(942.0, 387.0, false)
        } else {
            Network::NotRun
        },
        disk: if items.contains(&Item::Disk) {
            Disk::Measured {
                write_mbps: score * 1.2,
                read_mbps: score * 1.6,
                random_iops: score * 52.0,
            }
        } else {
            Disk::NotRun
        },
    }
}

pub(super) struct MockBench(pub Vec<rokan_bench::Item>, pub u32, pub Arc<MockBackend>);

impl crate::backend::BenchLink for MockBench {
    fn status(&mut self) -> BoxFuture<'_, Result<rokan_core::ssh::BenchState, rokan_core::ssh::BenchFault>> {
        use rokan_bench::{Item, Progress, Stage};
        use rokan_core::ssh::BenchState;
        self.1 += 1;
        let stage = if self.0.contains(&Item::Net) {
            match self.1 {
                1 => Stage::NetDown,
                2 => Stage::NetUp,
                _ => Stage::Latency,
            }
        } else if self.0.contains(&Item::Cpu) {
            Stage::Cpu
        } else if self.0.contains(&Item::Memory) {
            Stage::Memory
        } else {
            Stage::DiskWrite
        };
        let reply = if self.1 < 4 {
            BenchState::Running(Progress {
                stage,
                fraction: self.1 as f32 / 4.0,
            })
        } else {
            BenchState::Done(Box::new(demo_bench(&self.0, rokan_bench::BENCH_VERSION, 760, 1444.0)))
        };
        Box::pin(async move { self.2.run("bench_status", |_| Ok(reply)).await.map_err(|_| rokan_core::ssh::BenchFault::Busy) })
    }

    fn cancel(&mut self) -> BoxFuture<'_, Result<(), rokan_core::ssh::BenchFault>> {
        Box::pin(async move { self.2.run("bench_cancel", |_| Ok(())).await.map_err(|_| rokan_core::ssh::BenchFault::Busy) })
    }
}
