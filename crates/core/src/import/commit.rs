//! Commit selected imports atomically, including keys and passwords. Vault secret
//! writes must share the transaction's connection so final validation can roll back
//! the entire batch. Validate individual drafts first and jumps only after all writes:
//! intermediate graphs may still contain references the batch removes.
//!
//! Replan under the transaction. An overwrite must still match the displayed endpoint,
//! user, revision and edit_version, even if key choices changed the preferred duplicate.
//! Require confirmation by path, fingerprint and vault id or absence for usable file
//! keys, including skipped hops used for binding. Import the planned key without
//! rereading its path. A failed password reveal preserves an existing login password.
//! Keep an omitted proxy password only for the same surviving proxy.

use std::collections::{HashMap, HashSet};
use std::iter;
use std::path::{Path, PathBuf};

use rokan_import::{AuthSpec, Batch};
use rusqlite::Connection;
use uuid::Uuid;
use zeroize::Zeroizing;

use super::plan::{HopTarget, PlannedKey, plan};
use super::{Action, AuthPreview, Duplicate, ImportFailure, KeyState, RejectedChoice};
use crate::connections::{self, AuthRef, ConnectionDraft, ConnectionError};
use crate::groups::find_or_create_group;
use crate::vault::open::{Vault, random_uuid};
use crate::vault::secrets::{FIELD_PASSWORD, FIELD_PROXY_PASSWORD, RECORD_CONNECTION};

pub struct ImportChoices {
    pub actions: Vec<(usize, Action)>,
    pub keys: Vec<KeyChoice>,
    pub group: ImportGroup,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportGroup {
    Keep,
    Existing(Uuid),
    New(String),
}

pub struct KeyChoice {
    pub path: PathBuf,
    pub fingerprint: String,
    pub vault_key: Option<Uuid>,
    pub import: bool,
    pub passphrase: Option<Zeroizing<String>>,
}

impl KeyChoice {
    pub(super) fn confirms(&self, state: &KeyState) -> bool {
        match state {
            KeyState::InVault { id, fingerprint } => self.vault_key == Some(*id) && self.fingerprint == *fingerprint,
            KeyState::Importable { fingerprint, .. } => self.vault_key.is_none() && self.fingerprint == *fingerprint,
            KeyState::Unusable(_) => false,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ImportReport {
    pub created: Vec<(usize, Uuid)>,
    pub overwritten: Vec<(usize, Uuid)>,
    pub keys_imported: Vec<(PathBuf, Uuid)>,
    pub password_failed: Vec<usize>,
    pub incomplete: Vec<usize>,
}

const STALE: ImportFailure = ImportFailure::Choice(RejectedChoice::StalePreview);

impl Vault {
    pub fn commit_import(&self, batch: &Batch, choices: &ImportChoices) -> Result<ImportReport, ImportFailure> {
        let store = self.active_store()?;
        let mut listed = HashSet::new();
        let mut overwritten = HashSet::new();
        for &(index, action) in &choices.actions {
            if index >= batch.records.len() || !listed.insert(index) {
                return Err(ImportFailure::Choice(RejectedChoice::BadIndex));
            }
            if let Action::Overwrite { id, .. } = action
                && !overwritten.insert(id)
            {
                return Err(ImportFailure::Choice(RejectedChoice::OverwriteTwice));
            }
        }
        let tx = store.conn.unchecked_transaction()?;
        let plan = plan(&tx, &self.list_keys()?, batch, Some(choices))?;
        let planned: HashSet<usize> = plan.items.iter().map(|item| item.index).collect();
        if choices
            .actions
            .iter()
            .any(|&(index, action)| action != Action::Skip && !planned.contains(&index))
        {
            return Err(ImportFailure::Choice(RejectedChoice::BadIndex));
        }
        let mut targets = HashMap::new();
        for item in &plan.items {
            match (item.action, &item.duplicate) {
                (Action::Skip, _) | (Action::Create, None) => {}
                (Action::Overwrite { id, revision, edit_version }, Some(Duplicate::Existing { .. })) => {
                    let record = &batch.records[item.index];
                    let target = connections::load(&tx, id)?
                        .filter(|old| {
                            (old.revision, old.edit_version) == (revision, edit_version)
                                && (old.host.as_str(), old.port, old.user.as_str()) == (item.host.as_str(), record.port, record.user.as_str())
                        })
                        .ok_or(STALE)?;
                    targets.insert(item.index, target);
                }
                _ => return Err(STALE),
            }
        }
        let writes: Vec<_> = plan.items.iter().filter(|item| item.action != Action::Skip).collect();

        let chosen: HashMap<&Path, &KeyChoice> = choices.keys.iter().map(|choice| (choice.path.as_path(), choice)).collect();
        let checked_paths: HashSet<&Path> = writes
            .iter()
            .flat_map(|item| iter::once(item.index).chain(batch.records[item.index].jump.iter().copied()))
            .flat_map(|index| &batch.records[index].auth)
            .filter_map(|spec| match spec {
                AuthSpec::KeyFile { path, .. } => Some(path.as_path()),
                _ => None,
            })
            .collect();
        for key in plan.keys.iter().filter(|key| checked_paths.contains(key.path.as_path())) {
            match chosen.get(key.path.as_path()) {
                None if matches!(key.state, KeyState::Unusable(_)) => {}
                None => return Err(ImportFailure::Choice(RejectedChoice::KeyNotConfirmed)),
                Some(choice) if !choice.confirms(&key.state) => return Err(STALE),
                Some(_) => {}
            }
        }
        let mut report = ImportReport::default();
        let mut keys: HashMap<usize, Uuid> = HashMap::new();
        let mut imported: HashMap<&str, Uuid> = HashMap::new();
        for item in &writes {
            for auth in &item.auth {
                if let AuthPreview::Key { key, .. } = auth
                    && !keys.contains_key(key)
                {
                    let id = self.key_id(&tx, &plan.keys[*key], &mut imported, &mut report.keys_imported)?;
                    keys.insert(*key, id);
                }
            }
        }

        let mut ids = HashMap::with_capacity(writes.len());
        for item in &writes {
            let id = match item.action {
                Action::Overwrite { id, .. } => id,
                _ => random_uuid()?,
            };
            ids.insert(item.index, id);
        }
        let target = match &choices.group {
            _ if writes.is_empty() => None,
            ImportGroup::Keep => None,
            ImportGroup::Existing(id) => Some(*id),
            ImportGroup::New(name) => Some(find_or_create_group(&tx, None, name)?),
        };
        let mut groups: HashMap<Vec<String>, Uuid> = HashMap::new();
        let mut written = Vec::with_capacity(writes.len());
        for item in &writes {
            let record = &batch.records[item.index];
            let id = ids[&item.index];
            let previous = targets.remove(&item.index);
            let auth = item
                .auth
                .iter()
                .map(|preview| match preview {
                    AuthPreview::Password => AuthRef::Password,
                    AuthPreview::Agent => AuthRef::Agent,
                    AuthPreview::AgentPath(path) => AuthRef::AgentPath(path.clone()),
                    AuthPreview::KeyboardInteractive => AuthRef::KeyboardInteractive,
                    AuthPreview::Key { key, .. } => AuthRef::Key(keys[key]),
                })
                .collect();
            let group = match target {
                Some(group) => Some(group),
                None => group_path(&tx, &record.group, &mut groups)?.or(previous.as_ref().and_then(|old| old.group)),
            };
            let draft = ConnectionDraft {
                name: record.name.clone(),
                host: item.host.clone(),
                port: record.port,
                user: record.user.clone(),
                auth,
                jump: item
                    .jump
                    .iter()
                    .map(|&(_, target)| match target {
                        HopTarget::Existing(id) => id,
                        HopTarget::Batch(hop) => ids[&hop],
                    })
                    .collect(),
                proxy: item.proxy.clone(),
                known_hosts: record.known_hosts.clone().or_else(|| previous.as_ref().and_then(|old| old.known_hosts.clone())),
                group,
                notes: match &previous {
                    Some(old) if record.notes.is_empty() => old.notes.clone(),
                    _ => record.notes.clone(),
                },
                incomplete: item.incomplete.clone(),
                tags: previous.as_ref().map(|old| old.tags.clone()).unwrap_or_default(),
                favorite: previous.as_ref().is_some_and(|old| old.favorite),
                options: previous.as_ref().map(|old| old.options.clone()).unwrap_or_default(),
            };
            let draft = connections::validate_own(&tx, draft, previous.as_ref())?;
            let profile = connections::write_unvalidated(&tx, id, draft.clone(), previous.as_ref())?;

            let record_id = id.to_string();
            let mut failed = false;
            if let Some(secret) = &record.password {
                match secret.reveal() {
                    Ok(password) => self.put_secret(RECORD_CONNECTION, &record_id, FIELD_PASSWORD, password.as_bytes())?,
                    Err(_) => failed = true,
                }
            }
            let proxy_password = match (&profile.proxy, &record.proxy_password) {
                (Some(_), Some(secret)) => match secret.reveal() {
                    Ok(password) => Some(password),
                    Err(_) => {
                        failed = true;
                        None
                    }
                },
                _ => None,
            };
            match (proxy_password, &previous) {
                (Some(password), _) => self.put_secret(RECORD_CONNECTION, &record_id, FIELD_PROXY_PASSWORD, password.as_bytes())?,
                (None, Some(old)) if profile.proxy.is_none() || old.proxy != profile.proxy => {
                    self.delete_secret(RECORD_CONNECTION, &record_id, FIELD_PROXY_PASSWORD)?;
                }
                (None, _) => {}
            }

            let done = (item.index, id);
            match previous {
                Some(_) => report.overwritten.push(done),
                None => report.created.push(done),
            }
            if failed {
                report.password_failed.push(item.index);
            }
            if !profile.incomplete.is_empty() {
                report.incomplete.push(item.index);
            }
            written.push((profile, draft));
        }
        for (profile, draft) in written {
            connections::validate_in(&tx, Some(&profile), draft)?;
        }
        tx.commit()?;
        Ok(report)
    }

    fn key_id<'a>(
        &self,
        conn: &Connection,
        key: &'a PlannedKey,
        imported: &mut HashMap<&'a str, Uuid>,
        keys_imported: &mut Vec<(PathBuf, Uuid)>,
    ) -> Result<Uuid, ImportFailure> {
        let (fingerprint, private) = match (&key.state, &key.key) {
            (KeyState::InVault { id, .. }, _) => return Ok(*id),
            (KeyState::Importable { fingerprint, .. }, Some(private)) if !private.is_encrypted() => (fingerprint, private),
            _ => return Err(STALE),
        };
        if let Some(&id) = imported.get(fingerprint.as_str()) {
            return Ok(id);
        }
        let name = key
            .path
            .file_name()
            .map_or_else(|| key.path.display().to_string(), |name| name.to_string_lossy().into_owned());
        let info = self.store_key_in(conn, &name, private)?;
        imported.insert(fingerprint, info.id);
        keys_imported.push((key.path.clone(), info.id));
        Ok(info.id)
    }
}

fn group_path(conn: &Connection, path: &[String], groups: &mut HashMap<Vec<String>, Uuid>) -> Result<Option<Uuid>, ConnectionError> {
    let mut parent = None;
    for depth in 1..=path.len() {
        let id = match groups.get(&path[..depth]) {
            Some(&id) => id,
            None => {
                let id = find_or_create_group(conn, parent, &path[depth - 1])?;
                groups.insert(path[..depth].to_vec(), id);
                id
            }
        };
        parent = Some(id);
    }
    Ok(parent)
}

#[cfg(test)]
mod tests;
