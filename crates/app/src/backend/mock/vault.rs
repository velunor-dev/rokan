//! Mock vault, keychain and restore lifecycle. Keep directory ownership separate from
//! password protection so existing links survive locking. Record keychain publication as
//! a separate call without logging passwords or recovery words.

use super::*;
use crate::backend::real::backup_error;
use crate::backend::{CheckedBackup, RestoreStage};
use rokan_core::vault::backup::{BackupError, Header};
use rokan_core::vault::kdf::{Purpose, derive_key};
use rokan_core::vault::recovery::RecoveryError;
use rokan_core::vault::slots::SlotError;

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn mock_recovery_words() -> String {
    recovery::words(&RootKey::from_bytes(ROOT)).as_str().to_owned()
}

#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct MockBackup {
    pub bytes: Vec<u8>,
    pub words: String,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn mock_backup(other_root: bool) -> MockBackup {
    let (root, connections) = if other_root { (BACKUP_ROOT, 4) } else { (ROOT, 2) };
    MockBackup {
        bytes: sealed(root, connections, br#"{"scrollback":20000,"density":null}"#).unwrap_or_default(),
        words: recovery::words(&RootKey::from_bytes(root)).as_str().to_owned(),
    }
}

pub(super) fn vault_of(root: [u8; 32]) -> Uuid {
    showcase(0x5c07, root[0].into())
}

pub(super) fn sealed(root: [u8; 32], connections: usize, prefs: &[u8]) -> BResult<Vec<u8>> {
    let header = Header {
        vault_id: vault_of(root),
        root_key_id: root_key_id(&RootKey::from_bytes(root)),
        created: NOW as u64,
    };
    let snapshot = serde_json::json!({ "connections": connections }).to_string();
    backup::seal(&derive_key(&RootKey::from_bytes(root), &Purpose::Backup), &header, prefs, snapshot.as_bytes()).map_err(|e| BackendError::Vault(e.into()))
}

pub(super) struct MockStage {
    pub(super) mock: Weak<MockBackend>,
    pub(super) _alive: Arc<()>,
}

impl RestoreStage for MockStage {
    fn stage(self: Box<Self>, settings: Vec<u8>, _: Option<crate::app::RestoreRecord>, _: Option<Zeroizing<String>>) -> BoxFuture<'static, BResult<()>> {
        Box::pin(async move {
            let mock = self.mock.upgrade().ok_or(BackendError::Unavailable)?;
            mock.run(method::STAGE_RESTORE, move |state| {
                state.opened()?;
                state.staged = Some(settings);
                Ok(())
            })
            .await
        })
    }
}

struct MockWrite {
    mock: Weak<MockBackend>,
    password: Option<Zeroizing<String>>,
}

impl KeychainWrite for MockWrite {
    fn write(self: Box<Self>) -> BoxFuture<'static, BResult<()>> {
        let MockWrite { mock, password } = *self;
        Box::pin(async move {
            let mock = mock.upgrade().ok_or(BackendError::Unavailable)?;
            mock.run(method::WRITE_KEYCHAIN, move |state| {
                state.ready()?;
                state.lock_password = password;
                Ok(())
            })
            .await
        })
    }
}

impl MockBackend {
    pub(super) fn write(&self, password: Option<Zeroizing<String>>) -> Box<dyn KeychainWrite> {
        Box::new(MockWrite {
            mock: self.me.clone(),
            password,
        })
    }

    pub fn vault_locked(&self) -> bool {
        self.lock().vault_locked
    }

    pub fn set_lock_password(&self, password: Option<&str>) {
        self.lock().lock_password = password.map(|password| Zeroizing::new(password.to_owned()));
    }

    pub fn keystore_reading(&self, reading: bool) {
        self.keystore_reads.send_replace(reading.then(tokio::time::Instant::now));
    }

    pub fn set_keystore_available(&self, available: bool) {
        self.lock().keystore_error = (!available).then_some(KeyStoreError::SystemUnavailable(-25291));
    }

    pub fn set_password_only(&self) {
        self.lock().password_only = true;
    }

    pub fn staged(&self) -> Option<Vec<u8>> {
        self.lock().staged.clone()
    }

    pub fn live_checks(&self) -> usize {
        Arc::strong_count(&self.lock().checks) - 1
    }

    pub(super) fn unlock_on_error<'a, T: Send + 'a>(&'a self, open: BoxFuture<'a, BResult<T>>) -> BoxFuture<'a, BResult<T>> {
        Box::pin(async move {
            let result = open.await;
            if result.is_err() {
                let mut state = self.lock();
                state.locked = false;
                state.vault = None;
            }
            result
        })
    }
}

impl State {
    pub(super) fn require_password(&self, password: Option<&Zeroizing<String>>) -> BResult<()> {
        match self.password_only && password.is_none() {
            true => Err(BackendError::Vault(VaultError::PasswordRequired)),
            false => Ok(()),
        }
    }

    pub(super) fn has_data(&self) -> bool {
        !(self.connections.is_empty() && self.groups.is_empty() && self.keys.is_empty() && self.commands.is_empty() && self.costs.is_empty())
    }

    pub(super) fn locked(&self) -> BResult<()> {
        if self.needs_restart {
            return Err(BackendError::Vault(VaultError::RootChangeInterrupted));
        }
        if self.locked && !self.released {
            Ok(())
        } else {
            Err(BackendError::Unavailable)
        }
    }

    pub(super) fn ready(&self) -> BResult<()> {
        self.locked()?;
        if matches!(self.vault, Some(OpenState::Ready { .. })) {
            Ok(())
        } else {
            Err(BackendError::Unavailable)
        }
    }

    pub(super) fn opened(&self) -> BResult<bool> {
        self.locked()?;
        match self.vault {
            Some(OpenState::Ready { .. }) => Ok(false),
            Some(OpenState::RootMissing { .. }) => Ok(true),
            _ => Err(BackendError::Unavailable),
        }
    }

    pub(super) fn inspect(&self, path: &Path, password: Option<Zeroizing<String>>, words: Option<Zeroizing<String>>, stage: MockStage) -> BResult<Inspection> {
        let orphan = self.opened()?;
        let file = backup::read_bounded(path).map_err(backup_error)?;
        let header = backup::read_header(&file).map_err(backup_error)?;
        let same_root = header.root_key_id == self.root_id();
        let root = match (same_root && !orphan, words) {
            (true, _) if self.lock_password.is_some() && password.is_none() => return Ok(Inspection::NeedsPassword),
            (true, _) => {
                self.check_password(password.as_ref().filter(|_| self.lock_password.is_some()))?;
                RootKey::from_bytes(self.root)
            }
            (false, Some(words)) => recovery::parse(&words).map_err(BackendError::Vault)?,
            (false, None) => return Ok(Inspection::NeedsWords),
        };
        if header.root_key_id != root_key_id(&root) {
            return Err(backup_error(BackupError::OtherRoot));
        }
        let opened = backup::open(&derive_key(&root, &Purpose::Backup), &file).map_err(backup_error)?;
        if same_root && opened.header.vault_id != vault_of(self.root) {
            return Err(backup_error(BackupError::OtherVault));
        }
        let snapshot = serde_json::from_slice::<serde_json::Value>(&opened.snapshot).map_err(|_| backup_error(BackupError::Unsafe))?;
        use rokan_core::vault::restore::Counts;
        let hosts = serde_json::from_value(snapshot["connections"].clone()).map_err(|_| backup_error(BackupError::Unsafe))?;
        let replaces_data = self.has_data();
        Ok(Inspection::Ready(CheckedBackup {
            created: opened.header.created,
            same_root,
            size: file.len() as u64,
            backup: Counts { hosts, ..Counts::default() },
            current: replaces_data.then_some(Counts {
                hosts: self.connections.len() as u32,
                keys: self.keys.len() as u32,
                commands: self.commands.len() as u32,
                costs: self.costs.len() as u32,
                ..Counts::default()
            }),
            replaces_data,
            prefs: opened.prefs,
            stage: Box::new(stage),
        }))
    }

    pub(super) fn unlocked(&self) -> BResult<()> {
        self.ready()?;
        match self.vault_locked {
            true => Err(BackendError::Vault(VaultError::Locked)),
            false => Ok(()),
        }
    }

    pub(super) fn root_id(&self) -> [u8; 16] {
        root_key_id(&RootKey::from_bytes(self.root))
    }

    pub(super) fn ours(&self, root: &RootKey) -> BResult<()> {
        match root_key_id(root) == self.root_id() {
            true => Ok(()),
            false => Err(BackendError::Vault(RecoveryError::OtherVault.into())),
        }
    }

    pub(super) fn parse(&self, words: &str) -> BResult<RootKey> {
        let root = recovery::parse(words).map_err(BackendError::Vault)?;
        self.ours(&root)?;
        Ok(root)
    }

    pub(super) fn check_password(&self, current: Option<&Zeroizing<String>>) -> BResult<()> {
        match (&self.lock_password, current) {
            (Some(set), Some(given)) if set.as_str() == given.as_str() => Ok(()),
            (Some(_), Some(_)) => Err(BackendError::Vault(VaultError::WrongPassword)),
            (None, None) => Ok(()),
            _ => Err(BackendError::Vault(VaultError::Slots(SlotError::NoUsableSlot))),
        }
    }

    pub(super) fn orphan(&self, words: &str) -> BResult<RootKey> {
        if self.locked().is_err() || !matches!(self.vault, Some(OpenState::RootMissing { .. })) {
            return Err(BackendError::Unavailable);
        }
        if !self.recoverable {
            return Err(BackendError::Vault(VaultError::NotRecoverable));
        }
        self.parse(words)
    }
}
