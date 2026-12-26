//! Each accepted run gets an independent ID so a stale client cannot refresh, drain or cancel its successor.
//! The worker never takes the admission lock. Its progress callbacks check the poll deadline,
//! just as follow sources check their heartbeat between bounded operations. A late poll cannot
//! revive an expired run. A finished result is consumed once or replaced by the next start.

use std::io::Read;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use rokan_bench::{Item, Outcome, Progress, Spec, Stage, encode_outcome, encode_progress};
use rokan_collect::agent::BenchSpec;

use crate::Limits;
use crate::access::Caller;
use crate::serve::lock;

pub(crate) fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from).filter(|path| path.is_absolute())
}

#[derive(Default)]
pub(crate) struct Bench(Mutex<Option<Run>>);

struct Run {
    id: u64,
    worker: JoinHandle<Option<Outcome>>,
    state: Arc<State>,
}

struct State {
    cancel: AtomicBool,
    latest: Mutex<(Progress, Instant)>,
    timeout: Duration,
}

impl State {
    fn update(&self, progress: Option<Progress>) -> Progress {
        let (latest, last_status) = &mut *lock(&self.latest);
        if last_status.elapsed() >= self.timeout {
            self.cancel.store(true, Ordering::Relaxed);
        }
        if let Some(progress) = progress {
            *latest = progress;
        } else {
            *last_status = Instant::now();
        }
        *latest
    }
}

impl Bench {
    pub(crate) fn start(&self, body: &[u8], limits: &Limits, caller: &Caller) -> Result<u64, &'static str> {
        let mut slot = lock(&self.0);
        if slot.as_ref().is_some_and(|run| !run.worker.is_finished()) {
            return Err("busy");
        }
        let spec = BenchSpec::decode(body).ok_or("request")?;
        let mut spec = Spec::from_names(&spec.items, spec.dir).ok_or("request")?;
        if let Ok(rest) = spec.dir.strip_prefix("~") {
            if !caller.home.is_absolute() {
                return Err("request");
            }
            spec.dir = caller.home.join(rest);
        }
        let cleanup = (spec.items.contains(&Item::Disk) && spec.dir == caller.home.join(".cache/rokan-bench")).then_some(caller.uid);
        let stage = if spec.items.contains(&Item::Cpu) {
            Stage::Cpu
        } else if spec.items.contains(&Item::Memory) {
            Stage::Memory
        } else if spec.items.contains(&Item::Disk) {
            Stage::DiskWrite
        } else {
            Stage::NetDown
        };
        let mut bytes = [0; 8];
        std::fs::File::open("/dev/urandom")
            .and_then(|mut file| file.read_exact(&mut bytes))
            .map_err(|_| "worker")?;
        let id = u64::from_ne_bytes(bytes);
        let state = Arc::new(State {
            cancel: AtomicBool::new(false),
            latest: Mutex::new((Progress { stage, fraction: 0.0 }, Instant::now())),
            timeout: limits.bench_timeout,
        });
        let shared = state.clone();
        let scale = limits.bench;
        #[cfg(test)]
        let network = limits.bench_net.clone();
        let worker = thread::Builder::new()
            .spawn(move || {
                if let Some(uid) = cleanup {
                    rokan_bench::clean(&spec.dir, uid);
                }
                let mut report = |progress| {
                    shared.update(Some(progress));
                };
                #[cfg(test)]
                if let Some((endpoints, tls)) = network {
                    return rokan_bench::run_with(&spec, &scale, endpoints, tls, &shared.cancel, &mut report);
                }
                rokan_bench::run(&spec, &scale, &shared.cancel, &mut report)
            })
            .map_err(|_| "busy")?;
        *slot = Some(Run { id, worker, state });
        Ok(id)
    }

    pub(crate) fn status(&self, id: u64) -> String {
        let mut slot = lock(&self.0);
        let Some(run) = slot.as_ref().filter(|r| r.id == id) else {
            return "idle\n".into();
        };
        if !run.worker.is_finished() {
            return format!("running\n{}", encode_progress(&run.state.update(None)));
        }
        let run = slot.take().unwrap();
        match run.worker.join() {
            Ok(Some(outcome)) => format!("done\n{}", encode_outcome(&outcome)),
            Ok(None) if !run.state.cancel.load(Ordering::Relaxed) => "failed resource\n".into(),
            Ok(None) => "cancelled\n".into(),
            Err(_) => "failed worker\n".into(),
        }
    }

    pub(crate) fn cancel(&self, id: Option<u64>) {
        if let Some(run) = lock(&self.0).as_ref().filter(|r| id.is_none_or(|id| r.id == id)) {
            run.state.cancel.store(true, Ordering::Relaxed);
        }
    }

    pub(crate) fn stop(&self) {
        if let Some(run) = lock(&self.0).take() {
            let _ = run.worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::{self, BufRead, BufReader, Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::os::unix::net::UnixStream;
    use std::path::Path;
    use std::thread::sleep;
    use std::time::{Duration, Instant};

    use rokan_bench::{Disk, Endpoints, Item, Network, Scale, Spec, Stage, Tls, decode_outcome, decode_progress};
    use rokan_collect::agent::BenchSpec;
    use rokan_collect::{Head, decode_reading};

    use crate::serve::tests::{ask, client, setup};
    use crate::{LIMITS, Limits};

    const SMALL: Scale = Scale {
        cpu: Duration::from_millis(50),
        memory: Duration::from_millis(50),
        disk_bytes: 1 << 20,
        random: Duration::from_millis(250),
        ..Scale::FULL
    };
    const LONG: Limits = Limits {
        bench: Scale {
            random: Duration::from_secs(10),
            ..SMALL
        },
        ..LIMITS
    };

    #[test]
    fn bench_tilde_expands_to_caller_home() {
        let (dir, _, server) = setup(Limits { bench: SMALL, ..LIMITS }, Vec::new);
        let home = dir.path().join("alice");
        let cache = home.join(".cache/rokan-bench");
        std::fs::create_dir_all(&cache).unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&cache, std::fs::Permissions::from_mode(0o700)).unwrap();
        let old = cache.join(".rokan-bench-111.tmp");
        std::fs::write(&old, "stale").unwrap();
        std::fs::set_permissions(&old, std::fs::Permissions::from_mode(0o600)).unwrap();
        let (mut stream, socket) = UnixStream::pair().unwrap();
        crate::serve::admit_with(&server, socket, |_, _| {
            Some((
                crate::access::Role::Admin,
                crate::access::Caller {
                    name: "alice".into(),
                    home,
                    uid: 12345,
                    gid: 20,
                },
            ))
        });
        let id = start(&mut stream, Path::new("~/.cache/rokan-bench")).unwrap();
        wait_until(|| status(&mut stream, id).starts_with("done\n"));
        assert!(!old.exists());
    }

    fn start(stream: &mut UnixStream, dir: &Path) -> Result<u64, Head> {
        let body = BenchSpec {
            items: vec!["disk"],
            dir: dir.into(),
        }
        .encode()
        .unwrap();
        request_start(stream, body)
    }

    fn request_start(stream: &mut UnixStream, body: Vec<u8>) -> Result<u64, Head> {
        let (head, body) = ask(stream, &frame(rokan_collect::Request::Bench(body)));
        if head != Head::Ok(body.len()) {
            return Err(head);
        }
        Ok(std::str::from_utf8(&body).unwrap().parse().unwrap())
    }

    fn frame(request: rokan_collect::Request) -> Vec<u8> {
        [request.line().into_bytes(), request.body()].concat()
    }

    fn cancel(stream: &mut UnixStream, id: u64) {
        assert_eq!(ask(stream, &frame(rokan_collect::Request::BenchCancel(id))).0, Head::Ok(0));
    }

    fn status(stream: &mut UnixStream, id: u64) -> String {
        let (head, body) = ask(stream, &frame(rokan_collect::Request::BenchStatus(id)));
        assert_eq!(head, Head::Ok(body.len()));
        String::from_utf8(body).unwrap()
    }

    fn wait_until(mut ready: impl FnMut() -> bool) {
        let start = Instant::now();
        while !ready() {
            assert!(start.elapsed() < Duration::from_secs(5));
            sleep(Duration::from_millis(5));
        }
    }

    fn network() -> (TcpListener, Limits) {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let endpoints = Endpoints {
            speed: ("127.0.0.1".into(), port),
            regions: vec![("cf".into(), "127.0.0.1".into(), port)],
        };
        let limits = Limits {
            bench: Scale {
                net: Duration::from_millis(200),
                net_streams: 1,
                ..SMALL
            },
            bench_net: Some((endpoints, Tls::Plain)),
            ..LIMITS
        };
        (listener, limits)
    }

    fn accept(listener: &TcpListener) -> TcpStream {
        let mut stream = None;
        wait_until(|| {
            stream = listener.accept().ok();
            stream.is_some()
        });
        let (stream, _) = stream.unwrap();
        stream.set_nonblocking(false).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
        stream
    }

    fn respond(socket: TcpStream) -> io::Result<()> {
        let mut reader = BufReader::new(&socket);
        let mut writer = &socket;
        loop {
            let mut headers = String::new();
            while !headers.ends_with("\r\n\r\n") {
                if reader.read_line(&mut headers)? == 0 {
                    return Ok(());
                }
            }
            if headers.starts_with("GET ") {
                writer.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 25000000\r\n\r\n")?;
                io::copy(&mut io::repeat(0).take(25_000_000), &mut writer)?;
            } else {
                assert!(headers.starts_with("POST "));
                io::copy(&mut reader.by_ref().take(25_000_000), &mut io::sink())?;
                writer.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")?;
            }
        }
    }

    #[test]
    fn agent_runs_net_against_a_local_server() {
        let (listener, limits) = network();
        let (_root, _, server) = setup(limits, Vec::new);
        let mut stream = client(&server);
        let id = request_start(&mut stream, r#"{"items":["net"],"dir":""}"#.into()).unwrap();
        for stage in [Stage::NetDown, Stage::NetUp] {
            let socket = accept(&listener);
            let reply = status(&mut stream, id);
            assert_eq!(decode_progress(reply.strip_prefix("running\n").unwrap()).unwrap().stage, stage);
            let _ = respond(socket);
        }
        let mut reply = String::new();
        wait_until(|| {
            reply = status(&mut stream, id);
            !reply.starts_with("running")
        });
        let outcome = decode_outcome(reply.strip_prefix("done\n").unwrap()).unwrap();
        let Network::Measured {
            down_mbps: Some(down),
            up_mbps: Some(up),
            latency,
            ..
        } = outcome.network
        else {
            panic!("{outcome:?}")
        };
        assert!(down > 0.0 && up > 0.0);
        assert_eq!(latency[0].region, "cf");
        assert!(latency[0].ms.is_some());
    }

    #[test]
    fn watchdog_cancels_a_net_stage() {
        let (listener, mut limits) = network();
        limits.bench.net = Duration::from_secs(5);
        limits.bench_timeout = Duration::from_millis(200);
        let (_root, _, server) = setup(limits, Vec::new);
        let mut stream = client(&server);
        let id = request_start(&mut stream, r#"{"items":["net"],"dir":""}"#.into()).unwrap();
        let mut socket = accept(&listener);
        let mut request = [0; 3];
        socket.read_exact(&mut request).unwrap();
        assert_eq!(&request, b"GET");
        drop(stream);
        let start = Instant::now();
        io::copy(&mut socket, &mut io::sink()).unwrap();
        let mut stream = client(&server);
        wait_until(|| status(&mut stream, id) == "cancelled\n");
        assert!(start.elapsed() < Duration::from_secs(1));
    }

    struct Limited;
    static DENY_BUFFER: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

    #[global_allocator]
    static ALLOC: Limited = Limited;

    unsafe impl std::alloc::GlobalAlloc for Limited {
        unsafe fn alloc(&self, layout: std::alloc::Layout) -> *mut u8 {
            if layout.size() >= 64 << 20 && DENY_BUFFER.load(std::sync::atomic::Ordering::Relaxed) {
                return std::ptr::null_mut();
            }
            unsafe { std::alloc::System.alloc(layout) }
        }

        unsafe fn dealloc(&self, ptr: *mut u8, layout: std::alloc::Layout) {
            unsafe { std::alloc::System.dealloc(ptr, layout) }
        }
    }

    #[test]
    fn bench_resource_limits_keep_readings_alive() {
        let Ok(kind) = std::env::var("ROKAN_TEST_BENCH_LIMIT") else {
            for limit in [
                "file",
                "memory",
                #[cfg(target_os = "linux")]
                "threads",
                #[cfg(target_os = "linux")]
                "pid",
            ] {
                let dir = tempfile::tempdir().unwrap();
                let output = std::process::Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", "bench::tests::bench_resource_limits_keep_readings_alive"])
                    .env("ROKAN_TEST_BENCH_LIMIT", limit)
                    .env("TMPDIR", dir.path())
                    .output()
                    .unwrap();
                assert!(
                    output.status.success(),
                    "{limit}: {} {}",
                    output.status,
                    String::from_utf8_lossy(&output.stdout)
                );
            }
            return;
        };
        let mut scale = SMALL;
        if kind == "threads" || kind == "pid" {
            scale.cpu = Duration::from_millis(400);
        }
        let (root, _, server) = setup(Limits { bench: scale, ..LIMITS }, Vec::new);
        let mut stream = client(&server);
        let dir = root.path().join("bench");
        let items = match kind.as_str() {
            "file" => {
                let limit = libc::rlimit {
                    rlim_cur: 4096,
                    rlim_max: 4096,
                };
                assert_eq!(unsafe { libc::setrlimit(libc::RLIMIT_FSIZE, &limit) }, 0);
                vec![Item::Cpu, Item::Memory, Item::Disk]
            }
            "memory" => {
                DENY_BUFFER.store(true, std::sync::atomic::Ordering::Relaxed);
                vec![Item::Memory]
            }
            _ => vec![Item::Cpu],
        };
        let body = BenchSpec {
            items: items.into_iter().map(Item::name).collect(),
            dir,
        }
        .encode()
        .unwrap();
        let id = request_start(&mut stream, body).unwrap();
        #[cfg(target_os = "linux")]
        if kind == "threads" || kind == "pid" {
            if std::thread::available_parallelism().unwrap().get() < 2 {
                return;
            }
            // A thread that is still starting aborts the process when it gets no memory, so wait for the first results.
            wait_until(|| {
                let reply = status(&mut stream, id);
                decode_progress(reply.strip_prefix("running\n").unwrap()).unwrap().fraction > 0.0
            });
            let (resource, most) = if kind == "pid" {
                if unsafe { libc::geteuid() } == 0 {
                    return;
                }
                (libc::RLIMIT_NPROC, 1)
            } else {
                // One more MiB is enough for this test, but not for the stack of another thread.
                let pages = std::fs::read_to_string("/proc/self/statm").unwrap();
                let pages: u64 = pages.split(' ').next().unwrap().parse().unwrap();
                let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as u64;
                (libc::RLIMIT_AS, pages * page + (1 << 20))
            };
            let limit = libc::rlimit {
                rlim_cur: most,
                rlim_max: most,
            };
            assert_eq!(unsafe { libc::setrlimit(resource, &limit) }, 0);
        }
        let mut reply = String::new();
        wait_until(|| {
            reply = status(&mut stream, id);
            !reply.starts_with("running")
        });
        if kind == "file" {
            let result = decode_outcome(reply.strip_prefix("done\n").unwrap()).unwrap();
            assert!(result.cpu_multi.is_some() && result.memory_gbps.is_some());
            assert_eq!(result.disk, Disk::Skipped(rokan_bench::Skip::FileLimit));
        } else {
            assert!(reply.starts_with("failed "), "{reply}");
        }
        let (_, body) = ask(&mut stream, b"monitor.reading 0\n");
        assert!(!decode_reading(std::str::from_utf8(&body).unwrap()).unwrap().is_empty());
    }

    #[test]
    fn killed_bench_leaves_no_named_file_in_a_custom_directory() {
        if let Some(dir) = std::env::var_os("ROKAN_TEST_KILLED_BENCH") {
            let spec = Spec {
                items: vec![Item::Disk],
                dir: dir.into(),
            };
            rokan_bench::run(&spec, &SMALL, &std::sync::atomic::AtomicBool::new(false), &mut |p| {
                if p.stage == rokan_bench::Stage::DiskRead {
                    unsafe {
                        libc::raise(libc::SIGKILL);
                    }
                }
            });
            panic!("disk was not measured");
        }
        use std::os::unix::process::ExitStatusExt;
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("custom");
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "bench::tests::killed_bench_leaves_no_named_file_in_a_custom_directory"])
            .env("ROKAN_TEST_KILLED_BENCH", &dir)
            .status()
            .unwrap();
        assert_eq!(status.signal(), Some(libc::SIGKILL));
        assert_eq!(dir.read_dir().unwrap().count(), 0);
    }

    #[test]
    fn stale_bench_client_cannot_cancel_a_new_run() {
        let (root, _, server) = setup(LONG, Vec::new);
        let mut first = client(&server);
        let mut second = client(&server);
        let dir = root.path().join("bench");
        let id = start(&mut first, &dir).unwrap();
        cancel(&mut first, id);
        wait_until(|| status(&mut first, id) == "cancelled\n");
        let next = start(&mut second, &dir).unwrap();
        assert_eq!(status(&mut first, id), "idle\n");
        cancel(&mut first, id);
        sleep(Duration::from_millis(50));
        assert!(status(&mut second, next).starts_with("running"));
        cancel(&mut second, next);
        wait_until(|| status(&mut second, next) == "cancelled\n");
    }

    #[test]
    fn bench_runs_in_the_background_and_reports_done() {
        let (root, _, server) = setup(Limits { bench: SMALL, ..LIMITS }, Vec::new);
        let dir = root.path().join("bench");
        let mut stream = client(&server);
        assert_eq!(status(&mut stream, 0), "idle\n");
        assert_eq!(ask(&mut stream, b"bench.start 3\nbad").0, Head::Error("request".into()));
        let id = start(&mut stream, &dir).unwrap();
        let mut reply = status(&mut stream, id);
        assert!(reply.starts_with("running\n"));
        wait_until(|| {
            if let Some(progress) = reply.strip_prefix("running\n") {
                assert!(decode_progress(progress).is_some());
                reply = status(&mut stream, id);
                return false;
            }
            true
        });
        let outcome = decode_outcome(reply.strip_prefix("done\n").unwrap()).unwrap();
        assert!(matches!(outcome.disk, Disk::Measured { .. }));
        assert!(!dir.exists());
        assert_eq!(status(&mut stream, id), "idle\n");
    }

    #[test]
    fn a_second_bench_is_busy() {
        let (root, _, server) = setup(LONG, Vec::new);
        let dir = root.path().join("bench");
        let mut first = client(&server);
        let id = start(&mut first, &dir).unwrap();
        assert_eq!(start(&mut client(&server), &dir), Err(Head::Error("busy".into())));
        cancel(&mut first, id);
        wait_until(|| status(&mut first, id) == "cancelled\n");
        assert!(!dir.exists());
        assert_eq!(status(&mut first, id), "idle\n");
    }

    #[test]
    fn readings_answer_while_a_bench_runs() {
        let (root, _, server) = setup(LONG, Vec::new);
        let mut stream = client(&server);
        let id = start(&mut stream, &root.path().join("bench")).unwrap();
        let before = Instant::now();
        let mut other = client(&server);
        let (_, body) = ask(&mut other, b"monitor.reading 0\n");
        assert!(!decode_reading(std::str::from_utf8(&body).unwrap()).unwrap().is_empty());
        assert!(matches!(ask(&mut other, b"monitor.history 11\n{\"after\":0}").0, Head::Ok(_)));
        assert_eq!(ask(&mut other, b"monitor.disks 0\n").0, Head::Ok(0));
        assert!(matches!(ask(&mut other, b"manage.heartbeat 0\n").0, Head::Ok(_)));
        assert!(before.elapsed() < Duration::from_secs(1));
        assert!(status(&mut stream, id).starts_with("running\n"));
        cancel(&mut stream, id);
        wait_until(|| status(&mut stream, id) == "cancelled\n");
    }

    #[test]
    fn thirty_seconds_without_status_cancels_and_cleans() {
        let limits = Limits {
            bench_timeout: Duration::from_secs(1),
            ..LONG
        };
        let (root, _, server) = setup(limits, Vec::new);
        let dir = root.path().join("bench");
        let mut stream = client(&server);
        let id = start(&mut stream, &dir).unwrap();
        wait_until(|| dir.is_dir());
        for _ in 0..3 {
            sleep(Duration::from_millis(400));
            assert!(status(&mut stream, id).starts_with("running\n"));
        }
        drop(stream);
        wait_until(|| !dir.exists());
        assert_eq!(status(&mut client(&server), id), "cancelled\n");
    }

    #[test]
    fn stop_cancels_and_cleans() {
        let (root, _, server) = setup(LONG, Vec::new);
        let dir = root.path().join("bench");
        let mut stream = client(&server);
        let id = start(&mut stream, &dir).unwrap();
        wait_until(|| status(&mut stream, id).contains("disk-random"));
        assert_eq!(ask(&mut stream, b"agent.stop 0\n").0, Head::Ok(0));
        wait_until(|| !dir.exists());
    }
}
