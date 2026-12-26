//! pending.json is the commit point for recovery. Publish the complete restore
//! directory before it and unlink it durably before discarding any backups.
//! The JSON payload is (pending change, Unix deadline in milliseconds, backend).
//! Only the live monotonic deadline permits confirmation. A restart always reverts.
//! After a failed rollback, retry every 30 seconds at most ten times. Only a
//! confirmation timer can commit. The same write lock serializes retries and
//! manual requests, and dropping the timer cancels its sleeper.
//! A pending change with no live confirmation timer and no recorded failure is
//! reported as RevertFailed with an empty message, which the client words itself.

use std::fs;
use std::io;

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use rokan_collect::manage::*;

use super::{Manager, firewall, firewall::Reader, security::ssh};
use crate::manage::{
    file_error,
    files::{atomic_write, private_dir, sync_parent, timestamp},
};
use crate::serve::lock;

const RETRIES: u8 = 10;
const RETRY_INTERVAL: Duration = if cfg!(test) { Duration::from_millis(250) } else { Duration::from_secs(30) };

#[derive(Clone, Copy)]
enum Recovery {
    Expired,
    Unconfirmed,
}

type Record = (PendingChange, u64, Option<FirewallKind>);

pub(crate) struct Timer {
    deadline: Instant,
    retry: bool,
    _cancel_on_drop: mpsc::Sender<()>,
}

fn dir(manager: &Manager) -> PathBuf {
    manager.directory.join("firewall")
}

pub(crate) fn pending(manager: &Manager) -> bool {
    dir(manager).join("pending.json").try_exists().unwrap_or(true)
}

fn read(path: &Path) -> Result<Option<Vec<u8>>, ManageError> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(file_error(e)),
    }
}

fn record(manager: &Manager) -> Result<Option<Record>, ManageError> {
    let Some(bytes) = read(&dir(manager).join("pending.json"))? else {
        return Ok(None);
    };
    match ManageReply::decode(&bytes)? {
        ManageReply::Data { data, truncated: false } => Ok(Some(data)),
        _ => Err(ManageError::Invalid),
    }
}

fn last(manager: &Manager) -> Result<Option<LastOutcome>, ManageError> {
    let Some(bytes) = read(&dir(manager).join("last.json"))? else {
        return Ok(None);
    };
    match ManageReply::decode(&bytes)? {
        ManageReply::Data { data, truncated: false } => Ok(Some(data)),
        _ => Err(ManageError::Invalid),
    }
}

fn millis() -> u64 {
    (timestamp() / 1_000_000) as u64
}

pub(super) fn status(manager: &Manager, state: &mut FirewallState) -> Result<(), ManageError> {
    let live = manager.firewall_write.try_lock();
    let pending = record(manager)?;
    state.last = match last(manager) {
        Ok(last) => last,
        Err(_) if pending.is_some() => None,
        Err(e) => return Err(e),
    };
    if let Some((mut change, deadline, _)) = pending {
        if live.is_ok_and(|timer| timer.as_ref().is_none_or(|t| t.retry))
            && !state
                .last
                .as_ref()
                .is_some_and(|l| l.id == change.id && matches!(l.kind, LastKind::RevertFailed { .. }))
        {
            state.last = Some(LastOutcome {
                id: change.id.clone(),
                at: crate::now(),
                change: change.change.clone(),
                kind: LastKind::RevertFailed { message: String::new() },
            });
        }
        change.seconds = deadline.saturating_sub(millis()).div_ceil(1000) as u32;
        state.pending = Some(change);
    }
    Ok(())
}

fn clear(root: &Path) -> Result<(), ManageError> {
    let path = root.join("pending.json");
    fs::remove_file(&path).map_err(file_error)?;
    sync_parent(&path).map_err(file_error)?;
    if let Err(e) = fs::remove_dir_all(root.join("restore")) {
        crate::log(format_args!("rokan-agent: firewall backup cleanup: {e}"));
    }
    Ok(())
}

fn remember(manager: &Manager, p: &PendingChange, kind: LastKind) -> Result<(), ManageError> {
    let outcome = LastOutcome {
        id: p.id.clone(),
        at: crate::now(),
        change: p.change.clone(),
        kind,
    };
    let bytes = ManageReply::Data {
        data: outcome,
        truncated: false,
    }
    .encode()?;
    atomic_write(&dir(manager).join("last.json"), &bytes, None).map_err(file_error)
}

fn restore(manager: &Manager, record: &Record, reason: Option<Recovery>) -> Result<Reverted, ManageError> {
    let (p, _, kind) = record;
    let root = dir(manager);
    let backup = root.join("restore");
    let mut recovery = manager.clone();
    recovery.limits.stopping = Default::default();
    let reader = Reader {
        manager: &recovery,
        deadline: Instant::now() + recovery.limits.timeout,
    };
    let result = match &p.change {
        GuardedChange::Firewall { change } => firewall::restore(&reader, &backup, *kind, change),
        GuardedChange::Ssh { change } => ssh::restore(&reader, &backup, *kind, change),
    };
    let other_changes = match result {
        Ok(changed) => changed,
        Err(error) => {
            let message = match error {
                ManageError::Failed { message } if !message.trim().is_empty() => message,
                other => other.word().into(),
            };
            if let Err(e) = remember(manager, p, LastKind::RevertFailed { message: message.clone() }) {
                crate::log(format_args!("rokan-agent: failed to save firewall outcome: {}", e.word()));
            }
            return Err(ManageError::RevertFailed { message });
        }
    };
    if let Some(reason) = reason {
        let kind = match reason {
            Recovery::Expired => LastKind::AutoReverted { other_changes },
            Recovery::Unconfirmed => LastKind::Unconfirmed { other_changes },
        };
        if let Err(e) = remember(manager, p, kind) {
            crate::log(format_args!("rokan-agent: failed to save firewall outcome: {}", e.word()));
            forget(&root)?;
        }
    } else {
        forget(&root)?;
    }
    clear(&root)?;
    Ok(Reverted { other_changes })
}

fn forget(root: &Path) -> Result<(), ManageError> {
    let path = root.join("last.json");
    match fs::remove_file(&path) {
        Ok(()) => sync_parent(&path).map_err(file_error),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(file_error(e)),
    }
}

fn rollback(manager: &Manager, live: &mut Option<Timer>, record: &Record, reason: Option<Recovery>, left: u8) -> Result<Reverted, ManageError> {
    if live.as_ref().is_some_and(|t| !t.retry) {
        *live = None;
    }
    let result = restore(manager, record, reason);
    if result.is_ok() || !pending(manager) {
        *live = None;
    } else if left > 0 && live.is_none() {
        let retry = (reason.unwrap_or(Recovery::Unconfirmed), left - 1);
        match arm(manager.clone(), Instant::now() + RETRY_INTERVAL, record.clone(), Some(retry)) {
            Ok(timer) => *live = Some(timer),
            Err(e) => crate::log(format_args!("rokan-agent: firewall retry: {}", e.word())),
        }
    }
    result
}

pub(crate) fn recover(manager: &Manager) {
    let mut live = lock(&manager.firewall_write);
    *live = None;
    let result = record(manager).and_then(|r| match r {
        Some(record) => {
            let reason = if millis() >= record.1 { Recovery::Expired } else { Recovery::Unconfirmed };
            rollback(manager, &mut live, &record, Some(reason), RETRIES).map(|_| ())
        }
        None => Ok(()),
    });
    if let Err(e) = result {
        crate::log(format_args!("rokan-agent: firewall recovery: {}", e.word()));
    }
}

fn arm(manager: Manager, deadline: Instant, record: Record, retry: Option<(Recovery, u8)>) -> Result<Timer, ManageError> {
    let (cancel, wait) = mpsc::channel();
    std::thread::Builder::new()
        .spawn(move || {
            let left = deadline.saturating_duration_since(Instant::now());
            if wait.recv_timeout(left) != Err(mpsc::RecvTimeoutError::Timeout) {
                return;
            }
            let mut live = lock(&manager.firewall_write);
            if live.as_ref().is_some_and(|timer| timer.deadline == deadline) {
                *live = None;
                let (reason, left) = retry.unwrap_or((Recovery::Expired, RETRIES));
                if let Err(e) = rollback(&manager, &mut live, &record, Some(reason), left) {
                    crate::log(format_args!("rokan-agent: firewall timeout: {}", e.word()));
                }
            }
        })
        .map_err(file_error)?;
    Ok(Timer {
        deadline,
        retry: retry.is_some(),
        _cancel_on_drop: cancel,
    })
}

pub(crate) fn apply(manager: &Manager, mut change: GuardedChange, link: Option<SshLink>, force: bool) -> Result<PendingChange, ManageError> {
    let mut live = manager.firewall_write.try_lock().map_err(|_| ManageError::Busy)?;
    manager.limits.check()?;
    if pending(manager) {
        return Err(ManageError::Busy);
    }
    if link.as_ref().is_some_and(|l| l.port == 0 || firewall::source(&l.client).is_none()) {
        return Err(ManageError::Invalid);
    }
    let root = dir(manager);
    private_dir(&root)?;
    let backup = root.join("restore");
    if backup.try_exists().map_err(file_error)? {
        fs::remove_dir_all(&backup).map_err(file_error)?;
    }
    let kind = match &mut change {
        GuardedChange::Firewall { change } => Some(firewall::backup(manager, &backup, change, link.as_ref(), force)?),
        GuardedChange::Ssh { change } => ssh::backup(manager, &backup, change, link.as_ref().ok_or(ManageError::Invalid)?)?,
    };
    let deadline = Instant::now() + manager.firewall_confirm;
    let p = PendingChange {
        id: timestamp().to_string(),
        seconds: manager.firewall_confirm.as_secs() as u32,
        change,
    };
    let record = (p, millis() + manager.firewall_confirm.as_millis() as u64, kind);
    let bytes = ManageReply::Data {
        data: &record,
        truncated: false,
    }
    .encode()?;
    forget(&root)?;
    atomic_write(&root.join("pending.json"), &bytes, None).map_err(file_error)?;
    let reader = Reader { manager, deadline };
    let result = arm(manager.clone(), deadline, record.clone(), None).and_then(|timer| {
        *live = Some(timer);
        match &record.0.change {
            GuardedChange::Firewall { change } => firewall::apply(&reader, &backup, kind, change, link.as_ref(), false),
            GuardedChange::Ssh { change } => ssh::apply(&reader, &backup, kind, change, false),
        }
    });
    if let Err(e) = result {
        *live = None;
        rollback(manager, &mut live, &record, None, RETRIES)?;
        return Err(e);
    }
    let Some(left) = crate::remaining(deadline) else {
        *live = None;
        rollback(manager, &mut live, &record, Some(Recovery::Expired), RETRIES)?;
        return Err(ManageError::Timeout);
    };
    Ok(PendingChange {
        seconds: left.as_millis().div_ceil(1000) as u32,
        ..record.0
    })
}

fn matching(manager: &Manager, id: &str) -> Result<Record, ManageError> {
    record(manager)?.filter(|(change, ..)| change.id == id).ok_or(ManageError::NotFound)
}

pub(crate) fn confirm(manager: &Manager, id: &str) -> Result<(), ManageError> {
    let mut live = lock(&manager.firewall_write);
    manager.limits.check()?;
    let record = matching(manager, id)?;
    let deadline = live.as_ref().filter(|timer| !timer.retry).ok_or(ManageError::NotFound)?.deadline;
    *live = None;
    if Instant::now() >= deadline {
        rollback(manager, &mut live, &record, Some(Recovery::Expired), RETRIES)?;
        return Err(ManageError::NotFound);
    }
    let root = dir(manager);
    let reader = Reader { manager, deadline };
    let result = match &record.0.change {
        GuardedChange::Firewall { change } => firewall::apply(&reader, &root.join("restore"), record.2, change, None, true),
        GuardedChange::Ssh { change } => ssh::apply(&reader, &root.join("restore"), record.2, change, true),
    };
    if let Err(error) = result {
        rollback(manager, &mut live, &record, None, RETRIES)?;
        return Err(error);
    }
    if let Err(error) = clear(&root) {
        if pending(manager) {
            rollback(manager, &mut live, &record, None, RETRIES)?;
        }
        return Err(error);
    }
    Ok(())
}

pub(crate) fn revert(manager: &Manager, id: &str) -> Result<Reverted, ManageError> {
    let mut live = lock(&manager.firewall_write);
    let record = matching(manager, id)?;
    rollback(manager, &mut live, &record, None, RETRIES)
}
