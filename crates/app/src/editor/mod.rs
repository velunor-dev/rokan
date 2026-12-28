//! Connection editor, including trust and deployment actions. Reject results from another
//! open generation. Serialize base reads and publication on that open's turn. Claim a save
//! before waiting so a second save cannot queue. Rebase against the submitted form and
//! password edits to preserve changes made during the save.
//!
//! Never expose passwords in snapshots or errors. Discard pending replacements on rebase
//! if the effective login or proxy target changes. Recheck a displayed deployment action
//! against the loaded record and pass its target to core for validation.
//!
//! Connection tests use a separate token and never hold the turn across a prompt. Keep the
//! `Prompts` alias in the task so cancellation also withdraws its prompts.
//!
//! shortcut: tags are checked with core's pure `normalized_tags` instead of a `Backend` call, move
//! it behind the backend if the boundary ever has to cover pure functions too.

mod form;
mod ops;
mod secrets;
mod simple;
mod snapshot;
#[cfg(test)]
mod tests;

use crate::ai::MoveApproval;
use crate::app::{AppError, Core, ModelId, failed};
use crate::background::Background;
use crate::deployments::{DeploymentAction, DeploymentStatus};
use crate::hosts::Hosts;
use crate::i18n::{self, Text};
use crate::prompts::Prompts;
use form::{Form, Name};
pub(crate) use form::{draft_of, empty_draft, parse};
use ops::{Opening, Options, keepalives};
use rokan_core::connections::{ConnectionDraft, Deployment, ENCODINGS, SecretChange};
use secrets::{is_notice, secret_change};
pub use simple::{
    AddressIssue, AuthKind, EditorAddress, EditorPage, EditorReveal, EditorSection, editor_auth_kind, editor_needs_advanced, editor_reveal, split_address,
};
use ssh_key::PublicKey;
use std::sync::{Arc, Mutex, MutexGuard};
use tokio::sync::Mutex as AsyncMutex;
use tokio::task::AbortHandle;
use uuid::Uuid;
use zeroize::Zeroizing;

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct EditorSnapshot {
    pub open: bool,
    pub id: Option<String>,
    pub name: String,
    pub host: String,
    pub port: String,
    pub user: String,
    pub group: Option<String>,
    pub notes: String,
    pub tags: Vec<String>,
    pub auth: Vec<AuthChoice>,
    pub jump: Vec<String>,
    pub proxy: Option<ProxyInput>,
    pub keepalive: String,
    pub encoding: String,
    pub startup: String,
    pub forward_agent: bool,
    pub shell_integration: bool,
    pub keep: bool,
    pub has_password: bool,
    pub has_proxy_password: bool,
    pub clear_message: Option<String>,
    pub password_cleared_on_save: bool,
    pub proxy_password_cleared_on_save: bool,
    pub import_warnings: Vec<String>,
    pub errors: Vec<FieldError>,
    pub dirty: bool,
    pub saving: bool,
    pub options: EditorOptions,
    pub host_keys: Vec<HostKeyRow>,
    pub deployments: Vec<DeploymentRow>,
    pub pages: Vec<EditorPage>,
    pub test: TestView,
    pub test_passes: u32,
    pub test_rejection: Option<TestRejection>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum TestView {
    Idle,
    Running,
    Passed { summary: String, text: String },
    Failed { text: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum AuthChoice {
    Password,
    Key { id: String },
    Agent,
    AgentPath { path: String },
    KeyboardInteractive,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ProxyInput {
    pub kind: ProxyKindInput,
    pub host: String,
    pub port: String,
    pub user: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum ProxyKindInput {
    Socks5,
    Http,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct FieldError {
    pub field: EditorField,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum EditorField {
    Form,
    Name,
    Host,
    Port,
    User,
    Auth,
    Jump,
    Proxy,
    Tags,
    Group,
    Notes,
    Keepalive,
    Encoding,
    Startup,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct EditorOptions {
    pub keys: Vec<Choice>,
    pub jumps: Vec<Choice>,
    pub groups: Vec<Choice>,
    pub keepalives: Vec<Choice>,
    pub encodings: Vec<Choice>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct Choice {
    pub id: String,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct TestRejection {
    pub run: u64,
    pub field: EditorField,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct HostKeyRow {
    pub algorithm: String,
    pub fingerprint: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct DeploymentRow {
    pub id: String,
    pub key: String,
    pub key_name: String,
    pub status: DeploymentStatus,
}

#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct Editor {
    inner: Arc<Inner>,
}

struct Inner {
    core: Arc<Core>,
    hosts: Arc<Hosts>,
    prompts: Arc<Prompts>,
    background: Arc<Background>,
    state: Mutex<State>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct EditorDelete {
    generation: u64,
    id: Uuid,
    version: Option<u64>,
}

struct State {
    generation: u64,
    turn: Arc<AsyncMutex<()>>,
    open: bool,
    id: Option<Uuid>,
    version: Option<u64>,
    base: ConnectionDraft,
    base_form: Form,
    form: Form,
    copy: bool,
    stored_password: bool,
    stored_proxy_password: bool,
    password: SecretChange,
    proxy_password: SecretChange,
    password_edits: u64,
    proxy_password_edits: u64,
    errors: Vec<(EditorField, Text)>,
    refresh_error: Option<Text>,
    saving: bool,
    options: Options,
    deployments: Vec<Deployment>,
    host_keys: Vec<PublicKey>,
    trial: Trial,
}

#[derive(Default)]
struct Trial {
    token: u64,
    outcome: Outcome,
    passes: u32,
    error: Option<(EditorField, Text)>,
}

#[derive(Default)]
enum Outcome {
    #[default]
    Idle,
    Running(AbortHandle),
    Passed([Text; 2]),
    Failed(Text),
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Editor {
    pub async fn open(&self, id: Option<String>, group: Option<String>) -> Result<(), AppError> {
        let opening = match id {
            Some(id) => Opening::Edit(parse(&id).map_err(|e| failed(&e))?),
            None => Opening::New(group.as_deref().map(parse).transpose().map_err(|e| failed(&e))?),
        };
        let inner = self.inner.clone();
        self.inner.core.exec(async move { inner.start(opening).await }).await
    }

    pub async fn duplicate(&self, id: String) -> Result<(), AppError> {
        let opening = Opening::Copy(parse(&id).map_err(|e| failed(&e))?);
        let inner = self.inner.clone();
        self.inner.core.exec(async move { inner.start(opening).await }).await
    }

    pub fn close(&self) {
        self.inner.edit(State::close);
    }

    pub fn state(&self) -> EditorSnapshot {
        let lang = i18n::current();
        let writes = self.inner.core.backend.deployment_writes();
        self.inner.lock().snapshot(&writes, &lang)
    }

    pub fn set_text(&self, field: EditorField, value: String) {
        self.inner.edit_field(field, |form| match field {
            EditorField::Name => form.name = Name::Plain(value),
            EditorField::Host => form.host = value,
            EditorField::Port => form.port = value,
            EditorField::User => form.user = value,
            EditorField::Notes => form.notes = value,
            EditorField::Group => form.group = (!value.is_empty()).then_some(value),
            EditorField::Startup => form.startup = value,
            EditorField::Form
            | EditorField::Auth
            | EditorField::Jump
            | EditorField::Proxy
            | EditorField::Tags
            | EditorField::Keepalive
            | EditorField::Encoding => {}
        });
    }

    pub fn set_auth(&self, auth: Vec<AuthChoice>) {
        self.inner.edit_open(|state| {
            if !auth.contains(&AuthChoice::Password) && matches!(state.password, SecretChange::Set(_)) {
                state.password = SecretChange::Keep;
                state.password_edits += 1;
            }
            state.form.auth = auth;
            state.errors.retain(|(f, _)| *f != EditorField::Auth);
        });
    }

    pub fn set_jump(&self, jump: Vec<String>) {
        self.inner.edit_field(EditorField::Jump, |form| form.jump = jump);
    }

    pub fn set_proxy(&self, proxy: Option<ProxyInput>) {
        self.inner.edit_open(|state| {
            if proxy.is_none() && matches!(state.proxy_password, SecretChange::Set(_)) {
                state.proxy_password = SecretChange::Keep;
                state.proxy_password_edits += 1;
            }
            state.form.proxy = proxy;
            state.errors.retain(|(f, _)| *f != EditorField::Proxy);
        });
    }

    pub fn set_tags(&self, tags: Vec<String>) {
        self.inner.edit_field(EditorField::Tags, |form| form.tags = tags);
    }

    pub fn set_keepalive(&self, choice: String) {
        let offered = {
            let state = self.inner.lock();
            keepalives(state.base.options.keepalive, state.form.keepalive)
                .into_iter()
                .find(|s| s.to_string() == choice)
        };
        if let Some(seconds) = offered {
            self.inner.edit_field(EditorField::Keepalive, |form| form.keepalive = seconds);
        }
    }

    pub fn set_encoding(&self, choice: String) {
        if ENCODINGS.contains(&choice.as_str()) {
            self.inner.edit_field(EditorField::Encoding, |form| form.encoding = choice);
        }
    }

    pub fn set_forward_agent(&self, on: bool) {
        self.inner.edit_open(|state| state.form.forward_agent = on);
    }

    pub fn set_shell_integration(&self, on: bool) {
        self.inner.edit_open(|state| state.form.shell_integration = on);
    }

    pub fn set_keep(&self, on: bool) {
        self.inner.edit_open(|state| state.form.keep = on);
    }

    pub fn set_password(&self, password: Option<String>) {
        if let Some(change) = secret_change(password.map(Zeroizing::new)) {
            self.inner.edit_open(|state| {
                state.password = change;
                state.password_edits += 1;
                state.errors.retain(|error| !is_notice(error, EditorField::Auth));
            });
        }
    }

    pub fn set_proxy_password(&self, password: Option<String>) {
        if let Some(change) = secret_change(password.map(Zeroizing::new)) {
            self.inner.edit_open(|state| {
                state.proxy_password = change;
                state.proxy_password_edits += 1;
                state.errors.retain(|error| !is_notice(error, EditorField::Proxy));
            });
        }
    }

    pub fn test(&self) -> Vec<EditorField> {
        self.inner.test()
    }

    pub fn cancel_test(&self) {
        let cancelled = self.inner.lock().cancel_test();
        if cancelled {
            self.inner.notify();
        }
    }

    pub async fn save(&self, approval: Option<Arc<MoveApproval>>) -> Result<String, AppError> {
        let inner = self.inner.clone();
        self.inner.core.exec(async move { inner.save(approval.as_deref()).await }).await
    }

    pub async fn remove_host_key(&self, fingerprint: String) -> Result<(), AppError> {
        let inner = self.inner.clone();
        self.inner.core.exec(async move { inner.remove_host_key(fingerprint).await }).await
    }

    pub async fn deployment_action(&self, deployment: String, action: DeploymentAction) -> Result<(), AppError> {
        let inner = self.inner.clone();
        self.inner.core.exec(async move { inner.deployment_action(deployment, action).await }).await
    }
}

impl Editor {
    #[cfg(test)]
    pub(crate) async fn delete(&self, keep: Vec<String>) -> Result<(), AppError> {
        let target = self.delete_target().ok_or_else(|| failed(&crate::backend::BackendError::Unavailable))?;
        self.delete_captured(target, keep).await
    }

    pub(crate) fn delete_target(&self) -> Option<EditorDelete> {
        self.inner.lock().delete_target()
    }

    pub(crate) async fn delete_captured(&self, target: EditorDelete, keep: Vec<String>) -> Result<(), AppError> {
        let inner = self.inner.clone();
        self.inner.core.exec(async move { inner.delete(target, keep).await }).await
    }

    pub(crate) fn new(core: Arc<Core>, hosts: Arc<Hosts>, prompts: Arc<Prompts>, background: Arc<Background>) -> Editor {
        Editor {
            inner: Arc::new(Inner {
                core,
                hosts,
                prompts,
                background,
                state: Mutex::new(State::closed(0)),
            }),
        }
    }

    pub(crate) async fn refresh_connection(&self, id: Uuid) {
        let generation = {
            let state = self.inner.lock();
            if !state.open || state.id != Some(id) {
                return;
            }
            state.generation
        };
        self.inner.reload(generation, id).await;
    }

    pub(crate) async fn refresh_open(&self) {
        let id = self.inner.lock().id;
        if let Some(id) = id {
            self.refresh_connection(id).await;
        }
    }
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    fn notify(&self) {
        self.core.notify(ModelId::Editor);
    }

    fn edit<T>(&self, edit: impl FnOnce(&mut State) -> T) -> T {
        let value = edit(&mut self.lock());
        self.notify();
        value
    }

    fn edit_open(&self, edit: impl FnOnce(&mut State)) {
        let edited = {
            let mut state = self.lock();
            if state.open {
                state.cancel_test();
                edit(&mut state);
            }
            state.open
        };
        if edited {
            self.notify();
        }
    }

    fn edit_field(&self, field: EditorField, edit: impl FnOnce(&mut Form)) {
        self.edit_open(|state| {
            edit(&mut state.form);
            state.errors.retain(|(f, _)| *f != field);
        });
    }

    fn turn(&self) -> (u64, Arc<AsyncMutex<()>>) {
        let state = self.lock();
        (state.generation, state.turn.clone())
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn editor_tags(text: String) -> Vec<String> {
    text.split(',').map(str::trim).filter(|value| !value.is_empty()).map(str::to_owned).collect()
}
