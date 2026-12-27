//! Run the agent against proc fixtures with a cleared environment and guarded child processes.
//! Wait for a valid status to establish readiness. On macOS a peer close can make timeout setup
//! fail with EINVAL even though reads no longer block.

use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::thread::{self, sleep};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rokan_agent::{Ring, STEP};
use rokan_collect::{AGENT_VERSION, Head, Memory, Point, Status, Summary, decode_filesystems, decode_history, decode_status};
use tempfile::TempDir;

const WAIT: Duration = Duration::from_secs(10);

struct Process(Child);

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Process {
    fn finish(&mut self) -> (ExitStatus, String, String) {
        let started = Instant::now();
        let status = loop {
            if let Some(status) = self.0.try_wait().unwrap() {
                break status;
            }
            assert!(started.elapsed() < WAIT, "the process did not exit");
            sleep(Duration::from_millis(10));
        };
        let mut output = [String::new(), String::new()];
        if let Some(mut stdout) = self.0.stdout.take() {
            stdout.read_to_string(&mut output[0]).unwrap();
        }
        if let Some(mut stderr) = self.0.stderr.take() {
            stderr.read_to_string(&mut output[1]).unwrap();
        }
        let [stdout, stderr] = output;
        (status, stdout, stderr)
    }
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs()
}

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/proc")
}

fn directory() -> TempDir {
    let dir = tempfile::Builder::new().prefix("rka").tempdir().unwrap();
    let data = dir.path().join("data");
    fs::create_dir(&data).unwrap();
    fs::set_permissions(&data, fs::Permissions::from_mode(0o700)).unwrap();
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o755)).unwrap();
    dir
}

fn command(args: &[&Path]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_rokan-agent"));
    command
        .env_clear()
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

fn spawn(args: &[&Path]) -> Process {
    Process(command(args).spawn().unwrap())
}

fn start(dir: &Path) -> Process {
    spawn(&[Path::new("run"), dir, &fixtures()])
}

fn started(dir: &Path) -> (Process, Status) {
    let mut agent = start(dir);
    let status = up(dir, Some(&mut agent));
    (agent, status)
}

fn up(dir: &Path, mut agent: Option<&mut Process>) -> Status {
    let started = Instant::now();
    loop {
        if let Some(status) = status(dir) {
            return status;
        }
        if let Some(agent) = agent.as_deref_mut()
            && agent.0.try_wait().unwrap().is_some()
        {
            panic!("the agent exited: {:?}", agent.finish());
        }
        assert!(started.elapsed() < WAIT, "the agent never answered status");
        sleep(Duration::from_millis(20));
    }
}

fn status(dir: &Path) -> Option<Status> {
    let mut stream = UnixStream::connect(dir.join("agent.sock")).ok()?;
    stream.set_read_timeout(Some(WAIT)).ok()?;
    let (head, body) = try_ask(&mut stream, b"agent.status 0\n")?;
    (head == Head::Ok(body.len()))
        .then(|| decode_status(std::str::from_utf8(&body).ok()?))
        .flatten()
}

fn connect(dir: &Path) -> UnixStream {
    let stream = UnixStream::connect(dir.join("agent.sock")).unwrap();
    for set in [UnixStream::set_read_timeout, UnixStream::set_write_timeout] {
        if let Err(error) = set(&stream, Some(WAIT)) {
            assert_eq!(error.kind(), ErrorKind::InvalidInput);
        }
    }
    stream
}

fn try_ask(stream: &mut UnixStream, request: &[u8]) -> Option<(Head, Vec<u8>)> {
    stream.write_all(request).ok()?;
    let mut line = Vec::new();
    let mut byte = [0];
    loop {
        stream.read_exact(&mut byte).ok()?;
        if byte[0] == b'\n' {
            break;
        }
        line.push(byte[0]);
    }
    let head = Head::parse(&line)?;
    let mut body = vec![0; if let Head::Ok(length) = head { length } else { 0 }];
    stream.read_exact(&mut body).ok()?;
    Some((head, body))
}

fn ask(stream: &mut UnixStream, request: &[u8]) -> (Head, String) {
    let (head, body) = try_ask(stream, request).unwrap();
    (head, String::from_utf8(body).unwrap())
}

fn special(at: u64) -> Point {
    Point {
        at,
        summary: Summary {
            cpu: Some(777),
            memory: Some(1),
            swap: None,
            load: Some(31337),
            rx: Some(u64::MAX),
            tx: Some(0),
            read: None,
            written: Some(42),
        },
    }
}

mod access {
    use super::*;

    #[test]
    fn status_exit_codes() {
        let dir = directory();
        let (code, stdout, _) = spawn(&[Path::new("status"), dir.path()]).finish();
        assert_eq!(code.code(), Some(1));
        assert_eq!(stdout, "");

        let listener = UnixListener::bind(dir.path().join("agent.sock")).unwrap();
        let denied = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream.write_all(b"error denied\n").unwrap();
        });
        let (code, stdout, _) = spawn(&[Path::new("status"), dir.path()]).finish();
        denied.join().unwrap();
        assert_eq!(code.code(), Some(3));
        assert!(stdout.is_empty());

        let (_agent, status) = started(dir.path());
        let (code, stdout, stderr) = spawn(&[Path::new("status"), dir.path()]).finish();
        assert!(code.success(), "{stderr}");
        let printed = decode_status(&stdout).unwrap();
        assert_eq!(
            stdout,
            format!("protocol 1\nversion {AGENT_VERSION}\nnow {}\nepoch {}\nstep 10\n", printed.now, status.epoch)
        );
    }

    #[test]
    fn system_layout() {
        let layout = rokan_agent::Layout::system();
        assert_eq!(layout.data(), Path::new("/opt/rokan-agent/data"));
        assert_eq!(layout.socket(), Path::new("/opt/rokan-agent/agent.sock"));
        assert_eq!(layout.users(), Path::new("/opt/rokan-agent/users"));
        assert_eq!(layout.program(), Path::new("/opt/rokan-agent/bin/rokan-agent"));
    }

    #[test]
    fn socket_is_world_connectable_and_data_is_private() {
        let dir = directory();
        fs::remove_dir(dir.path().join("data")).unwrap();
        let _agent = started(dir.path());
        let mode = |name: &str| fs::metadata(dir.path().join(name)).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode("agent.sock"), 0o666);
        assert_eq!(mode("data"), 0o700);
        for name in ["lock", "history"] {
            assert_eq!(mode(&format!("data/{name}")), 0o600);
            assert!(!dir.path().join(name).exists());
        }
    }

    #[test]
    fn writable_root_and_linked_data_are_refused_before_opening_the_lock() {
        let dir = directory();
        let root = dir.path();
        fs::set_permissions(root, fs::Permissions::from_mode(0o775)).unwrap();
        assert_eq!(start(root).finish().0.code(), Some(1));
        assert!(!root.join("data/lock").exists());

        fs::set_permissions(root, fs::Permissions::from_mode(0o755)).unwrap();
        fs::rename(root.join("data"), root.join("target")).unwrap();
        std::os::unix::fs::symlink("target", root.join("data")).unwrap();
        assert_eq!(start(root).finish().0.code(), Some(1));
        assert!(!root.join("target/lock").exists());
    }

    #[test]
    fn history_of_another_format_is_recreated() {
        let dir = directory();
        let history = dir.path().join("data/history");
        let clock = now();
        let old = special(clock - clock % STEP - 3600);
        let ring = Ring::open(&history, clock).unwrap();
        ring.write(&old).unwrap();
        drop(ring);
        let mut bytes = fs::read(&history).unwrap();
        bytes[..8].copy_from_slice(b"RKNAGNT0");
        fs::write(&history, bytes).unwrap();
        let _agent = started(dir.path());
        assert_eq!(&fs::read(&history).unwrap()[..8], b"RKNAGNT1");
        let (_, body) = ask(&mut connect(dir.path()), b"monitor.history 11\n{\"after\":0}");
        let past = decode_history(&body).unwrap();
        assert!(!past.points.is_empty());
        assert!(!past.points.contains(&old));
    }
}

#[test]
fn status_reading_disks_and_history_answer() {
    let dir = directory();
    let before = now();
    let _agent = started(dir.path());
    let mut stream = connect(dir.path());

    let (head, body) = ask(&mut stream, b"agent.status 0\n");
    assert_eq!(head, Head::Ok(body.len()));
    let status = decode_status(&body).unwrap();
    assert_eq!((status.protocol, status.step, status.version.as_str()), (1, 10, AGENT_VERSION));
    assert!(before <= status.now && status.now <= now());

    let (_, body) = ask(&mut stream, b"monitor.reading 0\n");
    let read = rokan_collect::decode_reading(&body).unwrap();
    assert_eq!(
        read.memory,
        Some(Memory {
            total: 2_048_000_000,
            available: 1_536_000_000,
            swap_total: 1_073_737_728,
            swap_free: 966_365_184,
        })
    );
    assert_eq!(read.load, Some([0.42, 0.31, 0.27]));

    let (_, body) = ask(&mut stream, b"monitor.disks 0\n");
    assert!(
        decode_filesystems(&body)
            .iter()
            .any(|filesystem| filesystem.path == "/" && filesystem.total > 0)
    );

    let (_, body) = ask(&mut stream, b"monitor.history 11\n{\"after\":0}");
    let past = decode_history(&body).unwrap();
    assert!(!past.points.is_empty());
    assert!(past.points.iter().all(|point| point.at % 10 == 0 && point.at <= past.now));
    assert_eq!(past.epoch, status.epoch);
    assert_eq!(past.points[0].summary.memory, Some(250));
}

#[test]
fn a_second_agent_leaves_the_first_serving() {
    let dir = directory();
    let (_first, status) = started(dir.path());
    let (code, _, stderr) = start(dir.path()).finish();
    assert!(code.success());
    assert!(stderr.contains("already running"), "{stderr}");
    assert_eq!(up(dir.path(), None).epoch, status.epoch);
}

#[test]
fn two_agents_started_together_leave_one_serving() {
    let dir = directory();
    let history = dir.path().join("data/history");
    fs::write(&history, b"not a history").unwrap();
    let mut agents = [start(dir.path()), start(dir.path())];
    let started = Instant::now();
    let exited = loop {
        let exited: Vec<usize> = (0..2).filter(|&i| agents[i].0.try_wait().unwrap().is_some()).collect();
        if !exited.is_empty() {
            break exited;
        }
        assert!(started.elapsed() < WAIT, "neither agent exited");
        sleep(Duration::from_millis(10));
    };
    assert_eq!(exited.len(), 1);
    let (code, _, stderr) = agents[exited[0]].finish();
    assert!(code.success());
    assert!(stderr.contains("already running"), "{stderr}");
    up(dir.path(), None);
    assert!(agents[1 - exited[0]].0.try_wait().unwrap().is_none());
    let content = fs::read(&history).unwrap();
    assert_eq!(content.len(), 483_904);
    assert_eq!(&content[..8], b"RKNAGNT1");
}

#[test]
fn a_killed_agent_restarts_over_its_stale_socket_and_keeps_history() {
    let dir = directory();
    let clock = now();
    let hour_ago = clock - clock % STEP - 3600;
    let ring = Ring::open(&dir.path().join("data/history"), clock).unwrap();
    ring.write(&special(hour_ago)).unwrap();
    let epoch = ring.epoch();
    drop(ring);

    let (agent, status) = started(dir.path());
    assert_eq!(status.epoch, epoch);
    drop(agent);
    assert!(dir.path().join("agent.sock").exists());

    let (_agent, status) = started(dir.path());
    assert_eq!(status.epoch, epoch);
    let (_, body) = ask(&mut connect(dir.path()), b"monitor.history 11\n{\"after\":0}");
    let past = decode_history(&body).unwrap();
    assert_eq!(past.epoch, epoch);
    assert!(past.points.contains(&special(hour_ago)));
}

#[test]
fn a_history_that_cannot_be_written_does_not_keep_the_agent_from_starting() {
    use std::os::unix::process::CommandExt;

    let dir = directory();
    Ring::<Point>::open(&dir.path().join("data/history"), now()).unwrap();
    let mut command = command(&[Path::new("run"), dir.path(), &fixtures()]);
    unsafe {
        command.pre_exec(|| {
            libc::signal(libc::SIGXFSZ, libc::SIG_IGN);
            let limit = libc::rlimit { rlim_cur: 1, rlim_max: 1 };
            if libc::setrlimit(libc::RLIMIT_FSIZE, &limit) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut agent = Process(command.spawn().unwrap());
    up(dir.path(), Some(&mut agent));
    agent.0.kill().unwrap();
    let (_, _, stderr) = agent.finish();
    assert!(stderr.contains("rokan-agent: history: "), "{stderr}");
}

#[test]
fn a_data_directory_open_to_others_is_refused() {
    let dir = directory();
    fs::set_permissions(dir.path().join("data"), fs::Permissions::from_mode(0o755)).unwrap();
    let (code, _, stderr) = start(dir.path()).finish();
    assert_eq!(code.code(), Some(1));
    assert!(!stderr.is_empty());
    assert!(!dir.path().join("data/lock").exists());
}

#[test]
fn run_without_its_directory_fails() {
    let dir = directory();
    let (code, _, stderr) = start(&dir.path().join("missing")).finish();
    assert_eq!(code.code(), Some(1));
    assert!(!stderr.is_empty());
}

#[test]
fn a_wrong_usage_exits_with_2() {
    let dir = directory();
    let dir = dir.path();
    let usages: [&[&Path]; 9] = [
        &[],
        &[Path::new("bogus")],
        &[Path::new("residency"), Path::new("system"), dir],
        &[Path::new("run"), dir, dir, dir],
        &[Path::new("connect"), dir, dir],
        &[Path::new("status"), dir, dir],
        &[Path::new("stop"), dir, dir],
        &[Path::new("version"), dir],
        &[Path::new("RUN"), dir],
    ];
    for args in usages {
        let (code, stdout, _) = spawn(args).finish();
        assert_eq!(code.code(), Some(2), "{args:?}");
        assert_eq!(stdout, "");
    }
}

#[test]
fn version_prints_the_version() {
    let (code, stdout, _) = spawn(&[Path::new("version")]).finish();
    assert!(code.success());
    assert_eq!(stdout, format!("{AGENT_VERSION}\n"));
}

#[test]
fn connect_bridges_both_ways() {
    let dir = directory();
    let _agent = started(dir.path());
    let (head, body) = ask(&mut connect(dir.path()), b"agent.status 0\n");

    let mut bridge = spawn(&[Path::new("connect"), dir.path()]);
    let mut stdin = bridge.0.stdin.take().unwrap();
    stdin.write_all(b"agent.status 0\n").unwrap();
    drop(stdin);
    let (code, stdout, _) = bridge.finish();
    assert!(code.success());
    assert_eq!(stdout.len(), head.line().len() + body.len());
    assert!(stdout.starts_with(&head.line()));
    assert!(decode_status(&stdout[head.line().len()..]).is_some());
}

#[test]
fn connect_ends_when_the_agent_goes() {
    let dir = directory();
    let (agent, _) = started(dir.path());
    let mut bridge = spawn(&[Path::new("connect"), dir.path()]);
    bridge.0.stdin.as_mut().unwrap().write_all(b"agent.status 0\n").unwrap();
    let mut stdout = bridge.0.stdout.take().unwrap();
    let (sender, chunks) = mpsc::channel();
    thread::spawn(move || {
        let mut chunk = [0; 256];
        while let Ok(read @ 1..) = stdout.read(&mut chunk) {
            if sender.send(chunk[..read].to_vec()).is_err() {
                break;
            }
        }
    });
    let mut reply = Vec::new();
    while !reply.ends_with(b"step 10\n") {
        reply.extend(chunks.recv_timeout(WAIT).unwrap());
    }
    drop(agent);
    let (code, _, _) = bridge.finish();
    assert!(code.success());
}

#[test]
fn connect_without_an_agent_fails() {
    let dir = directory();
    let (code, stdout, _) = spawn(&[Path::new("connect"), dir.path()]).finish();
    assert_eq!(code.code(), Some(1));
    assert_eq!(stdout, "");
}

#[test]
fn stop_ends_the_agent_and_frees_the_lock() {
    let dir = directory();
    let (mut agent, _) = started(dir.path());
    let (code, stdout, stderr) = spawn(&[Path::new("stop"), dir.path()]).finish();
    assert!(code.success(), "{stderr}");
    assert_eq!(stdout, "");
    let (code, _, _) = agent.finish();
    assert_eq!(code.code(), Some(0));
    started(dir.path());
}

#[test]
fn stop_without_an_agent_succeeds() {
    let dir = directory();
    let (code, stdout, stderr) = spawn(&[Path::new("stop"), dir.path()]).finish();
    assert!(code.success(), "{stderr}");
    assert_eq!(stdout, "");
    assert!(!dir.path().join("data/lock").exists());
}

#[test]
fn stop_fails_while_the_lock_is_held_by_something_that_does_not_answer() {
    let dir = directory();
    let lock = fs::File::create(dir.path().join("data/lock")).unwrap();
    assert_eq!(unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) }, 0);
    let started = Instant::now();
    let (code, stdout, stderr) = spawn(&[Path::new("stop"), dir.path()]).finish();
    assert_eq!(code.code(), Some(1));
    assert_eq!(stdout, "");
    assert!(!stderr.is_empty());
    assert!(started.elapsed() < Duration::from_secs(7));
}

#[test]
fn startup_removes_a_leftover_bench_dir() {
    let dir = directory();
    let bench = dir.path().join(".cache/rokan-bench");
    fs::create_dir_all(&bench).unwrap();
    fs::write(bench.join(".rokan-bench-123.tmp"), b"leftover").unwrap();
    fs::set_permissions(&bench, fs::Permissions::from_mode(0o700)).unwrap();
    fs::set_permissions(bench.join(".rokan-bench-123.tmp"), fs::Permissions::from_mode(0o600)).unwrap();
    let mut agent = Process(command(&[Path::new("run"), dir.path(), &fixtures()]).env("HOME", dir.path()).spawn().unwrap());
    up(dir.path(), Some(&mut agent));
    assert!(!bench.exists());
}

fn upgrade(root: &Path, version: &str, sum: &str) -> (Process, Head) {
    let bin = root.join("bin");
    fs::create_dir(&bin).unwrap();
    fs::write(bin.join("rokan-agent"), b"old").unwrap();
    let path = root.join("upload");
    fs::write(&path, format!("#!/bin/sh\necho {version}\n")).unwrap();
    let (agent, _) = started(root);
    let body = format!(r#"{{"sha256":"{sum}","path":"{}"}}"#, path.display());
    let frame = format!("agent.upgrade {}\n{body}", body.len());
    (agent, ask(&mut connect(root), frame.as_bytes()).0)
}

#[test]
fn upgrade_rejects_wrong_sum_and_keeps_running() {
    let dir = directory();
    let (_agent, head) = upgrade(dir.path(), "1.0.0", &"0".repeat(64));
    assert_eq!(head, Head::Error("sum".into()));
    assert!(status(dir.path()).is_some());
    assert_eq!(fs::read(dir.path().join("bin/rokan-agent")).unwrap(), b"old");
    assert!(!dir.path().join("bin/rokan-agent.new").exists());
}

#[test]
fn upgrade_rejects_older_version() {
    let dir = directory();
    let (_agent, head) = upgrade(dir.path(), "0.0.1", "92e3d3fd88b37f5df5a8b201cb63ac8e6853a58e3feaf4724c7b7c13233a6d29");
    assert_eq!(head, Head::Error("older".into()));
    assert_eq!(fs::read(dir.path().join("bin/rokan-agent")).unwrap(), b"old");
}

#[test]
fn upgrade_replaces_and_exits_nonzero() {
    let dir = directory();
    let (mut agent, head) = upgrade(dir.path(), "1.0.0", "dd03b29f31a58a7e943cbdc64fab61fe40e0ed5735930883d9ae4255ed68930f");
    assert_eq!(head, Head::Ok(0));
    assert_eq!(agent.finish().0.code(), Some(1));
    let program = dir.path().join("bin/rokan-agent");
    assert_eq!(fs::read(program.clone()).unwrap(), fs::read(dir.path().join("upload")).unwrap());
    assert_eq!(fs::metadata(program).unwrap().permissions().mode() & 0o777, 0o755);
}

mod firewall {
    use super::*;
    use rokan_collect::manage::{ManageReply, PendingChange};
    use std::os::unix::process::ExitStatusExt;

    #[test]
    fn recovery_precedes_history_open() {
        pending_at_exit(true);
    }

    #[test]
    fn sigterm_reverts_a_pending_change() {
        pending_at_exit(false);
    }

    fn pending_at_exit(crash: bool) {
        let dir = directory();
        let root = dir.path();
        for path in ["bin", "proc", "etc/ufw", "etc/default"] {
            fs::create_dir_all(root.join(path)).unwrap();
        }
        for name in ["user.rules", "user6.rules", "ufw.conf"] {
            fs::write(root.join("etc/ufw").join(name), "ENABLED=yes\n").unwrap();
        }
        fs::write(root.join("etc/default/ufw"), "DEFAULT_INPUT_POLICY=DROP\n").unwrap();
        let ufw = root.join("bin/ufw");
        fs::write(
            &ufw,
            r#"#!/bin/sh
case "$*" in
 status) echo 'Status: active' ;;
 "show added") exit 0 ;;
 disable) echo 'ENABLED=no' > "$PATH/../etc/ufw/ufw.conf" ;;
 reload) echo done > "$PATH/../reloaded" ;;
 *) exit 1 ;;
esac
"#,
        )
        .unwrap();
        fs::set_permissions(ufw, fs::Permissions::from_mode(0o700)).unwrap();
        let start = || Process(command(&["run", ".", "./proc"].map(Path::new)).current_dir(root).spawn().unwrap());
        let mut agent = start();
        up(root, Some(&mut agent));
        let body = r#"{"change":{"firewall":{"change":"disable"}},"force":false}"#;
        let (_, reply) = ask(&mut connect(root), format!("manage.guarded_apply {}\n{body}", body.len()).as_bytes());
        assert!(
            matches!(ManageReply::<PendingChange>::decode(reply.as_bytes()), Ok(ManageReply::Data { .. })),
            "{reply}"
        );
        assert_eq!(fs::read_to_string(root.join("etc/ufw/ufw.conf")).unwrap(), "ENABLED=no\n");
        if crash {
            agent.0.kill().unwrap();
            agent.finish();
            fs::remove_file(root.join("data/history")).unwrap();
            fs::create_dir(root.join("data/history")).unwrap();
            let mut next = start();
            assert!(!next.finish().0.success());
        } else {
            assert_eq!(unsafe { libc::kill(agent.0.id() as i32, libc::SIGTERM) }, 0);
            assert_eq!(agent.finish().0.signal(), Some(libc::SIGTERM));
        }
        assert!(root.join("reloaded").exists());
        assert_eq!(fs::read_to_string(root.join("etc/ufw/ufw.conf")).unwrap(), "ENABLED=yes\n");
        assert!(!root.join("data/firewall/pending.json").exists());
    }
}
