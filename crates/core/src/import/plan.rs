//! Read-only import plan shared by preview and commit.
//!
//! Apply confirmed key choices per path before matching routes. Skipped-only hops
//! need fingerprints, not decryption. Keep the actual importable key for commit.
//! Batch duplicates take precedence. For an existing normalized host, port and user,
//! prefer the oldest matching route, comparing keys by fingerprint.
//!
//! Bind a skipped existing hop only if both sides are complete and routes match.
//! Use its post-overwrite route, including inherited known_hosts. Check jumps using
//! final ids, including incoming references from untouched profiles. A hop made
//! incomplete by graph checks must still block its dependants.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use rokan_import::{AuthSpec, Batch, Incomplete, KeyProblem, ProxySpec, ProxyType, Record, SkipReason, Skipped};
use rokan_ssh::Endpoint;
use rokan_ssh::transport::ProxyKind;
use rusqlite::Connection;
use ssh_key::PrivateKey;
use uuid::Uuid;

use super::{Action, AuthPreview, Change, Duplicate, ImportChoices, ImportFailure, KeyChoice, KeyState, keys};
use crate::connections::{self, AuthRef, ConnectionProfile, ProxyConfig};
use crate::keys::KeyInfo;

pub(crate) struct Plan {
    pub(crate) items: Vec<PlannedItem>,
    pub(crate) keys: Vec<PlannedKey>,
    pub(crate) skipped: Vec<Skipped>,
}

pub(crate) struct PlannedItem {
    pub(crate) index: usize,
    pub(crate) host: String,
    pub(crate) auth: Vec<AuthPreview>,
    pub(crate) jump: Vec<(usize, HopTarget)>,
    pub(crate) proxy: Option<ProxyConfig>,
    pub(crate) incomplete: Vec<Incomplete>,
    pub(crate) blocked_by: Vec<String>,
    pub(crate) duplicate: Option<Duplicate>,
    pub(crate) action: Action,
}

pub(crate) struct PlannedKey {
    pub(crate) path: PathBuf,
    pub(crate) state: KeyState,
    pub(crate) key: Option<PrivateKey>,
    pub(crate) refused: Option<KeyProblem>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum HopTarget {
    Batch(usize),
    Existing(Uuid),
}

type Hop<'a> = Option<(&'a str, u16, &'a str)>;

#[derive(PartialEq)]
struct Route<'a> {
    jump: Vec<Hop<'a>>,
    proxy: Option<&'a ProxyConfig>,
    auth: Vec<Method<'a>>,
    known_hosts: Option<&'a [PathBuf]>,
}

#[derive(PartialEq)]
enum Method<'a> {
    Password,
    Agent,
    AgentPath(&'a Path),
    KeyboardInteractive,
    Key(Option<&'a str>),
}

struct Keys<'a> {
    vault: &'a [KeyInfo],
    chosen: HashMap<&'a Path, &'a KeyChoice>,
    written: HashSet<&'a Path>,
    list: Vec<PlannedKey>,
    by_path: HashMap<PathBuf, usize>,
    by_fingerprint: HashMap<String, usize>,
}

struct Lookup<'a> {
    records: &'a [Record],
    items: &'a [Option<PlannedItem>],
    keys: &'a [PlannedKey],
    vault_keys: &'a [KeyInfo],
    by_id: &'a HashMap<Uuid, &'a ConnectionProfile>,
}

pub(crate) fn plan(conn: &Connection, vault_keys: &[KeyInfo], batch: &Batch, choices: Option<&ImportChoices>) -> Result<Plan, ImportFailure> {
    let existing = connections::list(conn)?;
    let by_id: HashMap<Uuid, &ConnectionProfile> = existing.iter().map(|profile| (profile.id, profile)).collect();
    let mut by_endpoint: HashMap<(&str, u16, &str), Vec<&ConnectionProfile>> = HashMap::new();
    for profile in &existing {
        by_endpoint.entry((&profile.host, profile.port, &profile.user)).or_default().push(profile);
    }
    let records = &batch.records;
    let mut keys = Keys {
        vault: vault_keys,
        chosen: choices
            .into_iter()
            .flat_map(|choices| &choices.keys)
            .map(|choice| (choice.path.as_path(), choice))
            .collect(),
        written: choices
            .into_iter()
            .flat_map(|choices| &choices.actions)
            .filter(|&&(_, action)| action != Action::Skip)
            .filter_map(|&(index, _)| records.get(index))
            .flat_map(|record| &record.auth)
            .filter_map(|spec| match spec {
                AuthSpec::KeyFile { path, .. } => Some(path.as_path()),
                _ => None,
            })
            .collect(),
        list: Vec::new(),
        by_path: HashMap::new(),
        by_fingerprint: HashMap::new(),
    };
    let mut skipped = batch.skipped.clone();
    let mut items: Vec<Option<PlannedItem>> = records
        .iter()
        .enumerate()
        .map(|(index, record)| {
            let item = prepare(index, record, &mut keys);
            if item.is_none() {
                skipped.push(Skipped {
                    name: record.name.clone(),
                    origin: record.origin.clone(),
                    reason: SkipReason::InvalidHost,
                });
            }
            item
        })
        .collect();
    let keys = keys.list;

    let mut duplicates: Vec<Option<Duplicate>> = {
        let lookup = Lookup {
            records,
            items: &items,
            keys: &keys,
            vault_keys,
            by_id: &by_id,
        };
        let mut earlier: HashMap<(&str, u16, &str), Vec<usize>> = HashMap::new();
        items
            .iter()
            .enumerate()
            .map(|(index, item)| {
                let item = item.as_ref()?;
                let record = &records[index];
                let endpoint = (item.host.as_str(), record.port, record.user.as_str());
                let same = earlier.entry(endpoint).or_default();
                let first = same.iter().copied().find(|&first| records[first].same_connection(record));
                same.push(index);
                if let Some(first) = first {
                    return Some(Duplicate::InBatch { first });
                }
                let candidates = by_endpoint.get(&endpoint)?;
                let route = lookup.batch_route(index, item);
                let chosen = candidates
                    .iter()
                    .find(|profile| lookup.existing_route(profile) == route)
                    .unwrap_or(&candidates[0]);
                Some(Duplicate::Existing {
                    id: chosen.id,
                    revision: chosen.revision,
                    edit_version: chosen.edit_version,
                    name: chosen.name.clone(),
                    changes: Vec::new(),
                })
            })
            .collect()
    };

    let action: Vec<Action> = match choices.map(|choices| &choices.actions) {
        None => duplicates
            .iter()
            .map(|duplicate| if duplicate.is_some() { Action::Skip } else { Action::Create })
            .collect(),
        Some(actions) => {
            let mut chosen = vec![Action::Skip; records.len()];
            for &(index, action) in actions {
                if let Some(slot) = chosen.get_mut(index) {
                    *slot = action;
                }
            }
            chosen
        }
    };
    let writes: Vec<bool> = (0..records.len())
        .map(|index| items[index].is_some() && action[index] != Action::Skip)
        .collect();
    let overwritten: HashMap<Uuid, usize> = (0..records.len())
        .filter_map(|index| match action[index] {
            Action::Overwrite { id, .. } if writes[index] => Some((id, index)),
            _ => None,
        })
        .collect();
    let node = |target: HopTarget| match target {
        HopTarget::Batch(index) => match action[index] {
            Action::Overwrite { id, .. } => HopTarget::Existing(id),
            _ => target,
        },
        HopTarget::Existing(_) => target,
    };

    let resolved: Vec<Vec<(usize, Option<HopTarget>)>> = {
        let lookup = Lookup {
            records,
            items: &items,
            keys: &keys,
            vault_keys,
            by_id: &by_id,
        };
        let resolve = |hop: usize| {
            let hop = match (&duplicates[hop], action[hop]) {
                (Some(Duplicate::InBatch { first }), Action::Skip) => *first,
                _ => hop,
            };
            let item = items[hop].as_ref()?;
            if writes[hop] {
                return Some(HopTarget::Batch(hop));
            }
            let Some(Duplicate::Existing { id, .. }) = &duplicates[hop] else {
                return None;
            };
            let bindable = item.incomplete.is_empty()
                && match overwritten.get(id) {
                    Some(&by) => items[by]
                        .as_ref()
                        .is_some_and(|other| other.incomplete.is_empty() && lookup.overwrite_route(by, other, by_id[id]) == lookup.batch_route(hop, item)),
                    None => by_id[id].incomplete.is_empty() && lookup.existing_route(by_id[id]) == lookup.batch_route(hop, item),
                };
            bindable.then_some(HopTarget::Existing(*id))
        };
        (0..records.len())
            .map(|index| match items[index] {
                Some(_) => records[index].jump.iter().map(|&hop| (hop, resolve(hop))).collect(),
                None => Vec::new(),
            })
            .collect()
    };
    for (item, hops) in items.iter_mut().zip(resolved) {
        let Some(item) = item else { continue };
        match hops.iter().map(|&(hop, target)| target.map(|target| (hop, target))).collect::<Option<Vec<_>>>() {
            Some(jump) => item.jump = jump,
            None => item
                .incomplete
                .extend(hops.iter().filter(|(_, target)| target.is_none()).map(|&(hop, _)| Incomplete::JumpNotImported {
                    hop: records[hop].name.clone(),
                })),
        }
    }

    for (index, item) in items.iter_mut().enumerate() {
        let Some(item) = item else { continue };
        let own = node(HopTarget::Batch(index));
        let nodes: Vec<HopTarget> = item.jump.iter().map(|&(_, target)| node(target)).collect();
        if nodes.iter().enumerate().any(|(at, &hop)| hop == own || nodes[..at].contains(&hop)) {
            item.incomplete.push(Incomplete::InvalidValue { field: "jump".to_owned() });
            item.jump.clear();
        }
    }

    let mut hops: HashSet<HopTarget> = existing
        .iter()
        .filter(|profile| !overwritten.contains_key(&profile.id))
        .flat_map(|profile| profile.jump.iter().map(|&id| HopTarget::Existing(id)))
        .collect();
    for (index, item) in items.iter().enumerate() {
        if let Some(item) = item
            && writes[index]
        {
            hops.extend(item.jump.iter().map(|&(_, target)| node(target)));
        }
    }
    for (index, item) in items.iter_mut().enumerate() {
        if let Some(item) = item
            && writes[index]
            && hops.contains(&node(HopTarget::Batch(index)))
            && (!item.jump.is_empty() || item.proxy.is_some())
        {
            item.jump.clear();
            item.proxy = None;
            item.incomplete.push(Incomplete::NestedJump {
                hop: records[index].name.clone(),
            });
        }
    }

    for item in items.iter_mut().flatten() {
        let nested: Vec<Incomplete> = item
            .jump
            .iter()
            .filter_map(|&(hop, target)| match target {
                HopTarget::Existing(id) if !overwritten.contains_key(&id) && (!by_id[&id].jump.is_empty() || by_id[&id].proxy.is_some()) => {
                    Some(Incomplete::NestedJump {
                        hop: records[hop].name.clone(),
                    })
                }
                _ => None,
            })
            .collect();
        if !nested.is_empty() {
            item.incomplete.extend(nested);
            item.jump.clear();
        }
    }

    let lookup = Lookup {
        records,
        items: &items,
        keys: &keys,
        vault_keys,
        by_id: &by_id,
    };
    for (index, duplicate) in duplicates.iter_mut().enumerate() {
        if let (Some(item), Some(Duplicate::Existing { id, changes, .. })) = (&items[index], duplicate) {
            let ours = lookup.final_route(index, item);
            let theirs = lookup.existing_route(by_id[id]);
            *changes = [
                (Change::Jump, theirs.jump != ours.jump),
                (Change::Proxy, theirs.proxy != ours.proxy),
                (Change::Auth, theirs.auth != ours.auth),
            ]
            .into_iter()
            .filter(|&(_, changed)| changed)
            .map(|(change, _)| change)
            .collect();
        }
    }

    let blocked: Vec<Vec<String>> = items
        .iter()
        .map(|item| {
            let Some(item) = item.as_ref().filter(|item| item.incomplete.is_empty()) else {
                return Vec::new();
            };
            item.jump
                .iter()
                .filter_map(|&(_, target)| {
                    let (incomplete, name) = match target {
                        HopTarget::Existing(id) if !overwritten.contains_key(&id) => (&by_id[&id].incomplete, &by_id[&id].name),
                        HopTarget::Existing(id) => (&items[overwritten[&id]].as_ref()?.incomplete, &records[overwritten[&id]].name),
                        HopTarget::Batch(hop) => (&items[hop].as_ref()?.incomplete, &records[hop].name),
                    };
                    (!incomplete.is_empty()).then(|| name.clone())
                })
                .collect()
        })
        .collect();

    let items = items
        .into_iter()
        .zip(duplicates.into_iter().zip(action).zip(blocked))
        .filter_map(|(item, ((duplicate, action), blocked_by))| {
            item.map(|item| PlannedItem {
                duplicate,
                action,
                blocked_by,
                ..item
            })
        })
        .collect();
    Ok(Plan { items, keys, skipped })
}

pub fn prepare_proxy(proxy: Option<&ProxySpec>, incomplete: &mut Vec<Incomplete>) -> Option<ProxyConfig> {
    let proxy = proxy?;
    let kind = match proxy.kind {
        ProxyType::Socks5 => ProxyKind::Socks5,
        ProxyType::Http => ProxyKind::Http,
    };
    match Endpoint::parse_host(&proxy.host) {
        Ok(host) if connections::validate_proxy_user(kind, proxy.user.as_deref()).is_ok() => Some(ProxyConfig {
            kind,
            host,
            port: proxy.port,
            user: proxy.user.clone(),
        }),
        _ => {
            incomplete.push(Incomplete::InvalidValue { field: "proxy".to_owned() });
            None
        }
    }
}

fn prepare(index: usize, record: &Record, keys: &mut Keys) -> Option<PlannedItem> {
    let host = Endpoint::parse_host(&record.host).ok()?;
    let mut incomplete = record.incomplete.clone();
    let proxy = prepare_proxy(record.proxy.as_ref(), &mut incomplete);
    let mut auth = Vec::with_capacity(record.auth.len());
    for spec in &record.auth {
        auth.push(match spec {
            AuthSpec::Password => AuthPreview::Password,
            AuthSpec::Agent => AuthPreview::Agent,
            AuthSpec::AgentPath(path) => AuthPreview::AgentPath(path.clone()),
            AuthSpec::KeyboardInteractive => AuthPreview::KeyboardInteractive,
            AuthSpec::KeyFile { path, explicit } => {
                let key = keys.file(path);
                let problem = match (&keys.list[key].state, keys.list[key].refused) {
                    (KeyState::Unusable(KeyProblem::Missing), _) => continue,
                    (KeyState::Unusable(problem), _) => Some(*problem),
                    (_, refused) => refused,
                };
                match problem {
                    None => AuthPreview::Key { key, explicit: *explicit },
                    Some(problem) => {
                        if *explicit {
                            incomplete.push(Incomplete::KeyUnusable {
                                path: path.display().to_string(),
                                problem,
                            });
                        }
                        continue;
                    }
                }
            }
            AuthSpec::KeyFingerprint(fingerprint) => match keys.fingerprint(fingerprint) {
                Some(key) => AuthPreview::Key { key, explicit: true },
                None => {
                    incomplete.push(Incomplete::KeyNotFound {
                        fingerprint: fingerprint.clone(),
                    });
                    continue;
                }
            },
        });
    }
    if auth.is_empty() && !record.auth.is_empty() {
        incomplete.push(Incomplete::NoAuthMethod);
    }
    Some(PlannedItem {
        index,
        host,
        auth,
        jump: Vec::new(),
        proxy,
        incomplete,
        blocked_by: Vec::new(),
        duplicate: None,
        action: Action::Skip,
    })
}

impl Keys<'_> {
    fn file(&mut self, path: &Path) -> usize {
        if let Some(&key) = self.by_path.get(path) {
            return key;
        }
        let (state, mut key) = keys::read(path, self.vault);
        let refused = self
            .chosen
            .get(path)
            .and_then(|choice| decide(&state, &mut key, choice, self.written.contains(path)));
        self.list.push(PlannedKey {
            path: path.to_owned(),
            state,
            key,
            refused,
        });
        self.by_path.insert(path.to_owned(), self.list.len() - 1);
        self.list.len() - 1
    }

    fn fingerprint(&mut self, fingerprint: &str) -> Option<usize> {
        if let Some(&key) = self.by_fingerprint.get(fingerprint) {
            return Some(key);
        }
        let info = self.vault.iter().find(|info| info.fingerprint == fingerprint)?;
        self.list.push(PlannedKey {
            path: PathBuf::new(),
            state: KeyState::InVault {
                id: info.id,
                fingerprint: info.fingerprint.clone(),
            },
            key: None,
            refused: None,
        });
        self.by_fingerprint.insert(fingerprint.to_owned(), self.list.len() - 1);
        Some(self.list.len() - 1)
    }
}

fn decide(state: &KeyState, key: &mut Option<PrivateKey>, choice: &KeyChoice, written: bool) -> Option<KeyProblem> {
    if !choice.confirms(state) {
        return None;
    }
    if !choice.import {
        return Some(KeyProblem::Skipped);
    }
    let encrypted = key.as_ref().filter(|key| written && key.is_encrypted())?;
    let Some(passphrase) = &choice.passphrase else {
        return Some(KeyProblem::NeedsPassphrase);
    };
    match encrypted.decrypt(passphrase.as_bytes()) {
        Ok(decrypted) => {
            *key = Some(decrypted);
            None
        }
        Err(_) => Some(KeyProblem::BadPassphrase),
    }
}

impl<'a> Lookup<'a> {
    fn batch_route(&self, index: usize, item: &'a PlannedItem) -> Route<'a> {
        let record = &self.records[index];
        Route {
            jump: record
                .jump
                .iter()
                .map(|&hop| {
                    let host = self.items[hop].as_ref().map_or(self.records[hop].host.as_str(), |item| item.host.as_str());
                    Some((host, self.records[hop].port, self.records[hop].user.as_str()))
                })
                .collect(),
            proxy: item.proxy.as_ref(),
            auth: item
                .auth
                .iter()
                .map(|auth| match auth {
                    AuthPreview::Password => Method::Password,
                    AuthPreview::Agent => Method::Agent,
                    AuthPreview::AgentPath(path) => Method::AgentPath(path),
                    AuthPreview::KeyboardInteractive => Method::KeyboardInteractive,
                    AuthPreview::Key { key, .. } => Method::Key(match &self.keys[*key].state {
                        KeyState::InVault { fingerprint, .. } | KeyState::Importable { fingerprint, .. } => Some(fingerprint),
                        KeyState::Unusable(_) => None,
                    }),
                })
                .collect(),
            known_hosts: record.known_hosts.as_deref(),
        }
    }

    fn final_route(&self, index: usize, item: &'a PlannedItem) -> Route<'a> {
        Route {
            jump: item
                .jump
                .iter()
                .map(|&(_, target)| match target {
                    HopTarget::Batch(hop) => self.items[hop]
                        .as_ref()
                        .map(|hop_item| (hop_item.host.as_str(), self.records[hop].port, self.records[hop].user.as_str())),
                    HopTarget::Existing(id) => self.by_id.get(&id).map(|hop| (hop.host.as_str(), hop.port, hop.user.as_str())),
                })
                .collect(),
            ..self.batch_route(index, item)
        }
    }

    fn overwrite_route(&self, index: usize, item: &'a PlannedItem, overwritten: &'a ConnectionProfile) -> Route<'a> {
        let mut route = self.batch_route(index, item);
        route.known_hosts = route.known_hosts.or(overwritten.known_hosts.as_deref());
        route
    }

    fn existing_route(&self, profile: &'a ConnectionProfile) -> Route<'a> {
        Route {
            jump: profile
                .jump
                .iter()
                .map(|id| self.by_id.get(id).map(|hop| (hop.host.as_str(), hop.port, hop.user.as_str())))
                .collect(),
            proxy: profile.proxy.as_ref(),
            auth: profile
                .auth
                .iter()
                .map(|auth| match auth {
                    AuthRef::Password => Method::Password,
                    AuthRef::Agent => Method::Agent,
                    AuthRef::AgentPath(path) => Method::AgentPath(path),
                    AuthRef::KeyboardInteractive => Method::KeyboardInteractive,
                    AuthRef::Key(id) => Method::Key(self.vault_keys.iter().find(|key| key.id == *id).map(|key| key.fingerprint.as_str())),
                })
                .collect(),
            known_hosts: profile.known_hosts.as_deref(),
        }
    }
}
