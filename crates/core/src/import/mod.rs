//! Vault import previews and transactional commits share the planner in plan.rs.
//! Preview item and jump indices refer to the original batch even after skips.
//! Key indices refer to the preview's separate list, deduplicated by path or vault
//! fingerprint. Expose only key state and password presence in previews.

mod commit;
mod keys;
mod plan;

use std::fmt;
use std::path::PathBuf;

use uuid::Uuid;

use crate::connections::{ConnectionError, ProxyConfig};
use crate::keys::KeyError;
use crate::vault::open::{Vault, VaultError};

pub use commit::{ImportChoices, ImportGroup, ImportReport, KeyChoice};
pub use plan::prepare_proxy;
pub use rokan_import::{
    AuthSpec, Batch, ImportError, Incomplete, KeyProblem, Origin, Record, Secret, SkipReason, Skipped, Source, file, finalshell, ssh_config, tabular,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportPreview {
    pub items: Vec<PreviewItem>,
    pub keys: Vec<KeyPreview>,
    pub skipped: Vec<Skipped>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewItem {
    pub index: usize,
    pub name: String,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub group: Vec<String>,
    pub notes: String,
    pub has_password: bool,
    pub has_proxy_password: bool,
    pub auth: Vec<AuthPreview>,
    pub jump: Vec<usize>,
    pub proxy: Option<ProxyConfig>,
    pub incomplete: Vec<Incomplete>,
    pub blocked_by: Vec<String>,
    pub ignored: Vec<String>,
    pub origin: Origin,
    pub duplicate: Option<Duplicate>,
    pub default_action: Action,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthPreview {
    Password,
    Agent,
    AgentPath(PathBuf),
    KeyboardInteractive,
    Key { key: usize, explicit: bool },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyPreview {
    pub path: PathBuf,
    pub state: KeyState,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyState {
    InVault { id: Uuid, fingerprint: String },
    Importable { fingerprint: String, encrypted: bool },
    Unusable(KeyProblem),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Duplicate {
    Existing {
        id: Uuid,
        revision: u64,
        edit_version: u64,
        name: String,
        changes: Vec<Change>,
    },
    InBatch {
        first: usize,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    Jump,
    Proxy,
    Auth,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Skip,
    Create,
    Overwrite { id: Uuid, revision: u64, edit_version: u64 },
}

#[derive(Debug)]
pub enum ImportFailure {
    Connection(ConnectionError),
    Key(KeyError),
    Choice(RejectedChoice),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RejectedChoice {
    StalePreview,
    BadIndex,
    OverwriteTwice,
    KeyNotConfirmed,
}

impl Vault {
    pub fn preview_import(&self, batch: &Batch) -> Result<ImportPreview, ImportFailure> {
        let plan = plan::plan(&self.active_store()?.conn, &self.list_keys()?, batch, None)?;
        let items = plan
            .items
            .into_iter()
            .map(|item| {
                let record = &batch.records[item.index];
                PreviewItem {
                    index: item.index,
                    name: record.name.clone(),
                    host: item.host,
                    port: record.port,
                    user: record.user.clone(),
                    group: record.group.clone(),
                    notes: record.notes.clone(),
                    has_password: record.password.is_some(),
                    has_proxy_password: record.proxy_password.is_some() && item.proxy.is_some(),
                    auth: item.auth,
                    jump: item.jump.into_iter().map(|(hop, _)| hop).collect(),
                    proxy: item.proxy,
                    incomplete: item.incomplete,
                    blocked_by: item.blocked_by,
                    ignored: record.ignored.clone(),
                    origin: record.origin.clone(),
                    duplicate: item.duplicate,
                    default_action: item.action,
                }
            })
            .collect();
        let keys = plan
            .keys
            .into_iter()
            .map(|key| KeyPreview {
                path: key.path,
                state: key.state,
            })
            .collect();
        Ok(ImportPreview {
            items,
            keys,
            skipped: plan.skipped,
        })
    }
}

impl From<ConnectionError> for ImportFailure {
    fn from(e: ConnectionError) -> Self {
        ImportFailure::Connection(e)
    }
}

impl From<KeyError> for ImportFailure {
    fn from(e: KeyError) -> Self {
        ImportFailure::Key(e)
    }
}

impl From<VaultError> for ImportFailure {
    fn from(e: VaultError) -> Self {
        ImportFailure::Connection(e.into())
    }
}

impl From<rusqlite::Error> for ImportFailure {
    fn from(e: rusqlite::Error) -> Self {
        ImportFailure::Connection(e.into())
    }
}

impl fmt::Display for ImportFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ImportFailure::Connection(e) => e.fmt(f),
            ImportFailure::Key(e) => e.fmt(f),
            ImportFailure::Choice(reason) => write!(f, "import choices rejected: {reason:?}"),
        }
    }
}

impl std::error::Error for ImportFailure {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ImportFailure::Connection(e) => Some(e),
            ImportFailure::Key(e) => Some(e),
            ImportFailure::Choice(_) => None,
        }
    }
}

#[cfg(test)]
mod tests;
