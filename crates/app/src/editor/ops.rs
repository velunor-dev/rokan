//! Opening, duplicating, saving, deleting and refreshing a connection in the editor, testing the
//! form, the picker options, and the host key and deployment actions.
//!
//! A test's prompts are asked under `Uuid::from_u64_pair(TRIAL_PROMPT, token)`: version 0, so never
//! a connection ID core generates (random, version 4) nor one of the mock's.

use super::form::{Form, Name, draft_of, field_of, form_of, rebase};
use super::secrets::{Target, copy, drop_change, present};
use super::{Choice, EditorField, EditorOptions, Inner, Outcome, State};
use crate::ai::{MoveApproval, approved};
use crate::app::{AppError, ModelId, app_error, failed};
use crate::backend::{BResult, Backend, BackendError};
use crate::deployments::{DeploymentAction, request};
use crate::errors::error_text;
use crate::hosts::{group_paths, natural};
use crate::i18n::{self, Arg, Text};
use crate::keys::deploy_key;
use rokan_core::connections::{ConnectionDraft, ConnectionError, ConnectionProfile, Deployment, ENCODINGS, SecretChange};
use rokan_core::groups::Group;
use rokan_core::keys::KeyInfo;
use rokan_core::ssh::{Endpoint, TrialReport};
use ssh_key::{HashAlg, PublicKey};
use std::collections::HashMap;
use std::mem;
use std::sync::Arc;
use tokio::sync::Mutex as AsyncMutex;
use uuid::Uuid;

const KEEPALIVES: [u16; 5] = [0, 15, 30, 60, 120];
const TRIAL_PROMPT: u64 = 0x7e57_c0de_0000_0000;

#[derive(Clone, Default)]
pub(super) struct Options {
    pub(super) choices: EditorOptions,
    pub(super) key_names: HashMap<Uuid, String>,
    pub(super) keys: Vec<KeyInfo>,
}

struct Own {
    profile: ConnectionProfile,
    has_password: bool,
    has_proxy_password: bool,
    deployments: Vec<Deployment>,
    host_keys: Vec<PublicKey>,
}

#[derive(Clone, Copy)]
pub(super) enum Opening {
    New(Option<Uuid>),
    Edit(Uuid),
    Copy(Uuid),
}

enum Opened {
    New(Option<Uuid>, Options),
    Edit(Own, Options),
    Copy(ConnectionProfile, Options),
}

struct Save {
    retargeted: bool,
    id: Option<Uuid>,
    version: Option<u64>,
    draft: ConnectionDraft,
    joins: Option<Uuid>,
    form: Form,
    password: SecretChange,
    proxy_password: SecretChange,
    edits: (u64, u64),
    stored_after: (bool, bool),
}

impl Inner {
    pub(super) async fn start(&self, opening: Opening) -> Result<(), AppError> {
        let generation = self.edit(|state| {
            state.close();
            state.generation
        });
        let backend = &*self.core.backend;
        let opened = async {
            Ok(match opening {
                Opening::New(group) => Opened::New(group, load_options(backend, None).await?),
                Opening::Edit(id) => Opened::Edit(load_own(backend, id).await?, load_options(backend, Some(id)).await?),
                Opening::Copy(id) => Opened::Copy(load_profile(backend, id).await?, load_options(backend, None).await?),
            })
        }
        .await;
        let lang = i18n::current();
        self.edit(|state| {
            if state.generation != generation {
                return Ok(());
            }
            let options = match opened {
                Ok(Opened::New(group, options)) => {
                    state.base.group = group;
                    state.base_form = form_of(&state.base);
                    state.form = state.base_form.clone();
                    options
                }
                Ok(Opened::Edit(own, options)) => {
                    state.apply(own, false, &lang);
                    options
                }
                Ok(Opened::Copy(source, options)) => {
                    state.copy_of(source);
                    options
                }
                Err(e) => return Err(failed(&e)),
            };
            state.options = options;
            state.open = true;
            Ok(())
        })
    }

    pub(super) async fn save(&self, approval: Option<&MoveApproval>) -> Result<String, AppError> {
        let (generation, turn) = self.edit(State::claim_save)?;
        let held = turn.lock().await;
        let lang = i18n::current();
        let mut save = self.edit(|state| state.begin_save(generation, &lang))?;
        let backend = &*self.core.backend;
        let password = mem::replace(&mut save.password, SecretChange::Keep);
        let proxy_password = mem::replace(&mut save.proxy_password, SecretChange::Keep);
        let commit = if save.retargeted { Some(self.core.root_commit().await) } else { None };
        let result = async {
            approved(backend, save.joins, approval).await?;
            backend
                .save_connection(save.id, save.draft.clone(), save.version, password, proxy_password)
                .await
        }
        .await;
        if save.retargeted
            && let Ok(profile) = &result
            && self.core.remove_host_info(profile.id)
        {
            self.core.notify(ModelId::Monitor);
        }
        drop(commit);
        let outcome = match result {
            Ok(profile) => {
                let (id, version) = (profile.id, profile.edit_version);
                let own = load_own(backend, id).await;
                let options = load_options(backend, Some(id)).await.ok();
                self.edit(|state| {
                    if state.generation != generation {
                        return;
                    }
                    let (has_password, has_proxy_password) = save.stored_after;
                    let (own, failure) = match own {
                        Ok(own) => (own, None),
                        Err(e) => {
                            let own = Own {
                                profile,
                                has_password,
                                has_proxy_password,
                                deployments: state.deployments.clone(),
                                host_keys: state.host_keys.clone(),
                            };
                            (own, Some(e))
                        }
                    };
                    state.finish_save(own, &save, version, &lang);
                    if let Some(e) = failure {
                        state.refresh_failed(&e);
                    }
                    if let Some(options) = options {
                        state.options = options;
                    }
                });
                Ok(id)
            }
            Err(e) => {
                let fresh = match (&e, save.id) {
                    (BackendError::Connection(ConnectionError::Changed), Some(id)) => load_own(backend, id).await.ok(),
                    _ => None,
                };
                self.edit(|state| {
                    if state.generation != generation {
                        return;
                    }
                    state.saving = false;
                    let field = field_of(&e);
                    if field != EditorField::Form || matches!(e, BackendError::Connection(ConnectionError::Changed | ConnectionError::Invalid(_))) {
                        state.errors = vec![(field, error_text(&e))];
                    }
                    if let Some(own) = fresh {
                        state.apply(own, true, &lang);
                    }
                });
                Err(failed(&e))
            }
        };
        drop(held);
        let id = outcome?;
        self.hosts.refresh().await;
        Ok(id.to_string())
    }

    pub(super) async fn delete(&self, target: super::EditorDelete, keep: Vec<String>) -> Result<(), AppError> {
        if self.lock().delete_target() != Some(target) {
            return Err(failed(&BackendError::Unavailable));
        }
        self.hosts.remove(vec![target.id.to_string()], keep).await?;
        self.edit(|state| {
            if state.delete_target() == Some(target) {
                state.close();
            }
        });
        Ok(())
    }

    pub(super) async fn remove_host_key(&self, fingerprint: String) -> Result<(), AppError> {
        let (generation, id, endpoint, key) = {
            let state = self.lock();
            let key = state.host_keys.iter().find(|key| fingerprint_of(key) == fingerprint).cloned();
            let (Some(id), Some(key)) = (state.id.filter(|_| state.open), key) else {
                return Err(app_error(&Text::new("editor-host-key-not-found")));
            };
            (state.generation, id, endpoint(&state.base), key)
        };
        self.core.backend.remove_host_key(endpoint, key).await.map_err(|e| failed(&e))?;
        self.background.trust_changed().await;
        self.reload(generation, id).await;
        Ok(())
    }

    pub(super) async fn deployment_action(&self, deployment: String, shown: DeploymentAction) -> Result<(), AppError> {
        let (generation, id, key, request) = {
            let state = self.lock();
            let found = Uuid::parse_str(&deployment)
                .ok()
                .and_then(|wanted| state.deployments.iter().find(|d| d.id == wanted));
            let (Some(id), Some(d)) = (state.id.filter(|_| state.open), found) else {
                return Err(app_error(&Text::new("editor-deployment-no-action")));
            };
            (state.generation, id, d.key, request(d, state.offers(d), shown))
        };
        let result = deploy_key(&self.core, id, key, request).await;
        self.reload(generation, id).await;
        self.hosts.refresh().await;
        result
    }

    pub(super) fn test(self: &Arc<Self>) -> Vec<EditorField> {
        let lang = i18n::current();
        let fields = {
            let mut state = self.lock();
            if !state.open || state.saving || matches!(state.trial.outcome, Outcome::Running(_)) {
                return Vec::new();
            }
            let (draft, errors) = state.draft(&lang);
            if errors.is_empty() {
                if let Some(error) = state.trial.error.take() {
                    state.errors.retain(|e| *e != error);
                }
                state.trial.token += 1;
                let saved = state.id.zip(state.version);
                let (password, proxy_password) = (copy(&state.password), copy(&state.proxy_password));
                let work = self.clone().run_test(state.trial.token, saved, draft, password, proxy_password);
                state.trial.outcome = Outcome::Running(self.core.spawn(work).abort_handle());
            } else {
                state.errors = errors;
            }
            state.errors.iter().map(|(field, _)| *field).collect()
        };
        self.notify();
        fields
    }

    async fn run_test(self: Arc<Self>, token: u64, saved: Option<(Uuid, u64)>, draft: ConnectionDraft, password: SecretChange, proxy_password: SecretChange) {
        let prompt = Uuid::from_u64_pair(TRIAL_PROMPT, token);
        let result = {
            let _alias = self.prompts.alias(prompt, draft.name.clone());
            self.core.backend.test_connection(prompt, saved, draft, password, proxy_password).await
        };
        let current = {
            let mut state = self.lock();
            let current = state.trial.token == token;
            if current {
                state.finish_test(result);
            }
            current
        };
        if current {
            self.notify();
        }
    }

    pub(super) async fn reload(&self, generation: u64, id: Uuid) {
        let (current, turn) = self.turn();
        if current != generation {
            return;
        }
        let _held = turn.lock().await;
        let backend = &*self.core.backend;
        let own = load_own(backend, id).await;
        let options = match own {
            Ok(_) => load_options(backend, Some(id)).await.ok(),
            Err(_) => None,
        };
        let lang = i18n::current();
        self.edit(|state| {
            if state.generation != generation {
                return;
            }
            match own {
                Ok(own) => state.apply(own, true, &lang),
                Err(e) => state.refresh_failed(&e),
            }
            if let Some(options) = options {
                state.options = options;
            }
        });
    }
}

impl State {
    pub(super) fn delete_target(&self) -> Option<super::EditorDelete> {
        Some(super::EditorDelete {
            generation: self.generation,
            id: self.id.filter(|_| self.open)?,
            version: self.version,
        })
    }

    fn apply(&mut self, own: Own, keep_edits: bool, lang: &str) {
        let before = self.target(lang);
        self.replace(own, keep_edits, before, lang);
    }

    fn replace(&mut self, own: Own, keep_edits: bool, before: Target, lang: &str) {
        let tested = self.tested();
        let newer = self.version != Some(own.profile.edit_version);
        let base = draft_of(&own.profile);
        let base_form = form_of(&base);
        if keep_edits {
            self.form = rebase(&self.base_form, &self.form, base_form.clone());
        } else {
            self.form = base_form.clone();
            self.password = SecretChange::Keep;
            self.proxy_password = SecretChange::Keep;
            self.copy = false;
            self.saving = false;
            self.errors.clear();
        }
        (self.id, self.version) = (Some(own.profile.id), Some(own.profile.edit_version));
        (self.base, self.base_form) = (base, base_form);
        (self.stored_password, self.stored_proxy_password) = (own.has_password, own.has_proxy_password);
        (self.deployments, self.host_keys) = (own.deployments, own.host_keys);
        self.refresh_error = None;
        let after = self.target(lang);
        self.errors
            .extend(drop_change(&mut self.password, EditorField::Auth, before.login != after.login, newer));
        self.errors
            .extend(drop_change(&mut self.proxy_password, EditorField::Proxy, before.proxy != after.proxy, newer));
        if self.tested() != tested {
            self.cancel_test();
        }
    }

    fn tested(&self) -> impl PartialEq + use<> {
        (
            self.version,
            self.form.clone(),
            mem::discriminant(&self.password),
            mem::discriminant(&self.proxy_password),
            self.stored_password,
            self.stored_proxy_password,
        )
    }

    pub(super) fn cancel_test(&mut self) -> bool {
        let outcome = mem::take(&mut self.trial.outcome);
        if matches!(outcome, Outcome::Idle) {
            return false;
        }
        self.trial.token += 1;
        if let Outcome::Running(task) = outcome {
            task.abort();
        }
        true
    }

    fn finish_test(&mut self, result: BResult<TrialReport>) {
        self.trial.outcome = match result {
            Ok(report) => {
                self.trial.passes += 1;
                Outcome::Passed(passed_texts(&report))
            }
            Err(e) => match field_of(&e) {
                EditorField::Form => Outcome::Failed(error_text(&e)),
                field => {
                    let error = (field, error_text(&e));
                    self.errors.push(error.clone());
                    self.trial.error = Some(error);
                    Outcome::Idle
                }
            },
        };
    }

    fn finish_save(&mut self, own: Own, save: &Save, version: u64, lang: &str) {
        let before = self.target(lang);
        self.base_form = save.form.clone();
        self.version = Some(version);
        if self.password_edits == save.edits.0 {
            self.password = SecretChange::Keep;
        }
        if self.proxy_password_edits == save.edits.1 {
            self.proxy_password = SecretChange::Keep;
        }
        self.copy = false;
        self.saving = false;
        self.replace(own, true, before, lang);
    }

    fn refresh_failed(&mut self, e: &BackendError) {
        self.refresh_error = Some(error_text(e));
    }

    fn claim_save(&mut self) -> Result<(u64, Arc<AsyncMutex<()>>), AppError> {
        if !self.open || self.saving {
            return Err(failed(&BackendError::Unavailable));
        }
        self.cancel_test();
        self.saving = true;
        Ok((self.generation, self.turn.clone()))
    }

    fn copy_of(&mut self, source: ConnectionProfile) {
        let mut base = draft_of(&source);
        base.favorite = false;
        (base.options.host_key, base.options.install_agent) = (None, false);
        let mut form = form_of(&base);
        form.name = Name::Copy(Text::new("editor-copy-name").arg("name", Arg::Str(source.name)));
        (self.base, self.base_form, self.form) = (base, form.clone(), form);
        self.copy = true;
    }

    fn begin_save(&mut self, generation: u64, lang: &str) -> Result<Save, AppError> {
        if !self.open || self.generation != generation {
            return Err(failed(&BackendError::Unavailable));
        }
        let (draft, errors) = self.draft(lang);
        if !errors.is_empty() {
            let message = errors.iter().map(|(_, text)| text.render(lang)).collect::<Vec<_>>().join("\n");
            self.errors = errors;
            self.saving = false;
            return Err(AppError::Failed { message });
        }
        let (password_cleared, proxy_password_cleared) = self.cleared_on_save(&draft);
        let stored_after = (
            present(&self.password, self.stored_password && !password_cleared),
            present(&self.proxy_password, self.stored_proxy_password && !proxy_password_cleared),
        );
        self.errors.clear();
        Ok(Save {
            retargeted: self.id.is_some() && (self.base.host != draft.host || self.base.port != draft.port),
            id: self.id,
            version: self.version,
            joins: draft.group.filter(|_| self.id.is_none() || draft.group != self.base.group),
            draft,
            form: self.form.clone(),
            password: copy(&self.password),
            proxy_password: copy(&self.proxy_password),
            edits: (self.password_edits, self.proxy_password_edits),
            stored_after,
        })
    }

    pub(super) fn current(&self, d: &Deployment) -> bool {
        d.target == endpoint(&self.base) && d.user == self.base.user
    }

    pub(super) fn offers(&self, d: &Deployment) -> bool {
        self.current(d) && self.options.key_names.contains_key(&d.key)
    }
}

async fn load_profile(backend: &dyn Backend, id: Uuid) -> BResult<ConnectionProfile> {
    backend.connection(id).await?.ok_or(BackendError::Connection(ConnectionError::NotFound))
}

async fn load_own(backend: &dyn Backend, id: Uuid) -> BResult<Own> {
    let profile = load_profile(backend, id).await?;
    Ok(Own {
        has_password: backend.has_password(id).await?,
        has_proxy_password: backend.has_proxy_password(id).await?,
        deployments: backend.deployments_for_connection(id).await?,
        host_keys: backend.trusted_host_keys(endpoint(&draft_of(&profile))).await?,
        profile,
    })
}

async fn load_options(backend: &dyn Backend, own: Option<Uuid>) -> BResult<Options> {
    let connections = backend.connections().await?;
    let groups = backend.groups().await?;
    let keys = backend.keys().await?;
    Ok(Options {
        choices: choices(own, &connections, &groups, &keys),
        key_names: keys.iter().map(|key| (key.id, key.name.clone())).collect(),
        keys,
    })
}

fn choices(own: Option<Uuid>, connections: &[ConnectionProfile], groups: &[Group], keys: &[KeyInfo]) -> EditorOptions {
    let sorted = |mut choices: Vec<Choice>| {
        choices.sort_by(|a, b| natural(&a.title.to_lowercase(), &b.title.to_lowercase()).then_with(|| a.id.cmp(&b.id)));
        choices
    };
    let choice = |id: Uuid, title: &str| Choice {
        id: id.to_string(),
        title: title.to_owned(),
    };
    EditorOptions {
        keys: sorted(keys.iter().map(|key| choice(key.id, &key.name)).collect()),
        jumps: sorted(
            connections
                .iter()
                .filter(|c| Some(c.id) != own && c.jump.is_empty() && c.proxy.is_none())
                .map(|c| choice(c.id, &c.name))
                .collect(),
        ),
        groups: group_paths(groups).into_iter().map(|(path, group)| choice(group.id, &path)).collect(),
        ..EditorOptions::default()
    }
}

pub(super) fn keepalives(stored: u16, selected: u16) -> Vec<u16> {
    let mut values = KEEPALIVES.to_vec();
    for value in [stored, selected] {
        if let Err(at) = values.binary_search(&value) {
            values.insert(at, value);
        }
    }
    values
}

pub(super) fn keepalive_choices(stored: u16, selected: u16, lang: &str) -> Vec<Choice> {
    keepalives(stored, selected)
        .into_iter()
        .map(|seconds| Choice {
            id: seconds.to_string(),
            title: match seconds {
                0 => Text::new("editor-keepalive-off"),
                _ => Text::new("editor-keepalive-seconds").arg("seconds", Arg::Num(seconds.into())),
            }
            .render(lang),
        })
        .collect()
}

pub(super) fn encoding_choices() -> Vec<Choice> {
    ENCODINGS
        .iter()
        .map(|name| Choice {
            id: (*name).to_owned(),
            title: match *name {
                "gb18030" => "GB18030 (GBK)",
                "windows-1252" => "ISO-8859-1 (Windows-1252)",
                _ => name,
            }
            .to_owned(),
        })
        .collect()
}

pub(super) fn passed_texts(report: &TrialReport) -> [Text; 2] {
    let millis = ((report.latency.as_micros() + 500) / 1000).max(1);
    let latency = Arg::Num(i64::try_from(millis).unwrap_or(i64::MAX));
    let text = match report.system.as_str() {
        "" => Text::new("editor-test-passed-bare"),
        system => Text::new("editor-test-passed").arg("system", Arg::Str(system.to_owned())),
    };
    let text = text.arg("latency", latency.clone()).arg("fingerprint", Arg::Str(report.fingerprint.clone()));
    [Text::new("monitor-latency").arg("ms", latency), text]
}

fn endpoint(d: &ConnectionDraft) -> Endpoint {
    Endpoint {
        host: d.host.clone(),
        port: d.port,
    }
}

pub(super) fn fingerprint_of(key: &PublicKey) -> String {
    key.fingerprint(HashAlg::Sha256).to_string()
}
