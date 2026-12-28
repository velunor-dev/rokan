//! Boot, retry and orphan recovery. Claim a generation on entry to Starting and publish only
//! while it is current. Finish staged restores under the directory lock before reading settings
//! or opening the vault. Retry reuses loaded settings. Unreadable themes or plugins allow fallback.
//! Check recovery words under `ops` before claiming the orphan so a mismatch leaves boot
//! untouched. A failed reset or recovery that consumed the orphan must reacquire the lock.
//!
//! Keep the originating problem during Starting and the welcome page through failed writes.
//! Reserve actions before UI dispatch and reset before consent. Complete actions inside the runtime even if the caller
//! stops waiting. A page assignment always supersedes late restoration, including the same page.
//!
//! macOS can hold a keychain read until its access prompt is answered. The backend reports when the running read
//! began, and the wait gets its own screen only once that one read has lasted `KEYSTORE_GRACE`, so other slow
//! steps of a boot still read as Starting. The boot state stays Starting throughout. Once the wait was shown, the problem
//! that a retry started from is not shown again: an answered prompt would otherwise flash the old denial.

use super::{App, AppError, AppPage, Boot, BootAction, BootFailure, BootScreen, BootSlot, BootState, Core, ModelId, Restore, app_error, failed};
use crate::backend::{BResult, BackendError, OpenState};
use crate::errors::error_text;
use crate::i18n::Text;
use crate::prompts::Prompts;
use crate::settings;
use rokan_core::datadir::DataDirError;
use rokan_core::vault::open::VaultError;
use std::convert::Infallible;
use std::mem;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;
use tokio::time::Instant;
use zeroize::Zeroizing;

const KEYSTORE_GRACE: Duration = Duration::from_millis(500);

impl Boot {
    pub(super) fn view(&self, lang: &str) -> BootState {
        match self {
            Boot::NeedsRestart => BootState::NeedsRestart,
            Boot::Starting => BootState::Starting,
            Boot::Ready => BootState::Ready,
            Boot::DataDirInUse => BootState::DataDirInUse,
            Boot::KeyStoreDenied(text) => BootState::KeyStoreDenied { message: text.render(lang) },
            Boot::KeyStoreUnavailable(text, code) => BootState::KeyStoreUnavailable {
                message: text.render(lang),
                code: code.map(rokan_core::keystore::status_code),
            },
            Boot::RootMissing { recoverable } => BootState::RootMissing {
                message: Text::new(if *recoverable { "boot-root-missing-recoverable" } else { "boot-root-missing" }).render(lang),
                recoverable: *recoverable,
            },
            Boot::PasswordNeeded => BootState::PasswordNeeded,
            Boot::Failed(text) => BootState::Failed { message: text.render(lang) },
        }
    }
}

impl BootScreen {
    pub(super) fn resolve(
        boot: &BootState,
        welcome: bool,
        locked: bool,
        restore: bool,
        pending: Option<BootAction>,
        origin: Option<&BootState>,
        failure: Option<&BootFailure>,
    ) -> Self {
        let problem = |state: &BootState| match state {
            BootState::PasswordNeeded => Self::SetPassword,
            state => Self::Problem(state.clone()),
        };
        if let (BootState::Starting, Some(BootAction::Retry | BootAction::Reset | BootAction::Recover | BootAction::Create), Some(origin)) =
            (boot, pending, origin)
        {
            return problem(origin);
        }
        match boot {
            BootState::NeedsRestart => Self::NeedsRestart,
            BootState::Ready if locked => Self::Locked,
            _ if restore => Self::RestorePending,
            BootState::Ready if welcome || pending == Some(BootAction::FinishWelcome) || failure.is_some_and(|f| f.action == BootAction::FinishWelcome) => {
                Self::Welcome
            }
            BootState::Ready => Self::Shell,
            BootState::Starting => Self::Starting,
            _ => problem(boot),
        }
    }
}

impl BootSlot {
    fn try_begin(&mut self, action: BootAction) -> bool {
        if action == BootAction::Reset
            || self.pending.is_some()
            || !self.started
            || matches!(self.state, Boot::Starting | Boot::NeedsRestart)
            || matches!(self.restore, Restore::Staging | Restore::Pending)
        {
            return false;
        }
        self.begin_action(action);
        true
    }

    fn begin_action(&mut self, action: BootAction) {
        self.pending = Some(action);
        self.origin = Some(self.state.clone());
        self.failure = None;
    }
}

impl App {
    pub(super) async fn boot_action<F>(&self, action: BootAction, work: impl FnOnce(Arc<Core>) -> F) -> Result<(), AppError>
    where
        F: Future<Output = Result<(), AppError>> + Send + 'static,
    {
        let core = self.core.clone();
        let work = work(core.clone());
        self.core
            .exec(async move {
                let reserved = {
                    let mut slot = core.boot.lock().unwrap();
                    let reserved = slot.pending == Some(action) && mem::take(&mut slot.reserved);
                    if !reserved && !slot.try_begin(action) {
                        return Err(failed(&BackendError::Unavailable));
                    }
                    reserved
                };
                if !reserved {
                    core.notify(ModelId::App);
                }
                let result = work.await;
                {
                    let mut slot = core.boot.lock().unwrap();
                    slot.pending = None;
                    slot.failure = result.as_ref().err().map(|e| BootFailure {
                        action,
                        message: e.to_string(),
                    });
                }
                core.notify(ModelId::App);
                result
            })
            .await
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl App {
    pub fn begin_boot(&self, action: BootAction) -> bool {
        {
            let mut slot = self.core.boot.lock().unwrap();
            if self.core.closed.load(Ordering::SeqCst) || !slot.try_begin(action) {
                return false;
            }
            slot.reserved = true;
        }
        self.core.notify(ModelId::App);
        true
    }

    pub fn begin_reset(&self) -> Option<String> {
        let message = {
            let mut slot = self.core.boot.lock().unwrap();
            if self.core.closed.load(Ordering::SeqCst) || slot.pending.is_some() || matches!(slot.restore, Restore::Staging | Restore::Pending) {
                return None;
            }
            let BootState::RootMissing { message, .. } = slot.state.view(&crate::i18n::current()) else {
                return None;
            };
            slot.begin_action(BootAction::Reset);
            slot.reserved = true;
            message
        };
        self.core.notify(ModelId::App);
        Some(message)
    }

    pub fn cancel_reset(&self) {
        {
            let mut slot = self.core.boot.lock().unwrap();
            if slot.pending != Some(BootAction::Reset) || !mem::take(&mut slot.reserved) {
                return;
            }
            slot.pending = None;
        }
        self.core.notify(ModelId::App);
    }

    pub fn navigate(&self, page: AppPage) {
        {
            let mut slot = self.core.boot.lock().unwrap();
            slot.navigations += 1;
            if slot.page == page {
                return;
            }
            slot.page = page;
        }
        self.core.notify_only(ModelId::App);
    }

    pub fn enter_shell(&self) {
        let (first, generation, navigations) = {
            let mut slot = self.core.boot.lock().unwrap();
            let Some(generation) = self.core.unlocked() else { return };
            let state = self.snapshot(&slot);
            if self.core.closed.load(Ordering::SeqCst) || state.screen != BootScreen::Shell || slot.shell_generation == Some(generation) {
                return;
            }
            slot.shell_generation = Some(generation);
            (!mem::replace(&mut slot.entered_shell, true), generation, slot.navigations)
        };
        let (files, commands) = (self.files(), self.commands());
        self.core.spawn(async move {
            let _ = tokio::join!(files.reload_recent(), commands.reload());
        });
        if first {
            let (background, hosts, keys, forwards) = (self.background(), self.hosts(), self.keys(), self.forwards());
            self.core.spawn(async move {
                let _ = tokio::join!(background.start(), hosts.reload(), keys.reload(), forwards.reload());
            });
            let (core, sessions) = (self.core.clone(), self.sessions());
            self.core.spawn(async move {
                let restored = sessions.restore_at(generation).await;
                {
                    let mut slot = core.boot.lock().unwrap();
                    if core.closed.load(Ordering::SeqCst) {
                        return;
                    }
                    if restored > 0 && slot.navigations == navigations && core.unlocked() == Some(generation) {
                        slot.page = AppPage::Terminal;
                    }
                    slot.restores += 1;
                }
                core.notify(ModelId::App);
            });
        }
    }
}

impl Core {
    async fn publish(&self, generation: u64, boot: Boot) {
        if matches!(boot, Boot::Ready | Boot::RootMissing { .. })
            && self.unlocked().is_some()
            && let Some(app) = self.app.get().and_then(std::sync::Weak::upgrade)
        {
            app.cloud.load().await;
        }
        let ready = matches!(boot, Boot::Ready);
        {
            let mut slot = self.boot.lock().unwrap();
            if slot.generation != generation {
                return;
            }
            slot.state = boot;
            slot.keystore_waiting = false;
        }
        if ready && let Some(app) = self.app.get().and_then(std::sync::Weak::upgrade) {
            app.cloud.resume();
        }
        self.notify(ModelId::App);
    }

    fn begin(&self, allowed: impl Fn(&Boot) -> bool) -> Result<u64, AppError> {
        let (generation, dropped) = {
            let mut slot = self.boot.lock().unwrap();
            if !slot.started || !allowed(&slot.state) || matches!(slot.restore, Restore::Staging | Restore::Pending) {
                return Err(failed(&BackendError::Unavailable));
            }
            slot.generation += 1;
            slot.state = Boot::Starting;
            slot.keystore_waiting = false;
            (slot.generation, mem::replace(&mut slot.restore, Restore::Idle))
        };
        drop(dropped);
        self.notify(ModelId::App);
        Ok(generation)
    }

    pub(super) async fn boot(&self, generation: u64, prompts: Arc<Prompts>) -> Result<(), AppError> {
        let boot = tokio::select! {
            boot = self.open(prompts) => boot,
            never = self.watch_keystore(generation) => match never {},
        };
        let error = match &boot {
            Boot::KeyStoreDenied(text) | Boot::KeyStoreUnavailable(text, _) | Boot::Failed(text) => Some(app_error(text)),
            Boot::DataDirInUse => Some(failed(&BackendError::DataDir(DataDirError::Locked))),
            Boot::NeedsRestart | Boot::Starting | Boot::Ready | Boot::RootMissing { .. } | Boot::PasswordNeeded => None,
        };
        self.publish(generation, boot).await;
        error.map_or(Ok(()), Err)
    }

    async fn watch_keystore(&self, generation: u64) -> Infallible {
        let mut reads = self.backend.keystore_reads();
        while let Ok(Some(began)) = reads.wait_for(Option::is_some).await.map(|read| *read) {
            let returned = |read: &Option<Instant>| *read != Some(began);
            if tokio::time::timeout_at(began + KEYSTORE_GRACE, reads.wait_for(returned)).await.is_err() {
                self.keystore_waiting(generation, true);
                let _ = reads.wait_for(returned).await;
                self.keystore_waiting(generation, false);
            }
        }
        std::future::pending().await
    }

    fn keystore_waiting(&self, generation: u64, waiting: bool) {
        {
            let mut slot = self.boot.lock().unwrap();
            if slot.generation != generation {
                return;
            }
            slot.keystore_waiting = waiting;
            if waiting {
                slot.origin = None;
            }
        }
        self.notify(ModelId::App);
    }

    async fn open(&self, prompts: Arc<Prompts>) -> Boot {
        if let Err(e) = self.backend.lock_data_dir().await {
            return match e {
                BackendError::DataDir(DataDirError::Locked) => Boot::DataDirInUse,
                e => Boot::Failed(error_text(&e)),
            };
        }
        if let Err(e) = self.backend.finish_restore().await {
            return failure(e);
        }
        if !self.settings.loaded() {
            let bytes = match self.backend.load_settings().await {
                Ok(bytes) => bytes,
                Err(e) => return Boot::Failed(error_text(&e)),
            };
            let themes = self.backend.user_themes().await;
            let plugins = match self.app.get().and_then(std::sync::Weak::upgrade).map(|app| app.library.clone()) {
                Some(library) => library.load().await,
                None => Vec::new(),
            };
            let system = self.system.lock().unwrap().clone();
            self.speak(|| self.settings.load(bytes, themes, plugins, &system));
            let servers = self.settings.servers();
            if servers.mcp_enabled || servers.cli_enabled {
                let _ = self.settings.apply_servers().await;
                self.notify(ModelId::Ai);
            }
            self.notify(ModelId::Settings);
        }
        match self.backend.open_vault(prompts).await {
            Ok(OpenState::Ready { locked, root }) => {
                self.opened(locked, Ok(locked), root);
                if !locked {
                    self.settings.load_quick().await;
                    self.load_records().await;
                    self.notify(ModelId::Settings);
                }
                Boot::Ready
            }
            Ok(OpenState::RootMissing { recoverable }) => Boot::RootMissing { recoverable },
            Ok(OpenState::PasswordNeeded) => Boot::PasswordNeeded,
            Err(e) => failure(e),
        }
    }

    pub(super) async fn retry(&self, prompts: Arc<Prompts>) -> Result<(), AppError> {
        let generation = self.begin(|boot| {
            matches!(
                boot,
                Boot::KeyStoreDenied(_) | Boot::KeyStoreUnavailable(..) | Boot::Failed(_) | Boot::DataDirInUse
            )
        })?;
        self.boot(generation, prompts).await
    }

    pub(super) async fn create_vault(&self, password: Zeroizing<String>, prompts: Arc<Prompts>) -> Result<(), AppError> {
        self.check_new_password(Some(&password))?;
        let generation = self.begin(|boot| matches!(boot, Boot::PasswordNeeded))?;
        let created = self.backend.create_vault(password, prompts.clone()).await;
        self.settle(generation, created, true, prompts).await
    }

    pub(super) async fn confirm_reset(&self, password: Option<Zeroizing<String>>, prompts: Arc<Prompts>) -> Result<(), AppError> {
        self.check_new_password(password.as_ref())?;
        let generation = self.begin(|boot| matches!(boot, Boot::RootMissing { .. }))?;
        let protected = password.is_some();
        let reset = self.backend.reset_orphaned(password).await;
        self.settle(generation, reset, protected, prompts).await
    }

    async fn settle(&self, generation: u64, opened: BResult<[u8; 16]>, protected: bool, prompts: Arc<Prompts>) -> Result<(), AppError> {
        match opened {
            Ok(root) => {
                self.opened(false, Ok(protected), root);
                self.settings.load_quick().await;
                self.load_records().await;
                self.notify(ModelId::Settings);
                self.publish(generation, Boot::Ready).await;
                Ok(())
            }
            Err(e) => {
                let _ = self.boot(generation, prompts).await;
                Err(failed(&e))
            }
        }
    }

    pub(super) async fn recover(
        &self,
        epoch: u64,
        words: Zeroizing<String>,
        password: Option<Zeroizing<String>>,
        prompts: Arc<Prompts>,
    ) -> Result<(), AppError> {
        self.check_new_password(password.as_ref())?;
        let _ops = self.ops.lock().await;
        if !self.current(epoch) {
            return Err(super::locked());
        }
        self.backend.orphan_matches(words.clone()).await.map_err(|e| failed(&e))?;
        let generation = self.begin(|boot| matches!(boot, Boot::RootMissing { .. }))?;
        let protected = password.is_some();
        let recovered = self.backend.recover_orphaned(words, password).await;
        self.settle(generation, recovered, protected, prompts).await
    }

    pub(super) async fn finish_welcome(&self) -> Result<(), AppError> {
        let changed = !self.settings.welcome_done();
        let written = self.settings.finish_welcome()?;
        if changed {
            self.notify(ModelId::App);
        }
        settings::wait(written).await
    }
}

fn failure(e: BackendError) -> Boot {
    match e {
        BackendError::Vault(VaultError::KeyStoreRejected(_)) => Boot::KeyStoreDenied(error_text(&e)),
        BackendError::Vault(VaultError::KeyStoreSystemUnavailable(code)) => Boot::KeyStoreUnavailable(error_text(&e), Some(code)),
        BackendError::Vault(VaultError::KeyStoreUnavailable(_) | VaultError::KeyStoreUnconfirmed) => Boot::KeyStoreUnavailable(error_text(&e), None),
        e => Boot::Failed(error_text(&e)),
    }
}
