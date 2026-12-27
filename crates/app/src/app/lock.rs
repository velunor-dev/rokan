//! App lock and password operations. Publish protection before boot becomes ready. Engage
//! only with a known password slot. An unconfirmed write leaves protection unknown, and a
//! concurrent keychain change requires a fresh read.
//!
//! Serialize password work with `ops`. Prepare outside `commit` so locking can take `commit`
//! alone without waiting for derivation. Under `commit`, recheck shutdown and generation
//! before writing or installing a root. Keep it through publication of the password state.
//! Register root installation with `Busy` before the shutdown check. Only install while locked.
//! Every lock invalidates in-flight unlocks. Publish only transitions into the locked state
//! so repeated sleep notifications do not repeat window cleanup.
//!
//! Take model locks before the lock slot. Never reenter it from `while_unlocked`. Release
//! source locks before `snapshot` rechecks the generation and redacts stale data.
//! Wrong-password delays apply only to the unlock UI. They cannot slow offline guesses
//! against a copied keychain item. Recovery words bypass the delay.

use super::{AppError, Core, LockSlot, LockView, ModelId, app_error, failed, locked};
use crate::backend::{BackendError, KeychainWrite};
use crate::errors::error_text;
use crate::i18n::{Arg, Text};
use crate::sessions::Sessions;
use rokan_core::vault::kdf::RootKey;
use rokan_core::vault::open::VaultError;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;
use zeroize::Zeroizing;

const FREE_TRIES: u32 = 3;
const FIRST_WAIT: u64 = 5;
const LONGEST_WAIT: u64 = 300;

impl Core {
    pub(crate) fn unlocked(&self) -> Option<u64> {
        let slot = self.lock.lock().unwrap();
        (!slot.locked).then_some(slot.generation)
    }

    pub(crate) fn snapshot<T>(&self, read: impl FnOnce() -> T, redact: impl FnOnce(&mut T)) -> T {
        let generation = self.unlocked();
        let mut snapshot = read();
        #[cfg(test)]
        if let Some(after_read) = crate::testing::AFTER_SNAPSHOT_READ.take() {
            after_read();
        }
        if generation.is_none() || self.unlocked() != generation {
            redact(&mut snapshot);
        }
        snapshot
    }

    pub(crate) fn while_unlocked<T>(&self, work: impl FnOnce() -> T) -> Option<T> {
        let slot = self.lock.lock().unwrap();
        (!slot.locked).then(work)
    }

    pub(crate) fn admit_unlocked(&self) -> Result<(), AppError> {
        self.admit()?;
        match self.unlocked() {
            Some(_) => Ok(()),
            None => Err(locked()),
        }
    }

    #[cfg(test)]
    pub(crate) fn failures(&self) -> u32 {
        self.lock.lock().unwrap().failures
    }

    pub(super) fn lock_view(&self, lang: &str) -> (LockView, u64) {
        let (mut view, generation, note, error) = {
            let slot = self.lock.lock().unwrap();
            let view = LockView {
                locked: slot.locked,
                password: slot.password == Some(true),
                password_unknown: slot.password.is_none(),
                password_only: self.backend.password_only(),
                password_note: None,
                unlocking: slot.unlocking,
                waiting: slot.wait_until.is_some(),
                error: None,
            };
            (view, slot.lock_count, slot.password_note.clone(), slot.error.clone())
        };
        view.password_note = note.map(|text| text.render(lang));
        view.error = error.map(|text| text.render(lang));
        (view, generation)
    }

    pub(super) fn opened(&self, locked: bool, password: Result<bool, Text>, root: [u8; 16]) {
        let changed = {
            let mut slot = self.lock.lock().unwrap();
            let changed = slot.locked != locked;
            *slot = LockSlot {
                locked,
                password: password.as_ref().ok().copied(),
                password_note: password.err(),
                root: Some(root),
                generation: slot.generation + u64::from(changed),
                lock_count: slot.lock_count + u64::from(changed && locked),
                ..LockSlot::default()
            };
            changed
        };
        if changed {
            self.notify_many(&[ModelId::Activity, ModelId::Pins]);
        }
        self.notify(ModelId::Settings);
    }

    pub(super) fn check_new_password(&self, password: Option<&Zeroizing<String>>) -> Result<(), AppError> {
        match password.map_or(self.backend.password_only(), |password| password.is_empty()) {
            true => Err(app_error(&Text::new("error-password-empty"))),
            false => Ok(()),
        }
    }

    pub(super) fn current(&self, generation: u64) -> bool {
        !self.closed.load(Ordering::SeqCst) && self.lock.lock().unwrap().generation == generation
    }

    fn reconcile_monitor(&self) {
        if let Some(app) = self.app.get().and_then(std::sync::Weak::upgrade) {
            app.monitor.reconcile();
        }
    }

    pub(crate) async fn lock(self: &Arc<Self>, sessions: &Sessions, clear: impl FnOnce()) {
        let _commit = self.commit.lock().await;
        {
            let mut slot = self.lock.lock().unwrap();
            if slot.password != Some(true) {
                return;
            }
            slot.engage();
        }
        if let Some(app) = self.app.get().and_then(std::sync::Weak::upgrade) {
            app.ai.forget();
            app.close_restore();
            app.desktops.clear();
            app.cloud.stop();
            app.cloud.publish();
        }
        self.reconcile_monitor();
        self.settings.clear_quick();
        self.bench.clear();
        self.host_info.lock().unwrap().take();
        self.info_version.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.notify(ModelId::Settings);
        let sharing_changed = sessions.stop_sharing();
        self.forget_check();
        clear();
        self.notify_many(if sharing_changed {
            &[ModelId::Activity, ModelId::Pins, ModelId::Monitor, ModelId::App, ModelId::Sessions]
        } else {
            &[ModelId::Activity, ModelId::Pins, ModelId::Monitor, ModelId::App]
        });
        let _ = self.backend.lock().await;
    }

    pub(super) async fn unlock(self: &Arc<Self>, epoch: u64, password: Zeroizing<String>) {
        let _ops = self.ops.lock().await;
        let Some(generation) = self.attempt(epoch, true) else { return };
        let derived = self.backend.derive_root(password).await;
        let wrong = matches!(derived, Err(BackendError::Vault(VaultError::WrongPassword)));
        let installed = match derived {
            Ok(root) => self.install(generation, root).await,
            Err(e) => Err(e),
        };
        self.attempted(installed, wrong);
    }

    pub(super) async fn reset_password(self: &Arc<Self>, epoch: u64, words: Zeroizing<String>, new: Zeroizing<String>) {
        if new.is_empty() {
            self.lock.lock().unwrap().error = Some(Text::new("error-password-empty"));
            self.notify(ModelId::App);
            return;
        }
        let _ops = self.ops.lock().await;
        let Some(generation) = self.attempt(epoch, false) else { return };
        let installed = match self.backend.reset_password(words, new).await {
            Ok((root, write)) => match self.write(generation, write, true).await {
                Ok(()) => self.install(generation, root).await,
                Err(e) => Err(e),
            },
            Err(e) => Err(e),
        };
        self.attempted(installed, false);
    }

    pub(super) fn attempt(&self, epoch: u64, paced: bool) -> Option<u64> {
        let generation = {
            let mut slot = self.lock.lock().unwrap();
            if slot.generation != epoch || !slot.locked || paced && slot.wait_until.is_some() {
                return None;
            }
            slot.unlocking = true;
            slot.error = None;
            slot.generation
        };
        self.notify(ModelId::App);
        Some(generation)
    }

    pub(super) async fn load_records(&self) {
        self.load_host_info().await;
        if let Some(costs) = self.costs.get().and_then(std::sync::Weak::upgrade) {
            costs.load().await;
        }
    }

    pub(super) async fn install(&self, generation: u64, root: RootKey) -> Result<bool, BackendError> {
        let _commit = self.commit.lock().await;
        let _working = self.busy.start();
        if !self.current(generation) || !self.lock.lock().unwrap().locked {
            return Ok(false);
        }
        self.backend.install_root(root).await?;
        self.settings.load_quick().await;
        self.lock.lock().unwrap().locked = false;
        if let Some(app) = self.app.get().and_then(std::sync::Weak::upgrade) {
            app.cloud.load_if_needed().await;
            app.cloud.resume();
            app.documents.redraw();
        }
        self.load_records().await;
        self.reconcile_monitor();
        self.notify_many(&[ModelId::Activity, ModelId::Pins, ModelId::Settings, ModelId::Monitor]);
        Ok(true)
    }

    pub(super) fn attempted(self: &Arc<Self>, installed: Result<bool, BackendError>, wrong: bool) {
        let waiting = {
            let mut slot = self.lock.lock().unwrap();
            slot.unlocking = false;
            match installed {
                Ok(true) => {
                    (slot.failures, slot.wait_until) = (0, None);
                    None
                }
                Ok(false) => None,
                Err(e) if wrong => {
                    slot.failures += 1;
                    match wait(slot.failures) {
                        Some(secs) => {
                            let until = tokio::time::Instant::now() + Duration::from_secs(secs);
                            slot.wait_until = Some(until);
                            slot.error = Some(Text::new("lock-wait").arg("seconds", Arg::Num(secs as i64)));
                            Some(until)
                        }
                        None => {
                            slot.error = Some(error_text(&e));
                            None
                        }
                    }
                }
                Err(e) => {
                    slot.error = Some(error_text(&e));
                    None
                }
            }
        };
        if let Some(until) = waiting {
            self.expire(until);
        }
        self.notify(ModelId::App);
    }

    fn expire(self: &Arc<Self>, until: tokio::time::Instant) {
        let core = Arc::downgrade(self);
        self.runtime.spawn(async move {
            tokio::time::sleep_until(until).await;
            let Some(core) = core.upgrade() else { return };
            let ended = {
                let mut slot = core.lock.lock().unwrap();
                let ended = slot.wait_until == Some(until);
                if ended {
                    slot.wait_until = None;
                    slot.error = Some(Text::new("error-vault-wrong-password"));
                }
                ended
            };
            if ended {
                core.notify(ModelId::App);
            }
        });
    }

    async fn write(&self, generation: u64, write: Box<dyn KeychainWrite>, password: bool) -> Result<(), BackendError> {
        let _commit = self.commit.lock().await;
        if !self.current(generation) {
            return Err(BackendError::Vault(VaultError::Locked));
        }
        let written = write.write().await;
        self.wrote(&written, password).await;
        written
    }

    async fn wrote(&self, written: &Result<(), BackendError>, password: bool) {
        let known = match written {
            Ok(_) => Ok(password),
            Err(BackendError::Vault(VaultError::KeyStoreUnconfirmed)) => Err(Text::new("error-keystore-unconfirmed")),
            Err(BackendError::Vault(VaultError::KeyStoreChanged)) => self.protection().await,
            Err(_) => return,
        };
        {
            let mut slot = self.lock.lock().unwrap();
            slot.pending_root = None;
            slot.password = known.as_ref().ok().copied();
            slot.password_note = known.err();
        }
        self.notify(ModelId::App);
    }

    pub(super) async fn protection(&self) -> Result<bool, Text> {
        self.backend.protection().await.map_err(|_| Text::new("error-keystore-unavailable"))
    }

    pub(super) async fn set_password(self: &Arc<Self>, current: Option<Zeroizing<String>>, new: Zeroizing<String>) -> Result<(), AppError> {
        if new.is_empty() {
            return Err(app_error(&Text::new("error-password-empty")));
        }
        let _ops = self.ops.lock().await;
        let generation = self.unlocked().ok_or_else(locked)?;
        let write = self.backend.set_password(current, new).await.map_err(|e| failed(&e))?;
        self.write(generation, write, true).await.map_err(|e| failed(&e))
    }

    pub(super) async fn remove_password(self: &Arc<Self>, current: Zeroizing<String>) -> Result<(), AppError> {
        let _ops = self.ops.lock().await;
        let generation = self.unlocked().ok_or_else(locked)?;
        let write = self.backend.remove_password(current).await.map_err(|e| failed(&e))?;
        self.write(generation, write, false).await.map_err(|e| failed(&e))
    }
}

fn wait(failures: u32) -> Option<u64> {
    let beyond = failures.checked_sub(FREE_TRIES)?;
    Some((FIRST_WAIT << beyond.min(6)).min(LONGEST_WAIT))
}

#[derive(Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum PasswordIssue {
    Empty,
    Mismatch,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn password_problem(required: bool, empty: bool, matches: bool) -> Option<PasswordIssue> {
    if required && empty {
        Some(PasswordIssue::Empty)
    } else if !matches {
        Some(PasswordIssue::Mismatch)
    } else {
        None
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn idle_minutes() -> Vec<u32> {
    crate::settings::IDLE_MINUTES.to_vec()
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn lock_poll_seconds() -> u64 {
    30
}

#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum LockTrigger {
    Idle,
    Sleep,
    ScreenLocked,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn should_lock(trigger: LockTrigger, password: bool, idle_minutes: u32, on_sleep: bool, idle_secs: u64) -> bool {
    password
        && match trigger {
            LockTrigger::Idle => idle_minutes > 0 && idle_secs >= u64::from(idle_minutes) * 60,
            LockTrigger::Sleep | LockTrigger::ScreenLocked => on_sleep,
        }
}

pub fn read_words(reader: impl std::io::Read) -> std::io::Result<Zeroizing<String>> {
    use std::io::Read;
    let mut bytes = Zeroizing::new(Vec::with_capacity(4096));
    reader.take(4096).read_to_end(&mut bytes)?;
    let text = Zeroizing::new(String::from_utf8_lossy(&bytes).into_owned());
    Ok(if text.trim().len() == text.len() {
        text
    } else {
        Zeroizing::new(text.trim().to_owned())
    })
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn read_recovery_words(path: String) -> Option<String> {
    std::fs::File::open(path).and_then(read_words).ok().map(|mut words| std::mem::take(&mut *words))
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn waiting_sessions(sessions: &[crate::sessions::SessionView]) -> u32 {
    use crate::sessions::{SessionStatus, SessionTarget};
    sessions
        .iter()
        .filter(|s| {
            matches!(s.target, SessionTarget::Ssh { .. }) && matches!(s.status, SessionStatus::Disconnected { .. } | SessionStatus::Reconnecting { .. })
        })
        .count() as u32
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn waiting_forwards(rows: &[crate::forwards::ForwardRow]) -> u32 {
    rows.iter().filter(|r| r.state == crate::forwards::ForwardState::Reconnecting).count() as u32
}
