//! `test_connection` asks only the one-shot prompt, returns a fixed `TrialReport`, neither validates
//! the draft nor stores anything; `last_trial` keeps the latest call's draft and each password's kind.

use super::*;
use rokan_core::connections::{ConnectionField, transport_changed, validate_proxy_user};
use rokan_core::ssh::{KeySource, KnownKey, Undecidable};
use ssh_key::public::Ed25519PublicKey;

#[derive(Clone, Copy)]
pub(super) enum Secret {
    Keep,
    Clear,
    Set,
}

impl Secret {
    pub(super) fn of(change: &SecretChange) -> Secret {
        match change {
            SecretChange::Keep => Secret::Keep,
            SecretChange::Clear => Secret::Clear,
            SecretChange::Set(_) => Secret::Set,
        }
    }

    pub(super) fn value(change: &SecretChange) -> Option<&str> {
        match change {
            SecretChange::Set(value) => Some(value.as_str()),
            SecretChange::Keep | SecretChange::Clear => None,
        }
    }

    pub(super) fn name(self) -> &'static str {
        match self {
            Secret::Keep => "keep",
            Secret::Clear => "clear",
            Secret::Set => "set",
        }
    }

    fn apply(self, id: Uuid, stored: &mut HashSet<Uuid>) {
        match self {
            Secret::Keep => {}
            Secret::Clear => {
                stored.remove(&id);
            }
            Secret::Set => {
                stored.insert(id);
            }
        }
    }
}

pub(super) fn connection_error(e: ConnectionError) -> BackendError {
    BackendError::Connection(e)
}

pub(super) fn profile_error(e: ConnectionError) -> BackendError {
    BackendError::Manager(ManagerError::Profile(e))
}

pub(super) fn edited(profile: &mut ConnectionProfile, edit: impl FnOnce(&mut ConnectionProfile)) {
    edit(profile);
    profile.edit_version += 1;
    profile.updated_at = NOW;
}

pub(super) fn ed25519(byte: u8) -> PublicKey {
    PublicKey::new(KeyData::Ed25519(Ed25519PublicKey([byte; 32])), "")
}

pub(super) fn endpoint_of(profile: &ConnectionProfile) -> Endpoint {
    Endpoint {
        host: profile.host.clone(),
        port: profile.port,
    }
}

pub(super) fn canonical(endpoint: Endpoint) -> BResult<Endpoint> {
    let host = Endpoint::parse_host(&endpoint.host).map_err(|_| connection_error(ConnectionError::Invalid(ConnectionField::Host)))?;
    Ok(Endpoint { host, ..endpoint })
}

pub(super) fn same_key(a: &PublicKey, b: &PublicKey) -> bool {
    a.key_data() == b.key_data()
}

pub(super) fn stored_trust(keys: &[PublicKey], key: &PublicKey) -> TrustState {
    if keys.iter().any(|stored| same_key(stored, key)) {
        TrustState::Trusted
    } else if keys.is_empty() {
        TrustState::Unknown
    } else {
        let known = keys.iter().map(|key| KnownKey {
            key: key.clone(),
            source: KeySource::Rokan,
        });
        TrustState::Mismatch { known: known.collect() }
    }
}

pub(super) fn host_key_error(connection: Uuid, endpoint: Endpoint, revision: u64, state: TrustState) -> ManagerError {
    let key = ed25519(PRESENTED);
    ManagerError::HostKey {
        connection,
        endpoint,
        state,
        fingerprint: key.fingerprint(HashAlg::Sha256).to_string(),
        key: Box::new(key),
        revision,
    }
}

impl MockBackend {
    pub fn host_key_calls(&self) -> Vec<HostKeyCall> {
        self.lock().host_key_calls.clone()
    }

    pub fn last_trial(&self) -> Option<TrialCall> {
        self.lock().last_trial.clone()
    }

    pub fn add_host_key(&self, endpoint: Endpoint, key: PublicKey) {
        if let Ok(endpoint) = canonical(endpoint) {
            let mut state = self.lock();
            let keys = state.trusted.entry(endpoint).or_default();
            if !keys.iter().any(|stored| same_key(stored, &key)) {
                keys.push(key);
            }
        }
    }
}

impl State {
    pub(super) fn pin_failure(&mut self, connection: Uuid) -> Option<ManagerError> {
        let profile = match crate::pins::complete_profile(&self.connections, connection) {
            Ok(profile) => profile,
            Err(error) => return Some(ManagerError::Profile(error)),
        };
        if let Some((kind, source)) = self.armed.take() {
            return Some(self.host_key_failure(connection, kind, source));
        }
        let presented = ed25519(PRESENTED);
        self.hops(profile).iter().find_map(|hop| {
            let endpoint = endpoint_of(hop);
            let trust = stored_trust(self.trusted.get(&endpoint)?, &presented);
            (trust != TrustState::Trusted).then(|| host_key_error(hop.id, endpoint, hop.revision, trust))
        })
    }

    pub(super) fn host_key_failure(&mut self, connection: Uuid, kind: HostKeyKind, source: MockKnownSource) -> ManagerError {
        let Some(profile) = self.connections.iter().find(|profile| profile.id == connection).cloned() else {
            return ManagerError::Profile(ConnectionError::NotFound);
        };
        let file = PathBuf::from(HOME).join(".ssh/known_hosts");
        let state = match (kind, source) {
            (HostKeyKind::Unknown, _) => TrustState::Unknown,
            (HostKeyKind::Mismatch, MockKnownSource::Rokan) => {
                let keys = self.trusted.entry(endpoint_of(&profile)).or_default();
                keys.retain(|key| *key != ed25519(PRESENTED));
                if keys.is_empty() {
                    keys.push(ed25519(OLD));
                }
                let known = keys.iter().map(|key| KnownKey {
                    key: key.clone(),
                    source: KeySource::Rokan,
                });
                TrustState::Mismatch { known: known.collect() }
            }
            (HostKeyKind::Mismatch, MockKnownSource::Openssh) => TrustState::Mismatch {
                known: vec![KnownKey {
                    key: ed25519(OLD),
                    source: KeySource::OpenSsh(file),
                }],
            },
            (HostKeyKind::Revoked, _) => TrustState::Revoked,
            (HostKeyKind::CertAuthority, _) => TrustState::Undecidable(Undecidable::CertAuthorityOnly),
            (HostKeyKind::Undecidable, _) => TrustState::Undecidable(Undecidable::FileUnreadable(file.into_boxed_path())),
        };
        host_key_error(profile.id, endpoint_of(&profile), profile.revision, state)
    }

    pub(super) fn connection_index(&self, id: Uuid) -> BResult<usize> {
        self.ready()?;
        self.connections
            .iter()
            .position(|profile| profile.id == id)
            .ok_or(connection_error(ConnectionError::NotFound))
    }

    pub(super) fn group_index(&self, id: Uuid) -> BResult<usize> {
        self.ready()?;
        self.groups
            .iter()
            .position(|group| group.id == id)
            .ok_or(connection_error(ConnectionError::NotFound))
    }

    pub(super) fn key_index(&self, id: Uuid) -> BResult<usize> {
        self.ready()?;
        self.keys.iter().position(|key| key.id == id).ok_or(BackendError::Key(KeyError::NotFound))
    }

    pub(super) fn validate(&self, old: Option<&ConnectionProfile>, mut draft: ConnectionDraft) -> BResult<ConnectionDraft> {
        let fail = |e| Err(connection_error(e));
        let invalid = |field| fail(ConnectionError::Invalid(field));
        let Ok(host) = Endpoint::parse_host(&draft.host) else {
            return invalid(ConnectionField::Host);
        };
        draft.host = host;
        if draft.port == 0 {
            return invalid(ConnectionField::Port);
        }
        let complete = draft.incomplete.is_empty();
        if (complete && draft.user.is_empty()) || draft.user.contains(char::is_control) {
            return invalid(ConnectionField::User);
        }
        if complete && draft.auth.is_empty() {
            return invalid(ConnectionField::Auth);
        }
        for auth in &draft.auth {
            if let AuthRef::Key(key) = auth
                && !old.is_some_and(|old| old.auth.contains(auth))
                && !self.keys.iter().any(|stored| stored.id == *key)
            {
                return invalid(ConnectionField::Auth);
            }
        }
        draft.tags = normalized_tags(draft.tags).map_err(connection_error)?;
        if let Some(group) = draft.group
            && !self.groups.iter().any(|stored| stored.id == group)
        {
            return fail(ConnectionError::NotFound);
        }
        if let Some(proxy) = &mut draft.proxy {
            let Ok(host) = Endpoint::parse_host(&proxy.host) else {
                return invalid(ConnectionField::ProxyHost);
            };
            proxy.host = host;
            if proxy.port == 0 {
                return invalid(ConnectionField::ProxyPort);
            }
            validate_proxy_user(proxy.kind, proxy.user.as_deref()).map_err(connection_error)?;
        }
        if draft.jump.iter().any(|hop| !self.connections.iter().any(|profile| profile.id == *hop)) {
            return fail(ConnectionError::NotFound);
        }
        Ok(draft)
    }

    pub(super) fn known_connection(&self, id: Uuid) -> BResult<()> {
        self.ready()?;
        if self.connections.iter().any(|profile| profile.id == id) {
            Ok(())
        } else {
            Err(profile_error(ConnectionError::NotFound))
        }
    }

    pub(super) fn save_connection(
        &mut self,
        id: Option<Uuid>,
        draft: ConnectionDraft,
        expected_version: Option<u64>,
        password: Secret,
        proxy_password: Secret,
    ) -> BResult<ConnectionProfile> {
        match (password, proxy_password) {
            (Secret::Set, _) | (_, Secret::Set) => self.unlocked()?,
            _ => self.ready()?,
        }
        let old = match id {
            Some(id) => {
                let old = self.connections[self.connection_index(id)?].clone();
                if Some(old.edit_version) != expected_version {
                    return Err(connection_error(ConnectionError::Changed));
                }
                Some(old)
            }
            None => None,
        };
        let draft = self.validate(old.as_ref(), draft)?;
        let (password, proxy_password) = match &old {
            Some(old) => (
                if (&old.host, old.port, &old.user) != (&draft.host, draft.port, &draft.user) && matches!(password, Secret::Keep) {
                    Secret::Clear
                } else {
                    password
                },
                if old.proxy != draft.proxy && matches!(proxy_password, Secret::Keep) {
                    Secret::Clear
                } else {
                    proxy_password
                },
            ),
            None => (password, proxy_password),
        };
        let id = match id {
            Some(id) => id,
            None => self.next_id(),
        };
        if old.as_ref().is_some_and(|old| old.host != draft.host || old.port != draft.port) {
            self.host_info.remove(&id);
        }
        let profile = ConnectionProfile {
            id,
            revision: old.as_ref().map_or(1, |old| old.revision + u64::from(transport_changed(old, &draft))),
            name: draft.name,
            host: draft.host,
            port: draft.port,
            user: draft.user,
            auth: draft.auth,
            jump: draft.jump,
            proxy: draft.proxy,
            known_hosts: draft.known_hosts,
            group: draft.group,
            notes: draft.notes,
            incomplete: draft.incomplete,
            tags: draft.tags,
            favorite: draft.favorite,
            last_used_at: old.as_ref().and_then(|old| old.last_used_at),
            created_at: old.as_ref().map_or(NOW, |old| old.created_at),
            updated_at: NOW,
            edit_version: old.as_ref().map_or(1, |old| old.edit_version + 1),
            options: draft.options,
        };
        password.apply(id, &mut self.passwords);
        proxy_password.apply(id, &mut self.proxy_passwords);
        match self.connections.iter_mut().find(|stored| stored.id == id) {
            Some(stored) => *stored = profile.clone(),
            None => self.connections.push(profile.clone()),
        }
        Ok(profile)
    }

    pub(super) fn group_path(&mut self, path: &[String]) -> BResult<Option<Uuid>> {
        let mut parent = None;
        for name in path {
            let found = self.groups.iter().find(|group| group.parent == parent && group.name == *name);
            parent = Some(match found {
                Some(group) => group.id,
                None => {
                    self.check_group_name(parent, name, None)?;
                    let id = self.next_id();
                    self.groups.push(Group {
                        id,
                        parent,
                        name: name.clone(),
                        updated_at: NOW,
                    });
                    id
                }
            });
        }
        Ok(parent)
    }

    pub(super) fn check_group_name(&self, parent: Option<Uuid>, name: &str, except: Option<Uuid>) -> BResult<()> {
        let taken = self
            .groups
            .iter()
            .any(|group| group.parent == parent && group.name == name && Some(group.id) != except);
        if name.is_empty() || name.contains(char::is_control) || taken {
            return Err(connection_error(ConnectionError::Invalid(ConnectionField::Group)));
        }
        Ok(())
    }

    pub(super) fn check_parent(&self, parent: Option<Uuid>) -> BResult<()> {
        if parent.is_some_and(|parent| self.groups.iter().all(|group| group.id != parent)) {
            return Err(connection_error(ConnectionError::Invalid(ConnectionField::Group)));
        }
        Ok(())
    }

    pub(super) fn delete_group(&mut self, id: Uuid) -> BResult<()> {
        let index = self.group_index(id)?;
        let parent = self.groups[index].parent;
        let clash = self.groups.iter().filter(|child| child.parent == Some(id)).any(|child| {
            self.groups
                .iter()
                .any(|sibling| sibling.parent == parent && sibling.id != id && sibling.name == child.name)
        });
        if clash {
            return Err(connection_error(ConnectionError::Invalid(ConnectionField::Group)));
        }
        for child in self.groups.iter_mut().filter(|child| child.parent == Some(id)) {
            child.parent = parent;
            child.updated_at = NOW;
        }
        for profile in self.connections.iter_mut().filter(|profile| profile.group == Some(id)) {
            edited(profile, |profile| profile.group = parent);
        }
        self.groups.remove(index);
        Ok(())
    }
}
