//! Process diagnostics. Only the worker waits for disk during normal logging. Each batch
//! opens the current file under the same lock as rotation so other processes never append
//! through a stale descriptor. Export, panic and exit share a bounded flush
//! so a stalled disk cannot block them indefinitely. Startup pruning is best effort.
//! Callers must omit secrets and use Debug-quoted host, addr and user fields for remote data.
//! Ignore third-party modules before formatting: their protocol traces can contain payloads.
//! shortcut: Windows files are created with inherited ACLs and restricted right after, a window as short as one call;
//! create them with OwnerOnly security attributes if that window matters.

mod export;
#[cfg(test)]
mod tests;

pub use export::{Known, export};
pub use log::{Level, log};

use jiff::Timestamp;
use log::{LevelFilter, Log, Metadata, Record};
use std::env;
use std::fs::{self, File};
use std::io::{self, ErrorKind, Write};
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock, mpsc};
use std::thread;
use std::time::{Duration, Instant};

pub const FILE_MAX: u64 = 2 * 1024 * 1024;
pub const FILES: usize = 5;
pub const MAX_AGE: Duration = Duration::from_secs(14 * 24 * 3600);
pub const QUEUE: usize = 4096;

const LOCK_FILE: &str = "rokan.lock";
const LOG_FILES: [&str; FILES] = ["rokan.log", "rokan.1.log", "rokan.2.log", "rokan.3.log", "rokan.4.log"];

pub fn default_dir(home: &Path, development: bool) -> PathBuf {
    let state = env::var_os(if cfg!(windows) { "LOCALAPPDATA" } else { "XDG_STATE_HOME" });
    platform_dir(home, env::consts::OS, state.map(PathBuf::from), development)
}

fn platform_dir(home: &Path, os: &str, state: Option<PathBuf>, development: bool) -> PathBuf {
    let base = state.filter(|path| path.is_absolute());
    let name = if development { "Rokan Dev" } else { "Rokan" };
    match os {
        "macos" => home.join("Library/Logs").join(name),
        "windows" => base.unwrap_or_else(|| home.join("AppData/Local")).join(name).join("Logs"),
        _ => base.unwrap_or_else(|| home.join(".local/state")).join("rokan/logs"),
    }
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') {
            out.extend(c.escape_debug());
        } else {
            out.push(c);
        }
    }
    out
}

fn line(level: Level, target: &str, message: &str) -> String {
    format!("{:.3} {level:5} {} {}\n", Timestamp::now(), escape(target), escape(message))
}

fn private_dir(dir: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    builder.mode(0o700);
    builder.recursive(true).create(dir)?;
    #[cfg(windows)]
    rokan_winsec::protect_path(dir)?;
    #[cfg(unix)]
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    Ok(())
}

fn file(path: &Path, append: bool) -> io::Result<File> {
    let mut options = File::options();
    options.write(true).create(true).append(append).truncate(false);
    #[cfg(unix)]
    options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    let file = options.open(path)?;
    #[cfg(windows)]
    rokan_winsec::protect_path(path)?;
    #[cfg(unix)]
    if file.metadata()?.permissions().mode() & 0o777 != 0o600 {
        file.set_permissions(fs::Permissions::from_mode(0o600))?;
    }
    Ok(file)
}

fn lock(dir: &Path) -> io::Result<File> {
    let lock = file(&dir.join(LOCK_FILE), false)?;
    lock.lock()?;
    Ok(lock)
}

fn prune(dir: &Path) -> io::Result<()> {
    for name in LOG_FILES {
        let path = dir.join(name);
        if let Some(meta) = optional(fs::symlink_metadata(&path))?
            && meta.modified()?.elapsed().is_ok_and(|age| age > MAX_AGE)
        {
            fs::remove_file(path)?;
        }
    }
    Ok(())
}

fn optional<T>(result: io::Result<T>) -> io::Result<Option<T>> {
    match result {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        other => other.map(Some),
    }
}

#[derive(Default)]
struct Batch {
    lines: Vec<(String, usize)>,
    pending: usize,
}

impl Batch {
    fn push(&mut self, text: String, count: usize) {
        self.lines.push((text, count));
        self.pending += count;
    }

    fn dropped(&mut self, count: usize) {
        if count > 0 {
            self.push(line(Level::Warn, "diag", &format!("dropped={count}")), count);
        }
    }

    fn write(&mut self, dir: &Path, startup: bool) -> io::Result<()> {
        let _lock = lock(dir)?;
        if startup {
            let _ = prune(dir);
        }
        let mut current = file(&dir.join(LOG_FILES[0]), true)?;
        let mut size = current.metadata()?.len();
        for (text, count) in &self.lines {
            current.write_all(text.as_bytes())?;
            self.pending -= count;
            size += text.len() as u64;
            if size > FILE_MAX {
                current.sync_data()?;
                drop(current);
                for i in (1..FILES).rev() {
                    optional(fs::rename(dir.join(LOG_FILES[i - 1]), dir.join(LOG_FILES[i])))?;
                }
                current = file(&dir.join(LOG_FILES[0]), true)?;
                size = 0;
            }
        }
        current.sync_data()
    }
}

enum Command {
    Write { text: String, dropped: usize, urgent: bool },
    Flush(mpsc::Sender<()>, usize),
}

pub struct Writer {
    tx: mpsc::SyncSender<Command>,
    dropped: AtomicUsize,
}

impl Writer {
    pub fn open(dir: &Path, banner: &str) -> io::Result<Writer> {
        Self::start(dir, banner, Duration::from_secs(30))
    }

    fn start(dir: &Path, banner: &str, retry: Duration) -> io::Result<Writer> {
        private_dir(dir)?;
        let offset = crate::zone::system().to_offset(Timestamp::now());
        let mut batch = Batch::default();
        batch.push(line(Level::Info, "diag", &format!("{banner} offset={offset}")), 1);
        batch.write(dir, true)?;
        let (tx, rx) = mpsc::sync_channel(QUEUE);
        let dir = dir.to_owned();
        thread::Builder::new().name("diagnostics".into()).spawn(move || run(&dir, rx, retry))?;
        Ok(Writer {
            tx,
            dropped: AtomicUsize::new(0),
        })
    }

    pub fn flush(&self) {
        let deadline = Instant::now() + Duration::from_secs(2);
        let (tx, rx) = mpsc::channel();
        let dropped = self.dropped.swap(0, Ordering::Relaxed);
        let mut command = Command::Flush(tx, dropped);
        while Instant::now() < deadline {
            match self.tx.try_send(command) {
                Ok(()) => {
                    let _ = rx.recv_timeout(deadline.saturating_duration_since(Instant::now()));
                    return;
                }
                Err(mpsc::TrySendError::Full(pending)) => command = pending,
                Err(mpsc::TrySendError::Disconnected(_)) => break,
            }
            thread::sleep(Duration::from_millis(10).min(deadline.saturating_duration_since(Instant::now())));
        }
        self.dropped.fetch_add(dropped, Ordering::Relaxed);
    }
}

impl Log for Writer {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.level() <= Level::Info || (metadata.level() == Level::Debug && verbose())
    }

    fn log(&self, record: &Record<'_>) {
        if !self.enabled(record.metadata()) || record.module_path().is_some_and(|m| !m.starts_with("rokan_") && !m.starts_with("vte::")) {
            return;
        }
        let text = line(record.level(), record.target(), &record.args().to_string());
        let dropped = self.dropped.swap(0, Ordering::Relaxed);
        let entry = Command::Write {
            text,
            dropped,
            urgent: record.level() == Level::Error,
        };
        if self.tx.try_send(entry).is_err() {
            self.dropped.fetch_add(dropped + 1, Ordering::Relaxed);
        }
    }

    fn flush(&self) {
        self.flush();
    }
}

fn run(dir: &Path, rx: mpsc::Receiver<Command>, retry: Duration) {
    let mut batch = Batch::default();
    let mut retry_at = None;
    while let Ok(mut command) = rx.recv() {
        let deadline = Instant::now() + Duration::from_secs(1);
        let mut flush = None;
        let lost = std::mem::take(&mut batch.pending);
        batch.dropped(lost);
        loop {
            match command {
                Command::Flush(done, dropped) => {
                    batch.dropped(dropped);
                    flush = Some(done);
                    break;
                }
                Command::Write { text, dropped, urgent } => {
                    batch.dropped(dropped);
                    batch.push(text, 1);
                    if urgent || batch.lines.len() >= QUEUE {
                        break;
                    }
                }
            }
            let Ok(next) = rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) else {
                break;
            };
            command = next;
        }
        if !batch.lines.is_empty() && retry_at.is_none_or(|at| Instant::now() >= at) {
            let result = if retry_at.is_some() { private_dir(dir) } else { Ok(()) };
            retry_at = result.and_then(|()| batch.write(dir, false)).err().map(|_| Instant::now() + retry);
        }
        batch.lines.clear();
        if let Some(done) = flush {
            let _ = done.send(());
        }
    }
}

static DIR: OnceLock<PathBuf> = OnceLock::new();

pub fn install(dir: &Path, banner: &str) -> io::Result<()> {
    static INSTALL: Mutex<()> = Mutex::new(());
    let _guard = INSTALL.lock().unwrap();
    if DIR.get().is_some() {
        return Err(ErrorKind::AlreadyExists.into());
    }
    let writer = Writer::open(dir, banner)?;
    log::set_boxed_logger(Box::new(writer)).map_err(|_| ErrorKind::AlreadyExists)?;
    DIR.set(dir.to_owned()).map_err(|_| ErrorKind::AlreadyExists)?;
    set_verbose(false);
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if thread::current().name() != Some("diagnostics") {
            log::error!(target: "panic", "{info}");
            flush();
        }
        previous(info);
    }));
    Ok(())
}

pub fn dir() -> Option<PathBuf> {
    DIR.get().cloned()
}

pub fn set_verbose(on: bool) {
    log::set_max_level(if on { LevelFilter::Debug } else { LevelFilter::Info });
}

pub fn verbose() -> bool {
    log::max_level() == LevelFilter::Debug
}

pub fn flush() {
    if DIR.get().is_some() {
        log::logger().flush();
    }
}
