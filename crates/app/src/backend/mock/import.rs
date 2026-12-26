use super::*;
use rokan_core::import::{AuthPreview, Change, Duplicate, KeyPreview, KeyProblem, KeyState, PreviewItem, RejectedChoice, prepare_proxy};

pub(super) fn passphrase(key: &KeyChoice) -> Option<&str> {
    key.passphrase.as_deref().map(String::as_str)
}

fn auth_ref(spec: &AuthSpec, keys: &[(PathBuf, Uuid)]) -> Option<AuthRef> {
    Some(match spec {
        AuthSpec::Password => AuthRef::Password,
        AuthSpec::Agent => AuthRef::Agent,
        AuthSpec::AgentPath(path) => AuthRef::AgentPath(path.clone()),
        AuthSpec::KeyboardInteractive => AuthRef::KeyboardInteractive,
        AuthSpec::KeyFile { path, .. } => AuthRef::Key(keys.iter().find(|(imported, _)| imported == path)?.1),
        AuthSpec::KeyFingerprint(_) => return None,
    })
}

fn imported(record: &Record, id: Uuid, old: Option<&ConnectionProfile>, keys: &[(PathBuf, Uuid)]) -> ConnectionProfile {
    let mut incomplete = record.incomplete.clone();
    let proxy = prepare_proxy(record.proxy.as_ref(), &mut incomplete);
    let auth = record
        .auth
        .iter()
        .filter_map(|spec| {
            let auth = auth_ref(spec, keys);
            if let (None, AuthSpec::KeyFile { path, .. }) = (&auth, spec) {
                incomplete.push(Incomplete::KeyUnusable {
                    path: path.display().to_string(),
                    problem: KeyProblem::Skipped,
                });
            }
            auth
        })
        .collect();
    ConnectionProfile {
        id,
        revision: old.map_or(1, |old| old.revision + 1),
        name: record.name.clone(),
        host: record.host.clone(),
        port: record.port,
        user: record.user.clone(),
        auth,
        jump: Vec::new(),
        proxy,
        known_hosts: record.known_hosts.clone(),
        group: old.and_then(|old| old.group),
        notes: record.notes.clone(),
        incomplete,
        tags: old.map_or_else(Vec::new, |old| old.tags.clone()),
        favorite: old.is_some_and(|old| old.favorite),
        last_used_at: old.and_then(|old| old.last_used_at),
        created_at: old.map_or(NOW, |old| old.created_at),
        updated_at: NOW,
        edit_version: old.map_or(1, |old| old.edit_version + 1),
        options: old.map_or_else(ConnectionOptions::default, |old| old.options.clone()),
    }
}

impl MockBackend {
    pub fn push_preview(&self, preview: ImportPreview) {
        self.lock().previews.push_back(preview);
    }

    pub fn push_commit(&self, report: BResult<ImportReport>) {
        self.lock().commits.push_back(report);
    }
}

impl State {
    pub(super) fn preview(&self, batch: &Batch) -> ImportPreview {
        let mut keys: Vec<KeyPreview> = Vec::new();
        let items = batch
            .records
            .iter()
            .enumerate()
            .map(|(index, record)| {
                let auth = record
                    .auth
                    .iter()
                    .filter_map(|spec| {
                        Some(match spec {
                            AuthSpec::Password => AuthPreview::Password,
                            AuthSpec::Agent => AuthPreview::Agent,
                            AuthSpec::AgentPath(path) => AuthPreview::AgentPath(path.clone()),
                            AuthSpec::KeyboardInteractive => AuthPreview::KeyboardInteractive,
                            AuthSpec::KeyFile { path, explicit } => {
                                let key = keys.iter().position(|key| key.path == *path).unwrap_or_else(|| {
                                    keys.push(KeyPreview {
                                        path: path.clone(),
                                        state: KeyState::Importable {
                                            fingerprint: format!("SHA256:mock-{}", path.display()),
                                            encrypted: true,
                                        },
                                    });
                                    keys.len() - 1
                                });
                                AuthPreview::Key { key, explicit: *explicit }
                            }
                            AuthSpec::KeyFingerprint(_) => return None,
                        })
                    })
                    .collect();
                let target = (record.host.as_str(), record.port, record.user.as_str());
                let existing = self
                    .connections
                    .iter()
                    .find(|profile| (profile.host.as_str(), profile.port, profile.user.as_str()) == target);
                let duplicate = match batch.records[..index].iter().position(|first| first.same_connection(record)) {
                    Some(first) => Some(Duplicate::InBatch { first }),
                    None => existing.map(|profile| {
                        let auth: Vec<AuthRef> = record.auth.iter().filter_map(|spec| auth_ref(spec, &[])).collect();
                        Duplicate::Existing {
                            id: profile.id,
                            revision: profile.revision,
                            edit_version: profile.edit_version,
                            name: profile.name.clone(),
                            changes: if profile.auth == auth { Vec::new() } else { vec![Change::Auth] },
                        }
                    }),
                };
                let mut incomplete = record.incomplete.clone();
                let proxy = prepare_proxy(record.proxy.as_ref(), &mut incomplete);
                PreviewItem {
                    index,
                    name: record.name.clone(),
                    host: record.host.clone(),
                    port: record.port,
                    user: record.user.clone(),
                    group: record.group.clone(),
                    notes: record.notes.clone(),
                    has_password: record.password.is_some(),
                    has_proxy_password: record.proxy_password.is_some() && proxy.is_some(),
                    auth,
                    jump: record.jump.clone(),
                    proxy,
                    incomplete,
                    blocked_by: Vec::new(),
                    ignored: record.ignored.clone(),
                    origin: record.origin.clone(),
                    default_action: if duplicate.is_none() { Action::Create } else { Action::Skip },
                    duplicate,
                }
            })
            .collect();
        ImportPreview {
            items,
            keys,
            skipped: batch.skipped.clone(),
        }
    }

    pub(super) fn import(&mut self, batch: &Batch, choices: ImportChoices) -> BResult<ImportReport> {
        let actions: Vec<(usize, &Record, Action)> = choices
            .actions
            .iter()
            .filter_map(|&(index, action)| Some((index, batch.records.get(index)?, action)))
            .collect();
        let stale = actions.iter().any(|(_, _, action)| match action {
            Action::Overwrite { id, edit_version, .. } => !self.connections.iter().any(|p| p.id == *id && p.edit_version == *edit_version),
            Action::Skip | Action::Create => false,
        });
        if stale {
            return Err(BackendError::Import(ImportFailure::Choice(RejectedChoice::StalePreview)));
        }
        let target = match &choices.group {
            _ if actions.iter().all(|(.., action)| *action == Action::Skip) => None,
            ImportGroup::Keep => None,
            ImportGroup::Existing(id) => Some(self.groups[self.group_index(*id)?].id),
            ImportGroup::New(name) => self.group_path(std::slice::from_ref(name))?,
        };
        let mut report = ImportReport::default();
        for key in choices.keys.iter().filter(|key| key.import && key.vault_key.is_none()) {
            let name = key
                .path
                .file_name()
                .map_or_else(|| key.path.display().to_string(), |name| name.to_string_lossy().into_owned());
            report.keys_imported.push((key.path.clone(), self.add_key(name).id));
        }
        for (index, record, action) in actions {
            let (id, old) = match action {
                Action::Skip => continue,
                Action::Create => (self.next_id(), None),
                Action::Overwrite { id, .. } => (id, self.connections.iter().position(|profile| profile.id == id)),
            };
            let mut profile = imported(record, id, old.map(|i| &self.connections[i]), &report.keys_imported);
            profile.group = match target {
                Some(group) => Some(group),
                None => self.group_path(&record.group)?.or(profile.group),
            };
            if record.password.is_some() {
                report.password_failed.push(index);
            }
            if !profile.incomplete.is_empty() {
                report.incomplete.push(index);
            }
            match old {
                Some(i) => {
                    if self.connections[i].proxy != profile.proxy {
                        self.proxy_passwords.remove(&id);
                    }
                    self.connections[i] = profile;
                    report.overwritten.push((index, id));
                }
                None => {
                    self.connections.push(profile);
                    report.created.push((index, id));
                }
            }
        }
        Ok(report)
    }
}
