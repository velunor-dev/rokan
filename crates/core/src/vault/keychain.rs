//! Manage vault keychain slots. Check both vault and root ids on read.
//! Serialize password writes and compare against the exact unlock snapshot.
//! Read back replacements: failed confirmation does not guarantee the old password.
//!
//! Bind a prepared root to the original protection and snapshot digest. On switch
//! failure, reread: old bytes mean failure, new bytes mean committed, anything else
//! requires restart and disables even cloned handles. Never expose secrets in Debug.
//!
//! Every new list goes through `list_for`: a store that keeps the root behind a password
//! refuses a missing or empty one there, before the caller changes anything.
//!
//! ```compile_fail,E0616
//! use rokan_core::vault::keychain::PreparedRoot;
//! fn substitute_password_slot(mut prepared: PreparedRoot, other: PreparedRoot) -> PreparedRoot {
//!     prepared.list = other.list;
//!     prepared
//! }
//! ```

use crate::store::Store;

use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use sha2::{Digest, Sha256};
use uuid::Uuid;
use zeroize::Zeroizing;

use super::kdf::{RootKey, root_key_id};
use super::open::{VaultError, read_back};
use super::password::{self, Params};
use super::recovery::{self, RecoveryError};
use super::slots::{Slot, SlotError, SlotList};
use crate::keystore::{KeyStore, KeyStoreError};

#[derive(Clone)]
pub struct Keychain {
    keystore: Arc<dyn KeyStore>,
    interrupted: Arc<AtomicBool>,
    db: PathBuf,
    vault_id: Uuid,
    root_key_id: [u8; 16],
}

pub enum Unlock<'a> {
    Stored,
    Password(&'a [u8]),
    Recovery(&'a str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protection {
    Stored,
    Password,
}

pub struct Unlocked {
    root: RootKey,
    snapshot: Zeroizing<Vec<u8>>,
    pub password_params: Option<Params>,
}

pub struct PreparedRoot {
    pub(super) list: Zeroizing<Vec<u8>>,
    pub(super) old_list_digest: [u8; 32],
}

pub struct Prepared {
    snapshot: Zeroizing<Vec<u8>>,
    bytes: Zeroizing<Vec<u8>>,
}

impl Unlocked {
    pub fn root(&self) -> &RootKey {
        &self.root
    }
}

impl SlotList {
    pub(crate) fn protection(&self) -> Result<Protection, VaultError> {
        match self.usable_slot()? {
            Slot::Direct { .. } => Ok(Protection::Stored),
            Slot::Password(_) => Ok(Protection::Password),
        }
    }
}

impl Keychain {
    pub(super) fn new(keystore: Arc<dyn KeyStore>, db: PathBuf, vault_id: Uuid, root_key_id: [u8; 16]) -> Keychain {
        Keychain {
            keystore,
            db,
            interrupted: Arc::default(),
            vault_id,
            root_key_id,
        }
    }

    pub(super) fn root_key_id(&self) -> [u8; 16] {
        self.root_key_id
    }

    pub fn protection(&self) -> Result<Protection, VaultError> {
        self.read()?.1.protection()
    }

    pub fn unlock(&self, unlock: Unlock) -> Result<Unlocked, VaultError> {
        let result = (|| {
            let (snapshot, list) = self.read()?;
            let root = match unlock {
                Unlock::Stored => list.direct_root()?,
                Unlock::Password(password) => password::unwrap(self.vault_id, list.password_slot().ok_or(SlotError::NoUsableSlot)?, password)?,
                Unlock::Recovery(words) => recovery::parse(words)?,
            };
            self.check(&root)?;
            Ok(Unlocked {
                root,
                snapshot,
                password_params: list.password_slot().map(|slot| slot.params),
            })
        })();
        match &result {
            Ok(_) => log::info!(target: "keystore", "unlocked"),
            Err(VaultError::Slots(SlotError::NoUsableSlot)) if matches!(unlock, Unlock::Password(_)) => {
                log::warn!(target: "keystore", "no password slot");
            }
            Err(error) => {
                let reason = match error {
                    VaultError::WrongPassword => "password",
                    VaultError::KeyStoreRejected(_) => "rejected",
                    VaultError::KeyStoreUnavailable(_) | VaultError::KeyStoreSystemUnavailable(_) => "unavailable",
                    VaultError::Slots(_) => "slots",
                    VaultError::Mismatch => "mismatch",
                    VaultError::Recovery(_) => "recovery",
                    _ => "vault",
                };
                log::error!(target: "keystore", "unlock failed reason={reason}");
            }
        }
        result
    }

    pub fn prepare_root(&self, unlocked: &Unlocked, new_root: &RootKey, password: Option<(&[u8], Params)>) -> Result<PreparedRoot, VaultError> {
        self.check(unlocked.root())?;
        let old = SlotList::decode(&unlocked.snapshot)?;
        if old.vault_id != self.vault_id || old.password_slot().is_some() != password.is_some() || root_key_id(new_root) == self.root_key_id {
            return Err(VaultError::Mismatch);
        }
        if let (Some(slot), Some((pw, _))) = (old.password_slot(), password) {
            self.check(&password::unwrap(self.vault_id, slot, pw)?)?;
        }
        Ok(PreparedRoot {
            list: list_for(&*self.keystore, self.vault_id, new_root, password)?.encode()?,
            old_list_digest: Sha256::digest(&*unlocked.snapshot).into(),
        })
    }

    pub(super) fn replace_root(&self, prepared: &PreparedRoot, password: bool, replaced: impl FnOnce() -> Result<(), VaultError>) -> Result<(), VaultError> {
        let list = prepared.list.as_slice();
        let expected = self.keystore.load()?.map(Zeroizing::new).ok_or(VaultError::KeyStoreChanged)?;
        if <[u8; 32]>::from(Sha256::digest(&*expected)) != prepared.old_list_digest {
            return Err(VaultError::KeyStoreChanged);
        }
        let old = SlotList::decode(&expected)?;
        if old.vault_id != self.vault_id || old.root_key_id != self.root_key_id || old.password_slot().is_some() != password {
            return Err(VaultError::Mismatch);
        }
        let confirmed = self.keystore.replace(&expected, list).map_err(VaultError::from).and_then(|()| {
            replaced()?;
            read_back(&*self.keystore, list)
        });
        if let Err(error) = confirmed {
            let actual = self.keystore.load().ok().flatten().map(Zeroizing::new);
            return match actual.as_deref().map(Vec::as_slice) {
                Some(bytes) if bytes == expected.as_slice() => Err(error),
                Some(bytes) if bytes == list => Ok(()),
                _ => Err(VaultError::RootChangeInterrupted),
            };
        }
        Ok(())
    }

    pub(super) fn with_root(&self, id: [u8; 16]) -> Self {
        Self {
            root_key_id: id,
            ..self.clone()
        }
    }

    pub(super) fn interrupt(&self) {
        self.interrupted.store(true, Ordering::Release);
    }

    pub(crate) fn ensure_active(&self) -> Result<(), VaultError> {
        if self.interrupted.load(Ordering::Acquire) {
            Err(VaultError::RootChangeInterrupted)
        } else {
            Ok(())
        }
    }

    pub fn prepare(&self, unlocked: &Unlocked, password: Option<(&[u8], Params)>) -> Result<Prepared, VaultError> {
        self.check(&unlocked.root)?;
        let bytes = list_for(&*self.keystore, self.vault_id, &unlocked.root, password)?.encode()?;
        Ok(Prepared {
            snapshot: unlocked.snapshot.clone(),
            bytes,
        })
    }

    pub fn write(&self, prepared: &Prepared) -> Result<(), VaultError> {
        self.ensure_active()?;
        let store = Store::open_at(&self.db)?;
        let _tx = store.immediate_transaction()?;
        match self.keystore.replace(&prepared.snapshot, &prepared.bytes) {
            // The item may have been written with only the reply lost.
            Err(silent @ KeyStoreError::Unavailable(_)) => match self.keystore.load().ok().flatten().map(Zeroizing::new) {
                Some(now) if *now == *prepared.bytes => Ok(()),
                Some(now) if *now == *prepared.snapshot => Err(silent.into()),
                _ => Err(VaultError::KeyStoreUnconfirmed),
            },
            replaced => {
                replaced?;
                read_back(&*self.keystore, &prepared.bytes)
            }
        }
    }

    pub fn protect(&self, unlocked: &Unlocked, password: Option<(&[u8], Params)>) -> Result<(), VaultError> {
        self.write(&self.prepare(unlocked, password)?)
    }

    pub(crate) fn check(&self, root: &RootKey) -> Result<(), VaultError> {
        self.ensure_active()?;
        if root_key_id(root) == self.root_key_id {
            Ok(())
        } else {
            Err(RecoveryError::OtherVault.into())
        }
    }

    fn read(&self) -> Result<(Zeroizing<Vec<u8>>, SlotList), VaultError> {
        self.ensure_active()?;
        let bytes = self
            .keystore
            .load()?
            .map(Zeroizing::new)
            .ok_or_else(|| VaultError::KeyStoreUnavailable("keychain item missing".to_owned()))?;
        let list = SlotList::decode(&bytes)?;
        if list.vault_id != self.vault_id || list.root_key_id != self.root_key_id {
            return Err(VaultError::Mismatch);
        }
        list.usable_slot()?;
        Ok((bytes, list))
    }
}

pub(super) fn list_for(keystore: &dyn KeyStore, vault_id: Uuid, root: &RootKey, password: Option<(&[u8], Params)>) -> Result<SlotList, VaultError> {
    if keystore.password_only() && password.is_none_or(|(password, _)| password.is_empty()) {
        return Err(VaultError::PasswordRequired);
    }
    let Some((password, params)) = password else {
        return Ok(SlotList::new_direct(vault_id, root.clone()));
    };
    let list = SlotList::new_password(vault_id, root, password, params)?;
    let back = password::unwrap(vault_id, list.password_slot().ok_or(SlotError::NoUsableSlot)?, password)?;
    if root_key_id(&back) != list.root_key_id {
        return Err(SlotError::IdMismatch.into());
    }
    Ok(list)
}

impl fmt::Debug for Keychain {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Keychain").field("vault_id", &self.vault_id).finish_non_exhaustive()
    }
}

impl fmt::Debug for Unlocked {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Unlocked(..)")
    }
}

impl fmt::Debug for Prepared {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Prepared(..)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::vault;
    use crate::vault::password::TEST_PARAMS;

    #[test]
    fn protection_and_usable_unlock_methods_follow_the_slot_kind() {
        let (_tmp, vault) = vault();
        let keychain = vault.keychain();
        assert_eq!(keychain.protection().unwrap(), Protection::Stored);

        assert!(matches!(
            keychain.unlock(Unlock::Password(b"pw")),
            Err(VaultError::Slots(SlotError::NoUsableSlot))
        ));
        keychain.protect(&keychain.unlock(Unlock::Stored).unwrap(), Some((b"pw", TEST_PARAMS))).unwrap();
        assert_eq!(keychain.protection().unwrap(), Protection::Password);
        assert!(matches!(keychain.unlock(Unlock::Stored), Err(VaultError::Slots(SlotError::NoUsableSlot))));

        let unlocked = keychain.unlock(Unlock::Password(b"pw")).unwrap();
        assert_eq!(format!("{unlocked:?}"), "Unlocked(..)");
        assert_eq!(format!("{keychain:?}"), format!("Keychain {{ vault_id: {}, .. }}", vault.vault_id()));
    }

    #[test]
    fn prepare_writes_nothing_until_written() {
        let (_tmp, vault) = vault();
        let keychain = vault.keychain();
        let prepared = keychain.prepare(&keychain.unlock(Unlock::Stored).unwrap(), Some((b"pw", TEST_PARAMS))).unwrap();
        assert_eq!(format!("{prepared:?}"), "Prepared(..)");
        assert_eq!(keychain.protection().unwrap(), Protection::Stored);
        keychain.write(&prepared).unwrap();
        assert_eq!(keychain.protection().unwrap(), Protection::Password);
        assert!(matches!(keychain.write(&prepared), Err(VaultError::KeyStoreChanged)));
    }
}
