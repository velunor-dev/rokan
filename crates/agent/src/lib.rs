//! Sampling agent for Linux, macOS and Windows, and the client that talks to it. Each system has its own startup, admission
//! and management: unix.rs with serve.rs, or windows/. What they share is here, in wire.rs (requests and replies),
//! in ring.rs (history), latency.rs and route.rs.
//!
//! Open history and sample at the same timestamp before accepting requests. A point that cannot be written is
//! logged and never ends the agent, not even the first: a full copy-on-write filesystem refuses it. Retry the earliest pending clock
//! rewind even before skipping a duplicate beat (ring.rs).
//!
//! Explicit status denial differs from connection failure. A peer can reject before our write,
//! and macOS can refuse timeout changes while its reply is still readable. Flush bridge writes
//! explicitly. Linux io::copy can splice into sshd's pipe and stall the connection.
//!
//! Logging must tolerate write failure because the agent aborts on panic.

#[cfg(unix)]
pub mod access;
#[cfg(unix)]
mod bench;
#[cfg(any(windows, test))]
#[cfg_attr(not(windows), allow(dead_code))]
mod desk;
#[cfg(unix)]
pub mod exec;
mod latency;
#[cfg(unix)]
mod manage;
#[cfg(target_os = "linux")]
mod pages;
mod ring;
mod route;
#[cfg(unix)]
mod serve;
#[cfg(unix)]
pub mod session;
mod source;
#[cfg(unix)]
mod unix;
#[cfg(unix)]
mod upgrade;
#[cfg(windows)]
mod windows;
mod wire;

use std::fmt;
use std::io::{self, ErrorKind, Read, Write};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rokan_collect::{Head, Point, Reading, Request, sample, summary};

#[cfg(windows)]
pub use self::windows::command;
#[cfg(windows)]
pub(crate) use self::windows::{Limits, Stream};
pub use ring::{CAPACITY, Ring, STEP, Snapshot};
#[cfg(unix)]
pub use serve::Limits;
#[cfg(unix)]
pub(crate) use std::os::unix::net::UnixStream as Stream;
#[cfg(unix)]
pub use unix::{LIMITS, Layout, connect, plugin_contract_call, run, run_with_limits, status, stop};
#[cfg(unix)]
pub(crate) use unix::{bridge, flock, umask};

pub const VERSION: &str = rokan_collect::AGENT_VERSION;

const LOG_LIMIT: usize = 1 << 20;
const FRESH: u64 = 30;
const STATUS_WAIT: Duration = Duration::from_secs(5);
const STATUS_LIMIT: usize = 1024;
const BRIDGE: usize = 64 << 10;

pub struct Sampler {
    proc: PathBuf,
    ring: Arc<Ring>,
    previous: Option<(u64, Reading)>,
    last: Option<u64>,
    cut: Option<u64>,
}

impl Sampler {
    pub fn new(proc: PathBuf, ring: Arc<Ring>) -> Sampler {
        Sampler {
            proc,
            ring,
            previous: None,
            last: None,
            cut: None,
        }
    }

    pub fn beat(&mut self, now: u64) -> io::Result<()> {
        let at = now - now % STEP;
        if self.last.is_some_and(|last| at < last) {
            self.cut = Some(self.cut.map_or(now, |cut| cut.min(now)));
        }
        if let Some(cut) = self.cut {
            self.ring.rewind(cut)?;
            self.cut = None;
        }
        if self.last == Some(at) {
            return Ok(());
        }
        let kept = self.last.is_none() && self.ring.holds(at)?;
        self.last = Some(at);
        let reading = source::reading(&self.proc);
        if reading.is_empty() {
            return Ok(());
        }
        let previous = self.previous.take().filter(|(then, _)| at.checked_sub(*then).is_some_and(|age| age <= FRESH));
        let summary = summary(&sample(previous.as_ref().map(|(_, reading)| reading), &reading));
        self.previous = Some((at, reading));
        if kept { Ok(()) } else { self.ring.write(&Point { at, summary }) }
    }

    fn record(&mut self, now: u64) {
        if let Err(error) = self.beat(now) {
            log(format_args!("rokan-agent: history: {error}"));
        }
    }
}

fn copy(from: &mut impl Read, to: &mut impl Write) -> io::Result<()> {
    let mut chunk = vec![0; BRIDGE];
    loop {
        match from.read(&mut chunk) {
            Ok(0) => return Ok(()),
            Ok(read) => {
                to.write_all(&chunk[..read])?;
                to.flush()?;
            }
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
}

fn ask(mut stream: Stream, request: Request, deadline: Instant) -> io::Result<Option<Vec<u8>>> {
    let timeout = Some(remaining(deadline).ok_or(ErrorKind::TimedOut)?);
    let sent = stream
        .set_write_timeout(timeout)
        .and_then(|()| stream.write_all(request.line().as_bytes()))
        .and_then(|()| stream.write_all(&request.body()));
    let mut reply = Vec::new();
    let mut chunk = [0; STATUS_LIMIT];
    loop {
        if let Some(end) = reply.iter().position(|&byte| byte == b'\n') {
            let length = match Head::parse(&reply[..end]) {
                Some(Head::Error(word)) if word == "denied" => return Ok(None),
                Some(Head::Ok(length)) => length,
                _ => return Err(io::Error::other("unexpected reply")),
            };
            if let Some(body) = reply.get(end + 1..end + 1 + length) {
                return sent.map(|()| Some(body.to_vec()));
            }
        }
        if reply.len() > STATUS_LIMIT {
            return Err(io::Error::other("the reply is too long"));
        }
        if let Err(error) = stream.set_read_timeout(Some(remaining(deadline).ok_or(ErrorKind::TimedOut)?))
            && error.kind() != ErrorKind::InvalidInput
        {
            return Err(error);
        }
        match stream.read(&mut chunk) {
            Ok(0) => return Err(ErrorKind::UnexpectedEof.into()),
            Ok(read) => reply.extend_from_slice(&chunk[..read]),
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
}

pub fn log(line: fmt::Arguments) {
    let _ = writeln!(io::stderr(), "{line}");
}

pub(crate) fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}

fn next_beat() -> Duration {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    Duration::from_secs(STEP) - Duration::new(since.as_secs() % STEP, since.subsec_nanos())
}

pub(crate) fn remaining(deadline: Instant) -> Option<Duration> {
    deadline.checked_duration_since(Instant::now()).filter(|left| !left.is_zero())
}

#[cfg(all(test, unix))]
mod beat {
    use std::fs;
    use std::path::Path;

    use rokan_collect::{PROC_FILES, Point, Summary};
    use tempfile::TempDir;

    use super::*;

    const T: u64 = 1_000_000;

    struct Setup {
        dir: TempDir,
        ring: Arc<Ring>,
    }

    impl Setup {
        fn new() -> Setup {
            let dir = tempfile::tempdir().unwrap();
            let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/proc");
            fs::create_dir_all(dir.path().join("proc/net")).unwrap();
            for name in PROC_FILES {
                fs::copy(fixtures.join(name), dir.path().join("proc").join(name)).unwrap();
            }
            let ring = Arc::new(Ring::open(&dir.path().join("history"), T).unwrap());
            Setup { dir, ring }
        }

        fn sampler(&self) -> Sampler {
            Sampler::new(self.dir.path().join("proc"), self.ring.clone())
        }

        fn put(&self, name: &str, text: &str) {
            fs::write(self.dir.path().join("proc").join(name), text).unwrap();
        }

        fn advance(&self, uptime: u64, busy: u64, idle: u64, received: u64) {
            self.put("stat", &format!("cpu  {busy} 0 0 {idle} 0 0 0 0 0 0\n"));
            self.put("uptime", &format!("{uptime}.00 0.00\n"));
            self.put(
                "net/dev",
                &format!("Inter-|\n face |\n  eth0: {received} 0 0 0 0 0 0 0 {received} 0 0 0 0 0 0 0\n"),
            );
        }

        fn points(&self, now: u64) -> Vec<Point> {
            self.ring.read(0, || now).unwrap().1.points
        }
    }

    fn fixture(at: u64) -> Point {
        Point {
            at,
            summary: Summary {
                memory: Some(250),
                swap: Some(100),
                load: Some(42),
                ..Summary::default()
            },
        }
    }

    #[test]
    fn a_beat_writes_the_point_of_its_ten_seconds() {
        let setup = Setup::new();
        setup.sampler().beat(T + 7).unwrap();
        assert_eq!(setup.points(T + 7), vec![fixture(T)]);
    }

    #[test]
    fn a_restart_in_the_same_tick_keeps_the_point() {
        let setup = Setup::new();
        let special = Point {
            at: T,
            summary: Summary {
                cpu: Some(999),
                rx: Some(12345),
                ..Summary::default()
            },
        };
        setup.ring.write(&special).unwrap();
        setup.sampler().beat(T + 5).unwrap();
        assert_eq!(setup.points(T + 9), vec![special]);
    }

    #[test]
    fn the_same_beat_writes_once() {
        let setup = Setup::new();
        let mut sampler = setup.sampler();
        sampler.beat(T + 3).unwrap();
        setup.put("meminfo", "MemTotal: 2000000 kB\nMemAvailable: 1000000 kB\n");
        sampler.beat(T + 8).unwrap();
        assert_eq!(setup.points(T + 9), vec![fixture(T)]);
        sampler.beat(T + 10).unwrap();
        assert_eq!(setup.points(T + 10)[1].summary.memory, Some(500));
    }

    #[test]
    fn an_empty_reading_leaves_a_hole() {
        let setup = Setup::new();
        let empty = setup.dir.path().join("empty");
        fs::create_dir(&empty).unwrap();
        Sampler::new(empty, setup.ring.clone()).beat(T).unwrap();
        assert_eq!(setup.points(T), vec![]);
        assert!(!setup.ring.holds(T).unwrap());
    }

    #[test]
    fn a_stale_previous_reading_gives_no_rates() {
        let setup = Setup::new();
        let mut sampler = setup.sampler();
        setup.advance(1000, 1000, 5000, 1000);
        sampler.beat(T).unwrap();
        setup.advance(1040, 2000, 10000, 41000);
        sampler.beat(T + 40).unwrap();
        let stale = &setup.points(T + 40)[1].summary;
        assert_eq!((stale.cpu, stale.rx, stale.memory), (None, None, Some(250)));
        setup.advance(1050, 2500, 14500, 51000);
        sampler.beat(T + 50).unwrap();
        let fresh = &setup.points(T + 50)[2].summary;
        assert_eq!((fresh.cpu, fresh.rx, fresh.memory), (Some(100), Some(1000), Some(250)));
    }

    #[test]
    fn a_beat_earlier_than_the_last_rewinds() {
        let setup = Setup::new();
        let mut sampler = setup.sampler();
        for now in [T, T + 50, T + 100] {
            sampler.beat(now).unwrap();
        }
        assert_eq!(setup.points(T + 100).len(), 3);
        let epoch = setup.ring.epoch();
        sampler.beat(T + 2).unwrap();
        assert_eq!(setup.ring.epoch(), epoch + 1);
        assert_eq!(setup.points(T + 100), vec![fixture(T)]);
    }
}
