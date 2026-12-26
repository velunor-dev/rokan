//! Compare SSH throughput, fairness and connection time against OpenSSH in the
//! jump container via scripts/e2e.sh --bench. Alternate rounds without compression.
//! Measure echo latency from scheduled sends so missed slots cannot hide stalls.
//! Use a quiet window with other key connections gone to count sshd keepalive logs:
//! received traffic suppresses russh keepalives during the flood. Allow time for
//! the manager's idle timer to retire earlier connections before counting.
//! shortcut: transports of earlier rounds are left to that idle timer instead of being closed, so
//! a round may start while the previous one's connection is still up, upgrade to an explicit close
//! when leftovers start to weigh on the container's connection limits or skew a round.

use std::process::{ExitCode, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rokan_core::connections::{AuthRef, ConnectionDraft, ConnectionOptions};
use rokan_core::datadir::DataDir;
use rokan_core::keystore::MemoryKeyStore;
use rokan_core::ssh::{ConnectionManager, HostKeyPrompt, Mode, ReconnectPolicy, SessionEvent, Settings, UserPrompts};
use rokan_core::vault::open::{OpenOutcome, Vault};
use rokan_ssh::auth::KbdRequest;
use rokan_ssh::channel::{ChannelEvent, ChannelOwner, CloseReason, SessionChannel};
use rokan_ssh::transport::Timeouts;
use rokan_ssh::{BoxFuture, Endpoint};
use rokan_ssh_testkit::E2eEnv;
use rokan_term::palette::Palette;
use rokan_term::session::{TermSize, Terminal, outbound_channel};
use tokio::io::AsyncReadExt;
use tokio::runtime::Handle;
use tokio::sync::oneshot;
use tokio::time::{sleep_until, timeout, timeout_at};
use uuid::Uuid;
use zeroize::Zeroizing;

const USER: &str = "key";
const THROUGHPUT_BYTES: u64 = 268_435_456;
const THROUGHPUT_ROUNDS: usize = 5;
const THROUGHPUT_DEADLINE: Duration = Duration::from_secs(120);
const TICK: Duration = Duration::from_millis(20);
const ECHO_LIMIT: Duration = Duration::from_secs(1);
const FAIRNESS_RUN: Duration = Duration::from_secs(20);
const CONNECT_ROUNDS: usize = 10;
const CONNECT_DEADLINE: Duration = Duration::from_secs(30);
const STEP: Duration = Duration::from_secs(10);
const IDLE: Duration = Duration::from_secs(2);
const SETTLE: Duration = Duration::from_millis(500);
const KEEPALIVE_WINDOW: Duration = Duration::from_secs(3);
const KEEPALIVES: usize = 2;
const KEEPALIVE_LOG: &str = "rtype keepalive@openssh.com";
const TERM_SIZE: TermSize = TermSize {
    cols: 120,
    rows: 40,
    cell_width: 8,
    cell_height: 16,
};

type Result<T> = std::result::Result<T, String>;
type Cell = Arc<Mutex<Option<String>>>;

struct NoPrompts;

impl UserPrompts for NoPrompts {
    fn confirm_new_host_key<'a>(&'a self, _prompt: &'a HostKeyPrompt) -> BoxFuture<'a, bool> {
        Box::pin(async { false })
    }

    fn password<'a>(&'a self, _connection: Uuid, _user: &'a str) -> BoxFuture<'a, Option<Zeroizing<String>>> {
        Box::pin(async { None })
    }

    fn keyboard_interactive<'a>(&'a self, _connection: Uuid, _request: &'a KbdRequest) -> BoxFuture<'a, Option<Vec<Zeroizing<String>>>> {
        Box::pin(async { None })
    }

    fn banner(&self, _connection: Uuid, _hop: Uuid, _text: &str) {}
}

struct Bench {
    e2e: E2eEnv,
    vault: Arc<Mutex<Vault>>,
    connection: Uuid,
    settings: Settings,
    home: tempfile::TempDir,
    known_hosts: tempfile::NamedTempFile,
    _data: tempfile::TempDir,
}

struct Ended {
    bytes: u64,
    first: Option<Instant>,
    exit: Option<u32>,
    reason: CloseReason,
    at: Instant,
}

struct Fairness {
    samples: usize,
    failures: usize,
    missed: usize,
    p50: f64,
    p99: f64,
    max: f64,
    flood: String,
    survived: Result<()>,
}

impl Bench {
    fn new(e2e: E2eEnv) -> Result<Bench> {
        let data = tempfile::tempdir().map_err(text)?;
        let home = tempfile::tempdir().map_err(text)?;
        let opened = Vault::open(DataDir::open(data.path()).map_err(text)?, Arc::new(MemoryKeyStore::new())).map_err(text)?;
        let OpenOutcome::Ready(vault) = opened else {
            return Err("fresh vault not ready".to_owned());
        };
        let key = std::fs::read_to_string(&e2e.user_key).map_err(text)?;
        let key = vault.import_private_key("bench", &key, None).map_err(text)?;
        let draft = ConnectionDraft {
            name: "bench".to_owned(),
            host: e2e.host.clone(),
            port: e2e.port,
            user: USER.to_owned(),
            auth: vec![AuthRef::Key(key.id)],
            jump: vec![],
            proxy: None,
            known_hosts: None,
            group: None,
            notes: String::new(),
            incomplete: vec![],
            tags: vec![],
            favorite: false,
            options: ConnectionOptions {
                keepalive: 1,
                ..ConnectionOptions::default()
            },
        };
        let connection = vault.create_connection(draft).map_err(text)?.id;
        let endpoint = Endpoint {
            host: Endpoint::parse_host(&e2e.host).map_err(text)?,
            port: e2e.port,
        };
        vault.trust_host_key_if_unknown(&endpoint, &e2e.host_key).map_err(text)?;
        let known_hosts = tempfile::NamedTempFile::new().map_err(text)?;
        let line = format!("[{}]:{} {}\n", endpoint.host, endpoint.port, e2e.host_key.to_openssh().map_err(text)?);
        std::fs::write(known_hosts.path(), line).map_err(text)?;
        let settings = Settings {
            timeouts: Timeouts {
                idle: IDLE,
                ..Timeouts::default()
            },
            reconnect: ReconnectPolicy::default(),
        };
        Ok(Bench {
            e2e,
            vault: Arc::new(Mutex::new(vault)),
            connection,
            settings,
            home,
            known_hosts,
            _data: data,
        })
    }

    fn manager(&self) -> Arc<ConnectionManager> {
        ConnectionManager::new(
            self.vault.clone(),
            Handle::current(),
            self.home.path().to_owned(),
            Arc::new(NoPrompts),
            self.settings,
        )
    }

    fn ssh(&self, command: &str) -> tokio::process::Command {
        let mut ssh = tokio::process::Command::new("/usr/bin/ssh");
        ssh.args(["-F", "/dev/null", "-o", "BatchMode=yes", "-o", "IdentitiesOnly=yes", "-o", "IdentityAgent=none"])
            .args(["-o", "Compression=no", "-o", "GlobalKnownHostsFile=/dev/null", "-o"])
            .arg(format!("UserKnownHostsFile=\"{}\"", self.known_hosts.path().display()))
            .args(["-o", "StrictHostKeyChecking=yes", "-i"])
            .arg(&self.e2e.user_key)
            .arg("-p")
            .arg(self.e2e.port.to_string())
            .arg(format!("{USER}@{}", self.e2e.host))
            .arg(command)
            .env("HOME", self.home.path())
            .env_remove("SSH_AUTH_SOCK")
            .stdin(Stdio::null())
            .kill_on_drop(true);
        ssh
    }

    async fn exec(&self, manager: &ConnectionManager, command: &str, sink: Box<dyn FnMut(ChannelEvent) + Send>) -> Result<SessionChannel> {
        let owner = ChannelOwner::Command(Uuid::from_u128(next_id()));
        let opened = manager.open_channel(self.connection, Mode::NonInteractive, owner, None, Some(command.to_owned()), sink);
        opened.await.map_err(|e| format!("open `{command}`: {e}"))
    }

    async fn run(&self, manager: &ConnectionManager, command: &str) -> Result<Ended> {
        let (done, ended) = oneshot::channel();
        let mut done = Some(done);
        let (mut bytes, mut first, mut exit) = (0, None, None);
        let sink = Box::new(move |event| match event {
            ChannelEvent::Data(data) => {
                first.get_or_insert_with(Instant::now);
                bytes += data.len() as u64;
            }
            ChannelEvent::ExitStatus(status) => exit = Some(status),
            ChannelEvent::Closed(reason) => {
                let at = Instant::now();
                if let Some(done) = done.take() {
                    let _ = done.send(Ended {
                        bytes,
                        first,
                        exit,
                        reason,
                        at,
                    });
                }
            }
            _ => {}
        });
        let _channel = self.exec(manager, command, sink).await?;
        ended.await.map_err(|_| format!("`{command}` ended without Closed"))
    }

    async fn rokan_download(&self, command: &str) -> Result<(u64, f64)> {
        let ended = self.run(&self.manager(), command).await?;
        if ended.exit != Some(0) || ended.reason != CloseReason::Remote {
            return Err(format!("exit {:?}, closed {:?}", ended.exit, ended.reason));
        }
        let first = ended.first.ok_or("no data")?;
        Ok((ended.bytes, (ended.at - first).as_secs_f64()))
    }

    async fn ssh_download(&self, command: &str) -> Result<(u64, f64)> {
        let mut child = self.ssh(command).stdout(Stdio::piped()).spawn().map_err(text)?;
        let mut out = child.stdout.take().ok_or("no stdout")?;
        let mut buf = vec![0; 1 << 18];
        let (mut bytes, mut first) = (0, None);
        loop {
            let n = out.read(&mut buf).await.map_err(text)?;
            if n == 0 {
                break;
            }
            first.get_or_insert_with(Instant::now);
            bytes += n as u64;
        }
        let status = child.wait().await.map_err(text)?;
        if !status.success() {
            return Err(format!("ssh: {status}"));
        }
        Ok((bytes, first.ok_or("no data")?.elapsed().as_secs_f64()))
    }

    async fn throughput(&self) -> Result<(f64, f64)> {
        let command = format!("head -c {THROUGHPUT_BYTES} /dev/urandom");
        let (mut rokan, mut ssh) = (Vec::new(), Vec::new());
        for round in 0..THROUGHPUT_ROUNDS {
            for (name, results) in [("rokan", &mut rokan), ("ssh", &mut ssh)] {
                let download = async {
                    if name == "rokan" {
                        self.rokan_download(&command).await
                    } else {
                        self.ssh_download(&command).await
                    }
                };
                let (bytes, secs) = timeout(THROUGHPUT_DEADLINE, download)
                    .await
                    .map_err(|_| format!("throughput round {round} {name}: over 120 s"))?
                    .map_err(|e| format!("throughput round {round} {name}: {e}"))?;
                if bytes != THROUGHPUT_BYTES {
                    return Err(format!("throughput round {round} {name}: {bytes} bytes"));
                }
                let mibs = bytes as f64 / secs / 1048576.0;
                println!("  throughput round {round} {name:5} {secs:7.3} s {mibs:8.1} MiB/s");
                results.push(mibs);
            }
        }
        Ok((median(rokan), median(ssh)))
    }

    async fn rokan_true(&self) -> Result<f64> {
        let started = Instant::now();
        let (exited, exit) = oneshot::channel();
        let mut exited = Some(exited);
        let sink = Box::new(move |event| {
            if let ChannelEvent::ExitStatus(status) = event
                && let Some(exited) = exited.take()
            {
                let _ = exited.send((status, Instant::now()));
            }
        });
        let channel = self.exec(&self.manager(), "true", sink).await?;
        let (status, at) = exit.await.map_err(|_| "`true` ended without an exit status".to_owned())?;
        drop(channel);
        match status {
            0 => Ok((at - started).as_secs_f64() * 1000.0),
            status => Err(format!("exit {status}")),
        }
    }

    async fn ssh_true(&self) -> Result<f64> {
        let started = Instant::now();
        let status = self.ssh("true").status().await.map_err(text)?;
        if !status.success() {
            return Err(format!("ssh: {status}"));
        }
        Ok(started.elapsed().as_secs_f64() * 1000.0)
    }

    async fn connect(&self) -> Result<(f64, f64)> {
        let (mut rokan, mut ssh) = (Vec::new(), Vec::new());
        for round in 0..CONNECT_ROUNDS {
            let r = timeout(CONNECT_DEADLINE, self.rokan_true())
                .await
                .map_err(|_| format!("connect round {round} rokan: over 30 s"))?;
            let r = r.map_err(|e| format!("connect round {round} rokan: {e}"))?;
            let s = timeout(CONNECT_DEADLINE, self.ssh_true())
                .await
                .map_err(|_| format!("connect round {round} ssh: over 30 s"))?;
            let s = s.map_err(|e| format!("connect round {round} ssh: {e}"))?;
            println!("  connect round {round} rokan {r:7.1} ms  ssh {s:7.1} ms");
            rokan.push(r);
            ssh.push(s);
        }
        Ok((median(rokan), median(ssh)))
    }

    async fn fairness_exec(&self) -> Result<Fairness> {
        let manager = self.manager();
        let flooded = Arc::new(AtomicU64::new(0));
        let (a_conn, a_broken) = (Cell::default(), Cell::default());
        let sink = {
            let (flooded, broken, mut line) = (flooded.clone(), a_broken.clone(), FirstLine::new(a_conn.clone()));
            Box::new(move |event| match event {
                ChannelEvent::Data(data) => {
                    let rest = line.split(&data);
                    flooded.fetch_add(rest.len() as u64, Ordering::Relaxed);
                }
                ChannelEvent::Closed(reason) => {
                    broken.lock().unwrap().get_or_insert(format!("channel A closed: {reason:?}"));
                }
                _ => {}
            })
        };
        let a = self.exec(&manager, "echo \"$SSH_CONNECTION\"; exec cat /dev/zero", sink).await?;
        let deadline = Instant::now() + STEP;
        while flooded.load(Ordering::Relaxed) < 64 << 20 {
            if Instant::now() > deadline {
                return Err("channel A did not reach 64 MiB within 10 s".to_owned());
            }
            tokio::time::sleep(TICK).await;
        }
        let a_conn = a_conn.lock().unwrap().clone().ok_or("channel A never printed its connection")?;
        let echo = self.open_echo(&manager).await?;
        let before = (flooded.load(Ordering::Relaxed), Instant::now());
        let mut fairness = self.sample(&echo, &|| flooded.load(Ordering::Relaxed)).await;
        let rate = (flooded.load(Ordering::Relaxed) - before.0) as f64 / before.1.elapsed().as_secs_f64() / 1048576.0;
        fairness.flood = format!("channel A drained {rate:.0} MiB/s during the run");
        fairness.survived = fairness.survived.and(intact(&[&a_broken, &echo.broken]));
        a.close().await;
        if fairness.survived.is_ok() {
            fairness.survived = self.after_run(&manager, &echo, &a_conn, &[]).await;
        }
        echo.channel.close().await;
        Ok(fairness)
    }

    async fn fairness_terminal(&self) -> Result<Fairness> {
        let manager = self.manager();
        let broken = Cell::default();
        let (tx, outbound) = outbound_channel(1024);
        let terminal = Terminal::new(TERM_SIZE, Palette::default(), 10_000, tx, Box::new(|_| {}));
        let events = {
            let broken = broken.clone();
            Box::new(move |event: SessionEvent| {
                if !matches!(event, SessionEvent::Bound(_)) {
                    broken.lock().unwrap().get_or_insert(format!("terminal event: {event:?}"));
                }
            })
        };
        let opened = manager.open_terminal(self.connection, Uuid::from_u128(next_id()), terminal.clone(), outbound, events);
        let session = opened.await.map_err(|e| format!("open terminal: {e}"))?;
        if !terminal.text("echo \"CONN=$SSH_CONNECTION\"\r") {
            return Err("terminal refused input".to_owned());
        }
        let deadline = Instant::now() + STEP;
        let a_conn = loop {
            if let Some(conn) = printed_connection(&terminal) {
                break conn;
            }
            if Instant::now() > deadline {
                return Err("terminal did not print its connection within 10 s".to_owned());
            }
            tokio::time::sleep(TICK).await;
        };
        if !terminal.text("cat /dev/zero | tr '\\0' 'a'\r") {
            return Err("terminal refused input".to_owned());
        }
        let deadline = Instant::now() + STEP;
        while !flooded(&terminal).0 {
            if Instant::now() > deadline {
                return Err("terminal screen not flooded within 10 s".to_owned());
            }
            tokio::time::sleep(TICK).await;
        }
        let echo = self.open_echo(&manager).await?;
        let before = (flooded(&terminal).1, Instant::now());
        let mut fairness = self.sample(&echo, &|| flooded(&terminal).1).await;
        let (full, generation) = flooded(&terminal);
        let frames = (generation - before.0) as f64 / before.1.elapsed().as_secs_f64();
        fairness.flood = format!("terminal published {frames:.0} frames/s during the run, screen full of `a` after it: {full}");
        fairness.survived = fairness.survived.and(intact(&[&broken, &echo.broken]));
        if !full {
            fairness.survived = fairness.survived.and(Err("terminal stopped flooding".to_owned()));
        }
        let _ = terminal.text("\x03");
        let deadline = Instant::now() + STEP;
        let mut last = flooded(&terminal).1;
        loop {
            tokio::time::sleep(SETTLE).await;
            let now = flooded(&terminal).1;
            if now == last {
                break;
            }
            if Instant::now() > deadline {
                fairness.survived = fairness.survived.and(Err("terminal kept flooding after ^C".to_owned()));
                break;
            }
            last = now;
        }
        if fairness.survived.is_ok() {
            fairness.survived = self.after_run(&manager, &echo, &a_conn, &[&broken]).await;
        }
        echo.channel.close().await;
        session.close();
        terminal.close();
        Ok(fairness)
    }

    async fn open_echo(&self, manager: &ConnectionManager) -> Result<Echo> {
        let count = (FAIRNESS_RUN.as_millis() / TICK.as_millis()) as usize;
        let received = Arc::new(Mutex::new(vec![None::<Instant>; count]));
        let (conn, broken) = (Cell::default(), Cell::default());
        let sink = {
            let (received, broken, mut line) = (received.clone(), broken.clone(), FirstLine::new(conn.clone()));
            let mut pending = Vec::new();
            Box::new(move |event| match event {
                ChannelEvent::Data(data) => {
                    let now = Instant::now();
                    pending.extend_from_slice(line.split(&data));
                    let (seqs, _) = pending.as_chunks::<4>();
                    let mut received = received.lock().unwrap();
                    for seq in seqs {
                        if let Some(slot @ None) = received.get_mut(u32::from_be_bytes(*seq) as usize) {
                            *slot = Some(now);
                        }
                    }
                    let whole = seqs.len() * 4;
                    pending.drain(..whole);
                }
                ChannelEvent::Closed(reason) => {
                    broken.lock().unwrap().get_or_insert(format!("channel B closed: {reason:?}"));
                }
                _ => {}
            })
        };
        let channel = self.exec(manager, "echo \"$SSH_CONNECTION\"; exec cat", sink).await?;
        let deadline = Instant::now() + STEP;
        while conn.lock().unwrap().is_none() {
            if Instant::now() > deadline {
                return Err("channel B never printed its connection".to_owned());
            }
            tokio::time::sleep(TICK).await;
        }
        Ok(Echo {
            channel,
            received,
            conn,
            broken,
        })
    }

    async fn sample(&self, echo: &Echo, progress: &(dyn Fn() -> u64 + Sync)) -> Fairness {
        let count = echo.received.lock().unwrap().len();
        let start = tokio::time::Instant::now() + Duration::from_millis(100);
        let mut sent = vec![false; count];
        let mut missed = 0;
        let sending = async {
            for (seq, sent) in sent.iter_mut().enumerate() {
                let at = start + TICK * seq as u32;
                sleep_until(at).await;
                if tokio::time::Instant::now() >= at + TICK {
                    missed += 1;
                    continue;
                }
                *sent = matches!(timeout_at(at + ECHO_LIMIT, echo.channel.write(&(seq as u32).to_be_bytes())).await, Ok(Ok(())));
            }
            sleep_until(start + TICK * count as u32 + ECHO_LIMIT).await;
        };
        let ((), steady) = tokio::join!(sending, steady(progress, start, start + TICK * count as u32));
        let received = echo.received.lock().unwrap().clone();

        let mut latencies = Vec::new();
        for (seq, (sent, echo)) in sent.iter().zip(&received).enumerate() {
            let planned = (start + TICK * seq as u32).into_std();
            if let (true, Some(echo)) = (sent, echo) {
                let latency = echo.saturating_duration_since(planned);
                if latency <= ECHO_LIMIT {
                    latencies.push(latency.as_secs_f64() * 1000.0);
                }
            }
        }
        latencies.sort_by(f64::total_cmp);
        let nearest = |p: f64| {
            latencies
                .get(((latencies.len() as f64 * p).ceil() as usize).saturating_sub(1))
                .copied()
                .unwrap_or(f64::NAN)
        };
        Fairness {
            samples: count,
            failures: count - latencies.len(),
            missed,
            p50: nearest(0.5),
            p99: nearest(0.99),
            max: latencies.last().copied().unwrap_or(f64::NAN),
            flood: String::new(),
            survived: steady,
        }
    }

    async fn after_run(&self, manager: &ConnectionManager, echo: &Echo, a_conn: &str, alive: &[&Cell]) -> Result<()> {
        tokio::time::sleep(SETTLE).await;
        let before = self.keepalives()?;
        tokio::time::sleep(KEEPALIVE_WINDOW).await;
        let after = self.keepalives()?;
        let seen = after.checked_sub(before).ok_or(format!("sshd keepalive log shrank from {before} to {after}"))?;
        if seen < KEEPALIVES {
            return Err(format!(
                "sshd saw {seen} keepalive requests in a {} s silent window",
                KEEPALIVE_WINDOW.as_secs()
            ));
        }
        let probe = match timeout(STEP, self.output(manager, "echo \"$SSH_CONNECTION\"")).await {
            Ok(probe) => probe.map_err(|e| format!("follow-up exec: {e}"))?,
            Err(_) => return Err("follow-up exec: over 10 s".to_owned()),
        };
        let b_conn = echo.conn.lock().unwrap().clone().unwrap_or_default();
        if probe.trim_end() != b_conn || b_conn != a_conn {
            return Err(format!("not one transport: A {a_conn:?}, B {b_conn:?}, follow-up {:?}", probe.trim_end()));
        }
        let mut cells = alive.to_vec();
        cells.push(&echo.broken);
        intact(&cells).map_err(|e| format!("after the run: {e}"))?;
        Ok(())
    }

    async fn output(&self, manager: &ConnectionManager, command: &str) -> Result<String> {
        let (done, ended) = oneshot::channel();
        let mut done = Some(done);
        let (mut stdout, mut exit) = (Vec::new(), None);
        let sink = Box::new(move |event| match event {
            ChannelEvent::Data(data) => stdout.extend_from_slice(&data),
            ChannelEvent::ExitStatus(status) => exit = Some(status),
            ChannelEvent::Closed(_) => {
                if let Some(done) = done.take() {
                    let _ = done.send((std::mem::take(&mut stdout), exit));
                }
            }
            _ => {}
        });
        let _channel = self.exec(manager, command, sink).await?;
        match ended.await {
            Ok((stdout, Some(0))) => Ok(String::from_utf8_lossy(&stdout).into_owned()),
            Ok((_, exit)) => Err(format!("`{command}` exit {exit:?}")),
            Err(_) => Err(format!("`{command}` ended without Closed")),
        }
    }

    fn keepalives(&self) -> Result<usize> {
        let logs = std::process::Command::new("docker")
            .args(["logs", &self.e2e.container])
            .output()
            .map_err(|e| format!("docker logs: {e}"))?;
        if !logs.status.success() {
            return Err(format!("docker logs: {}", logs.status));
        }
        let count = |bytes: &[u8]| String::from_utf8_lossy(bytes).lines().filter(|line| line.contains(KEEPALIVE_LOG)).count();
        Ok(count(&logs.stdout) + count(&logs.stderr))
    }
}

struct Echo {
    channel: SessionChannel,
    received: Arc<Mutex<Vec<Option<Instant>>>>,
    conn: Cell,
    broken: Cell,
}

struct FirstLine {
    line: Vec<u8>,
    done: bool,
    shared: Cell,
}

impl FirstLine {
    fn new(shared: Cell) -> FirstLine {
        FirstLine {
            line: Vec::new(),
            done: false,
            shared,
        }
    }

    fn split<'a>(&mut self, data: &'a [u8]) -> &'a [u8] {
        if self.done {
            return data;
        }
        let Some(end) = data.iter().position(|&b| b == b'\n') else {
            self.line.extend_from_slice(data);
            return &[];
        };
        self.line.extend_from_slice(&data[..end]);
        self.done = true;
        *self.shared.lock().unwrap() = Some(String::from_utf8_lossy(&self.line).into_owned());
        &data[end + 1..]
    }
}

async fn steady(progress: &(dyn Fn() -> u64 + Sync), start: tokio::time::Instant, end: tokio::time::Instant) -> Result<()> {
    sleep_until(start).await;
    let mut last = progress();
    let mut second = 0;
    while start + Duration::from_secs(second + 1) <= end {
        sleep_until(start + Duration::from_secs(second + 1)).await;
        let now = progress();
        if now == last {
            return Err(format!("channel A made no progress in second {} of the run", second + 1));
        }
        (last, second) = (now, second + 1);
    }
    Ok(())
}

fn intact(cells: &[&Cell]) -> Result<()> {
    match cells.iter().find_map(|cell| cell.lock().unwrap().clone()) {
        Some(reason) => Err(reason),
        None => Ok(()),
    }
}

fn printed_connection(terminal: &Terminal) -> Option<String> {
    let frame = terminal.acquire()?;
    let cols = usize::from(frame.header().cols);
    frame.cells().chunks(cols).find_map(|row| {
        let text: String = row.iter().map(|cell| char::from_u32(cell.ch).unwrap_or(' ')).collect();
        let conn = text.split("CONN=").skip(1).find(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))?;
        Some(conn.trim_end().to_owned())
    })
}

fn flooded(terminal: &Terminal) -> (bool, u64) {
    let Some(frame) = terminal.acquire() else {
        return (false, 0);
    };
    let cols = usize::from(frame.header().cols);
    let rows = frame.cells().chunks(cols).count();
    let full = frame
        .cells()
        .chunks(cols)
        .take(rows.saturating_sub(1))
        .all(|row| row.iter().all(|cell| cell.ch == u32::from('a')));
    (full, frame.header().generation)
}

fn next_id() -> u128 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    u128::from(NEXT.fetch_add(1, Ordering::Relaxed))
}

fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    let mid = values.len() / 2;
    if values.len().is_multiple_of(2) {
        (values[mid - 1] + values[mid]) / 2.0
    } else {
        values[mid]
    }
}

fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}

fn sysctl(name: &str) -> String {
    std::process::Command::new("sysctl")
        .args(["-n", name])
        .output()
        .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_owned())
        .unwrap_or_else(|e| format!("unknown ({e})"))
}

fn verdict(pass: bool) -> &'static str {
    if pass { "PASS" } else { "FAIL" }
}

#[tokio::main(flavor = "multi_thread")]
async fn main() -> ExitCode {
    let release = !cfg!(debug_assertions);
    println!("machine: {}", sysctl("hw.model"));
    println!("build: {}", if release { "release" } else { "debug (not a gate run)" });
    println!("load average before: {}", sysctl("vm.loadavg"));
    let Some(e2e) = E2eEnv::from_env() else {
        eprintln!("ROKAN_E2E_* is not set; run scripts/e2e.sh --bench");
        return ExitCode::from(2);
    };
    let bench = match Bench::new(e2e) {
        Ok(bench) => bench,
        Err(e) => {
            eprintln!("setup: {e}");
            return ExitCode::from(2);
        }
    };

    let mut rows = Vec::new();
    match bench.throughput().await {
        Ok((rokan, ssh)) => {
            let ratio = rokan / ssh;
            let value = format!("rokan {rokan:.1} MiB/s, ssh {ssh:.1} MiB/s, {:.1}%", ratio * 100.0);
            rows.push(("throughput >= 70% of OpenSSH (median of 5)", value, ratio >= 0.7));
        }
        Err(e) => rows.push(("throughput >= 70% of OpenSSH (median of 5)", e, false)),
    }
    for (name, run) in [
        ("fairness, exec sink: p99 <= 50 ms, 0 failures, alive", 0),
        ("fairness, real terminal: p99 <= 50 ms, 0 failures, alive", 1),
    ] {
        let result = if run == 0 {
            bench.fairness_exec().await
        } else {
            bench.fairness_terminal().await
        };
        match result {
            Ok(f) => {
                let alive = f.survived.as_ref().map_or_else(Clone::clone, |()| "transport alive".to_owned());
                let value = format!(
                    "{} samples, {} failures ({} missed send slots), p50 {:.2} / p99 {:.2} / max {:.2} ms, {alive}; {}",
                    f.samples, f.failures, f.missed, f.p50, f.p99, f.max, f.flood
                );
                rows.push((name, value, f.failures == 0 && f.p99 <= 50.0 && f.survived.is_ok()));
            }
            Err(e) => rows.push((name, e, false)),
        }
    }
    match bench.connect().await {
        Ok((rokan, ssh)) => {
            let ratio = rokan / ssh;
            let value = format!("rokan {rokan:.1} ms, ssh {ssh:.1} ms, {ratio:.2}x");
            rows.push(("connect + auth + exec true <= 1.2x OpenSSH (median of 10)", value, ratio <= 1.2));
        }
        Err(e) => rows.push(("connect + auth + exec true <= 1.2x OpenSSH (median of 10)", e, false)),
    }

    println!("load average after: {}", sysctl("vm.loadavg"));
    println!("| budget | measured | result |");
    println!("|---|---|---|");
    for (name, value, pass) in &rows {
        println!("| {name} | {value} | {} |", verdict(*pass));
    }
    let pass = rows.iter().all(|(_, _, pass)| *pass);
    println!("overall: {}", verdict(pass && release));
    if pass && release { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}
