//! Adding a Windows computer: a command to run there, and the line it answers with to paste here.
//!
//! The key of the command is made once and waits in the vault. The settings hold its ID until a connection uses it, so
//! the command stays the same however often the dialog closes. A key that was deleted or got used is replaced.
//! What stands in the field for the line is what counts, because the script prints other addresses to choose from. It is
//! not compared with the port of the command.
//!
//! Every open and close starts a new generation, and an answer to an older one is dropped. Closing aborts a trial.
//! A write that has begun goes on, but no longer reports. The line holds a user name and an address: keep it out of
//! logs and of `Debug`.
//!
//! An existing connection to the same computer and user is brought up to date only if it is direct: behind a jump host
//! or a proxy the same address can be another computer.
//!
//! shortcut: source and port reset after a computer is added and on restart, store them once people ask for it

mod parse;
#[cfg(test)]
mod tests;

use crate::ai::{MoveApproval, approved};
use crate::app::{AppError, Core, ModelId, failed};
use crate::backend::{BResult, BackendError};
use crate::editor::{draft_of, empty_draft};
use crate::errors::error_text;
use crate::forwards::parse_port;
use crate::hosts::Hosts;
use crate::i18n::{self, Arg, Text};
use crate::keys::{Keys, NAME_LIMIT};
use crate::prompts::Prompts;
use parse::{SetupInfo, setup_info};
use rokan_core::connections::{AuthRef, ConnectionDraft, ConnectionProfile, SecretChange};
use rokan_core::import::Incomplete;
use rokan_core::keys::KeyInfo;
use rokan_core::ssh::{ConnectError, ManagerError};
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard};
use tokio::sync::Mutex as AsyncMutex;
use tokio::task::AbortHandle;
use uuid::Uuid;

const DEFAULT_PORT: u16 = 22;
const TRIAL_PROMPT: u64 = 0x7e57_c0de_0000_0001;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum SetupSource {
    #[default]
    Lan,
    LanTailscale,
    Any,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum SetupField {
    Port,
    Info,
    Connection,
}

#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct SetupError {
    pub field: SetupField,
    pub text: String,
}

#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct SetupSnapshot {
    pub open: bool,
    pub command: String,
    pub source: SetupSource,
    pub port: String,
    pub info: String,
    pub name: String,
    pub group: Option<String>,
    pub install_agent: bool,
    pub agent_available: bool,
    pub busy: Option<String>,
    pub error: Option<SetupError>,
}

impl fmt::Debug for SetupError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SetupError").field("field", &self.field).finish_non_exhaustive()
    }
}

impl fmt::Debug for SetupSnapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SetupSnapshot")
            .field("open", &self.open)
            .field("busy", &self.busy.is_some())
            .field("error", &self.error)
            .finish_non_exhaustive()
    }
}

#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct WindowsSetup {
    inner: Arc<Inner>,
}

struct Inner {
    core: Arc<Core>,
    hosts: Arc<Hosts>,
    keys: Arc<Keys>,
    prompts: Arc<Prompts>,
    turn: AsyncMutex<()>,
    state: Mutex<State>,
}

struct State {
    generation: u64,
    source: SetupSource,
    port: String,
    valid_port: u16,
    dialog: Option<Dialog>,
}

struct Dialog {
    key: KeyInfo,
    info: String,
    name: String,
    group: Option<Uuid>,
    install_agent: bool,
    saving: bool,
    trial: Option<AbortHandle>,
    error: Option<(SetupField, Text)>,
}

struct Submitted {
    generation: u64,
    key: Uuid,
    info: SetupInfo,
    name: String,
    group: Option<Uuid>,
    install_agent: bool,
}

struct Target {
    saved: Option<(Uuid, u64)>,
    joins: Option<Uuid>,
    draft: ConnectionDraft,
}

impl Default for State {
    fn default() -> State {
        State {
            generation: 0,
            source: SetupSource::default(),
            port: DEFAULT_PORT.to_string(),
            valid_port: DEFAULT_PORT,
            dialog: None,
        }
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl WindowsSetup {
    pub async fn open(&self, group: Option<String>) -> Result<(), AppError> {
        self.inner.core.admit_unlocked()?;
        let group = group.as_deref().map(crate::editor::parse).transpose().map_err(|e| failed(&e))?;
        let inner = self.inner.clone();
        self.inner.core.exec(async move { inner.open(group).await.map_err(|e| failed(&e)) }).await
    }

    pub fn close(&self) {
        if self.inner.lock().close() {
            self.inner.notify();
        }
    }

    pub fn state(&self) -> SetupSnapshot {
        let agent_available = self.inner.core.backend.has_windows_agent();
        self.inner.lock().snapshot(agent_available, &i18n::current())
    }

    pub fn set_source(&self, source: SetupSource) {
        self.inner.edit(|state| state.source = source);
    }

    pub fn set_port(&self, port: String) {
        self.inner.edit(|state| {
            let valid = parse_port(&port);
            state.valid_port = valid.unwrap_or(state.valid_port);
            state.port = port;
            state.fail(SetupField::Port, valid.is_none().then(|| Text::new("editor-port-invalid")));
        });
    }

    pub fn set_info(&self, text: String) {
        self.inner.edit(|state| {
            state.fail(SetupField::Info, None);
            state.fail(SetupField::Connection, None);
            let Some(dialog) = &mut state.dialog else { return };
            dialog.info = match setup_info(&text) {
                Some(info) => {
                    if dialog.name.trim().is_empty() {
                        dialog.name = info.host.clone();
                    }
                    info.to_string()
                }
                None => text,
            };
        });
    }

    pub fn set_name(&self, name: String) {
        self.inner.edit_dialog(|dialog| dialog.name = name);
    }

    pub fn set_group(&self, group: Option<String>) {
        self.inner
            .edit_dialog(|dialog| dialog.group = group.and_then(|group| Uuid::parse_str(&group).ok()));
    }

    pub fn set_install_agent(&self, on: bool) {
        self.inner.edit_dialog(|dialog| dialog.install_agent = on);
    }

    /// The ID of the connection. `None` leaves the reason in `error`, or the dialog is closed.
    pub async fn save(&self, connect: bool, approval: Option<Arc<MoveApproval>>) -> Result<Option<String>, AppError> {
        let Some(submitted) = self.inner.submit(connect) else { return Ok(None) };
        let inner = self.inner.clone();
        let saved = self.inner.core.exec(async move { inner.save(submitted, connect, approval.as_deref()).await });
        Ok(saved.await?.map(|id| id.to_string()))
    }
}

impl WindowsSetup {
    pub(crate) fn new(core: Arc<Core>, hosts: Arc<Hosts>, keys: Arc<Keys>, prompts: Arc<Prompts>) -> WindowsSetup {
        WindowsSetup {
            inner: Arc::new(Inner {
                core,
                hosts,
                keys,
                prompts,
                turn: AsyncMutex::default(),
                state: Mutex::default(),
            }),
        }
    }
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    fn notify(&self) {
        self.core.notify(ModelId::WindowsSetup);
    }

    fn edit(&self, edit: impl FnOnce(&mut State)) {
        {
            let mut state = self.lock();
            if state.dialog.as_ref().is_none_or(|dialog| dialog.saving) {
                return;
            }
            edit(&mut state);
        }
        self.notify();
    }

    fn edit_dialog(&self, edit: impl FnOnce(&mut Dialog)) {
        self.edit(|state| {
            if let Some(dialog) = &mut state.dialog {
                edit(dialog);
            }
        });
    }

    async fn open(&self, group: Option<Uuid>) -> BResult<()> {
        let generation = {
            let mut state = self.lock();
            state.close();
            state.generation
        };
        self.notify();
        let _turn = self.turn.lock().await;
        let key = self.waiting_key().await?;
        {
            let mut state = self.lock();
            if state.generation != generation || self.core.unlocked().is_none() {
                return Ok(());
            }
            state.dialog = Some(Dialog {
                key,
                info: String::new(),
                name: String::new(),
                group,
                install_agent: true,
                saving: false,
                trial: None,
                error: None,
            });
        }
        self.notify();
        Ok(())
    }

    async fn waiting_key(&self) -> BResult<KeyInfo> {
        let backend = &*self.core.backend;
        if let Some(id) = self.core.settings.windows_setup_key()
            && let Some(key) = backend.keys().await?.into_iter().find(|key| key.id == id)
            && !backend.connections().await?.iter().any(|p| p.auth.contains(&AuthRef::Key(id)))
        {
            return Ok(key);
        }
        let key = backend.generate_key(Text::new("win-setup-key-name").render(&i18n::current())).await?;
        self.core.settings.set_windows_setup_key(Some(key.id));
        self.keys.refresh().await;
        Ok(key)
    }

    fn submit(&self, connect: bool) -> Option<Submitted> {
        let submitted = {
            let mut state = self.lock();
            let generation = state.generation;
            let dialog = state.dialog.as_mut().filter(|dialog| !dialog.saving)?;
            let info = setup_info(&dialog.info);
            dialog.error = info.is_none().then(|| (SetupField::Info, Text::new("win-setup-incomplete")));
            info.map(|info| {
                dialog.saving = true;
                Submitted {
                    generation,
                    key: dialog.key.id,
                    name: match dialog.name.trim() {
                        "" => info.host.clone(),
                        name => name.into(),
                    },
                    info,
                    group: dialog.group,
                    install_agent: dialog.install_agent && self.core.backend.has_windows_agent(),
                }
            })
        };
        if connect || submitted.is_none() {
            self.notify();
        }
        submitted
    }

    async fn save(self: Arc<Self>, submitted: Submitted, connect: bool, approval: Option<&MoveApproval>) -> Result<Option<Uuid>, AppError> {
        let generation = submitted.generation;
        let result = self.store(&submitted, connect, approval).await;
        let saved = {
            let mut state = self.lock();
            if state.generation != generation {
                return Ok(None);
            }
            match result {
                Ok(id) => {
                    *state = State {
                        generation: generation + 1,
                        ..State::default()
                    };
                    Ok(id)
                }
                Err(e) => {
                    let unapproved = matches!(e, BackendError::Unapproved { .. });
                    if let Some(dialog) = &mut state.dialog {
                        (dialog.saving, dialog.trial) = (false, None);
                        dialog.error = (!unapproved).then(|| (SetupField::Connection, trial_text(&e, &submitted.info)));
                    }
                    if unapproved { Err(failed(&e)) } else { Ok(None) }
                }
            }
        };
        self.notify();
        saved
    }

    async fn store(self: &Arc<Self>, submitted: &Submitted, connect: bool, approval: Option<&MoveApproval>) -> BResult<Option<Uuid>> {
        let backend = &*self.core.backend;
        let target = target(submitted, &backend.connections().await?);
        if connect {
            approved(backend, target.joins, approval).await?;
            if !self.trial(submitted, &target).await? {
                return Ok(None);
            }
        }
        approved(backend, target.joins, approval).await?;
        let (id, version) = target.saved.unzip();
        let profile = backend
            .save_connection(id, target.draft, version, SecretChange::Keep, SecretChange::Keep)
            .await?;
        let name = submitted.name.chars().filter(|c| !c.is_control()).take(NAME_LIMIT).collect();
        if let Err(e) = backend.rename_key(submitted.key, name).await {
            log::warn!(target: "windows_setup", "the key keeps its first name: {}", error_text(&e).id);
        }
        self.core.settings.set_windows_setup_key(None);
        self.hosts.refresh().await;
        self.keys.refresh().await;
        Ok(Some(profile.id))
    }

    async fn trial(self: &Arc<Self>, submitted: &Submitted, target: &Target) -> BResult<bool> {
        let generation = submitted.generation;
        let trial = {
            let mut state = self.lock();
            if state.generation != generation {
                return Ok(false);
            }
            let (inner, saved, draft) = (self.clone(), target.saved, target.draft.clone());
            let task = self.core.spawn(async move {
                let prompt = Uuid::from_u64_pair(TRIAL_PROMPT, generation);
                let _alias = inner.prompts.alias(prompt, draft.name.clone());
                inner
                    .core
                    .backend
                    .test_connection(prompt, saved, draft, SecretChange::Keep, SecretChange::Keep)
                    .await
            });
            if let Some(dialog) = &mut state.dialog {
                dialog.trial = Some(task.abort_handle());
            }
            task
        };
        self.notify();
        match trial.await {
            Err(_) => Ok(false),
            Ok(Err(e)) => Err(e),
            Ok(Ok(_)) => Ok(self.lock().generation == generation),
        }
    }
}

impl State {
    fn close(&mut self) -> bool {
        self.generation += 1;
        let Some(dialog) = self.dialog.take() else { return false };
        if let Some(trial) = dialog.trial {
            trial.abort();
        }
        if parse_port(&self.port).is_none() {
            self.port = self.valid_port.to_string();
        }
        true
    }

    fn fail(&mut self, field: SetupField, text: Option<Text>) {
        let Some(dialog) = &mut self.dialog else { return };
        dialog.error.take_if(|(failed, _)| *failed == field);
        if let Some(text) = text {
            dialog.error = Some((field, text));
        }
    }

    fn command(&self, key: &KeyInfo) -> String {
        let from = match self.source {
            SetupSource::Lan => "",
            SetupSource::LanTailscale => " -From tailscale",
            SetupSource::Any => " -From any",
        };
        format!(
            r#"& ([scriptblock]::Create((irm https://dl.rokan.dev/windows.ps1))) -Key "{}" -Port {}{from}"#,
            key.public_openssh, self.valid_port
        )
    }

    fn snapshot(&self, agent_available: bool, lang: &str) -> SetupSnapshot {
        let dialog = self.dialog.as_ref();
        SetupSnapshot {
            open: dialog.is_some(),
            command: dialog.map(|dialog| self.command(&dialog.key)).unwrap_or_default(),
            source: self.source,
            port: self.port.clone(),
            info: dialog.map(|dialog| dialog.info.clone()).unwrap_or_default(),
            name: dialog.map(|dialog| dialog.name.clone()).unwrap_or_default(),
            group: dialog.and_then(|dialog| dialog.group).map(|group| group.to_string()),
            install_agent: dialog.is_none_or(|dialog| dialog.install_agent),
            agent_available,
            busy: dialog
                .and_then(|dialog| dialog.trial.as_ref())
                .map(|_| Text::new("win-setup-connecting").render(lang)),
            error: dialog.and_then(|dialog| dialog.error.as_ref()).map(|(field, text)| SetupError {
                field: *field,
                text: text.render(lang),
            }),
        }
    }
}

fn target(submitted: &Submitted, profiles: &[ConnectionProfile]) -> Target {
    let info = &submitted.info;
    let same = profiles.iter().find(|p| {
        let direct = p.jump.is_empty() && p.proxy.is_none();
        direct && p.port == info.port && p.host.eq_ignore_ascii_case(&info.host) && p.user.to_lowercase() == info.user.to_lowercase()
    });
    let mut draft = same.map_or_else(
        || ConnectionDraft {
            host: info.host.clone(),
            port: info.port,
            user: info.user.clone(),
            ..empty_draft()
        },
        draft_of,
    );
    draft.name.clone_from(&submitted.name);
    draft.group = submitted.group;
    draft.auth = vec![AuthRef::Key(submitted.key)];
    draft.incomplete.retain(|reason| {
        !matches!(
            reason,
            Incomplete::NoAuthMethod | Incomplete::KeyAuthUnsupported | Incomplete::KeyNotFound { .. } | Incomplete::KeyUnusable { .. }
        )
    });
    draft.options.host_key = Some(info.fingerprint.clone());
    draft.options.install_agent = submitted.install_agent;
    Target {
        saved: same.map(|p| (p.id, p.edit_version)),
        joins: draft.group.filter(|_| same.is_none_or(|p| p.group != draft.group)),
        draft,
    }
}

fn trial_text(e: &BackendError, info: &SetupInfo) -> Text {
    match e {
        BackendError::Manager(ManagerError::Connect(ConnectError::Io { .. } | ConnectError::Timeout { .. })) => {
            Text::new("win-setup-unreachable").arg("address", Arg::Str(info.address()))
        }
        e => error_text(e),
    }
}
