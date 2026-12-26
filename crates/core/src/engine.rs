//! `Unlocked` holds no directory lock. `Locked` owns the directory until opening the vault
//! transfers it to `Ready` or `Orphaned`. An interrupted root change moves `Ready` to
//! `NeedsRestart`, retaining the vault and locking the manager.
//!
//! The `files` mutex serializes transitions and directory I/O. A single blocking task
//! claims the stage as `Busy` and runs the work outside the stage mutex even if the caller
//! drops its future. `release` takes the commit mutex and makes `Released` terminal.
//! A transition still in flight then discards its next stage.

use crate::datadir::DataDir;
use crate::ssh::{BoxFuture, ConnectionManager, UserPrompts};
use crate::vault::open::{OrphanedVault, Vault};
use std::mem;
use std::panic::resume_unwind;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use tokio::runtime::Handle;

pub enum Stage {
    Unlocked,
    Busy,
    Locked(DataDir),
    Orphaned(OrphanedVault, Arc<dyn UserPrompts>),
    Ready(Arc<Mutex<Vault>>, Arc<ConnectionManager>),
    NeedsRestart { _vault: Arc<Mutex<Vault>> },
    Released,
}

pub struct Engine {
    pub data_dir: PathBuf,
    pub runtime: Handle,
    stage: Mutex<Stage>,
    files: Mutex<()>,
    commit: Mutex<()>,
}

pub struct Ready {
    pub vault: Arc<Mutex<Vault>>,
    pub manager: Arc<ConnectionManager>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum EngineError {
    NotOpen { locked: bool },
    Busy,
    Orphaned,
    NeedsRestart,
    Released,
}

impl EngineError {
    pub fn is_locked(&self) -> bool {
        matches!(self, Self::NotOpen { locked: true } | Self::Busy)
    }
}

impl Stage {
    fn ready_parts(&self) -> Result<Ready, EngineError> {
        match self {
            Stage::Unlocked => Err(EngineError::NotOpen { locked: false }),
            Stage::Locked(_) => Err(EngineError::NotOpen { locked: true }),
            Stage::Busy => Err(EngineError::Busy),
            Stage::Orphaned(..) => Err(EngineError::Orphaned),
            Stage::Ready(vault, manager) => Ok(Ready {
                vault: vault.clone(),
                manager: manager.clone(),
            }),
            Stage::NeedsRestart { .. } => Err(EngineError::NeedsRestart),
            Stage::Released => Err(EngineError::Released),
        }
    }
}

impl Engine {
    pub fn new(data_dir: PathBuf, runtime: Handle) -> Arc<Engine> {
        Arc::new(Self {
            data_dir,
            runtime,
            stage: Mutex::new(Stage::Unlocked),
            files: Mutex::default(),
            commit: Mutex::default(),
        })
    }

    pub fn ready(&self) -> Result<Ready, EngineError> {
        self.with_stage(Stage::ready_parts)
    }

    pub fn with_stage<T>(&self, read: impl FnOnce(&Stage) -> T) -> T {
        read(&self.stage.lock().unwrap())
    }

    pub fn commit(&self) -> MutexGuard<'_, ()> {
        self.commit.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn interrupt_root_change(&self) -> Result<(), EngineError> {
        let manager = {
            let mut stage = self.stage.lock().unwrap();
            let ready = stage.ready_parts()?;
            *stage = Stage::NeedsRestart { _vault: ready.vault };
            ready.manager
        };
        manager.lock_vault();
        Ok(())
    }

    pub async fn blocking<T: Send + 'static, E: From<EngineError> + Send + 'static>(
        &self,
        work: impl FnOnce() -> Result<T, E> + Send + 'static,
    ) -> Result<T, E> {
        match self.runtime.spawn_blocking(work).await {
            Ok(result) => result,
            Err(error) if error.is_panic() => resume_unwind(error.into_panic()),
            Err(_) => Err(EngineError::Released.into()),
        }
    }

    pub fn transition<T: Send + 'static, E: From<EngineError> + Send + 'static>(
        self: &Arc<Self>,
        settled: impl FnOnce(&Stage) -> Option<Result<T, E>> + Send + 'static,
        work: impl FnOnce(Stage) -> (Stage, Result<T, E>) + Send + 'static,
    ) -> BoxFuture<'_, Result<T, E>> {
        let engine = self.clone();
        Box::pin(self.blocking(move || {
            let _files = engine.files.lock().unwrap_or_else(PoisonError::into_inner);
            let claimed = {
                let mut stage = engine.stage.lock().unwrap();
                match &*stage {
                    Stage::NeedsRestart { .. } => return Err(EngineError::NeedsRestart.into()),
                    Stage::Released => return Err(EngineError::Released.into()),
                    _ => {}
                }
                if let Some(result) = settled(&stage) {
                    return result;
                }
                mem::replace(&mut *stage, Stage::Busy)
            };
            let (next, result) = work(claimed);
            let mut stage = engine.stage.lock().unwrap();
            if !matches!(*stage, Stage::Released) {
                *stage = next;
            }
            result
        }))
    }

    pub fn with_data_dir<T: Send + 'static, E: From<EngineError> + Send + 'static>(
        self: &Arc<Self>,
        work: impl FnOnce(&Path) -> Result<T, E> + Send + 'static,
    ) -> BoxFuture<'_, Result<T, E>> {
        let engine = self.clone();
        Box::pin(self.blocking(move || {
            let _files = engine.files.lock().unwrap_or_else(PoisonError::into_inner);
            match &*engine.stage.lock().unwrap() {
                Stage::Locked(_) | Stage::Orphaned(..) | Stage::Ready(..) => {}
                Stage::NeedsRestart { .. } => return Err(EngineError::NeedsRestart.into()),
                Stage::Unlocked => return Err(EngineError::NotOpen { locked: false }.into()),
                Stage::Busy => return Err(EngineError::Busy.into()),
                Stage::Released => return Err(EngineError::Released.into()),
            }
            work(&engine.data_dir)
        }))
    }

    pub fn release(&self) {
        let _commit = self.commit();
        let released = mem::replace(&mut *self.stage.lock().unwrap(), Stage::Released);
        if let Stage::Ready(_, manager) = &released {
            manager.set_locked(true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keystore::MemoryKeyStore;
    use crate::ssh::Settings;
    use crate::ssh::manager_tests::Prompts;
    use crate::testing;
    use crate::vault::open::OpenOutcome;

    #[tokio::test]
    async fn ready_maps_every_stage() {
        let (data, vault) = testing::vault();
        let path = data.path().to_owned();
        let engine = Engine::new(path.clone(), Handle::current());
        let check = |expected, locked| {
            let error = engine.ready().err().unwrap();
            assert_eq!(error, expected);
            assert_eq!(error.is_locked(), locked);
        };
        check(EngineError::NotOpen { locked: false }, false);

        let prompts = Arc::new(Prompts::default());
        {
            let vault = Arc::new(Mutex::new(vault));
            let manager = ConnectionManager::new(vault.clone(), Handle::current(), path.clone(), prompts.clone(), Settings::default());
            *engine.stage.lock().unwrap() = Stage::Ready(vault.clone(), manager.clone());
            let ready = engine.ready().unwrap();
            assert!(Arc::ptr_eq(&ready.vault, &vault));
            assert!(Arc::ptr_eq(&ready.manager, &manager));
        }

        engine.interrupt_root_change().unwrap();
        check(EngineError::NeedsRestart, false);
        *engine.stage.lock().unwrap() = Stage::Busy;
        check(EngineError::Busy, true);
        *engine.stage.lock().unwrap() = Stage::Locked(DataDir::open(&path).unwrap());
        check(EngineError::NotOpen { locked: true }, true);

        *engine.stage.lock().unwrap() = Stage::Unlocked;
        let dir = DataDir::open(&path).unwrap();
        let OpenOutcome::RootMissing(orphan) = Vault::open(dir, Arc::new(MemoryKeyStore::new())).unwrap() else {
            panic!("expected an orphaned vault");
        };
        *engine.stage.lock().unwrap() = Stage::Orphaned(orphan, prompts);
        check(EngineError::Orphaned, false);
        engine.release();
        check(EngineError::Released, false);
    }
}
