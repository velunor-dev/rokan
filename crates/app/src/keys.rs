//! shortcut: the vault does not store standalone key origins, so show only origins observed in this session.
//! Persist provenance with a versioned vault migration if it must survive relaunch.
//! SSH keys, known hosts and deployment records. Publish only the latest reload. The timeline
//! is reconstructed from current records, so it cannot show earlier transitions. Count a
//! verified deployment only for the current fingerprint and until revocation is requested.
//!
//! Keep private key text and passphrases zeroizing. Use a drop guard for the busy claim so
//! cancellation cannot strand it. Bind deploys to the displayed target and action, subject
//! to core's recheck. Reread the record for revocation and pass it as the expected value.
//! Anything short of confirmed revocation must stop revoke-then-delete. Check references
//! and the `deployments` gate before deleting. Notify `Background` when removing trust.

use crate::app::{AppError, Core, ModelId, RecoveryKey, RootChangeOutcome, app_error, failed};
use crate::backend::{BResult, BackendError};
use crate::background::Background;
use crate::deployments::{DeploymentAction, DeploymentOutcome, DeploymentStatus, deployment_view_in, gate, request};
use crate::editor::Editor;
use crate::errors::error_text;
use crate::format;
use crate::hosts::{Hosts, natural};
use crate::i18n::{self, Arg, Text};
use jiff::Timestamp;
use jiff::tz::TimeZone;
use rokan_core::connections::{AuthRef, ConnectionError, ConnectionProfile, Deployment, KeptReason, RevokeStatus, VerifyStatus};
use rokan_core::keys::{KeyError, KeyInfo};
use rokan_core::ssh::{DeployRequest, DeployTarget, Endpoint, ManagerError};
use rokan_core::trust_store::TrustedHostKey;
use rokan_core::zone;
use ssh_key::{HashAlg, PublicKey};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};
use uuid::Uuid;
use zeroize::Zeroizing;

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct KeysSnapshot {
    pub keys: Vec<KeyRow>,
    pub selected: Option<KeyDetail>,
    pub targets: Vec<DeployTargetView>,
    pub busy: bool,
    pub refresh_error: Option<String>,
    pub records: Vec<KeyRecord>,
    pub known_hosts: Vec<KnownHostRow>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct KeyRow {
    pub id: String,
    pub name: String,
    pub algorithm: String,
    pub fingerprint: String,
    pub created: String,
    pub kind: String,
    pub source: String,
    pub used_by: Vec<String>,
    pub deployed: u32,
    pub state: String,
    pub state_tip: Option<String>,
    pub state_tone: KeyTone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum KeyTone {
    Normal,
    Muted,
    Warning,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeyState {
    Weak,
    Deployed,
    Pending,
    Unused,
    InUse,
}

impl KeyState {
    fn shown(self, lang: &str) -> (String, Option<String>, KeyTone) {
        let (text, tip, tone) = match self {
            Self::Weak => ("ui-key-state-weak", "ui-tip-key-weak", KeyTone::Warning),
            Self::Deployed => ("ui-key-state-deployed", "ui-tip-key-deployed", KeyTone::Normal),
            Self::Pending => ("ui-key-state-pending", "ui-tip-key-pending", KeyTone::Normal),
            Self::Unused => ("ui-key-unused", "ui-tip-key-unused", KeyTone::Muted),
            Self::InUse => return ("—".into(), None, KeyTone::Muted),
        };
        (Text::new(text).render(lang), Some(Text::new(tip).render(lang)), tone)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct KeyRecord {
    pub failed: bool,
    pub key: String,
    pub name: String,
    pub time: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct KnownHostRow {
    pub host: String,
    pub port: u16,
    pub authority: String,
    pub algorithm: String,
    pub fingerprint: String,
    pub added: String,
    pub used_by: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct KeyDetail {
    pub id: String,
    pub name: String,
    pub public_key: String,
    pub used_by: Vec<String>,
    pub deployments: Vec<DeploymentView>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct DeploymentView {
    pub id: String,
    pub connection: String,
    pub name: String,
    pub target: String,
    pub status: DeploymentStatus,
    pub updated: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct DeployTargetView {
    pub connection: String,
    pub name: String,
    pub target: String,
}

#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct Keys {
    inner: Arc<Inner>,
}

struct Inner {
    core: Arc<Core>,
    hosts: Arc<Hosts>,
    editor: Arc<Editor>,
    background: Arc<Background>,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    generation: u64,
    data: Data,
    selected: Option<Uuid>,
    generated: Option<Uuid>,
    busy: bool,
    refresh_error: Option<Text>,
    origins: HashMap<Uuid, &'static str>,
}

#[derive(Default)]
struct Data {
    keys: Vec<KeyInfo>,
    connections: Vec<ConnectionProfile>,
    deployments: HashMap<Uuid, Vec<Deployment>>,
    host_keys: Vec<TrustedHostKey>,
}

pub(crate) struct Claim(Arc<Inner>);

impl Drop for Claim {
    fn drop(&mut self) {
        self.0.edit(|state| state.busy = false);
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Keys {
    pub fn state(&self) -> KeysSnapshot {
        let lang = i18n::current();
        let (now, tz) = (Timestamp::now().as_second(), zone::system());
        let writes = self.inner.core.backend.deployment_writes();
        self.inner.lock().snapshot(now, &tz, &writes, &lang)
    }

    pub async fn reload(&self) -> Result<(), AppError> {
        let inner = self.inner.clone();
        self.inner.core.exec(async move { inner.reload(None).await.map_err(|e| failed(&e)) }).await
    }

    pub fn select(&self, id: String) {
        self.inner
            .edit(|state| state.selected = Uuid::parse_str(&id).ok().filter(|id| state.data.key(*id).is_some()));
    }

    pub async fn generate(&self, name: String) -> Result<String, AppError> {
        let name = key_name(name, "keys-default-name")?;
        let inner = self.inner.clone();
        self.inner
            .core
            .exec(async move {
                let key = inner.core.backend.generate_key(name).await;
                let _ = inner.reload(key.as_ref().ok().map(|key| key.id)).await;
                key.map(|key| key.id.to_string()).map_err(|e| failed(&e))
            })
            .await
    }

    pub async fn import(&self, name: String, text: String, passphrase: Option<String>) -> Result<(), AppError> {
        let (text, passphrase) = (Zeroizing::new(text), passphrase.map(Zeroizing::new));
        let inner = self.inner.clone();
        self.inner
            .core
            .exec(async move {
                let key = inner.core.backend.import_key(name, text, passphrase).await;
                if let Ok(key) = &key {
                    inner.lock().origins.insert(key.id, "keys-source-imported");
                }
                inner.settle(key.map(drop)).await
            })
            .await
    }

    pub async fn rename(&self, id: String, name: String) -> Result<(), AppError> {
        let id = key_id(&id)?;
        let inner = self.inner.clone();
        self.inner
            .core
            .exec(async move {
                let key = inner.core.backend.rename_key(id, name).await;
                inner.settle(key.map(drop)).await
            })
            .await
    }

    pub async fn remove_known_host(&self, host: String, port: u16, fingerprint: String) -> Result<(), AppError> {
        let inner = self.inner.clone();
        self.inner
            .core
            .exec(async move {
                let found = inner
                    .lock()
                    .data
                    .host_keys
                    .iter()
                    .find(|known| {
                        (known.endpoint.host.as_str(), known.endpoint.port) == (host.as_str(), port)
                            && known.key.fingerprint(HashAlg::Sha256).to_string() == fingerprint
                    })
                    .cloned();
                let found = found.ok_or_else(|| app_error(&Text::new("editor-host-key-not-found")))?;
                let removed = inner.core.backend.remove_host_key(found.endpoint, found.key).await;
                inner.background.trust_changed().await;
                inner.editor.refresh_open().await;
                inner.settle(removed).await
            })
            .await
    }

    pub async fn delete(&self, id: String, keep: Vec<String>) -> Result<(), AppError> {
        let id = key_id(&id)?;
        let inner = self.inner.clone();
        self.inner.core.exec(async move { inner.delete(id, keep).await }).await
    }

    pub async fn revoke(&self, connection: String, deployment: String, manual: bool) -> Result<(), AppError> {
        let connection = connection_id(&connection)?;
        let deployment = Uuid::parse_str(&deployment).map_err(|_| app_error(&Text::new("editor-deployment-no-action")))?;
        let (claim, ()) = self.inner.claim(|_| Ok(()))?;
        let inner = self.inner.clone();
        self.inner
            .core
            .exec(async move {
                let revoked = revoke(&inner.core, connection, deployment, manual).await;
                inner.settle_deploy(connection).await;
                drop(claim);
                revoked
            })
            .await
    }

    pub async fn deployment_action(&self, deployment: String, action: DeploymentAction) -> Result<(), AppError> {
        let (claim, picked) = self.inner.claim(|data| {
            data.pick(&deployment, action)
                .ok_or_else(|| app_error(&Text::new("editor-deployment-no-action")))
        })?;
        let inner = self.inner.clone();
        self.inner.core.exec(async move { inner.deploy(picked, claim).await }).await
    }

    pub async fn deploy(&self, key: String, connection: String, target: String) -> Result<(), AppError> {
        let (claim, picked) = self.inner.claim(|data| {
            let (connection, key) = (connection_id(&connection)?, key_id(&key)?);
            let profile = data
                .connection(connection)
                .ok_or_else(|| failed(&BackendError::Connection(ConnectionError::NotFound)))?;
            let expected = DeployTarget {
                endpoint: Endpoint {
                    host: profile.host.clone(),
                    port: profile.port,
                },
                user: profile.user.clone(),
            };
            let request = (shown_target(&expected) == target).then_some(DeployRequest::New { expected });
            Ok((connection, key, request))
        })?;
        let inner = self.inner.clone();
        self.inner.core.exec(async move { inner.deploy(picked, claim).await }).await
    }

    pub async fn change_root_start(&self, password: Option<String>) -> Result<RecoveryKey, AppError> {
        let core = self.inner.core.clone();
        let password = password.map(Zeroizing::new);
        let (claim, access) = self.inner.claim(|_| core.root_access())?;
        self.inner
            .core
            .exec(async move {
                let _claim = claim;
                core.start_root(access, password).await
            })
            .await
    }

    pub async fn change_root_confirm(&self) -> Result<RootChangeOutcome, AppError> {
        let core = self.inner.core.clone();
        let (claim, access) = self.inner.claim(|_| core.root_access())?;
        self.inner
            .core
            .exec(async move {
                let _claim = claim;
                core.confirm_root(access).await
            })
            .await
    }

    pub fn change_root_cancel(&self) {
        self.inner.core.cancel_root();
    }
}

impl Keys {
    pub(crate) async fn refresh(&self) {
        let _ = self.inner.reload(None).await;
    }

    pub(crate) fn new(core: Arc<Core>, hosts: Arc<Hosts>, editor: Arc<Editor>, background: Arc<Background>) -> Keys {
        Keys {
            inner: Arc::new(Inner {
                core,
                hosts,
                editor,
                background,
                state: Mutex::new(State::default()),
            }),
        }
    }
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    fn edit(&self, edit: impl FnOnce(&mut State)) {
        edit(&mut self.lock());
        self.core.notify(ModelId::Keys);
    }

    async fn settle<T>(&self, result: BResult<T>) -> Result<T, AppError> {
        let _ = self.reload(None).await;
        result.map_err(|e| failed(&e))
    }

    async fn reload(&self, generated: Option<Uuid>) -> BResult<()> {
        let generation = {
            let mut state = self.lock();
            if let Some(id) = generated {
                state.origins.insert(id, "keys-source-generated");
                state.generated = Some(id);
            }
            state.generation += 1;
            state.generation
        };
        let loaded = self.load().await;
        let result = {
            let mut state = self.lock();
            if state.generation != generation {
                return Ok(());
            }
            state.refresh_error = loaded.as_ref().err().map(error_text);
            loaded.map(|data| {
                state.selected = state.generated.take().or(state.selected).filter(|id| data.key(*id).is_some());
                state.data = data;
            })
        };
        self.core.notify(ModelId::Keys);
        result
    }

    async fn load(&self) -> BResult<Data> {
        let backend = &*self.core.backend;
        let keys = backend.keys().await?;
        let connections = backend.connections().await?;
        let mut deployments = HashMap::new();
        for key in &keys {
            deployments.insert(key.id, backend.deployments_for_key(key.id).await?);
        }
        let host_keys = backend.all_host_keys().await?;
        Ok(Data {
            keys,
            connections,
            deployments,
            host_keys,
        })
    }

    async fn delete(&self, id: Uuid, keep: Vec<String>) -> Result<(), AppError> {
        let backend = &*self.core.backend;
        let connections = backend.connections().await.unwrap_or_default();
        let users: Vec<Uuid> = connections
            .iter()
            .filter(|profile| profile.auth.contains(&AuthRef::Key(id)))
            .map(|profile| profile.id)
            .collect();
        let deleted = match users.is_empty() {
            false => Err(BackendError::Key(KeyError::InUse { by: users })),
            true => match backend.deployments_for_key(id).await {
                Ok(records) => match gate(&self.core, records, &keep).await {
                    Ok(()) => backend.delete_key(id).await,
                    Err(asked) => {
                        let _ = self.reload(None).await;
                        return Err(asked);
                    }
                },
                Err(e) => Err(e),
            },
        };
        let _ = self.reload(None).await;
        let Err(BackendError::Key(KeyError::InUse { by })) = deleted else {
            return deleted.map_err(|e| failed(&e));
        };
        let fresh = backend.connections().await.unwrap_or_default();
        let names = {
            let state = self.lock();
            by.iter()
                .map(|id| {
                    fresh
                        .iter()
                        .find(|profile| profile.id == *id)
                        .or_else(|| state.data.connection(*id))
                        .map_or_else(|| id.to_string(), |profile| profile.name.clone())
                })
                .collect::<Vec<_>>()
        };
        Err(app_error(
            &Text::new("keys-delete-in-use").arg("by", Arg::Str(i18n::list(&names, &i18n::current()))),
        ))
    }

    fn claim<T>(self: &Arc<Self>, pick: impl FnOnce(&Data) -> Result<T, AppError>) -> Result<(Claim, T), AppError> {
        let picked = {
            let mut state = self.lock();
            if state.busy {
                return Err(app_error(&Text::new("keys-deploy-busy")));
            }
            let picked = pick(&state.data)?;
            state.busy = true;
            picked
        };
        self.core.notify(ModelId::Keys);
        Ok((Claim(self.clone()), picked))
    }

    async fn deploy(&self, (connection, key, request): Picked, claim: Claim) -> Result<(), AppError> {
        let deployed = deploy_key(&self.core, connection, key, request).await;
        self.settle_deploy(connection).await;
        drop(claim);
        deployed
    }

    async fn settle_deploy(&self, connection: Uuid) {
        let _ = self.reload(None).await;
        self.editor.refresh_connection(connection).await;
        self.hosts.refresh().await;
    }
}

impl State {
    fn snapshot(&self, now: i64, tz: &TimeZone, writes: &[Uuid], lang: &str) -> KeysSnapshot {
        let data = &self.data;
        KeysSnapshot {
            keys: data
                .keys
                .iter()
                .map(|key| {
                    let (state, state_tip, state_tone) = data.state(key).shown(lang);
                    KeyRow {
                        id: key.id.to_string(),
                        name: key.name.clone(),
                        algorithm: key.algorithm.clone(),
                        fingerprint: key.fingerprint.clone(),
                        created: format::calendar_date(key.created_at, now, tz),
                        source: Text::new(self.origins.get(&key.id).copied().unwrap_or("keys-source-unknown")).render(lang),
                        kind: kind(key, lang),
                        used_by: data.user_names(key.id),
                        deployed: data.deployed(key),
                        state,
                        state_tip,
                        state_tone,
                    }
                })
                .collect(),
            selected: self.selected.and_then(|id| data.key(id)).map(|key| KeyDetail {
                id: key.id.to_string(),
                name: key.name.clone(),
                public_key: key.public_openssh.clone(),
                used_by: data.user_names(key.id),
                deployments: data
                    .deployments(key.id)
                    .iter()
                    .map(|d| DeploymentView {
                        id: d.id.to_string(),
                        connection: d.connection.to_string(),
                        name: data
                            .connection(d.connection)
                            .map_or_else(|| d.connection.to_string(), |profile| profile.name.clone()),
                        target: shown_target(&DeployTarget {
                            endpoint: d.target.clone(),
                            user: d.user.clone(),
                        }),
                        status: deployment_view_in(d, data.current_target(d), &data.keys, writes, lang),
                        updated: format::relative_time_in(d.updated_at, now, tz, lang),
                    })
                    .collect(),
            }),
            targets: data.targets(),
            busy: self.busy,
            refresh_error: self.refresh_error.as_ref().map(|text| text.render(lang)),
            records: data.records(now, tz, writes, lang),
            known_hosts: data.known_hosts(now, tz),
        }
    }
}

impl Data {
    fn key(&self, id: Uuid) -> Option<&KeyInfo> {
        self.keys.iter().find(|key| key.id == id)
    }

    fn connection(&self, id: Uuid) -> Option<&ConnectionProfile> {
        self.connections.iter().find(|profile| profile.id == id)
    }

    fn users(&self, key: Uuid) -> impl Iterator<Item = &ConnectionProfile> {
        self.connections.iter().filter(move |profile| profile.auth.contains(&AuthRef::Key(key)))
    }

    fn user_names(&self, key: Uuid) -> Vec<String> {
        sorted(self.users(key).map(|profile| profile.name.clone()).collect())
    }

    fn deployed(&self, key: &KeyInfo) -> u32 {
        self.deployments(key.id)
            .iter()
            .filter(|d| {
                d.revoke.is_none() && matches!(d.verify, VerifyStatus::Verified | VerifyStatus::VerifiedSecondFactor) && d.fingerprint == key.fingerprint
            })
            .count() as u32
    }

    fn state(&self, key: &KeyInfo) -> KeyState {
        let records = self.deployments(key.id);
        let used = self.users(key.id).next().is_some();
        if weak(key) {
            KeyState::Weak
        } else if self.deployed(key) > 0 {
            KeyState::Deployed
        } else if used && !records.is_empty() {
            KeyState::Pending
        } else if used {
            KeyState::InUse
        } else {
            KeyState::Unused
        }
    }

    fn records(&self, now: i64, tz: &TimeZone, writes: &[Uuid], lang: &str) -> Vec<KeyRecord> {
        let mut records: Vec<(i64, &KeyInfo, String, bool)> = Vec::new();
        for key in &self.keys {
            records.push((key.created_at, key, Text::new("keys-record-added").render(lang), false));
            for d in self.deployments(key.id) {
                let status = deployment_view_in(d, self.current_target(d), &self.keys, writes, lang);
                let name = self
                    .connection(d.connection)
                    .map_or_else(|| d.connection.to_string(), |profile| profile.name.clone());
                let standing = status.revoke.unwrap_or_else(|| format!("{} · {}", status.write, status.verify));
                let text = format!("{name} · {standing}");
                records.push((d.updated_at, key, text, status.outcome == DeploymentOutcome::Failed));
            }
        }
        records.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| natural(&a.1.name.to_lowercase(), &b.1.name.to_lowercase())));
        records
            .into_iter()
            .map(|(at, key, text, failed)| KeyRecord {
                failed,
                key: key.id.to_string(),
                name: key.name.clone(),
                time: format::short_date_time_in(at, now, tz, lang),
                text,
            })
            .collect()
    }

    fn known_hosts(&self, now: i64, tz: &TimeZone) -> Vec<KnownHostRow> {
        let mut rows: Vec<KnownHostRow> = self
            .host_keys
            .iter()
            .map(|known| KnownHostRow {
                host: known.endpoint.host.clone(),
                port: known.endpoint.port,
                authority: known.endpoint.authority(),
                algorithm: known.key.algorithm().as_str().to_owned(),
                fingerprint: known.key.fingerprint(HashAlg::Sha256).to_string(),
                added: format::calendar_date(known.added_at, now, tz),
                used_by: sorted(
                    self.connections
                        .iter()
                        .filter(|profile| {
                            profile.port == known.endpoint.port && Endpoint::parse_host(&profile.host).is_ok_and(|host| host == known.endpoint.host)
                        })
                        .map(|profile| profile.name.clone())
                        .collect(),
                ),
            })
            .collect();
        rows.sort_by(|a, b| natural(&a.host, &b.host).then(a.port.cmp(&b.port)));
        rows
    }

    fn deployments(&self, key: Uuid) -> &[Deployment] {
        self.deployments.get(&key).map_or(&[], Vec::as_slice)
    }

    fn current_target(&self, d: &Deployment) -> bool {
        self.connection(d.connection)
            .is_some_and(|profile| d.target.host == profile.host && d.target.port == profile.port && d.user == profile.user)
    }

    fn pick(&self, deployment: &str, shown: DeploymentAction) -> Option<Picked> {
        let id = Uuid::parse_str(deployment).ok()?;
        let d = self.deployments.values().flatten().find(|d| d.id == id)?;
        Some((d.connection, d.key, request(d, self.current_target(d), shown)))
    }

    fn targets(&self) -> Vec<DeployTargetView> {
        let mut targets: Vec<DeployTargetView> = self
            .connections
            .iter()
            .filter(|profile| profile.incomplete.is_empty())
            .map(|profile| DeployTargetView {
                connection: profile.id.to_string(),
                name: profile.name.clone(),
                target: shown_target(&DeployTarget {
                    endpoint: Endpoint {
                        host: profile.host.clone(),
                        port: profile.port,
                    },
                    user: profile.user.clone(),
                }),
            })
            .collect();
        targets.sort_by(|a, b| natural(&a.name.to_lowercase(), &b.name.to_lowercase()));
        targets
    }
}

type Picked = (Uuid, Uuid, Option<DeployRequest>);

pub(crate) const NAME_LIMIT: usize = 64;

pub(crate) async fn deploy_key(core: &Core, connection: Uuid, key: Uuid, request: Option<DeployRequest>) -> Result<(), AppError> {
    let request = request.ok_or_else(|| failed(&BackendError::Manager(ManagerError::DeploymentChanged)))?;
    core.backend.deploy(connection, key, request).await.map(drop).map_err(|e| failed(&e))
}

async fn revoke(core: &Core, connection: Uuid, deployment: Uuid, manual: bool) -> Result<(), AppError> {
    let backend = &*core.backend;
    let changed = || failed(&BackendError::Manager(ManagerError::DeploymentChanged));
    let records = backend.deployments_for_connection(connection).await.map_err(|e| failed(&e))?;
    let expected = records.into_iter().find(|d| d.id == deployment).ok_or_else(changed)?;
    let lang = i18n::current();
    match backend.revoke(connection, deployment, expected, manual).await {
        Ok(Deployment {
            revoke: Some(RevokeStatus::Revoked { .. }),
            ..
        }) => Ok(()),
        Ok(Deployment {
            revoke: Some(RevokeStatus::Kept(reason)),
            ..
        }) => {
            let reason = Text::new(match reason {
                KeptReason::Ambiguous => "deployment-revoke-ambiguous",
                KeptReason::Changed => "deployment-revoke-changed",
                KeptReason::Denied => "deployment-revoke-denied",
                KeptReason::Failed => "deployment-revoke-failed",
            });
            Err(app_error(&Text::new("error-key-revoke-kept").arg("reason", Arg::Str(reason.render(&lang)))))
        }
        Ok(_) => Err(changed()),
        Err(BackendError::Manager(ManagerError::AlternativeNeedsConfirmation)) => Err(AppError::AlternativeConfirm {
            message: Text::new("error-key-revoke-confirm").render(&lang),
        }),
        Err(BackendError::Manager(ManagerError::InUseElsewhere(by))) => {
            let fresh = backend.connections().await.unwrap_or_default();
            let names: Vec<String> = by
                .iter()
                .map(|id| {
                    fresh
                        .iter()
                        .find(|profile| profile.id == *id)
                        .map_or_else(|| id.to_string(), |profile| profile.name.clone())
                })
                .collect();
            Err(app_error(
                &Text::new("deployment-revoke-in-use").arg("by", Arg::Str(i18n::list(&names, &i18n::current()))),
            ))
        }
        Err(e) => Err(failed(&e)),
    }
}

pub(crate) fn key_name(name: String, default: &'static str) -> Result<String, AppError> {
    let name = if name.trim().is_empty() {
        let date = format::iso_date(Timestamp::now().as_second(), &zone::system());
        Text::new(default).arg("date", Arg::Str(date)).render(&i18n::current())
    } else {
        name
    };
    if !(1..=NAME_LIMIT).contains(&name.chars().count()) || name.contains(char::is_control) {
        return Err(failed(&BackendError::Key(KeyError::InvalidName)));
    }
    Ok(name)
}

fn sorted(mut names: Vec<String>) -> Vec<String> {
    names.sort_by(|a, b| natural(&a.to_lowercase(), &b.to_lowercase()));
    names
}

fn rsa_bits(key: &KeyInfo) -> Option<u32> {
    PublicKey::from_openssh(&key.public_openssh).ok()?.key_data().rsa().map(|rsa| rsa.key_size())
}

fn weak(key: &KeyInfo) -> bool {
    key.algorithm == "ssh-dss" || rsa_bits(key).is_some_and(|bits| bits < 3072)
}

fn kind(key: &KeyInfo, lang: &str) -> String {
    let name = key.algorithm.strip_prefix("ssh-").unwrap_or(&key.algorithm);
    let name = match name {
        "ed25519" => "Ed25519".to_owned(),
        "rsa" => rsa_bits(key).map_or_else(|| "RSA".to_owned(), |bits| format!("RSA {bits}")),
        _ => name.to_owned(),
    };
    if name == "Ed25519" {
        format!("{name} · {}", Text::new("keys-encrypted").render(lang))
    } else {
        name
    }
}

fn shown_target(target: &DeployTarget) -> String {
    format!("{}@{}", target.user, target.endpoint.authority())
}

fn key_id(id: &str) -> Result<Uuid, AppError> {
    Uuid::parse_str(id).map_err(|_| failed(&BackendError::Key(KeyError::NotFound)))
}

fn connection_id(id: &str) -> Result<Uuid, AppError> {
    Uuid::parse_str(id).map_err(|_| failed(&BackendError::Connection(ConnectionError::NotFound)))
}

#[cfg(test)]
mod tests;
