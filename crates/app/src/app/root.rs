//! Only a live request can publish new recovery words. Lock, cancellation and password
//! changes discard the pending root. Recheck admission and root identity at commit.
//! Keep the commit guard through publication even if the caller drops its future.

use super::{AppError, Core, ModelId, RecoveryKey, RootAccess, RootChangeOutcome, app_error, failed, hex, locked};
use crate::i18n::Text;
use rokan_core::vault::kdf::{RootKey, root_key_id};
use rokan_core::vault::open::VaultError;
use rokan_core::vault::recovery;
use std::sync::Arc;
use zeroize::Zeroizing;

impl Core {
    pub(super) async fn cloud_root_changed(&self) {
        if let Some(app) = self.app.get().and_then(std::sync::Weak::upgrade) {
            app.cloud.root_changed().await
        }
    }

    pub(crate) fn root_id(&self) -> Option<String> {
        self.lock.lock().unwrap().root.map(hex)
    }

    pub(crate) async fn root_commit(&self) -> tokio::sync::OwnedMutexGuard<()> {
        self.commit.clone().lock_owned().await
    }

    pub(crate) fn cancel_root(&self) {
        let mut slot = self.lock.lock().unwrap();
        slot.root_request += 1;
        slot.pending_root = None;
    }

    pub(crate) fn root_access(self: &Arc<Self>) -> Result<RootAccess, AppError> {
        let slot = self.lock.lock().unwrap();
        if slot.locked {
            return Err(locked());
        }
        Ok(RootAccess {
            core: self.clone(),
            _tracked: self.in_flight.track(),
            generation: slot.generation,
            request: slot.root_request,
        })
    }

    pub(crate) async fn start_root(&self, access: RootAccess, password: Option<Zeroizing<String>>) -> Result<RecoveryKey, AppError> {
        let _ops = self.ops.lock().await;
        access.check().map_err(|e| failed(&e))?;
        let protected = {
            let mut slot = self.lock.lock().unwrap();
            slot.pending_root = None;
            slot.password != Some(false)
        };
        let password = password.filter(|_| protected);
        if protected && password.as_ref().is_none_or(|p| p.is_empty()) {
            return Err(app_error(&Text::new("error-password-empty")));
        }
        let old = self.backend.derive_root(password.clone().unwrap_or_default()).await.map_err(|e| failed(&e))?;
        let _commit = self.commit.lock().await;
        access.check_root(root_key_id(&old)).map_err(|e| failed(&e))?;
        let root = RootKey::generate().map_err(|_| failed(&crate::backend::BackendError::Vault(VaultError::Rng)))?;
        let words = RecoveryKey {
            root_id: hex(root_key_id(&root)),
            words: recovery::words(&root).as_str().to_owned(),
        };
        let mut slot = self.lock.lock().unwrap();
        if slot.root_request != access.request {
            return Err(locked());
        }
        slot.pending_root = Some((root, password));
        Ok(words)
    }

    pub(crate) async fn confirm_root(&self, access: RootAccess) -> Result<RootChangeOutcome, AppError> {
        let _ops = self.ops.lock().await;
        access.check().map_err(|e| failed(&e))?;
        let (new_root, password) = self
            .lock
            .lock()
            .unwrap()
            .pending_root
            .clone()
            .ok_or_else(|| failed(&crate::backend::BackendError::Unavailable))?;
        self.backend.change_root(access, new_root, password).await.map_err(|e| failed(&e))
    }

    pub(crate) async fn save_current_recovery(&self, root_id: String) -> Result<(), AppError> {
        let _commit = self.commit.lock().await;
        self.admit()?;
        if self.root_id().as_ref() == Some(&root_id) {
            self.settings.acknowledge(root_id).await.map_err(|e| failed(&e))?;
            self.notify(ModelId::Settings);
        }
        Ok(())
    }

    pub(super) async fn recovery_words(self: &Arc<Self>, password: Option<Zeroizing<String>>) -> Result<RecoveryKey, AppError> {
        let _ops = self.ops.lock().await;
        let generation = self.unlocked().ok_or_else(locked)?;
        let (words, root) = self.backend.recovery_words(password).await.map_err(|e| failed(&e))?;
        if self.unlocked() != Some(generation) || self.lock.lock().unwrap().root != Some(root) {
            return Err(locked());
        }
        Ok(RecoveryKey {
            words: words.as_str().to_owned(),
            root_id: hex(root),
        })
    }
}
