//! Recent remote paths for global search. Record landed user navigation and queued file
//! panel transfers, excluding automatic listings, terminal sends and edit uploads.
//! Serialize vault access through publication. Count background writes before shutdown
//! admission and discard results outside their original unlock generation. Locking clears
//! the cache. Check connection membership against `Hosts` before returning a path, since a
//! cached entry can outlive its connection.

use crate::app::{AppError, Core, app_error, failed};
use crate::backend::{BResult, BackendError};
use crate::hosts::{Hosts, SearchKind, SearchResult, tokens};
use crate::i18n::{self, Arg, Text};
use crate::text::fold;
use rokan_core::recent::RecentPath;
use rokan_core::vault::open::VaultError;
use std::sync::{Arc, Mutex, MutexGuard};
use tokio::sync::Mutex as AsyncMutex;
use uuid::Uuid;

const SEARCH: usize = 10;

pub(crate) struct Recents {
    core: Arc<Core>,
    turn: AsyncMutex<()>,
    list: Mutex<Vec<RecentPath>>,
}

impl Recents {
    pub(crate) fn new(core: Arc<Core>) -> Arc<Recents> {
        Arc::new(Recents {
            core,
            turn: AsyncMutex::new(()),
            list: Mutex::default(),
        })
    }

    pub(crate) async fn reload(&self) -> Result<(), AppError> {
        let _turn = self.turn.lock().await;
        let at = self.core.unlocked();
        let loaded = self.core.backend.recent_paths().await;
        self.land(at, loaded).map_err(|e| failed(&e))
    }

    pub(crate) fn record(self: &Arc<Self>, connection: Uuid, used: Vec<(bool, String)>) {
        if used.is_empty() {
            return;
        }
        let working = self.core.busy.start();
        if self.core.admit().is_err() {
            return;
        }
        let recents = self.clone();
        drop(self.core.spawn(async move {
            let _working = working;
            let _turn = recents.turn.lock().await;
            let at = recents.core.unlocked();
            let written = recents.core.backend.record_recent_paths(connection, used).await;
            let _ = recents.land(at, written);
        }));
    }

    pub(crate) async fn remove(&self, id: Uuid) {
        let _turn = self.turn.lock().await;
        if self.core.backend.delete_recent_path(id).await.is_ok() {
            self.lock().retain(|recent| recent.id != id);
        }
    }

    pub(crate) fn get(&self, id: &str, hosts: &Hosts) -> Result<RecentPath, AppError> {
        let found = Uuid::parse_str(id)
            .ok()
            .and_then(|id| self.lock().iter().find(|recent| recent.id == id).cloned());
        let recent = found.ok_or_else(|| app_error(&Text::new("error-file-not-found")))?;
        if hosts.known(recent.connection).is_none() {
            self.deleted(&[recent.connection]);
            return Err(app_error(&Text::new("error-connection-not-found")));
        }
        Ok(recent)
    }

    pub(crate) fn deleted(&self, connections: &[Uuid]) {
        self.lock().retain(|recent| !connections.contains(&recent.connection));
    }

    pub(crate) fn forget(&self) {
        self.lock().clear();
    }

    pub(crate) fn search(&self, query: &str, hosts: &Hosts, size: impl Fn(&RecentPath) -> Option<u64>) -> Vec<SearchResult> {
        let tokens = tokens(query);
        if tokens.is_empty() {
            return Vec::new();
        }
        let lang = i18n::current();
        self.lock()
            .iter()
            .filter(|recent| {
                let path = fold(&recent.path);
                tokens.iter().all(|token| !token.is_empty() && path.contains(token))
            })
            .filter_map(|recent| Some((hosts.known(recent.connection)?, recent)))
            .take(SEARCH)
            .map(|(host, recent)| SearchResult {
                kind: if recent.folder { SearchKind::Folder } else { SearchKind::File },
                id: recent.id.to_string(),
                name: recent.path.rsplit('/').find(|segment| !segment.is_empty()).unwrap_or(&recent.path).to_owned(),
                detail: Text::new("search-file-detail")
                    .arg("path", Arg::Str(recent.path.clone()))
                    .arg("host", Arg::Str(host))
                    .render(&lang),
                current: false,
                connected: false,
                latency: None,
                last_used: String::new(),
                size: if recent.folder {
                    String::new()
                } else {
                    size(recent).map_or_else(String::new, crate::format::bytes)
                },
            })
            .collect()
    }

    fn lock(&self) -> MutexGuard<'_, Vec<RecentPath>> {
        self.list.lock().unwrap()
    }

    fn land(&self, at: Option<u64>, loaded: BResult<Vec<RecentPath>>) -> BResult<()> {
        let mut list = self.lock();
        if at.is_none() || self.core.unlocked() != at {
            return Err(BackendError::Vault(VaultError::Locked));
        }
        *list = loaded?;
        Ok(())
    }
}
