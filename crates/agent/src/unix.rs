//! Startup, commands and layout of the agent on Linux and macOS, with a Unix socket. Kept sessions have independent
//! holders (session/mod.rs). The socket is public. Admission belongs to serve.rs and access.rs.
//!
//! Require an agent-owned root protected against other writers and private data storage.
//! Keep the exclusive flock for the sampler's lifetime and never unlink the lock. Only its
//! owner may clean benchmark files, touch history or replace the socket.
//!
//! Only the lock owner trims launchd's existing stderr file. Never follow links or
//! truncate a shared inode. Linux leaves stderr retention to the journal.
//! SIGTERM only writes to a nonblocking socket in the signal handler. A worker runs the
//! same shutdown as agent.stop (serve.rs) before restoring the original exit signal.

use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Read};
use std::net::Shutdown;
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicI32, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use rokan_collect::Request;

#[cfg(any(test, target_os = "macos"))]
use crate::LOG_LIMIT;
#[cfg(target_os = "linux")]
use crate::pages;
use crate::{Limits, Ring, STATUS_WAIT, Sampler, bench, copy, log, manage, next_beat, now, remaining, serve, source};

const STOP_POLL: Duration = Duration::from_millis(100);
pub const LIMITS: Limits = Limits {
    idle: Duration::from_secs(300),
    line: Duration::from_secs(10),
    reply: Duration::from_secs(120),
    disks: Duration::from_secs(10),
    heartbeat: Duration::from_secs(60),
    firewall_confirm: Duration::from_secs(60),
    bench: rokan_bench::Scale::FULL,
    #[cfg(test)]
    bench_net: None,
    bench_timeout: Duration::from_secs(30),
};

pub struct Layout {
    pub root: PathBuf,
}

impl Layout {
    pub fn system() -> Self {
        Self {
            root: "/opt/rokan-agent".into(),
        }
    }

    pub fn data(&self) -> PathBuf {
        self.root.join("data")
    }

    pub fn socket(&self) -> PathBuf {
        self.root.join("agent.sock")
    }

    pub fn users(&self) -> PathBuf {
        self.root.join("users")
    }

    pub fn program(&self) -> PathBuf {
        self.root.join("bin/rokan-agent")
    }
}

pub fn run(layout: &Layout, proc: &Path) -> io::Result<()> {
    run_with_limits(layout, proc, LIMITS)
}

pub fn run_with_limits(layout: &Layout, proc: &Path, limits: Limits) -> io::Result<()> {
    let owner = unsafe { libc::geteuid() };
    let root = fs::symlink_metadata(&layout.root)?;
    if !root.is_dir() || root.uid() != owner || root.mode() & 0o022 != 0 {
        return Err(io::Error::other("the agent root must belong to the agent and not be writable by others"));
    }
    let directory = layout.data();
    if let Err(error) = fs::DirBuilder::new().mode(0o700).create(&directory)
        && error.kind() != ErrorKind::AlreadyExists
    {
        return Err(error);
    }
    let metadata = fs::symlink_metadata(&directory)?;
    if !metadata.is_dir() || metadata.uid() != owner || metadata.mode() & 0o077 != 0 {
        return Err(io::Error::other(
            "the data directory must belong to the agent and be closed to group and others",
        ));
    }
    umask();
    let lock = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .custom_flags(libc::O_NOFOLLOW)
        .open(directory.join("lock"))?;
    if !flock(&lock)? {
        log(format_args!("already running"));
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    if let Err(error) = trim_log(&layout.root) {
        log(format_args!("rokan-agent: log cleanup: {:?}", error.kind()));
    }
    let mut manager = serve::Server::manager(layout, proc.to_owned(), &limits);
    manage::guard::recover(&manager);
    manage::sites::apply::recover(&manager);
    manage::security::fail2ban::recover(&manager);
    manage::acme::recover(&manager);
    manage::plugin::recover(&manager);
    if let Some(home) = bench::home() {
        rokan_bench::clean(&home.join(".cache/rokan-bench"), unsafe { libc::geteuid() });
    }
    let start = now();
    let ring = Arc::new(Ring::open(&directory.join("history"), start)?);
    if let Err(error) = fs::remove_file(layout.socket())
        && error.kind() != ErrorKind::NotFound
    {
        return Err(error);
    }
    let mut sampler = Sampler::new(proc.to_owned(), ring.clone());
    sampler.record(start);
    let listener = UnixListener::bind(layout.socket())?;
    fs::set_permissions(layout.socket(), fs::Permissions::from_mode(0o666))?;
    let disks = proc.to_owned();
    if !manager.native_mac() {
        match manage::stats::start(layout, &manager) {
            Ok(handle) => manager.stats_handle = Some(Arc::new(handle)),
            Err(e) => log(format_args!("rokan-agent: stats startup: {e}")),
        }
    }
    match crate::latency::start(&directory) {
        Ok(latency) => manager.latency = Some(latency),
        Err(error) => log(format_args!("rokan-agent: latency startup: {error}")),
    }
    let server = serve::Server::with_manager(layout, manager, ring, limits, move || source::disks(&disks), |code| std::process::exit(code));
    handle_term(server.clone())?;
    manage::acme::renew::schedule(&server.manager)?;
    #[cfg(target_os = "linux")]
    manage::tunnel::start(&server.manager)?;
    thread::Builder::new().spawn(move || serve::serve(&server, &listener))?;
    loop {
        let left = next_beat();
        #[cfg(target_os = "linux")]
        pages::release();
        thread::sleep(left);
        sampler.record(now());
    }
}

fn handle_term(server: Arc<serve::Server>) -> io::Result<()> {
    static NOTIFY: AtomicI32 = AtomicI32::new(-1);
    extern "C" fn signal(_: libc::c_int) {
        unsafe {
            libc::write(NOTIFY.load(Ordering::Relaxed), b"x".as_ptr().cast(), 1);
        }
    }
    let (mut reader, writer) = UnixStream::pair()?;
    writer.set_nonblocking(true)?;
    NOTIFY.store(writer.as_raw_fd(), Ordering::Relaxed);
    if unsafe { libc::signal(libc::SIGTERM, signal as *const () as libc::sighandler_t) } == libc::SIG_ERR {
        return Err(io::Error::last_os_error());
    }
    thread::Builder::new().spawn(move || {
        let _writer = writer;
        if reader.read_exact(&mut [0]).is_ok() {
            server.shutdown();
            unsafe {
                libc::signal(libc::SIGTERM, libc::SIG_DFL);
                libc::raise(libc::SIGTERM);
            }
        }
    })?;
    Ok(())
}

pub fn connect(layout: &Layout) -> io::Result<()> {
    bridge(UnixStream::connect(layout.socket())?)
}

pub(crate) fn bridge(stream: UnixStream) -> io::Result<()> {
    let mut writer = stream.try_clone()?;
    thread::Builder::new().spawn(move || {
        let _ = copy(&mut io::stdin().lock(), &mut writer);
        let _ = writer.shutdown(Shutdown::Write);
    })?;
    copy(&mut &stream, &mut io::stdout().lock())
}

pub fn status(layout: &Layout) -> io::Result<Option<Vec<u8>>> {
    ask(layout, Request::Status, Instant::now() + STATUS_WAIT)
}

pub fn stop(layout: &Layout) -> io::Result<()> {
    let deadline = Instant::now() + STATUS_WAIT;
    let lock = match OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW).open(layout.data().join("lock")) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
        lock => lock?,
    };
    let mut asked = false;
    loop {
        if flock(&lock)? {
            return Ok(());
        }
        if !asked {
            match ask(layout, Request::Stop, deadline) {
                Ok(Some(_)) => asked = true,
                Ok(None) => return Err(ErrorKind::PermissionDenied.into()),
                Err(_) => {}
            }
        }
        let left = remaining(deadline).ok_or_else(|| io::Error::other("the agent did not stop"))?;
        thread::sleep(left.min(STOP_POLL));
    }
}

fn ask(layout: &Layout, request: Request, deadline: Instant) -> io::Result<Option<Vec<u8>>> {
    crate::ask(UnixStream::connect(layout.socket())?, request, deadline)
}

/// One call of the vendored contract cases through the agent's own script call (tests/plugin_api.rs): the manifest in
/// `dir/plugin.json` and the checks a host makes, the managed services stopped first when asked, `ctx` as this host
/// gives it (`/etc/os-release`). Returns the log entries and `{"ok": …}` or `{"error": {"kind", "message"}}`.
#[doc(hidden)]
#[allow(clippy::too_many_arguments)]
pub fn plugin_contract_call(
    engine: &Path,
    dir: &Path,
    data: &Path,
    function: &str,
    args: Option<serde_json::Value>,
    old_version: Option<String>,
    source_version: Option<String>,
    stop_services: bool,
) -> (Vec<String>, serde_json::Value) {
    use rokan_plugin_core::call::{self, Function, Kind};
    use rokan_plugin_core::manifest::Manifest;
    let manager = serve::Server::manager(&Layout::system(), "/proc".into(), &LIMITS);
    let invalid = |message: String| call::Error { kind: Kind::Args, message };
    let mut logs = Vec::new();
    let result = (|| {
        let manifest = fs::read(dir.join("plugin.json")).map_err(|e| invalid(e.to_string()))?;
        let manifest = Manifest::from_json(&manifest).map_err(invalid)?;
        let errors = manifest.validate();
        if !errors.is_empty() {
            return Err(invalid(format!("plugin.toml: {}", errors.join("; "))));
        }
        let function = Function::parse(function).map_err(invalid)?;
        call::check_call(&manifest, &function, args.as_ref()).map_err(invalid)?;
        call::check_options(&function, old_version.as_deref(), stop_services).map_err(invalid)?;
        let ctx = manage::plugin::run::host_ctx(&manager, &manifest, dir, data, old_version.as_deref(), source_version.as_deref());
        if stop_services {
            call::stop_services(&manifest, &ctx, &mut |line| logs.push(line))?;
        }
        manage::plugin::run::call(engine, &manifest, ctx, &function, args, &|| false, &mut |line| logs.push(line))
    })();
    let reply = match result {
        Ok(value) => serde_json::json!({ "ok": value }),
        Err(error) => serde_json::json!({ "error": error }),
    };
    (logs, reply)
}

pub(crate) fn umask() -> libc::mode_t {
    unsafe { libc::umask(0o077) }
}

pub(crate) fn flock(file: &File) -> io::Result<bool> {
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
        return Ok(true);
    }
    let error = io::Error::last_os_error();
    if error.kind() == ErrorKind::WouldBlock { Ok(false) } else { Err(error) }
}

#[cfg(any(test, target_os = "macos"))]
fn trim_log(root: &Path) -> io::Result<()> {
    let file = match OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(root.join("agent.log"))
    {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
        opened => opened?,
    };
    let meta = file.metadata()?;
    if meta.is_file() && meta.nlink() == 1 && meta.uid() == unsafe { libc::geteuid() } {
        file.set_permissions(fs::Permissions::from_mode(0o600))?;
        if meta.len() > LOG_LIMIT as u64 {
            file.set_len(0)?;
        }
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn diagnostic_invalid_reply() {
    use std::io::Write;

    let dir = tempfile::tempdir().unwrap();
    let layout = Layout { root: dir.path().into() };
    let listener = UnixListener::bind(layout.socket()).unwrap();
    let peer = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = [0; b"agent.status 0\n".len()];
        stream.read_exact(&mut request).unwrap();
        stream.write_all(b"private\x1b 0\n").unwrap();
    });
    let error = ask(&layout, Request::Status, Instant::now() + STATUS_WAIT).unwrap_err();
    peer.join().unwrap();
    assert_eq!(error.to_string(), "unexpected reply");
}

#[cfg(test)]
#[test]
fn diagnostic_log_threshold() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("agent.log");
    trim_log(dir.path()).unwrap();
    assert!(!path.exists());
    for size in [(1 << 20) - 1, 1 << 20, (1 << 20) + 1] {
        fs::File::create(&path).unwrap().set_len(size).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        trim_log(dir.path()).unwrap();
        assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o600);
        assert_eq!(fs::metadata(&path).unwrap().len(), if size > 1 << 20 { 0 } else { size });
    }
    let other = dir.path().join("other");
    fs::rename(&path, &other).unwrap();
    fs::File::create(&other).unwrap().set_len(1 << 21).unwrap();
    std::os::unix::fs::symlink(&other, &path).unwrap();
    assert!(trim_log(dir.path()).is_err());
    assert_eq!(fs::metadata(other).unwrap().len(), 1 << 21);
}
