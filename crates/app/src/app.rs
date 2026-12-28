//! App models, backend and runtime lifetime. Models retain `Core` so they cannot keep the
//! owning `App` alive. `Core::exec` spawns work on the app runtime. Dropping the caller's
//! wait does not cancel it. Track queued events as well as tasks for `settled`.
//!
//! Listeners can reenter. Publish after releasing model locks, with one tray notice after
//! its sources per batch. Claim shutdown once before notifying. Check admission under the
//! model lock that registers work. Start transfer cleanup before closing sessions and
//! stop process watches before closing the monitor. The bounded `Busy` wait precedes backend
//! release. On a borrowed runtime unfinished tasks can retain the vault and directory lock.
//! Only shut down an owned runtime, in the background.
//!
//! The UI reads some models before the settings are there, so a language that turns out to be
//! another one (`speak`) has them read again.
//!
//! shortcut: `shutdown` is a platform-thread call and must not run inside the runtime's executor;
//! on a borrowed current-thread runtime it would block the executor its open tasks need, so the
//! wait runs to the deadline. Move the wait off the caller if a caller ever needs to shut down
//! from inside the runtime.
//!
//! The costs show the names of hosts and follow the settings, so `notify_many` brings them up to date first.
//! `Core::costs` is there for that: notices come from tasks, where the last handle of the `App` must not be dropped.

mod backup;
mod restore;
pub use restore::*;
mod boot;
mod lock;
pub use lock::*;
mod notices;
pub use notices::*;
mod revoke;
mod root;

use crate::activity::{ActivityLog, History};
use crate::ai::AiModel;
use crate::backend::BResult;
use crate::backend::real::{self, RealBackend};
use crate::backend::{Backend, BackendError, RestoreStage};
use crate::background::Background;
use crate::batch::Batches;
use crate::bench::Bench;
pub use crate::cert_watch::CertAlert;
use crate::commands::Commands;
use crate::containers::Containers;
use crate::costs::Costs;
use crate::deployments::RevokeTarget;
use crate::desktops::Desktops;
use crate::documents::Documents;
use crate::editor::Editor;
use crate::errors::error_text;
use crate::files::Files;
use crate::forwards::{ForwardField, Forwards};
use crate::hosts::Hosts;
use crate::i18n::{self, LanguageChoice, Text};
use crate::import::Import;
use crate::keys::Keys;
use crate::latency::Latency;
use crate::manage::{Goal, ManageModel, ManageSection};
use crate::monitor::Monitor;
use crate::pins::Pins;
use crate::plugins::library::Library;
use crate::plugins::model::Plugins;
use crate::processes::Processes;
use crate::prompts::Prompts;
use crate::recents::Recents;
use crate::rechecks::Rechecks;
use crate::route::RouteTest;
use crate::sessions::{Busy, Sessions};
use crate::settings::{SettingsModel, Store};
use crate::transfers::Transfers;
use crate::tray::Tray;
use crate::tunnels::{ManageJump, Tunnels};
use crate::windows_setup::WindowsSetup;
use rokan_core::vault::kdf::RootKey;
use rokan_core::vault::open::VaultError;
use rokan_core::vault::restore::Counts;
pub use rokan_core::vault::{open::random_uuid, recovery::display_word};
#[cfg(feature = "uniffi")]
#[uniffi::remote(Record)]
pub struct Counts {
    pub hosts: u32,
    pub keys: u32,
    pub secrets: u32,
    pub commands: u32,
    pub costs: u32,
}

pub use rokan_core::vault::restore::RestoreRecord;
#[cfg(feature = "uniffi")]
#[uniffi::remote(Record)]
pub struct RestoreRecord {
    pub device: Option<String>,
    pub created: u64,
    pub at: u64,
    pub undo: Option<String>,
}

use std::fmt;
use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};
use tokio::runtime::{Builder, Handle, Runtime};
use tokio::sync::{Mutex as AsyncMutex, watch};
pub use zeroize::Zeroizing;

#[cfg_attr(feature = "uniffi", uniffi::export(foreign))]
pub trait Listener: Send + Sync {
    fn changed(&self, model: ModelId);
    fn clipboard(&self, session: String, generation: u64, text: String);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum ModelId {
    App,
    Hosts,
    Editor,
    Prompts,
    Sessions,
    Import,
    Keys,
    Settings,
    Forwards,
    Batch,
    Commands,
    Files,
    Documents,
    Transfers,
    Monitor,
    CertAlerts,
    Processes,
    Activity,
    Tray,
    Pins,
    Containers,
    Manage,
    Ai,
    Cloud,
    Route,
    Latency,
    Tunnels,
    Plugins,
    Desktops,
    Costs,
    WindowsSetup,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Error))]
pub enum AppError {
    Cloud { message: String, action: crate::cloud::CloudAction },
    Failed { message: String },
    AlternativeConfirm { message: String },
    RevokeFirst { message: String, targets: Vec<RevokeTarget> },
    Exists { message: String },
    Unapproved { message: String, group: String },
    ForwardField { message: String, field: ForwardField },
}

impl fmt::Display for AppError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (AppError::Cloud { message, .. }
        | AppError::Exists { message }
        | AppError::Unapproved { message, .. }
        | AppError::Failed { message }
        | AppError::AlternativeConfirm { message }
        | AppError::RevokeFirst { message, .. }
        | AppError::ForwardField { message, .. }) = self;
        f.write_str(message)
    }
}

impl std::error::Error for AppError {}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct SystemInfo {
    pub locale: String,
    pub preferred_scale: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct AppSnapshot {
    pub page: AppPage,
    pub screen: BootScreen,
    pub pending: Option<BootAction>,
    pub origin: Option<BootState>,
    pub failure: Option<BootFailure>,
    pub lock_generation: u64,
    pub restores: u64,
    pub boot: BootState,
    pub welcome: bool,
    pub lock: LockView,
    pub restore_pending: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct LockView {
    pub locked: bool,
    pub password: bool,
    pub password_unknown: bool,
    pub password_only: bool,
    pub password_note: Option<String>,
    pub unlocking: bool,
    pub waiting: bool,
    pub error: Option<String>,
}

#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct RecoveryKey {
    pub words: String,
    pub root_id: String,
}

impl fmt::Debug for RecoveryKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RecoveryKey").field("root_id", &self.root_id).finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum RootChangeOutcome {
    Complete,
    MarkFailed { root_id: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum Inspected {
    NeedsPassword,
    NeedsWords,
    Ready {
        created: String,
        device: Option<String>,
        size: u64,
        backup: Counts,
        current: Option<Counts>,
        same_root: bool,
        replaces_data: bool,
        token: u64,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum BootState {
    NeedsRestart,
    Starting,
    Ready,
    DataDirInUse,
    KeyStoreDenied { message: String },
    KeyStoreUnavailable { message: String, code: Option<String> },
    RootMissing { message: String, recoverable: bool },
    PasswordNeeded,
    Failed { message: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum HostOpen {
    Connected { tab: String },
    Editing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum AppPage {
    Overview,
    Terminal,
    Transfers,
    Containers,
    Manage,
    Plugins,
    Forwards,
    Ai,
    Costs,
    Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum BootAction {
    Retry,
    Reset,
    Recover,
    Create,
    FinishWelcome,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct BootFailure {
    pub action: BootAction,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum BootScreen {
    Starting,
    KeyStoreWaiting,
    SetPassword,
    Problem(BootState),
    Locked,
    NeedsRestart,
    RestorePending,
    Welcome,
    Shell,
}

#[derive(Clone)]
enum Boot {
    NeedsRestart,
    Starting,
    Ready,
    DataDirInUse,
    KeyStoreDenied(Text),
    KeyStoreUnavailable(Text, Option<i32>),
    RootMissing { recoverable: bool },
    PasswordNeeded,
    Failed(Text),
}

#[derive(Default)]
struct LockSlot {
    locked: bool,
    password: Option<bool>,
    password_note: Option<Text>,
    unlocking: bool,
    failures: u32,
    wait_until: Option<tokio::time::Instant>,
    generation: u64,
    lock_count: u64,
    error: Option<Text>,
    root: Option<[u8; 16]>,
    root_request: u64,
    revoke_ticket: u64,
    revocations: std::collections::HashMap<u64, revoke::Flow>,
    pending_root: Option<(RootKey, Option<Zeroizing<String>>)>,
}

impl LockSlot {
    fn engage(&mut self) {
        self.revocations.clear();
        self.pending_root = None;
        self.generation += 1;
        self.lock_count += u64::from(!self.locked);
        self.locked = true;
    }
}

struct BootSlot {
    page: AppPage,
    navigations: u64,
    restores: u64,
    entered_shell: bool,
    shell_generation: Option<u64>,
    pending: Option<BootAction>,
    reserved: bool,
    origin: Option<Boot>,
    failure: Option<BootFailure>,
    started: bool,
    generation: u64,
    state: Boot,
    keystore_waiting: bool,
    restore: Restore,
    cancels: u64,
}

enum Restore {
    Idle,
    Checked(Check),
    Staging,
    Pending,
}

struct Check {
    record: RestoreRecord,
    token: u64,
    boot: u64,
    lock: u64,
    same_root: bool,
    prefs: Zeroizing<Vec<u8>>,
    stage: Box<dyn RestoreStage>,
}

pub struct RootAccess {
    _tracked: Tracked,
    core: Arc<Core>,
    generation: u64,
    request: u64,
}

impl RootAccess {
    pub(crate) async fn commit(&self) -> tokio::sync::OwnedMutexGuard<()> {
        self.core.root_commit().await
    }

    pub(crate) fn check(&self) -> BResult<()> {
        if self.core.lock.lock().unwrap().root_request != self.request {
            return Err(BackendError::Unavailable);
        }
        if self.core.closed.load(Ordering::SeqCst) || self.core.unlocked() != Some(self.generation) {
            return Err(BackendError::Vault(VaultError::Locked));
        }
        let boot = self.core.boot.lock().unwrap();
        if !matches!(boot.state, Boot::Ready) || matches!(boot.restore, Restore::Staging | Restore::Pending) {
            return Err(BackendError::Unavailable);
        }
        Ok(())
    }

    pub(crate) fn check_root(&self, root: [u8; 16]) -> BResult<()> {
        self.check()?;
        if self.core.lock.lock().unwrap().root != Some(root) {
            return Err(BackendError::Vault(VaultError::Mismatch));
        }
        Ok(())
    }

    pub(crate) async fn switched(&self, id: [u8; 16]) -> RootChangeOutcome {
        {
            let mut slot = self.core.lock.lock().unwrap();
            slot.root = Some(id);
            slot.pending_root = None;
        }
        self.core.forget_check();
        self.core.cloud_root_changed().await;
        self.core.notify(ModelId::App);
        let saved = self.core.settings.acknowledge(hex(id)).await;
        self.core.notify(ModelId::Settings);
        match saved {
            Ok(()) => RootChangeOutcome::Complete,
            Err(_) => RootChangeOutcome::MarkFailed { root_id: hex(id) },
        }
    }

    pub(crate) fn interrupted(&self) {
        self.core.lock.lock().unwrap().engage();
        if let Some(app) = self.core.app.get().and_then(Weak::upgrade) {
            app.close_restore();
            app.cloud.stop();
        }
        self.core.bench.clear();
        self.core.host_info.lock().unwrap().take();
        self.core.info_version.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.core.notify_many(&[ModelId::Activity, ModelId::Pins]);
        self.core.forget_check();
        self.core.boot.lock().unwrap().state = Boot::NeedsRestart;
        if let Some(app) = self.core.app.get().and_then(Weak::upgrade) {
            app.close_remote_handles();
            app.prompts.cancel_all();
        }
        self.core.notify(ModelId::App);
    }
}

#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct App {
    notices: Mutex<Notices>,
    pub(crate) core: Arc<Core>,
    cloud: Arc<crate::cloud::CloudModel>,
    pub(crate) components: crate::licenses::Components,
    ai: Arc<AiModel>,
    settings: Arc<SettingsModel>,
    activity: Arc<ActivityLog>,
    tray: Arc<Tray>,
    hosts: Arc<Hosts>,
    editor: Arc<Editor>,
    windows_setup: Arc<WindowsSetup>,
    import: Arc<Import>,
    keys: Arc<Keys>,
    rechecks: Arc<Rechecks>,
    prompts: Arc<Prompts>,
    sessions: Arc<Sessions>,
    forwards: Arc<Forwards>,
    pins: Arc<Pins>,
    background: Arc<Background>,
    batches: Arc<Batches>,
    containers: Arc<Containers>,
    bench: Arc<Bench>,
    route: Arc<RouteTest>,
    latency: Arc<Latency>,
    desktops: Arc<Desktops>,
    tunnels: Arc<Tunnels>,
    manage: Arc<ManageModel>,
    pub(crate) library: Arc<Library>,
    plugins: Arc<Plugins>,
    commands: Arc<Commands>,
    costs: Arc<Costs>,
    files: Arc<Files>,
    documents: Arc<Documents>,
    transfers: Arc<Transfers>,
    monitor: Arc<Monitor>,
    processes: Arc<Processes>,
    runtime: Mutex<Option<Runtime>>,
    #[cfg(feature = "mock")]
    pub(crate) mock: std::sync::OnceLock<Arc<crate::backend::mock::MockBackend>>,
}

pub(crate) struct Core {
    pub(crate) history: Mutex<History>,
    pub(crate) bench: crate::bench::BenchData,
    pub(crate) info_version: std::sync::atomic::AtomicU64,
    pub(crate) host_info: Mutex<Option<crate::backend::HostInfo>>,
    pub(crate) app: OnceLock<Weak<App>>,
    costs: OnceLock<Weak<Costs>>,
    pub(crate) backend: Arc<dyn Backend>,
    listener: Arc<dyn Listener>,
    pub(crate) runtime: Handle,
    system: Mutex<SystemInfo>,
    boot: Mutex<BootSlot>,
    flow: Mutex<restore::Flow>,
    lock: Mutex<LockSlot>,
    pub(crate) ops: AsyncMutex<()>,
    commit: Arc<AsyncMutex<()>>,
    pub(crate) settings: Store,
    pub(crate) dns_wake: Arc<tokio::sync::Notify>,
    pub(crate) latency_wake: Arc<tokio::sync::Notify>,
    pub(crate) tunnel_wake: Arc<tokio::sync::Notify>,
    pub(crate) plugin_wake: Arc<tokio::sync::Notify>,
    pub(crate) desktop_wake: watch::Sender<()>,
    pub(crate) cert_watch: Mutex<crate::cert_watch::CertWatch>,
    pub(crate) in_flight: Tracker,
    pub(crate) busy: Arc<Busy>,
    pub(crate) closed: AtomicBool,
}

#[derive(Clone)]
pub(crate) struct Tracker(Arc<watch::Sender<usize>>);

pub(crate) struct Tracked(Arc<watch::Sender<usize>>);

impl Tracker {
    pub(crate) fn track(&self) -> Tracked {
        self.0.send_modify(|n| *n += 1);
        Tracked(self.0.clone())
    }

    #[cfg(test)]
    pub(crate) fn count(&self) -> usize {
        *self.0.borrow()
    }
}

impl Drop for Tracked {
    fn drop(&mut self) {
        self.0.send_modify(|n| *n -= 1);
    }
}

const SHUTDOWN_WAIT: Duration = Duration::from_secs(2);

impl App {
    pub fn lock_epoch(&self) -> u64 {
        self.core.lock.lock().unwrap().generation
    }

    pub async fn unlock_at(&self, epoch: u64, password: Zeroizing<String>) {
        let _ = self
            .exec(|core| async move {
                core.unlock(epoch, password).await;
                Ok(())
            })
            .await;
    }

    pub async fn reset_password_at(&self, epoch: u64, words: Zeroizing<String>, new_password: Zeroizing<String>) {
        let _ = self
            .exec(|core| async move {
                core.reset_password(epoch, words, new_password).await;
                Ok(())
            })
            .await;
    }

    pub async fn recover_at(&self, epoch: u64, words: Zeroizing<String>, password: Option<Zeroizing<String>>) -> Result<(), AppError> {
        let prompts = self.prompts.clone();
        self.boot_action(BootAction::Recover, |core| async move { core.recover(epoch, words, password, prompts).await })
            .await
    }

    pub fn with_backend(backend: Arc<dyn Backend>, listener: Arc<dyn Listener>, runtime: Handle) -> Arc<App> {
        App::build(backend, listener, runtime, None)
    }

    pub(crate) fn build(backend: Arc<dyn Backend>, listener: Arc<dyn Listener>, handle: Handle, runtime: Option<Runtime>) -> Arc<App> {
        let in_flight = Tracker(Arc::new(watch::Sender::new(0)));
        let busy = Arc::new(Busy::default());
        let core = Arc::new(Core {
            history: Mutex::default(),
            bench: Default::default(),
            info_version: Default::default(),
            host_info: Mutex::default(),
            app: OnceLock::new(),
            costs: OnceLock::new(),
            dns_wake: Arc::default(),
            latency_wake: Arc::default(),
            tunnel_wake: Arc::default(),
            plugin_wake: Arc::default(),
            desktop_wake: watch::Sender::default(),
            cert_watch: Mutex::default(),
            settings: Store::new(backend.clone(), &handle, busy.clone()),
            busy,
            closed: AtomicBool::new(false),
            backend,
            listener,
            runtime: handle,
            system: Mutex::new(SystemInfo {
                locale: String::new(),
                preferred_scale: 100,
            }),
            flow: Mutex::default(),
            boot: Mutex::new(BootSlot {
                page: AppPage::Overview,
                navigations: 0,
                restores: 0,
                entered_shell: false,
                shell_generation: None,
                pending: None,
                reserved: false,
                origin: None,
                failure: None,
                started: false,
                generation: 0,
                state: Boot::Starting,
                keystore_waiting: false,
                restore: Restore::Idle,
                cancels: 0,
            }),
            lock: Mutex::new(LockSlot {
                password: Some(false),
                ..LockSlot::default()
            }),
            ops: AsyncMutex::new(()),
            commit: Arc::default(),
            in_flight,
        });
        let forwards = Arc::new(Forwards::new(core.clone()));
        let background = Arc::new(Background::new(core.clone()));
        let pins = Arc::new(Pins::new(core.clone(), background.clone()));
        let recents = Recents::new(core.clone());
        let hosts = Arc::new(Hosts::new(core.clone(), forwards.clone(), background.clone(), recents.clone()));
        let prompts = Arc::new(Prompts::new(
            core.listener.clone(),
            core.in_flight.clone(),
            &core.runtime,
            Arc::downgrade(&hosts),
            Arc::downgrade(&core),
        ));
        let files = Files::new(core.clone(), hosts.clone(), recents);
        let transfers = Transfers::new(core.clone(), files.clone());
        files.attach_transfers(&transfers);
        let documents = Arc::new(Documents::new(core.clone(), hosts.clone(), files.clone()));
        let monitor = Arc::new(Monitor::new(core.clone(), hosts.clone(), prompts.clone()));
        background.attach(&monitor, &hosts);
        let editor = Arc::new(Editor::new(core.clone(), hosts.clone(), prompts.clone(), background.clone()));
        let keys = Arc::new(Keys::new(core.clone(), hosts.clone(), editor.clone(), background.clone()));
        let rechecks = Arc::new(Rechecks::new(core.clone(), keys.clone(), editor.clone(), hosts.clone()));
        let sessions = Arc::new(Sessions::new(
            core.clone(),
            hosts.clone(),
            forwards.clone(),
            files.clone(),
            monitor.clone(),
            rechecks.clone(),
        ));
        files.attach_sessions(&sessions);
        let batches = Arc::new(Batches::new(core.clone(), hosts.clone()));
        let library = Arc::new(Library::new(core.clone(), sessions.clone()));
        let manage = Arc::new(ManageModel::new(core.clone(), hosts.clone(), monitor.clone(), library.clone()));
        let plugins = Arc::new(Plugins::new(core.clone(), hosts.clone(), monitor.clone(), manage.clone(), library.clone()));
        let tunnels = Arc::new(Tunnels::new(core.clone(), hosts.clone(), monitor.clone(), manage.clone()));
        let app = Arc::new(App {
            notices: Mutex::default(),
            cloud: Arc::new(crate::cloud::CloudModel::new(core.clone())),
            components: Default::default(),
            tray: Arc::new(Tray {
                quit: Default::default(),
                batches: batches.clone(),
                core: core.clone(),
                sessions: sessions.clone(),
                forwards: forwards.clone(),
                transfers: transfers.clone(),
                documents: documents.clone(),
                monitor: monitor.clone(),
                pins: pins.clone(),
                tunnels: tunnels.clone(),
            }),
            pins,
            background: background.clone(),
            activity: Arc::new(ActivityLog { core: core.clone() }),
            ai: Arc::new(AiModel::new(core.clone(), hosts.clone())),
            settings: Arc::new(SettingsModel::new(core.clone(), sessions.clone(), monitor.clone(), background)),
            windows_setup: Arc::new(WindowsSetup::new(core.clone(), hosts.clone(), keys.clone(), prompts.clone())),
            keys,
            rechecks,
            editor,
            import: Arc::new(Import::new(core.clone(), hosts.clone())),
            batches,
            bench: Arc::new(Bench::new(core.clone(), hosts.clone(), monitor.clone())),
            route: Arc::new(RouteTest::new(core.clone(), hosts.clone(), forwards.clone(), monitor.clone())),
            latency: Arc::new(Latency::new(core.clone(), hosts.clone(), monitor.clone())),
            desktops: Arc::new(Desktops::new(core.clone(), hosts.clone(), monitor.clone())),
            tunnels,
            manage,
            containers: Arc::new(Containers::new(core.clone(), hosts.clone(), sessions.clone(), monitor.clone())),
            library,
            plugins,
            commands: Arc::new(Commands::new(core.clone(), sessions.clone())),
            costs: Arc::new(Costs::new(core.clone(), hosts.clone())),
            prompts,
            sessions,
            forwards,
            files,
            documents,
            transfers,
            processes: Arc::new(Processes::new(core.clone(), monitor.clone())),
            monitor,
            hosts,
            core,
            runtime: Mutex::new(runtime),
            #[cfg(feature = "mock")]
            mock: std::sync::OnceLock::new(),
        });
        crate::cert_watch::start(&app.core, &app.monitor, &app.hosts);
        app.latency.start();
        app.desktops.start();
        app.tunnels.start_polling();
        app.plugins.start();
        app.costs.start();
        app.manage.start_dns();
        app.core.app.set(Arc::downgrade(&app)).unwrap();
        let _ = app.core.costs.set(Arc::downgrade(&app.costs));
        app
    }

    fn snapshot(&self, slot: &BootSlot) -> AppSnapshot {
        let lang = i18n::current();
        let restore_pending = matches!(slot.restore, Restore::Pending);
        let boot = slot.state.view(&lang);
        let origin = slot.origin.as_ref().map(|state| state.view(&lang));
        let (lock, lock_generation) = self.core.lock_view(&lang);
        let welcome = !self.core.settings.welcome_done();
        let screen = if slot.keystore_waiting {
            BootScreen::KeyStoreWaiting
        } else {
            BootScreen::resolve(
                &boot,
                welcome,
                lock.locked,
                restore_pending,
                slot.pending,
                origin.as_ref(),
                slot.failure.as_ref(),
            )
        };
        AppSnapshot {
            page: slot.page,
            screen,
            pending: slot.pending,
            origin,
            failure: slot.failure.clone(),
            lock_generation,
            restores: slot.restores,
            boot,
            welcome,
            lock,
            restore_pending,
        }
    }

    fn close_remote_handles(&self) {
        self.batches.clear();
        self.containers.clear();
        self.bench.close();
        self.route.quit();
        self.latency.close();
        self.desktops.close();
        self.tunnels.stop();
        self.plugins.stop();
        self.manage.unwatch();
        self.background.close();
        self.transfers.close_all();
        self.processes.close();
        self.monitor.close();
        self.rechecks.cancel();
        self.sessions.close_all();
        self.forwards.close_all();
    }

    pub(crate) fn owned(backend: impl FnOnce(Handle) -> Arc<dyn Backend>, listener: Arc<dyn Listener>) -> Arc<App> {
        let runtime = Builder::new_multi_thread().worker_threads(2).enable_all().build().expect("build tokio runtime");
        let handle = runtime.handle().clone();
        App::build(backend(handle.clone()), listener, handle, Some(runtime))
    }

    async fn exec<T, F>(&self, work: impl FnOnce(Arc<Core>) -> F) -> Result<T, AppError>
    where
        T: Send + 'static,
        F: Future<Output = Result<T, AppError>> + Send + 'static,
    {
        self.core.exec(work(self.core.clone())).await
    }

    #[cfg(test)]
    pub(crate) async fn settled(&self) {
        let _ = self.core.in_flight.0.subscribe().wait_for(|n| *n == 0).await;
    }
}

impl Drop for App {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl App {
    #[cfg_attr(feature = "uniffi", uniffi::constructor)]
    pub fn new(development: bool, home: String, agents: String, listener: Arc<dyn Listener>) -> Arc<App> {
        App::owned(|runtime| RealBackend::system(development, home.into(), real::agents(agents), runtime), listener)
    }

    pub fn start(&self, system: SystemInfo) {
        let generation = {
            let mut slot = self.core.boot.lock().unwrap();
            if slot.started || self.core.closed.load(Ordering::SeqCst) {
                return;
            }
            slot.started = true;
            slot.generation += 1;
            slot.generation
        };
        *self.core.system.lock().unwrap() = system;
        if !self.core.settings.loaded() {
            self.core.speak(|| {
                i18n::set_language(&LanguageChoice::System, &self.core.locale());
            });
        }
        let (core, prompts) = (self.core.clone(), self.prompts.clone());
        drop(self.core.spawn(async move { core.boot(generation, prompts).await }));
    }

    pub fn state(&self) -> AppSnapshot {
        self.snapshot(&self.core.boot.lock().unwrap())
    }

    pub fn cloud(&self) -> Arc<crate::cloud::CloudModel> {
        self.cloud.clone()
    }

    pub fn ai(&self) -> Arc<AiModel> {
        self.ai.clone()
    }

    pub fn settings(&self) -> Arc<SettingsModel> {
        self.settings.clone()
    }

    pub async fn open_host(&self, id: String) -> Result<HostOpen, AppError> {
        if self.hosts.requires_edit(id.clone()) {
            self.editor.open(Some(id), None).await?;
            return Ok(HostOpen::Editing);
        }
        let session = self.sessions.connect(id);
        let tab = self.sessions.tab_for(&session).ok_or_else(|| failed(&BackendError::Unavailable))?;
        self.navigate(AppPage::Terminal);
        Ok(HostOpen::Connected { tab })
    }

    pub fn focus_host(&self, id: String) -> bool {
        let Some(session) = self.sessions.connected_host(&id) else { return false };
        self.review_host_key(session);
        true
    }

    /// Shows the session of the host as it is, also one that failed or is not connected yet. False if there is none.
    pub fn show_terminal(&self, id: String) -> bool {
        let Some(session) = self.sessions.host_session(&id) else { return false };
        self.review_host_key(session);
        true
    }

    pub fn review_host_key(&self, session: String) {
        self.sessions.focus(session);
        self.navigate(AppPage::Terminal);
    }

    pub fn disconnect_host(&self, id: String) {
        let Ok(id) = uuid::Uuid::parse_str(&id) else { return };
        self.sessions.disconnect_host(id);
        self.background.stop(id);
    }

    pub fn global_search(&self, query: String, current: Option<String>) -> Vec<crate::hosts::SearchResult> {
        let (latency, warnings) = self.monitor.search_readings();
        let hosts = self.hosts.global_matches(&query, current, latency, warnings);
        crate::hosts::merge_search_results(
            hosts,
            self.files.search(query.clone()),
            self.commands.search(query.clone()),
            self.containers.search(query),
        )
    }

    pub fn hosts(&self) -> Arc<Hosts> {
        self.hosts.clone()
    }

    pub fn editor(&self) -> Arc<Editor> {
        self.editor.clone()
    }

    pub fn windows_setup(&self) -> Arc<WindowsSetup> {
        self.windows_setup.clone()
    }

    pub fn import(&self) -> Arc<Import> {
        self.import.clone()
    }

    pub fn keys(&self) -> Arc<Keys> {
        self.keys.clone()
    }

    pub fn prompts(&self) -> Arc<Prompts> {
        self.prompts.clone()
    }

    pub fn sessions(&self) -> Arc<Sessions> {
        self.sessions.clone()
    }

    pub fn pins(&self) -> Arc<Pins> {
        self.pins.clone()
    }

    pub fn background(&self) -> Arc<Background> {
        self.background.clone()
    }

    pub fn forwards(&self) -> Arc<Forwards> {
        self.forwards.clone()
    }

    pub fn cert_alerts(&self) -> Vec<CertAlert> {
        self.core.snapshot(|| self.core.cert_watch.lock().unwrap().alerts(), Vec::clear)
    }

    pub fn manage(&self) -> Arc<ManageModel> {
        self.manage.clone()
    }

    pub fn containers(&self) -> Arc<Containers> {
        self.containers.clone()
    }

    pub fn batches(&self) -> Arc<Batches> {
        self.batches.clone()
    }

    pub fn commands(&self) -> Arc<Commands> {
        self.commands.clone()
    }

    pub fn costs(&self) -> Arc<Costs> {
        self.costs.clone()
    }

    pub fn files(&self) -> Arc<Files> {
        self.files.clone()
    }

    pub fn documents(&self) -> Arc<Documents> {
        self.documents.clone()
    }

    pub fn transfers(&self) -> Arc<Transfers> {
        self.transfers.clone()
    }

    pub fn bench(&self) -> Arc<Bench> {
        self.bench.clone()
    }

    pub fn route(&self) -> Arc<RouteTest> {
        self.route.clone()
    }

    pub fn latency(&self) -> Arc<Latency> {
        self.latency.clone()
    }

    pub fn desktops(&self) -> Arc<Desktops> {
        self.desktops.clone()
    }

    pub fn tunnels(&self) -> Arc<Tunnels> {
        self.tunnels.clone()
    }

    pub fn plugins(&self) -> Arc<Plugins> {
        self.plugins.clone()
    }

    /// Has the management page of this host open with the page of the plugin. The client follows the jump.
    pub fn open_host_plugin(&self, host: String, id: String) -> Option<ManageJump> {
        let host = uuid::Uuid::parse_str(&host).ok()?;
        self.manage.aim(host, Goal::Plugin(id));
        Some(ManageJump {
            connection: host.to_string(),
            section: ManageSection::Plugins,
        })
    }

    /// Opens the plugins page to install on this host.
    pub fn open_plugins(&self, host: String) {
        if let Ok(host) = uuid::Uuid::parse_str(&host) {
            self.plugins.come_from(host);
        }
        self.navigate(AppPage::Plugins);
    }

    pub fn monitor(&self) -> Arc<Monitor> {
        self.monitor.clone()
    }

    pub fn tray(&self) -> Arc<Tray> {
        self.tray.clone()
    }

    pub fn activity(&self) -> Arc<ActivityLog> {
        self.activity.clone()
    }

    pub fn processes(&self) -> Arc<Processes> {
        self.processes.clone()
    }

    pub fn shutdown(&self) {
        if self.core.closed.swap(true, Ordering::SeqCst) {
            return;
        }
        let deadline = Instant::now() + SHUTDOWN_WAIT;
        self.close_restore();
        self.cloud.stop();
        self.core.settings.close();
        self.keys.change_root_cancel();
        self.close_remote_handles();
        self.prompts.close();
        self.editor.close();
        self.windows_setup.close();
        self.core.busy.wait(deadline);
        self.import.shutdown();
        self.sessions.publish_counts();
        self.core.backend.release();
        if let Some(runtime) = self.runtime.lock().unwrap().take() {
            runtime.shutdown_background();
        }
        rokan_core::diag::flush();
    }

    pub async fn retry(&self) -> Result<(), AppError> {
        let prompts = self.prompts.clone();
        self.boot_action(BootAction::Retry, |core| async move { core.retry(prompts).await }).await
    }

    pub async fn confirm_reset(&self, password: Option<String>) -> Result<(), AppError> {
        let (prompts, password) = (self.prompts.clone(), password.map(Zeroizing::new));
        self.boot_action(BootAction::Reset, |core| async move { core.confirm_reset(password, prompts).await })
            .await
    }

    pub async fn create_vault(&self, password: String) -> Result<(), AppError> {
        let (prompts, password) = (self.prompts.clone(), Zeroizing::new(password));
        self.boot_action(BootAction::Create, |core| async move { core.create_vault(password, prompts).await })
            .await
    }

    pub async fn finish_welcome(&self) -> Result<(), AppError> {
        self.boot_action(BootAction::FinishWelcome, |core| async move { core.finish_welcome().await })
            .await
    }

    pub async fn lock(&self) {
        let manage = self.manage.clone();
        let (route, latency, tunnels) = (self.route.clone(), self.latency.clone(), self.tunnels.clone());
        let plugins = self.plugins.clone();
        let containers = self.containers.clone();
        let batches = self.batches.clone();
        let (commands, editor, import, files) = (self.commands.clone(), self.editor.clone(), self.import.clone(), self.files.clone());
        let documents = self.documents.clone();
        let costs = self.costs.clone();
        let windows_setup = self.windows_setup.clone();
        let (prompts, sessions, rechecks) = (self.prompts.clone(), self.sessions.clone(), self.rechecks.clone());
        let clear = move || {
            rechecks.cancel();
            batches.clear();
            containers.clear();
            route.close();
            latency.close();
            tunnels.stop();
            plugins.stop();
            manage.unwatch();
            manage.forget_all_plugins();
            commands.forget();
            costs.forget();
            files.forget_recent();
            documents.redraw();
            editor.close();
            windows_setup.close();
            import.forget();
            prompts.cancel_all();
        };
        let _ = self
            .exec(|core| async move {
                core.lock(&sessions, clear).await;
                Ok(())
            })
            .await;
    }

    pub async fn unlock(&self, password: String) {
        self.unlock_at(self.lock_epoch(), Zeroizing::new(password)).await;
    }

    pub async fn unlock_recovery(&self, words: String) -> Result<(), AppError> {
        let epoch = self.lock_epoch();
        let words = Zeroizing::new(words);
        self.exec(|core| async move {
            let _ops = core.ops.lock().await;
            let generation = core.attempt(epoch, false).ok_or_else(locked)?;
            let result = match core.backend.unlock_recovery(words).await {
                Ok(root) => core.install(generation, root).await,
                Err(e) => Err(e),
            };
            let answer = result.as_ref().map(|_| ()).map_err(failed);
            core.attempted(result, false);
            answer
        })
        .await
    }

    pub async fn reset_password(&self, words: String, new_password: String) {
        self.reset_password_at(self.lock_epoch(), Zeroizing::new(words), Zeroizing::new(new_password))
            .await;
    }

    pub async fn set_password(&self, current: Option<String>, new_password: String) -> Result<(), AppError> {
        let (current, new_password) = (current.map(Zeroizing::new), Zeroizing::new(new_password));
        self.exec(|core| async move { core.set_password(current, new_password).await }).await
    }

    pub async fn remove_password(&self, current: String) -> Result<(), AppError> {
        let current = Zeroizing::new(current);
        self.exec(|core| async move { core.remove_password(current).await }).await
    }

    pub async fn recovery_words(&self, password: Option<String>) -> Result<RecoveryKey, AppError> {
        let password = password.map(Zeroizing::new);
        self.exec(|core| async move { core.recovery_words(password).await }).await
    }

    pub async fn recover(&self, words: String, password: Option<String>) -> Result<(), AppError> {
        self.recover_at(self.lock_epoch(), Zeroizing::new(words), password.map(Zeroizing::new)).await
    }

    pub async fn export_backup(&self, path: String, password: Option<String>) -> Result<(), AppError> {
        let password = password.map(Zeroizing::new);
        self.exec(|core| async move { core.export_backup(path, password).await }).await
    }

    pub async fn inspect_backup(&self, path: String, password: Option<String>, words: Option<String>) -> Result<Inspected, AppError> {
        let (password, words) = (password.map(Zeroizing::new), words.map(Zeroizing::new));
        self.exec(|core| async move { core.inspect_backup(path, password, words).await }).await
    }

    pub fn restore_record(&self) -> Option<RestoreRecord> {
        self.core.restore_record()
    }

    pub fn dismiss_restore_record(&self) -> Result<(), AppError> {
        self.core.admit_unlocked()?;
        self.core.dismiss_restore_record()
    }

    pub async fn undo_restore(&self) -> Result<Inspected, AppError> {
        let path = self
            .restore_record()
            .and_then(|r| r.undo)
            .ok_or_else(|| app_error(&Text::new("error-restore-stale")))?;
        self.inspect_backup(path, None, None).await
    }

    pub async fn paused_key_count(&self) -> Result<u32, AppError> {
        Ok(self.ai.keys().await?.iter().filter(|k| k.paused && k.revoked_at.is_none()).count() as u32)
    }
    pub async fn resume_keys(&self, ids: Vec<String>) -> Result<(), AppError> {
        self.ai.resume_keys(Some(ids)).await
    }
    pub async fn resume_all_keys(&self) -> Result<(), AppError> {
        self.ai.resume_keys(None).await
    }

    pub async fn restore_backup(&self, token: u64) -> Result<(), AppError> {
        self.exec(|core| async move { core.restore_backup(token, None).await }).await
    }

    pub async fn cancel_restore(&self) -> Result<(), AppError> {
        self.exec(|core| async move { core.cancel_restore().await }).await
    }
}

impl Core {
    pub(crate) fn spawn<F: Future<Output: Send + 'static> + Send + 'static>(&self, work: F) -> tokio::task::JoinHandle<F::Output> {
        let tracked = self.in_flight.track();
        self.runtime.spawn(async move {
            let _tracked = tracked;
            work.await
        })
    }

    pub(crate) async fn exec<T: Send + 'static>(self: &Arc<Self>, work: impl Future<Output = Result<T, AppError>> + Send + 'static) -> Result<T, AppError> {
        self.admit()?;
        self.spawn(work).await.unwrap_or_else(|_| Err(failed(&BackendError::Unavailable)))
    }

    pub(crate) fn cloud_ready(&self) -> bool {
        matches!(self.boot.lock().unwrap().state, Boot::Ready | Boot::RootMissing { .. })
    }

    pub(crate) fn admit(&self) -> Result<(), AppError> {
        if matches!(self.boot.lock().unwrap().state, Boot::NeedsRestart) {
            return Err(failed(&BackendError::Vault(VaultError::RootChangeInterrupted)));
        }
        match self.closed.load(Ordering::SeqCst) {
            true => Err(failed(&BackendError::Unavailable)),
            false => Ok(()),
        }
    }

    pub(crate) fn notify_only(&self, model: ModelId) {
        self.listener.changed(model);
    }

    pub(crate) fn speak(&self, choose: impl FnOnce()) {
        let before = i18n::current_tag();
        choose();
        if i18n::current_tag() != before {
            self.notify_many(&crate::settings::MODELS);
        }
    }

    pub(crate) fn notify(&self, model: ModelId) {
        self.notify_many(&[model]);
    }

    pub(crate) fn notify_many(&self, models: &[ModelId]) {
        if models.contains(&ModelId::Monitor) || models.contains(&ModelId::App) {
            self.dns_wake.notify_one()
        }
        if models.iter().any(|model| matches!(model, ModelId::Monitor | ModelId::Sessions | ModelId::Pins)) {
            self.latency_wake.notify_one();
        }
        if models.iter().any(|model| {
            matches!(
                model,
                ModelId::Monitor | ModelId::App | ModelId::Hosts | ModelId::Sessions | ModelId::Pins | ModelId::Settings
            )
        }) {
            self.desktop_wake.send_replace(());
        }
        if models.iter().any(|model| matches!(model, ModelId::Manage | ModelId::App)) {
            self.tunnel_wake.notify_one();
        }
        if models
            .iter()
            .any(|model| matches!(model, ModelId::Monitor | ModelId::App | ModelId::Hosts | ModelId::Manage))
        {
            self.plugin_wake.notify_one();
        }
        let mut models = models.to_vec();
        if models.iter().any(|model| matches!(model, ModelId::Hosts | ModelId::Settings))
            && let Some(costs) = self.costs.get().and_then(Weak::upgrade)
        {
            let mut more = costs.refresh();
            more.retain(|model| !models.contains(model));
            models.append(&mut more);
        }
        let mut tray = false;
        for model in models {
            tray |= matches!(
                model,
                ModelId::App
                    | ModelId::Sessions
                    | ModelId::Hosts
                    | ModelId::Forwards
                    | ModelId::Transfers
                    | ModelId::Documents
                    | ModelId::Batch
                    | ModelId::Monitor
                    | ModelId::Pins
                    | ModelId::Tunnels
                    | ModelId::Tray
            );
            if model != ModelId::Tray {
                self.listener.changed(model);
            }
        }
        if tray {
            self.listener.changed(ModelId::Tray);
        }
    }

    pub(crate) fn clipboard(&self, session: String, generation: u64, text: String) {
        self.listener.clipboard(session, generation, text);
    }

    pub(crate) fn locale(&self) -> String {
        self.system.lock().unwrap().locale.clone()
    }
}

#[cfg(feature = "mock")]
#[cfg_attr(feature = "uniffi", uniffi::export)]
impl App {
    #[cfg_attr(feature = "uniffi", uniffi::constructor)]
    pub fn isolated(data_dir: String, home: String, agents: String, listener: Arc<dyn Listener>) -> Arc<App> {
        use crate::backend::real::{RealConfig, local_user};
        let config = RealConfig {
            tools_endpoint: std::path::Path::new(&data_dir).join("tools.sock"),
            data_dir: data_dir.into(),
            home: home.into(),
            agents: real::agents(agents),
            keystore: Ok(Arc::new(rokan_core::keystore::MemoryKeyStore::new())),
            restore_item: Ok(Arc::new(rokan_core::keystore::MemoryKeyStore::new())),
            local_user: local_user(),
            shell: "/bin/sh".into(),
            shell_args: Vec::new(),
        };
        App::owned(|runtime| RealBackend::new(config, runtime), listener)
    }
}

pub(crate) fn hex(id: [u8; 16]) -> String {
    id.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub(crate) fn locked() -> AppError {
    app_error(&Text::new("error-locked"))
}

pub(crate) fn failed(e: &BackendError) -> AppError {
    if let BackendError::Unapproved { group, .. } = e {
        return AppError::Unapproved {
            message: error_text(e).render(&i18n::current()),
            group: group.to_string(),
        };
    }
    app_error(&error_text(e))
}

pub(crate) fn app_error(text: &Text) -> AppError {
    log::error!(target: "ui.error", "key={}", text.id);
    let message = text.render(&i18n::current());
    if let Some(field) = ForwardField::for_error(text.id) {
        return AppError::ForwardField { message, field };
    }
    match crate::cloud::CloudAction::for_error(text.id) {
        Some(action) => AppError::Cloud { message, action },
        None => AppError::Failed { message },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::BackendError;
    use crate::backend::mock::{MockBackend, MockScenario, method};
    use crate::testing::{Recorder, make, settle, start, system};
    use rokan_core::datadir::DataDirError;
    use std::sync::mpsc::{RecvTimeoutError, channel};
    use std::time::Duration;

    fn count(mock: &MockBackend, op: &str) -> usize {
        mock.calls().iter().filter(|call| *call == op).count()
    }

    #[tokio::test]
    async fn retry_keeps_the_original_problem_and_rejects_overlap() {
        for scenario in [MockScenario::KeyStoreDenied, MockScenario::KeyStoreUnavailable] {
            let (app, mock, rec) = make(scenario).await;
            rec.reenter(&app);
            let origin = app.state().boot;
            assert!(app.begin_boot(BootAction::Retry));
            assert!(!app.begin_boot(BootAction::Retry));
            app.cancel_reset();
            assert_eq!(app.state().pending, Some(BootAction::Retry));
            let gate = mock.gate(method::LOCK_DATA_DIR, 2);
            let retry = tokio::spawn({
                let app = app.clone();
                async move { app.retry().await }
            });
            gate.entered().await;
            let state = app.state();
            assert_eq!(state.boot, BootState::Starting);
            assert_eq!(state.pending, Some(BootAction::Retry));
            assert_eq!(state.origin, Some(origin.clone()));
            assert_eq!(state.screen, BootScreen::Problem(origin));
            assert!(app.retry().await.is_err());
            assert_eq!(app.state(), state);
            gate.release();
            let error = retry.await.unwrap().unwrap_err();
            assert_eq!(app.state().pending, None);
            assert_eq!(
                app.state().failure,
                Some(BootFailure {
                    action: BootAction::Retry,
                    message: error.to_string()
                })
            );
            assert_eq!(count(&mock, method::LOCK_DATA_DIR), 2);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn only_a_long_keychain_read_leaves_the_starting_screen() {
        let begin = |mock: &Arc<MockBackend>| {
            let rec = Arc::new(Recorder::default());
            let app = App::with_backend(mock.clone(), rec.clone(), Handle::current());
            rec.reenter(&app);
            app.start(system("en-US"));
            (app, rec)
        };
        for op in [method::FINISH_RESTORE, method::OPEN_VAULT] {
            let mock = MockBackend::new(MockScenario::FirstRun);
            let gate = mock.gate(op, 1);
            let (app, rec) = begin(&mock);
            gate.entered().await;
            tokio::time::sleep(Duration::from_secs(5)).await;
            assert_eq!(app.state().screen, BootScreen::Starting, "{op}");
            mock.keystore_reading(true);
            tokio::time::sleep(Duration::from_millis(400)).await;
            mock.keystore_reading(false);
            tokio::time::sleep(Duration::from_millis(1)).await;
            mock.keystore_reading(true);
            tokio::time::sleep(Duration::from_millis(400)).await;
            mock.keystore_reading(false);
            gate.release();
            settle(&app).await;
            assert_eq!(app.state().boot, BootState::Ready, "{op}");
            assert!(rec.seen().iter().all(|s| s.screen != BootScreen::KeyStoreWaiting), "{op}");
        }
        let (app, _rec) = begin(&MockBackend::new(MockScenario::KeyStoreWaiting));
        tokio::time::sleep(Duration::from_millis(400)).await;
        assert_eq!(app.state().screen, BootScreen::Starting);
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(app.state().screen, BootScreen::KeyStoreWaiting);
    }

    #[tokio::test(start_paused = true)]
    async fn an_answered_keychain_prompt_does_not_bring_the_old_denial_back() {
        for allowed in [true, false] {
            let (app, mock, _) = make(MockScenario::KeyStoreDenied).await;
            let gate = mock.gate(method::OPEN_VAULT, 2);
            let retry = tokio::spawn({
                let app = app.clone();
                async move { app.retry().await }
            });
            gate.entered().await;
            mock.keystore_reading(true);
            tokio::time::sleep(Duration::from_secs(1)).await;
            assert_eq!(app.state().screen, BootScreen::KeyStoreWaiting);
            if allowed {
                mock.set_keystore_available(true);
            }
            mock.keystore_reading(false);
            tokio::time::sleep(Duration::from_millis(1)).await;
            assert_eq!(app.state().screen, BootScreen::Starting);
            gate.release();
            assert_eq!(retry.await.unwrap().is_ok(), allowed);
            let denied = matches!(app.state().screen, BootScreen::Problem(BootState::KeyStoreDenied { .. }));
            assert_eq!(denied, !allowed);
        }
    }

    #[tokio::test]
    async fn welcome_waits_for_a_successful_save() {
        let (app, mock, _) = make(MockScenario::FirstRun).await;
        mock.fail_next(method::SAVE_SETTINGS, BackendError::Unavailable);
        let gate = mock.gate(method::SAVE_SETTINGS, 1);
        let saving = tokio::spawn({
            let app = app.clone();
            async move { app.finish_welcome().await }
        });
        gate.entered().await;
        assert!(!app.state().welcome);
        assert_eq!(app.state().pending, Some(BootAction::FinishWelcome));
        assert_eq!(app.state().screen, BootScreen::Welcome);
        gate.release();
        let error = saving.await.unwrap().unwrap_err();
        assert_eq!(
            app.state().failure,
            Some(BootFailure {
                action: BootAction::FinishWelcome,
                message: error.to_string()
            })
        );
        assert_eq!(app.state().screen, BootScreen::Welcome);
        app.enter_shell();
        settle(&app).await;
        assert_eq!(count(&mock, method::COMMANDS), 0);
        assert_eq!(app.state().pending, None);
        app.finish_welcome().await.unwrap();
        assert_eq!(app.state().failure, None);
        assert_eq!(app.state().screen, BootScreen::Shell);
    }

    #[tokio::test]
    async fn shell_entry_restores_once_and_respects_intervening_navigation() {
        use crate::backend::mock::SHOWCASE_HOSTS;
        use crate::sessions::SessionTarget;
        use AppPage::*;
        let ids = [SHOWCASE_HOSTS[0].to_string(), SHOWCASE_HOSTS[1].to_string()];
        for (restore, pages, expected) in [
            (false, &[][..], Overview),
            (true, &[], Terminal),
            (true, &[Overview], Overview),
            (true, &[Settings, Overview], Overview),
        ] {
            let mock = MockBackend::new(MockScenario::Showcase);
            mock.set_settings(Some(
                serde_json::to_vec(&serde_json::json!({
                    "format": 1, "welcome_done": false, "restore_connections": restore, "last_connections": ids
                }))
                .unwrap(),
            ));
            let (app, rec) = start(mock.clone(), "en").await;
            app.enter_shell();
            settle(&app).await;
            for op in [
                method::COMMANDS,
                method::RECENT_PATHS,
                method::CONNECTION,
                method::CONNECTIONS,
                method::KEYS,
                method::FORWARDS,
            ] {
                assert_eq!(count(&mock, op), 0, "{op}");
            }
            assert_eq!(app.state().restores, 0);
            app.finish_welcome().await.unwrap();
            let gate = mock.gate(method::CONNECTION, 1);
            app.enter_shell();
            app.enter_shell();
            if restore {
                gate.entered().await;
                assert!(app.sessions.state().tabs.is_empty());
                for &page in pages {
                    let before = rec.changed().len();
                    app.navigate(page);
                    if pages.len() == 1 {
                        assert_eq!(rec.changed().len(), before);
                    } else {
                        assert_eq!(rec.changed()[before..], [ModelId::App]);
                    }
                }
                gate.release();
            }
            settle(&app).await;
            assert_eq!(app.state().page, expected);
            assert_eq!(app.state().restores, 1);
            assert_eq!(app.forwards.state().total, 8);
            assert_eq!(count(&mock, method::COMMANDS), 1);
            assert_eq!(count(&mock, method::RECENT_PATHS), 1);
            assert_eq!(app.sessions.state().tabs.len(), if restore { 2 } else { 0 });
            if restore {
                for (session, id) in app.sessions.state().sessions.iter().zip(&ids) {
                    assert!(matches!(&session.target, SessionTarget::Ssh { connection, .. } if connection == id));
                }
            } else {
                assert_eq!(count(&mock, method::CONNECTION), 0);
            }
            assert_eq!(app.sessions.restore_last().await, 0);
        }
    }

    #[tokio::test]
    async fn saved_pins_start_only_on_first_entry() {
        let mock = MockBackend::new(MockScenario::Showcase);
        let host = crate::backend::mock::SHOWCASE_HOSTS[0];
        mock.set_settings(Some(format!(r#"{{"format":1,"welcome_done":false,"pinned_hosts":["{host}"]}}"#).into_bytes()));
        let (app, _) = start(mock.clone(), "en").await;
        app.enter_shell();
        settle(&app).await;
        assert_eq!(count(&mock, method::START_PIN), 0);
        app.finish_welcome().await.unwrap();
        app.enter_shell();
        settle(&app).await;
        assert_eq!(count(&mock, method::START_PIN), 1);
        app.set_password(None, "pw".into()).await.unwrap();
        app.lock().await;
        app.unlock("pw".into()).await;
        app.enter_shell();
        settle(&app).await;
        assert_eq!(count(&mock, method::START_PIN), 1);
        assert_eq!(app.state().restores, 1);
        assert_eq!(count(&mock, method::COMMANDS), 2);
    }

    #[test]
    fn screen_precedence() {
        use BootScreen::*;
        for (boot, welcome, locked, restore, expected) in [
            (BootState::NeedsRestart, true, true, true, NeedsRestart),
            (BootState::Starting, false, true, false, Starting),
            (BootState::Ready, false, true, false, Locked),
            (BootState::Ready, true, true, true, Locked),
            (BootState::Ready, false, false, true, RestorePending),
            (BootState::Ready, true, false, true, RestorePending),
            (BootState::PasswordNeeded, true, false, false, SetPassword),
            (
                BootState::RootMissing {
                    message: "m".into(),
                    recoverable: false,
                },
                false,
                false,
                true,
                RestorePending,
            ),
        ] {
            assert_eq!(BootScreen::resolve(&boot, welcome, locked, restore, None, None, None), expected);
        }
        assert_eq!(
            BootScreen::resolve(&BootState::Ready, true, true, false, Some(BootAction::FinishWelcome), None, None),
            Locked
        );
    }

    fn ready(welcome: bool, origin: Option<BootState>) -> AppSnapshot {
        AppSnapshot {
            boot: BootState::Ready,
            screen: if welcome { BootScreen::Welcome } else { BootScreen::Shell },
            page: AppPage::Overview,
            pending: None,
            origin,
            failure: None,
            lock_generation: 0,
            restores: 0,
            welcome,
            lock: LockView {
                locked: false,
                password: false,
                password_unknown: false,
                password_only: false,
                password_note: None,
                unlocking: false,
                waiting: false,
                error: None,
            },
            restore_pending: false,
        }
    }

    #[tokio::test]
    async fn boot_ready_and_welcome() {
        let (populated, _, _) = make(MockScenario::Populated { connections: 3, groups: 1 }).await;
        assert_eq!(populated.state(), ready(false, None));
        let (app, mock, _rec) = make(MockScenario::FirstRun).await;
        assert_eq!(app.state(), ready(true, None));
        app.finish_welcome().await.unwrap();
        assert_eq!(app.state(), ready(false, Some(BootState::Ready)));
        let saved = String::from_utf8(mock.settings().unwrap()).unwrap();
        assert!(saved.contains(r#""welcome_done":true"#), "{saved}");
        app.start(system("en-US"));
        settle(&app).await;
        assert_eq!(count(&mock, method::LOCK_DATA_DIR), 1);
        assert!(app.retry().await.is_err());
        assert!(app.confirm_reset(None).await.is_err());
    }

    #[tokio::test]
    async fn boot_keystore_denied_can_retry() {
        let (app, mock, _rec) = make(MockScenario::KeyStoreDenied).await;
        let BootState::KeyStoreDenied { message } = app.state().boot else {
            panic!("{:?}", app.state());
        };
        assert!(!message.is_empty());
        assert_eq!(app.retry().await, Err(AppError::Failed { message }));
        assert!(matches!(app.state().boot, BootState::KeyStoreDenied { .. }));
        mock.set_keystore_available(true);
        app.retry().await.unwrap();
        assert_eq!(app.state().boot, BootState::Ready);
    }

    #[tokio::test]
    async fn boot_failures() {
        let (app, mock, _rec) = make(MockScenario::KeyStoreUnavailable).await;
        let BootState::KeyStoreUnavailable { message, code } = app.state().boot else {
            panic!("{:?}", app.state());
        };
        assert!(!message.is_empty());
        assert_eq!(code.as_deref(), Some("errSecNotAvailable (-25291)"));
        assert_eq!(app.retry().await, Err(AppError::Failed { message: message.clone() }));
        assert_eq!(app.state().boot, BootState::KeyStoreUnavailable { message, code });
        mock.set_keystore_available(true);
        app.retry().await.unwrap();
        assert_eq!(app.state().boot, BootState::Ready);
        assert_eq!(count(&mock, method::LOCK_DATA_DIR), 3);
        assert_eq!(count(&mock, method::LOAD_SETTINGS), 1);

        let mock = MockBackend::new(MockScenario::FirstRun);
        let seeded = br#"{"format":1,"ui_scale":120,"welcome_done":true}"#.to_vec();
        mock.set_settings(Some(seeded.clone()));
        mock.fail_next(method::LOCK_DATA_DIR, BackendError::DataDir(DataDirError::Locked));
        let (app, _rec) = start(mock.clone(), "en-US").await;
        assert_eq!(app.state().boot, BootState::DataDirInUse);
        assert_eq!(mock.calls(), [method::LOCK_DATA_DIR]);
        assert!(app.finish_welcome().await.is_err());
        mock.fail_next(method::LOCK_DATA_DIR, BackendError::DataDir(DataDirError::Locked));
        assert!(app.retry().await.is_err());
        assert_eq!(app.state().boot, BootState::DataDirInUse);
        app.retry().await.unwrap();
        assert_eq!(
            mock.calls(),
            [
                method::LOCK_DATA_DIR,
                method::LOCK_DATA_DIR,
                method::LOCK_DATA_DIR,
                method::FINISH_RESTORE,
                method::LOAD_SETTINGS,
                method::USER_THEMES,
                method::PLUGIN_FILES,
                method::OPEN_VAULT,
                method::QUICK_COMMANDS,
                method::COSTS
            ]
        );
        assert_eq!(app.state(), ready(false, Some(BootState::DataDirInUse)));
        assert_eq!(mock.settings(), Some(seeded));

        let (app, mock, _rec) = make(MockScenario::RootMissing).await;
        let BootState::RootMissing { message, recoverable: false } = app.state().boot else {
            panic!("{:?}", app.state());
        };
        assert!(!message.is_empty());
        assert!(app.confirm_reset(None).await.is_err());
        assert_eq!(count(&mock, method::RESET_ORPHANED), 0);
        assert_eq!(app.begin_reset(), Some(message));
        assert_eq!(app.state().pending, Some(BootAction::Reset));
        assert_eq!(app.begin_reset(), None);
        assert!(app.retry().await.is_err());
        app.cancel_reset();
        assert_eq!(app.state().pending, None);
        assert!(app.confirm_reset(None).await.is_err());
        assert_eq!(count(&mock, method::RESET_ORPHANED), 0);
        assert!(app.begin_reset().is_some());
        mock.fail_next(method::RESET_ORPHANED, BackendError::Unavailable);
        assert!(app.confirm_reset(None).await.is_err());
        assert!(matches!(app.state().boot, BootState::RootMissing { .. }), "{:?}", app.state());
        assert_eq!(count(&mock, method::LOCK_DATA_DIR), 2);
        assert_eq!(app.state().pending, None);
        assert_eq!(app.state().failure.unwrap().action, BootAction::Reset);
        assert!(matches!(app.state().screen, BootScreen::Problem(BootState::RootMissing { .. })));
        assert!(app.begin_reset().is_some());
        app.confirm_reset(None).await.unwrap();
        assert_eq!(app.state().failure, None);
        assert_eq!(app.state().screen, BootScreen::Welcome);
        assert_eq!(app.state().boot, BootState::Ready);
    }

    #[tokio::test]
    async fn settings_load_before_vault_and_boot_is_serialized() {
        let mock = MockBackend::new(MockScenario::KeyStoreUnavailable);

        mock.set_settings(Some(br#"{"format":1,"language":"en"}"#.to_vec()));

        let gate = mock.gate(method::LOCK_DATA_DIR, 1);
        let rec = Arc::new(Recorder::default());
        let app = App::with_backend(mock.clone(), rec, Handle::current());
        app.start(system("en-US"));
        gate.entered().await;
        assert_eq!(app.state().screen, BootScreen::Starting);
        app.start(system("en-US"));
        assert!(app.retry().await.is_err());
        assert!(app.confirm_reset(None).await.is_err());
        gate.release();
        settle(&app).await;
        assert!(matches!(app.state().boot, BootState::KeyStoreUnavailable { .. }), "{:?}", app.state());

        assert_eq!(app.settings().state().language, LanguageChoice::Tag { tag: "en".into() });
        assert!(app.state().welcome);
        assert!(app.finish_welcome().await.is_err());
        assert_eq!(count(&mock, method::LOAD_SETTINGS), 1);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn shutdown_admits_nothing_and_settles() {
        let (app, mock, _rec) = make(MockScenario::Populated { connections: 1, groups: 0 }).await;
        let id = mock.connections().await.unwrap()[0].id.to_string();
        let (sessions, settings, editor, keys) = (app.sessions(), app.settings(), app.editor(), app.keys());
        editor.open(Some(id.clone()), None).await.unwrap();
        editor.set_password(Some("synthetic-pw-9".into()));
        assert!(editor.state().has_password);

        let gate = mock.gate(method::SAVE_SETTINGS, count(&mock, method::SAVE_SETTINGS) as u32 + 1);
        let write = tokio::spawn({
            let settings = settings.clone();
            async move { settings.set_scrollback(5_000).await }
        });
        gate.entered().await;
        let opener = std::thread::spawn({
            let (sessions, id) = (sessions.clone(), id.clone());
            move || {
                for _ in 0..200 {
                    sessions.connect(id.clone());
                    std::thread::yield_now();
                }
            }
        });
        let releaser = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(100)).await;
            gate.release();
        });
        let shut = std::thread::spawn(move || app.shutdown());
        shut.join().unwrap();
        let saved = String::from_utf8(mock.settings().unwrap_or_default()).unwrap();
        assert!(saved.contains(r#""scrollback":5000"#), "shutdown returned before the admitted write: {saved}");
        opener.join().unwrap();
        releaser.await.unwrap();
        write.await.unwrap().unwrap();

        assert!(sessions.state().sessions.is_empty(), "{:?}", sessions.state());
        assert_eq!(sessions.connect(id.clone()), "");
        let opens = count(&mock, method::OPEN_SSH_TERMINAL);
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(count(&mock, method::OPEN_SSH_TERMINAL), opens);
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while mock.links().iter().any(|link| link.closes() == 0) {
            assert!(std::time::Instant::now() < deadline, "a link opened during shutdown stayed open");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert!(!editor.state().has_password);
        editor.set_password(Some("synthetic-pw-9".into()));
        assert!(!editor.state().has_password);
        assert!(settings.set_scrollback(6_000).await.is_err());
        assert!(editor.open(Some(id), None).await.is_err());
        assert!(keys.reload().await.is_err());
        let calls = mock.calls().len();
        assert!(keys.generate("k".into()).await.is_err());
        assert_eq!(mock.calls().len(), calls);
        assert!(matches!(mock.connections().await, Err(BackendError::Unavailable)));
    }

    #[test]
    fn notify_after_unlock() {
        let (done, finished) = channel();
        let worker = std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
            runtime.block_on(async {
                let mock = MockBackend::new(MockScenario::KeyStoreUnavailable);
                let rec = Arc::new(Recorder::default());
                let app = App::with_backend(mock.clone(), rec.clone(), Handle::current());
                rec.reenter(&app);
                app.start(system("en-US"));
                settle(&app).await;
                mock.set_keystore_available(true);
                app.retry().await.unwrap();
                app.finish_welcome().await.unwrap();
                assert_eq!(rec.seen().last(), Some(&ready(false, Some(BootState::Ready))));
                assert!(rec.clipboard().is_empty());
            });
            done.send(()).unwrap();
        });
        match finished.recv_timeout(Duration::from_secs(2)) {
            Err(RecvTimeoutError::Timeout) => panic!("a listener calling back into the app deadlocked"),
            _ => worker.join().unwrap(),
        }
    }
}
