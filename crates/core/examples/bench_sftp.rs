//! Release SFTP benchmark against the loopback jump container via scripts/e2e.sh.
//! Bracket OpenSSH transfers with local lmkdir timestamps to exclude authentication,
//! polling and teardown. Verify bytes outside the timer. Keep load through the last
//! echo deadline and include scheduler delay. A counter change proves progress only
//! somewhere between polls, so bound stalls using outer poll edges and window ends.
//! Claim the fixture on MKDIR success, before SETSTAT. Reacquire SFTP for cleanup
//! because a request timeout retires the shared session.

use std::ops::Range;
use std::path::Path;
use std::process::{ExitCode, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rokan_core::connections::{AuthRef, ConnectionDraft};
use rokan_core::datadir::DataDir;
use rokan_core::keystore::MemoryKeyStore;
use rokan_core::ssh::{
    ConnectionManager, Direction, FileError, HostKeyPrompt, Mode, ReconnectPolicy, RunningTransfer, Settings, Sftp, TransferEvent, TransferRequest,
    UserPrompts, remove_tree,
};
use rokan_core::vault::open::{OpenOutcome, Vault, random_uuid};
use rokan_ssh::auth::KbdRequest;
use rokan_ssh::channel::{ChannelEvent, ChannelOwner, CloseReason, SessionChannel};
use rokan_ssh::{BoxFuture, Endpoint};
use rokan_ssh_testkit::E2eEnv;
use tokio::io::AsyncWriteExt;
use tokio::process::{Child, Command};
use tokio::sync::{mpsc, oneshot};
use tokio::time::{Instant, MissedTickBehavior, interval_at, sleep, sleep_until, timeout, timeout_at};
use uuid::Uuid;
use zeroize::Zeroizing;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
const MIB: usize = 1024 * 1024;
const SIZE: usize = 64 * MIB;
const RUNS: usize = 5;
const SAMPLES: usize = 1000;
const TICK: Duration = Duration::from_millis(20);
const SECOND: Duration = Duration::from_secs(1);
const DEADLINE: Duration = Duration::from_secs(120);

struct Echo {
    complete: bool,
    p99_ms: f64,
    samples: usize,
}

struct Metrics {
    upload: f64,
    download: f64,
    openssh_upload: f64,
    openssh_download: f64,
    parallel3: f64,
    idle: Echo,
    busy: Echo,
    progressed: bool,
}

impl Metrics {
    fn passes(&self) -> bool {
        self.upload / self.openssh_upload >= 0.7
            && self.download / self.openssh_download >= 0.7
            && self.idle.complete
            && self.busy.complete
            && self.idle.samples == SAMPLES
            && self.busy.samples == SAMPLES
            && self.busy.p99_ms <= self.idle.p99_ms + 50.0
            && self.progressed
    }

    fn line(&self) -> Result<String> {
        if self.idle.samples == 0 || self.busy.samples == 0 {
            return Err(format!(
                "no valid echo samples in a measurement window (idle={}, busy={})",
                self.idle.samples, self.busy.samples
            )
            .into());
        }
        Ok(format!(
            concat!(
                "PERF sftp upload_ratio={} download_ratio={} upload_mibps={} download_mibps={}",
                " openssh_upload_mibps={} openssh_download_mibps={} parallel3_mibps={} echo_idle_p99_ms={}",
                " echo_busy_p99_ms={} echo_samples={} runs={}"
            ),
            self.upload / self.openssh_upload,
            self.download / self.openssh_download,
            self.upload,
            self.download,
            self.openssh_upload,
            self.openssh_download,
            self.parallel3,
            self.idle.p99_ms,
            self.busy.p99_ms,
            self.idle.samples.min(self.busy.samples),
            RUNS
        ))
    }
}

fn median(mut rates: [f64; RUNS]) -> f64 {
    rates.sort_by(f64::total_cmp);
    rates[RUNS / 2]
}

fn exit_status(release: bool, metrics: &Result<Metrics>) -> u8 {
    match metrics {
        Ok(m) if release => u8::from(!m.passes()),
        _ => 2,
    }
}

struct NoPrompts;

impl UserPrompts for NoPrompts {
    fn confirm_new_host_key<'a>(&'a self, _: &'a HostKeyPrompt) -> BoxFuture<'a, bool> {
        Box::pin(async { false })
    }

    fn password<'a>(&'a self, _: Uuid, _: &'a str) -> BoxFuture<'a, Option<Zeroizing<String>>> {
        Box::pin(async { None })
    }

    fn keyboard_interactive<'a>(&'a self, _: Uuid, _: &'a KbdRequest) -> BoxFuture<'a, Option<Vec<Zeroizing<String>>>> {
        Box::pin(async { None })
    }

    fn banner(&self, _: Uuid, _: Uuid, _: &str) {}
}

struct Bench {
    env: E2eEnv,
    work: tempfile::TempDir,
    manager: Arc<ConnectionManager>,
    connection: Uuid,
    sftp: Arc<Sftp>,
    remote_dir: String,
    source: Arc<Vec<u8>>,
}

impl Bench {
    async fn open() -> Result<Self> {
        if std::env::var("ROKAN_E2E_HOST").as_deref() != Ok("127.0.0.1") {
            return Err("expected the scripts/e2e.sh loopback fixture".into());
        }
        let env = E2eEnv::from_env().ok_or("missing or invalid ROKAN_E2E_* fixture variables")?;
        let work = tempfile::tempdir()?;
        let home = work.path().join("home");
        std::fs::create_dir(&home)?;
        let OpenOutcome::Ready(vault) = Vault::open(DataDir::open(&work.path().join("vault"))?, Arc::new(MemoryKeyStore::new()))? else {
            return Err("fresh vault not ready".into());
        };
        let key = Zeroizing::new(std::fs::read_to_string(&env.user_key)?);
        let key = vault.import_private_key("bench", &key, None)?;
        let connection = vault
            .create_connection(ConnectionDraft {
                name: "bench".into(),
                host: env.host.clone(),
                port: env.port,
                user: "key".into(),
                auth: vec![AuthRef::Key(key.id)],
                jump: vec![],
                proxy: None,
                known_hosts: None,
                group: None,
                notes: String::new(),
                incomplete: vec![],
                tags: vec![],
                favorite: false,
                options: Default::default(),
            })?
            .id;
        let endpoint = Endpoint {
            host: Endpoint::parse_host(&env.host)?,
            port: env.port,
        };
        vault.trust_host_key_if_unknown(&endpoint, &env.host_key)?;
        std::fs::write(
            work.path().join("known_hosts"),
            format!("[{}]:{} {}\n", env.host, env.port, env.host_key.to_openssh()?),
        )?;
        let settings = Settings {
            reconnect: ReconnectPolicy {
                attempts: 0,
                ..Default::default()
            },
            ..Default::default()
        };
        let manager = ConnectionManager::new(
            Arc::new(Mutex::new(vault)),
            tokio::runtime::Handle::current(),
            home,
            Arc::new(NoPrompts),
            settings,
        );
        let sftp = manager.sftp(connection, Mode::NonInteractive).await?;
        let mut source = vec![0; SIZE];
        getrandom::fill(&mut source).map_err(|e| format!("random source: {e}"))?;
        std::fs::write(work.path().join("source"), &source)?;
        let remote_dir = format!("/tmp/rokan-sftp-{}", random_uuid()?);
        sftp.mkdir_with_mode(&remote_dir, 0o700)
            .await
            .map_err(|e| format!("create fixture directory: {e:?}"))?;
        Ok(Self {
            env,
            work,
            manager,
            connection,
            sftp,
            remote_dir,
            source: Arc::new(source),
        })
    }

    fn start(&self, direction: Direction, local: &str, remote: &str) -> Result<Active> {
        let request = TransferRequest {
            id: random_uuid()?,
            connection: self.connection,
            direction,
            local: self.work.path().join(local),
            remote: format!("{}/{remote}", self.remote_dir),
            overwrite: false,
            route: None,
            expect: None,
        };
        let (tx, rx) = mpsc::unbounded_channel();
        let started = Instant::now();
        let running = self.manager.start_transfer(
            request,
            Mode::NonInteractive,
            Box::new(move |event| {
                if let TransferEvent::Finished(result) = event {
                    let _ = tx.send(result.map(|()| Instant::now()));
                }
            }),
        );
        Ok(Active { started, running, rx })
    }

    fn openssh(&self) -> Result<Child> {
        Ok(Command::new("/usr/bin/sftp")
            .env_clear()
            .env("HOME", self.work.path().join("home"))
            .env("PATH", "/usr/bin:/bin")
            .current_dir(self.work.path())
            .args(["-b", "-", "-B", "32768", "-R", "64", "-F", "/dev/null"])
            .args(["-o", "BatchMode=yes", "-o", "IdentitiesOnly=yes"])
            .args(["-o", "IdentityAgent=none", "-o", "Compression=no", "-o", "GlobalKnownHostsFile=/dev/null"])
            .arg("-o")
            .arg(format!("UserKnownHostsFile=\"{}\"", self.work.path().join("known_hosts").display()))
            .args(["-o", "StrictHostKeyChecking=yes", "-i"])
            .arg(&self.env.user_key)
            .arg("-P")
            .arg(self.env.port.to_string())
            .arg(format!("key@{}", self.env.host))
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .kill_on_drop(true)
            .spawn()?)
    }

    async fn baseline(&self, child: &mut Child, direction: Direction, local: &str, remote: &str) -> Result<Duration> {
        let path = format!("{}/{remote}", self.remote_dir);
        let batch = batch_command(direction, local, &path);
        child.stdin.as_mut().ok_or("sftp stdin unavailable")?.write_all(batch.as_bytes()).await?;
        let start = self.work.path().join("start");
        let done = self.work.path().join("done");
        wait_marker(child, &done).await?;
        let took = done.metadata()?.modified()?.duration_since(start.metadata()?.modified()?)?;
        std::fs::remove_dir(start)?;
        std::fs::remove_dir(done)?;
        Ok(took)
    }

    async fn verify_local(&self, name: &str) -> Result<()> {
        let path = self.work.path().join(name);
        let source = self.source.clone();
        tokio::task::spawn_blocking(move || -> Result<()> {
            if std::fs::read(&path)? != *source {
                return Err(format!("size or content mismatch in {}", path.display()).into());
            }
            Ok(std::fs::remove_file(path)?)
        })
        .await?
    }

    async fn verify_remote(&self, name: &str, keep: bool) -> Result<()> {
        let path = format!("{}/{name}", self.remote_dir);
        let data = self.sftp.read_all(&path, SIZE).await.map_err(|e| format!("read {name}: {e:?}"))?;
        if data != *self.source {
            return Err(format!("size or content mismatch in {path}").into());
        }
        if !keep {
            self.sftp.remove(&path).await.map_err(|e| format!("remove {path}: {e:?}"))?;
        }
        Ok(())
    }

    async fn throughput(&self, direction: Direction) -> Result<(f64, f64)> {
        let mut rokan = [0.0; RUNS];
        let mut openssh = [0.0; RUNS];
        let mut child = self.openssh()?;
        for round in 0..=RUNS {
            for baseline in [false, true] {
                let client = if baseline { "openssh" } else { "rokan" };
                let dest = format!("{client}-{direction:?}-{round}");
                let seed = direction == Direction::Upload && round == 0 && !baseline;
                let (local, remote) = match direction {
                    Direction::Upload => ("source", if seed { "source" } else { dest.as_str() }),
                    Direction::Download => (dest.as_str(), "source"),
                };
                let took = if baseline {
                    timeout(DEADLINE, self.baseline(&mut child, direction, local, remote)).await??
                } else {
                    let active = self.start(direction, local, remote)?;
                    let start = active.started;
                    active.finish().await? - start
                };
                match direction {
                    Direction::Upload => self.verify_remote(remote, seed).await?,
                    Direction::Download => self.verify_local(local).await?,
                }
                let rate = mibps(1, took)?;
                println!("{direction:?} {client} round={round} seconds={} MiB/s={rate}", took.as_secs_f64());
                if round > 0 {
                    let rates = if baseline { &mut openssh } else { &mut rokan };
                    rates[round - 1] = rate;
                }
            }
        }
        let status = timeout(DEADLINE, child.wait()).await??;
        if !status.success() {
            return Err(format!("sftp: {status}").into());
        }
        Ok((median(rokan), median(openssh)))
    }

    async fn parallel(&self) -> Result<f64> {
        let download = |name| async move { self.start(Direction::Download, name, "source")?.finish().await };
        let start = Instant::now();
        let (a, b, c) = tokio::join!(download("parallel-1"), download("parallel-2"), download("parallel-3"));
        let took = a?.max(b?).max(c?) - start;
        for name in ["parallel-1", "parallel-2", "parallel-3"] {
            self.verify_local(name).await?;
        }
        mibps(3, took)
    }
}

fn batch_command(direction: Direction, local: &str, path: &str) -> String {
    let command = match direction {
        Direction::Upload => format!("put -f {local} {path}"),
        Direction::Download => format!("get -f {path} {local}"),
    };
    format!("lmkdir start\n{command}\nlmkdir done\n")
}

fn max_stall(window: Duration, observations: &[(Range<Duration>, u64)]) -> Duration {
    let mut last_progress_from = Duration::ZERO;
    let mut longest = Duration::ZERO;
    for [(before, previous), (after, moved)] in observations.array_windows() {
        if after.end > window {
            break;
        }
        if moved > previous {
            longest = longest.max(after.end - last_progress_from);
            last_progress_from = before.start;
        }
    }
    longest.max(window - last_progress_from)
}

async fn wait_marker(child: &mut Child, path: &Path) -> Result<()> {
    while !path.try_exists()? {
        if let Some(status) = child.try_wait()? {
            return Err(format!("sftp exited before {}: {status}", path.display()).into());
        }
        sleep(Duration::from_millis(1)).await;
    }
    Ok(())
}

fn mibps(files: usize, took: Duration) -> Result<f64> {
    if took.is_zero() {
        return Err("zero transfer duration".into());
    }
    Ok((files * SIZE / MIB) as f64 / took.as_secs_f64())
}

struct Active {
    started: Instant,
    running: RunningTransfer,
    rx: mpsc::UnboundedReceiver<std::result::Result<Instant, FileError>>,
}

impl Active {
    async fn event(&mut self) -> Result<Instant> {
        Ok(timeout_at(self.started + DEADLINE, self.rx.recv())
            .await?
            .ok_or("transfer ended without Finished")??)
    }

    async fn finish(mut self) -> Result<Instant> {
        let result = self.event().await;
        self.resolve(result).await
    }

    async fn resolve(self, result: Result<Instant>) -> Result<Instant> {
        if result.is_err() {
            self.running.stop().await;
        }
        result
    }
}

struct EchoStream {
    slots: Vec<Option<Instant>>,
    next: usize,
    ordered: bool,
    pending: Vec<u8>,
}

impl EchoStream {
    fn new(samples: usize) -> Self {
        Self {
            slots: vec![None; samples],
            next: 0,
            ordered: true,
            pending: Vec::new(),
        }
    }

    fn receive(&mut self, bytes: &[u8], at: Instant) {
        self.pending.extend_from_slice(bytes);
        let (frames, tail) = self.pending.as_chunks::<4>();
        for frame in frames {
            let seq = u32::from_be_bytes(*frame) as usize;
            self.ordered &= seq == self.next;
            self.next += 1;
            if let Some(slot) = self.slots.get_mut(seq) {
                slot.get_or_insert(at);
            }
        }
        let used = self.pending.len() - tail.len();
        self.pending.drain(..used);
    }

    fn complete(&self) -> bool {
        self.ordered && self.next == self.slots.len() && self.pending.is_empty()
    }
}

struct Probe {
    channel: SessionChannel,
    received: oneshot::Receiver<EchoStream>,
}

impl Bench {
    async fn probe(&self) -> Result<Probe> {
        let (done, received) = oneshot::channel();
        let mut stream = Some((EchoStream::new(SAMPLES), done));
        let sink = Box::new(move |event| match event {
            ChannelEvent::Data(bytes) => {
                if let Some((stream, _)) = &mut stream {
                    stream.receive(&bytes, Instant::now());
                }
            }
            ChannelEvent::Closed(reason) => {
                if let Some((stream, done)) = stream.take()
                    && reason == CloseReason::Remote
                {
                    let _ = done.send(stream);
                }
            }
            _ => {}
        });
        let channel = self
            .manager
            .open_channel(
                self.connection,
                Mode::NonInteractive,
                ChannelOwner::Command(random_uuid()?),
                None,
                Some("exec cat".into()),
                sink,
            )
            .await?;
        Ok(Probe { channel, received })
    }

    async fn busy(&self) -> Result<(Echo, bool)> {
        let probe = self.probe().await?;
        let first = self.start(Direction::Download, "busy-0", "source")?;
        while first.running.progress().moved == 0 {
            if !first.rx.is_empty() || first.rx.is_closed() || Instant::now() >= first.started + DEADLINE {
                first.finish().await?;
                return Err("busy download finished without progress".into());
            }
            sleep(Duration::from_millis(1)).await;
        }
        let (completed, mut files) = mpsc::unbounded_channel::<u64>();
        let verify = async move {
            while let Some(index) = files.recv().await {
                self.verify_local(&format!("busy-{index}")).await?;
            }
            Result::Ok(())
        };
        let start = Instant::now();
        let (echo, steady, verified) = tokio::join!(probe.sample(start), self.load(first, start, completed), verify);
        verified?;
        Ok((echo, steady?))
    }

    async fn load(&self, mut active: Active, start: Instant, completed: mpsc::UnboundedSender<u64>) -> Result<bool> {
        let window = TICK * SAMPLES as u32;
        let mut polls = interval_at(start + TICK, TICK);
        polls.set_missed_tick_behavior(MissedTickBehavior::Skip);
        let mut observations = vec![(Duration::ZERO..Duration::ZERO, active.running.progress().moved)];
        let mut completed_bytes = 0;
        let mut index = 0;
        loop {
            tokio::select! {
                biased;
                _ = sleep_until(start + window + SECOND) => break,
                _ = polls.tick() => {
                    let before = start.elapsed();
                    let moved = completed_bytes + active.running.progress().moved;
                    observations.push((before..start.elapsed(), moved));
                }
                result = active.event() => {
                    completed_bytes += active.running.progress().moved;
                    active.resolve(result).await?;
                    completed.send(index)?;
                    index += 1;
                    active = self.start(Direction::Download, &format!("busy-{index}"), "source")?;
                }
            }
        }
        active.finish().await?;
        completed.send(index)?;
        let stall = max_stall(window, &observations);
        println!("busy download max_stall_bound_ms={}", stall.as_secs_f64() * 1000.0);
        Ok(stall <= SECOND)
    }

    async fn cleanup(&self) -> Result<()> {
        let sftp = self.manager.sftp(self.connection, Mode::NonInteractive).await?;
        remove_tree(&sftp, &self.remote_dir, false).await?;
        Ok(())
    }

    async fn measure(&self) -> Result<Metrics> {
        self.sftp
            .set_mode(&self.remote_dir, 0o700)
            .await
            .map_err(|e| format!("secure fixture directory: {e:?}"))?;
        let (upload, openssh_upload) = self.throughput(Direction::Upload).await?;
        let (download, openssh_download) = self.throughput(Direction::Download).await?;
        let parallel3 = self.parallel().await?;
        let idle = self.probe().await?.sample(Instant::now()).await;
        let (busy, progressed) = self.busy().await?;
        println!(
            "echo idle samples={} p99_ms={} busy samples={} p99_ms={} streams_complete={} download_progress={progressed}",
            idle.samples,
            idle.p99_ms,
            busy.samples,
            busy.p99_ms,
            idle.complete && busy.complete
        );
        Ok(Metrics {
            upload,
            download,
            openssh_upload,
            openssh_download,
            parallel3,
            idle,
            busy,
            progressed,
        })
    }
}

impl Probe {
    async fn sample(self, start: Instant) -> Echo {
        let mut sent = [false; SAMPLES];
        for (seq, sent) in sent.iter_mut().enumerate() {
            let planned = start + TICK * seq as u32;
            sleep_until(planned).await;
            if Instant::now() < planned + TICK {
                *sent = matches!(timeout_at(planned + SECOND, self.channel.write(&(seq as u32).to_be_bytes())).await, Ok(Ok(())));
            }
        }
        let deadline = start + TICK * SAMPLES as u32 + SECOND;
        let receive = async {
            self.channel.eof().await;
            self.received.await
        };
        let Ok(Ok(stream)) = timeout_at(deadline, receive).await else {
            return Echo {
                complete: false,
                samples: 0,
                p99_ms: f64::NAN,
            };
        };
        let mut latencies = Vec::new();
        for (seq, (sent, received)) in sent.iter().zip(stream.slots.iter()).enumerate() {
            let planned = start + TICK * seq as u32;
            if *sent
                && let Some(at) = received
                && (planned..=planned + SECOND).contains(at)
            {
                latencies.push((*at - planned).as_secs_f64() * 1000.0);
            }
        }
        latencies.sort_by(f64::total_cmp);
        let samples = latencies.len();
        let rank = (samples * 99).div_ceil(100);
        let p99_ms = latencies.get(rank.saturating_sub(1)).copied().unwrap_or(f64::NAN);
        Echo {
            complete: stream.complete(),
            p99_ms,
            samples,
        }
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    let release = !cfg!(debug_assertions);
    let result = if release {
        async {
            let bench = timeout(DEADLINE, Bench::open()).await??;
            let result = bench.measure().await;
            if let Err(error) = bench.cleanup().await {
                eprintln!("bench_sftp: remove {}: {error}", bench.remote_dir);
                result?;
                return Err(error);
            }
            result
        }
        .await
    } else {
        Err("bench_sftp requires a release build".into())
    };
    let status = exit_status(release, &result);
    match result.and_then(|metrics| metrics.line()) {
        Ok(line) => println!("{line}"),
        Err(error) => eprintln!("bench_sftp: {error}"),
    }
    ExitCode::from(status)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn metrics() -> Metrics {
        Metrics {
            upload: 70.0,
            download: 140.0,
            openssh_upload: 100.0,
            openssh_download: 200.0,
            parallel3: 82.0,
            idle: Echo {
                complete: true,
                p99_ms: 5.0,
                samples: 1000,
            },
            busy: Echo {
                complete: true,
                p99_ms: 55.0,
                samples: 1000,
            },
            progressed: true,
        }
    }

    fn complete_echo(frames: &[u32], tail: &[u8]) -> bool {
        let mut bytes: Vec<_> = frames.iter().flat_map(|seq| seq.to_be_bytes()).collect();
        bytes.extend_from_slice(tail);
        let mut stream = EchoStream::new(3);
        for chunk in bytes.chunks(3) {
            stream.receive(chunk, Instant::now());
        }
        stream.complete()
    }

    #[test]
    fn echo_accepts_ordered_frames_across_chunk_boundaries() {
        assert!(complete_echo(&[0, 1, 2], &[]));
    }

    #[test]
    fn echo_rejects_reordered_frames() {
        let mut m = metrics();
        m.busy.complete = complete_echo(&[0, 2, 1], &[]);
        assert!(!m.passes());
        m.busy.complete = true;
        m.idle.complete = complete_echo(&[0, 2, 1], &[]);
        assert!(!m.passes());
    }

    #[test]
    fn echo_rejects_short_stream() {
        assert!(!complete_echo(&[0, 1], &[]));
    }

    #[test]
    fn echo_rejects_duplicate_frame() {
        assert!(!complete_echo(&[0, 1, 1, 2], &[]));
    }

    #[test]
    fn echo_rejects_out_of_range_frame() {
        assert!(!complete_echo(&[0, 1, 2, u32::MAX], &[]));
    }

    #[test]
    fn echo_rejects_trailing_partial_frame() {
        for len in 1..4 {
            assert!(!complete_echo(&[0, 1, 2], &[0; 3][..len]));
        }
    }

    #[test]
    fn budget_passes_at_seventy_percent() {
        assert!(metrics().passes());
    }

    #[test]
    fn budget_fails_below_seventy_percent() {
        assert!(!Metrics { upload: 69.99, ..metrics() }.passes());
        assert!(!Metrics { download: 139.99, ..metrics() }.passes());
    }

    #[test]
    fn echo_budget_is_idle_p99_plus_fifty_ms() {
        let mut m = metrics();
        assert!(m.passes());
        m.busy.p99_ms += 0.01;
        assert!(!m.passes());
        m.idle.p99_ms += 1.0;
        assert!(m.passes());
        m.progressed = false;
        assert!(!m.passes());
    }

    #[test]
    fn median_of_five_runs() {
        assert_eq!(median([8.0, 3.0, 200.0, 1.0, 7.0]), 7.0);
    }

    #[test]
    fn missing_echo_samples_fail() {
        let mut m = metrics();
        m.idle.samples = 999;
        assert!(!m.passes());
        let mut m = metrics();
        m.busy.samples = 999;
        assert!(!m.passes());
    }

    #[test]
    fn line_has_every_key_once() {
        let line = metrics().line().unwrap();
        assert_eq!(line.lines().count(), 1);
        let fields: Vec<_> = line
            .strip_prefix("PERF sftp ")
            .unwrap()
            .split_whitespace()
            .map(|f| {
                let (key, value) = f.split_once('=').unwrap();
                (key, value.parse::<f64>().unwrap())
            })
            .collect();
        assert_eq!(
            fields,
            [
                ("upload_ratio", 0.7),
                ("download_ratio", 0.7),
                ("upload_mibps", 70.0),
                ("download_mibps", 140.0),
                ("openssh_upload_mibps", 100.0),
                ("openssh_download_mibps", 200.0),
                ("parallel3_mibps", 82.0),
                ("echo_idle_p99_ms", 5.0),
                ("echo_busy_p99_ms", 55.0),
                ("echo_samples", 1000.0),
                ("runs", 5.0),
            ]
        );
    }

    #[test]
    fn openssh_syncs_each_destination_before_the_end_marker() {
        assert_eq!(
            batch_command(Direction::Upload, "local", "/remote"),
            "lmkdir start\nput -f local /remote\nlmkdir done\n"
        );
        assert_eq!(
            batch_command(Direction::Download, "local", "/remote"),
            "lmkdir start\nget -f /remote local\nlmkdir done\n"
        );
    }

    fn stall_ms(window: u64, observations: &[(u64, u64)]) -> u128 {
        let ms = Duration::from_millis;
        let polls: Vec<_> = observations.iter().map(|&(at, moved)| (ms(at)..ms(at), moved)).collect();
        max_stall(ms(window), &polls).as_millis()
    }

    #[test]
    fn busy_stall_spans_adjacent_seconds() {
        assert_eq!(stall_ms(2000, &[(0, 8), (80, 8), (100, 10), (1000, 10), (1700, 10), (1720, 20)]), 1640);
    }

    #[test]
    fn busy_stall_includes_both_window_edges() {
        assert_eq!(stall_ms(2000, &[(0, 4), (1080, 4), (1100, 8)]), 1100);
        assert_eq!(stall_ms(2000, &[(0, 4), (980, 4), (1000, 8), (2010, 12)]), 1020);
        assert_eq!(stall_ms(2000, &[(0, 4), (2000, 4)]), 2000);
        assert_eq!(stall_ms(1980, &[(0, 4), (980, 4), (1000, 8)]), 1000);
    }

    #[test]
    fn delayed_counter_read_cannot_shorten_the_stall_bound() {
        let ms = Duration::from_millis;
        let polls = [(ms(0)..ms(0), 4), (ms(900)..ms(990), 4), (ms(999)..ms(1000), 8)];
        assert_eq!(max_stall(ms(1950), &polls), ms(1050));
    }

    #[test]
    fn zero_echo_samples_emit_a_diagnostic_and_fail_the_budget() {
        for idle in [false, true] {
            let mut m = metrics();
            let empty = if idle { &mut m.idle } else { &mut m.busy };
            *empty = Echo {
                complete: true,
                p99_ms: f64::NAN,
                samples: 0,
            };
            let diagnostic = m.line().unwrap_err().to_string();
            assert!(diagnostic.contains("no valid echo samples"));
            assert_eq!(exit_status(true, &Ok(m)), 1);
        }
    }

    #[test]
    fn exit_status_prefers_environment_error() {
        let fail = Ok(Metrics { upload: 1.0, ..metrics() });
        assert_eq!(exit_status(false, &fail), 2);
        assert_eq!(exit_status(true, &Err("transfer timed out".into())), 2);
        assert_eq!(exit_status(true, &fail), 1);
        assert_eq!(exit_status(true, &Ok(metrics())), 0);
    }
}
