//! Vault exports and staged restores. Export requires an unlocked vault and its password
//! when protected. Inspection also supports an orphan. Serialize both under `ops`. Record
//! the cancellation counter before waiting so a queued inspection can also be invalidated.
//! A checked copy belongs to one token, boot generation and unlock generation. Discard it
//! on replacement, lock, boot change or master key change.
//!
//! Serialize staging and cancellation under `commit`. Consume the token once and keep boot
//! actions blocked while staging or pending. A `Staged` error may still install on restart.
//! Keep it pending even after failed cancellation. Never switch the open vault in place.
//!
//! A missing root cannot export the orphan. In that case finish still archives the old database.
//! Copy names advance by one second on collision. Only rotate files named by this exporter.

use super::{AppError, Boot, Check, Core, Inspected, ModelId, Restore, RestoreRecord, app_error, failed, locked};
use crate::backend::real::write_atomically;
use crate::backend::{BackendError, Inspection};
use crate::format;
use crate::i18n::Text;
use rokan_core::vault::open::random_uuid;
use rokan_core::vault::restore::RECORD;
use rokan_core::zone;
use std::sync::atomic::Ordering;
use std::{
    fs, io, mem,
    path::{Path, PathBuf},
};
use zeroize::Zeroizing;

const COPIES: &str = "Before Restore";

fn copy_name(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|s| s.to_str()).and_then(|s| s.strip_suffix(".rokanbackup")) else {
        return false;
    };
    name.len() == 15 && name.bytes().enumerate().all(|(i, b)| if i == 8 { b == b'-' } else { b.is_ascii_digit() })
}

fn save_copy(dir: &Path, file: &[u8]) -> Result<String, BackendError> {
    let dir = dir.join(COPIES);
    fs::create_dir_all(&dir).map_err(BackendError::Io)?;
    if fs::symlink_metadata(&dir).map_err(BackendError::Io)?.is_symlink() {
        return Err(BackendError::Unavailable);
    }
    let mut second = jiff::Timestamp::now().as_second();
    let path = loop {
        let stamp = jiff::Timestamp::from_second(second)
            .map_err(|_| BackendError::Unavailable)?
            .to_zoned_datetime(zone::system());
        let path = dir.join(format!("{}.rokanbackup", stamp.strftime("%Y%m%d-%H%M%S")));
        if !path.try_exists().map_err(BackendError::Io)? {
            break path;
        }
        second += 1;
    };
    write_atomically(&path, file)?;
    path.into_os_string().into_string().map_err(|_| BackendError::Unavailable)
}

fn rotate_copies(path: &Path) -> Result<(), BackendError> {
    let dir = path.parent().ok_or(BackendError::Unavailable)?;
    let record = dir.parent().ok_or(BackendError::Unavailable)?.join(RECORD);
    let protected = match fs::read(record) {
        Ok(data) => serde_json::from_slice::<RestoreRecord>(&data).map_err(|_| BackendError::Unavailable)?.undo,
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(BackendError::Io(e)),
    };
    let mut older = Vec::new();
    for entry in fs::read_dir(dir).map_err(BackendError::Io)? {
        let entry = entry.map_err(BackendError::Io)?;
        if entry.path() != path && copy_name(&entry.path()) && entry.file_type().map_err(BackendError::Io)?.is_file() {
            older.push((entry.metadata().and_then(|m| m.modified()).map_err(BackendError::Io)?, entry.path()));
        }
    }
    older.sort_unstable_by_key(|(time, file)| (Some(file.as_path()) == protected.as_deref().map(Path::new), *time));
    for (_, old) in older.into_iter().rev().skip(2) {
        fs::remove_file(old).map_err(BackendError::Io)?;
    }
    Ok(())
}

impl Core {
    pub(crate) fn restore_pending(&self) -> bool {
        matches!(self.boot.lock().unwrap().restore, Restore::Staging | Restore::Pending)
    }

    pub(crate) fn restore_record(&self) -> Option<RestoreRecord> {
        self.unlocked()?;
        let dir = self.backend.cloud_dir()?;
        let mut record: RestoreRecord = serde_json::from_slice(&fs::read(dir.join(RECORD)).ok()?).ok()?;
        record.undo = record.undo.filter(|s| {
            let path = Path::new(s);
            path.parent() == Some(dir.join(COPIES).as_path())
                && fs::symlink_metadata(dir.join(COPIES)).is_ok_and(|m| m.is_dir())
                && copy_name(path)
                && fs::symlink_metadata(path).is_ok_and(|m| m.is_file())
        });
        Some(record)
    }

    pub(super) fn dismiss_restore_record(&self) -> Result<(), AppError> {
        if let Some(dir) = self.backend.cloud_dir()
            && let Err(e) = fs::remove_file(dir.join(RECORD))
            && e.kind() != io::ErrorKind::NotFound
        {
            return Err(failed(&BackendError::Io(e)));
        }
        self.notify(ModelId::App);
        Ok(())
    }

    async fn before_restore(&self, dir: PathBuf) -> Result<Option<String>, AppError> {
        let prefs = self.settings.portable_prefs();
        let Some(file) = self
            .backend
            .cloud_export(prefs, None, !self.settings.has_custom_prefs())
            .await
            .map_err(|e| failed(&e))?
        else {
            return Ok(None);
        };
        tokio::task::spawn_blocking(move || save_copy(&dir, &file).map(Some))
            .await
            .map_err(|_| failed(&BackendError::Unavailable))?
            .map_err(|e| failed(&e))
    }

    pub(super) async fn export_backup(&self, path: String, password: Option<Zeroizing<String>>) -> Result<(), AppError> {
        let _ops = self.ops.lock().await;
        self.unlocked().ok_or_else(locked)?;
        if password.is_none() && self.lock.lock().unwrap().password == Some(true) {
            return Err(app_error(&Text::new("error-backup-password")));
        }
        let prefs = self.settings.portable_prefs();
        self.backend.export_backup(path.into(), password, prefs).await.map_err(|e| failed(&e))
    }

    pub(crate) async fn inspect_backup(
        &self,
        path: String,
        password: Option<Zeroizing<String>>,
        words: Option<Zeroizing<String>>,
    ) -> Result<Inspected, AppError> {
        let cancels = self.boot.lock().unwrap().cancels;
        let _ops = self.ops.lock().await;
        let (boot, lock) = self.restorable()?;
        let device = self
            .app
            .get()
            .and_then(std::sync::Weak::upgrade)
            .and_then(|app| app.cloud.download_device(&path));
        let checked = match self.backend.inspect_backup(path.into(), password, words).await.map_err(|e| failed(&e))? {
            Inspection::NeedsPassword => return Ok(Inspected::NeedsPassword),
            Inspection::NeedsWords => return Ok(Inspected::NeedsWords),
            Inspection::Ready(checked) => checked,
        };
        let token = random_uuid().map_err(|e| failed(&BackendError::Vault(e)))?.as_u64_pair().0;
        let ready = Inspected::Ready {
            device: device.clone(),
            size: checked.size,
            backup: checked.backup,
            current: checked.current,
            created: format::date_time(i64::try_from(checked.created).unwrap_or(i64::MAX), &zone::system()),
            same_root: checked.same_root,
            replaces_data: checked.replaces_data || self.settings.has_custom_prefs(),
            token,
        };
        let check = Check {
            record: RestoreRecord {
                device,
                created: checked.created,
                at: 0,
                undo: None,
            },
            token,
            boot,
            lock,
            same_root: checked.same_root,
            prefs: checked.prefs,
            stage: checked.stage,
        };
        let mut slot = self.boot.lock().unwrap();
        if slot.generation != boot || slot.cancels != cancels || self.unlocked() != Some(lock) || !matches!(slot.restore, Restore::Idle) {
            drop(slot);
            drop(check);
            return Err(stale());
        }
        slot.restore = Restore::Checked(check);
        drop(slot);
        if let Some(app) = self.app.get().and_then(std::sync::Weak::upgrade) {
            app.cloud.discard_download()
        }
        Ok(ready)
    }

    fn restorable(&self) -> Result<(u64, u64), AppError> {
        let (generation, dropped) = {
            let mut slot = self.boot.lock().unwrap();
            let lock = self.unlocked().ok_or_else(locked)?;
            if !matches!(slot.state, Boot::Ready | Boot::RootMissing { .. }) || matches!(slot.restore, Restore::Staging | Restore::Pending) {
                return Err(failed(&BackendError::Unavailable));
            }
            ((slot.generation, lock), mem::replace(&mut slot.restore, Restore::Idle))
        };
        drop(dropped);
        Ok(generation)
    }

    pub(super) fn forget_check(&self) {
        let dropped = {
            let mut slot = self.boot.lock().unwrap();
            match slot.restore {
                Restore::Checked(_) => mem::replace(&mut slot.restore, Restore::Idle),
                _ => Restore::Idle,
            }
        };
        drop(dropped);
    }

    pub(super) async fn restore_backup(&self, token: u64, password: Option<Zeroizing<String>>) -> Result<(), AppError> {
        let _commit = self.commit.lock().await;
        let _working = self.busy.start();
        let claimed = {
            let mut slot = self.boot.lock().unwrap();
            let current = matches!(&slot.restore, Restore::Checked(check)
                if check.token == token && check.boot == slot.generation && self.unlocked() == Some(check.lock));
            match current && !self.closed.load(Ordering::SeqCst) {
                true => mem::replace(&mut slot.restore, Restore::Staging),
                false => Restore::Idle,
            }
        };
        let Restore::Checked(mut check) = claimed else {
            return Err(stale());
        };
        let dir = self.backend.cloud_dir();
        let prepared = async {
            let settings = self.settings.merged_for_restore(&check.prefs, check.same_root)?;
            if let Some(dir) = &dir
                && self.root_id().is_some()
            {
                check.record.undo = self.before_restore(dir.clone()).await?;
            }
            Ok::<_, AppError>(settings)
        }
        .await;
        let settings = match prepared {
            Ok(settings) => settings,
            Err(e) => {
                self.boot.lock().unwrap().restore = Restore::Idle;
                return Err(e);
            }
        };
        let copy = check.record.undo.clone();
        let staged = check.stage.stage(settings, Some(check.record), password).await;
        let pending = matches!(staged, Ok(()) | Err(BackendError::Staged(_)));
        {
            let mut slot = self.boot.lock().unwrap();
            slot.restore = if pending { Restore::Pending } else { Restore::Idle };
            if pending {
                slot.shell_generation = None;
            }
        }
        let result = staged.and_then(|()| {
            if let Some(path) = copy {
                rotate_copies(Path::new(&path)).map_err(|e| BackendError::Staged(Box::new(e)))?;
            }
            Ok(())
        });
        if pending {
            self.notify(ModelId::App);
        }
        result.map_err(|e| failed(&e))
    }

    pub(super) async fn cancel_restore(&self) -> Result<(), AppError> {
        let _commit = self.commit.lock().await;
        let _working = self.busy.start();
        if let Some(app) = self.app.get().and_then(std::sync::Weak::upgrade) {
            app.cloud.discard_download()
        }
        let unstaged = {
            let mut slot = self.boot.lock().unwrap();
            slot.cancels += 1;
            match slot.restore {
                Restore::Pending => None,
                _ => Some(mem::replace(&mut slot.restore, Restore::Idle)),
            }
        };
        if unstaged.is_some() {
            return Ok(());
        }
        self.backend.cancel_restore().await.map_err(|e| failed(&e))?;
        self.boot.lock().unwrap().restore = Restore::Idle;
        self.notify(ModelId::App);
        Ok(())
    }
}

fn stale() -> AppError {
    app_error(&Text::new("error-restore-stale"))
}
