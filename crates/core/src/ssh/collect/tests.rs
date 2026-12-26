//! Safety rule: a test that sends a process script (`PROCESS_SCRIPT`, or a kill script) uses a
//! server built by `answering` (exec only) or `sftp_answering` (SFTP and exec), whose exec
//! requests are answered from a queue and whose `exec_home` is unset, so nothing it sends can
//! run on this machine even if the answering exec stopped taking precedence.
//! A dropped SFTP session sends EOF first; a server that ends its side at that EOF closes first,
//! and the client's CLOSE is then only the answer, which the test server does not log as a client
//! close: a test waiting for a session to end counts the transport's channels instead.

use std::fs::OpenOptions;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::pin::pin;
use std::task::{Context, Poll, Wake, Waker};
use std::thread::Thread;

use std::sync::atomic::{AtomicBool, Ordering};

use rokan_collect::{
    Filesystem, Head, PROTOCOL, Point, REPLY_LIMIT, Raw, Reading, Status, Summary, encode_filesystems, encode_history, encode_status, reading,
};
use rokan_ssh::Endpoint;
use rokan_ssh::sftp::SftpError;
use rokan_ssh_testkit::{ExecAnswers, ServerConfig, SftpConfig, TestServer};
use tokio::time::timeout;
use uuid::Uuid;

use super::*;
use crate::connections::ConnectionError;
use crate::ssh::forward::tests::until;
use crate::ssh::manager_tests::{line, pooled};
use crate::ssh::sftp::tests::{served, served_with};
use crate::ssh::terminal::tests::terminal;
use crate::ssh::{CommandLimit, Mode, Route, SessionEvent, SshTerminal};
use crate::testing::{Fixture, draft_of, fast, fixture, server_key, windows};

const WAIT: Duration = Duration::from_secs(10);

const TEXTS: [(&str, &str); 6] = [
    ("stat", include_str!("../../../../collect/tests/data/container/stat")),
    ("meminfo", include_str!("../../../../collect/tests/data/container/meminfo")),
    ("loadavg", include_str!("../../../../collect/tests/data/container/loadavg")),
    ("uptime", include_str!("../../../../collect/tests/data/container/uptime")),
    ("net/dev", include_str!("../../../../collect/tests/data/container/net_dev")),
    ("diskstats", include_str!("../../../../collect/tests/data/container/diskstats")),
];

fn tree(dir: &Path, mounts: &str) -> String {
    let proc = dir.join("proc");
    std::fs::create_dir_all(proc.join("net")).unwrap();
    for (name, text) in TEXTS {
        std::fs::write(proc.join(name), text).unwrap();
    }
    std::fs::write(proc.join("mounts"), mounts).unwrap();
    proc.to_str().unwrap().to_owned()
}

fn expected() -> Reading {
    let [stat, meminfo, loadavg, uptime, net_dev, diskstats] = TEXTS.map(|(_, text)| Some(text));
    reading(&Raw {
        stat,
        meminfo,
        loadavg,
        uptime,
        net_dev,
        diskstats,
    })
}

async fn server(config: ServerConfig) -> Fixture {
    let env = fixture(config, false, fast()).await;
    env.manager
        .vault
        .lock()
        .unwrap()
        .set_connection_password(env.id, env.server.exec_password())
        .unwrap();
    env
}

async fn exec_only(config: ServerConfig, mounts: &str) -> (Fixture, tempfile::TempDir, String) {
    let root = tempfile::tempdir().unwrap();
    let env = server(ServerConfig {
        exec_home: Some(root.path().to_owned()),
        ..config
    })
    .await;
    let proc = tree(root.path(), mounts);
    (env, root, proc)
}

fn mounted(env: &Fixture, root: &Path, path: &str) -> String {
    let proc = tree(root, &format!("/dev/sda1 {path}/a ext4 rw 0 0\n"));
    env.server.sftp().space(&format!("{path}/a"), 4096, 100, 40, 30, 7);
    proc
}

fn statvfs(root: PathBuf) -> SftpConfig {
    SftpConfig {
        statvfs: Some("2".to_owned()),
        ..SftpConfig::new(root)
    }
}

fn two() -> ServerConfig {
    ServerConfig {
        max_sessions: Some(2),
        ..ServerConfig::default()
    }
}

async fn bounded<T>(call: impl Future<Output = T>) -> T {
    timeout(WAIT, call).await.expect("the call never returned")
}

async fn open(env: &Fixture, n: u128) -> Result<(SshTerminal, Line), ManagerError> {
    let (terminal, outbound) = terminal();
    let (bound, announced) = std::sync::mpsc::channel();
    let events = Box::new(move |event| {
        if let SessionEvent::Bound(line) = event {
            let _ = bound.send(line);
        }
    });
    let opened = bounded(env.manager.open_terminal(env.id, Uuid::from_u128(n), terminal, outbound, events)).await?;
    Ok((opened, announced.try_recv().unwrap()))
}

fn endpoint(env: &Fixture) -> Endpoint {
    Endpoint {
        host: "127.0.0.1".to_owned(),
        port: env.server.port(),
    }
}

fn distrust(env: &Fixture) {
    env.manager.vault.lock().unwrap().remove_host_key(&endpoint(env), &server_key()).unwrap();
}

fn trust(env: &Fixture) {
    assert!(
        env.manager
            .vault
            .lock()
            .unwrap()
            .trust_host_key_if_unknown(&endpoint(env), &server_key())
            .unwrap()
    );
}

fn edit(env: &Fixture, change: impl FnOnce(&mut crate::connections::ConnectionDraft)) {
    let vault = env.manager.vault.lock().unwrap();
    let mut draft = draft_of(&vault.get_connection(env.id).unwrap().unwrap());
    change(&mut draft);
    vault.update_connection(env.id, draft).unwrap();
}

async fn paused(env: &Fixture, line: Line, proc: &str) {
    let collected = bounded(env.manager.collector_in(line, proc)).await;
    assert!(matches!(collected, Err(CollectError::Paused)), "{:?}", collected.err());
}

async fn released(env: &Fixture, line: Line) {
    let entry = bounded(env.manager.held(line)).await.unwrap();
    let gone = || entry.sftp.try_lock().is_ok_and(|sftp| sftp.strong_count() == 0);
    until(gone, "the collection's SFTP session was not dropped").await;
}

async fn collected(env: &Fixture, line: Line, proc: &str) -> Collector {
    let deadline = Instant::now() + PAUSE * 3;
    loop {
        match bounded(env.manager.collector_in(line, proc)).await {
            Ok(collector) => return collector,
            Err(CollectError::Paused) => assert!(Instant::now() < deadline, "the collection stayed paused"),
            Err(error) => panic!("{error:?}"),
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

struct Fifo(PathBuf);

impl Fifo {
    fn replace(path: PathBuf) -> Fifo {
        std::fs::remove_file(&path).unwrap();
        let made = std::process::Command::new("/usr/bin/mkfifo").env_clear().arg(&path).status().unwrap();
        assert!(made.success());
        Fifo(path)
    }
}

impl Drop for Fifo {
    fn drop(&mut self) {
        let _ = OpenOptions::new().write(true).custom_flags(libc::O_NONBLOCK).open(&self.0);
    }
}

struct Unpark(Thread);

impl Wake for Unpark {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
}

fn block_on<F: Future>(future: F) -> F::Output {
    let waker = Waker::from(Arc::new(Unpark(std::thread::current())));
    let mut context = Context::from_waker(&waker);
    let mut future = pin!(future);
    loop {
        if let Poll::Ready(output) = future.as_mut().poll(&mut context) {
            return output;
        }
        std::thread::park();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn collector_never_dials_and_prefers_an_open_sftp_session() {
    let (env, root, _) = served(SftpConfig::new).await;
    let proc = tree(root.path(), "");
    let collected = env.manager.collector_in(Line(7), &proc).await;
    assert!(
        matches!(collected, Err(CollectError::Manager(ManagerError::Channel(ChannelError::TransportLost)))),
        "{:?}",
        collected.err()
    );
    assert_eq!(env.server.accepted_connections(), 0);

    let _browsing = env.manager.sftp(env.id, Mode::Interactive).await.unwrap();
    let collector = env.manager.collector_in(line(&env.manager), &proc).await.unwrap();
    assert_eq!(collector.source(), Source::Sftp);
    assert_eq!(collector.sample().await.unwrap(), expected());
    assert_eq!(env.server.subsystems(), ["sftp"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_collector_works_from_a_foreign_executor() {
    let (env, root, path) = served(statvfs).await;
    let proc = mounted(&env, root.path(), &path);
    let (_terminal, line) = open(&env, 1).await.unwrap();
    let manager = env.manager.clone();
    let foreign = std::thread::spawn(move || {
        block_on(async {
            let collector = manager.collector_in(line, &proc).await.unwrap();
            (collector.source(), collector.sample().await.unwrap(), collector.disks().await.unwrap())
        })
    });
    let (source, sampled, disks) = tokio::task::spawn_blocking(move || foreign.join().unwrap()).await.unwrap();
    assert_eq!(source, Source::Sftp);
    assert_eq!(sampled, expected());
    assert_eq!(disks.map(|disks| disks.len()), Some(1));
}

#[tokio::test(flavor = "multi_thread")]
async fn missing_or_non_utf8_items_leave_other_readings_intact() {
    for item in ["net/dev", "loadavg"] {
        let (env, root, _) = served(SftpConfig::new).await;
        let proc = tree(root.path(), "");
        let mut want = expected();
        let path = Path::new(&proc).join(item);
        if item == "net/dev" {
            std::fs::remove_file(path).unwrap();
            want.net = None;
        } else {
            std::fs::write(path, [0xFF, 0xFE]).unwrap();
            want.load = None;
        }
        let (_terminal, line) = open(&env, 1).await.unwrap();
        let collector = env.manager.collector_in(line, &proc).await.unwrap();
        assert_eq!(collector.sample().await.unwrap(), want, "{item}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn disks_come_from_statvfs() {
    let (env, root, path) = served(statvfs).await;
    let mounts = format!("/dev/sda1 {path}/a ext4 rw 0 0\n/dev/sda2 {path}/a/b ext4 rw 0 0\n/dev/sdb1 {path}/c xfs rw 0 0\n");
    let proc = tree(root.path(), &mounts);
    env.server.sftp().space(&format!("{path}/a/b"), 512, 9, 1, 1, 7);
    env.server.sftp().space(&format!("{path}/a"), 4096, 100, 40, 30, 7);
    let (_terminal, line) = open(&env, 1).await.unwrap();
    let collector = env.manager.collector_in(line, &proc).await.unwrap();
    let disks = collector.disks().await.unwrap();
    let only = Filesystem {
        display_name: None,
        path: format!("{path}/a"),
        total: 4096 * 100,
        used: 4096 * 60,
        available: 4096 * 30,
    };
    assert_eq!(disks, Some(vec![only]));

    let (env, root, path) = served(SftpConfig::new).await;
    let proc = tree(root.path(), &format!("/dev/sda1 {path}/a ext4 rw 0 0\n"));
    let (_terminal, line) = open(&env, 1).await.unwrap();
    let collector = env.manager.collector_in(line, &proc).await.unwrap();
    assert_eq!(collector.disks().await.unwrap(), None);
    assert_eq!(collector.sample().await.unwrap(), expected());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stalled_capacity_query_leaves_the_shared_session_alone() {
    let (env, root, path) = served(statvfs).await;
    let proc = mounted(&env, root.path(), &path);
    let browsing = env.manager.sftp(env.id, Mode::Interactive).await.unwrap();
    let collector = bounded(env.manager.collector_in(line(&env.manager), &proc)).await.unwrap();
    assert_eq!(collector.source(), Source::Sftp);
    env.server.sftp().stall("statvfs", 1);
    let subsystems = env.server.subsystems().len();
    let disks = timeout(DEADLINE * 4, collector.disks())
        .await
        .expect("the capacity query outlived its deadline");
    assert!(matches!(disks, Err(CollectError::Sftp(SftpError::Timeout))), "{disks:?}");
    assert_eq!(env.server.subsystems().len(), subsystems + 1);
    assert!(!browsing.is_closed());
    assert_eq!(bounded(browsing.read_all(&format!("{path}/a"), LIMIT)).await.unwrap(), b"rokan");
    let opens = env.server.session_opens();
    assert_eq!(bounded(collector.disks()).await.unwrap(), None);
    assert_eq!(env.server.session_opens(), opens);
}

#[tokio::test(flavor = "multi_thread")]
async fn capacity_on_a_full_server_uses_the_shared_session() {
    let (env, root, path) = served_with(two(), false, fast(), statvfs).await;
    let proc = mounted(&env, root.path(), &path);
    let (_terminal, line) = open(&env, 1).await.unwrap();
    let collector = bounded(env.manager.collector_in(line, &proc)).await.unwrap();
    assert_eq!(collector.source(), Source::Sftp);
    let opens = env.server.session_opens();
    let disks = bounded(collector.disks()).await.unwrap();
    assert_eq!(disks.map(|disks| disks.len()), Some(1));
    assert_eq!(env.server.session_opens(), opens + 1);
    assert_eq!(env.server.subsystems(), ["sftp"]);
    assert_eq!(bounded(collector.sample()).await.unwrap(), expected());
}

#[test]
fn exec_capacity_takes_the_first_mount_points() {
    let (table, rows): (String, String) = (0..=MOUNTS)
        .map(|n| (format!("/dev/sd{n} /m{n} ext4 rw 0 0\n"), format!("/dev/sd{n} 100 40 60 40% /m{n}\n")))
        .unzip();
    let output = format!("\n==> mounts <==\n{table}\n==> df <==\n{rows}\n==> end <==\n");
    assert_eq!(capacity(&output).map(|disks| disks.len()), Some(MOUNTS));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_without_sftp_uses_exec() {
    let (env, _root, proc) = exec_only(ServerConfig::default(), "/dev/vda1 / ext4 rw,relatime 0 0\n").await;
    let (_terminal, line) = open(&env, 1).await.unwrap();
    let collector = env.manager.collector_in(line, &proc).await.unwrap();
    assert_eq!(collector.source(), Source::Exec);
    assert_eq!(collector.sample().await.unwrap(), expected());
    let disks = collector.disks().await.unwrap().unwrap();
    assert_eq!(disks.len(), 1, "{disks:?}");
    assert_eq!(disks[0].path, "/");
    assert!(disks[0].total > 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn sftp_that_cannot_read_proc_falls_back_to_exec() {
    let (env, _root, _) = served(SftpConfig::new).await;
    let outside = tempfile::tempdir().unwrap();
    let proc = tree(outside.path(), "");
    let (_terminal, line) = open(&env, 1).await.unwrap();
    let collector = env.manager.collector_in(line, &proc).await.unwrap();
    assert_eq!(collector.source(), Source::Exec);
    released(&env, line).await;
    assert_eq!(env.server.subsystems(), ["sftp"]);
    assert_eq!(collector.sample().await.unwrap(), expected());
}

#[tokio::test(flavor = "multi_thread")]
async fn no_usable_source_is_unsupported() {
    for reject_exec in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let proc = root.path().join("proc");
        std::fs::create_dir(&proc).unwrap();
        let env = server(ServerConfig {
            sftp: Some(SftpConfig::new(root.path().to_owned())),
            streamlocal_root: Some(root.path().to_owned()),
            reject_exec,
            ..ServerConfig::default()
        })
        .await;
        let (_terminal, line) = open(&env, 1).await.unwrap();
        let collected = env.manager.collector_in(line, proc.to_str().unwrap()).await;
        assert!(matches!(collected, Err(CollectError::Unsupported)), "{reject_exec}: {:?}", collected.err());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_channel_is_paused_not_unsupported() {
    let config = ServerConfig {
        max_sessions: Some(1),
        ..ServerConfig::default()
    };
    let (env, root, _) = served_with(config, false, fast(), SftpConfig::new).await;
    let proc = tree(root.path(), "");
    let (_terminal, line) = open(&env, 1).await.unwrap();
    let collected = env.manager.collector_in(line, &proc).await;
    assert!(matches!(collected, Err(CollectError::Paused)), "{:?}", collected.err());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_single_sample_pauses_nobody_else() {
    for sessions in [1, 2] {
        let config = ServerConfig {
            max_sessions: Some(sessions),
            ..ServerConfig::default()
        };
        let (env, _root, proc, _) = sftp_answering(config).await;
        let (terminal, line) = open(&env, 1).await.unwrap();
        let opens = env.server.session_opens();
        if sessions == 1 {
            let route = Route(env.manager.route(env.id).await.unwrap().key);
            let sampled = bounded(env.manager.sample_once(env.id, &route)).await;
            assert!(matches!(sampled, Err(CollectError::Paused)));
        } else {
            let single = bounded(env.manager.chosen(line, &proc, true)).await.unwrap();
            assert_eq!(bounded(single.sample()).await.unwrap(), expected());
        }
        assert_eq!(env.server.session_opens(), opens + sessions, "a channel for files, and one for the cards");
        let entry = bounded(env.manager.held(line)).await.unwrap();
        let state = entry.collect.lock().unwrap();
        assert_eq!((state.until, state.gpu_after), (None, None), "{sessions}");
        drop(state);
        terminal.close();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_dead_session_fails_the_sample() {
    let (env, root, _) = served(SftpConfig::new).await;
    let proc = tree(root.path(), "");
    let (_terminal, line) = open(&env, 1).await.unwrap();
    let collector = env.manager.collector_in(line, &proc).await.unwrap();
    env.server.sftp().hang_up("read", 1, false);
    let sampled = collector.sample().await;
    assert!(matches!(sampled, Err(CollectError::Sftp(SftpError::Closed))), "{sampled:?}");
    let again = env.manager.collector_in(line, &proc).await.unwrap();
    assert_eq!(again.source(), Source::Sftp);
    assert_eq!(again.sample().await.unwrap(), expected());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stalled_exec_sample_ends_at_its_deadline() {
    let (env, _root, proc) = exec_only(ServerConfig::default(), "").await;
    let (_terminal, line) = open(&env, 1).await.unwrap();
    let collector = env.manager.collector_in(line, &proc).await.unwrap();
    assert_eq!(collector.source(), Source::Exec);
    let _fifo = Fifo::replace(Path::new(&proc).join("stat"));
    let sampled = timeout(WAIT, collector.sample()).await.expect("the sample outlived its deadline");
    assert!(
        matches!(sampled, Err(CollectError::Manager(ManagerError::CommandLimit(CommandLimit::Deadline)))),
        "{sampled:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn disks_that_timed_out_are_not_asked_again() {
    let (env, _root, proc) = exec_only(ServerConfig::default(), "").await;
    let (_terminal, line) = open(&env, 1).await.unwrap();
    let collector = env.manager.collector_in(line, &proc).await.unwrap();
    assert_eq!(collector.source(), Source::Exec);
    let _fifo = Fifo::replace(Path::new(&proc).join("mounts"));
    let opens = env.server.session_opens();
    let disks = timeout(WAIT, collector.disks()).await.expect("the disks outlived their deadline");
    assert_eq!(disks.unwrap(), None);
    assert_eq!(env.server.session_opens(), opens + 1);
    let disks = timeout(WAIT, collector.disks()).await.expect("the disks were asked again");
    assert_eq!(disks.unwrap(), None);
    assert_eq!(env.server.session_opens(), opens + 1);
    assert_eq!(collector.sample().await.unwrap(), expected());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_locked_vault_keeps_an_sftp_collector_reading() {
    let (env, root, path) = served(statvfs).await;
    let proc = mounted(&env, root.path(), &path);
    let (_terminal, line) = open(&env, 1).await.unwrap();
    let sftp = env.manager.collector_in(line, &proc).await.unwrap();
    assert_eq!(sftp.source(), Source::Sftp);
    let (exec_env, _exec_root, exec_proc) = exec_only(ServerConfig::default(), "").await;
    let (_exec_terminal, exec_line) = open(&exec_env, 1).await.unwrap();
    let exec = exec_env.manager.collector_in(exec_line, &exec_proc).await.unwrap();
    assert_eq!(exec.source(), Source::Exec);

    env.manager.set_locked(true);
    exec_env.manager.set_locked(true);
    assert_eq!(sftp.sample().await.unwrap(), expected());
    let opens = env.server.session_opens();
    assert_eq!(sftp.disks().await.unwrap().map(|disks| disks.len()), Some(1));
    assert_eq!(env.server.session_opens(), opens);
    let opens = exec_env.server.session_opens();
    let sampled = exec.sample().await;
    assert!(matches!(sampled, Err(CollectError::Manager(ManagerError::Locked))), "{sampled:?}");
    let disks = exec.disks().await;
    assert!(matches!(disks, Err(CollectError::Manager(ManagerError::Locked))), "{disks:?}");
    assert_eq!(exec_env.server.session_opens(), opens);
    let collected = env.manager.collector_in(line, &proc).await;
    assert!(matches!(collected, Err(CollectError::Manager(ManagerError::Locked))), "{:?}", collected.err());

    exec_env.manager.set_locked(false);
    assert_eq!(exec.sample().await.unwrap(), expected());
}

async fn yielded() -> (Fixture, tempfile::TempDir, String, [SshTerminal; 2], Line, Collector) {
    let (env, root, _) = served_with(two(), false, fast(), SftpConfig::new).await;
    let proc = tree(root.path(), "");
    let (first, line) = open(&env, 1).await.unwrap();
    let collector = bounded(env.manager.collector_in(line, &proc)).await.unwrap();
    assert_eq!(collector.source(), Source::Sftp);
    let (second, _) = open(&env, 2).await.unwrap();
    let sampled = bounded(collector.sample()).await;
    assert!(matches!(sampled, Err(CollectError::Paused)), "{sampled:?}");
    released(&env, line).await;
    (env, root, proc, [first, second], line, collector)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_paused_collector_opens_nothing() {
    let (env, _root, proc, [first, _second], line, _collector) = yielded().await;
    let opens = env.server.session_opens();
    paused(&env, line, &proc).await;
    assert_eq!(env.server.session_opens(), opens);

    let deadline = Instant::now() + PAUSE * 3;
    while env.server.session_opens() == opens {
        assert!(Instant::now() < deadline, "the pause never ended");
        tokio::time::sleep(Duration::from_millis(5)).await;
        paused(&env, line, &proc).await;
    }
    assert_eq!(env.server.session_opens(), opens + 1);
    paused(&env, line, &proc).await;
    assert_eq!(env.server.session_opens(), opens + 1);

    first.close();
    let collector = collected(&env, line, &proc).await;
    assert_eq!(bounded(collector.sample()).await.unwrap(), expected());
}

#[tokio::test(flavor = "multi_thread")]
async fn yielding_leaves_a_browsed_session_open() {
    let (env, root, path) = served_with(two(), false, fast(), SftpConfig::new).await;
    let proc = tree(root.path(), "");
    let (_first, line) = open(&env, 1).await.unwrap();
    let browsing = bounded(env.manager.sftp(env.id, Mode::Interactive)).await.unwrap();
    let collector = bounded(env.manager.collector_in(line, &proc)).await.unwrap();
    assert_eq!(collector.source(), Source::Sftp);
    let ops = env.server.sftp().ops().len();
    let second = open(&env, 2).await;
    assert!(matches!(second, Err(ManagerError::Channel(ChannelError::Refused(_)))), "{:?}", second.err());
    until(|| since(&env, ops, "close").len() == 6, "the collector's open files were not closed").await;
    browsing.stat(&format!("{path}/a")).await.unwrap();
    let sampled = bounded(collector.sample()).await;
    assert!(matches!(sampled, Err(CollectError::Paused)), "{sampled:?}");
    let listed = bounded(browsing.list(&path, 100)).await.unwrap();
    assert!(listed.iter().any(|entry| entry.name == "a"), "{listed:?}");
    let again = collected(&env, line, &proc).await;
    assert_eq!(bounded(again.sample()).await.unwrap(), expected());
    assert_eq!(env.server.subsystems(), ["sftp"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_running_exec_sample_gives_way() {
    let (env, _root, proc) = exec_only(two(), "").await;
    let (_first, line) = open(&env, 1).await.unwrap();
    let collector = bounded(env.manager.collector_in(line, &proc)).await.unwrap();
    assert_eq!(collector.source(), Source::Exec);
    let fifo = Fifo::replace(Path::new(&proc).join("stat"));
    let channels = env.server.requests().len();
    let sampling = tokio::spawn(async move { collector.sample().await });
    let running = || {
        let requests = env.server.requests();
        requests.len() == channels + 1 && requests[channels].iter().any(|name| name == "exec")
    };
    until(running, "the sample's exec request never arrived").await;
    let _second = open(&env, 2).await.unwrap();
    let sampled = timeout(WAIT, sampling).await.expect("the sample did not give way").unwrap();
    assert!(matches!(sampled, Err(CollectError::Paused)), "{sampled:?}");
    drop(fifo);
}

async fn steady(change: impl FnOnce(&Path)) -> (Fixture, tempfile::TempDir, String, SshTerminal, Collector) {
    let (env, root, _) = served(SftpConfig::new).await;
    let proc = tree(root.path(), "");
    change(Path::new(&proc));
    let (terminal, line) = open(&env, 1).await.unwrap();
    let collector = bounded(env.manager.collector_in(line, &proc)).await.unwrap();
    assert_eq!(collector.source(), Source::Sftp);
    (env, root, proc, terminal, collector)
}

fn since(env: &Fixture, from: usize, op: &str) -> Vec<String> {
    let ops = env.server.sftp().ops();
    ops[from..].iter().filter(|line| line.split(' ').next() == Some(op)).cloned().collect()
}

fn offsets(env: &Fixture, from: usize, path: &str) -> Vec<u64> {
    let reads = env.server.sftp().reads();
    reads[from..].iter().filter(|(read, _, _)| read == path).map(|(_, offset, _)| *offset).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_large_file_is_read_in_blocks_each_time() {
    let mut stat = "cpu  84213 312 40518 9876543 2104 0 1873 0 0 0\n".to_owned();
    let mut cores = 0;
    while stat.len() < 70 * 1024 {
        stat += &format!("cpu{cores} 21050 80 10120 2469100 530 0 940 0 0 0\n");
        cores += 1;
    }
    let (env, _root, proc, _terminal, collector) = steady(|proc| std::fs::write(proc.join("stat"), &stat).unwrap()).await;
    let reads = env.server.sftp().reads().len();
    for _ in 0..2 {
        let sampled = bounded(collector.sample()).await.unwrap();
        assert_eq!(sampled.cpu.map(|cpu| cpu.cores.len()), Some(cores));
    }
    let len = stat.len() as u64;
    assert_eq!(offsets(&env, reads, &format!("{proc}/stat")), [0, 32768, 65536, len, 0, 32768, 65536, len]);
}

#[tokio::test(flavor = "multi_thread")]
async fn steady_reads_reopen_only_failed_files_and_pick_up_changes() {
    let (env, _root, proc, _terminal, collector) = steady(|_| {}).await;
    let meminfo = format!("{proc}/meminfo");
    env.server.sftp().fail_read(&meminfo);
    assert_eq!(bounded(collector.sample()).await.unwrap(), Reading { memory: None, ..expected() });
    let ops = env.server.sftp().ops().len();
    assert_eq!(bounded(collector.sample()).await.unwrap(), expected());
    assert_eq!(since(&env, ops, "open"), [format!("open {meminfo}")]);

    let (reads, ops) = (env.server.sftp().reads().len(), env.server.sftp().ops().len());
    let loadavg = "9.25 8.5 7.75 1/100 4321\n";
    std::fs::write(Path::new(&proc).join("loadavg"), loadavg).unwrap();
    let sampled = bounded(collector.sample()).await.unwrap();
    assert_eq!(
        sampled,
        Reading {
            load: Some([9.25, 8.5, 7.75]),
            ..expected()
        }
    );
    assert_eq!(env.server.sftp().reads().len(), reads + 12);
    for (name, text) in TEXTS {
        let text = if name == "loadavg" { loadavg } else { text };
        assert_eq!(offsets(&env, reads, &format!("{proc}/{name}")), [0, text.len() as u64], "{name}");
    }
    assert_eq!(since(&env, ops, "open"), Vec::<String>::new());
    assert_eq!(since(&env, ops, "close"), Vec::<String>::new());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_missing_file_is_asked_again() {
    let (env, _root, proc, _terminal, collector) = steady(|proc| std::fs::remove_file(proc.join("diskstats")).unwrap()).await;
    let diskstats = format!("{proc}/diskstats");
    for _ in 0..2 {
        let ops = env.server.sftp().ops().len();
        assert_eq!(bounded(collector.sample()).await.unwrap(), Reading { io: None, ..expected() });
        assert_eq!(since(&env, ops, "open"), [format!("open {diskstats}")]);
    }
    std::fs::write(&diskstats, TEXTS[5].1).unwrap();
    assert_eq!(bounded(collector.sample()).await.unwrap(), expected());
}

#[tokio::test(flavor = "multi_thread")]
async fn yielding_frees_the_files_and_a_subsequent_refusal_is_not_retried() {
    let (env, root, _) = served_with(two(), false, fast(), SftpConfig::new).await;
    let proc = tree(root.path(), "");
    let (_first, line) = open(&env, 1).await.unwrap();
    let collector = bounded(env.manager.collector_in(line, &proc)).await.unwrap();
    assert_eq!(collector.source(), Source::Sftp);
    let ops = env.server.sftp().ops().len();
    env.server.sftp().stall("close", 1);
    let _second = open(&env, 2).await.unwrap();
    assert_eq!(since(&env, ops, "close"), Vec::<String>::new());
    let sampled = bounded(collector.sample()).await;
    assert!(matches!(sampled, Err(CollectError::Paused)), "{sampled:?}");

    let opens = env.server.session_opens();
    let third = open(&env, 3).await;
    assert!(matches!(third, Err(ManagerError::Channel(ChannelError::Refused(_)))), "{:?}", third.err());
    assert_eq!(env.server.session_opens(), opens + 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn cancelled_sample_releases_handles_and_allows_concurrent_samples() {
    let (env, _root, _proc, _terminal, collector) = steady(|_| {}).await;
    let (reads, ops) = (env.server.sftp().reads().len(), env.server.sftp().ops().len());
    let gate = env.server.sftp().hold_after(0);
    tokio::select! {
        sampled = collector.sample() => panic!("the held sample ended: {sampled:?}"),
        () = until(|| env.server.sftp().reads().len() > reads, "the sample's reads never arrived") => {}
    }
    gate.send_replace(true);
    until(|| since(&env, ops, "close").len() == 6, "the dropped sample's handles were not closed").await;
    assert_eq!(since(&env, ops, "open"), Vec::<String>::new());
    assert_eq!(bounded(collector.sample()).await.unwrap(), expected());

    let (first, second) = tokio::join!(bounded(collector.sample()), bounded(collector.sample()));
    assert_eq!(first.unwrap(), expected());
    assert_eq!(second.unwrap(), expected());
    let reads = env.server.sftp().reads().len();
    assert_eq!(bounded(collector.sample()).await.unwrap(), expected());
    assert_eq!(env.server.sftp().reads().len(), reads + 12);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_empty_sftp_reading_frees_its_files_before_exec() {
    let (env, root, _) = served(SftpConfig::new).await;
    let (good, odd) = (root.path().join("good"), root.path().join("odd"));
    tree(&good, "");
    std::fs::create_dir(good.join("sub")).unwrap();
    std::fs::create_dir_all(odd.join("proc/net")).unwrap();
    for (name, _) in TEXTS {
        std::fs::write(odd.join("proc").join(name), "rokan\n").unwrap();
    }
    std::os::unix::fs::symlink(good.join("sub"), odd.join("link")).unwrap();
    let proc = format!("{}/link/../proc", odd.to_str().unwrap());
    let (_terminal, line) = open(&env, 1).await.unwrap();
    let collector = bounded(env.manager.collector_in(line, &proc)).await.unwrap();
    assert_eq!(collector.source(), Source::Exec);
    assert_eq!(since(&env, 0, "open").len(), 6);
    assert_eq!(since(&env, 0, "close"), Vec::<String>::new());
    released(&env, line).await;
    assert_eq!(bounded(collector.sample()).await.unwrap(), expected());
}

#[tokio::test(flavor = "multi_thread")]
async fn collector_tracks_trust_and_releases_its_session_on_drop() {
    let (env, _root, _proc, _terminal, collector) = steady(|_| {}).await;
    assert!(bounded(collector.current()).await);
    edit(&env, |draft| draft.host = "localhost".to_owned());
    assert!(bounded(collector.current()).await);
    assert_eq!(bounded(collector.sample()).await.unwrap(), expected());
    distrust(&env);
    assert!(!bounded(collector.current()).await);

    let (ops, entry) = (env.server.sftp().ops().len(), collector.0.entry.clone());
    let channels = entry.transport.channel_count();
    drop(collector);
    until(|| entry.transport.channel_count() == channels - 1, "the collector's SFTP session never ended").await;
    assert_eq!(since(&env, ops, "close"), Vec::<String>::new());
}

const LISTING: &str = concat!(
    "\n==> self <==\n4321 4321/ pid:[4026531836]\n",
    "\n==> clock <==\n100\n4096\n",
    "\n==> boot <==\n0f8fad5b-d9cb-469f-a165-70867728950e\n",
    "\n==> uptime <==\n12345.67 54321.00\n",
    "\n==> passwd <==\nroot:0\nalice:1000\n",
    "\n==> stat <==\n",
    "1/stat:1 (systemd) S 0 1 1 0 -1 4194560 52311 1893042 98 1532 412 977 3810 2290 20 0 1 0 15 172154880 3211 18446744073709551615 1 1 0 0 0 0 671173123 4096 1260 0 0 0 17 3 0 0 0 0 0 0 0 0 0 0 0 0 0\n",
    "1500/stat:1500 (bash) R 1499 1500 1500 34816 1530 4194304 2210 15122 0 3 31 12 120 40 20 0 1 0 98765 8908800 1342 18446744073709551615 1 1 0 0 0 0 65536 3670020 1266777851 0 0 0 17 1 0 0 0 0 0 0 0 0 0 0 0 0 0\n",
    "\n==> cmdline <==\n1/cmdline:/sbin/init splash \n1500/cmdline:bash --login \n",
    "\n==> uid <==\n1/status:Uid:\t0\t0\t0\t0\n1500/status:Uid:\t1000\t1000\t1000\t1000\n",
    "\n==> end <==\n"
);
const DISKS: &str = "\n==> mounts <==\n/dev/vda1 / ext4 rw 0 0\n\n==> df <==\n/dev/vda1 100 40 60 40% /\n\n==> end <==\n";

fn readings() -> String {
    TEXTS.iter().map(|(name, text)| format!("\n==> {name} <==\n{text}")).collect::<String>() + "\n==> end <==\n"
}

fn listed() -> Listing {
    let listed = listing(LISTING).unwrap();
    assert_eq!(listed.processes.len(), 2);
    listed
}

fn sent(script: &str) -> (Vec<u8>, Vec<u8>) {
    (COMMAND.as_bytes().to_vec(), script.as_bytes().to_vec())
}

async fn answering(config: ServerConfig) -> (Fixture, ExecAnswers) {
    let answers = ExecAnswers::new();
    let config = ServerConfig {
        exec_home: None,
        exec_answers: Some(answers.clone()),
        ..config
    };
    (bounded(fixture(config, false, fast())).await, answers)
}

async fn held_listing(
    answers: &ExecAnswers,
    collector: &Arc<Collector>,
    requests: usize,
) -> (impl FnOnce(), tokio::task::JoinHandle<Result<Listing, CollectError>>) {
    let release = answers.hold(LISTING);
    let processes = tokio::spawn({
        let collector = collector.clone();
        async move { collector.processes().await }
    });
    let written = || answers.requests().get(requests).is_some_and(|request| *request == sent(PROCESS_SCRIPT));
    until(written, "the listing's script never arrived").await;
    (release, processes)
}

async fn exec_collector() -> (Fixture, ExecAnswers, SshTerminal, Line, Arc<Collector>) {
    let (env, answers) = answering(ServerConfig::default()).await;
    let (terminal, line) = open(&env, 1).await.unwrap();
    let collector = answered(&env, &answers, line).await;
    (env, answers, terminal, line, collector)
}

async fn answered(env: &Fixture, answers: &ExecAnswers, line: Line) -> Arc<Collector> {
    answers.push(readings());
    let collector = bounded(env.manager.collector(line)).await.unwrap();
    assert_eq!(collector.source(), Source::Exec);
    Arc::new(collector)
}

async fn sftp_answering(config: ServerConfig) -> (Fixture, tempfile::TempDir, String, ExecAnswers) {
    let (answers, root) = (ExecAnswers::new(), tempfile::tempdir().unwrap());
    let config = ServerConfig {
        exec_home: None,
        sftp: Some(SftpConfig::new(root.path().to_owned())),
        streamlocal_root: Some(root.path().to_owned()),
        exec_answers: Some(answers.clone()),
        ..config
    };
    let env = bounded(server(config)).await;
    let proc = tree(root.path(), "");
    (env, root, proc, answers)
}

async fn admitted(env: &Fixture, line: Line, work: usize) {
    let entry = bounded(env.manager.held(line)).await.unwrap();
    until(|| entry.collect.lock().unwrap().work == work, "the collection work was not admitted").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn exec_listing_rejects_incomplete_and_oversized_replies() {
    let (_env, answers, _terminal, _line, collector) = exec_collector().await;
    let requests = answers.requests().len();
    answers.push(LISTING);
    assert_eq!(bounded(collector.processes()).await.unwrap(), listed());
    assert_eq!(answers.requests()[requests..], [sent(PROCESS_SCRIPT)]);

    let requests = answers.requests().len();
    answers.push(LISTING.replace("\n==> end <==\n", ""));
    for _ in 0..2 {
        let listed = bounded(collector.processes()).await;
        assert!(matches!(listed, Err(CollectError::Unsupported)), "{listed:?}");
    }
    assert_eq!(answers.requests()[requests..], [sent(PROCESS_SCRIPT), sent(PROCESS_SCRIPT)]);

    let requests = answers.requests().len();
    answers.push(vec![b'1'; LIMIT + 1]);
    let listed = bounded(collector.processes()).await;
    assert!(
        matches!(listed, Err(CollectError::Manager(ManagerError::CommandLimit(CommandLimit::Output)))),
        "{listed:?}"
    );
    assert_eq!(answers.requests()[requests..], [sent(PROCESS_SCRIPT)]);
}

#[tokio::test(flavor = "multi_thread")]
async fn sftp_readings_allow_listings_and_do_not_wait_for_optional_gpu() {
    let (env, _root, proc, answers) = sftp_answering(ServerConfig::default()).await;
    let (_terminal, line) = open(&env, 1).await.unwrap();
    let collector = bounded(env.manager.collector_in(line, &proc)).await.unwrap();
    assert_eq!(collector.source(), Source::Sftp);
    let (ops, reads) = (env.server.sftp().ops().len(), env.server.sftp().reads().len());
    answers.push(LISTING);
    assert_eq!(bounded(collector.processes()).await.unwrap(), listed());
    assert_eq!(answers.requests(), [sent(PROCESS_SCRIPT)]);
    assert_eq!((env.server.sftp().ops().len(), env.server.sftp().reads().len()), (ops, reads));

    let _release = answers.hold("amd\t37\t1\t2\tRadeon\n");
    let sample = timeout(DEADLINE * 3 / 4, collector.sample()).await.unwrap().unwrap();
    assert_eq!(answers.requests(), [sent(PROCESS_SCRIPT), sent(GPU_SCRIPT)]);
    assert_eq!(sample, expected());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_account_without_exec_is_unsupported() {
    let config = ServerConfig {
        reject_exec: true,
        ..ServerConfig::default()
    };
    let (env, _root, proc, answers) = sftp_answering(config).await;
    let (_terminal, line) = open(&env, 1).await.unwrap();
    let collector = bounded(env.manager.collector_in(line, &proc)).await.unwrap();
    assert_eq!(collector.source(), Source::Sftp);
    let listed = bounded(collector.processes()).await;
    assert!(matches!(listed, Err(CollectError::Unsupported)), "{listed:?}");
    assert_eq!(answers.requests(), []);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_listing_or_signal_leaves_readings_running() {
    for signal in [false, true] {
        let (env, _root, proc, answers) = sftp_answering(two()).await;
        let (_first, line) = open(&env, 1).await.unwrap();
        let collector = bounded(env.manager.collector_in(line, &proc)).await.unwrap();
        assert_eq!(collector.source(), Source::Sftp);
        let opens = env.server.session_opens();
        for n in 1..=2 {
            let refused = match signal {
                false => bounded(collector.processes()).await.map(drop),
                true => bounded(collector.signal(&target(), Signal::Term)).await.map(drop),
            };
            assert!(matches!(refused, Err(CollectError::Paused)), "signal {signal}: {refused:?}");
            assert_eq!(env.server.session_opens(), opens + n);
            assert_eq!(collector.0.entry.collect.lock().unwrap().until, None);
            assert_eq!(bounded(collector.sample()).await.unwrap(), expected());
        }
        assert_eq!(answers.requests(), []);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_gpu_probe_backs_off_without_pausing_sftp_readings() {
    let (env, _root, proc, answers) = sftp_answering(two()).await;
    let (terminal, line) = open(&env, 1).await.unwrap();
    let collector = bounded(env.manager.collector_in(line, &proc)).await.unwrap();
    let opens = env.server.session_opens();
    for _ in 0..2 {
        assert_eq!(bounded(collector.sample()).await.unwrap(), expected());
        assert_eq!(env.server.session_opens(), opens + 1);
    }
    assert!(answers.requests().is_empty());

    terminal.close();
    answers.push("amd\t37\t1\t2\tRadeon\n");
    tokio::time::sleep(PAUSE).await;
    let cards = bounded(collector.sample()).await.unwrap().gpu.unwrap();
    assert_eq!(cards[0].busy, Some(0.37));
    assert_eq!(answers.requests(), [sent(GPU_SCRIPT)]);
}

#[tokio::test(flavor = "multi_thread")]
async fn extra_channels_go_one_at_a_time() {
    let (env, answers, _terminal, line, collector) = exec_collector().await;
    let requests = answers.requests().len();
    let (release, processes) = held_listing(&answers, &collector, requests).await;
    let opens = env.server.session_opens();
    answers.push(DISKS);
    let disks = tokio::spawn({
        let collector = collector.clone();
        async move { collector.disks().await }
    });
    admitted(&env, line, 2).await;
    env.manager.set_locked(true);
    release();
    assert_eq!(bounded(processes).await.unwrap().unwrap(), listed());
    let queued = bounded(disks).await.unwrap();
    assert!(matches!(queued, Err(CollectError::Manager(ManagerError::Locked))), "{queued:?}");
    assert_eq!((env.server.session_opens(), answers.requests().len()), (opens, requests + 1));
    env.manager.set_locked(false);
    let disks = bounded(collector.disks()).await.unwrap();
    assert_eq!(disks.map(|disks| disks.len()), Some(1));
    assert_eq!(answers.requests()[requests..], [sent(PROCESS_SCRIPT), sent(&disk_script("/proc"))]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_queued_call_does_not_open_into_a_pause() {
    let (gate, held) = watch::channel(true);
    let config = ServerConfig {
        open_gate: Some(held),
        ..ServerConfig::default()
    };
    let (env, answers) = answering(config).await;
    let (_terminal, line) = open(&env, 1).await.unwrap();
    let collector = answered(&env, &answers, line).await;
    let (opens, requests) = (env.server.session_opens(), answers.requests().len());
    gate.send_replace(false);
    let disks = tokio::spawn({
        let collector = collector.clone();
        async move { collector.disks().await }
    });
    until(|| env.server.session_opens() == opens + 1, "the capacity query's open never arrived").await;
    let processes = tokio::spawn({
        let collector = collector.clone();
        async move { collector.processes().await }
    });
    admitted(&env, line, 2).await;
    drop(gate);
    let disks = bounded(disks).await.unwrap();
    assert!(matches!(disks, Err(CollectError::Paused)), "{disks:?}");
    let listed = bounded(processes).await.unwrap();
    assert!(matches!(listed, Err(CollectError::Paused)), "{listed:?}");
    assert_eq!((env.server.session_opens(), answers.requests().len()), (opens + 1, requests));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_running_listing_gives_way_to_a_terminal() {
    let (env, answers) = answering(two()).await;
    let (_first, line) = open(&env, 1).await.unwrap();
    let collector = answered(&env, &answers, line).await;
    let requests = answers.requests().len();
    let _release = answers.hold(LISTING);
    let processes = tokio::spawn({
        let collector = collector.clone();
        async move { collector.processes().await }
    });
    until(|| answers.requests().len() == requests + 1, "the listing's exec never arrived").await;
    let _second = open(&env, 2).await.unwrap();
    let listed = timeout(WAIT, processes).await.expect("the listing did not give way").unwrap();
    assert!(matches!(listed, Err(CollectError::Paused)), "{listed:?}");
}

fn target() -> Target {
    listed().target(1500).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn signal_outcomes_and_delivery_after_a_profile_edit() {
    let (env, answers, _terminal, _line, collector) = exec_collector().await;
    let outcomes = [
        ("ROKAN-KILL gone\n", Signalled::Gone),
        ("ROKAN-KILL denied\n", Signalled::Denied),
        ("ROKAN-KILL changed\n", Signalled::Changed),
        ("ROKAN-KILL foreign\n", Signalled::Foreign),
        ("ROKAN-KILL unknown\n", Signalled::Unknown),
        ("", Signalled::Unknown),
        ("ROKAN-KILL sent\nnoise\n", Signalled::Unknown),
    ];
    let requests = answers.requests().len();
    for (answer, outcome) in outcomes {
        answers.push(answer);
        assert_eq!(bounded(collector.signal(&target(), Signal::Kill)).await.unwrap(), outcome, "{answer:?}");
    }
    let script = sent(&kill_script(&target(), Signal::Kill));
    assert_eq!(answers.requests()[requests..], vec![script; outcomes.len()]);

    edit(&env, |draft| draft.host = "localhost".to_owned());
    let requests = answers.requests().len();
    answers.push("ROKAN-KILL sent\n");
    assert_eq!(bounded(collector.signal(&target(), Signal::Term)).await.unwrap(), Signalled::Sent);
    assert_eq!(answers.requests()[requests..], [sent(&kill_script(&target(), Signal::Term))]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_distrusted_transport_signals_nothing() {
    let (env, answers, _terminal, _line, collector) = exec_collector().await;
    distrust(&env);
    let (opens, requests) = (env.server.session_opens(), answers.requests().len());
    answers.push("ROKAN-KILL sent\n");
    let signalled = bounded(collector.signal(&target(), Signal::Term)).await;
    assert!(
        matches!(signalled, Err(CollectError::Manager(ManagerError::Profile(ConnectionError::RouteChanged)))),
        "{signalled:?}"
    );
    assert_eq!((env.server.session_opens(), answers.requests().len()), (opens, requests));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_signal_waits_for_a_listing_in_flight() {
    let (env, answers, _terminal, line, collector) = exec_collector().await;
    let requests = answers.requests().len();
    let (release, processes) = held_listing(&answers, &collector, requests).await;
    let opens = env.server.session_opens();
    answers.push("ROKAN-KILL sent\n");
    let entry = bounded(env.manager.held(line)).await.unwrap();
    let fired = Arc::new(AtomicBool::new(false));
    let firing = fired.clone();
    *env.manager.before_commit.lock().unwrap() = Some(Box::new(move || firing.store(true, Ordering::SeqCst)));
    let signal = tokio::spawn({
        let collector = collector.clone();
        async move { collector.signal(&target(), Signal::Term).await }
    });
    let past_the_turn = || env.manager.before_commit.lock().unwrap().is_none() || env.server.session_opens() > opens;
    until(|| entry.collect.lock().unwrap().work == 2 || past_the_turn(), "the signal was not admitted").await;
    let moved = timeout(Duration::from_millis(500), until(past_the_turn, "unreachable")).await;
    assert!(moved.is_err(), "the signal checked trust or opened a channel while the listing held the turn");
    drop(entry);
    assert_eq!((env.server.session_opens(), answers.requests().len()), (opens, requests + 1));
    release();
    assert_eq!(bounded(processes).await.unwrap().unwrap(), listed());
    assert_eq!(bounded(signal).await.unwrap().unwrap(), Signalled::Sent);
    assert!(fired.load(Ordering::SeqCst), "the signal never checked trust");
    assert_eq!(env.server.session_opens(), opens + 1);
    assert_eq!(
        answers.requests()[requests..],
        [sent(PROCESS_SCRIPT), sent(&kill_script(&target(), Signal::Term))]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_collector_reaches_only_the_transport_it_is_given() {
    let (env, first) = answering(ServerConfig::default()).await;
    let second = ExecAnswers::new();
    let other = TestServer::start(ServerConfig {
        exec_home: None,
        exec_answers: Some(second.clone()),
        ..ServerConfig::default()
    })
    .await;
    let (_a, a) = open(&env, 1).await.unwrap();
    edit(&env, |draft| draft.port = other.port());
    let moved = Endpoint {
        host: "127.0.0.1".to_owned(),
        port: other.port(),
    };
    assert!(env.manager.vault.lock().unwrap().trust_host_key_if_unknown(&moved, &server_key()).unwrap());
    let (_b, b) = open(&env, 2).await.unwrap();
    assert_ne!(a, b);

    let on_a = answered(&env, &first, a).await;
    assert_eq!(second.requests(), []);
    let uptime = "4242.00 1.00\n";
    let own = format!("\n==> uptime <==\n{uptime}\n==> end <==\n");
    second.push(own.clone());
    let on_b = bounded(env.manager.collector(b)).await.unwrap();
    assert_eq!(on_b.source(), Source::Exec);
    let theirs = reading(&Raw {
        stat: None,
        meminfo: None,
        loadavg: None,
        uptime: Some(uptime),
        net_dev: None,
        diskstats: None,
    });
    assert_ne!(theirs, expected());
    first.push(readings());
    assert_eq!(bounded(on_a.sample()).await.unwrap(), expected());
    second.push(own);
    assert_eq!(bounded(on_b.sample()).await.unwrap(), theirs);
    first.push(LISTING);
    assert_eq!(bounded(on_a.processes()).await.unwrap(), listed());
    second.push(LISTING);
    assert_eq!(bounded(on_b.processes()).await.unwrap(), listed());
    first.push("ROKAN-KILL sent\n");
    assert_eq!(bounded(on_a.signal(&target(), Signal::Term)).await.unwrap(), Signalled::Sent);

    let readings = sent(&script("/proc"));
    let signal = sent(&kill_script(&target(), Signal::Term));
    assert_eq!(first.requests(), [readings.clone(), readings.clone(), sent(PROCESS_SCRIPT), signal]);
    assert_eq!(second.requests(), [readings.clone(), readings, sent(PROCESS_SCRIPT)]);
    assert_eq!((env.server.accepted_connections(), other.accepted_connections()), (1, 1));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_distrusted_transport_opens_no_collector() {
    let (env, answers) = answering(ServerConfig::default()).await;
    let (_terminal, line) = open(&env, 1).await.unwrap();
    distrust(&env);
    let opens = env.server.session_opens();
    let collected = bounded(env.manager.collector(line)).await;
    assert!(
        matches!(collected, Err(CollectError::Manager(ManagerError::Channel(ChannelError::TransportLost)))),
        "{:?}",
        collected.err()
    );
    assert_eq!(env.server.session_opens(), opens);
    assert_eq!(pooled(&env.manager).id, line.0);
    trust(&env);
    answered(&env, &answers, line).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_locked_app_opens_no_collector() {
    let (env, answers, _terminal, line, collector) = exec_collector().await;
    let (opens, requests) = (env.server.session_opens(), answers.requests().len());
    env.manager.set_locked(true);
    let collected = bounded(env.manager.collector(line)).await;
    assert!(matches!(collected, Err(CollectError::Manager(ManagerError::Locked))), "{:?}", collected.err());
    assert!(bounded(collector.current()).await);
    let listed = bounded(collector.processes()).await;
    assert!(matches!(listed, Err(CollectError::Manager(ManagerError::Locked))), "{listed:?}");
    let signalled = bounded(collector.signal(&target(), Signal::Term)).await;
    assert!(matches!(signalled, Err(CollectError::Manager(ManagerError::Locked))), "{signalled:?}");
    assert_eq!((env.server.session_opens(), answers.requests().len()), (opens, requests));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lock_during_the_trust_check_signals_nothing() {
    let (env, answers, _terminal, _line, collector) = exec_collector().await;
    let (opens, requests) = (env.server.session_opens(), answers.requests().len());
    answers.push("ROKAN-KILL sent\n");
    let manager = Arc::downgrade(&env.manager);
    *env.manager.before_commit.lock().unwrap() = Some(Box::new(move || manager.upgrade().unwrap().set_locked(true)));
    let signalled = bounded(collector.signal(&target(), Signal::Term)).await;
    assert!(matches!(signalled, Err(CollectError::Manager(ManagerError::Locked))), "{signalled:?}");
    assert!(env.manager.before_commit.lock().unwrap().is_none());
    assert_eq!((env.server.session_opens(), answers.requests().len()), (opens, requests));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_key_removed_while_the_channel_opens_signals_nothing() {
    let (env, answers, _terminal, _line, collector) = exec_collector().await;
    let (opens, requests) = (env.server.session_opens(), answers.requests().len());
    answers.push("ROKAN-KILL sent\n");
    let (manager, endpoint) = (Arc::downgrade(&env.manager), endpoint(&env));
    *env.manager.before_commit.lock().unwrap() = Some(Box::new(move || {
        let manager = manager.upgrade().unwrap();
        let vault = manager.vault.clone();
        let removing = Box::new(move || vault.lock().unwrap().remove_host_key(&endpoint, &server_key()).unwrap());
        *manager.before_commit.lock().unwrap() = Some(removing);
    }));
    let signalled = bounded(collector.signal(&target(), Signal::Term)).await;
    assert!(
        matches!(signalled, Err(CollectError::Manager(ManagerError::Profile(ConnectionError::RouteChanged)))),
        "{signalled:?}"
    );
    assert!(env.manager.before_commit.lock().unwrap().is_none());
    assert_eq!(env.server.session_opens(), opens + 1);
    assert_eq!(answers.requests()[requests..], [sent("")]);
}

#[derive(Clone)]
enum Step {
    Write(Vec<u8>),
    Wait(Duration),
    Close,
    Hang,
    Gate(watch::Receiver<bool>),
}

type Queued = Arc<Mutex<Vec<(String, Vec<Step>)>>>;

type Log = Arc<watch::Sender<Vec<(usize, String)>>>;

struct Fake {
    requests: Log,
    queued: Queued,
    socket: String,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Fake {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Fake {
    fn start(home: &Path) -> Fake {
        let socket = home.join("agent.sock");
        let listener = tokio::net::UnixListener::bind(&socket).unwrap();
        let (requests, queued) = (Arc::new(watch::Sender::new(Vec::new())), Queued::default());
        let task = tokio::spawn({
            let (requests, queued) = (requests.clone(), queued.clone());
            async move {
                let mut connection = 0;
                while let Ok((socket, _)) = listener.accept().await {
                    tokio::spawn(serve(socket, connection, requests.clone(), queued.clone()));
                    connection += 1;
                }
            }
        });
        Fake {
            requests,
            queued,
            socket: super::super::agent::SOCKET.to_owned(),
            task,
        }
    }

    fn push(&self, request: &str, steps: Vec<Step>) {
        self.queued.lock().unwrap().push((request.to_owned(), steps));
    }

    fn requests(&self) -> Vec<String> {
        self.requests.borrow().iter().map(|(_, request)| request.clone()).collect()
    }

    fn log(&self) -> Vec<(usize, String)> {
        self.requests.borrow().clone()
    }
}

async fn serve(socket: tokio::net::UnixStream, connection: usize, requests: Log, queued: Queued) {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let mut socket = BufReader::new(socket);
    let mut line = String::new();
    while socket.read_line(&mut line).await.is_ok_and(|read| read > 0) {
        let (name, length) = line.trim_end_matches('\n').split_once(' ').unwrap();
        let length: usize = length.parse().unwrap();
        let request = if length == 0 {
            name.to_owned()
        } else {
            use tokio::io::AsyncReadExt;
            let mut body = vec![0; length];
            socket.read_exact(&mut body).await.unwrap();
            if name == "bench.start" {
                let spec = rokan_collect::agent::BenchSpec::decode(&body).unwrap();
                assert!(rokan_bench::Spec::from_names(&spec.items, spec.dir).is_some());
            }
            format!("{line}{}", std::str::from_utf8(&body).unwrap())
        };
        requests.send_modify(|requests| requests.push((connection, request)));
        let steps = {
            let mut queued = queued.lock().unwrap();
            match queued.iter().position(|(queued, _)| queued == name) {
                Some(at) => queued.remove(at).1,
                None => usual(name),
            }
        };
        line.clear();
        for step in steps {
            match step {
                Step::Write(bytes) => {
                    if socket.get_mut().write_all(&bytes).await.is_err() {
                        return;
                    }
                }
                Step::Wait(time) => tokio::time::sleep(time).await,
                Step::Close => return,
                Step::Hang => std::future::pending::<()>().await,
                Step::Gate(mut gate) => drop(gate.wait_for(|open| *open).await),
            }
        }
    }
}

fn ok(body: impl Into<Vec<u8>>) -> Vec<Step> {
    let body = body.into();
    vec![Step::Write([Head::Ok(body.len()).line().into_bytes(), body].concat())]
}

fn refuse(word: &str) -> Vec<Step> {
    vec![Step::Write(Head::Error(word.to_owned()).line().into_bytes())]
}

fn status(protocol: u32) -> String {
    encode_status(&Status {
        protocol,
        version: "0.1.0".to_owned(),
        now: 1_765_000_000,
        epoch: 7,
        step: 10,
    })
}

fn root_disk() -> Vec<Filesystem> {
    vec![Filesystem {
        display_name: None,
        path: "/".to_owned(),
        total: 1000,
        used: 400,
        available: 600,
    }]
}

fn usual(request: &str) -> Vec<Step> {
    match request {
        "agent.status" => ok(status(PROTOCOL)),
        "monitor.reading" => ok(rokan_collect::encode_reading(&expected())),
        "monitor.disks" => ok(encode_filesystems(&root_disk())),
        _ => refuse("request"),
    }
}

fn lost(error: &CollectError) -> bool {
    matches!(error, CollectError::Manager(ManagerError::Channel(ChannelError::Closed)))
}

struct Agented {
    env: Fixture,
    _root: tempfile::TempDir,
    proc: String,
    answers: ExecAnswers,
    fake: Fake,
    _terminal: SshTerminal,
    line: Line,
}

impl Agented {
    async fn collector(&self) -> Collector {
        bounded(self.env.manager.collector_in(self.line, &self.proc)).await.unwrap()
    }
}

async fn agented(config: ServerConfig, change: impl FnOnce(&Fake)) -> Agented {
    let (env, root, proc, answers) = sftp_answering(config).await;
    let fake = Fake::start(root.path());
    change(&fake);
    let (terminal, line) = open(&env, 1).await.unwrap();
    Agented {
        env,
        _root: root,
        proc,
        answers,
        fake,
        _terminal: terminal,
        line,
    }
}

async fn on_agent(change: impl FnOnce(&Fake)) -> (Agented, Collector) {
    let agented = agented(ServerConfig::default(), change).await;
    let collector = agented.collector().await;
    assert_eq!(collector.source(), Source::Agent);
    (agented, collector)
}

async fn not_used(change: impl FnOnce(&Fake)) -> Agented {
    let agented = agented(ServerConfig::default(), change).await;
    let collector = agented.collector().await;
    assert_eq!(collector.source(), Source::Sftp);
    assert_eq!(bounded(collector.sample()).await.unwrap(), expected());
    agented
}

async fn retired(agented: &Agented, collector: &Collector) {
    let asked = agented.fake.requests().len();
    for _ in 0..2 {
        let sampled = bounded(collector.sample()).await;
        assert!(sampled.as_ref().is_err_and(lost), "{sampled:?}");
    }
    assert_eq!(agented.fake.requests().len(), asked);
}

#[tokio::test(flavor = "multi_thread")]
async fn optional_info_errors_keep_the_agent_link() {
    for answer in [refuse("unavailable"), ok("bad info".to_owned())] {
        let (agented, collector) = on_agent(|_| {}).await;
        agented.fake.push("monitor.info", answer);
        assert!(bounded(collector.info()).await.is_err());
        assert_eq!(bounded(collector.sample()).await.unwrap(), expected());
        assert_eq!(agented.fake.requests(), ["agent.status", "monitor.reading", "monitor.info", "monitor.reading"]);
    }
}

#[cfg(unix)]
#[test]
fn optional_gpu_kills_a_term_ignoring_probe() {
    use std::os::unix::fs::PermissionsExt;
    use std::process::Command;
    let dir = tempfile::tempdir().unwrap();
    let probe = dir.path().join("nvidia-smi");
    std::fs::write(&probe, "#!/bin/sh\ntrap '' TERM\nprintf 'Tesla T4, 55, 1, 2\\n'\nexec /bin/sleep 5\n").unwrap();
    std::fs::set_permissions(&probe, std::fs::Permissions::from_mode(0o700)).unwrap();
    let start = std::time::Instant::now();
    let result = Command::new("/bin/sh")
        .env_clear()
        .env("PATH", format!("{}:/usr/bin:/bin", dir.path().display()))
        .arg("-c")
        .arg(format!("{}printf done", rokan_collect::GPU_SCRIPT.replace("/sys/class/drm", "./drm")))
        .current_dir(dir.path())
        .output()
        .unwrap();
    assert!(result.status.success());
    assert_eq!(result.stdout, b"done");
    assert!(start.elapsed() < Duration::from_secs(4));
}

#[tokio::test(flavor = "multi_thread")]
async fn agent_uses_neutral_readings_and_info() {
    let info = rokan_collect::info("\n==> arch <==\nx86_64\n==> end <==\n");
    let mut reading = expected();
    reading.gpu = Some(rokan_collect::gpus("amd\t20\t1\t2\tRadeon"));
    let (agented, collector) = on_agent(|fake| {
        fake.push("monitor.reading", ok(rokan_collect::encode_reading(&reading)));
        fake.push("monitor.reading", ok(rokan_collect::encode_reading(&reading)));
        fake.push("monitor.info", ok(rokan_collect::encode_info(&info)));
    })
    .await;
    assert_eq!(bounded(collector.sample()).await.unwrap(), reading);
    assert_eq!(bounded(collector.info()).await.unwrap(), info);
    assert!(agented.answers.requests().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn exec_samples_include_gpu_in_one_request() {
    let (_env, answers, _terminal, _line, collector) = exec_collector().await;
    let requests = answers.requests().len();
    answers.push(readings().replace("==> end", "==> gpu <==\namd\t37\t1\t2\tRadeon\n==> end"));
    let gpu = bounded(collector.sample()).await.unwrap().gpu.unwrap();
    assert_eq!(gpu[0].busy, Some(0.37));
    assert_eq!(answers.requests()[requests..], [sent(&script("/proc"))]);
    assert!(script("/proc").contains(rokan_collect::GPU_SCRIPT));
}

#[tokio::test(flavor = "multi_thread")]
async fn no_agent_leaves_the_choice_as_it_was() {
    let (env, _root, proc, answers) = sftp_answering(ServerConfig::default()).await;
    let (_terminal, line) = open(&env, 1).await.unwrap();
    let collector = bounded(env.manager.collector_in(line, &proc)).await.unwrap();
    assert_eq!(collector.source(), Source::Sftp);
    answers.push("card\t0x8086\t0x46a6\n");
    assert_eq!(bounded(collector.sample()).await.unwrap(), expected());
    answers.push("amd\t37\t1\t2\tRadeon\n");
    let cards = bounded(collector.sample()).await.unwrap().gpu.unwrap();
    assert_eq!(cards[0].busy, Some(0.37));
    assert_eq!(answers.requests(), [sent(rokan_collect::GPU_SCRIPT), sent(rokan_collect::GPU_SCRIPT)]);
    let socket = super::super::agent::SOCKET;
    assert_eq!(env.server.streamlocals(), [socket]);
}

#[tokio::test(flavor = "multi_thread")]
async fn agent_discovery_readings_and_disks_use_no_session_channel() {
    let agented = agented(two(), |_| {}).await;
    let opens = agented.env.server.session_opens();
    let collector = agented.collector().await;
    assert_eq!(collector.source(), Source::Agent);
    assert_eq!(agented.env.server.session_opens(), opens);
    assert_eq!(bounded(collector.sample()).await.unwrap(), expected());
    assert_eq!(agented.env.server.session_opens(), opens);
    assert_eq!(bounded(collector.disks()).await.unwrap(), Some(root_disk()));
    assert_eq!(agented.env.server.streamlocals(), [agented.fake.socket.as_str()]);
    assert_eq!(agented.fake.requests(), ["agent.status", "monitor.reading", "monitor.reading", "monitor.disks"]);
    released(&agented.env, agented.line).await;
    assert!(collector.0.entry.collect.lock().unwrap().held.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_that_does_not_answer_costs_one_deadline() {
    let silent = agented(ServerConfig::default(), |fake| fake.push("agent.status", vec![Step::Hang])).await;
    let slow = agented(ServerConfig::default(), |fake| {
        fake.push("agent.status", [vec![Step::Wait(DEADLINE * 3 / 5)], ok(status(PROTOCOL))].concat());
        fake.push(
            "monitor.reading",
            [vec![Step::Wait(DEADLINE * 3 / 5)], ok(rokan_collect::encode_reading(&expected()))].concat(),
        );
    })
    .await;
    for agented in [silent, slow] {
        let started = Instant::now();
        let collector = agented.collector().await;
        let took = started.elapsed();
        assert_eq!(collector.source(), Source::Sftp);
        assert!(took >= DEADLINE && took < DEADLINE * 3 / 2, "{took:?}");
        assert_eq!(bounded(collector.sample()).await.unwrap(), expected());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_foreign_busy_or_empty_agent_is_not_used() {
    let cases = [
        ("agent.status", ok("invalid status"), &["agent.status"][..]),
        ("agent.status", ok(status(PROTOCOL + 1)), &["agent.status"]),
        ("agent.status", [refuse("busy"), vec![Step::Close]].concat(), &["agent.status"]),
        ("monitor.reading", ok("\n==> end <==\n"), &["agent.status", "monitor.reading"]),
    ];
    for (request, steps, asked) in cases {
        let agented = not_used(|fake| fake.push(request, steps)).await;
        assert_eq!(agented.fake.requests(), asked, "{request}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_odd_home_does_not_hide_the_agent() {
    let (answers, root) = (ExecAnswers::new(), tempfile::tempdir().unwrap());
    let home = root.path().join("o\nh");
    std::fs::create_dir(&home).unwrap();
    let _fake = Fake::start(root.path());
    let env = bounded(server(ServerConfig {
        exec_home: None,
        sftp: Some(SftpConfig::new(home.clone())),
        streamlocal_root: Some(root.path().to_owned()),
        exec_answers: Some(answers),
        ..ServerConfig::default()
    }))
    .await;
    let proc = tree(&home, "");
    let (_terminal, line) = open(&env, 1).await.unwrap();
    let collector = bounded(env.manager.collector_in(line, &proc)).await.unwrap();
    assert_eq!(collector.source(), Source::Agent);
    assert_eq!(env.server.streamlocals(), [super::super::agent::SOCKET]);
}

#[tokio::test(flavor = "multi_thread")]
async fn bad_agent_replies_retire_the_link_within_the_deadline() {
    let reading = readings().into_bytes();
    let head = Head::Ok(reading.len() + 100).line().into_bytes();

    let trickle = (0..100).flat_map(|_| [Step::Write(b"x".to_vec()), Step::Wait(DEADLINE / 5)]);
    for (case, wait, steps) in [
        ("unterminated", false, vec![Step::Write(vec![b'o'; 33]), Step::Hang]),
        (
            "oversized",
            false,
            vec![Step::Write(format!("ok {}\n", REPLY_LIMIT + 1).into_bytes()), Step::Hang],
        ),
        ("truncated", false, vec![Step::Write([head, reading].concat()), Step::Close]),
        ("trickle", true, [Step::Write(b"ok 100\n".to_vec())].into_iter().chain(trickle).collect()),
        ("silent", true, vec![Step::Hang]),
        ("unavailable", false, refuse("unavailable")),
    ] {
        let (agented, collector) = on_agent(|_| {}).await;
        agented.fake.push("monitor.reading", steps);
        let started = Instant::now();
        let sampled = bounded(collector.sample()).await;
        assert!(sampled.as_ref().is_err_and(lost), "{case}: {sampled:?}");
        let took = started.elapsed();
        if wait {
            assert!(took >= DEADLINE && took < DEADLINE * 3 / 2, "{case}: {took:?}");
        } else if case != "unavailable" {
            assert!(took < DEADLINE / 2, "{case}: {took:?}");
        }
        retired(&agented, &collector).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cancelled_request_retires_the_link() {
    let (agented, collector) = on_agent(|_| {}).await;
    agented.fake.push(
        "monitor.reading",
        [vec![Step::Wait(DEADLINE / 2)], ok(rokan_collect::encode_reading(&expected()))].concat(),
    );
    let mut arrived = agented.fake.requests.subscribe();
    let sampling = collector.sample();
    bounded(async {
        tokio::select! {
            sampled = sampling => panic!("the sample ended before it was cancelled: {sampled:?}"),
            received = arrived.wait_for(|requests| requests.len() == 3) => received.map(|_| ()).unwrap(),
        }
    })
    .await;
    let cancelled = Instant::now();
    retired(&agented, &collector).await;
    assert!(cancelled.elapsed() < DEADLINE / 2, "{:?}", cancelled.elapsed());
}

async fn disks(collector: &Collector) -> Result<Option<Vec<Filesystem>>, CollectError> {
    bounded(collector.disks()).await
}

#[tokio::test(flavor = "multi_thread")]
async fn agent_disks_follow_answers_and_pause_after_a_slow_timeout() {
    let (agented, collector) = on_agent(|_| {}).await;
    agented.fake.push("monitor.disks", ok(""));
    agented.fake.push("monitor.disks", refuse("busy"));
    agented.fake.push("monitor.disks", refuse("request"));
    assert_eq!(disks(&collector).await.unwrap(), Some(vec![]));
    assert_eq!(disks(&collector).await.unwrap(), None);
    assert_eq!(disks(&collector).await.unwrap(), None);
    assert_eq!(disks(&collector).await.unwrap(), Some(root_disk()));
    for word in ["timeout", "unavailable"] {
        let collector = agented.collector().await;
        assert_eq!(collector.source(), Source::Agent);
        agented.fake.push("monitor.disks", refuse(word));
        assert_eq!(disks(&collector).await.unwrap(), None);
        let asked = agented.fake.requests().len();
        assert_eq!(disks(&collector).await.unwrap(), None);
        assert_eq!(agented.fake.requests().len(), asked);
        assert_eq!(bounded(collector.sample()).await.unwrap(), expected());
        assert!(!collector.0.entry.collect.lock().unwrap().disks_off);
    }
    assert_eq!(disks(&collector).await.unwrap(), Some(root_disk()));

    agented
        .fake
        .push("monitor.disks", [vec![Step::Wait(DEADLINE * 3 / 2)], refuse("timeout")].concat());
    let started = Instant::now();
    assert_eq!(bounded(collector.disks()).await.unwrap(), None);
    assert!(started.elapsed() >= DEADLINE * 3 / 2);
    assert_eq!(bounded(collector.sample()).await.unwrap(), expected());
}

fn history() -> Past {
    let point = |at, cpu| Point {
        at,
        summary: Summary {
            cpu: Some(cpu),
            ..Summary::default()
        },
    };
    Past {
        now: 1_765_000_100,
        epoch: 9,
        points: vec![point(1_765_000_010, 100), point(1_765_000_020, 250)],
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn agent_disks_come_back_after_a_pause_without_holding_back_samples() {
    let (agented, collector) = on_agent(|fake| fake.push("monitor.disks", refuse("timeout"))).await;
    let asked = || agented.fake.requests().iter().filter(|request| *request == "monitor.disks").count();
    assert_eq!(disks(&collector).await.unwrap(), None);
    for (word, count) in [("unavailable", 2), ("timeout", 3)] {
        assert_eq!(disks(&collector).await.unwrap(), None);
        assert_eq!(asked(), count - 1, "{word}: not before the pause is over");
        tokio::time::sleep(PAUSE).await;
        agented.fake.push("monitor.disks", refuse(word));
        assert_eq!(disks(&collector).await.unwrap(), None);
        assert_eq!(asked(), count, "{word}");
        assert_eq!(bounded(collector.sample()).await.unwrap(), expected());
    }
    tokio::time::sleep(PAUSE).await;
    agented.env.manager.set_locked(true);
    assert_eq!(disks(&collector).await.unwrap(), None);
    assert_eq!(asked(), 3, "no new stream while locked");
    agented.env.manager.set_locked(false);

    let (gate, held) = watch::channel(false);
    agented.fake.push("monitor.disks", vec![Step::Gate(held), Step::Close]);
    let mut log = agented.fake.requests.subscribe();
    let asking = async {
        let again = |log: &Vec<(usize, String)>| log.iter().filter(|(_, request)| request == "monitor.disks").count() == 4;
        log.wait_for(again).await.unwrap();
        assert_eq!(bounded(collector.sample()).await.unwrap(), expected());
        gate.send_replace(true);
    };
    let (lost, ()) = bounded(async { tokio::join!(collector.disks(), asking) }).await;
    assert_eq!(lost.unwrap(), None);
    assert_eq!(bounded(collector.sample()).await.unwrap(), expected());

    tokio::time::sleep(PAUSE).await;
    for _ in 0..2 {
        assert_eq!(disks(&collector).await.unwrap(), Some(root_disk()));
    }
    assert_eq!(agented.fake.log().last().unwrap(), &(0, "monitor.disks".to_owned()));
}

#[tokio::test(flavor = "multi_thread")]
async fn agent_history_respects_cursor_and_lock_without_blocking_samples() {
    let (agented, collector) = on_agent(|_| {}).await;
    let past = history();
    agented.fake.push("monitor.history", ok(encode_history(past.now, past.epoch, &past.points)));
    assert_eq!(bounded(collector.past(1_765_000_005)).await.unwrap(), Some(past));
    assert_eq!(agented.fake.requests().last().unwrap(), "monitor.history 20\n{\"after\":1765000005}");
    assert_eq!(bounded(collector.sample()).await.unwrap(), expected());

    let asked = agented.fake.log().len();
    agented.env.manager.set_locked(true);
    let past = bounded(collector.past(0)).await;
    assert!(matches!(past, Err(CollectError::Manager(ManagerError::Locked))), "{past:?}");
    assert_eq!(agented.fake.log().len(), asked);
    assert_eq!(bounded(collector.sample()).await.unwrap(), expected());
    agented.env.manager.set_locked(false);
    let past = history();
    agented.fake.push("monitor.history", ok(encode_history(past.now, past.epoch, &past.points)));
    assert_eq!(bounded(collector.past(0)).await.unwrap(), Some(past));
}

#[tokio::test(flavor = "multi_thread")]
async fn past_is_none_for_other_sources() {
    let (env, _root, proc, answers) = sftp_answering(ServerConfig::default()).await;
    let (_terminal, line) = open(&env, 1).await.unwrap();
    let collector = bounded(env.manager.collector_in(line, &proc)).await.unwrap();
    assert_eq!(collector.source(), Source::Sftp);
    assert_eq!(bounded(collector.past(0)).await.unwrap(), None);
    let collector = answered(&env, &answers, line).await;
    assert_eq!(bounded(collector.past(0)).await.unwrap(), None);
}

async fn asked_history(agented: &Agented) {
    let mut log = agented.fake.requests.subscribe();
    let asked = |log: &Vec<(usize, String)>| log.iter().any(|(_, request)| request.starts_with("monitor.history"));
    bounded(log.wait_for(asked)).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_history_request_does_not_hold_back_samples() {
    let (agented, collector) = on_agent(|_| {}).await;
    let (gate, held) = watch::channel(false);
    let past = history();
    agented.fake.push(
        "monitor.history",
        [vec![Step::Gate(held)], ok(encode_history(past.now, past.epoch, &past.points))].concat(),
    );
    let collector = Arc::new(collector);
    let asking = tokio::spawn({
        let collector = collector.clone();
        async move { collector.past(0).await }
    });
    asked_history(&agented).await;
    assert_eq!(bounded(collector.sample()).await.unwrap(), expected());
    assert_eq!(bounded(collector.disks()).await.unwrap(), Some(root_disk()));
    gate.send_replace(true);
    assert_eq!(bounded(asking).await.unwrap().unwrap(), Some(past));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_history_leaves_the_collectors_stream_alone() {
    let (agented, collector) = on_agent(|_| {}).await;
    let text = encode_history(history().now, history().epoch, &history().points).into_bytes();
    let cut = [Head::Ok(text.len() + 100).line().into_bytes(), text].concat();
    let failures = [
        ("monitor.history", ok("epoch 1\nnow 2\n")),
        ("monitor.history", refuse("unavailable")),
        ("monitor.history", vec![Step::Write(cut), Step::Close]),
        ("agent.status", [refuse("busy"), vec![Step::Close]].concat()),
    ];
    for (request, steps) in failures {
        agented.fake.push(request, steps);
        let past = bounded(collector.past(0)).await;
        assert!(past.as_ref().is_err_and(lost), "{past:?}");
        assert_eq!(bounded(collector.sample()).await.unwrap(), expected());
        assert_eq!(agented.fake.log().last().unwrap(), &(0, "monitor.reading".to_owned()));
    }
    agented.fake.push("monitor.history", vec![Step::Hang]);
    let mut log = agented.fake.requests.subscribe();
    let asked = log.borrow().len() + 2;
    let asking = collector.past(0);
    bounded(async {
        tokio::select! {
            past = asking => panic!("the history ended before it was cancelled: {past:?}"),
            received = log.wait_for(|log| log.len() == asked) => received.map(|_| ()).unwrap(),
        }
    })
    .await;
    assert_eq!(bounded(collector.sample()).await.unwrap(), expected());
    assert_eq!(agented.fake.log().last().unwrap(), &(0, "monitor.reading".to_owned()));
    let streams: Vec<usize> = agented
        .fake
        .log()
        .iter()
        .filter(|(_, request)| request == "monitor.reading")
        .map(|(at, _)| *at)
        .collect();
    assert!(streams.iter().all(|&at| at == 0), "{streams:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_collector_stepped_aside_is_paused() {
    let agented = agented(two(), |_| {}).await;
    let collector = agented.collector().await;
    assert_eq!(collector.source(), Source::Agent);
    released(&agented.env, agented.line).await;
    let _second = open(&agented.env, 2).await.unwrap();
    let third = open(&agented.env, 3).await;
    assert!(matches!(third, Err(ManagerError::Channel(ChannelError::Refused(_)))), "{:?}", third.err());
    let asked = agented.fake.requests().len();
    let sampled = bounded(collector.sample()).await;
    assert!(matches!(sampled, Err(CollectError::Paused)), "{sampled:?}");
    let past = bounded(collector.past(0)).await;
    assert!(matches!(past, Err(CollectError::Paused)), "{past:?}");
    assert_eq!(agented.fake.requests().len(), asked);
}

#[tokio::test(flavor = "multi_thread")]
async fn unsupported_listing_keeps_agent_signals() {
    let (agented, collector) = on_agent(|fake| {
        fake.push("process.list", refuse("unsupported"));
        fake.push("process.signal", ok("changed\n"));
    })
    .await;
    for _ in 0..2 {
        agented.answers.push(LISTING);
        assert_eq!(bounded(collector.processes()).await.unwrap(), listed());
    }
    agented.answers.push("ROKAN-KILL sent\n");
    assert_eq!(bounded(collector.signal(&target(), Signal::Term)).await.unwrap(), Signalled::Changed);
    assert_eq!(agented.answers.requests(), [sent(PROCESS_SCRIPT), sent(PROCESS_SCRIPT)]);
    assert!(agented.fake.requests()[3].starts_with("process.signal "));
}

#[tokio::test(flavor = "multi_thread")]
async fn agent_process_errors_do_not_reconnect_or_prevent_a_later_retry() {
    let (agented, collector) = on_agent(|fake| fake.push("process.list", refuse("request"))).await;
    assert!(matches!(bounded(collector.processes()).await, Err(CollectError::Unavailable)));
    assert!(agented.answers.requests().is_empty());
    assert_eq!(bounded(collector.sample()).await.unwrap(), expected());
    assert_eq!(agented.fake.requests(), ["agent.status", "monitor.reading", "process.list", "monitor.reading"]);

    agented.fake.push("process.list", refuse("unavailable"));
    agented.fake.push("process.list", ok(rokan_collect::encode_listing(&listed())));

    assert!(!matches!(bounded(collector.processes()).await, Err(CollectError::Unsupported) | Ok(_)));
    assert_eq!(bounded(collector.processes()).await.unwrap(), listed());
    assert!(agented.answers.requests().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn agent_signals_use_the_listed_identity_without_retry() {
    let (agented, collector) = on_agent(|fake| {
        fake.push(
            "process.list",
            ok("boot 100\nuptime 999\nspace 0\nprocesses 1\nprocess 42 1 501 S 2 8192 300 100 alice test test\\040cmd\n"),
        );
        fake.push("process.signal", ok("changed\n"));
        fake.push("process.signal", ok("invalid\n"));
    })
    .await;
    agented.answers.push("");
    let target = bounded(collector.processes()).await.unwrap().target(42).unwrap();
    assert_eq!(bounded(collector.signal(&target, Signal::Term)).await.unwrap(), Signalled::Changed);
    let body = r#"{"action":"term","pid":42,"started_ms":100,"boot":"100","space":0}"#;
    assert_eq!(agented.fake.requests()[3], format!("process.signal {}\n{body}", body.len()));
    assert!(bounded(collector.signal(&target, Signal::Kill)).await.is_err());
    assert!(agented.answers.requests().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_system_goes_over_exec_and_the_ping_over_the_transport() {
    let (agented, collector) = on_agent(|_| {}).await;
    agented
        .answers
        .push("\n==> kernel <==\n6.8.0-48-generic\n\n==> os-release <==\nPRETTY_NAME=\"Ubuntu 24.04 LTS\"\n\n==> end <==\n");
    let expected = System {
        distro_id: String::new(),
        os: "Ubuntu 24.04 LTS".into(),
        short: "Ubuntu 24.04 LTS".into(),
        kernel: "6.8.0-48-generic".into(),
    };
    assert_eq!(bounded(collector.system()).await.unwrap(), expected);
    assert_eq!(agented.answers.requests(), [sent(SYSTEM_SCRIPT)]);
    assert!(bounded(collector.ping()).await.unwrap() < DEADLINE);
    assert_eq!(agented.answers.requests().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn agent_receives_network_benchmarks() {
    use rokan_bench::{Item, Spec};

    let agent = agented(ServerConfig::default(), |fake| {
        fake.push("bench.start", ok("71"));
        fake.push("bench.start", ok("72"));
    })
    .await;
    let manager = &agent.env.manager;
    let mut spec = Spec {
        items: vec![Item::Cpu, Item::Net, Item::Disk],
        dir: "/tmp".into(),
    };
    assert_eq!(bounded(manager.bench_start(agent.line, spec.clone())).await, Ok(71));
    assert_eq!(
        agent.fake.requests()[1],
        "bench.start 43\n{\"items\":[\"cpu\",\"net\",\"disk\"],\"dir\":\"/tmp\"}"
    );
    spec.items = vec![Item::Net];
    assert_eq!(bounded(manager.bench_start(agent.line, spec)).await, Ok(72));
    assert_eq!(
        &agent.fake.requests()[2..],
        ["agent.status", "bench.start 30\n{\"items\":[\"net\"],\"dir\":\"/tmp\"}"]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn bench_rejects_a_foreign_protocol() {
    use crate::ssh::BenchFault;
    let agent = agented(ServerConfig::default(), |fake| {
        for _ in 0..3 {
            fake.push("agent.status", ok(status(PROTOCOL + 1)));
        }
    })
    .await;
    let manager = &agent.env.manager;
    let spec = rokan_bench::Spec {
        items: vec![rokan_bench::Item::Cpu],
        dir: Default::default(),
    };
    assert_eq!(bounded(manager.bench_start(agent.line, spec)).await, Err(BenchFault::Outdated));
    assert_eq!(bounded(manager.bench_status(agent.line, 71)).await, Err(BenchFault::Outdated));
    assert_eq!(bounded(manager.bench_cancel(agent.line, 71)).await, Err(BenchFault::Outdated));
    assert_eq!(agent.fake.requests(), ["agent.status", "agent.status", "agent.status"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn bench_distinguishes_a_broken_handshake_from_a_missing_agent() {
    use crate::ssh::{BenchFault, BenchState};
    let agent = agented(ServerConfig::default(), |fake| {
        fake.push("agent.status", ok("invalid\n"));
        fake.push("bench.status", ok("running\nprogress cpu NaN\n"));
        fake.push("bench.status", ok("failed worker\n"));
        fake.push("bench.cancel", ok(""));
    })
    .await;
    let manager = &agent.env.manager;
    for _ in 0..2 {
        assert!(matches!(bounded(manager.bench_status(agent.line, 71)).await, Err(BenchFault::Link(_))));
    }
    assert_eq!(bounded(manager.bench_status(agent.line, 71)).await, Ok(BenchState::Failed("worker".into())));
    assert_eq!(bounded(manager.bench_cancel(agent.line, 71)).await, Ok(()));
}

#[tokio::test(flavor = "multi_thread")]
async fn bench_cancel_bypasses_a_partial_status_frame() {
    let agent = agented(ServerConfig::default(), |fake| {
        fake.push("bench.start", ok("71"));
        fake.push("bench.status", vec![Step::Write(b"ok 20\nrun".to_vec()), Step::Hang]);
        fake.push("bench.cancel", ok(""));
    })
    .await;
    let spec = rokan_bench::Spec {
        items: vec![rokan_bench::Item::Cpu],
        dir: Default::default(),
    };
    let mut run = bounded(agent.env.manager.bench_run(agent.line, spec)).await.unwrap();
    let mut log = agent.fake.requests.subscribe();
    tokio::select! {
        _ = log.wait_for(|list| list.iter().any(|(_, req)| req.starts_with("bench.status"))) => {}
        reply = run.status() => panic!("{reply:?}"),
    }
    tokio::time::timeout(Duration::from_secs(1), run.cancel()).await.unwrap().unwrap();
    let requests = agent.fake.log();
    let channel = |name: &str| requests.iter().find(|(_, req)| req.starts_with(name)).unwrap().0;
    assert_ne!(channel("bench.status"), channel("bench.cancel"));
}

#[tokio::test(flavor = "multi_thread")]
async fn bench_run_keeps_only_the_admitted_links_while_locked() {
    use crate::ssh::BenchState;
    let agent = agented(ServerConfig::default(), |fake| {
        fake.push("bench.start", ok("71"));
        fake.push("bench.status", ok("running\nprogress cpu 0.5\n"));
        fake.push("bench.cancel", ok(""));
    })
    .await;
    let manager = &agent.env.manager;
    let spec = rokan_bench::Spec {
        items: vec![rokan_bench::Item::Cpu],
        dir: Default::default(),
    };
    let mut run = bounded(manager.bench_run(agent.line, spec.clone())).await.unwrap();
    manager.set_locked(true);
    assert!(bounded(manager.bench_run(agent.line, spec)).await.is_err());
    assert!(matches!(bounded(run.status()).await, Ok(BenchState::Running(_))));
    bounded(run.cancel()).await.unwrap();
    let requests = agent.fake.log();
    assert_eq!(requests.len(), 5);
    assert_eq!(requests[3].1, "bench.status 9\n{\"id\":71}");
    assert_eq!(requests[4].1, "bench.cancel 9\n{\"id\":71}");
    assert_eq!(requests[3].0, requests[1].0);
    assert_eq!(requests[4].0, requests[0].0);
}

#[tokio::test(flavor = "multi_thread")]
async fn windows_without_an_agent_tries_nothing_else() {
    let (env, _root, proc, answers) = sftp_answering(windows(ServerConfig::default())).await;
    let (_terminal, line) = open(&env, 1).await.unwrap();
    let refused = bounded(env.manager.collector_in(line, &proc)).await;
    assert!(matches!(refused, Err(CollectError::Unsupported)));
    let route = Route(env.manager.route(env.id).await.unwrap().key);
    let sampled = bounded(env.manager.sample_once(env.id, &route)).await;
    assert!(matches!(sampled, Err(CollectError::Manager(error)) if error.needs_agent()));
    let listed = bounded(env.manager.services(env.id, Mode::Unattended)).await;
    assert!(listed.is_err_and(|error| error.needs_agent()));
    assert!(env.server.sftp().ops().is_empty() && env.server.sftp().reads().is_empty());
    assert!(answers.requests().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_windows_agent_that_does_not_answer_now_is_not_missing() {
    for (request, steps, paused) in [
        ("monitor.reading", refuse("busy"), true),
        ("monitor.reading", vec![Step::Hang], true),
        ("agent.status", ok("nonsense"), true),
        ("agent.status", ok(status(PROTOCOL + 1)), false),
    ] {
        let case = format!("{request} {paused}");
        let agented = agented(windows(ServerConfig::default()), |fake| fake.push(request, steps)).await;
        let found = bounded(agented.env.manager.collector_in(agented.line, &agented.proc)).await;
        let right = match found {
            Err(CollectError::Paused) => paused,
            Err(CollectError::Unsupported) => !paused,
            _ => false,
        };
        assert!(right, "{case}");
        assert!(agented.answers.requests().is_empty(), "{case}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_full_windows_server_does_not_need_the_agent() {
    let config = windows(ServerConfig {
        max_sessions: Some(1),
        ..ServerConfig::default()
    });
    let (env, _root, proc, _) = sftp_answering(config).await;
    let (_terminal, line) = open(&env, 1).await.unwrap();
    let listed = bounded(env.manager.services(env.id, Mode::Unattended)).await;
    assert!(!listed.unwrap_err().needs_agent());
    let route = Route(env.manager.route(env.id).await.unwrap().key);
    let sampled = bounded(env.manager.sample_once(env.id, &route)).await;
    assert!(matches!(sampled, Err(CollectError::Paused)));
    assert!(matches!(bounded(env.manager.collector_in(line, &proc)).await, Err(CollectError::Paused)));
}

#[tokio::test(flavor = "multi_thread")]
async fn windows_services_come_from_the_agent() {
    use rokan_collect::manage::{ManageError, ManageReply, Scope, Service};
    let service = Service {
        scope: Scope::System,
        unit: "Spooler".into(),
        active: "active".into(),
        sub: "running".into(),
        unit_file_state: "enabled".into(),
        description: "Print Spooler".into(),
    };
    let agented = agented(windows(ServerConfig::default()), |fake| {
        let list = |truncated| ManageReply::Data {
            data: vec![service.clone()],
            truncated,
        };
        fake.push("manage.service_list", ok(list(false).encode().unwrap()));
        fake.push("manage.service_list", refuse("denied"));
        fake.push("manage.service_list", refuse("busy"));
        fake.push("manage.service_list", refuse("unavailable"));
        fake.push("manage.service_list", ok(ManageReply::<()>::Error(ManageError::Busy).encode().unwrap()));
        fake.push("manage.service_list", ok(list(true).encode().unwrap()));
    })
    .await;
    let list = || bounded(agented.env.manager.services(agented.env.id, Mode::Unattended));
    let services = list().await.unwrap();
    assert_eq!(services.len(), 1);
    let service = &services[0];
    assert_eq!(
        (&*service.unit, &*service.load, &*service.active, &*service.sub, &*service.description),
        ("Spooler", "", "active", "running", "Print Spooler")
    );
    assert!(list().await.unwrap_err().needs_agent());
    for _ in 0..3 {
        let refused = list().await.unwrap_err();
        assert!(
            matches!(&refused, ManagerError::Channel(ChannelError::Rejected(_))) && !refused.needs_agent(),
            "{refused:?}"
        );
    }
    assert!(matches!(list().await, Err(ManagerError::CommandLimit(CommandLimit::Output))));
    assert!(agented.answers.requests().is_empty());
}

fn shot(change: impl FnOnce(&mut serde_json::Value)) -> String {
    let monitor =
        |number: i32| serde_json::json!({"number": number, "x": number * 1920, "y": 0, "width": 1920, "height": 1080, "scale": 150, "primary": number == 0});
    let mut reply = serde_json::json!({
        "state": "picture", "id": "0123456789abcdef", "width": 640, "height": 360, "jpeg": "/9j/", "user": "Zoe", "monitors": [monitor(0), monitor(1)]
    });
    change(&mut reply);
    reply.to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn desktop_pictures_share_one_channel() {
    use crate::ssh::{ManageFault, Preview};
    use rokan_collect::desktop::NoPicture;
    let agented = agented(windows(ServerConfig::default()), |fake| {
        fake.push("desktop.picture", ok(shot(|_| {})));
        fake.push("desktop.picture", ok(r#"{"state":"same"}"#));
        fake.push("desktop.picture", ok(r#"{"state":"none","reason":"locked"}"#));
        for word in ["unsupported", "unavailable", "busy"] {
            fake.push("desktop.picture", refuse(word));
        }
    })
    .await;
    let mut desktop = bounded(agented.env.manager.desktop(agented.line)).await.unwrap();
    let Preview::Picture(first) = bounded(desktop.picture(1, "")).await.unwrap() else {
        panic!("no picture");
    };
    assert_eq!(
        (first.width, first.height, first.user.as_str(), &first.jpeg[..]),
        (640, 360, "Zoe", &[0xff, 0xd8, 0xff][..])
    );
    assert_eq!(
        first.monitors.iter().map(|monitor| (monitor.number, monitor.primary)).collect::<Vec<_>>(),
        [(0, true), (1, false)]
    );
    assert_eq!(bounded(desktop.picture(0, &first.id)).await, Ok(Preview::Same));
    assert_eq!(bounded(desktop.picture(0, &first.id)).await, Ok(Preview::None(NoPicture::Locked)));
    for fault in [ManageFault::Invalid, ManageFault::Unavailable, ManageFault::Busy] {
        assert_eq!(bounded(desktop.picture(0, "")).await, Err(fault));
    }
    let log = agented.fake.log();
    let asked: Vec<_> = log.iter().filter(|(_, request)| request.starts_with("desktop.")).collect();
    assert_eq!(asked[0].1, "desktop.picture 24\n{\"monitor\":1,\"known\":\"\"}");
    assert_eq!(asked[1].1, "desktop.picture 40\n{\"monitor\":0,\"known\":\"0123456789abcdef\"}");
    assert!(asked.len() == 6 && asked.iter().all(|(connection, _)| *connection == asked[0].0), "{log:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_bad_desktop_picture_or_a_lost_channel_is_a_timeout() {
    use crate::ssh::ManageFault;
    use base64::Engine as _;
    let base64 = |bytes: &[u8]| base64::engine::general_purpose::STANDARD.encode(bytes);
    let mut large = vec![0; (1 << 20) + 1];
    large[..2].copy_from_slice(&[0xff, 0xd8]);
    let bad = [
        ("jpeg", "not base64".into()),
        ("jpeg", base64(b"GIF89a").into()),
        ("jpeg", base64(&large).into()),
        ("jpeg", "".into()),
        ("width", 0.into()),
        ("height", 8193.into()),
        ("monitors", serde_json::json!([])),
        ("monitors", 1.into()),
    ];
    let count = bad.len();
    let agented = agented(windows(ServerConfig::default()), |fake| {
        for (field, value) in bad {
            fake.push("desktop.picture", ok(shot(|reply| reply[field] = value)));
        }
        fake.push("desktop.picture", vec![Step::Close]);
    })
    .await;
    let mut desktop = bounded(agented.env.manager.desktop(agented.line)).await.unwrap();
    for at in 0..=count {
        assert_eq!(bounded(desktop.picture(0, "")).await, Err(ManageFault::Timeout), "{at}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn desktop_preview_settings_round_trip() {
    let agented = agented(windows(ServerConfig::default()), |fake| {
        fake.push("desktop.settings", ok(r#"{"preview":false,"stopped_at":1765000000}"#));
        fake.push("desktop.set", ok(r#"{"preview":true,"stopped_at":null}"#));
        fake.push("desktop.allow", ok(r#"{"preview":true,"stopped_at":null,"ai":true,"ai_stopped_at":null}"#));
    })
    .await;
    let manager = &agented.env.manager;
    let settings = bounded(manager.desktop_settings(agented.line)).await.unwrap();
    assert_eq!((settings.preview, settings.stopped_at), (false, Some(1_765_000_000)));
    let settings = bounded(manager.set_desktop_preview(agented.line, true)).await.unwrap();
    assert_eq!((settings.preview, settings.stopped_at), (true, None));
    assert!(!settings.ai && bounded(manager.allow_desktop_use(agented.line, true)).await.unwrap().ai);
    assert!(agented.fake.requests().contains(&"desktop.allow 11\n{\"on\":true}".to_owned()));
    assert!(agented.fake.requests().contains(&"desktop.set 16\n{\"preview\":true}".to_owned()));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_desktop_line_tells_faults_apart() {
    use crate::ssh::{Route, UseFault};
    use rokan_collect::desktop::{Action, DesktopUse, UseReply};
    let words = [
        ("unsupported", UseFault::NeedsAgent),
        ("unavailable", UseFault::NoDesktop),
        ("invalid", UseFault::Invalid),
        ("large", UseFault::TooLarge),
        ("timeout", UseFault::Timeout),
        ("busy", UseFault::Failed),
    ];
    let agented = agented(windows(ServerConfig::default()), |fake| {
        fake.push("desktop.use", ok(r#"{"state":"waiting","ahead":1,"holder":null}"#));
        for (word, _) in words {
            fake.push("desktop.use", refuse(word));
        }
        fake.push("desktop.use", vec![Step::Close]);
        for (ai, stopped) in [("true", "null"), ("false", "null"), ("true", "1765000000")] {
            let settings = format!(r#"{{"preview":true,"stopped_at":null,"ai":{ai},"ai_stopped_at":{stopped}}}"#);
            fake.push("desktop.settings", ok(settings));
        }
    })
    .await;
    let manager = &agented.env.manager;
    let route = Route(manager.route(agented.env.id).await.unwrap().key);
    let mut line = bounded(manager.desktop_line(agented.env.id, &route)).await.unwrap();
    let request = DesktopUse {
        owner: "a".into(),
        name: "b".into(),
        action: Action::Status,
    };
    assert_eq!(bounded(line.send(&request)).await, Ok(UseReply::Waiting { ahead: 1, holder: None }));
    for (word, fault) in words {
        assert_eq!(bounded(line.send(&request)).await, Err(fault), "{word}");
    }
    for allowed in [true, false, false] {
        assert_eq!(bounded(line.keep()).await, Ok(allowed));
    }
    assert_eq!(bounded(line.send(&request)).await, Err(UseFault::Lost));
    let log = agented.fake.log();
    let (first, body) = log.iter().find(|(_, request)| request.starts_with("desktop.use ")).unwrap();
    assert_eq!(body, "desktop.use 49\n{\"owner\":\"a\",\"name\":\"b\",\"action\":{\"do\":\"status\"}}");
    assert!(log.iter().filter(|(connection, _)| connection == first).count() == 12, "{log:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_desktop_line_needs_windows_and_its_agent() {
    use crate::ssh::Route;
    let agented = agented(ServerConfig::default(), |_| {}).await;
    let manager = &agented.env.manager;
    let route = Route(manager.route(agented.env.id).await.unwrap().key);
    let refused = bounded(manager.desktop_line(agented.env.id, &route)).await.err().unwrap();
    assert!(refused.is_unsupported() && agented.fake.requests().is_empty());

    let (env, _root, _, _) = sftp_answering(windows(ServerConfig::default())).await;
    let route = Route(env.manager.route(env.id).await.unwrap().key);
    let _terminal = open(&env, 1).await.unwrap();
    assert!(bounded(env.manager.desktop_line(env.id, &route)).await.err().unwrap().needs_agent());
}

#[test]
fn desktop_shots_print_neither_the_picture_nor_the_user() {
    let shot = crate::ssh::Shot {
        id: "0123456789abcdef".into(),
        width: 640,
        height: 360,
        user: "Zoe".into(),
        monitors: vec![],
        jpeg: [0xff, 0xd8, 0xff].into(),
    };
    assert_eq!(format!("{shot:?}"), "Shot { width: 640, height: 360, .. }");
}
