//! pending.json publishes a durable list of paths, original mode/uid/gid and
//! digest, and intended digest. Numbered backups stay private until the journal
//! has been unlinked and its parent synced. Recovery never overwrites a third
//! version. Callers doing revision checks hold the same lock through locked().
//! An advisory lock on the existing private data directory also excludes the
//! Linux uninstaller before a journal exists, including during installation.
//! Unlock explicitly: concurrent forks can briefly retain the file description.
//! A durable no-reload marker covers writes before the first reload attempt.
//! Recovery reloads active nginx when the marker is absent.
//! After admission the transaction has its own deadline and no client socket.

use crate::manage::{
    Manager, Program, exec, file_error,
    files::{create_new, dir_mode, sync_parent, trusted, under_parent, write_mode},
    nginx,
};
use libc::{gid_t, uid_t};
use rokan_collect::manage::{ManageError, ManageReply};
use rokan_collect::sites::{ApplyOutcome, NginxStatus, Pending};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{self, Read};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::MutexGuard;
use std::time::{Duration, Instant};

type Original = (u32, uid_t, gid_t, String);
type Journal = Vec<(PathBuf, Option<Original>, Option<String>)>;

pub(crate) enum Edit {
    Write {
        path: PathBuf,
        content: Vec<u8>,
        mode: u32,
        owner: Option<(uid_t, gid_t)>,
        exclusive: bool,
    },
    Remove {
        path: PathBuf,
    },
}

impl Edit {
    pub(in crate::manage) fn write(path: PathBuf, content: Vec<u8>) -> Self {
        Self::Write {
            path,
            content,
            mode: 0o600,
            owner: None,
            exclusive: false,
        }
    }

    fn execute(&self) -> io::Result<()> {
        match self {
            Self::Write {
                path,
                content,
                mode,
                exclusive: true,
                ..
            } => create_new(path, content, *mode),
            Self::Write {
                path, content, mode, owner, ..
            } => write_mode(path, content, *mode, *owner),
            Self::Remove { path } => remove(path),
        }
    }
}

#[derive(PartialEq)]
pub(crate) enum Kind {
    Form,
    Include(String),
    Text,
}

pub(in crate::manage) fn root(manager: &Manager) -> PathBuf {
    manager.etc.join("nginx/rokan")
}
pub(in crate::manage) fn digest(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

pub(crate) fn pending(manager: &Manager) -> bool {
    !manager.native_mac() && root(manager).join("pending.json").try_exists().unwrap_or(true)
}

pub(in crate::manage) struct Reservation(File);

impl Drop for Reservation {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

pub(in crate::manage) fn reservation(manager: &Manager) -> Result<Reservation, ManageError> {
    let file = File::open(&manager.directory).map_err(file_error)?;
    if !crate::flock(&file).map_err(file_error)? {
        return Err(ManageError::Busy);
    }
    Ok(Reservation(file))
}

pub(in crate::manage) fn lock(manager: &Manager) -> Result<(Reservation, MutexGuard<'_, ()>), ManageError> {
    let guard = manager.nginx_write.try_lock().map_err(|_| ManageError::Busy)?;
    manager.limits.check()?;
    if pending(manager) || manager.install.running() {
        return Err(ManageError::Busy);
    }
    Ok((reservation(manager)?, guard))
}

pub(crate) fn state(manager: &Manager) -> Pending {
    let dir = root(manager);
    let read = |name: &str| current(&dir.join(name)).ok().flatten().and_then(|(_, bytes)| String::from_utf8(bytes).ok());
    if pending(manager) {
        if let Some(message) = read("pending/error") {
            return Pending::RestoreFailed { message };
        }
        return Pending::None;
    }
    read("restored")
        .and_then(|s| s.parse().ok())
        .map_or(Pending::None, |at| Pending::Restored { at })
}

fn remove(path: &Path) -> io::Result<()> {
    match under_parent(path, |p| fs::remove_file(p).and_then(|()| sync_parent(p))) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

pub(super) fn current(path: &Path) -> io::Result<Option<(fs::Metadata, Vec<u8>)>> {
    under_parent(path, |path| {
        let mut file = match File::options()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
            .open(path)
        {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            result => result?,
        };
        let meta = file.metadata()?;
        if !meta.is_file() || meta.nlink() != 1 {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let mut data = Vec::new();
        file.read_to_end(&mut data)?;
        Ok(Some((meta, data)))
    })
}

fn prepare(dir: &Path, edits: &[Edit]) -> Result<(), ManageError> {
    let backups = dir.join("pending");
    dir_mode(dir, 0o755, None).map_err(file_error)?;
    dir_mode(&backups, 0o700, None).map_err(file_error)?;
    remove(&backups.join("error")).map_err(file_error)?;
    write_mode(&backups.join("no-reload"), b"", 0o600, None).map_err(file_error)?;
    let mut journal = Journal::new();
    for (i, edit) in edits.iter().enumerate() {
        let (path, new) = match edit {
            Edit::Write { path, content, exclusive, .. } => {
                if *exclusive && path.symlink_metadata().is_ok() {
                    return Err(file_error(io::ErrorKind::AlreadyExists.into()));
                }
                (path, Some(digest(content)))
            }
            Edit::Remove { path } => (path, None),
        };
        let old = if let Some((meta, bytes)) = current(path).map_err(file_error)? {
            write_mode(&backups.join(i.to_string()), &bytes, 0o600, None).map_err(file_error)?;
            Some((meta.mode() & 0o7777, meta.uid(), meta.gid(), digest(&bytes)))
        } else {
            None
        };
        journal.push((path.clone(), old, new));
    }
    let bytes = ManageReply::Data {
        data: journal,
        truncated: false,
    }
    .encode()?;
    write_mode(&dir.join("pending.json"), &bytes, 0o600, None).map_err(file_error)
}

fn finish(dir: &Path) -> io::Result<()> {
    remove(&dir.join("pending.json"))?;
    let _ = under_parent(&dir.join("pending"), |p| fs::remove_dir_all(p));
    Ok(())
}

fn restore_one(path: &Path, old: Option<Original>, new: Option<String>, backup: &Path) -> io::Result<()> {
    let now = current(path)?.map(|(_, bytes)| digest(&bytes));
    if now.as_ref() == old.as_ref().map(|o| &o.3) && now != new {
        return Ok(());
    }
    if now != new {
        return Err(io::ErrorKind::InvalidData.into());
    }
    if let Some((mode, uid, gid, expected)) = old {
        let data = current(backup)?.ok_or(io::ErrorKind::NotFound)?.1;
        if digest(&data) != expected {
            return Err(io::ErrorKind::InvalidData.into());
        }
        write_mode(path, &data, mode, Some((uid, gid)))
    } else {
        remove(path)
    }
}

fn restore(manager: &Manager, interrupted: bool) -> Result<(), ManageError> {
    let dir = root(manager);
    let result = (|| -> io::Result<()> {
        trusted(&dir.join("pending"))?;
        let body = current(&dir.join("pending.json"))?.ok_or(io::ErrorKind::NotFound)?.1;
        let Ok(ManageReply::Data { data, truncated: false }) = ManageReply::<Journal>::decode(&body) else {
            return Err(io::ErrorKind::InvalidData.into());
        };
        let base = manager.etc.join("nginx").canonicalize()?;
        let mut failed = Vec::new();
        for (i, (path, old, new)) in data.into_iter().enumerate().rev() {
            if !path.parent().and_then(|p| p.canonicalize().ok()).is_some_and(|p| p.starts_with(&base))
                || restore_one(&path, old, new, &dir.join("pending").join(i.to_string())).is_err()
            {
                failed.push(path.display().to_string());
            }
        }
        if !failed.is_empty() {
            return Err(io::Error::other(failed.join(", ")));
        }
        if !dir.join("pending/no-reload").try_exists()? {
            let limits = exec::Limits {
                peer: None,
                ..manager.limits.clone()
            };
            if active(limits.clone()).map_err(|e| io::Error::other(e.word()))? {
                nginx::test(&limits)
                    .map_err(|e| io::Error::other(e.word()))?
                    .map_err(|_| io::Error::other("nginx -t"))?;
                reload(limits).map_err(|e| io::Error::other(e.word()))?;
            }
        }
        if interrupted {
            write_mode(&dir.join("restored"), crate::now().to_string().as_bytes(), 0o600, None)?;
        }
        finish(&dir)
    })();
    result.map_err(|e| {
        let message = e.to_string();
        let _ = write_mode(&dir.join("pending/error"), message.as_bytes(), 0o600, None);
        ManageError::RevertFailed { message }
    })
}

fn active(limits: exec::Limits<'_>) -> Result<bool, ManageError> {
    let out = exec::run(Program::Systemctl, &["is-active".as_ref(), "nginx".as_ref()], limits)?;
    match (out.status.code(), out.stdout.trim_ascii()) {
        (Some(0), b"active") => Ok(true),
        (Some(3), b"inactive" | b"failed") => Ok(false),
        _ => Err(ManageError::UNAVAILABLE),
    }
}

fn reload(limits: exec::Limits<'_>) -> Result<(), ManageError> {
    let result = exec::run(Program::Systemctl, &["reload".as_ref(), "nginx".as_ref()], limits)?;
    exec::checked(result).map(|_| ())
}

fn resume(manager: &Manager, interrupted: bool) -> Result<(), ManageError> {
    let _guard = manager.nginx_write.try_lock().map_err(|_| ManageError::Busy)?;
    if manager.install.running() {
        return Err(ManageError::Busy);
    }
    if !pending(manager) {
        return Err(ManageError::NotFound);
    }
    let _reservation = reservation(manager)?;
    restore(manager, interrupted)
}

pub(crate) fn retry(manager: &Manager) -> Result<(), ManageError> {
    resume(manager, false)
}

pub(crate) fn recover(manager: &Manager) {
    if pending(manager) {
        let _ = resume(manager, true);
    }
}

fn wait_ports(limits: exec::Limits<'_>, ports: &[u16]) -> Result<(), ManageError> {
    let deadline = Instant::now() + limits.timeout.min(Duration::from_secs(3));
    while !ports.is_empty() {
        let timeout = crate::remaining(deadline).ok_or(ManageError::Timeout)?;
        let listeners = nginx::listeners(&exec::Limits { timeout, ..limits.clone() })?;
        if ports.iter().all(|p| listeners.get(p).is_some_and(|names| names.iter().any(|n| n == "nginx"))) {
            break;
        }
        std::thread::sleep(Duration::from_millis(200).min(deadline.saturating_duration_since(Instant::now())));
    }
    Ok(())
}

#[cfg_attr(not(test), expect(dead_code))]
pub(crate) fn apply(
    manager: &Manager,
    kind: Kind,
    edits: Vec<Edit>,
    ports: &[u16],
    commit: impl FnOnce() -> Result<(), ManageError>,
) -> Result<ApplyOutcome, ManageError> {
    let _guard = lock(manager)?;
    locked(manager, kind, edits, ports, Vec::new(), commit)
}

pub(in crate::manage) fn persist(manager: &Manager, edits: Vec<Edit>) -> Result<(), ManageError> {
    let dir = root(manager);
    prepare(&dir, &edits)?;
    for edit in edits {
        if let Err(error) = edit.execute() {
            restore(manager, false)?;
            return Err(file_error(error));
        }
    }
    finish(&dir).map_err(file_error)
}

pub(in crate::manage) fn locked(
    manager: &Manager,
    kind: Kind,
    mut edits: Vec<Edit>,
    ports: &[u16],
    metadata: Vec<Edit>,
    commit: impl FnOnce() -> Result<(), ManageError>,
) -> Result<ApplyOutcome, ManageError> {
    let deadline = Instant::now() + Duration::from_secs(90);
    let limits = || -> Result<_, ManageError> {
        Ok(exec::Limits {
            timeout: crate::remaining(deadline).ok_or(ManageError::Timeout)?,
            peer: None,
            ..manager.limits.clone()
        })
    };
    let probe = nginx::probe(manager, &limits()?)?;
    if !matches!(probe.status, NginxStatus::Running | NginxStatus::Stopped) {
        return Err(ManageError::UNAVAILABLE);
    }
    if kind != Kind::Text
        && let Some(output) = probe.broken
    {
        return Err(ManageError::Broken { output });
    }
    let dir = root(manager);
    let count = edits.len();
    edits.extend(metadata);
    let scan = nginx::scan(manager);
    if let Kind::Include(digest) = kind
        && digest != scan.main_digest
    {
        return Err(ManageError::Conflict);
    }
    let before = scan.ports;
    prepare(&dir, &edits)?;
    let result = (|| {
        for edit in &edits[..count] {
            edit.execute().map_err(file_error)?;
        }
        let outcome = match nginx::test(&limits()?)? {
            Err(output) if probe.broken.is_some() => ApplyOutcome::SavedInvalid { output },
            Err(output) => return Err(ManageError::Rejected { output }),
            Ok(()) if !active(limits()?)? => {
                crate::manage::stats::refresh_socket(manager, &nginx::scan(manager))?;
                ApplyOutcome::NotRunning
            }
            Ok(()) => {
                let after = nginx::scan(manager);
                let mut added: Vec<_> = after.ports.difference(&before).copied().collect();
                added.extend_from_slice(ports);
                if !added.is_empty() {
                    nginx::check_ports(&limits()?, added.iter().copied())?;
                }
                remove(&dir.join("pending/no-reload")).map_err(file_error)?;
                reload(limits()?)
                    .and_then(|_| wait_ports(limits()?, &added))
                    .map_err(|e| ManageError::ReloadFailed {
                        message: match e {
                            ManageError::Failed { message } | ManageError::SiteCommand { output: message } => nginx::diagnostic(message),
                            _ => e.word().into(),
                        },
                    })?;
                crate::manage::stats::refresh_socket(manager, &after)?;
                ApplyOutcome::Applied
            }
        };
        for edit in &edits[count..] {
            edit.execute().map_err(file_error)?;
        }
        commit()?;
        remove(&dir.join("restored")).map_err(file_error)?;
        Ok(outcome)
    })();
    if result.is_err() {
        restore(manager, false)?;
    } else {
        finish(&dir).map_err(file_error)?;
    }
    result
}

#[test]
fn release_reservation_even_when_another_process_inherits_a_descriptor() {
    let dir = tempfile::tempdir().unwrap();
    let file = File::open(dir.path()).unwrap();
    assert!(crate::flock(&file).unwrap());
    let _inherited = file.try_clone().unwrap();
    drop(Reservation(file));
    assert!(crate::flock(&File::open(dir.path()).unwrap()).unwrap());
}
