//! Linux resource collection and process controls in the jump container via
//! scripts/e2e.sh. Use a terminal's Line for bound collectors. The few account
//! limits sessions so a second terminal competes with collection.
//!
//! Keep signal tests confined to the container. Verify non-root execution and use
//! uniquely marked, short-lived targets. Run cost_collect separately with --run
//! so other tests do not contribute to the container's CPU counters.

mod common;

use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::{NoPrompts, open_for_line};
use rokan_collect::{COMMAND, Filesystem, PROCESS_SCRIPT, Reading, sample, sh_input};
use rokan_core::connections::{AuthRef, ConnectionDraft, SecretChange};
use rokan_core::datadir::DataDir;
use rokan_core::keystore::MemoryKeyStore;
use rokan_core::ssh::{
    CollectError, Collector, ConnectionManager, Line, Listing, Mode, Process, Settings, Sftp, Signal, Signalled, Source, SshTerminal, Target,
};
use rokan_core::vault::open::{OpenOutcome, Vault};
use rokan_ssh::Endpoint;
use rokan_ssh::channel::{ChannelEvent, ChannelOwner, PtyRequest, SessionChannel};
use rokan_ssh_testkit::E2eEnv;
use rokan_term::session::TermSize;
use tokio::runtime::Handle;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio::time::{Instant, MissedTickBehavior, interval, timeout};
use uuid::Uuid;
use zeroize::Zeroizing;

const PASSWORD: &str = "rokan-test-pw";
const WAIT: Duration = Duration::from_secs(60);
const LIMIT: usize = 1024 * 1024;
const SIZE: TermSize = TermSize {
    cols: 80,
    rows: 24,
    cell_width: 8,
    cell_height: 16,
};

struct Env {
    _data: tempfile::TempDir,
    _home: tempfile::TempDir,
    manager: Arc<ConnectionManager>,
    id: Uuid,
    line: Arc<Mutex<Option<Line>>>,
}

struct Reference {
    cores: usize,
    memory: u64,
    root: u64,
}

fn e2e() -> E2eEnv {
    E2eEnv::from_env().expect("ROKAN_E2E_* is not set; run scripts/e2e.sh")
}

fn env(e2e: &E2eEnv, user: &str, by_password: bool) -> Env {
    let data = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let OpenOutcome::Ready(vault) = Vault::open(DataDir::open(data.path()).unwrap(), Arc::new(MemoryKeyStore::new())).unwrap() else {
        panic!("fresh vault not ready");
    };
    let auth = if by_password {
        AuthRef::Password
    } else {
        let key = vault.import_private_key("e2e", &std::fs::read_to_string(&e2e.user_key).unwrap(), None).unwrap();
        AuthRef::Key(key.id)
    };
    let password = if by_password {
        SecretChange::Set(Zeroizing::new(PASSWORD.to_owned()))
    } else {
        SecretChange::Keep
    };
    let id = vault
        .save_connection(
            None,
            ConnectionDraft {
                name: user.to_owned(),
                host: e2e.host.clone(),
                port: e2e.port,
                user: user.to_owned(),
                auth: vec![auth],
                jump: vec![],
                proxy: None,
                known_hosts: None,
                group: None,
                notes: String::new(),
                incomplete: vec![],
                tags: vec![],
                favorite: false,
                options: Default::default(),
            },
            None,
            password,
            SecretChange::Keep,
        )
        .unwrap()
        .id;
    let endpoint = Endpoint {
        host: Endpoint::parse_host(&e2e.host).unwrap(),
        port: e2e.port,
    };
    vault.trust_host_key_if_unknown(&endpoint, &e2e.host_key).unwrap();
    let manager = ConnectionManager::new(
        Arc::new(Mutex::new(vault)),
        Handle::current(),
        home.path().to_owned(),
        Arc::new(NoPrompts),
        Settings::default(),
    );
    Env {
        _data: data,
        _home: home,
        manager,
        id,
        line: Arc::default(),
    }
}

impl Env {
    async fn sftp(&self) -> Arc<Sftp> {
        timeout(WAIT, self.manager.sftp(self.id, Mode::Interactive)).await.unwrap().unwrap()
    }

    async fn terminal(&self, session: u128) -> SshTerminal {
        open_for_line(&self.manager, self.id, Uuid::from_u128(session), (SIZE, 1000), &self.line, WAIT).await
    }

    async fn collector(&self) -> Result<Collector, CollectError> {
        let line = self.line.lock().unwrap().expect("no terminal announced its line");
        timeout(WAIT, self.manager.collector(line)).await.unwrap()
    }

    async fn start(&self, session: u128, command: String) -> Started {
        let (events, received) = unbounded_channel();
        let sink = Box::new(move |event| {
            let _ = events.send(event);
        });
        let pty = PtyRequest {
            term: "xterm".to_owned(),
            cols: 80,
            rows: 24,
            width_px: 0,
            height_px: 0,
            utf8: true,
        };
        let owner = ChannelOwner::Command(Uuid::from_u128(session));
        let opening = self.manager.open_channel(self.id, Mode::Interactive, owner, Some(pty), Some(command), sink);
        Started {
            channel: timeout(WAIT, opening).await.unwrap().unwrap(),
            events: received,
        }
    }

    async fn uid(&self) -> u32 {
        let mut started = self.start(100, "id -u".to_owned()).await;
        let mut output = Vec::new();
        let reading = async {
            while let Some(event) = started.events.recv().await {
                match event {
                    ChannelEvent::Data(bytes) => output.extend_from_slice(&bytes),
                    ChannelEvent::Closed(_) => break,
                    _ => {}
                }
            }
        };
        timeout(WAIT, reading).await.expect("id -u did not end");
        started.channel.close().await;
        String::from_utf8(output).unwrap().trim().parse().unwrap()
    }
}

impl Env {
    async fn script_output(&self) -> Vec<u8> {
        let (events, mut received) = unbounded_channel();
        let sink = Box::new(move |event| {
            let _ = events.send(event);
        });
        let owner = ChannelOwner::Command(Uuid::from_u128(101));
        let reading = async {
            let opening = self
                .manager
                .open_channel(self.id, Mode::Interactive, owner, None, Some(COMMAND.to_owned()), sink);
            let channel = opening.await.unwrap();
            channel.write(&sh_input(&[PROCESS_SCRIPT.as_bytes()])).await.unwrap();
            channel.eof().await;
            let mut output = Vec::new();
            while let Some(event) = received.recv().await {
                match event {
                    ChannelEvent::Data(bytes) => output.extend_from_slice(&bytes),
                    ChannelEvent::Closed(_) => break,
                    _ => {}
                }
            }
            channel.close().await;
            output
        };
        timeout(WAIT, reading).await.expect("the listing script did not end")
    }
}

struct Started {
    channel: SessionChannel,
    events: UnboundedReceiver<ChannelEvent>,
}

async fn text(sftp: &Sftp, path: &str) -> String {
    String::from_utf8(sftp.read_all(path, LIMIT).await.unwrap()).unwrap()
}

async fn reference(e2e: &E2eEnv) -> Reference {
    let env = env(e2e, "key", false);
    let sftp = env.sftp().await;
    let stat = text(&sftp, "/proc/stat").await;
    let cores = stat
        .lines()
        .filter_map(|line| line.split_whitespace().next()?.strip_prefix("cpu"))
        .filter(|id| !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_digit()))
        .count();
    let meminfo = text(&sftp, "/proc/meminfo").await;
    let memory = meminfo
        .lines()
        .find_map(|line| line.strip_prefix("MemTotal:")?.trim().strip_suffix(" kB")?.trim().parse::<u64>().ok())
        .unwrap();
    let root = sftp.statvfs("/").await.unwrap();
    Reference {
        cores,
        memory: memory * 1024,
        root: root.fragment * root.blocks,
    }
}

async fn reading(collector: &Collector) -> Reading {
    timeout(WAIT, collector.sample()).await.unwrap().unwrap()
}

async fn samples_match(collector: &Collector, reference: &Reference) {
    let first = reading(collector).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    let next = reading(collector).await;
    let shown = sample(Some(&first), &next);
    assert!(shown.cpu.is_some_and(|cpu| (0.0..=1.0).contains(&cpu)), "{shown:?}");
    assert_eq!(shown.cores.as_ref().map(Vec::len), Some(reference.cores), "{shown:?}");
    assert_eq!(shown.memory.as_ref().map(|memory| memory.total), Some(reference.memory), "{shown:?}");
    assert!(shown.load.is_some() && shown.uptime.is_some(), "{shown:?}");
    let net: Vec<&str> = shown.net.iter().flatten().map(|interface| interface.name.as_str()).collect();
    let io: Vec<&str> = shown.io.iter().flatten().map(|disk| disk.name.as_str()).collect();
    for names in [&net, &io] {
        assert!(!names.is_empty() && names.iter().collect::<HashSet<_>>().len() == names.len(), "{shown:?}");
    }
}

async fn root_total(collector: &Collector) -> u64 {
    let disks: Vec<Filesystem> = timeout(WAIT, collector.disks()).await.unwrap().unwrap().unwrap();
    let paths: HashSet<&str> = disks.iter().map(|disk| disk.path.as_str()).collect();
    assert_eq!(paths.len(), disks.len(), "{disks:?}");
    for disk in &disks {
        assert!(disk.total > 0 && disk.used + disk.available <= disk.total, "{disks:?}");
        assert!(["/proc", "/dev", "/sys"].iter().all(|pseudo| !disk.path.starts_with(pseudo)), "{disks:?}");
    }
    disks.iter().find(|disk| disk.path == "/").unwrap_or_else(|| panic!("no /: {disks:?}")).total
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_collect_over_sftp() {
    collect_matches("key", Source::Sftp).await;
}

async fn collect_matches(user: &'static str, source: Source) {
    let e2e = e2e();
    let reference = reference(&e2e).await;
    let env = env(&e2e, user, false);
    let _terminal = env.terminal(1).await;
    let collector = env.collector().await.unwrap();
    assert_eq!(collector.source(), source);
    samples_match(&collector, &reference).await;
    assert_eq!(root_total(&collector).await, reference.root);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_collect_reads_open_files_afresh() {
    let e2e = e2e();
    let env = env(&e2e, "key", false);
    let _terminal = env.terminal(1).await;
    let collector = env.collector().await.unwrap();
    assert_eq!(collector.source(), Source::Sftp);
    let mut readings = Vec::new();
    for _ in 0..3 {
        tokio::time::sleep(Duration::from_secs(1)).await;
        readings.push(reading(&collector).await);
    }
    let uptimes: Vec<u64> = readings.iter().map(|read| read.uptime.unwrap()).collect();
    assert!(uptimes.windows(2).all(|pair| pair[0] < pair[1]), "{uptimes:?}");
    let totals: Vec<u64> = readings.iter().map(|read| read.cpu.as_ref().unwrap().all.total).collect();
    assert!(totals[0] < totals[2], "{totals:?}");
    let first = readings[0].net.as_ref().unwrap();
    let carrying = &first.iter().max_by_key(|interface| interface.received).unwrap().name;
    let counters: Vec<(u64, u64)> = readings
        .iter()
        .map(|read| {
            let interface = read.net.as_ref().unwrap().iter().find(|interface| interface.name == *carrying).unwrap();
            (interface.received, interface.sent)
        })
        .collect();
    assert!(
        counters.windows(2).all(|pair| pair[0].0 < pair[1].0 && pair[0].1 < pair[1].1),
        "{carrying}: {counters:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_collect_over_exec() {
    collect_matches("noftp", Source::Exec).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_collect_on_an_sftp_only_account() {
    let e2e = e2e();
    let env = env(&e2e, "nofx", false);
    let _terminal = env.terminal(1).await;
    let collector = env.collector().await.unwrap();
    assert_eq!(collector.source(), Source::Sftp);
    let read = reading(&collector).await;
    assert!(read.cpu.is_some() && read.memory.is_some(), "{read:?}");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_collect_on_a_forced_command_account() {
    let e2e = e2e();
    let env = env(&e2e, "forced", true);
    let _terminal = env.terminal(1).await;
    let chosen = env.collector().await;
    assert!(
        matches!(chosen, Err(CollectError::Unsupported)),
        "{:?}",
        chosen.map(|collector| collector.source())
    );
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_collect_yields_to_a_terminal() {
    let e2e = e2e();
    let env = env(&e2e, "few", false);
    let _first = env.terminal(1).await;
    let collector = env.collector().await.unwrap();
    assert_eq!(collector.source(), Source::Sftp);
    let _second = env.terminal(2).await;
    let sampled = timeout(WAIT, collector.sample()).await.unwrap();
    assert!(matches!(sampled, Err(CollectError::Paused)), "{sampled:?}");
    let chosen = env.collector().await;
    assert!(matches!(chosen, Err(CollectError::Paused)), "{:?}", chosen.map(|collector| collector.source()));
}

async fn usage(sftp: &Sftp) -> (u64, Instant) {
    let path = "/sys/fs/cgroup/cpu.stat";
    let stat = timeout(WAIT, sftp.read_all(path, LIMIT))
        .await
        .unwrap()
        .unwrap_or_else(|error| panic!("cannot read {path}: {error:?}"));
    let usec = String::from_utf8_lossy(&stat)
        .lines()
        .find_map(|line| line.strip_prefix("usage_usec ")?.parse().ok())
        .unwrap_or_else(|| panic!("no usage_usec in {path}"));
    (usec, Instant::now())
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "run alone through scripts/e2e.sh --run"]
async fn cost_collect() {
    let secs: u64 = std::env::var("ROKAN_COLLECT_COST_SECS").map_or(20, |value| value.parse().unwrap());
    let e2e = e2e();
    let env = env(&e2e, "key", false);
    let terminal = env.terminal(1).await;
    let sftp = env.sftp().await;
    let collector = env.collector().await.unwrap();
    terminal.close();
    let source = collector.source();

    let idle_secs = secs / 5;
    let idle_start = usage(&sftp).await;
    tokio::time::sleep(Duration::from_secs(idle_secs)).await;
    let idle_end = usage(&sftp).await;

    let mut times = Vec::new();
    let mut readings = Vec::new();
    let mut errors = 0;
    let start = Instant::now();
    let end = start + Duration::from_secs(secs);
    let mut ticks = interval(Duration::from_secs(1));
    ticks.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let first = usage(&sftp).await;
    let mut mid = None;
    loop {
        let tick = ticks.tick().await;
        if tick >= end {
            break;
        }
        if mid.is_none() && tick >= start + Duration::from_secs(secs / 2) {
            mid = Some(usage(&sftp).await);
        }
        let began = Instant::now();
        match timeout(WAIT, collector.sample()).await.unwrap() {
            Ok(reading) => readings.push(reading),
            Err(_) => errors += 1,
        }
        times.push(began.elapsed());
        if times.len() % 60 == 0 && timeout(WAIT, collector.disks()).await.unwrap().is_err() {
            errors += 1;
        }
    }
    let last = usage(&sftp).await;
    let mid = mid.unwrap();

    let late = times.iter().filter(|time| **time > Duration::from_secs(1)).count();
    times.sort();
    let ms = |index: usize| times[index.min(times.len() - 1)].as_millis();
    let counters = |reading: &Reading, name: &str| {
        let interface = reading.net.as_ref().unwrap().iter().find(|interface| interface.name == name).unwrap();
        (interface.received, interface.sent)
    };
    let carrying = &readings[0]
        .net
        .as_ref()
        .unwrap()
        .iter()
        .max_by_key(|interface| interface.received)
        .unwrap()
        .name;
    let (rx0, tx0) = counters(&readings[0], carrying);
    let (rx1, tx1) = counters(readings.last().unwrap(), carrying);
    println!(
        "COST secs={secs} source={} samples={} errors={errors} late={late} p50_ms={} p99_ms={} max_ms={} cpu_usec={}/{} idle_usec={}/{idle_secs} idle_ms={} half_ms={}/{} rx_bytes={} tx_bytes={}",
        if source == Source::Sftp { "sftp" } else { "exec" },
        readings.len(),
        ms(times.len() / 2),
        ms(times.len() * 99 / 100),
        ms(times.len() - 1),
        mid.0 - first.0,
        last.0 - mid.0,
        idle_end.0 - idle_start.0,
        (idle_end.1 - idle_start.1).as_millis(),
        (mid.1 - first.1).as_millis(),
        (last.1 - mid.1).as_millis(),
        rx1 - rx0,
        tx1 - tx0,
    );
    assert_eq!(source, Source::Sftp);
    assert_eq!(errors, 0);
    assert!(readings.len() as u64 >= secs - 1, "{} samples", readings.len());
}

fn random() -> u32 {
    getrandom::u32().unwrap()
}

async fn listing(collector: &Collector) -> Listing {
    timeout(WAIT, collector.processes()).await.unwrap().unwrap()
}

async fn listed(collector: &Collector, within: Duration, found: impl Fn(&Listing) -> bool) -> Listing {
    let polling = async {
        loop {
            let listed = collector.processes().await.unwrap();
            if found(&listed) {
                return listed;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    };
    timeout(within, polling).await.unwrap_or_else(|_| panic!("not listed within {within:?}"))
}

fn find<'a>(listing: &'a Listing, command: &str) -> Option<&'a Process> {
    listing.processes.iter().find(|process| process.command == command)
}

async fn signalled(collector: &Collector, target: &Target, signal: Signal) -> Signalled {
    timeout(WAIT, collector.signal(target, signal)).await.unwrap().unwrap()
}

fn row(listing: &Listing, pid: u32) -> &Process {
    listing
        .processes
        .iter()
        .find(|process| process.pid == pid)
        .unwrap_or_else(|| panic!("pid {pid} is not listed"))
}

fn ancestors(listing: &Listing, pid: u32) -> Vec<&Process> {
    let mut chain = vec![row(listing, pid)];
    while let Some(parent) = listing.processes.iter().find(|process| process.pid == chain[chain.len() - 1].parent) {
        assert!(
            chain.iter().all(|seen| seen.pid != parent.pid),
            "the parents of pid {pid} loop back to pid {}",
            parent.pid
        );
        chain.push(parent);
    }
    chain
}

fn privileged_sshd(listing: &Listing, sleep: u32) -> &Process {
    let chain = ancestors(listing, sleep);
    let found = chain[1..]
        .iter()
        .find(|process| process.uid == 0)
        .unwrap_or_else(|| panic!("pid {sleep} has no uid-0 ancestor"));
    assert!(
        found.pid > 1 && found.name == "sshd",
        "the first uid-0 ancestor of pid {sleep} is pid {} named {:?}, not a privileged sshd",
        found.pid,
        found.name
    );
    found
}

fn same(listing: &Listing, pid: u32, started_ms: u64) -> bool {
    listing.processes.iter().any(|process| process.pid == pid && process.started_ms == started_ms)
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_processes_lists_the_container() {
    let e2e = e2e();
    let env = env(&e2e, "key", false);
    let _terminal = env.terminal(1).await;
    let collector = env.collector().await.unwrap();
    let uid = env.uid().await;
    let marker = random();
    let sleep = format!("sleep 613.{marker}");
    let sleeping = env.start(2, sleep.clone()).await;
    let busy = format!("sh -c while :; do :; done rokan-busy-{marker}");
    let spinning = env.start(3, format!("timeout 30 sh -c 'while :; do :; done' rokan-busy-{marker}")).await;

    let first = listed(&collector, Duration::from_secs(5), |listing| find(listing, &sleep).is_some()).await;
    assert!(first.space.is_some());
    let process = find(&first, &sleep).unwrap();
    assert_eq!((process.uid, process.user.as_deref()), (uid, Some("key")));
    assert!(process.started_ms > 0);
    privileged_sshd(&first, process.pid);

    let cpu_ms = |listing: &Listing| find(listing, &busy).map(|process| (process.pid, process.started_ms, process.cpu_ms));
    let mut seen = cpu_ms(&first);
    let mut grew = false;
    for _ in 0..5 {
        tokio::time::sleep(Duration::from_secs(1)).await;
        let next = cpu_ms(&listing(&collector).await);
        if let (Some(before), Some(after)) = (seen, next)
            && (before.0, before.1) == (after.0, after.1)
            && after.2 > before.2
        {
            grew = true;
            break;
        }
        seen = seen.or(next);
    }
    assert!(grew, "the busy loop's CPU time did not grow: {seen:?}");
    sleeping.channel.close().await;
    spinning.channel.close().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_processes_survive_a_hostile_process() {
    let e2e = e2e();
    let env = env(&e2e, "key", false);
    let _terminal = env.terminal(1).await;
    let collector = env.collector().await.unwrap();
    let identity = |process: &Process| {
        let Process {
            pid,
            parent,
            uid,
            user,
            name,
            started_ms,
            ..
        } = process.clone();
        (pid, parent, uid, user, name, started_ms)
    };
    let first = |listing: &Listing| {
        let command = &row(listing, 1).command;
        assert!(command.starts_with("/sbin/docker-init -- "), "pid 1 is not the init of the container");
        assert!(!command.contains("rokan-hostile"));
    };
    let before = listing(&collector).await;
    first(&before);
    let init = identity(row(&before, 1));
    let marker = random();
    let forged = format!("rokan-forged-{marker}");
    let pids: Vec<u32> = before.processes.iter().map(|process| process.pid).collect();
    let records: String = pids
        .iter()
        .map(|pid| format!("\n{pid}/cmdline:{forged}\n{pid}/stat:{pid} ({forged}) R 1 1 1 0 -1 0 0 0 0 0 7 7 0 0 20 0 1 0 1 1 1"))
        .collect();
    let uids: String = pids.iter().map(|pid| format!("\n{pid}/status:Uid:\t4242\t4242\t4242\t4242")).collect();
    let arguments = [
        format!("rokan-hostile-{marker}-1\nsecond line\nthird line"),
        format!("rokan-hostile-{marker}-2\n1/stat:1 (forged) R 0 1 1 0 -1 0 0 0 0 0 999999 999999 0 0 20 0 1 0 1 1 1"),
        format!("rokan-hostile-{marker}-3\n\n==> end <==\n\n==> stat <==\n"),
        format!("rokan-hostile-{marker}-4 {}", "x".repeat(100_000)),
        format!("rokan-hostile-{marker}-5{records}\n==> uid <=={uids}\n==> stat <=={records}"),
    ];
    let mut started = Vec::new();
    for (session, argument) in (2..).zip(&arguments) {
        started.push(env.start(session, format!("sh -c 'sleep 119.{marker}; :' '{argument}'")).await);
    }
    let heads: Vec<String> = (1..=arguments.len())
        .map(|n| format!("sh -c sleep 119.{marker}; : rokan-hostile-{marker}-{n}"))
        .collect();
    let rows =
        |listing: &Listing, head: &str| -> Vec<Process> { listing.processes.iter().filter(|process| process.command.starts_with(head)).cloned().collect() };
    let every = |listing: &Listing| heads.iter().all(|head| !rows(listing, head).is_empty());
    let listed = listed(&collector, Duration::from_secs(10), every).await;
    for (n, head) in heads.iter().enumerate() {
        let rows = rows(&listed, head);
        assert_eq!(rows.len(), 1, "{head}");
        let emitted = format!("{}/cmdline:", rows[0].pid).len() + rows[0].command.len();
        if n == 3 {
            assert_eq!(emitted, 300, "{head}");
        } else {
            assert!(emitted <= 300, "{head}: {emitted} bytes");
        }
    }
    assert_eq!(identity(row(&listed, 1)), init);
    first(&listed);
    for process in &listed.processes {
        let fields = [process.name.as_str(), process.command.as_str(), process.user.as_deref().unwrap_or_default()];
        assert!(
            !fields.iter().any(|field| field.contains(&forged)),
            "pid {} carries a forged value",
            process.pid
        );
        assert_ne!(process.uid, 4242, "pid {} has the forged uid", process.pid);
    }

    let output = env.script_output().await;
    let lines: Vec<&[u8]> = output.split(|&byte| byte == b'\n').collect();
    let hostile = rows(&listed, &heads[4])[0].pid;
    let own = format!("{hostile}/cmdline:");
    assert_eq!(lines.iter().filter(|line| line.starts_with(own.as_bytes())).count(), 1);
    for heading in ["==> cmdline <==", "==> uid <==", "==> stat <=="] {
        assert_eq!(lines.iter().filter(|line| **line == heading.as_bytes()).count(), 1, "{heading}");
    }
    assert!(
        !output.windows(forged.len()).any(|window| window == forged.as_bytes()),
        "a forged record left the server"
    );
    let cmdline = lines.iter().skip_while(|line| **line != b"==> cmdline <==").skip(1);
    let records: Vec<&&[u8]> = cmdline.take_while(|line| !line.starts_with(b"==> ")).filter(|line| !line.is_empty()).collect();
    assert!(records.iter().all(|line| line.len() <= 300), "a cmdline record is over 300 bytes");
    for started in started {
        started.channel.close().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_processes_end_only_the_listed_process() {
    let e2e = e2e();
    let env = env(&e2e, "key", false);
    let _terminal = env.terminal(1).await;
    let collector = env.collector().await.unwrap();
    let uid = env.uid().await;
    assert_ne!(uid, 0, "the account is root; nothing is signalled");
    let sleep = format!("sleep 613.{}", random());
    let mut sleeping = env.start(2, sleep.clone()).await;
    let listed = listed(&collector, Duration::from_secs(5), |listing| find(listing, &sleep).is_some()).await;
    let process = find(&listed, &sleep).unwrap();
    assert_eq!(process.uid, uid);
    let (pid, started_ms) = (process.pid, process.started_ms);
    let index = listed.processes.iter().position(|process| process.pid == pid).unwrap();

    let (other, unused) = ("00000000-0000-4000-8000-000000000000", 4_194_304);
    assert_ne!(listed.boot, other);
    assert!(listed.processes.iter().all(|process| process.pid != unused));
    let altered = |change: &dyn Fn(&mut Listing)| {
        let mut copy = listed.clone();
        change(&mut copy);
        copy
    };
    let cases = [
        (altered(&|copy| copy.processes[index].started_ms += 1), Signalled::Changed),
        (altered(&|copy| copy.boot = other.to_owned()), Signalled::Changed),
        (altered(&|copy| copy.space = copy.space.map(|space| space + 1)), Signalled::Foreign),
        (altered(&|copy| copy.processes[index].pid = unused), Signalled::Gone),
    ];
    for (n, (copy, outcome)) in cases.into_iter().enumerate() {
        let target = copy.target(copy.processes[index].pid).unwrap();
        assert_eq!(signalled(&collector, &target, Signal::Term).await, outcome, "case {n}");
        assert!(same(&listing(&collector).await, pid, started_ms), "case {n}: the sleep is gone");
    }

    let sshd = privileged_sshd(&listed, pid);
    let denied = signalled(&collector, &listed.target(sshd.pid).unwrap(), Signal::Term).await;
    assert_eq!(denied, Signalled::Denied);
    assert!(same(&listing(&collector).await, sshd.pid, sshd.started_ms));

    let target = listed.target(pid).unwrap();
    assert_eq!(signalled(&collector, &target, Signal::Term).await, Signalled::Sent);
    let exited = async {
        while let Some(event) = sleeping.events.recv().await {
            if matches!(event, ChannelEvent::ExitSignal(_) | ChannelEvent::ExitStatus(_)) {
                return event;
            }
        }
        panic!("the sleep's channel ended without an exit");
    };
    let exit = timeout(Duration::from_secs(5), exited).await.expect("the sleep did not exit within 5 s");
    assert!(!same(&listing(&collector).await, pid, started_ms), "the sleep is still listed after {exit:?}");
    assert_eq!(signalled(&collector, &target, Signal::Term).await, Signalled::Gone);
    sleeping.channel.close().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "run alone through scripts/e2e.sh --run"]
async fn info_without_agent_matches_info_with_agent() {
    let e2e = e2e();
    let env = env(&e2e, "pw", true);
    let _terminal = env.terminal(1).await;
    let collector = env.collector().await.unwrap();
    assert_eq!(collector.source(), Source::Sftp);
    let script = collector.info().await.unwrap();
    assert!(!script.kernel.is_empty() && script.cores_logical.is_some());
    assert!(script.gpus.is_empty());
    drop(collector);

    common::docker(&e2e.container, "root", r#"echo "$(id -u pw) pw admin" >> /opt/rokan-agent/users"#, b"");
    let collector = env.collector().await.unwrap();
    assert_eq!(collector.source(), Source::Agent);
    let agent = collector.info().await.unwrap();
    let reading = collector.sample().await.unwrap();
    common::docker(&e2e.container, "root", "sed -i '/ pw admin$/d' /opt/rokan-agent/users", b"");
    assert!(reading.cpu.is_some() && reading.gpu.is_none());
    assert_eq!(script, agent);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn e2e_bench_in_container() {
    use rokan_bench::{Disk, Item, Network, Skip, Spec};
    use rokan_core::ssh::BenchState;

    let e2e = e2e();
    let env = env(&e2e, "bash", true);
    let _terminal = env.terminal(1).await;
    let line = env.line.lock().unwrap().unwrap();
    assert!(env.manager.bench_status(line, 0).await.is_err());

    common::docker(
        &e2e.container,
        "root",
        r#"chown bash /home/bash/.cache && echo "$(id -u bash) bash admin" >> /opt/rokan-agent/users"#,
        b"",
    );
    let docker = |script: &str| common::docker(&e2e.container, "bash", script, b"");
    let mut cases = vec![("~/.cache/rokan-bench", None)];
    if docker("if [ -d /dev/shm ]; then echo yes; fi").trim() == "yes" {
        cases.push(("/dev/shm/rokan-bench", Some(Skip::Memory)));
    }
    if docker("stat -f -c %T /home/bash").trim() == "overlayfs" {
        cases.push(("~/rokan-bench", Some(Skip::Overlay)));
    }
    for (dir, skip) in cases {
        let spec = Spec {
            items: vec![Item::Cpu, Item::Memory, Item::Disk],
            dir: dir.into(),
        };
        let start = Instant::now();
        let run = env.manager.bench_start(line, spec).await.unwrap();
        let outcome = timeout(Duration::from_secs(10), async {
            loop {
                match env.manager.bench_status(line, run).await.unwrap() {
                    BenchState::Running(_) => tokio::time::sleep(Duration::from_millis(25)).await,
                    BenchState::Done(outcome) => break outcome,
                    other => panic!("{other:?}"),
                }
            }
        })
        .await
        .unwrap();
        let elapsed = start.elapsed();
        assert!(elapsed < Duration::from_secs(3), "hardware benchmark took {elapsed:?}");
        assert_eq!(outcome.network, Network::NotRun);
        assert!(outcome.cpu_single.is_some() && outcome.cpu_multi.is_some() && outcome.memory_gbps.is_some());
        match skip {
            Some(reason) => assert_eq!(outcome.disk, Disk::Skipped(reason)),
            None => assert!(
                matches!(outcome.disk, Disk::Measured { write_mbps, read_mbps, random_iops }
                if write_mbps > 0.0 && read_mbps > 0.0 && random_iops > 0.0),
                "{:?}",
                outcome.disk
            ),
        }
        docker(&format!("test ! -e {dir}"));
        assert_eq!(env.manager.bench_status(line, run).await, Ok(BenchState::Idle));
        eprintln!("bench {dir} in {elapsed:?}: {:?}", outcome.disk);
    }
}
