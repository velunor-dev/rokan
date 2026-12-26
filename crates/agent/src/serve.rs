//! Agent socket service. Authorize peers before reading headers and reserve capacity before
//! spawning workers. Only isolated layouts with a proc fixture may use sibling bin and etc.
//! Anyone can reach the socket. See wire.rs for framing and the log of rejections. A failed accept
//! (no descriptors or memory left) leaves the connection in the backlog, so pause before the next one.
//!
//! See rokan_collect::manage for application errors. A follow owns its stream through the final
//! empty frame. Only a complete heartbeat extends it. Idle sources must call Operation::check
//! between bounded waits.
//!
//! Keep the ring unlocked during normal reply encoding and I/O. Stop takes the program, ring
//! and active work locks in that order, keeping the ring locked through exit. An upgrade must
//! release the firewall write lock before stop invokes recovery. Failure to acknowledge a
//! normal stop aborts it, but replacement still requires restart.
//!
//! `shutdown` is the one way the agent ends what it runs, for agent.stop, an upgrade and SIGTERM.
//! It runs once and every caller waits for it, so none exits while a package manager another
//! waits for still runs. It sets `stopping` under the active lock, where requests are admitted,
//! and before it takes any job slot (manage/job.rs). It takes neither the program nor the ring
//! lock and a caller holds no active lock, so SIGTERM may arrive at any point of a stop.
//! Requests get 4 s to end, plugin scripts are cancelled, package managers are waited for without
//! a limit of our own: the unit's TimeoutStopSec=30min (agent_install.sh) is the limit.
//!
//! An upgrade claims the plugin job slot from its busy check until the agent has stopped. Plugin
//! tasks claim it from before their preparation, so neither starts beside the other and neither
//! waits: they take no program lock. An upgrade may have waited for that lock while a stop began, so
//! it looks for one again once it holds everything.
//!
//! The stalled-reader test peeks at the client's queue through a `TcpStream` made from a duplicate of
//! its descriptor: `UnixStream::peek` is not stable, and `recv` with `MSG_PEEK` is the same call.

use std::io::Write;
use std::os::fd::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, Once, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use rokan_collect::manage::{ManageError, ManageReply, ManageRequest};
use rokan_collect::{Head, REPLY_LIMIT, Request, Unknown};
use rokan_host::Limited;

use crate::access::{self, Caller, Role};
use crate::manage::guard;
pub(crate) use crate::wire::lock;
use crate::wire::{ACCEPT_PAUSE, CONNECTIONS, Place, answer, disks, history, next_request, reject, send, status};
use crate::{Layout, Ring, log, manage, remaining, source};

const FOLLOWS: usize = 4;
const ROUTES: usize = 4;

#[derive(Debug, Clone)]
#[cfg_attr(not(test), derive(Copy))]
pub struct Limits {
    pub idle: Duration,
    pub line: Duration,
    pub reply: Duration,
    pub disks: Duration,
    pub heartbeat: Duration,
    pub firewall_confirm: Duration,
    pub bench: rokan_bench::Scale,
    #[cfg(test)]
    pub(crate) bench_net: Option<(rokan_bench::Endpoints, rokan_bench::Tls)>,
    pub bench_timeout: Duration,
}

pub(crate) struct Server {
    users: PathBuf,
    program: Mutex<PathBuf>,
    pub(crate) manager: manage::Manager,
    source: source::Source,
    ring: Arc<Ring>,
    limits: Limits,
    disks: Arc<Limited<Vec<u8>>>,
    bench: crate::bench::Bench,
    pub(crate) renewal: manage::certs::Renewal,
    connections: Arc<Mutex<usize>>,
    follows: Arc<Mutex<usize>>,
    routes: Arc<Mutex<usize>>,
    active: Mutex<Vec<UnixStream>>,
    drained: Condvar,
    ended: Once,
    dispatch: fn(ManageRequest, &mut Operation<'_>) -> Result<Vec<u8>, ManageError>,
    exit: Box<dyn Fn(i32) + Send + Sync>,
}

impl Server {
    pub(crate) fn manager(layout: &Layout, proc: PathBuf, limits: &Limits) -> manage::Manager {
        let mut execution = crate::exec::Limits::default();
        let mut etc = PathBuf::from("/etc");
        if proc == layout.root.join("proc") && proc != Path::new("/proc") && layout.root != Layout::system().root {
            etc = layout.root.join("etc");
            execution.path = layout.root.join("bin").into();
        }
        manage::Manager {
            proc,
            etc,
            www: "/var/www".into(),
            selinux: "/sys/fs/selinux".into(),
            stats: Arc::default(),
            stats_handle: None,
            latency: None,
            nginx_write: Arc::default(),
            issue: Arc::default(),
            #[cfg(test)]
            test_ca: None,
            probe_port: 80,
            dns_wait: Duration::from_secs(600),
            install: Arc::new(manage::packages::Install::new()),
            logs: "/var/log".into(),
            directory: layout.data(),
            cron_dir: "/etc/cron.d".into(),
            cron_write: Arc::default(),
            security_write: Arc::default(),
            firewall_write: Arc::default(),
            firewall_confirm: limits.firewall_confirm,
            limits: execution,
            plugins: Arc::new(manage::plugin::Plugins::new(
                "/proc/self/exe".into(),
                layout.root.join("plugins"),
                layout.data().join("plugins"),
            )),
            #[cfg(any(test, target_os = "linux"))]
            tunnel_write: Arc::default(),
            #[cfg(any(test, target_os = "linux"))]
            ping: rokan_probe::ping,
        }
    }

    #[cfg(test)]
    pub(crate) fn new(
        layout: &Layout,
        proc: PathBuf,
        ring: Arc<Ring>,
        limits: Limits,
        disks: impl Fn() -> Vec<u8> + Send + Sync + 'static,
        exit: impl Fn(i32) + Send + Sync + 'static,
    ) -> Arc<Server> {
        Self::with_manager(layout, Self::manager(layout, proc, &limits), ring, limits, disks, exit)
    }

    pub(crate) fn with_manager(
        layout: &Layout,
        manager: manage::Manager,
        ring: Arc<Ring>,
        limits: Limits,
        disks: impl Fn() -> Vec<u8> + Send + Sync + 'static,
        exit: impl Fn(i32) + Send + Sync + 'static,
    ) -> Arc<Server> {
        Arc::new(Server {
            users: layout.users(),
            program: Mutex::new(layout.program()),
            source: source::Source::new(manager.proc.clone(), manager.limits.clone()),
            manager,
            ring,
            limits,
            disks: Limited::new(disks),
            bench: crate::bench::Bench::default(),
            renewal: manage::certs::Renewal::default(),
            connections: Arc::default(),
            follows: Arc::default(),
            routes: Arc::default(),
            active: Mutex::default(),
            drained: Condvar::new(),
            ended: Once::new(),
            dispatch: manage::dispatch,
            exit: Box::new(exit),
        })
    }

    fn stop(&self, stream: &mut UnixStream, code: i32) {
        let _held = self.ring.lock();
        {
            let _admission = lock(&self.active);
            if !send(stream, &[b"ok 0\n"], self.limits.reply.min(Duration::from_secs(1))) && code == 0 {
                return;
            }
            self.manager.limits.stopping.store(true, std::sync::atomic::Ordering::Release);
        }
        self.shutdown();
        (self.exit)(code);
    }

    pub(crate) fn shutdown(&self) {
        self.ended.call_once(|| {
            let mut active = lock(&self.active);
            self.manager.limits.stopping.store(true, std::sync::atomic::Ordering::Release);
            self.bench.cancel(None);
            for socket in active.iter() {
                let _ = socket.shutdown(std::net::Shutdown::Both);
            }
            let deadline = Instant::now() + Duration::from_secs(4);
            while !active.is_empty() {
                let Some(left) = remaining(deadline) else {
                    log(format_args!("rokan-agent: management shutdown timed out"));
                    break;
                };
                active = self.drained.wait_timeout(active, left).unwrap_or_else(PoisonError::into_inner).0;
            }
            drop(active);
            guard::recover(&self.manager);
            self.renewal.stop();
            self.manager.install.finish(false);
            self.manager.plugins.stop();
            self.bench.stop();
            if let Some(stats) = &self.manager.stats_handle {
                stats.flush();
            }
        });
    }

    fn reply(&self, caller: &Caller, request: Request, stream: &mut UnixStream, pending: &mut Vec<u8>) -> bool {
        let result = match request {
            Request::Status => Ok(status(&self.ring)),
            Request::Reading => Ok(rokan_collect::encode_reading(&self.source.reading()).into_bytes()),
            Request::Info => self.source.info().map(|info| rokan_collect::encode_info(&info).into_bytes()),
            Request::Stop => {
                let _program = lock(&self.program);
                self.stop(stream, 0);
                return false;
            }
            Request::Bench(body) => {
                let _admission = lock(&self.active);
                if self.manager.limits.check().is_err() {
                    return false;
                }
                self.bench.start(&body, &self.limits, caller).map(|id| id.to_string().into_bytes())
            }
            Request::BenchStatus(id) => Ok(self.bench.status(id).into_bytes()),
            Request::BenchCancel(id) => {
                self.bench.cancel(Some(id));
                Ok(Vec::new())
            }
            Request::Manage(name, body) => {
                let Ok(socket) = stream.try_clone() else { return false };
                let fd = socket.as_raw_fd();
                {
                    let mut active = lock(&self.active);
                    if self.manager.limits.check().is_err() {
                        return false;
                    }
                    active.push(socket);
                }
                let request = ManageRequest::decode(name, &body);
                drop(body);
                let keep = self.manage(caller, request, stream, pending);
                lock(&self.active).retain(|s| s.as_raw_fd() != fd);
                self.drained.notify_all();
                return keep;
            }
            #[cfg(target_os = "macos")]
            Request::Processes if self.manager.native_mac() => {
                let listing = rokan_host::listing();
                let body = rokan_collect::encode_listing(&listing);
                if body.is_empty() || listing.boot.is_empty() {
                    Err("unavailable")
                } else {
                    Ok(body.into_bytes())
                }
            }
            Request::Signal(body) => std::str::from_utf8(&body)
                .ok()
                .and_then(rokan_collect::decode_signal_request)
                .map(|(target, signal)| {
                    #[cfg(target_os = "macos")]
                    if self.manager.native_mac() {
                        return rokan_collect::encode_signalled(rokan_host::signal(&target, signal)).into_bytes();
                    }
                    rokan_collect::encode_signalled(source::signal(&self.manager.proc, &target, signal)).into_bytes()
                })
                .ok_or("invalid"),
            Request::Upgrade(body) => {
                let program = lock(&self.program);
                let Ok(nginx) = self.manager.nginx_write.try_lock() else {
                    return send(stream, &[b"error busy\n"], self.limits.reply);
                };
                let Ok(security) = self.manager.security_write.try_lock() else {
                    return send(stream, &[b"error busy\n"], self.limits.reply);
                };
                let Ok(writes) = self.manager.firewall_write.try_lock() else {
                    return send(stream, &[b"error busy\n"], self.limits.reply);
                };
                #[cfg(any(test, target_os = "linux"))]
                let Ok(_tunnel) = self.manager.tunnel_write.try_lock() else {
                    return send(stream, &[b"error busy\n"], self.limits.reply);
                };
                let Ok(_plugins) = self.manager.plugins.job.claim() else {
                    return send(stream, &[b"error busy\n"], self.limits.reply);
                };
                if self.manager.limits.check().is_err() {
                    return false;
                }
                if self.manager.install.running()
                    || self.manager.issue.running()
                    || self.renewal.running()
                    || guard::pending(&self.manager)
                    || manage::sites::apply::pending(&self.manager)
                {
                    return send(stream, &[b"error busy\n"], self.limits.reply);
                }
                match crate::upgrade::replace(&program, caller.uid, &body) {
                    Ok(()) => {
                        self.manager.limits.stopping.store(true, std::sync::atomic::Ordering::Release);
                        drop(nginx);
                        drop(security);
                        drop(writes);
                        self.stop(stream, 1);
                        return false;
                    }
                    Err(word) => Err(word),
                }
            }
            Request::Processes | Request::Desktop(..) => Err("unsupported"),
            Request::Disks => disks(&self.disks, self.limits.disks),
            Request::History(after) => history(&self.ring, after),
        };
        answer(stream, result, self.limits.reply)
    }

    fn manage(&self, caller: &Caller, request: Result<ManageRequest, ManageError>, stream: &mut UnixStream, pending: &mut Vec<u8>) -> bool {
        let follow = request.as_ref().is_ok_and(ManageRequest::follows);
        let _place = if follow {
            let (counter, limit) = if matches!(request, Ok(ManageRequest::RouteTest { .. })) {
                (&self.routes, ROUTES)
            } else {
                (&self.follows, FOLLOWS)
            };
            let Some(place) = Place::take(counter, limit) else {
                send(stream, &[b"error busy\n"], self.limits.reply);
                return false;
            };
            Some(place)
        } else {
            None
        };
        let mut operation = Operation {
            caller,
            manager: &self.manager,
            renewal: &self.renewal,
            deadline: Instant::now() + self.manager.limits.timeout,
            stream,
            pending,
            limits: &self.limits,
            heartbeat: follow.then(|| Instant::now() + self.limits.heartbeat),
            broken: false,
        };
        let result = request
            .and_then(|request| match request {
                ManageRequest::Heartbeat => Err(ManageError::Invalid),
                ManageRequest::CertRenew { .. } | ManageRequest::CertIssue { .. } | ManageRequest::CertIssueDeploy { .. } | ManageRequest::Package { .. } => {
                    let _program = self.program.try_lock().map_err(|_| ManageError::Busy)?;
                    (self.dispatch)(request, &mut operation)
                }
                request => (self.dispatch)(request, &mut operation),
            })
            .and_then(|body| if follow && body.is_empty() { Ok(()) } else { operation.chunk(&body) });
        if operation.broken {
            return false;
        }
        operation.heartbeat = None;
        if let Err(error) = result {
            let Ok(body) = ManageReply::<()>::Error(error).encode() else { return false };
            if !operation.frame(&body) {
                return false;
            }
        }
        if follow {
            operation.frame(&[]);
        }
        !follow
    }
}

pub(crate) struct Operation<'a> {
    pub(crate) caller: &'a Caller,
    pub(crate) manager: &'a manage::Manager,
    pub(crate) renewal: &'a manage::certs::Renewal,
    pub(crate) deadline: Instant,
    pub(crate) stream: &'a mut UnixStream,
    pending: &'a mut Vec<u8>,
    limits: &'a Limits,
    heartbeat: Option<Instant>,
    broken: bool,
}

impl Operation<'_> {
    pub(crate) fn check(&mut self) -> Result<(), ManageError> {
        self.manager.limits.check()?;
        let deadline = self.heartbeat.unwrap_or(self.deadline);
        remaining(deadline).ok_or(ManageError::Timeout)?;
        let mut fd = libc::pollfd {
            fd: self.stream.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        if unsafe { libc::poll(&mut fd, 1, 0) } < 0 || fd.revents & (libc::POLLHUP | libc::POLLERR) != 0 {
            self.broken = true;
            return Err(ManageError::UNAVAILABLE);
        }
        if self.heartbeat.is_none() || (self.pending.is_empty() && fd.revents == 0) {
            return Ok(());
        }
        match next_request(self.stream, self.pending, self.limits, Some(deadline)) {
            Some(Ok(Request::Manage("manage.heartbeat", body))) if body.is_empty() => {
                self.heartbeat = Some(Instant::now() + self.limits.heartbeat);
                Ok(())
            }
            None if Instant::now() >= deadline => Err(ManageError::Timeout),
            None => {
                self.broken = true;
                Err(ManageError::UNAVAILABLE)
            }
            _ => Err(ManageError::Invalid),
        }
    }

    pub(crate) fn chunk(&mut self, body: &[u8]) -> Result<(), ManageError> {
        if body.is_empty() || body.len() > REPLY_LIMIT {
            return Err(ManageError::Invalid);
        }
        self.check()?;
        if !self.frame(body) {
            self.broken = true;
            return Err(ManageError::UNAVAILABLE);
        }
        Ok(())
    }

    fn frame(&mut self, body: &[u8]) -> bool {
        let mut limit = self.limits.reply;
        if let Some(deadline) = self.heartbeat {
            limit = limit.min(deadline.saturating_duration_since(Instant::now()));
        }
        send(self.stream, &[Head::Ok(body.len()).line().as_bytes(), body], limit)
    }
}

pub(crate) fn serve(server: &Arc<Server>, listener: &UnixListener) {
    for stream in listener.incoming() {
        match stream {
            Ok(stream) => admit(server, stream),
            Err(error) => {
                log(format_args!("rokan-agent: accept: {error}"));
                thread::sleep(ACCEPT_PAUSE);
            }
        }
    }
}

pub(crate) fn admit(server: &Arc<Server>, stream: UnixStream) {
    admit_with(server, stream, access::admit);
}

pub(crate) fn admit_with(server: &Arc<Server>, mut stream: UnixStream, identify: impl FnOnce(&Path, &UnixStream) -> Option<(Role, Caller)>) {
    let Some((Role::Admin, caller)) = identify(&server.users, &stream) else {
        reject("peer denied");
        let _ = stream.write_all(b"error denied\n");
        return;
    };
    if server.manager.limits.check().is_err() {
        return;
    }
    let Some(place) = Place::take(&server.connections, CONNECTIONS) else {
        reject("busy");
        let _ = stream.write_all(b"error busy\n");
        return;
    };
    let server = server.clone();
    if let Err(error) = thread::Builder::new().spawn(move || {
        let _place = place;
        handle(&server, &caller, stream);
    }) {
        log(format_args!("rokan-agent: connection: {error}"));
    }
}

fn handle(server: &Server, caller: &Caller, mut stream: UnixStream) {
    let mut pending = Vec::new();
    while let Some(request) = next_request(&mut stream, &mut pending, &server.limits, None) {
        if server.manager.limits.check().is_err() {
            return;
        }
        let keep = match request {
            Ok(request) => server.reply(caller, request, &mut stream, &mut pending),
            Err(Unknown) => send(&mut stream, &[b"error unsupported\n"], server.limits.reply),
        };
        if !keep {
            return;
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::io::{self, ErrorKind, Read, Write};
    use std::net::TcpStream;
    use std::os::fd::OwnedFd;
    use std::path::Path;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Condvar, Mutex, mpsc};
    use std::thread::sleep;
    use std::time::Instant;

    use rokan_collect::{Head, Point, Summary, decode_history, decode_status};
    use tempfile::TempDir;

    use super::*;
    use crate::wire::{REJECTION_BYTES, fill, take_line};
    use crate::{CAPACITY, STEP, VERSION, now, source};

    const WAIT: Duration = Duration::from_secs(5);

    fn limits() -> Limits {
        Limits {
            idle: Duration::from_secs(30),
            line: Duration::from_secs(1),
            reply: Duration::from_secs(3),
            disks: Duration::from_millis(300),
            ..crate::LIMITS
        }
    }

    fn fixtures() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/proc")
    }

    pub(crate) fn setup(limits: Limits, disks: impl Fn() -> Vec<u8> + Send + Sync + 'static) -> (TempDir, Arc<Ring>, Arc<Server>) {
        let dir = tempfile::tempdir().unwrap();
        let ring = Arc::new(Ring::open(&dir.path().join("history"), now()).unwrap());
        let server = Server::new(&Layout { root: dir.path().into() }, fixtures(), ring.clone(), limits, disks, |_| {});
        (dir, ring, server)
    }

    pub(crate) fn client(server: &Arc<Server>) -> UnixStream {
        let (client, ours) = UnixStream::pair().unwrap();
        client.set_read_timeout(Some(WAIT)).unwrap();
        admit(server, ours);
        client
    }

    fn head(client: &mut UnixStream) -> Option<Head> {
        let mut line = Vec::new();
        let mut byte = [0];
        while client.read(&mut byte).unwrap() == 1 && byte[0] != b'\n' {
            line.push(byte[0]);
        }
        Head::parse(&line)
    }

    pub(crate) fn ask(client: &mut UnixStream, request: &[u8]) -> (Head, Vec<u8>) {
        client.write_all(request).unwrap();
        let head = head(client).unwrap();
        let mut body = vec![0; if let Head::Ok(length) = head { length } else { 0 }];
        client.read_exact(&mut body).unwrap();
        (head, body)
    }

    #[test]
    fn diagnostic_rejections() {
        if std::env::var_os("ROKAN_TEST_REJECTIONS").is_some() {
            let (_dir, _ring, server) = setup(limits(), Vec::new);
            let (mut peer, ours) = UnixStream::pair().unwrap();
            admit_with(&server, ours, |_, _| None);
            assert_eq!(head(&mut peer), Some(error("denied")));
            *lock(&server.connections) = CONNECTIONS;
            assert_eq!(head(&mut client(&server)), Some(error("busy")));
            *lock(&server.connections) = 0;
            let mut stream = client(&server);
            assert_eq!(ask(&mut stream, b"private.unknown 6\nsecret").0, error("unsupported"));
            assert_eq!(ask(&mut stream, b"private! 0\n").0, error("request"));
            *lock(&REJECTION_BYTES) = (1 << 20) - "rokan-agent: rejected: unknown request\n".len();
            for _ in 0..3 {
                assert_eq!(ask(&mut client(&server), b"private.unknown 0\n").0, error("unsupported"));
            }
            return;
        }
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "serve::tests::diagnostic_rejections", "--nocapture"])
            .env("ROKAN_TEST_REJECTIONS", "1")
            .output()
            .unwrap();
        assert!(output.status.success());
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(!stderr.contains("private") && !stderr.contains("secret"));
        assert_eq!(
            stderr.lines().collect::<Vec<_>>(),
            [
                "rokan-agent: rejected: peer denied",
                "rokan-agent: rejected: busy",
                "rokan-agent: rejected: unknown request",
                "rokan-agent: rejected: invalid request",
                "rokan-agent: rejected: unknown request",
                "rokan-agent: rejection log limit reached",
            ]
        );
    }

    #[test]
    fn a_failing_accept_is_retried_after_a_pause() {
        if std::env::var_os("ROKAN_TEST_ACCEPT").is_some() {
            let (dir, _ring, server) = setup(limits(), Vec::new);
            let listener = UnixListener::bind(dir.path().join("test.sock")).unwrap();
            listener.set_nonblocking(true).unwrap();
            thread::spawn(move || serve(&server, &listener));
            sleep(Duration::from_millis(1500));
            return;
        }
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "serve::tests::a_failing_accept_is_retried_after_a_pause", "--nocapture"])
            .env("ROKAN_TEST_ACCEPT", "1")
            .output()
            .unwrap();
        assert!(output.status.success());
        assert_eq!(String::from_utf8(output.stderr).unwrap().matches("rokan-agent: accept: ").count(), 2);
    }

    fn machine(root: &Path) -> Arc<Server> {
        let proc = root.join("proc");
        std::fs::create_dir_all(&proc).unwrap();
        for name in ["stat", "meminfo"] {
            std::fs::copy(fixtures().join(name), proc.join(name)).unwrap();
        }
        let ring = Arc::new(Ring::open(&root.join("history"), now()).unwrap());
        let mut server = Server::new(&Layout { root: root.into() }, proc, ring, limits(), Vec::new, |_| {});
        let limits = crate::exec::Limits {
            path: root.into(),
            ..Default::default()
        };
        Arc::get_mut(&mut server).unwrap().source = source::Source::new(root.join("proc"), limits);
        server
    }

    fn card(root: &Path, vendor: &str, device: &str) -> PathBuf {
        let path = root.join("sys/class/drm/card0/device");
        std::fs::create_dir_all(&path).unwrap();
        std::fs::write(path.join("vendor"), vendor).unwrap();
        std::fs::write(path.join("device"), device).unwrap();
        path
    }

    fn sample(client: &mut UnixStream) -> rokan_collect::Reading {
        let body = ask(client, b"monitor.reading 0\n").1;
        rokan_collect::decode_reading(std::str::from_utf8(&body).unwrap()).unwrap()
    }

    fn configuration(client: &mut UnixStream) -> rokan_collect::Info {
        let body = ask(client, b"monitor.info 0\n").1;
        rokan_collect::decode_info(std::str::from_utf8(&body).unwrap()).unwrap()
    }

    #[test]
    fn linux_agent_answers_processes_unsupported() {
        let (_dir, _ring, server) = setup(limits(), Vec::new);
        let mut stream = client(&server);
        assert_eq!(ask(&mut stream, b"process.list 0\n").0, error("unsupported"));
        assert_eq!(ask(&mut stream, b"process.signal 4\nabc\n").0, error("invalid"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn mac_agent_lists_this_machine() {
        let (_dir, _ring, mut server) = setup(limits(), Vec::new);
        Arc::get_mut(&mut server).unwrap().manager.proc.clear();
        let mut stream = client(&server);
        let (head, body) = ask(&mut stream, b"process.list 0\n");
        assert_eq!(head, Head::Ok(body.len()));
        let pid = std::process::id();
        let mut listing = rokan_collect::decode_listing(std::str::from_utf8(&body).unwrap()).unwrap();
        assert!(listing.processes.iter().any(|p| p.pid == 1 && p.name == "launchd"));
        listing.processes.iter_mut().find(|p| p.pid == pid).unwrap().started_ms = u64::MAX;
        let body = rokan_collect::encode_signal_request(&listing.target(pid).unwrap(), rokan_collect::Signal::Term);
        let request = format!("process.signal {}\n{body}", body.len());
        assert_eq!(ask(&mut stream, request.as_bytes()).1, b"changed\n");
        assert_eq!(ask(&mut stream, b"process.signal 4\nabc\n").0, error("invalid"));
    }

    #[test]
    fn large_cpuinfo_matches_script_and_overflow_is_unavailable() {
        let dir = tempfile::tempdir().unwrap();
        let server = machine(dir.path());
        let file = dir.path().join("proc/cpuinfo");
        let cpu: String = (0..256)
            .map(|n| {
                format!(
                    "processor : {n}\nphysical id : 0\ncore id : {n}\nmodel name : Server\nflags : aes vmx {}\n\n",
                    "sse ".repeat(160)
                )
            })
            .collect();
        assert!(cpu.len() > 128 * 1024);
        std::fs::write(&file, &cpu).unwrap();
        let want = rokan_collect::info(&format!("\n==> cpuinfo <==\n{cpu}\n==> end <==\n"));
        let mut client = client(&server);
        let got = configuration(&mut client);
        assert_eq!(got.cores_logical, Some(256));
        assert_eq!(got.cores_physical, want.cores_physical);
        assert_eq!(got.cpu_model, want.cpu_model);
        assert!(got.aes && got.virt_ext && want.aes && want.virt_ext);
        std::fs::File::create(file).unwrap().set_len(16 * 1024 * 1024 + 1).unwrap();
        assert_eq!(ask(&mut client, b"monitor.info 0\n").0, Head::Error("unavailable".to_owned()));
    }

    #[test]
    fn info_reply_from_fixture_root() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let server = machine(root);
        std::fs::write(root.join("proc/cpuinfo"), include_bytes!("../../collect/tests/data/cpuinfo-x86")).unwrap();
        for disk in ["nvme1n1", "nvme0n1"] {
            let path = root.join("sys/block").join(disk);
            std::fs::create_dir_all(path.join("queue")).unwrap();
            std::fs::write(path.join("size"), "4096\n").unwrap();
            std::fs::write(path.join("queue/rotational"), "0\n").unwrap();
        }
        let dmi = root.join("sys/class/dmi/id");
        std::fs::create_dir_all(&dmi).unwrap();
        std::fs::write(dmi.join("sys_vendor"), "QEMU\n").unwrap();
        card(root, "0x8086\n", "0x46a6\n");
        let info = configuration(&mut client(&server));
        assert_eq!(info.cpu_model, "Intel(R) Xeon(R) CPU E5-2680 v4 @ 2.40GHz");
        assert_eq!((info.cores_physical, info.cores_logical), (Some(2), Some(4)));
        assert_eq!(info.disks.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["nvme0n1", "nvme1n1"]);
        assert!(info.disks.iter().all(|d| d.size == 4096 * 512 && d.ssd == Some(true)));
        assert_eq!(info.virtualization, rokan_collect::Virtualization::Kvm);
        assert_eq!(info.gpus[0].name, "Intel GPU 0x46a6");
        assert_eq!(info.gpus[0].busy, None);
    }

    #[test]
    fn reading_reply_is_the_neutral_encoding() {
        let dir = tempfile::tempdir().unwrap();
        let server = machine(dir.path());
        let path = card(dir.path(), "0x1002\n", "0x744c\n");
        std::fs::write(path.join("gpu_busy_percent"), "37\n").unwrap();
        std::fs::write(path.join("mem_info_vram_used"), "42\n").unwrap();
        let mut client = client(&server);
        let reading = sample(&mut client);
        assert!(reading.cpu.is_some() && reading.memory.is_some());
        let cards = reading.gpu.unwrap();
        assert_eq!(cards.len(), 1);
        assert_eq!((cards[0].busy, cards[0].vram_used), (Some(0.37), Some(42)));
        assert_eq!(configuration(&mut client).gpus, cards);
        std::fs::remove_file(path.join("gpu_busy_percent")).unwrap();
        assert_eq!(sample(&mut client).gpu, None);
        assert_eq!(configuration(&mut client).gpus[0].name, "AMD GPU 0x744c");
    }

    #[test]
    fn nvidia_smi_missing_or_failing_gives_no_nvidia_gpu() {
        for script in [None, Some("exit 9"), Some("/bin/sleep 5")] {
            let dir = tempfile::tempdir().unwrap();
            let server = machine(dir.path());
            card(dir.path(), "0x10de", "0x27b8");
            if let Some(script) = script {
                crate::exec::tests::fake(&dir, "nvidia-smi", &format!("echo 'Tesla T4, 50, 1, 2'\n{script}"));
            }
            let mut client = client(&server);
            let start = Instant::now();
            let reading = sample(&mut client);
            assert!(reading.cpu.is_some() && reading.gpu.is_none());
            let info = configuration(&mut client);
            assert!(start.elapsed() < Duration::from_secs(3));
            assert_eq!(info.gpus.len(), 1);
            assert_eq!(info.gpus[0].name, "NVIDIA GPU 0x27b8");
            assert_eq!(info.gpus[0].busy, None);
        }
    }

    #[test]
    fn nvidia_smi_uses_fixed_arguments_and_shares_results_with_info() {
        let dir = tempfile::tempdir().unwrap();
        let server = machine(dir.path());
        card(dir.path(), "0x10de", "0x27b8");
        crate::exec::tests::fake(
            &dir,
            "nvidia-smi",
            r#"[ "$#" = 2 ] && [ "$1" = --query-gpu=name,utilization.gpu,memory.used,memory.total ] &&
            [ "$2" = --format=csv,noheader,nounits ] && echo 'NVIDIA, A100, 37, 12, 100'"#,
        );
        let mut client = client(&server);
        let cards = sample(&mut client).gpu.unwrap();
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0].name, "NVIDIA, A100");
        std::fs::remove_file(dir.path().join("nvidia-smi")).unwrap();
        assert_eq!(configuration(&mut client).gpus, cards);
    }

    fn rest(client: &mut UnixStream) -> Vec<u8> {
        let mut rest = Vec::new();
        if let Err(error) = client.read_to_end(&mut rest) {
            assert_eq!(error.kind(), ErrorKind::ConnectionReset);
        }
        rest
    }

    fn error(word: &str) -> Head {
        Head::Error(word.to_owned())
    }

    #[test]
    fn agent_version_matches_package() {
        assert_eq!(VERSION, env!("CARGO_PKG_VERSION"));
        let (_dir, ring, server) = setup(limits(), Vec::new);
        let (_, body) = ask(&mut client(&server), b"agent.status 0\n");
        let status = decode_status(std::str::from_utf8(&body).unwrap()).unwrap();
        let expected = format!("protocol 1\nversion 0.1.0\nnow {}\nepoch {}\nstep 10\n", status.now, ring.epoch());
        assert_eq!(body, expected.as_bytes());
    }

    #[test]
    fn unknown_name_is_unsupported() {
        let (_dir, _ring, server) = setup(limits(), Vec::new);
        let mut stream = client(&server);
        stream
            .write_all(b"nginx.reload 0\nmanage.unknown 2\n{}monitor.unknown 2\n{}agent.status 0\n")
            .unwrap();
        for _ in 0..3 {
            let mut reply = [0; b"error unsupported\n".len()];
            stream.read_exact(&mut reply).unwrap();
            assert_eq!(&reply, b"error unsupported\n");
        }
        let (_, status) = ask(&mut stream, b"");
        assert!(decode_status(std::str::from_utf8(&status).unwrap()).is_some());
    }

    #[test]
    fn desktop_requests_are_unsupported_here() {
        let (_dir, _ring, server) = setup(limits(), Vec::new);
        let mut stream = client(&server);
        for request in [
            "desktop.picture 24\n{\"monitor\":0,\"known\":\"\"}",
            "desktop.settings 0\n",
            "desktop.set 16\n{\"preview\":true}",
            "desktop.settings 5\nwrong",
            "desktop.set 5\nwrong",
        ] {
            assert_eq!(ask(&mut stream, request.as_bytes()).0, error("unsupported"), "{request}");
        }
        assert!(matches!(ask(&mut stream, b"agent.status 0\n").0, Head::Ok(_)));
    }

    #[test]
    fn malformed_line_closes() {
        let (_dir, _ring, server) = setup(limits(), Vec::new);
        for line in [
            "agent.status",
            "agent.status +0",
            "agent.status x",
            "Agent.status 0",
            "agent.st atus 0",
            "agent..status 0",
            ".status 0",
            "agent. 0",
            "status",
            "history 7",
            "bench-status 71",
            "op 2",
            &format!("agent.status {:0>51}", 0),
        ] {
            let mut stream = client(&server);
            writeln!(stream, "{line}").unwrap();
            assert_eq!(rest(&mut stream), b"error request\n", "{line}");
        }
    }

    #[test]
    fn bench_start_rejects_invalid_specs() {
        let (_dir, _ring, server) = setup(limits(), Vec::new);
        let mut stream = client(&server);
        for body in [
            "items cpu\ndir \n",
            r#"{"items":[],"dir":""}"#,
            r#"{"items":["cpu","cpu"],"dir":""}"#,
            r#"{"items":["other"],"dir":""}"#,
            r#"{"items":["disk"],"dir":""}"#,
            r#"{"items":["disk"],"dir":"/tmp/\u0000"}"#,
        ] {
            let request = format!("bench.start {}\n{body}", body.len());
            assert_eq!(ask(&mut stream, request.as_bytes()).0, error("request"));
        }
    }

    #[test]
    fn oversized_body_never_runs() {
        let (_dir, _ring, mut server) = setup(limits(), Vec::new);
        Arc::get_mut(&mut server).unwrap().dispatch = |_, _| panic!("oversized request was dispatched");
        let mut stream = client(&server);
        stream.write_all(b"manage.log_search 1048577\n").unwrap();
        assert_eq!(rest(&mut stream), b"error request\n");
    }

    const FOLLOW: &[u8] = b"manage.log_follow 19\n{\"path\":\"messages\"}";
    pub(crate) const ROUTE: &[u8] = b"manage.route_test 48\n{\"route\":{\"target\":\"224.0.0.1\",\"method\":\"icmp\"}}";
    const HEARTBEAT: &[u8] = b"manage.heartbeat 0\n";

    fn follow(_: ManageRequest, operation: &mut Operation<'_>) -> Result<Vec<u8>, ManageError> {
        operation.chunk(
            &ManageReply::Data {
                data: "ready",
                truncated: false,
            }
            .encode()?,
        )?;
        loop {
            operation.check()?;
            sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn management_errors_are_json_and_follow_ends_with_zero() {
        let (_dir, _ring, mut server) = setup(limits(), Vec::new);
        Arc::get_mut(&mut server).unwrap().dispatch = |_, _| Err(ManageError::UNAVAILABLE);
        let mut stream = client(&server);
        let json = format!(r#"{{"path":"messages","keyword":"{}"}}"#, "字".repeat(100));
        let request = format!("manage.log_search {}\n{json}", json.len()).into_bytes();
        stream.write_all(&request[..32]).unwrap();
        let (header, body) = ask(&mut stream, &[&request[32..], b"agent.status 0\n"].concat());
        assert_eq!(header, Head::Ok(body.len()));
        assert_eq!(body, br#"{"error":"unavailable"}"#);
        assert!(decode_status(std::str::from_utf8(&ask(&mut stream, b"").1).unwrap()).is_some());
        assert_eq!(ask(&mut stream, b"manage.log_search 1\n{").1, br#"{"error":"invalid"}"#);
        assert_eq!(ask(&mut stream, FOLLOW).1, br#"{"error":"unavailable"}"#);
        assert_eq!(head(&mut stream), Some(Head::Ok(0)));
        let (_dir, _ring, mut other) = setup(limits(), Vec::new);
        Arc::get_mut(&mut other).unwrap().dispatch = |_, operation| {
            operation.chunk(
                &ManageReply::Data {
                    data: "first",
                    truncated: false,
                }
                .encode()?,
            )?;
            Err(ManageError::Failed {
                message: "permission denied\n".into(),
            })
        };
        let mut stream = client(&other);
        assert_eq!(ask(&mut stream, FOLLOW).1, br#"{"data":"first","truncated":false}"#);
        let (header, body) = ask(&mut stream, b"");
        assert_eq!(header, Head::Ok(body.len()));
        assert_eq!(body, br#"{"error":"failed","message":"permission denied\n"}"#);
        assert_eq!(
            ManageReply::<()>::decode(&body),
            Ok(ManageReply::Error(ManageError::Failed {
                message: "permission denied\n".into()
            }))
        );
        assert_eq!(head(&mut stream), Some(Head::Ok(0)));
    }

    #[test]
    fn bad_heartbeat_framing_closes_the_follow() {
        let (_dir, _ring, mut server) = setup(limits(), Vec::new);
        Arc::get_mut(&mut server).unwrap().dispatch = follow;
        let mut stream = client(&server);
        assert_eq!(ask(&mut stream, FOLLOW).1, br#"{"data":"ready","truncated":false}"#);
        stream.write_all(b"manage.heartbeat 1048577\n").unwrap();
        assert_eq!(rest(&mut stream), b"error request\n");
    }

    #[test]
    fn incomplete_body_times_out() {
        let (_dir, _ring, server) = setup(
            Limits {
                line: Duration::from_millis(200),
                ..limits()
            },
            Vec::new,
        );
        let mut stream = client(&server);
        stream.write_all(b"manage.log_search 100\n{").unwrap();
        assert!(rest(&mut stream).is_empty());
    }

    #[test]
    fn connection_limit_twelve_and_follow_limit_four() {
        let (_dir, _ring, mut server) = setup(limits(), Vec::new);
        Arc::get_mut(&mut server).unwrap().dispatch = follow;
        let mut clients: Vec<_> = (0..12).map(|_| client(&server)).collect();
        for c in &mut clients {
            assert!(matches!(ask(c, b"agent.status 0\n").0, Head::Ok(_)));
        }
        assert_eq!(rest(&mut client(&server)), b"error busy\n");
        for c in &mut clients[..4] {
            assert_eq!(ask(c, FOLLOW).1, br#"{"data":"ready","truncated":false}"#);
        }
        assert_eq!(ask(&mut clients[4], FOLLOW).0, error("busy"));
        assert!(matches!(ask(&mut clients[5], b"agent.status 0\n").0, Head::Ok(_)));
        drop(clients.remove(0));
        let until = Instant::now() + WAIT;
        while *lock(&server.follows) == 4 {
            assert!(Instant::now() < until);
            sleep(Duration::from_millis(10));
        }
        assert_eq!(ask(&mut clients[5], FOLLOW).1, br#"{"data":"ready","truncated":false}"#);
    }

    #[test]
    fn route_test_ends_with_its_client() {
        let (_dir, _ring, mut server) = setup(limits(), Vec::new);
        Arc::get_mut(&mut server).unwrap().dispatch = follow;
        let mut clients = Vec::new();
        for request in [FOLLOW, ROUTE] {
            for _ in 0..4 {
                let mut stream = client(&server);
                assert_eq!(ask(&mut stream, request).1, br#"{"data":"ready","truncated":false}"#);
                clients.push(stream);
            }
        }
        assert_eq!(ask(&mut client(&server), ROUTE).0, error("busy"));
        drop(clients.pop());
        let until = Instant::now() + WAIT;
        while *lock(&server.routes) == 4 {
            assert!(Instant::now() < until);
            sleep(Duration::from_millis(10));
        }
        assert_eq!(ask(&mut client(&server), ROUTE).1, br#"{"data":"ready","truncated":false}"#);
    }

    #[test]
    fn follow_stops_without_heartbeat() {
        let heartbeat = Duration::from_millis(400);
        let (_dir, _ring, mut server) = setup(Limits { heartbeat, ..limits() }, Vec::new);
        Arc::get_mut(&mut server).unwrap().dispatch = follow;
        let mut stream = client(&server);
        assert_eq!(ask(&mut stream, FOLLOW).1, br#"{"data":"ready","truncated":false}"#);
        for _ in 0..3 {
            sleep(heartbeat / 2);
            stream.write_all(HEARTBEAT).unwrap();
        }
        let last = Instant::now();
        assert_eq!(ask(&mut stream, b"").1, br#"{"error":"timeout"}"#);
        assert!(last.elapsed() >= heartbeat - Duration::from_millis(30));
        assert_eq!(head(&mut stream), Some(Head::Ok(0)));
        assert!(rest(&mut stream).is_empty());
        assert_eq!(*lock(&server.follows), 0);
    }

    fn widest(at: u64) -> Point {
        Point {
            at,
            summary: Summary {
                cpu: Some(1000),
                memory: Some(1000),
                swap: Some(1000),
                load: Some(u32::MAX),
                rx: Some(u64::MAX),
                tx: Some(u64::MAX),
                read: Some(u64::MAX),
                written: Some(u64::MAX),
            },
        }
    }

    #[test]
    fn a_line_without_its_newline_by_the_limit_is_refused() {
        let (_dir, _ring, server) = setup(limits(), Vec::new);
        let mut client = client(&server);
        let longest = format!("agent.status {:0>50}\n", 0);
        assert_eq!(longest.len(), 64);
        let (head, body) = ask(&mut client, longest.as_bytes());
        assert!(matches!(head, Head::Ok(_)));
        assert!(decode_status(std::str::from_utf8(&body).unwrap()).is_some());

        client.write_all(format!("agent.status {:0>51}\nagent.status 0\n", 0).as_bytes()).unwrap();
        assert_eq!(rest(&mut client), b"error request\n");
    }

    struct Pieces(Vec<&'static [u8]>);

    impl Read for Pieces {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            let Some(piece) = self.0.first_mut() else { return Ok(0) };
            let read = piece.len().min(buffer.len());
            buffer[..read].copy_from_slice(&piece[..read]);
            *piece = &piece[read..];
            if piece.is_empty() {
                self.0.remove(0);
            }
            Ok(read)
        }
    }

    fn assemble(pieces: Vec<&'static [u8]>) -> Option<Option<Request>> {
        let (mut source, mut pending) = (Pieces(pieces), Vec::new());
        loop {
            if let Some(line) = take_line(&mut pending) {
                return Some(Request::parse(&line, |_| None).and_then(Result::ok));
            }
            if fill(&mut source, &mut pending).unwrap() == 0 {
                return None;
            }
        }
    }

    #[test]
    fn a_line_in_pieces_is_read_whole() {
        assert_eq!(assemble(vec![b"agent.sta", b"tus 0\n"]), Some(Some(Request::Status)));
        assert_eq!(assemble(vec![b"m", b"onitor.info 00", b"0\n"]), Some(Some(Request::Info)));
        let longest = format!("agent.status {:0>50}\n", 0).leak().as_bytes();
        assert_eq!(assemble(vec![&longest[..30], &longest[30..63], &longest[63..]]), Some(Some(Request::Status)));
        let too_long = format!("agent.status {:0>51}\nagent.status 0\n", 0).leak().as_bytes();
        assert_eq!(assemble(vec![&too_long[..40], &too_long[40..]]), Some(None));
    }

    #[test]
    fn binary_garbage_is_refused() {
        let (_dir, _ring, server) = setup(limits(), Vec::new);
        for garbage in [&b"\x00\xff\xfe\x80garbage\nagent.status 0\n"[..], b"agent.status 0\r\nagent.status 0\n", b"\n"] {
            let mut client = client(&server);
            client.write_all(garbage).unwrap();
            assert_eq!(rest(&mut client), b"error request\n");
        }
    }

    #[test]
    fn a_trickled_line_is_cut_at_its_deadline() {
        let limits = Limits {
            line: Duration::from_millis(300),
            ..limits()
        };
        let (_dir, _ring, server) = setup(limits, Vec::new);
        let mut client = client(&server);
        let started = Instant::now();
        for &byte in b"agent.status 0\n" {
            if client.write_all(&[byte]).is_err() {
                break;
            }
            sleep(Duration::from_millis(100));
        }
        assert_eq!(rest(&mut client), b"");
        assert!(started.elapsed() < WAIT);
    }

    #[test]
    fn an_idle_connection_is_closed() {
        let limits = Limits {
            idle: Duration::from_millis(200),
            ..limits()
        };
        let (_dir, _ring, server) = setup(limits, Vec::new);
        let mut client = client(&server);
        let started = Instant::now();
        assert!(matches!(ask(&mut client, b"agent.status 0\n").0, Head::Ok(_)));
        assert_eq!(rest(&mut client), b"");
        assert!(started.elapsed() >= server.limits.idle);
        assert!(started.elapsed() < WAIT);
    }

    #[test]
    fn a_reply_is_framed_with_its_byte_length() {
        let dir = tempfile::tempdir().unwrap();
        let server = machine(dir.path());
        std::fs::write(dir.path().join("proc/cpuinfo"), "model name: ✓日本\n").unwrap();
        let mut client = client(&server);
        let (head, body) = ask(&mut client, b"monitor.info 0\n");
        assert_eq!(head, Head::Ok(body.len()));
        assert_eq!(rokan_collect::decode_info(std::str::from_utf8(&body).unwrap()).unwrap().cpu_model, "✓日本");
        assert_ne!(body.len(), String::from_utf8(body.clone()).unwrap().chars().count());
        assert!(decode_status(std::str::from_utf8(&ask(&mut client, b"agent.status 0\n").1).unwrap()).is_some());
    }

    #[test]
    fn a_stalled_reader_blocks_neither_the_ring_nor_another_connection() {
        let (_dir, ring, server) = setup(limits(), Vec::new);
        let clock = now();
        let last = clock - clock % STEP;
        for i in 0..CAPACITY {
            ring.write(&widest(last - i * STEP)).unwrap();
        }
        let mut stalled = client(&server);
        let started = Instant::now();
        stalled.write_all(b"monitor.history 11\n{\"after\":0}").unwrap();
        let peeker = TcpStream::from(OwnedFd::from(stalled.try_clone().unwrap()));
        peeker.set_nonblocking(true).unwrap();
        let mut buffer = vec![0; 2 << 20];
        let (mut queued, mut steady) = (0, 0);
        while steady < 5 {
            assert!(started.elapsed() < limits().reply / 2, "the reply never stalled");
            sleep(Duration::from_millis(20));
            let now_queued = peeker.peek(&mut buffer).unwrap_or(0);
            steady = if now_queued > 0 && now_queued == queued { steady + 1 } else { 0 };
            queued = now_queued;
        }
        assert!(queued < 1 << 20);

        let writing = Instant::now();
        ring.write(&widest(last)).unwrap();
        assert!(writing.elapsed() < Duration::from_millis(500));
        let mut other = client(&server);
        assert!(decode_status(std::str::from_utf8(&ask(&mut other, b"agent.status 0\n").1).unwrap()).is_some());
        let (framed, body) = ask(&mut other, b"monitor.history 11\n{\"after\":0}");
        assert_eq!(framed, Head::Ok(body.len()));
        assert!(body.len() > 1_000_000);
        assert!(decode_history(std::str::from_utf8(&body).unwrap()).unwrap().points.len() >= 8600);
        assert!(started.elapsed() < limits().reply);

        let mut others: Vec<_> = (2..CONNECTIONS).map(|_| client(&server)).collect();
        for client in &mut others {
            assert!(matches!(ask(client, b"agent.status 0\n").0, Head::Ok(_)));
        }
        let mut busy = 0;
        loop {
            assert!(started.elapsed() < limits().reply + WAIT, "the stalled connection kept its place");
            let mut extra = client(&server);
            let _ = extra.write_all(b"agent.status 0\n");
            match head(&mut extra) {
                Some(Head::Ok(length)) => {
                    let mut body = vec![0; length];
                    extra.read_exact(&mut body).unwrap();
                    assert!(decode_status(std::str::from_utf8(&body).unwrap()).is_some());
                    break;
                }
                answer => assert_eq!(answer, Some(error("busy"))),
            }
            busy += 1;
            sleep(Duration::from_millis(50));
        }
        assert!(busy > 0);
        assert!(started.elapsed() >= limits().reply);

        peeker.set_nonblocking(false).unwrap();
        assert!(rest(&mut stalled).len() < body.len());
    }

    struct Gate(Arc<(Mutex<bool>, Condvar)>);

    impl Drop for Gate {
        fn drop(&mut self) {
            *self.0.0.lock().unwrap() = true;
            self.0.1.notify_all();
        }
    }

    #[test]
    fn a_stuck_disk_query_runs_once_and_is_unavailable_until_it_returns() {
        let gate = Gate(Arc::new((Mutex::new(false), Condvar::new())));
        let calls = Arc::new(AtomicUsize::new(0));
        let query = {
            let (gate, calls) = (gate.0.clone(), calls.clone());
            move || {
                calls.fetch_add(1, Ordering::SeqCst);
                drop(gate.1.wait_while(gate.0.lock().unwrap(), |open| !*open).unwrap());
                Vec::new()
            }
        };
        let (_dir, _ring, server) = setup(limits(), query);
        let mut waiting: Vec<UnixStream> = (0..3).map(|_| client(&server)).collect();
        for client in &mut waiting {
            client.write_all(b"monitor.disks 0\n").unwrap();
        }
        let mut other = client(&server);
        assert!(matches!(ask(&mut other, b"agent.status 0\n").0, Head::Ok(_)));
        for client in &mut waiting {
            assert_eq!(head(client), Some(error("timeout")));
        }
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        let asked = Instant::now();
        assert_eq!(ask(&mut waiting[0], b"monitor.disks 0\n").0, error("unavailable"));
        assert!(asked.elapsed() < limits().disks);
        assert_eq!(ask(&mut other, b"monitor.disks 0\n").0, error("unavailable"));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert!(matches!(ask(&mut other, b"agent.status 0\n").0, Head::Ok(_)));
        drop(gate);
        let end = Instant::now() + WAIT;
        while ask(&mut other, b"monitor.disks 0\n").0 == error("unavailable") {
            assert!(Instant::now() < end, "the query returned and is still unavailable");
            sleep(Duration::from_millis(5));
        }
        assert_eq!(ask(&mut other, b"monitor.disks 0\n").0, Head::Ok(0));
    }

    #[test]
    fn stop_answers_and_ends_while_it_holds_the_history_lock() {
        let dir = tempfile::tempdir().unwrap();
        let ring = Arc::new(Ring::open(&dir.path().join("history"), now()).unwrap());
        let (ended, endings) = mpsc::channel();
        let exit = {
            let ring = ring.clone();
            move |code| {
                assert_eq!(code, 0);
                let (started, starting) = mpsc::channel();
                let (ring, returned) = (ring.clone(), Arc::new(AtomicBool::new(false)));
                let locker = {
                    let returned = returned.clone();
                    thread::spawn(move || {
                        started.send(()).unwrap();
                        let _lock = ring.lock();
                        returned.load(Ordering::SeqCst)
                    })
                };
                starting.recv_timeout(WAIT).unwrap();
                sleep(Duration::from_millis(50));
                returned.store(true, Ordering::SeqCst);
                ended.send(locker).unwrap();
            }
        };
        let server = Server::new(&Layout { root: dir.path().into() }, fixtures(), ring.clone(), limits(), Vec::new, exit);
        let (mut client, ours) = UnixStream::pair().unwrap();
        let unread = TcpStream::from(OwnedFd::from(ours.try_clone().unwrap()));
        unread.set_nonblocking(true).unwrap();
        let held = ring.lock();
        admit(&server, ours);
        client.write_all(b"agent.stop 0\n").unwrap();
        let started = Instant::now();
        while !matches!(unread.peek(&mut [0; 8]), Err(error) if error.kind() == ErrorKind::WouldBlock) {
            assert!(started.elapsed() < WAIT, "the stop request was never read");
            sleep(Duration::from_millis(10));
        }
        drop(unread);
        client.set_read_timeout(Some(Duration::from_millis(300))).unwrap();
        assert!(client.read(&mut [0; 8]).is_err(), "stop was answered while the history lock was held");
        assert!(endings.try_recv().is_err());
        drop(held);
        client.set_read_timeout(Some(WAIT)).unwrap();
        assert_eq!(head(&mut client), Some(Head::Ok(0)));
        let locker = endings.recv_timeout(WAIT).unwrap();
        assert!(locker.join().unwrap(), "the history lock was let go before the exit returned");
        assert_eq!(rest(&mut client), b"");
        assert!(endings.recv_timeout(Duration::from_millis(100)).is_err());
    }

    #[test]
    fn no_filesystems_is_an_empty_answer() {
        let empty = tempfile::tempdir().unwrap();
        let proc = empty.path().to_owned();
        let (_dir, _ring, server) = setup(limits(), move || source::disks(&proc));
        let mut client = client(&server);
        assert_eq!(ask(&mut client, b"monitor.disks 0\n"), (Head::Ok(0), Vec::new()));
    }

    #[test]
    fn an_upgrade_that_waited_until_the_stop_replaces_nothing() {
        let (_dir, _ring, server) = setup(limits(), Vec::new);
        let (mut client, mut ours) = UnixStream::pair().unwrap();
        server.manager.limits.stopping.store(true, std::sync::atomic::Ordering::Release);
        let caller = Caller {
            uid: 0,
            gid: 0,
            name: "root".into(),
            home: "/".into(),
        };
        let kept = server.reply(&caller, Request::Upgrade(b"{}".to_vec()), &mut ours, &mut Vec::new());
        drop(ours);
        let mut answer = String::new();
        client.read_to_string(&mut answer).unwrap();
        assert_eq!((kept, answer.as_str()), (false, ""));
    }
}
