//! Only managed sites are admitted. Disabled sites remain queryable. Malformed
//! datagrams cannot be attributed reliably, so drops are receiver-wide.
//! Only the first packet per site and day reads the published admission keys.
//! Atomic publication lets that read run without the disk or delta lock.
//! The receiver sleeps until a datagram arrives. Closing the other end of `woken` ends it.
mod aggregate;
mod classify;
mod geo;
mod hll;
mod receive;
mod store;
#[cfg(test)]
mod tests;

use super::{Manager, Reply, file_error, nginx, sites};
use crate::{Layout, serve::lock};
use aggregate::Day;
use rokan_collect::{
    manage::{ManageError, ManageReply},
    sites::{StoredSite, domain_key, valid_name},
    stats::*,
};
use std::{
    collections::HashMap,
    fs, io,
    os::{
        fd::AsRawFd,
        unix::net::{UnixDatagram, UnixStream},
    },
    path::{Path, PathBuf},
    sync::{Arc, Mutex, atomic::Ordering},
    thread,
    time::Duration,
};

fn local(at: i64) -> libc::tm {
    let mut tm = unsafe { std::mem::zeroed() };
    unsafe {
        libc::localtime_r(&(at as _), &mut tm);
    }
    tm
}
fn label(tm: &libc::tm) -> String {
    format!("{:04}-{:02}-{:02}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday)
}
fn date(now: i64, ago: i32) -> String {
    let mut tm = local(now);
    tm.tm_hour = 12;
    tm.tm_mday -= ago;
    tm.tm_isdst = -1;
    unsafe {
        libc::mktime(&mut tm);
    }
    label(&tm)
}

#[derive(Default)]
struct Pending {
    days: HashMap<(String, String), Day>,
    errors: HashMap<String, Vec<StatsError>>,
    dropped: HashMap<String, u64>,
}

#[derive(Default)]
pub(crate) struct State {
    failure: Mutex<Option<String>>,
    sites: Mutex<HashMap<String, Option<Vec<String>>>>,
    pending: Mutex<Pending>,
    keys: Mutex<HashMap<(String, String), aggregate::Keys>>,
    geo: geo::Database,
    io: Mutex<store::Disk>,
    retention: Mutex<Option<u16>>,
}
impl State {
    fn set_site(&self, name: &str, domains: Option<Vec<String>>) {
        lock(&self.sites).insert(name.into(), domains);
    }
    pub(super) fn update(&self, site: &StoredSite) {
        let settings = &site.settings;
        self.set_site(
            &settings.name,
            (site.enabled && settings.stats).then(|| settings.domains.iter().map(|s| domain_key(s)).collect()),
        );
    }
    pub(super) fn forget(&self, directory: &Path, name: &str, delete: bool) -> Result<(), ManageError> {
        let mut disk = lock(&self.io);
        let mut sites = lock(&self.sites);
        if delete {
            remove_site(
                &Layout {
                    root: directory.parent().unwrap().into(),
                },
                name,
            )
            .map_err(file_error)?;
            lock(&self.keys).retain(|(site, _), _| site != name);
            lock(&self.pending).remove(name);
            disk.retry.remove(name);
        }
        sites.remove(name);
        Ok(())
    }
    fn receive(&self, root: &Path, packet: &[u8], now: i64) {
        let Some(e) = receive::parse(packet) else {
            *lock(&self.pending).dropped.entry(date(now, 0)).or_default() += 1;
            return;
        };
        let sites = lock(&self.sites);
        let Some(Some(domains)) = sites.get(&e.site) else { return };
        let at = e.at_ms / 1000;
        if at > now + 3600 {
            return;
        }
        let tm = local(at);
        let day = label(&tm);
        if day < date(now, i32::from(self.retention()) - 1) {
            return;
        }
        let key = (e.site.clone(), day);
        let mut keys = lock(&self.keys);
        let admitted = match keys.entry(key.clone()) {
            std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::hash_map::Entry::Vacant(entry) => {
                let path = store::site_dir(root, &key.0).join(format!("{}.json", key.1));
                match store::read_day(&path) {
                    Ok(data) => entry.insert(data.keys()),
                    Err(e) => {
                        crate::log(format_args!("rokan-agent: stats day: {e}"));
                        return;
                    }
                }
            }
        };
        let mut pending = lock(&self.pending);
        pending
            .days
            .entry(key)
            .or_default()
            .add(admitted, tm.tm_hour as usize, &e, domains, || self.geo.country(e.ip));
        if e.status >= 400 {
            let errors = pending.errors.entry(e.site).or_default();
            let row = StatsError {
                at_ms: e.at_ms,
                method: e.method,
                path: e.path,
                ip: e.ip.to_string(),
                status: e.status,
                ua: e.ua,
            };
            let index = errors.partition_point(|r| r.at_ms >= row.at_ms);
            errors.insert(index, row);
            errors.truncate(500);
        }
    }
    fn retention(&self) -> u16 {
        lock(&self.retention).unwrap_or(30)
    }
}
pub(crate) fn remove_site(layout: &Layout, name: &str) -> io::Result<()> {
    if !valid_name(name) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let root = layout.data().join("stats");
    let deleted = root.join(format!(".deleted-{}", crate::now()));
    match fs::rename(store::site_dir(&root, name), &deleted) {
        Ok(()) => {
            if let Err(e) = fs::remove_dir_all(&deleted) {
                crate::log(format_args!("rokan-agent: stats cleanup: {e}"));
            }
            Ok(())
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

pub(super) fn refresh_socket(manager: &Manager, scan: &nginx::Scan) -> Result<(), ManageError> {
    if let Some(handle) = &manager.stats_handle
        && let Some(group) = nginx::worker_group(scan, &manager.limits)
    {
        receive::permissions(&handle.socket, Some(group)).map_err(file_error)?;
    }
    Ok(())
}

pub(crate) struct StatsHandle {
    socket: PathBuf,
    state: Arc<State>,
    root: PathBuf,
    workers: Mutex<Option<(UnixStream, [thread::JoinHandle<()>; 2])>>,
    stopping: Arc<std::sync::atomic::AtomicBool>,
}
impl StatsHandle {
    fn running(&self) -> bool {
        lock(&self.workers)
            .as_ref()
            .is_some_and(|(_, threads)| threads.iter().all(|t| !t.is_finished()))
    }
    pub(crate) fn flush(&self) {
        if self.stopping.load(Ordering::Acquire)
            && let Some((wake, workers)) = lock(&self.workers).take()
        {
            drop(wake);
            for worker in workers {
                let _ = worker.join();
            }
        }
        if let Err(e) = self.state.flush(&self.root, crate::now() as i64) {
            crate::log(format_args!("rokan-agent: stats: {e}"));
        }
    }
}
pub(crate) fn start(layout: &Layout, manager: &Manager) -> io::Result<StatsHandle> {
    start_workers(layout, manager).inspect_err(|e| {
        *lock(&manager.stats.failure) = Some(format!("Statistics startup failed: {e}"));
    })
}
fn start_workers(layout: &Layout, manager: &Manager) -> io::Result<StatsHandle> {
    let root = layout.data().join("stats");
    let state = manager.stats.clone();
    *lock(&state.retention) = Some(store::settings(&root)?.retention_days);
    for site in sites::store::all(manager).map_err(|e| io::Error::other(e.word()))? {
        state.update(&site);
    }
    let dir = if layout.root == Layout::system().root {
        PathBuf::from("/run/rokan-agent")
    } else {
        layout.root.join("run/rokan-agent")
    };
    let group = manager
        .etc
        .join("nginx/nginx.conf")
        .exists()
        .then(|| nginx::worker_group(&nginx::scan(manager), &manager.limits))
        .flatten();
    let socket = receive::bind(&dir, group)?;
    socket.set_nonblocking(true)?;
    let (wake, woken) = UnixStream::pair()?;
    let secs = 60;
    #[cfg(feature = "net-test")]
    let secs = std::env::var("ROKAN_STATS_FLUSH_SECS")
        .ok()
        .and_then(|s| s.parse().ok())
        .filter(|&n| n > 0)
        .unwrap_or(secs);
    let (lifetime, stopped) = std::sync::mpsc::channel::<()>();
    let writer_state = state.clone();
    let writer_root = root.clone();
    let writer = thread::Builder::new().spawn(move || {
        loop {
            if let Err(e) = writer_state.flush(&writer_root, crate::now() as i64) {
                crate::log(format_args!("rokan-agent: stats: {e}"));
            }
            if stopped.recv_timeout(Duration::from_secs(secs)) != Err(std::sync::mpsc::RecvTimeoutError::Timeout) {
                break;
            }
        }
    })?;
    let reader = state.clone();
    let read_root = root.clone();
    let receiver = thread::Builder::new().spawn(move || {
        let _lifetime = lifetime;
        let mut buf = [0; 2049];
        while awake(&socket, &woken) {
            match socket.recv(&mut buf) {
                Ok(n) => reader.receive(&read_root, if n < buf.len() { &buf[..n] } else { &[] }, crate::now() as i64),
                Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted) => {}
                Err(e) => {
                    crate::log(format_args!("rokan-agent: stats socket: {e}"));
                    *lock(&reader.failure) = Some(format!("Statistics socket failed: {e}"));
                    break;
                }
            }
        }
    });
    let receiver = match receiver {
        Ok(thread) => thread,
        Err(e) => {
            let _ = writer.join();
            return Err(e);
        }
    };
    if let Err(e) = geo::start(state.clone(), &layout.data(), manager.limits.clone(), secs) {
        state.geo.failed();
        crate::log(format_args!("rokan-agent: country database startup: {e}"));
    }
    Ok(StatsHandle {
        socket: dir.join("stats.sock"),
        state,
        root,
        workers: Mutex::new(Some((wake, [receiver, writer]))),
        stopping: manager.limits.stopping.clone(),
    })
}

fn awake(socket: &UnixDatagram, woken: &UnixStream) -> bool {
    let mut fds = [socket.as_raw_fd(), woken.as_raw_fd()].map(|fd| libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    });
    unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, -1) };
    fds[1].revents == 0
}

pub(super) fn dispatch(manager: &Manager, request: rokan_collect::manage::ManageRequest) -> Reply {
    use rokan_collect::manage::ManageRequest::*;
    let root = manager.directory.join("stats");
    let state = &manager.stats;
    if matches!(request, SiteStats { .. } | SiteStatsErrors { .. }) && !manager.stats_handle.as_ref().is_some_and(|handle| handle.running()) {
        return Err(ManageError::Unavailable {
            reason: Some(lock(&state.failure).clone().unwrap_or_else(|| "Statistics collection is not running".into())),
        });
    }
    match request {
        SiteStats { query } => ManageReply::Data {
            data: state.query(&root, query.site.as_deref(), query.range, crate::now() as i64)?,
            truncated: false,
        }
        .encode(),
        SiteStatsErrors { site, limit } => ManageReply::Data {
            data: state.errors(&root, site.as_deref(), limit)?,
            truncated: false,
        }
        .encode(),
        SiteStatsSettings => ManageReply::Data {
            data: StatsSettings {
                retention_days: state.retention(),
            },
            truncated: false,
        }
        .encode(),
        SiteStatsSettingsSave { settings } => {
            state.save(&root, settings)?;
            ManageReply::Data { data: (), truncated: false }.encode()
        }
        _ => Err(ManageError::Invalid),
    }
}
