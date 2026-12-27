//! Production backend for the vault, SSH, local files and PTYs. Run blocking vault operations
//! off the executor. Read all profiles for a bulk edit before writing under the same vault
//! lock. Move the app commit guard into the blocking closure so cancellation cannot release
//! it early. Release the engine commit guard before publishing the switched root and
//! waiting for settings.
//!
//! Check both the resolved export directory and any resolvable target against the data
//! directory. Seal under the vault lock. After unlocking, publish by renaming an exclusively
//! created, synced temporary file beside the target (0600 on Unix).
//!
//! Release closes the listener slot so late binds cannot reinstall a server. Commit key
//! and grant edits before cancelling affected work. Publish skills without replacing an
//! existing name unless approved. Reject SSH config expansion without a local user so
//! `%u` cannot expand to an empty string. CSV and JSON imports are limited to 16 MiB.
//! Guard the PTY inside the blocking task so a cancelled open still shuts down its child.
//! An unreadable bundled agent disables the offer but fails an explicit install.
//!
//! shortcut: Windows files are created with inherited ACLs and restricted right after, a window as short as one call;
//! create them with OwnerOnly security attributes if that window matters.
//! shortcut: Windows identity uses attributes, times and size because volume serial and file index
//! are unstable in std, and file tunnelling can carry a creation time over to a replacement made
//! within 15 s. Switch to the file index once windows_by_handle is stable.

use super::registry::{self, Registries};
use super::{
    AgentFault, AgentInfo, BResult, Backend, BackendError, BoxFuture, CheckedBackup, DesktopLink, DockerFuture, DockerLink, DockerOperation as Operation,
    DockerStream, FileReader, FilesLink, ForwardLink, ImportSource, Inspection, Installed, Keep, KeychainWrite, LIST_LIMIT, LeftPart, LocalEntry, MonitorError,
    MonitorLink, OpenState, PinLink, PluginFile, RestoreStage, SessionEvents, SourceKind, SourceProbe, TerminalLink, ThemeFile, TransferEvents, TransferLink,
};
use super::{ServerError, ServerStatus};
use crate::ai::{EnvSource, InstallResult, SecretGrant, install_cli_at};
use crate::app::{RootAccess, RootChangeOutcome};
use crate::backend::{CountedSecret, EnvRead, GrantedKey, SecretValues};
use crate::costs::lookup::{Fault, Found};
use crate::settings::LocalShell;
use rokan_core::cloud::{self, CloudError};
use rokan_core::collect::desktop::DesktopSettings;
use rokan_core::collect::docker;
use rokan_core::collect::route::{RouteRequest, RouteUpdate};
use rokan_core::collect::{Filesystem, Info, Listing, Past, Reading, Signal, Signalled, System, Target};
use rokan_core::commands::Command;
use rokan_core::connections::{
    ConnectionDraft, ConnectionError, ConnectionProfile, Deployment, Reached, RevokeStatus, SecretChange, VerifyStatus, WriteStatus,
};
use rokan_core::costs::{Cost, CostEntry};
use rokan_core::datadir::{DataDir, DataDirError, SETTINGS_FILE};
use rokan_core::engine::{Engine, EngineError, Stage};
use rokan_core::forwards::{Forward, ForwardDraft};
use rokan_core::groups::Group;
use rokan_core::import::ssh_config::{self, SshEnv};
use rokan_core::import::{Batch, ImportChoices, ImportPreview, ImportReport, file, finalshell, tabular};
use rokan_core::keys::{KeyError, KeyInfo};
use rokan_core::keystore::{KeyStore, KeyStoreError};
use rokan_core::local_fs::rename_durable;
use rokan_core::platform_secrets::SecretDraft;
use rokan_core::recent::RecentPath;
use rokan_core::ssh::{
    AgentArch, AgentError, AgentSystem, AgentTarget, ChannelError, CollectError, Collector, CommandEnd, ConnectionManager, DeployRequest, Endpoint, Entry,
    ExecSpec, Extension, FileError, FileHandle, ForwardChannel, ForwardStats, Guard, Kept, Kind, Leftover, Line, ManagerError, Metadata, Mode, Open,
    OpensshRemoval, OpensshSource, Route, RunningForward, RunningPin, RunningTransfer, Settings, Sftp, SftpError, Shell, Source, SshTerminal, TransferEvent,
    TransferProgress, TransferRequest, Tree, TrialReport, TrustKind, Upload, UserPrompts, remote_tree, remove_tree, replace_file,
};
use rokan_core::ssh::{Docker, ManageFault, Preview, Snapshot};
use rokan_core::vault::backup::{self, BackupError};
use rokan_core::vault::kdf::{RootKey, root_key_id};
use rokan_core::vault::keychain::{Keychain, Prepared, Protection, Unlock};
use rokan_core::vault::open::{OpenOutcome, OrphanedVault, Vault, VaultError, random_uuid};
use rokan_core::vault::password::Params;
use rokan_core::vault::recovery::{self, RecoveryError};
use rokan_core::vault::restore::{self, Checked, Current, STAGE_DIR};
use rokan_core::vault::slots::SlotError;
use rokan_core::{access, audit};
use rokan_https::{Cancel, Client, HttpError, Method, Request};
use rokan_term::session::{OutboundRx, Terminal};
use rokan_tools::{ServerHandle, Tools};
use sha2::{Digest as _, Sha256};
use ssh_key::PublicKey;
use std::env;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Write};
use std::mem;
use std::ops::Range;
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, UNIX_EPOCH};
use tokio::runtime::Handle;
use tokio::sync::watch;
use tokio::time::Instant;
use uuid::Uuid;
use zeroize::Zeroizing;

const SETTINGS_TMP: &str = "settings.json.tmp";
const THEMES: &str = "themes";
const PLUGINS: &str = "plugins";
const CATALOG: &str = "https://dl.rokan.dev/plugins";
const IMPORT_LIMIT: u64 = 16 * 1024 * 1024;
const HOST_OUTPUT: Duration = Duration::from_secs(300);

pub struct RealConfig {
    pub data_dir: PathBuf,
    pub tools_endpoint: PathBuf,
    pub home: PathBuf,
    pub agents: Option<PathBuf>,
    pub keystore: Result<Arc<dyn KeyStore>, KeyStoreError>,
    pub restore_item: Result<Arc<dyn KeyStore>, KeyStoreError>,
    pub local_user: Option<String>,
    pub shell: PathBuf,
    pub shell_args: Vec<String>,
}

#[derive(Default)]
struct Servers {
    port: Option<u16>,
    mcp: Option<ServerHandle>,
    socket: Option<ServerHandle>,
    mcp_error: Option<ServerError>,
    socket_error: Option<ServerError>,
}

pub struct RealBackend {
    tools_endpoint: PathBuf,
    tools: Arc<Tools>,
    servers: Mutex<Option<Servers>>,
    registries: Arc<Registries>,
    me: Weak<RealBackend>,
    engine: Arc<Engine>,
    home: PathBuf,
    agents: Option<PathBuf>,
    keystore: Result<Arc<dyn KeyStore>, KeyStoreError>,
    restore_item: Result<Arc<dyn KeyStore>, KeyStoreError>,
    keystore_reads: watch::Sender<Option<Instant>>,
    local_user: Option<String>,
    shell: PathBuf,
    shell_args: Vec<String>,
}

struct WatchedKeyStore {
    store: Arc<dyn KeyStore>,
    reads: watch::Sender<Option<Instant>>,
}

impl WatchedKeyStore {
    fn read<T>(&self, work: impl FnOnce(&dyn KeyStore) -> T) -> T {
        self.reads.send_replace(Some(Instant::now()));
        let result = work(&*self.store);
        self.reads.send_replace(None);
        result
    }
}

impl KeyStore for WatchedKeyStore {
    fn load(&self) -> Result<Option<Vec<u8>>, KeyStoreError> {
        self.read(|store| store.load())
    }

    fn create(&self, bytes: &[u8]) -> Result<(), KeyStoreError> {
        self.read(|store| store.create(bytes))
    }

    fn replace(&self, expected: &[u8], bytes: &[u8]) -> Result<(), KeyStoreError> {
        self.read(|store| store.replace(expected, bytes))
    }

    fn delete(&self) -> Result<(), KeyStoreError> {
        self.store.delete()
    }

    fn password_only(&self) -> bool {
        self.store.password_only()
    }
}

impl From<EngineError> for BackendError {
    fn from(error: EngineError) -> Self {
        match error {
            EngineError::NeedsRestart => Self::Vault(VaultError::RootChangeInterrupted),
            _ => Self::Unavailable,
        }
    }
}

impl RealBackend {
    pub fn new(config: RealConfig, runtime: Handle) -> Arc<RealBackend> {
        let engine = Engine::new(config.data_dir, runtime.clone());
        let reads = watch::Sender::new(None);
        let watched = |store| -> Arc<dyn KeyStore> { Arc::new(WatchedKeyStore { store, reads: reads.clone() }) };
        Arc::new_cyclic(|me| RealBackend {
            me: me.clone(),
            tools_endpoint: config.tools_endpoint,
            tools: Tools::with_paused_message(engine.clone(), runtime, || crate::i18n::t("error-access-paused")),
            servers: Mutex::new(Some(Servers::default())),
            registries: Arc::new(Registries::new(&engine.data_dir)),
            engine,
            home: config.home,
            agents: config.agents,
            keystore: config.keystore.map(watched),
            restore_item: config.restore_item.map(watched),
            keystore_reads: reads.clone(),
            local_user: config.local_user.filter(|user| !user.is_empty()),
            shell: config.shell,
            shell_args: config.shell_args,
        })
    }

    pub(crate) fn system(development: bool, home: PathBuf, agents: Option<PathBuf>, runtime: Handle) -> Arc<RealBackend> {
        let (data_dir, service) = storage(&home, development);
        let default = rokan_tools_proto::endpoint::default_data_dir(&home, development);
        let [keystore, restore_item] = super::keystore::open(&data_dir, &default, service);
        #[cfg(unix)]
        let (shell, shell_args) = {
            let shell = env::var_os("SHELL").map(PathBuf::from).filter(|shell| shell.is_absolute());
            local_shell(shell.unwrap_or_else(|| "/bin/sh".into()))
        };
        #[cfg(windows)]
        let (shell, shell_args) = system_shell(LocalShell::Auto);
        let config = RealConfig {
            #[cfg(unix)]
            tools_endpoint: data_dir.join("tools.sock"),
            #[cfg(windows)]
            tools_endpoint: rokan_tools_proto::endpoint::pipe_path(development).unwrap_or_default(),
            keystore,
            restore_item,
            data_dir,
            home,
            agents,
            local_user: local_user(),
            shell,
            shell_args,
        };
        RealBackend::new(config, runtime)
    }

    async fn blocking<T: Send + 'static>(&self, work: impl FnOnce() -> BResult<T> + Send + 'static) -> BResult<T> {
        self.engine.blocking(work).await
    }

    fn local_io<T: Send + 'static>(&self, work: impl FnOnce() -> BResult<T> + Send + 'static) -> BoxFuture<'_, BResult<T>> {
        let ready = self.engine.ready().map(drop);
        Box::pin(async move {
            ready?;
            self.blocking(work).await
        })
    }

    async fn agent_binary(&self, target: AgentTarget) -> Result<Vec<u8>, AgentFault> {
        let agents = self.agents.clone();
        self.blocking(move || Ok(executable(agents.as_deref(), target)))
            .await
            .ok()
            .flatten()
            .ok_or(AgentFault::Other)
    }

    fn manager(&self) -> BResult<Arc<ConnectionManager>> {
        Ok(self.engine.ready()?.manager)
    }

    fn managed<T: Send + 'static>(&self, work: impl FnOnce(&ConnectionManager) -> BResult<T> + Send + 'static) -> BoxFuture<'_, BResult<T>> {
        let manager = self.manager();
        Box::pin(async move {
            let manager = manager?;
            self.blocking(move || work(&manager)).await
        })
    }

    fn vault<T: Send + 'static>(&self, work: impl FnOnce(&Vault) -> BResult<T> + Send + 'static) -> BoxFuture<'_, BResult<T>> {
        let vault = self.engine.ready().map(|ready| ready.vault);
        Box::pin(async move {
            let vault = vault?;
            self.blocking(move || work(&vault.lock().unwrap())).await
        })
    }

    fn access<T: Send + 'static>(&self, work: impl FnOnce(&Vault) -> Result<T, VaultError> + Send + 'static) -> BoxFuture<'_, BResult<T>> {
        self.vault(move |v| {
            if v.is_locked() {
                return Err(BackendError::Vault(VaultError::Locked));
            }
            work(v).map_err(BackendError::Vault)
        })
    }

    fn keychain<T: Send + 'static>(&self, work: impl FnOnce(Keychain) -> Result<T, VaultError> + Send + 'static) -> BoxFuture<'_, BResult<T>> {
        let vault = self.engine.ready().map(|ready| ready.vault);
        Box::pin(async move {
            let vault = vault?;
            self.blocking(move || {
                let keychain = vault.lock().unwrap().keychain();
                work(keychain).map_err(BackendError::Vault)
            })
            .await
        })
    }

    fn committed<T: Send + 'static>(&self, work: impl FnOnce(&ConnectionManager) -> BResult<T> + Send + 'static) -> BoxFuture<'_, BResult<T>> {
        let engine = self.engine.clone();
        Box::pin(self.blocking(move || {
            let _commit = engine.commit();
            let manager = engine.ready()?.manager;
            work(&manager)
        }))
    }

    fn restoring<T: Send + 'static>(&self, staging: bool, work: impl FnOnce(&Path, &dyn KeyStore) -> BResult<T> + Send + 'static) -> BoxFuture<'_, BResult<T>> {
        let (engine, item) = (self.engine.clone(), self.restore_item.clone());
        Box::pin(self.blocking(move || {
            let _commit = engine.commit();
            let vault = match engine.ready() {
                Ok(ready) => Some(ready.vault),
                Err(EngineError::Orphaned) => None,
                Err(error) => return Err(error.into()),
            };
            let _vault = vault.as_ref().filter(|_| staging).map(|vault| vault.lock().unwrap());
            work(&engine.data_dir, &*item.map_err(|e| BackendError::Vault(e.into()))?)
        }))
    }

    async fn current(&self) -> BResult<(Current, Option<Keychain>)> {
        if let Ok(vault) = self.engine.ready().map(|ready| ready.vault) {
            return self
                .blocking(move || {
                    let vault = vault.lock().unwrap();
                    Ok((vault.current().map_err(BackendError::Vault)?, Some(vault.keychain())))
                })
                .await;
        }
        self.engine
            .transition(
                |stage| match stage {
                    Stage::Orphaned(..) => None,
                    _ => Some(Err(BackendError::Unavailable)),
                },
                |stage| {
                    let current = match &stage {
                        Stage::Orphaned(orphaned, _) => orphaned.current().map(|current| (current, None)).map_err(BackendError::Vault),
                        _ => Err(BackendError::Unavailable),
                    };
                    (stage, current)
                },
            )
            .await
    }

    fn connection_op<T: Send + 'static>(&self, work: impl FnOnce(&Vault) -> Result<T, ConnectionError> + Send + 'static) -> BoxFuture<'_, BResult<T>> {
        self.vault(move |vault| work(vault).map_err(BackendError::Connection))
    }

    fn reached_op(&self, line: Line, work: impl FnOnce(&Vault, &Reached) -> Result<bool, ConnectionError> + Send + 'static) -> BoxFuture<'_, BResult<bool>> {
        let reached = self.manager().ok().and_then(|manager| manager.line_reached(line));
        self.connection_op(move |vault| reached.map_or(Ok(false), |reached| work(vault, &reached)))
    }

    fn key_op<T: Send + 'static>(&self, work: impl FnOnce(&Vault) -> Result<T, KeyError> + Send + 'static) -> BoxFuture<'_, BResult<T>> {
        self.vault(move |vault| work(vault).map_err(BackendError::Key))
    }

    fn edit_each(&self, mut ids: Vec<Uuid>, edit: impl Fn(&mut ConnectionDraft) + Send + 'static) -> BoxFuture<'_, BResult<()>> {
        ids.sort_unstable();
        ids.dedup();
        self.connection_op(move |vault| {
            let profiles = ids
                .iter()
                .map(|id| vault.get_connection(*id)?.ok_or(ConnectionError::NotFound))
                .collect::<Result<Vec<_>, _>>()?;
            for profile in profiles {
                let (id, version) = (profile.id, profile.edit_version);
                let mut draft = draft_of(profile);
                edit(&mut draft);
                vault.save_connection(Some(id), draft, Some(version), SecretChange::Keep, SecretChange::Keep)?;
            }
            Ok(())
        })
    }
}

fn ready_state(vault: &Vault) -> OpenState {
    OpenState::Ready {
        locked: vault.is_locked(),
        root: vault.root_key_id(),
    }
}

fn matching(orphaned: &OrphanedVault, words: &str) -> Result<RootKey, VaultError> {
    if !orphaned.recoverable() {
        return Err(VaultError::NotRecoverable);
    }
    let root = recovery::parse(words)?;
    match orphaned.matches(&root) {
        true => Ok(root),
        false => Err(RecoveryError::OtherVault.into()),
    }
}

fn ready_stage(vault: Vault, runtime: Handle, home: PathBuf, prompts: Arc<dyn UserPrompts>) -> Stage {
    let vault = Arc::new(Mutex::new(vault));
    let manager = ConnectionManager::new(vault.clone(), runtime, home, prompts, Settings::default());
    Stage::Ready(vault, manager)
}

pub(crate) fn agents(dir: String) -> Option<PathBuf> {
    Some(PathBuf::from(dir)).filter(|dir| dir.is_dir())
}

fn agent_file(agents: Option<&Path>, target: AgentTarget) -> Option<PathBuf> {
    let name = match (target.system, target.arch) {
        (AgentSystem::Linux, AgentArch::X86_64) => "rokan-agent-linux-x86_64",
        (AgentSystem::Linux, AgentArch::Aarch64) => "rokan-agent-linux-aarch64",
        (AgentSystem::Mac, AgentArch::X86_64) => "rokan-agent-darwin-x86_64",
        (AgentSystem::Mac, AgentArch::Aarch64) => "rokan-agent-darwin-aarch64",
        (AgentSystem::Windows, AgentArch::X86_64) => "rokan-agent-windows-x86_64.exe",
        (AgentSystem::Windows, AgentArch::Aarch64) => "rokan-agent-windows-aarch64.exe",
    };
    Some(agents?.join(name))
}

fn executable(agents: Option<&Path>, target: AgentTarget) -> Option<Vec<u8>> {
    fs::read(agent_file(agents, target)?).ok()
}

fn sum(agents: Option<&Path>, target: AgentTarget) -> Option<[u8; 32]> {
    executable(agents, target).map(|bytes| Sha256::digest(bytes).into())
}

fn fault(error: AgentError) -> AgentFault {
    match error {
        AgentError::Failed(failure) => AgentFault::Failed(failure),
        AgentError::Paused => AgentFault::Paused,
        AgentError::Manager(ManagerError::Locked) => AgentFault::Locked,
        AgentError::Unsupported => AgentFault::Rejected,
        AgentError::Manager(_) => AgentFault::Other,
    }
}

fn unlock(current: &Option<Zeroizing<String>>) -> Unlock<'_> {
    current.as_ref().map_or(Unlock::Stored, |password| Unlock::Password(password.as_bytes()))
}

fn same_root_key(keychain: &Keychain, password: Option<&Zeroizing<String>>) -> Result<Option<RootKey>, VaultError> {
    let unlock = match (keychain.protection()?, password) {
        (Protection::Password, None) => return Ok(None),
        (Protection::Password, Some(password)) => Unlock::Password(password.as_bytes()),
        (Protection::Stored, _) => Unlock::Stored,
    };
    Ok(Some(keychain.unlock(unlock)?.root().clone()))
}

pub(super) fn backup_error(error: BackupError) -> BackendError {
    match error {
        BackupError::Io(e) => local(e),
        e => BackendError::Vault(e.into()),
    }
}

fn outside(data_dir: &Path, path: &Path) -> BResult<PathBuf> {
    let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(local(ErrorKind::InvalidInput.into()));
    };
    let data = fs::canonicalize(data_dir).map_err(local)?;
    let target = fs::canonicalize(parent).map_err(local)?.join(name);
    let resolved = fs::canonicalize(&target).unwrap_or_else(|_| target.clone());
    match target.starts_with(&data) || resolved.starts_with(&data) {
        true => Err(BackendError::InDataDir),
        false => Ok(target),
    }
}

pub(crate) fn write_atomically(target: &Path, bytes: &[u8]) -> BResult<()> {
    write_document(target, bytes, true)
}

fn write_document(target: &Path, bytes: &[u8], overwrite: bool) -> BResult<()> {
    let mut name = OsString::from(".");
    name.push(target.file_name().unwrap_or_default());
    name.push(format!(".{}.tmp", random_uuid().map_err(BackendError::Vault)?.simple()));
    let tmp = target.with_file_name(name);
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    options.mode(0o600);
    let mut file = options.open(&tmp).map_err(local)?;
    let written = (|| {
        #[cfg(windows)]
        rokan_winsec::protect_path(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        if overwrite {
            rename_durable(&tmp, target)
        } else {
            fs::hard_link(&tmp, target)
        }
    })();
    if !overwrite || written.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    match written {
        Err(e) if !overwrite && e.kind() == ErrorKind::AlreadyExists => Err(BackendError::File(FileError::Exists)),
        result => result.map_err(local),
    }
}

struct Staging {
    backend: Weak<RealBackend>,
    checked: Checked,
}

impl RestoreStage for Staging {
    fn stage(
        self: Box<Self>,
        settings: Vec<u8>,
        record: Option<crate::app::RestoreRecord>,
        password: Option<Zeroizing<String>>,
    ) -> BoxFuture<'static, BResult<()>> {
        let Staging { backend, mut checked } = *self;
        checked.record = record;
        Box::pin(async move {
            let backend = backend.upgrade().ok_or(BackendError::Unavailable)?;
            backend
                .restoring(true, move |dir, item| {
                    let password = password.as_ref().map(|password| (password.as_bytes(), Params::calibrate()));
                    match restore::stage(dir, item, checked, &settings, password)
                        .inspect(|_| log::info!(target: "store", "backup staged"))
                        .inspect_err(|_| log::error!(target: "store", "backup staging failed"))
                    {
                        Err(e) if dir.join(STAGE_DIR).exists() => Err(BackendError::Staged(Box::new(BackendError::Vault(e)))),
                        staged => staged.map_err(BackendError::Vault),
                    }
                })
                .await
        })
    }
}

struct PreparedWrite {
    backend: Weak<RealBackend>,
    keychain: Keychain,
    prepared: Prepared,
}

fn prepared(backend: Weak<RealBackend>, keychain: Keychain, prepared: Prepared) -> Box<dyn KeychainWrite> {
    Box::new(PreparedWrite { backend, keychain, prepared })
}

impl KeychainWrite for PreparedWrite {
    fn write(self: Box<Self>) -> BoxFuture<'static, BResult<()>> {
        let PreparedWrite { backend, keychain, prepared } = *self;
        Box::pin(async move {
            let backend = backend.upgrade().ok_or(BackendError::Unavailable)?;
            backend.committed(move |_| keychain.write(&prepared).map_err(BackendError::Vault)).await
        })
    }
}

pub(crate) fn local_user() -> Option<String> {
    local_user_in(env::consts::OS, |name| env::var(name).ok())
}

fn local_user_in(os: &str, var: impl Fn(&str) -> Option<String>) -> Option<String> {
    let nonempty = |name| var(name).filter(|value| !value.is_empty());
    if os == "windows" {
        nonempty("USERNAME")
    } else {
        nonempty("USER").or_else(|| nonempty("LOGNAME"))
    }
}

pub(crate) fn storage(home: &Path, development: bool) -> (PathBuf, &'static str) {
    let dir = rokan_tools_proto::endpoint::data_dir(home, development);
    (dir, if development { "Rokan Dev" } else { "Rokan" })
}

fn draft_of(p: ConnectionProfile) -> ConnectionDraft {
    ConnectionDraft {
        name: p.name,
        host: p.host,
        port: p.port,
        user: p.user,
        auth: p.auth,
        jump: p.jump,
        proxy: p.proxy,
        known_hosts: p.known_hosts,
        group: p.group,
        notes: p.notes,
        incomplete: p.incomplete,
        tags: p.tags,
        favorite: p.favorite,
        options: p.options,
    }
}

fn read_optional(path: &Path) -> BResult<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(BackendError::Io(error)),
    }
}

fn write_settings(dir: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = dir.join(SETTINGS_TMP);
    let mut file = File::create(&tmp)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    rename_durable(&tmp, &dir.join(SETTINGS_FILE))
}

fn themes(dir: &Path) -> std::io::Result<Vec<ThemeFile>> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut themes = Vec::new();
    for entry in entries {
        let path = entry?.path();
        if path.extension().is_some_and(|ext| ext == "json") && path.is_file() {
            let name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            themes.push(ThemeFile {
                name,
                bytes: fs::read(&path).ok(),
            });
        }
    }
    themes.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(themes)
}

fn files_below(root: &Path) -> std::io::Result<Vec<PluginFile>> {
    let mut files = Vec::new();
    let mut dirs = vec![(String::new(), root.to_owned())];
    while let Some((prefix, dir)) = dirs.pop() {
        let entries = match fs::read_dir(dir) {
            Err(error) if error.kind() == ErrorKind::NotFound => continue,
            entries => entries?,
        };
        for entry in entries {
            let entry = entry?;
            let name = prefix.clone() + &entry.file_name().to_string_lossy();
            let kind = entry.file_type()?;
            if kind.is_dir() {
                dirs.push((name + "/", entry.path()));
            } else if kind.is_file() {
                files.push((name, fs::read(entry.path()).unwrap_or_default()));
            }
        }
    }
    Ok(files)
}

fn read_source(source: ImportSource, home: PathBuf, local_user: Option<String>) -> BResult<Batch> {
    let batch = match source {
        ImportSource::SshConfig { config } => {
            let local_user = local_user.ok_or(BackendError::LocalUserUnknown)?;
            ssh_config::import(&SshEnv { home, local_user, config })
        }
        ImportSource::FinalShell { dir } => finalshell::import(&dir),
        ImportSource::Csv { file: path } => file::read(&path, IMPORT_LIMIT, true).and_then(|bytes| tabular::csv(&bytes, &path)),
        ImportSource::Json { file: path } => file::read(&path, IMPORT_LIMIT, true).and_then(|bytes| tabular::json(&bytes, &path)),
    };
    batch
        .inspect_err(|_| log::error!(target: "import", "source read failed"))
        .map_err(BackendError::Source)
}

impl TerminalLink for SshTerminal {
    fn stop_reconnecting(&self) {
        SshTerminal::stop_reconnecting(self);
    }

    fn reconnect_now(&self) {
        SshTerminal::reconnect_now(self);
    }

    fn close(&self) {
        SshTerminal::close(self);
    }

    fn shell(&self) -> Option<Shell> {
        SshTerminal::shell(self)
    }
}

impl PinLink for RunningPin {
    fn reconnect_now(&self) {
        RunningPin::reconnect_now(self);
    }

    fn stop(self: Box<Self>) -> BoxFuture<'static, ()> {
        Box::pin(RunningPin::stop(*self))
    }
}

impl ForwardLink for RunningForward {
    fn port(&self) -> u16 {
        RunningForward::port(self)
    }

    fn stats(&self) -> ForwardStats {
        RunningForward::stats(self)
    }

    fn channels(&self) -> Vec<ForwardChannel> {
        RunningForward::channels(self)
    }

    fn stop(self: Box<Self>) -> BoxFuture<'static, ()> {
        Box::pin(RunningForward::stop(*self))
    }
}

struct SftpLink {
    sftp: Arc<Sftp>,
    route: Route,
    windows: bool,
}

fn remote(error: SftpError) -> BackendError {
    BackendError::File(error.into())
}

#[cfg(windows)]
mod recycle;

#[cfg(any(test, windows))]
fn shell_path(path: &str) -> std::io::Result<PathBuf> {
    if path.contains('\0') || path.starts_with(r"\\.\") {
        return Err(ErrorKind::InvalidInput.into());
    }
    let Some(rest) = path.strip_prefix(r"\\?\") else {
        return Ok(path.into());
    };
    if rest.split('\\').any(|part| part.ends_with([' ', '.'])) || rest.contains('/') {
        return Err(ErrorKind::InvalidInput.into());
    }
    if let Some(unc) = rest.strip_prefix(r"UNC\") {
        Ok(format!(r"\\{unc}").into())
    } else if matches!(rest.as_bytes(), [drive, b':', b'\\', ..] if drive.is_ascii_alphabetic()) {
        Ok(rest.into())
    } else {
        Err(ErrorKind::InvalidInput.into())
    }
}

#[cfg(target_os = "linux")]
fn trash(gio: &OsStr, path: &str) -> std::io::Result<()> {
    let ended = std::process::Command::new(gio)
        .args(["trash", "--", path])
        .output()
        .map_err(std::io::Error::other)?;
    if !ended.status.success() {
        return Err(std::io::Error::other(String::from_utf8_lossy(&ended.stderr)));
    }
    Ok(())
}

fn local(error: std::io::Error) -> BackendError {
    BackendError::File(FileError::Local(error.kind()))
}

impl FilesLink for SftpLink {
    fn route(&self) -> Route {
        self.route.clone()
    }

    fn windows(&self) -> bool {
        self.windows
    }

    fn home(&self) -> BoxFuture<'_, BResult<String>> {
        Box::pin(async { self.sftp.realpath(".").await.map_err(remote) })
    }

    fn resolve(&self, path: String) -> BoxFuture<'_, BResult<String>> {
        Box::pin(async move { self.sftp.realpath(&path).await.map_err(remote) })
    }

    fn list(&self, dir: String) -> BoxFuture<'_, BResult<Vec<Entry>>> {
        Box::pin(async move { self.sftp.list(&dir, LIST_LIMIT).await.map_err(remote) })
    }

    fn stat(&self, path: String) -> BoxFuture<'_, BResult<Metadata>> {
        Box::pin(async move { self.sftp.stat(&path).await.map_err(remote) })
    }

    fn lstat(&self, path: String) -> BoxFuture<'_, BResult<Metadata>> {
        Box::pin(async move { self.sftp.lstat(&path).await.map_err(remote) })
    }

    fn make_dir(&self, path: String) -> BoxFuture<'_, BResult<()>> {
        Box::pin(async move { self.sftp.mkdir(&path).await.map_err(remote) })
    }

    fn make_private_dir(&self, path: String) -> BoxFuture<'_, BResult<()>> {
        Box::pin(async move { self.sftp.mkdir_private(&path).await.map_err(remote) })
    }

    fn rename(&self, from: String, to: String) -> BoxFuture<'_, BResult<()>> {
        Box::pin(async move { self.sftp.rename(&from, &to).await.map_err(remote) })
    }

    fn set_mode(&self, path: String, mode: u32) -> BoxFuture<'_, BResult<bool>> {
        Box::pin(async move {
            let pinned = self.sftp.supports(Extension::Lsetstat);
            let set = match pinned {
                true => self.sftp.lset_mode(&path, mode).await,
                false => self.sftp.set_mode(&path, mode).await,
            };
            set.map(|()| pinned).map_err(remote)
        })
    }

    fn remove(&self, path: String, tree: bool) -> BoxFuture<'_, BResult<()>> {
        Box::pin(async move {
            match tree {
                true => remove_tree(&self.sftp, &path, self.windows).await.map_err(BackendError::File),
                false => self.sftp.remove(&path).await.map_err(remote),
            }
        })
    }

    fn tree(&self, root: String) -> BoxFuture<'_, BResult<Tree>> {
        Box::pin(async move { remote_tree(&self.sftp, &root).await.map_err(BackendError::File) })
    }

    fn open(&self, path: String) -> BoxFuture<'_, BResult<Arc<dyn FileReader>>> {
        Box::pin(async move {
            let handle = self.sftp.open_read(&path).await.map_err(remote)?;
            Ok(Arc::new(SftpReader {
                sftp: self.sftp.clone(),
                handle,
            }) as Arc<dyn FileReader>)
        })
    }

    fn writable(&self, path: String) -> BoxFuture<'_, BResult<bool>> {
        Box::pin(async move {
            match self.sftp.open_write(&path).await {
                // Windows refuses to read a file that is open for writing.
                Ok(handle) if self.windows => self.sftp.close(handle).await.map(|()| true).map_err(remote),
                Ok(_) => Ok(true),
                Err(SftpError::PermissionDenied | SftpError::Failure(_)) => Ok(false),
                Err(error) => Err(remote(error)),
            }
        })
    }

    fn replace(&self, path: String, bytes: Vec<u8>, expect: Option<(u64, u64)>, sent: Arc<AtomicU64>) -> BoxFuture<'_, BResult<Option<(u64, u64)>>> {
        Box::pin(async move {
            let written = replace_file(&self.sftp, &path, self.windows, &mut &bytes[..], expect, &sent, &mut false)
                .await
                .map_err(BackendError::File)?;
            let now = self.sftp.stat(&path).await.ok();
            Ok(now.and_then(|now| now.size.zip(now.modified)).filter(|(size, _)| *size == written))
        })
    }
}

struct SftpReader {
    sftp: Arc<Sftp>,
    handle: FileHandle,
}

impl FileReader for SftpReader {
    fn meta(&self) -> BoxFuture<'_, BResult<Metadata>> {
        Box::pin(async { self.sftp.fstat(&self.handle).await.map_err(remote) })
    }

    fn read(&self, range: Range<u64>) -> BoxFuture<'_, BResult<Vec<u8>>> {
        Box::pin(async { self.sftp.read_range(&self.handle, range).await.map_err(remote) })
    }
}

fn monitor_error(error: CollectError) -> MonitorError {
    match error {
        CollectError::Unsupported => MonitorError::Unsupported,
        CollectError::Paused => MonitorError::Paused,
        CollectError::Unavailable => MonitorError::Failed(BackendError::Unavailable),
        CollectError::Sftp(e) => MonitorError::Failed(BackendError::File(FileError::Remote(e))),
        CollectError::Manager(e) => MonitorError::Failed(BackendError::Manager(e)),
    }
}

impl super::BenchLink for rokan_core::ssh::BenchRun {
    fn status(&mut self) -> BoxFuture<'_, Result<rokan_core::ssh::BenchState, rokan_core::ssh::BenchFault>> {
        Box::pin(self.status())
    }

    fn cancel(&mut self) -> BoxFuture<'_, Result<(), rokan_core::ssh::BenchFault>> {
        Box::pin(self.cancel())
    }
}

impl DesktopLink for rokan_core::ssh::Desktop {
    fn picture<'a>(&'a mut self, monitor: u32, known: &'a str) -> BoxFuture<'a, Result<Preview, ManageFault>> {
        Box::pin(rokan_core::ssh::Desktop::picture(self, monitor, known))
    }
}

impl MonitorLink for Collector {
    fn endpoint(&self) -> Option<&Endpoint> {
        Some(Collector::endpoint(self))
    }

    fn slow(&self) -> bool {
        self.source() == Source::Exec
    }

    fn current(&self) -> BoxFuture<'_, bool> {
        Box::pin(Collector::current(self))
    }

    fn sample(&self) -> BoxFuture<'_, Result<Reading, MonitorError>> {
        Box::pin(async { Collector::sample(self).await.map_err(monitor_error) })
    }

    fn disks(&self) -> BoxFuture<'_, Result<Option<Vec<Filesystem>>, MonitorError>> {
        Box::pin(async { Collector::disks(self).await.map_err(monitor_error) })
    }

    fn processes(&self) -> BoxFuture<'_, Result<Listing, MonitorError>> {
        Box::pin(async { Collector::processes(self).await.map_err(monitor_error) })
    }

    fn signal(&self, target: Target, signal: Signal) -> BoxFuture<'_, Result<Signalled, MonitorError>> {
        Box::pin(async move { Collector::signal(self, &target, signal).await.map_err(monitor_error) })
    }

    fn past(&self) -> BoxFuture<'_, Result<Option<Past>, MonitorError>> {
        Box::pin(async { Collector::past(self, 0).await.map_err(monitor_error) })
    }

    fn info(&self) -> BoxFuture<'_, Result<Info, MonitorError>> {
        Box::pin(async { Collector::info(self).await.map_err(monitor_error) })
    }

    fn system(&self) -> BoxFuture<'_, Result<System, MonitorError>> {
        Box::pin(async { Collector::system(self).await.map_err(monitor_error) })
    }

    fn ping(&self) -> BoxFuture<'_, Result<std::time::Duration, MonitorError>> {
        Box::pin(async { Collector::ping(self).await.map_err(monitor_error) })
    }
}

impl DockerLink for Docker {
    fn probe(&self, interactive: bool) -> DockerFuture<'_, Option<(docker::ProbeResult, docker::Prefix)>> {
        Box::pin(async move {
            let result = if interactive {
                self.retry_probe().await
            } else {
                self.probe_with_prefix().await
            };
            result.map(Some)
        })
    }

    fn refresh(&self) -> DockerFuture<'_, Option<Snapshot>> {
        Box::pin(async { Docker::refresh(self).await.map(Some) })
    }

    fn panel(&self, line: Line) -> DockerFuture<'_, Vec<docker::Container>> {
        Box::pin(Docker::panel(self.clone(), line))
    }

    fn resource_counts(&self) -> DockerFuture<'_, Vec<u32>> {
        Box::pin(Docker::resource_counts(self))
    }

    fn references(&self, ids: Vec<String>) -> DockerFuture<'_, Vec<docker::Details>> {
        Box::pin(Docker::references(self, ids))
    }

    fn images(&self) -> DockerFuture<'_, Vec<docker::Image>> {
        Box::pin(Docker::images(self))
    }

    fn volumes(&self) -> DockerFuture<'_, Vec<docker::Volume>> {
        Box::pin(Docker::volumes(self))
    }

    fn networks(&self) -> DockerFuture<'_, Vec<docker::Network>> {
        Box::pin(Docker::networks(self))
    }

    fn details<'a>(&'a self, id: &'a str) -> DockerFuture<'a, docker::Details> {
        Box::pin(self.inspect(id))
    }

    fn prune_estimate(&self) -> DockerFuture<'_, u64> {
        Box::pin(Docker::prune_estimate(self))
    }

    fn compose_file(&self, paths: Vec<String>) -> DockerFuture<'_, String> {
        Box::pin(Docker::compose_file(self, paths))
    }

    fn exec_command<'a>(&'a self, id: &'a str) -> DockerFuture<'a, String> {
        Box::pin(Docker::exec_command(self, id))
    }

    fn apply(&self, op: Operation) -> DockerFuture<'_, String> {
        Box::pin(async move {
            match op {
                Operation::Container(c, action) => self.act(&c.id, &c.name, action).await?,
                Operation::Compose(p, action, members) => self.compose_checked(&p, action, members).await?,
                Operation::Image(image) => self.remove_reference(image).await?,
                Operation::Volume(name) => self.remove_volume(&name).await?,
                Operation::Network { id, .. } => self.remove_network(&id).await?,
                Operation::Prune => self.prune_images().await?,
                Operation::PruneSystem => self.prune_system().await?,
                Operation::CreateVolume(name, driver) => self.create_volume(&name, &driver).await?,
                Operation::CreateNetwork(name, driver, subnet) => self.create_network(&name, &driver, &subnet).await?,
                Operation::Run(spec) => return self.run(spec).await,
            }
            Ok(String::new())
        })
    }

    fn stream<'a>(&'a self, target: &'a str, pull: bool) -> DockerFuture<'a, DockerStream> {
        Box::pin(async move {
            let stream = if pull { self.pull(target).await } else { self.logs(target).await };
            stream.map(DockerStream::Real)
        })
    }
}

struct Transfer {
    running: RunningTransfer,
    manager: Arc<ConnectionManager>,
}

struct Unready;

struct Part {
    left: Leftover,
    manager: Arc<ConnectionManager>,
}

impl TransferLink for Transfer {
    fn progress(&self) -> TransferProgress {
        self.running.progress()
    }

    fn stop(self: Box<Self>, keep: bool) -> BoxFuture<'static, Option<Box<dyn LeftPart>>> {
        let Transfer { running, manager } = *self;
        Box::pin(async move {
            if !keep {
                running.stop().await;
                return None;
            }
            let left = running.pause().await?;
            Some(Box::new(Part { left, manager }) as Box<dyn LeftPart>)
        })
    }
}

impl TransferLink for Unready {
    fn progress(&self) -> TransferProgress {
        TransferProgress { moved: 0, total: 0 }
    }

    fn stop(self: Box<Self>, _: bool) -> BoxFuture<'static, Option<Box<dyn LeftPart>>> {
        Box::pin(async { None })
    }
}

impl LeftPart for Part {
    fn discard(self: Box<Self>) -> BoxFuture<'static, ()> {
        let Part { left, manager } = *self;
        Box::pin(async move {
            let _ = manager.discard(left).await;
        })
    }
}

fn local_entry(path: &Path) -> BResult<LocalEntry> {
    let link = fs::symlink_metadata(path).map_err(local)?.is_symlink();
    let meta = fs::metadata(path).map_err(local)?;
    let kind = match meta.file_type() {
        kind if kind.is_dir() => Kind::Dir,
        kind if kind.is_file() => Kind::File,
        _ => Kind::Other,
    };
    let at = meta.modified().ok().and_then(|at| at.duration_since(UNIX_EPOCH).ok());
    Ok(LocalEntry {
        kind,
        link,
        size: if kind == Kind::File { meta.len() } else { 0 },
        modified: at.map(|at| at.as_secs()),
        nanos: at.map_or(0, |at| at.subsec_nanos()),
    })
}

fn make_local_dir(path: &Path) -> BResult<()> {
    match fs::create_dir(path) {
        Err(error) if error.kind() == ErrorKind::AlreadyExists => match fs::symlink_metadata(path).map_err(local)?.is_dir() {
            true => Ok(()),
            false => Err(BackendError::File(FileError::Exists)),
        },
        result => result.map_err(local),
    }
}

fn remove_local(path: &Path) -> BResult<()> {
    match fs::symlink_metadata(path).map_err(local)?.is_dir() {
        true => fs::remove_dir(path),
        false => fs::remove_file(path),
    }
    .map_err(local)
}

fn mode(interactive: bool) -> Mode {
    if interactive { Mode::Interactive } else { Mode::NonInteractive }
}

#[cfg(feature = "local-terminal")]
struct PtyGuard(Mutex<Option<rokan_term::pty::LocalPty>>);

#[cfg(feature = "local-terminal")]
impl TerminalLink for PtyGuard {
    fn reconnect_now(&self) {}

    fn close(&self) {
        let pty = self.0.lock().unwrap().take();
        if let Some(pty) = pty {
            pty.shutdown();
        }
    }

    fn shell(&self) -> Option<Shell> {
        None
    }
}

struct AbortOnDrop(Arc<Cancel>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort()
    }
}

#[cfg(feature = "local-terminal")]
impl Drop for PtyGuard {
    fn drop(&mut self) {
        if let Some(pty) = self.0.get_mut().unwrap().take() {
            std::thread::spawn(move || pty.shutdown());
        }
    }
}

#[cfg(windows)]
fn system_shell(choice: LocalShell) -> (PathBuf, Vec<String>) {
    let root = env::var_os("SystemRoot").unwrap_or_default();
    windows_shell(choice, Path::new(&root), env::var_os("PATH").as_deref(), Path::is_file)
}

#[cfg(any(windows, test))]
fn windows_shell(choice: LocalShell, system_root: &Path, path: Option<&OsStr>, exists: impl Fn(&Path) -> bool) -> (PathBuf, Vec<String>) {
    let root = if system_root.is_absolute() { system_root } else { Path::new(r"C:\Windows") };
    let system = root.join("System32");
    match choice {
        LocalShell::Cmd => (system.join("cmd.exe"), Vec::new()),
        LocalShell::Wsl => (system.join("wsl.exe"), vec!["--cd".into(), "~".into()]),
        LocalShell::Auto | LocalShell::PowerShell => {
            let pwsh = path
                .filter(|_| choice == LocalShell::Auto)
                .into_iter()
                .flat_map(env::split_paths)
                .filter(|dir| dir.is_absolute())
                .map(|dir| dir.join("pwsh.exe"))
                .find(|exe| exists(exe));
            (
                pwsh.unwrap_or_else(|| system.join("WindowsPowerShell").join("v1.0").join("powershell.exe")),
                vec!["-NoLogo".into()],
            )
        }
    }
}

#[cfg(unix)]
fn local_shell(shell: PathBuf) -> (PathBuf, Vec<String>) {
    match (shell.file_name().and_then(OsStr::to_str), shell.to_str()) {
        (Some("bash" | "zsh" | "fish"), Some(path)) => ("/bin/sh".into(), vec!["-c".into(), rokan_core::shell::local_script(), path.to_owned()]),
        _ => (shell, vec!["-l".into()]),
    }
}

#[cfg(feature = "local-terminal")]
fn local_pty(terminal: Arc<Terminal>, outbound: OutboundRx, shell: Option<String>, args: Vec<String>, home: PathBuf) -> BResult<Box<dyn TerminalLink>> {
    let shell = shell.ok_or(BackendError::Unavailable)?;
    #[cfg(unix)]
    let env = vec![("HOME".to_owned(), home.to_str().ok_or(BackendError::Unavailable)?.to_owned())];
    #[cfg(windows)]
    let env = Vec::new();
    let pty = rokan_term::pty::LocalPty::spawn(terminal, outbound, Some((shell, args)), Some(home), env).map_err(BackendError::Io)?;
    Ok(Box::new(PtyGuard(Mutex::new(Some(pty)))))
}

#[cfg(not(feature = "local-terminal"))]
fn local_pty(_: Arc<Terminal>, _: OutboundRx, _: Option<String>, _: Vec<String>, _: PathBuf) -> BResult<Box<dyn TerminalLink>> {
    Err(BackendError::Unavailable)
}

impl Backend for RealBackend {
    fn server_status(&self) -> ServerStatus {
        let servers = self.servers.lock().unwrap();
        let Some(live) = servers.as_ref() else { return ServerStatus::default() };
        ServerStatus {
            mcp_port: live.mcp.as_ref().and_then(ServerHandle::addr).map(|a| a.port()),
            socket_listening: live.socket.is_some(),
            error: live.socket_error.or(live.mcp_error),
        }
    }

    fn configure_servers(&self, mcp: Option<u16>, cli: bool) -> BoxFuture<'_, BResult<()>> {
        Box::pin(async move {
            let (start_mcp, start_cli) = {
                let mut servers = self.servers.lock().unwrap();
                let live = servers.as_mut().ok_or(BackendError::Unavailable)?;
                if live.port != mcp {
                    live.port = mcp;
                    live.mcp = None;
                    live.mcp_error = None;
                }
                if !cli {
                    live.socket = None;
                    live.socket_error = None;
                }
                (mcp.filter(|_| live.mcp.is_none()), cli && live.socket.is_none())
            };
            if let Some(port) = start_mcp {
                let result = rokan_tools::serve_mcp(self.tools.clone(), port).await;
                let mut servers = self.servers.lock().unwrap();
                let live = servers.as_mut().ok_or(BackendError::Unavailable)?;
                live.mcp_error = result.as_ref().err().map(|e| {
                    if e.kind() == ErrorKind::AddrInUse {
                        ServerError::PortInUse
                    } else {
                        ServerError::Mcp
                    }
                });
                live.mcp = result.ok();
            }
            if start_cli {
                let result = rokan_tools::serve_socket(self.tools.clone(), self.tools_endpoint.clone()).await;
                let mut servers = self.servers.lock().unwrap();
                let live = servers.as_mut().ok_or(BackendError::Unavailable)?;
                live.socket_error = result.as_ref().err().map(|_| ServerError::Socket);
                live.socket = result.ok();
            }
            Ok(())
        })
    }

    fn access_keys(&self) -> BoxFuture<'_, BResult<Vec<GrantedKey>>> {
        self.access(|v| {
            v.list_access_keys()?
                .into_iter()
                .map(|key| {
                    let ids = v.key_secrets(key.id)?;
                    Ok((key, ids))
                })
                .collect()
        })
    }

    fn create_access_key(
        &self,
        name: String,
        tier: access::Tier,
        desktop: access::DesktopTier,
        scope: access::Scope,
        expires_at: Option<i64>,
        secret_ids: Vec<Uuid>,
    ) -> BoxFuture<'_, BResult<(access::AccessKey, Zeroizing<String>)>> {
        self.access(move |v| v.create_access_key_with_secrets(&name, tier, desktop, scope, expires_at, &secret_ids))
    }

    fn update_access_key(
        &self,
        id: Uuid,
        name: String,
        tier: access::Tier,
        desktop: access::DesktopTier,
        scope: access::Scope,
        expires_at: Option<i64>,
        secret_ids: Vec<Uuid>,
    ) -> BoxFuture<'_, BResult<()>> {
        let tools = self.tools.clone();
        self.access(move |v| {
            let key = v
                .list_access_keys()?
                .into_iter()
                .find(|key| key.id == id)
                .ok_or(rokan_core::store::StoreError::Malformed)?;
            let changed = key.tier != tier || key.desktop != desktop || key.scope != scope || key.expires_at != expires_at;
            let previous = v.key_secrets(id)?;
            let grants_changed = previous.len() != secret_ids.len() || previous.iter().any(|secret| !secret_ids.contains(secret));
            v.update_access_key_with_secrets(id, &name, tier, desktop, scope, expires_at, &secret_ids)?;
            if changed || grants_changed {
                tools.revoked(id);
            }
            Ok(())
        })
    }

    fn platform_secrets(&self) -> BoxFuture<'_, BResult<Vec<CountedSecret>>> {
        self.access(|v| {
            let now = jiff::Timestamp::now().as_second();
            let active: std::collections::HashSet<_> = v
                .list_access_keys()?
                .into_iter()
                .filter(|k| !k.paused && super::active_key(k, now))
                .map(|k| k.id)
                .collect();
            v.list_platform_secrets()?
                .into_iter()
                .map(|s| {
                    let count = v.keys_using_secret(s.id)?.iter().filter(|id| active.contains(*id)).count() as u32;
                    Ok((s, count))
                })
                .collect()
        })
    }

    fn secret_values(&self, id: Uuid) -> BoxFuture<'_, BResult<SecretValues>> {
        self.access(move |v| v.platform_secret_values(id))
    }

    fn save_platform_secret(&self, id: Option<Uuid>, draft: SecretDraft) -> BoxFuture<'_, BResult<()>> {
        self.access(move |v| match id {
            Some(id) => v.update_platform_secret(id, &draft),
            None => v.create_platform_secret(&draft).map(drop),
        })
    }

    fn delete_platform_secret(&self, id: Uuid) -> BoxFuture<'_, BResult<()>> {
        let tools = self.tools.clone();
        self.access(move |v| {
            let keys = v.keys_using_secret(id)?;
            v.delete_platform_secret(id)?;
            for key in keys {
                tools.revoked(key);
            }
            Ok(())
        })
    }

    fn secret_delete_impact(&self, id: Uuid) -> BoxFuture<'_, BResult<Vec<SecretGrant>>> {
        self.access(move |v| {
            let keys = v.keys_using_secret(id)?;
            let now = jiff::Timestamp::now().as_second();
            Ok(v.list_access_keys()?
                .into_iter()
                .filter(|k| super::active_key(k, now) && keys.contains(&k.id))
                .map(|k| SecretGrant::new(k.name, k.tier))
                .collect())
        })
    }

    fn read_env_file(&self, path: String) -> BoxFuture<'_, BResult<EnvRead>> {
        self.local_io(move || {
            let (bytes, metadata) = file::read_with_metadata(Path::new(&path), 256 * 1024, false).map_err(BackendError::Source)?;
            Ok((
                bytes,
                EnvSource {
                    path,
                    metadata: Some(metadata),
                },
            ))
        })
    }

    fn trash_file(&self, source: Arc<EnvSource>) -> BoxFuture<'_, BResult<Option<String>>> {
        #[cfg(windows)]
        return self.local_io(move || recycle::trash(source));

        #[cfg(unix)]
        self.local_io(move || {
            use std::os::unix::fs::MetadataExt;
            let identity = |m: &fs::Metadata| (m.dev(), m.ino(), m.len(), m.mtime(), m.mtime_nsec());
            let Some((before, after)) = source.metadata.as_ref().zip(fs::symlink_metadata(&source.path).ok()) else {
                return Ok(None);
            };
            if !after.is_file() || identity(before) != identity(&after) {
                return Ok(None);
            }
            #[cfg(target_os = "linux")]
            trash("gio".as_ref(), &source.path).map_err(local)?;
            Ok(Some(source.path.clone()))
        })
    }

    fn revoke_access_key(&self, id: Uuid) -> BoxFuture<'_, BResult<()>> {
        let tools = self.tools.clone();
        self.access(move |v| {
            v.revoke_access_key(id)?;
            tools.revoked(id);
            Ok(())
        })
    }

    fn resume_access_keys(&self, ids: Option<Vec<Uuid>>) -> BoxFuture<'_, BResult<()>> {
        self.access(move |v| match ids {
            Some(ids) => v.resume_keys(&ids),
            None => v.resume_all_keys(),
        })
    }

    fn pauses(&self) -> BoxFuture<'_, BResult<Vec<access::Pause>>> {
        self.access(Vault::list_pauses)
    }

    fn confirm_pause(&self, key: Uuid, connection: Uuid) -> BoxFuture<'_, BResult<()>> {
        self.access(move |v| v.confirm_pause(key, connection))
    }

    fn list_calls(&self, filter: audit::CallFilter) -> BoxFuture<'_, BResult<Vec<audit::CallRow>>> {
        self.access(move |v| v.list_calls(filter))
    }

    fn call_args(&self, id: Uuid) -> BoxFuture<'_, BResult<String>> {
        self.access(move |v| v.call_args(id))
    }

    fn clear_calls(&self) -> BoxFuture<'_, BResult<()>> {
        self.access(Vault::clear_calls)
    }

    fn keys_covering_group(&self, group: Uuid) -> BoxFuture<'_, BResult<Vec<access::AccessKey>>> {
        self.access(move |v| v.keys_covering_group(group))
    }

    fn install_skill(&self, dir: Option<String>, overwrite: bool) -> BoxFuture<'_, BResult<String>> {
        let dir = dir.map(PathBuf::from).unwrap_or_else(|| self.home.join(".agents/skills/rokan"));
        self.local_io(move || {
            fs::create_dir_all(&dir).map_err(local)?;
            let path = dir.join("SKILL.md");
            let doc = rokan_tools_proto::skill_markdown(env!("ROKAN_VERSION"));
            write_document(&path, doc.as_bytes(), overwrite)?;
            Ok(path.display().to_string())
        })
    }

    fn install_cli(&self) -> BoxFuture<'_, BResult<InstallResult>> {
        self.local_io(|| install_cli_at(&env::current_exe().map_err(local)?, Path::new("/usr/local/bin")).map_err(local))
    }

    fn docker(&self, connection: Uuid) -> BResult<Arc<dyn DockerLink>> {
        Ok(Arc::new(self.manager()?.docker(connection, Mode::NonInteractive)))
    }

    fn release(&self) {
        self.servers.lock().unwrap().take();
        self.engine.release();
    }

    fn lock_data_dir(&self) -> BoxFuture<'_, BResult<()>> {
        let path = self.engine.data_dir.clone();
        self.engine.transition(
            |stage| match stage {
                Stage::Unlocked => None,
                Stage::NeedsRestart { .. } | Stage::Busy | Stage::Released => Some(Err(BackendError::Unavailable)),
                Stage::Locked(_) | Stage::Orphaned(..) | Stage::Ready(..) => Some(Ok(())),
            },
            move |_| match DataDir::open(&path) {
                Ok(dir) => {
                    log::info!(target: "store", "data directory opened");
                    (Stage::Locked(dir), Ok(()))
                }
                Err(error) => {
                    match &error {
                        DataDirError::Locked => log::error!(target: "store", "data directory locked"),
                        DataDirError::Io(e) => log::error!(target: "store", "data directory open failed reason={:?}", e.kind()),
                    }
                    (Stage::Unlocked, Err(BackendError::DataDir(error)))
                }
            },
        )
    }

    fn open_vault(&self, prompts: Arc<dyn UserPrompts>) -> BoxFuture<'_, BResult<OpenState>> {
        let keystore = self.keystore.clone();
        let (runtime, home) = (self.engine.runtime.clone(), self.home.clone());
        self.engine.transition(
            |stage| match stage {
                Stage::Locked(_) => None,
                Stage::Ready(vault, _) => Some(Ok(ready_state(&vault.lock().unwrap()))),
                Stage::Orphaned(orphaned, _) => Some(Ok(OpenState::RootMissing {
                    recoverable: orphaned.recoverable(),
                })),
                Stage::Unlocked | Stage::NeedsRestart { .. } | Stage::Busy | Stage::Released => Some(Err(BackendError::Unavailable)),
            },
            move |stage| {
                let Stage::Locked(dir) = stage else {
                    return (stage, Err(BackendError::Unavailable));
                };
                let keystore = match keystore {
                    Ok(keystore) => keystore,
                    Err(error) => {
                        log::error!(target: "keystore", "unavailable");
                        let stage = if cfg!(windows) { Stage::Locked(dir) } else { Stage::Unlocked };
                        return (stage, Err(BackendError::Vault(error.into())));
                    }
                };
                match Vault::open(dir, keystore) {
                    Ok(OpenOutcome::Ready(vault)) => {
                        let state = Ok(ready_state(&vault));
                        (ready_stage(vault, runtime, home, prompts), state)
                    }
                    Ok(OpenOutcome::RootMissing(orphaned)) => {
                        let recoverable = orphaned.recoverable();
                        log::error!(target: "store", "root missing recoverable={recoverable}");
                        (Stage::Orphaned(orphaned, prompts), Ok(OpenState::RootMissing { recoverable }))
                    }
                    Ok(OpenOutcome::PasswordNeeded(dir)) => (Stage::Locked(dir), Ok(OpenState::PasswordNeeded)),
                    Err(error) => {
                        let reason = match &error {
                            VaultError::UnsupportedFormat(_) => "format",
                            VaultError::Store(_) => "store",
                            VaultError::KeyStoreUnavailable(_) | VaultError::KeyStoreSystemUnavailable(_) | VaultError::KeyStoreRejected(_) => "keystore",
                            VaultError::Crypto(_) => "crypto",
                            _ => "vault",
                        };
                        log::error!(target: "store", "open failed reason={reason}");
                        (Stage::Unlocked, Err(BackendError::Vault(error)))
                    }
                }
            },
        )
    }

    fn password_only(&self) -> bool {
        self.keystore.as_ref().is_ok_and(|keystore| keystore.password_only())
    }

    fn create_vault(&self, password: Zeroizing<String>, prompts: Arc<dyn UserPrompts>) -> BoxFuture<'_, BResult<[u8; 16]>> {
        let keystore = self.keystore.clone();
        let (runtime, home) = (self.engine.runtime.clone(), self.home.clone());
        self.engine.transition(
            |stage| match stage {
                Stage::Locked(_) => None,
                _ => Some(Err(BackendError::Unavailable)),
            },
            move |stage| {
                let (Stage::Locked(dir), Ok(keystore)) = (stage, keystore) else {
                    return (Stage::Unlocked, Err(BackendError::Unavailable));
                };
                match Vault::create(dir, keystore, (password.as_bytes(), Params::calibrate())) {
                    Ok(vault) => {
                        let root = vault.root_key_id();
                        (ready_stage(vault, runtime, home, prompts), Ok(root))
                    }
                    Err(error) => (Stage::Unlocked, Err(BackendError::Vault(error))),
                }
            },
        )
    }

    fn reset_orphaned(&self, password: Option<Zeroizing<String>>) -> BoxFuture<'_, BResult<[u8; 16]>> {
        let (runtime, home) = (self.engine.runtime.clone(), self.home.clone());
        self.engine.transition(
            |stage| match stage {
                Stage::Orphaned(..) => None,
                _ => Some(Err(BackendError::Unavailable)),
            },
            move |stage| {
                let Stage::Orphaned(orphaned, prompts) = stage else {
                    return (stage, Err(BackendError::Unavailable));
                };
                let password = password.as_ref().map(|password| (password.as_bytes(), Params::calibrate()));
                match orphaned.reset(password) {
                    Ok(vault) => {
                        let root = vault.root_key_id();
                        (ready_stage(vault, runtime, home, prompts), Ok(root))
                    }
                    Err(error) => (Stage::Unlocked, Err(BackendError::Vault(error))),
                }
            },
        )
    }

    fn lock(&self) -> BoxFuture<'_, BResult<()>> {
        self.committed(|manager| {
            manager.lock_vault();
            Ok(())
        })
    }

    fn derive_root(&self, password: Zeroizing<String>) -> BoxFuture<'_, BResult<RootKey>> {
        self.keychain(move |keychain| {
            let unlocked = match keychain.unlock(Unlock::Password(password.as_bytes())) {
                Err(VaultError::Slots(SlotError::NoUsableSlot)) => keychain.unlock(Unlock::Stored)?,
                unlocked => unlocked?,
            };
            Ok(unlocked.root().clone())
        })
    }

    fn install_root(&self, root: RootKey) -> BoxFuture<'_, BResult<()>> {
        self.committed(move |manager| manager.unlock_vault(&root).map_err(BackendError::Vault))
    }

    fn protection(&self) -> BoxFuture<'_, BResult<bool>> {
        self.keychain(|keychain| Ok(keychain.protection()? == Protection::Password))
    }

    fn set_password(&self, current: Option<Zeroizing<String>>, new: Zeroizing<String>) -> BoxFuture<'_, BResult<Box<dyn KeychainWrite>>> {
        let backend = self.me.clone();
        self.keychain(move |keychain| {
            let params = Params::calibrate();
            let unlocked = keychain.unlock(unlock(&current))?;
            let ready = keychain.prepare(&unlocked, Some((new.as_bytes(), params)))?;
            Ok(prepared(backend, keychain, ready))
        })
    }

    fn remove_password(&self, current: Zeroizing<String>) -> BoxFuture<'_, BResult<Box<dyn KeychainWrite>>> {
        let backend = self.me.clone();
        self.keychain(move |keychain| {
            let unlocked = keychain.unlock(Unlock::Password(current.as_bytes()))?;
            let ready = keychain.prepare(&unlocked, None)?;
            Ok(prepared(backend, keychain, ready))
        })
    }

    fn recovery_words(&self, current: Option<Zeroizing<String>>) -> BoxFuture<'_, BResult<(Zeroizing<String>, [u8; 16])>> {
        self.keychain(move |keychain| {
            let unlocked = keychain.unlock(unlock(&current))?;
            let words = recovery::words(unlocked.root());
            Ok((Zeroizing::new(words.as_str().to_owned()), root_key_id(unlocked.root())))
        })
    }

    fn reset_password(&self, words: Zeroizing<String>, new: Zeroizing<String>) -> BoxFuture<'_, BResult<(RootKey, Box<dyn KeychainWrite>)>> {
        let backend = self.me.clone();
        self.keychain(move |keychain| {
            let params = Params::calibrate();
            let unlocked = keychain.unlock(Unlock::Recovery(&words))?;
            let ready = keychain.prepare(&unlocked, Some((new.as_bytes(), params)))?;
            Ok((unlocked.root().clone(), prepared(backend, keychain, ready)))
        })
    }

    fn orphan_matches(&self, words: Zeroizing<String>) -> BoxFuture<'_, BResult<()>> {
        let checked = self.engine.with_stage(|stage| match stage {
            Stage::NeedsRestart { .. } => Err(BackendError::Vault(VaultError::RootChangeInterrupted)),
            Stage::Orphaned(orphaned, _) => matching(orphaned, &words).map(drop).map_err(BackendError::Vault),
            _ => Err(BackendError::Unavailable),
        });
        Box::pin(std::future::ready(checked))
    }

    fn recover_orphaned(&self, words: Zeroizing<String>, password: Option<Zeroizing<String>>) -> BoxFuture<'_, BResult<[u8; 16]>> {
        let (runtime, home) = (self.engine.runtime.clone(), self.home.clone());
        Box::pin(async move {
            let params = match password.is_some() {
                true => Some(self.blocking(|| Ok(Params::calibrate())).await?),
                false => None,
            };
            self.engine
                .transition(
                    |stage| match stage {
                        Stage::Orphaned(..) => None,
                        _ => Some(Err(BackendError::Unavailable)),
                    },
                    move |stage| {
                        let Stage::Orphaned(orphaned, prompts) = stage else {
                            return (stage, Err(BackendError::Unavailable));
                        };
                        let root = match matching(&orphaned, &words) {
                            Ok(root) => root,
                            Err(error) => return (Stage::Orphaned(orphaned, prompts), Err(BackendError::Vault(error))),
                        };
                        let password = password.as_ref().zip(params).map(|(password, params)| (password.as_bytes(), params));
                        match orphaned.recover(&root, password) {
                            Ok(vault) => (ready_stage(vault, runtime, home, prompts), Ok(root_key_id(&root))),
                            Err(error) => (Stage::Unlocked, Err(BackendError::Vault(error))),
                        }
                    },
                )
                .await
        })
    }

    fn cloud_dir(&self) -> Option<PathBuf> {
        Some(self.engine.data_dir.clone())
    }
    fn components(&self, cancel: Arc<Cancel>) -> BoxFuture<'_, Result<String, CloudError>> {
        Box::pin(async move {
            let release = cloud::client().ok_or(CloudError::NotFound)?;
            let fetch = tokio::task::spawn_blocking(move || {
                let (client, base) = crate::cloud::service(cloud::COMPONENTS_IDLE);
                cloud::components(&client.cancellable(cancel).idle(), &base, &release.platform, &release.version)
            });
            fetch.await.unwrap_or(Err(CloudError::Network(HttpError::Connect)))
        })
    }
    fn cloud_session(&self) -> BoxFuture<'_, BResult<Option<Zeroizing<Vec<u8>>>>> {
        self.access(Vault::cloud_session)
    }
    fn save_cloud_session(&self, session: Option<Zeroizing<String>>) -> BoxFuture<'_, BResult<()>> {
        self.access(move |v| v.save_cloud_session(session.as_deref().map(String::as_bytes)))
    }
    fn cloud_vault(&self) -> BoxFuture<'_, BResult<Uuid>> {
        self.vault(|v| Ok(v.vault_id()))
    }
    fn cloud_fingerprint(&self, prefs: Vec<u8>, auto: bool) -> BoxFuture<'_, BResult<Option<[u8; 32]>>> {
        self.vault(move |v| {
            if auto && !v.current().map_err(BackendError::Vault)?.has_data {
                return Ok(None);
            }
            v.content_fingerprint(&prefs).map(Some).map_err(BackendError::Vault)
        })
    }
    fn cloud_export(&self, prefs: Vec<u8>, expected: Option<[u8; 32]>, skip_empty: bool) -> BoxFuture<'_, BResult<Option<Vec<u8>>>> {
        self.vault(move |v| {
            match expected {
                Some(hash) if v.content_fingerprint(&prefs).map_err(BackendError::Vault)? != hash => return Ok(None),
                _ if skip_empty && !v.current().map_err(BackendError::Vault)?.has_data => return Ok(None),
                _ => {}
            }
            v.export_backup(&prefs).map(Some).map_err(BackendError::Vault)
        })
    }

    fn keystore_reads(&self) -> watch::Receiver<Option<Instant>> {
        if cfg!(windows) {
            watch::channel(None).1
        } else {
            self.keystore_reads.subscribe()
        }
    }

    fn finish_restore(&self) -> BoxFuture<'_, BResult<()>> {
        let stores = self.keystore.clone().and_then(|main| Ok((main, self.restore_item.clone()?)));
        self.engine.transition(
            |stage| match stage {
                Stage::Locked(_) => None,
                Stage::Orphaned(..) | Stage::Ready(..) => Some(Ok(())),
                Stage::Unlocked | Stage::NeedsRestart { .. } | Stage::Busy | Stage::Released => Some(Err(BackendError::Unavailable)),
            },
            move |stage| {
                let finished = match (&stage, stores) {
                    (Stage::Locked(dir), Ok((main, item))) => restore::finish(dir.path(), &*main, &*item).map_err(BackendError::Vault),
                    (Stage::Locked(dir), Err(_)) if !dir.path().join(STAGE_DIR).exists() => Ok(()),
                    (Stage::Locked(_), Err(error)) => Err(BackendError::Vault(error.into())),
                    _ => Err(BackendError::Unavailable),
                };
                if let Err(BackendError::Vault(e)) = &finished {
                    let reason = match e {
                        VaultError::RestoreItemMissing => "missing item",
                        VaultError::Store(_) => "store",
                        VaultError::KeyStoreUnavailable(_) | VaultError::KeyStoreSystemUnavailable(_) | VaultError::KeyStoreRejected(_) => "keystore",
                        _ => "vault",
                    };
                    log::error!(target: "store", "restore failed reason={reason}");
                }
                (stage, finished)
            },
        )
    }

    fn export_backup(&self, path: PathBuf, password: Option<Zeroizing<String>>, prefs: Vec<u8>) -> BoxFuture<'_, BResult<()>> {
        let vault = self.engine.ready().map(|ready| ready.vault);
        let data_dir = self.engine.data_dir.clone();
        Box::pin(async move {
            let vault = vault?;
            self.blocking(move || {
                let target = outside(&data_dir, &path)?;
                let keychain = vault.lock().unwrap().keychain();
                keychain.unlock(unlock(&password)).map_err(BackendError::Vault)?;
                let bytes = vault.lock().unwrap().export_backup(&prefs).map_err(BackendError::Vault)?;
                write_atomically(&target, &bytes)
            })
            .await
        })
    }

    fn inspect_backup(&self, path: PathBuf, password: Option<Zeroizing<String>>, words: Option<Zeroizing<String>>) -> BoxFuture<'_, BResult<Inspection>> {
        let dir = self.engine.data_dir.clone();
        Box::pin(async move {
            let (current, keychain) = self.current().await?;
            let file = self.blocking(move || backup::read_bounded(&path).map_err(backup_error)).await?;
            let header = backup::read_header(&file).map_err(backup_error)?;
            let ours = keychain.filter(|_| current.ids.is_some_and(|(_, root)| root == header.root_key_id));
            let root = match (ours, words) {
                (Some(keychain), _) => match self
                    .blocking(move || same_root_key(&keychain, password.as_ref()).map_err(BackendError::Vault))
                    .await?
                {
                    Some(root) => root,
                    None => return Ok(Inspection::NeedsPassword),
                },
                (None, Some(words)) => recovery::parse(&words).map_err(BackendError::Vault)?,
                (None, None) => return Ok(Inspection::NeedsWords),
            };
            let size = file.len() as u64;
            let mut checked = self
                .blocking(move || restore::check(&dir, &file, root, current).map_err(BackendError::Vault))
                .await?;
            Ok(Inspection::Ready(CheckedBackup {
                size,
                backup: checked.counts(),
                current: checked.current_counts(),
                created: checked.header.created,
                same_root: checked.same_root,
                replaces_data: checked.current_has_data,
                prefs: mem::take(&mut checked.prefs),
                stage: Box::new(Staging {
                    backend: self.me.clone(),
                    checked,
                }),
            }))
        })
    }

    fn cancel_restore(&self) -> BoxFuture<'_, BResult<()>> {
        self.restoring(false, |dir, item| restore::cancel(dir, item).map_err(BackendError::Vault))
    }

    fn load_settings(&self) -> BoxFuture<'_, BResult<Option<Vec<u8>>>> {
        self.engine.with_data_dir(|dir| read_optional(&dir.join(SETTINGS_FILE)))
    }

    fn save_settings(&self, bytes: Vec<u8>) -> BoxFuture<'_, BResult<()>> {
        self.engine.with_data_dir(move |dir| write_settings(dir, &bytes).map_err(BackendError::Io))
    }

    fn user_themes(&self) -> BoxFuture<'_, BResult<Vec<ThemeFile>>> {
        self.engine.with_data_dir(|dir| {
            let path = dir.join(THEMES);
            themes(&path).map_err(|_| BackendError::ThemesUnreadable(path))
        })
    }

    fn plugin_files(&self) -> BoxFuture<'_, BResult<Vec<PluginFile>>> {
        self.engine.with_data_dir(|dir| files_below(&dir.join(PLUGINS)).map_err(BackendError::Io))
    }

    fn save_plugin_file(&self, name: String, bytes: Option<Vec<u8>>) -> BoxFuture<'_, BResult<()>> {
        self.engine.with_data_dir(move |dir| {
            let path = dir.join(PLUGINS).join(name);
            match bytes {
                Some(bytes) => {
                    fs::create_dir_all(path.parent().unwrap_or(dir)).map_err(BackendError::Io)?;
                    write_atomically(&path, &bytes)
                }
                None => match fs::remove_file(path) {
                    Err(error) if error.kind() != ErrorKind::NotFound => Err(BackendError::Io(error)),
                    _ => Ok(()),
                },
            }
        })
    }

    fn plugin_download(&self, name: String, limit: u64) -> BoxFuture<'_, BResult<Vec<u8>>> {
        Box::pin(self.blocking(move || {
            let roots = rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
            let request = Request {
                method: Method::Get,
                url: &format!("{CATALOG}/{name}"),
                headers: &[],
                body: &[],
            };
            let end = std::time::Instant::now() + Duration::from_secs(600);
            let reply = Client::new(roots, Duration::from_secs(30))
                .idle()
                .request_until_by_status(request, end, 0, |status| (status == 200).then_some(limit as usize));
            match reply {
                Ok(reply) if reply.status == 200 => Ok(reply.body),
                _ => Err(BackendError::Unavailable),
            }
        }))
    }

    fn log_known(&self) -> BResult<rokan_core::diag::Known> {
        let vault = self.engine.ready()?.vault;
        let profiles = vault.lock().unwrap().list_connections().map_err(BackendError::Connection)?;
        Ok(crate::diag::known(&profiles))
    }

    fn connections(&self) -> BoxFuture<'_, BResult<Vec<ConnectionProfile>>> {
        self.connection_op(|vault| vault.list_connections())
    }

    fn connection(&self, id: Uuid) -> BoxFuture<'_, BResult<Option<ConnectionProfile>>> {
        self.connection_op(move |vault| vault.get_connection(id))
    }

    fn save_connection(
        &self,
        id: Option<Uuid>,
        draft: ConnectionDraft,
        expected_version: Option<u64>,
        password: SecretChange,
        proxy_password: SecretChange,
    ) -> BoxFuture<'_, BResult<ConnectionProfile>> {
        self.connection_op(move |vault| vault.save_connection(id, draft, expected_version, password, proxy_password))
    }

    fn set_favorite(&self, ids: Vec<Uuid>, favorite: bool) -> BoxFuture<'_, BResult<()>> {
        self.edit_each(ids, move |draft| draft.favorite = favorite)
    }

    fn set_tags(&self, id: Uuid, tags: Vec<String>) -> BoxFuture<'_, BResult<()>> {
        self.edit_each(vec![id], move |draft| draft.tags = tags.clone())
    }

    fn enable_shell_integration(&self, id: Uuid) -> BoxFuture<'_, BResult<()>> {
        self.edit_each(vec![id], |draft| draft.options.shell_integration = true)
    }

    fn move_connections(&self, ids: Vec<Uuid>, group: Option<Uuid>) -> BoxFuture<'_, BResult<()>> {
        self.edit_each(ids, move |draft| draft.group = group)
    }

    fn wants_agent_install(&self, id: Uuid, line: Line) -> BoxFuture<'_, BResult<bool>> {
        self.reached_op(line, move |vault, reached| vault.wants_agent_install(id, reached))
    }

    fn take_agent_install(&self, id: Uuid, line: Line) -> BoxFuture<'_, BResult<bool>> {
        self.reached_op(line, move |vault, reached| vault.take_agent_install(id, reached))
    }

    fn delete_connection(&self, id: Uuid) -> BoxFuture<'_, BResult<()>> {
        self.connection_op(move |vault| vault.delete_connection(id))
    }

    fn has_password(&self, id: Uuid) -> BoxFuture<'_, BResult<bool>> {
        self.connection_op(move |vault| vault.has_connection_password(id))
    }

    fn has_proxy_password(&self, id: Uuid) -> BoxFuture<'_, BResult<bool>> {
        self.connection_op(move |vault| vault.has_proxy_password(id))
    }

    fn touch_connection(&self, id: Uuid, at: i64) -> BoxFuture<'_, BResult<()>> {
        self.connection_op(move |vault| vault.touch_connection(id, at))
    }

    fn groups(&self) -> BoxFuture<'_, BResult<Vec<Group>>> {
        self.connection_op(|vault| vault.list_groups())
    }

    fn create_group(&self, parent: Option<Uuid>, name: String) -> BoxFuture<'_, BResult<Group>> {
        self.connection_op(move |vault| vault.create_group(parent, &name))
    }

    fn rename_group(&self, id: Uuid, name: String) -> BoxFuture<'_, BResult<Group>> {
        self.connection_op(move |vault| vault.rename_group(id, &name))
    }

    fn delete_group(&self, id: Uuid) -> BoxFuture<'_, BResult<()>> {
        self.connection_op(move |vault| vault.delete_group(id))
    }

    fn keys(&self) -> BoxFuture<'_, BResult<Vec<KeyInfo>>> {
        self.key_op(|vault| vault.list_keys())
    }

    fn generate_key(&self, name: String) -> BoxFuture<'_, BResult<KeyInfo>> {
        self.key_op(move |vault| {
            vault
                .generate_ed25519(&name)
                .inspect(|info| log::info!(target: "keystore", "generated key={} fingerprint={}", info.id, info.fingerprint))
                .inspect_err(|_| log::error!(target: "keystore", "generation failed"))
        })
    }

    fn import_key(&self, name: String, text: Zeroizing<String>, passphrase: Option<Zeroizing<String>>) -> BoxFuture<'_, BResult<KeyInfo>> {
        self.key_op(move |vault| vault.import_private_key(&name, &text, passphrase.as_deref().map(String::as_str)))
    }

    fn rename_key(&self, id: Uuid, name: String) -> BoxFuture<'_, BResult<KeyInfo>> {
        self.key_op(move |vault| vault.rename_key(id, &name))
    }

    fn delete_key(&self, id: Uuid) -> BoxFuture<'_, BResult<()>> {
        self.managed(move |manager| manager.delete_key(id).map_err(BackendError::Key))
    }

    fn deployments_for_key(&self, id: Uuid) -> BoxFuture<'_, BResult<Vec<Deployment>>> {
        self.connection_op(move |vault| vault.deployments_for_key(id))
    }

    fn deployments_for_connection(&self, id: Uuid) -> BoxFuture<'_, BResult<Vec<Deployment>>> {
        self.connection_op(move |vault| vault.deployments_for_connection(id))
    }

    fn deployment_writes(&self) -> Vec<Uuid> {
        self.manager().map(|manager| manager.deployment_writes()).unwrap_or_default()
    }

    fn deploy(&self, connection: Uuid, key: Uuid, request: DeployRequest) -> BoxFuture<'_, BResult<Deployment>> {
        let manager = self.manager();
        Box::pin(async move {
            let result = manager?.deploy(connection, key, request).await;
            match &result {
                Ok(d) if matches!(d.write, WriteStatus::Failed | WriteStatus::Unsupported) || d.verify == VerifyStatus::Rejected => {
                    log::error!(target: "keystore", "deploy conn={connection} key={key} fingerprint={} write={:?} verify={:?}", d.fingerprint, d.write, d.verify)
                }
                Ok(d) => {
                    log::info!(target: "keystore", "deploy conn={connection} key={key} fingerprint={} write={:?} verify={:?}", d.fingerprint, d.write, d.verify)
                }
                Err(ManagerError::Connect(_) | ManagerError::Channel(_) | ManagerError::HostKey { .. } | ManagerError::HostKeyUnexpected { .. }) => {}
                Err(_) => log::error!(target: "keystore", "deploy failed conn={connection} key={key}"),
            }
            result.map_err(BackendError::Manager)
        })
    }

    fn recheck(&self, connection: Uuid, deployment: Uuid, expected: Deployment) -> BoxFuture<'_, BResult<Deployment>> {
        let manager = self.manager();
        Box::pin(async move { manager?.recheck(connection, deployment, expected).await.map_err(BackendError::Manager) })
    }

    fn revoke(&self, connection: Uuid, deployment: Uuid, expected: Deployment, manual: bool) -> BoxFuture<'_, BResult<Deployment>> {
        let manager = self.manager();
        let guard = if manual { Guard::Manual } else { Guard::Probe };
        Box::pin(async move {
            let key = expected.key;
            let result = manager?.revoke(connection, deployment, expected, guard).await;
            match &result {
                Ok(d) if matches!(d.revoke, Some(RevokeStatus::Kept(_))) => {
                    log::error!(target: "keystore", "revoke conn={connection} key={key} fingerprint={} status={:?}", d.fingerprint, d.revoke)
                }
                Ok(d) => log::info!(target: "keystore", "revoke conn={connection} key={key} fingerprint={} status={:?}", d.fingerprint, d.revoke),
                Err(ManagerError::Connect(_) | ManagerError::Channel(_) | ManagerError::HostKey { .. } | ManagerError::HostKeyUnexpected { .. }) => {}
                Err(_) => log::error!(target: "keystore", "revoke failed conn={connection} key={key}"),
            }
            result.map_err(BackendError::Manager)
        })
    }

    fn change_root(&self, access: RootAccess, new_root: RootKey, password: Option<Zeroizing<String>>) -> BoxFuture<'_, BResult<RootChangeOutcome>> {
        let backend = self.me.upgrade().unwrap();
        Box::pin(async move {
            let (unlocked, password) = self
                .keychain(move |chain| {
                    let unlocked = chain.unlock(unlock(&password))?;
                    Ok((unlocked, password))
                })
                .await?;
            let guard = access.commit().await;
            self.blocking(move || {
                let _guard = guard;
                let engine = &backend.engine;
                let commit = engine.commit();
                access.check_root(root_key_id(unlocked.root()))?;
                let ready = engine.ready()?;
                let slot = password.as_ref().zip(unlocked.password_params).map(|(pw, params)| (pw.as_bytes(), params));
                let result = ready.manager.change_root(&unlocked, &new_root, slot);
                if result.is_err() && ready.vault.lock().unwrap().needs_restart() {
                    engine.interrupt_root_change()?;
                    drop(commit);
                    access.interrupted();
                    return Err(BackendError::Vault(VaultError::RootChangeInterrupted));
                }
                result.map_err(BackendError::Manager)?;
                drop(commit);
                Ok(engine.runtime.block_on(access.switched(root_key_id(&new_root))))
            })
            .await
        })
    }

    fn unlock_recovery(&self, words: Zeroizing<String>) -> BoxFuture<'_, BResult<RootKey>> {
        self.keychain(move |chain| Ok(chain.unlock(Unlock::Recovery(&words))?.root().clone()))
    }

    fn trusted_host_keys(&self, endpoint: Endpoint) -> BoxFuture<'_, BResult<Vec<PublicKey>>> {
        self.connection_op(move |vault| vault.trusted_host_keys(&endpoint))
    }

    fn remove_host_key(&self, endpoint: Endpoint, key: PublicKey) -> BoxFuture<'_, BResult<()>> {
        self.connection_op(move |vault| vault.remove_host_key(&endpoint, &key))
    }

    fn all_host_keys(&self) -> BoxFuture<'_, BResult<Vec<rokan_core::trust_store::TrustedHostKey>>> {
        self.connection_op(|vault| vault.all_trusted_host_keys())
    }

    fn resolve_host_key(
        &self,
        connection: Uuid,
        revision: u64,
        endpoint: Endpoint,
        key: PublicKey,
        seen: TrustKind,
        shown: Vec<String>,
    ) -> BoxFuture<'_, BResult<()>> {
        let manager = self.manager();
        Box::pin(async move {
            manager?
                .resolve_host_key(connection, revision, &endpoint, &key, seen, &shown)
                .await
                .map_err(BackendError::Manager)
        })
    }

    fn test_connection(
        &self,
        prompt: Uuid,
        saved: Option<(Uuid, u64)>,
        draft: ConnectionDraft,
        password: SecretChange,
        proxy_password: SecretChange,
    ) -> BoxFuture<'_, BResult<TrialReport>> {
        let manager = self.manager();
        Box::pin(async move {
            manager?
                .test_connection(prompt, saved, draft, password, proxy_password)
                .await
                .map_err(BackendError::Manager)
        })
    }

    fn home(&self) -> PathBuf {
        self.home.clone()
    }

    fn import_sources(&self) -> BoxFuture<'_, BResult<Vec<SourceProbe>>> {
        let ready = self.engine.ready().map(drop);
        let (home, local_user) = (self.home.clone(), self.local_user.clone());
        Box::pin(async move {
            ready?;
            self.blocking(move || {
                let probe = |kind, path: Option<PathBuf>, exists: fn(&Path) -> bool| SourceProbe {
                    kind,
                    exists: path.as_deref().is_some_and(exists),
                    path,
                    count: None,
                };
                let counted = |probe: SourceProbe, source: fn(PathBuf) -> ImportSource| SourceProbe {
                    count: probe
                        .path
                        .clone()
                        .filter(|_| probe.exists)
                        .and_then(|path| read_source(source(path), home.clone(), local_user.clone()).ok())
                        .map(|batch| batch.records.len() as u32),
                    ..probe
                };
                Ok(vec![
                    counted(probe(SourceKind::SshConfig, Some(home.join(".ssh/config")), Path::is_file), |config| {
                        ImportSource::SshConfig { config }
                    }),
                    counted(probe(SourceKind::FinalShell, finalshell::default_dir(&home), Path::is_dir), |dir| {
                        ImportSource::FinalShell { dir }
                    }),
                    probe(SourceKind::Csv, None, Path::exists),
                    probe(SourceKind::Json, None, Path::exists),
                ])
            })
            .await
        })
    }

    fn read_import(&self, source: ImportSource) -> BoxFuture<'_, BResult<Batch>> {
        let ready = self.engine.ready().map(drop);
        let (home, local_user) = (self.home.clone(), self.local_user.clone());
        Box::pin(async move {
            ready?;
            self.blocking(move || read_source(source, home, local_user)).await
        })
    }

    fn preview_import(&self, batch: Arc<Batch>) -> BoxFuture<'_, BResult<ImportPreview>> {
        self.vault(move |vault| vault.preview_import(&batch).map_err(BackendError::Import))
    }

    fn commit_import(&self, batch: Arc<Batch>, choices: ImportChoices) -> BoxFuture<'_, BResult<ImportReport>> {
        self.vault(move |vault| vault.commit_import(&batch, &choices)
            .inspect(|r| log::info!(target: "import", "source={:?} created={} overwritten={} keys={} password_failed={} incomplete={} skipped={}", batch.source, r.created.len(), r.overwritten.len(), r.keys_imported.len(), r.password_failed.len(), r.incomplete.len(), batch.skipped.len()))
            .inspect_err(|_| log::error!(target: "import", "commit failed source={:?}", batch.source))
            .map_err(BackendError::Import))
    }

    fn open_ssh_terminal(
        &self,
        connection: Uuid,
        session: Uuid,
        keep: Option<Keep>,
        startup_once: Option<String>,
        io: (Arc<Terminal>, OutboundRx),
        events: SessionEvents,
    ) -> BoxFuture<'_, BResult<Box<dyn TerminalLink>>> {
        let manager = self.manager();
        Box::pin(async move {
            let manager = manager?;
            let open = match keep {
                Some(Keep { attach: true, .. }) => Some(Open::Attach),
                Some(_) if self.connection(connection).await?.is_some_and(|profile| profile.options.keep) => Some(Open::New),
                _ => None,
            };
            let owner = keep.zip(open).map_or(session, |(keep, _)| keep.name);
            let ssh = manager.open_terminal_with(connection, owner, open, startup_once, io, events).await;
            Ok(Box::new(ssh.map_err(BackendError::Manager)?) as Box<dyn TerminalLink>)
        })
    }

    fn open_local_terminal(&self, terminal: Arc<Terminal>, outbound: OutboundRx, _shell: LocalShell) -> BoxFuture<'_, BResult<Box<dyn TerminalLink>>> {
        let ready = self.engine.ready().map(drop);
        #[cfg(unix)]
        let (shell, args) = (self.shell.to_str().map(str::to_owned), self.shell_args.clone());
        #[cfg(windows)]
        let (shell, args) = {
            let (program, args) = match _shell {
                LocalShell::Auto => (self.shell.clone(), self.shell_args.clone()),
                choice => system_shell(choice),
            };
            (program.into_os_string().into_string().ok(), args)
        };
        let home = self.home.clone();
        Box::pin(async move {
            ready?;
            self.blocking(move || local_pty(terminal, outbound, shell, args, home)).await
        })
    }

    fn run_command(
        &self,
        connection: Uuid,
        route: rokan_core::ssh::Route,
        command: String,
        capture: rokan_core::ssh::CommandCapture,
        stopped: tokio::sync::watch::Receiver<bool>,
    ) -> BoxFuture<'_, BResult<rokan_core::ssh::CommandEnd>> {
        let manager = self.manager();
        Box::pin(async move {
            manager?
                .run_command(connection, route, command, capture, stopped)
                .await
                .map_err(BackendError::Manager)
        })
    }

    fn host_output(&self, connection: Uuid, route: rokan_core::ssh::Route, script: String) -> BoxFuture<'_, BResult<Option<Vec<u8>>>> {
        let manager = self.manager();
        Box::pin(async move {
            let manager = manager?;
            let spec = ExecSpec {
                connection,
                route,
                mode: Mode::NonInteractive,
                script: format!("/bin/sh -c {}", rokan_core::collect::quote(&script)),
                stdin_tail: None,
                timeout: Some(HOST_OUTPUT),
                stdout_limit: 4096,
                stderr_limit: 0,
                follow: true,
                stopped: manager.lock_changes(),
            };
            match manager.exec(spec).await {
                Ok(ran) => match ran.end {
                    CommandEnd::Exited(code) => Ok((code == Some(0)).then_some(ran.stdout)),
                    CommandEnd::TimedOut => Err(remote(SftpError::Timeout)),
                    CommandEnd::Stopped => Err(BackendError::Unavailable),
                },
                Err(ManagerError::Channel(ChannelError::Rejected(_) | ChannelError::Refused(_))) => Ok(None),
                Err(error) => Err(BackendError::Manager(error)),
            }
        })
    }

    fn kept(&self, connection: Uuid) -> BoxFuture<'_, BResult<Option<Vec<Kept>>>> {
        let manager = self.manager();
        Box::pin(async move { manager?.kept_of(connection).await.map_err(BackendError::Manager) })
    }

    fn end_kept(&self, line: Line, name: Uuid) -> BoxFuture<'_, BResult<()>> {
        let manager = self.manager();
        Box::pin(async move { manager?.end_kept(line, name).await.map_err(BackendError::Manager) })
    }
    fn forwards(&self) -> BoxFuture<'_, BResult<Vec<Forward>>> {
        self.connection_op(|vault| vault.list_forwards())
    }

    fn save_forward(&self, id: Option<Uuid>, draft: ForwardDraft) -> BoxFuture<'_, BResult<Forward>> {
        self.connection_op(move |vault| vault.save_forward(id, draft))
    }

    fn delete_forward(&self, id: Uuid) -> BoxFuture<'_, BResult<()>> {
        self.connection_op(move |vault| vault.delete_forward(id))
    }

    fn start_pin(&self, connection: Uuid, events: SessionEvents) -> BResult<Box<dyn PinLink>> {
        Ok(Box::new(self.manager()?.start_pin(connection, events)))
    }

    fn start_forward(&self, forward: Forward, interactive: bool, events: SessionEvents) -> BoxFuture<'_, BResult<Box<dyn ForwardLink>>> {
        let manager = self.manager();
        Box::pin(async move {
            let running = manager?
                .start_forward(&forward, mode(interactive), events)
                .await
                .map_err(BackendError::Manager)?;
            Ok(Box::new(running) as Box<dyn ForwardLink>)
        })
    }

    fn quick_commands(&self) -> BoxFuture<'_, BResult<Option<Vec<u8>>>> {
        self.vault(|vault| vault.quick_commands().map_err(BackendError::Vault))
    }

    fn save_quick_commands(&self, bytes: Vec<u8>) -> BoxFuture<'_, BResult<()>> {
        self.vault(move |vault| vault.save_quick_commands(&bytes).map_err(BackendError::Vault))
    }

    fn commands(&self) -> BoxFuture<'_, BResult<Vec<Command>>> {
        self.vault(|vault| vault.list_commands().map_err(BackendError::Vault))
    }

    fn record_command(&self, line: String) -> BoxFuture<'_, BResult<Vec<Command>>> {
        self.vault(move |vault| vault.record_command(&line).map_err(BackendError::Vault))
    }

    fn delete_command(&self, id: Uuid) -> BoxFuture<'_, BResult<()>> {
        self.vault(move |vault| vault.delete_command(id).map_err(BackendError::Vault))
    }

    fn clear_commands(&self) -> BoxFuture<'_, BResult<()>> {
        self.vault(|vault| vault.clear_commands().map_err(BackendError::Vault))
    }

    fn costs(&self) -> BoxFuture<'_, BResult<Vec<Cost>>> {
        self.access(Vault::costs)
    }

    fn save_costs(&self, costs: Vec<(Option<Uuid>, CostEntry)>) -> BoxFuture<'_, BResult<Vec<Cost>>> {
        self.access(move |vault| vault.save_costs(&costs))
    }

    fn delete_cost(&self, id: Uuid) -> BoxFuture<'_, BResult<()>> {
        self.access(move |vault| vault.delete_cost(id))
    }

    fn look_up_domain(&self, name: String) -> BoxFuture<'_, Result<Found, Fault>> {
        let registries = self.registries.clone();
        Box::pin(async move {
            let cancel = Arc::new(Cancel::default());
            let _abort = AbortOnDrop(cancel.clone());
            let answer = tokio::task::spawn_blocking(move || registries.look_up(&name, cancel)).await;
            answer.unwrap_or(Err(Fault::Offline))
        })
    }

    fn exchange_rates(&self) -> BoxFuture<'_, BResult<Vec<u8>>> {
        Box::pin(self.blocking(registry::exchange_rates))
    }

    fn recent_paths(&self) -> BoxFuture<'_, BResult<Vec<RecentPath>>> {
        self.vault(|vault| vault.list_recent_paths().map_err(BackendError::Vault))
    }

    fn record_recent_paths(&self, connection: Uuid, used: Vec<(bool, String)>) -> BoxFuture<'_, BResult<Vec<RecentPath>>> {
        self.vault(move |vault| vault.record_recent_paths(connection, &used).map_err(BackendError::Vault))
    }

    fn delete_recent_path(&self, id: Uuid) -> BoxFuture<'_, BResult<()>> {
        self.vault(move |vault| vault.delete_recent_path(id).map_err(BackendError::Vault))
    }

    fn open_files(&self, connection: Uuid, interactive: bool, route: Option<Route>) -> BoxFuture<'_, BResult<Arc<dyn FilesLink>>> {
        let manager = self.manager();
        Box::pin(async move {
            let (sftp, route, windows) = manager?
                .sftp_routed(connection, route.as_ref(), mode(interactive))
                .await
                .map_err(BackendError::Manager)?;
            Ok(Arc::new(SftpLink { sftp, route, windows }) as Arc<dyn FilesLink>)
        })
    }

    fn list_ahead(&self, route: Route, dir: String, link: bool) -> BoxFuture<'_, Option<Vec<Entry>>> {
        let manager = self.manager();
        Box::pin(async move { manager.ok()?.list_ahead(&route, &dir, link, LIST_LIMIT).await })
    }

    fn local_entry(&self, path: PathBuf) -> BoxFuture<'_, BResult<LocalEntry>> {
        self.local_io(move || local_entry(&path))
    }

    fn local_tree(&self, root: PathBuf) -> BoxFuture<'_, BResult<Tree>> {
        self.local_io(move || rokan_core::ssh::local_tree(&root).map_err(BackendError::File))
    }

    fn make_local_dir(&self, path: PathBuf) -> BoxFuture<'_, BResult<()>> {
        self.local_io(move || make_local_dir(&path))
    }

    fn remove_local(&self, path: PathBuf) -> BoxFuture<'_, BResult<()>> {
        self.local_io(move || remove_local(&path))
    }

    fn edits_dir(&self) -> PathBuf {
        self.engine.data_dir.join("edits")
    }

    fn start_transfer(&self, request: TransferRequest, interactive: bool, events: TransferEvents) -> Box<dyn TransferLink> {
        match self.manager() {
            Ok(manager) => Box::new(Transfer {
                running: manager.start_transfer(request, mode(interactive), events),
                manager,
            }),
            Err(_) => {
                events(TransferEvent::Finished(Err(FileError::Connection(ManagerError::Locked))));
                Box::new(Unready)
            }
        }
    }

    fn limit_transfers(&self, bytes_per_second: u64) {
        rokan_core::ssh::limit_transfers(bytes_per_second);
    }

    fn cert_modified(&self, line: Line, id: String) -> BoxFuture<'_, Option<u64>> {
        let manager = self.manager();
        Box::pin(async move { manager.ok()?.cert_modified(line, id).await })
    }

    fn ssh_link(&self, _connection: Uuid, line: Line) -> BoxFuture<'_, Option<rokan_core::collect::manage::SshLink>> {
        let manager = self.manager();
        Box::pin(async move {
            let Ok(manager) = manager else { return None };
            manager.ssh_link(line).await
        })
    }

    fn save_ssh_port(&self, _connection: Uuid, line: Line, port: u16) -> BoxFuture<'_, bool> {
        let manager = self.manager();
        Box::pin(async move {
            let Ok(manager) = manager else { return false };
            manager.save_ssh_port(line, port).await
        })
    }
    fn reachable(&self, _connection: Uuid, line: Line, port: Option<u16>) -> BoxFuture<'_, bool> {
        let manager = self.manager();
        Box::pin(async move {
            let Ok(manager) = manager else { return false };
            manager.reachable(line, port).await
        })
    }

    fn manage(
        &self,
        _connection: Uuid,
        line: Line,
        request: rokan_core::collect::manage::ManageRequest,
        chunks: Option<tokio::sync::mpsc::Sender<Vec<u8>>>,
    ) -> BoxFuture<'_, Result<Vec<u8>, rokan_core::ssh::ManageFault>> {
        let manager = self.manager();
        Box::pin(async move {
            manager
                .map_err(|_| rokan_core::ssh::ManageFault::Unavailable)?
                .manage(line, request, chunks)
                .await
        })
    }

    fn addresses(&self, name: String) -> BoxFuture<'_, Vec<std::net::IpAddr>> {
        Box::pin(async move {
            let found = tokio::net::lookup_host((name, 0)).await;
            found.map_or_else(|_| Vec::new(), |found| found.map(|address| address.ip()).collect())
        })
    }

    fn local_route(&self, request: RouteRequest, updates: tokio::sync::mpsc::Sender<RouteUpdate>) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            let _ = tokio::task::spawn_blocking(move || {
                let outcome = rokan_probe::run(&request, &mut |report| match report {
                    Some(report) => updates.blocking_send(RouteUpdate::Report(report.clone())).is_ok(),
                    None => !updates.is_closed(),
                });
                if let Err(fault) = outcome {
                    let _ = updates.blocking_send(RouteUpdate::Failed(fault));
                }
            })
            .await;
        })
    }

    fn bench_results(&self) -> BoxFuture<'_, BResult<Vec<rokan_core::vault::secrets::BenchResult>>> {
        self.access(Vault::list_bench_results)
    }

    fn save_bench_result(&self, result: rokan_core::vault::secrets::BenchResult, endpoint: Option<Endpoint>) -> BoxFuture<'_, BResult<Option<i64>>> {
        self.access(move |vault| vault.save_bench_result(&result, endpoint.as_ref()))
    }

    fn bench_start(&self, line: Line, spec: rokan_bench::Spec) -> BoxFuture<'_, Result<Box<dyn super::BenchLink>, rokan_core::ssh::BenchFault>> {
        let manager = self.manager();
        Box::pin(async move {
            let manager = manager.map_err(|_| rokan_core::ssh::BenchFault::Link("unavailable".into()))?;
            Ok(Box::new(manager.bench_run(line, spec).await?) as Box<dyn super::BenchLink>)
        })
    }

    fn local_arm_cpu(&self) -> Option<rokan_host::ArmCpu> {
        #[cfg(target_os = "macos")]
        return Some(rokan_host::arm_cpu());
        #[cfg(not(target_os = "macos"))]
        None
    }

    fn host_info(&self) -> BoxFuture<'_, BResult<super::HostInfo>> {
        self.access(Vault::list_host_info)
    }

    fn save_host_info(&self, connection: Uuid, endpoint: Option<Endpoint>, info: Info) -> BoxFuture<'_, BResult<Option<i64>>> {
        self.access(move |vault| vault.save_host_info(connection, endpoint.as_ref(), &info))
    }

    fn open_monitor(&self, connection: Uuid, line: Line) -> BoxFuture<'_, Result<Arc<dyn MonitorLink>, MonitorError>> {
        if connection == crate::monitor::LOCAL {
            return Box::pin(async { Ok(Arc::new(super::local::LocalLink(self.engine.runtime.clone())) as Arc<dyn MonitorLink>) });
        }
        let manager = self.manager();
        Box::pin(async move {
            let collector = manager.map_err(MonitorError::Failed)?.collector(line).await.map_err(monitor_error)?;
            Ok(Arc::new(collector) as Arc<dyn MonitorLink>)
        })
    }

    fn line_endpoint(&self, _connection: Uuid, line: Line) -> Option<(String, Endpoint)> {
        self.manager().ok()?.line_endpoint(line)
    }

    fn line_windows(&self, _connection: Uuid, line: Line) -> bool {
        self.manager().is_ok_and(|manager| manager.line_windows(line))
    }

    fn open_desktop(&self, _connection: Uuid, line: Line) -> BoxFuture<'_, Result<Box<dyn DesktopLink>, ManageFault>> {
        let manager = self.manager();
        Box::pin(async move {
            let desktop = manager.map_err(|_| ManageFault::Timeout)?.desktop(line).await?;
            Ok(Box::new(desktop) as Box<dyn DesktopLink>)
        })
    }

    fn desktop_settings(&self, _connection: Uuid, line: Line) -> BoxFuture<'_, Result<DesktopSettings, ManageFault>> {
        let manager = self.manager();
        Box::pin(async move { manager.map_err(|_| ManageFault::Timeout)?.desktop_settings(line).await })
    }

    fn set_desktop_preview(&self, _connection: Uuid, line: Line, on: bool) -> BoxFuture<'_, Result<DesktopSettings, ManageFault>> {
        let manager = self.manager();
        Box::pin(async move { manager.map_err(|_| ManageFault::Timeout)?.set_desktop_preview(line, on).await })
    }

    fn allow_desktop_use(&self, _connection: Uuid, line: Line, on: bool) -> BoxFuture<'_, Result<DesktopSettings, ManageFault>> {
        let manager = self.manager();
        Box::pin(async move { manager.map_err(|_| ManageFault::Timeout)?.allow_desktop_use(line, on).await })
    }

    fn agent_probe(&self, _connection: Uuid, line: Line) -> BoxFuture<'_, Result<Option<AgentInfo>, AgentFault>> {
        let manager = self.manager();
        let agents = self.agents.clone();
        Box::pin(async move {
            if agents.is_none() {
                return Ok(None);
            }
            let probe = manager.map_err(|_| AgentFault::Other)?.agent_probe(line).await.map_err(fault)?;
            let target = probe.target.ok_or(AgentFault::Failed(rokan_core::ssh::AgentFailure::UnsupportedSystem))?;
            let ours = self.blocking(move || Ok(sum(agents.as_deref(), target))).await.ok().flatten();
            Ok(ours.map(|digest| AgentInfo {
                target,
                installed: Installed::classify(&probe, digest),
                foreign: probe.foreign,
                version: probe.version,
                init: probe.init,
                root: probe.root,
                others: probe.others,
            }))
        })
    }

    fn agent_install(&self, _connection: Uuid, line: Line, target: AgentTarget, password: Option<Zeroizing<String>>) -> BoxFuture<'_, Result<(), AgentFault>> {
        let manager = self.manager();
        Box::pin(async move {
            let manager = manager.map_err(|_| AgentFault::Other)?;
            manager.agent_install(line, self.agent_binary(target).await?, password).await.map_err(fault)
        })
    }

    fn agent_upgrade(&self, _connection: Uuid, line: Line, target: AgentTarget) -> BoxFuture<'_, Result<(), AgentFault>> {
        let manager = self.manager();
        Box::pin(async move {
            let manager = manager.map_err(|_| AgentFault::Other)?;
            manager.agent_upgrade(line, self.agent_binary(target).await?).await.map_err(fault)
        })
    }

    fn agent_uninstall(&self, _connection: Uuid, line: Line, password: Option<Zeroizing<String>>) -> BoxFuture<'_, Result<(), AgentFault>> {
        let manager = self.manager();
        Box::pin(async move { manager.map_err(|_| AgentFault::Other)?.agent_uninstall(line, password).await.map_err(fault) })
    }

    fn has_windows_agent(&self) -> bool {
        let target = AgentTarget {
            system: AgentSystem::Windows,
            arch: AgentArch::X86_64,
        };
        agent_file(self.agents.as_deref(), target).is_some_and(|path| path.is_file())
    }

    fn openssh_source(&self, _connection: Uuid, line: Line) -> BoxFuture<'_, Option<OpensshSource>> {
        let manager = self.manager();
        Box::pin(async move { manager.ok()?.openssh_source(line).await })
    }

    fn remove_openssh(&self, _connection: Uuid, line: Line) -> BoxFuture<'_, BResult<OpensshRemoval>> {
        let manager = self.manager();
        Box::pin(async move { manager?.remove_openssh(line).await.map_err(BackendError::Manager) })
    }

    fn upload(&self, _connection: Uuid, line: Line, bytes: Arc<[u8]>) -> BoxFuture<'_, Result<Upload, AgentFault>> {
        let manager = self.manager();
        Box::pin(async move { manager.map_err(|_| AgentFault::Other)?.upload_file(line, bytes).await.map_err(fault) })
    }

    fn remove_upload(&self, _connection: Uuid, line: Line, upload: Upload) -> BoxFuture<'_, ()> {
        let manager = self.manager();
        Box::pin(async move {
            if let Ok(manager) = manager {
                manager.remove_upload(line, &upload).await;
            }
        })
    }
}

#[cfg(test)]
mod tests {
    #[cfg(target_os = "linux")]
    #[test]
    fn a_file_the_trash_refuses_is_an_error() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let [gio, file, bin] = ["gio", "-secret.env", "bin"].map(|name| dir.path().join(name));
        let path = file.to_str().unwrap();
        fs::write(&file, "X=1").unwrap();
        assert!(trash(gio.as_ref(), path).is_err());
        for (script, moved) in [("echo refused >&2; exit 1".to_owned(), false), (format!("mv \"$3\" '{}'", bin.display()), true)] {
            fs::write(&gio, format!("#!/bin/sh\n{script}\n")).unwrap();
            fs::set_permissions(&gio, fs::Permissions::from_mode(0o700)).unwrap();
            assert_eq!(trash(gio.as_ref(), path).is_ok(), moved);
            assert_eq!((file.exists(), bin.exists()), (!moved, moved));
        }
    }

    use super::*;
    use rokan_core::connections::AuthRef;
    use rokan_core::keystore::MemoryKeyStore;
    use rokan_core::ssh::HostKeyPrompt;
    use rokan_core::ssh::KbdRequest;
    use rokan_ssh_testkit::{ExecAnswers, ServerConfig, SftpConfig, TestServer};
    use std::future::ready;
    use std::sync::mpsc;
    use tokio::time::timeout;

    #[test]
    fn trash_shell_paths() {
        for (input, expected) in [
            (r"C:\张 三\smoke.env", Some(r"C:\张 三\smoke.env")),
            (r"\\?\C:\张 三\smoke.env", Some(r"C:\张 三\smoke.env")),
            (r"\\?\UNC\server\share\smoke.env", Some(r"\\server\share\smoke.env")),
            (r"\\?\Volume{123}\file", None),
            (r"\\?\C:\other. ", None),
            (r"\\.\PhysicalDrive0", None),
            ("C:\\x\0.env", None),
        ] {
            assert_eq!(shell_path(input).ok().as_deref(), expected.map(Path::new));
        }
    }

    #[test]
    fn local_user_reads_platform_variables() {
        for (os, username, user, expected) in [
            ("windows", "张 三", "user", Some("张 三")),
            ("windows", "", "user", None),
            ("macos", "win", "user", Some("user")),
            ("macos", "win", "", Some("login")),
        ] {
            let actual = local_user_in(os, |key| {
                Some(
                    match key {
                        "USERNAME" => username,
                        "USER" => user,
                        "LOGNAME" => "login",
                        _ => panic!("unexpected variable {key}"),
                    }
                    .to_owned(),
                )
            });
            assert_eq!(actual.as_deref(), expected);
        }
    }

    struct NoPrompts;

    impl UserPrompts for NoPrompts {
        fn confirm_new_host_key<'a>(&'a self, _: &'a HostKeyPrompt) -> BoxFuture<'a, bool> {
            Box::pin(ready(false))
        }

        fn password<'a>(&'a self, _: Uuid, _: &'a str) -> BoxFuture<'a, Option<Zeroizing<String>>> {
            Box::pin(ready(None))
        }

        fn keyboard_interactive<'a>(&'a self, _: Uuid, _: &'a KbdRequest) -> BoxFuture<'a, Option<Vec<Zeroizing<String>>>> {
            Box::pin(ready(None))
        }

        fn banner(&self, _: Uuid, _: Uuid, _: &str) {}
    }

    fn backend(data: &Path, home: &Path) -> Arc<RealBackend> {
        backend_on(data, home, Arc::new(MemoryKeyStore::new()))
    }

    fn backend_on(data: &Path, home: &Path, keystore: Arc<dyn KeyStore>) -> Arc<RealBackend> {
        backend_with(data, home, keystore, Arc::new(MemoryKeyStore::new()))
    }

    fn backend_with(data: &Path, home: &Path, keystore: Arc<dyn KeyStore>, restore_item: Arc<dyn KeyStore>) -> Arc<RealBackend> {
        let config = RealConfig {
            tools_endpoint: data.join("tools.sock"),
            data_dir: data.to_owned(),
            home: home.to_owned(),
            agents: None,
            keystore: Ok(keystore),
            restore_item: Ok(restore_item),
            local_user: None,
            shell: "/bin/sh".into(),
            shell_args: Vec::new(),
        };
        RealBackend::new(config, Handle::current())
    }

    async fn ready_backend(data: &Path, home: &Path) -> Arc<RealBackend> {
        let backend = backend(data, home);
        backend.lock_data_dir().await.unwrap();
        backend.open_vault(Arc::new(NoPrompts)).await.unwrap();
        backend
    }

    #[tokio::test]
    async fn data_directories_do_not_share_a_key() {
        let (home, first, second) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let mut service = std::collections::HashMap::<String, Arc<MemoryKeyStore>>::new();
        let mut on = |dir: &Path| {
            let [main, restore] = super::super::keystore::items(dir, first.path()).map(|item| service.entry(item).or_default().clone());
            backend_with(dir, home.path(), main, restore)
        };
        let open = async |backend: &RealBackend| {
            backend.lock_data_dir().await.unwrap();
            let opened = backend.open_vault(Arc::new(NoPrompts)).await;
            assert!(matches!(opened, Ok(OpenState::Ready { locked: false, .. })), "{opened:?}");
        };
        let kept = on(first.path());
        open(&kept).await;
        kept.save_connection(None, draft("kept"), None, SecretChange::Set("secret".to_owned().into()), SecretChange::Keep)
            .await
            .unwrap();
        kept.release();

        let other = on(second.path());
        open(&other).await;
        let ready = other.engine.ready().unwrap();
        let unlocked = ready.vault.lock().unwrap().keychain().unlock(Unlock::Stored).unwrap();
        ready.manager.change_root(&unlocked, &RootKey::generate().unwrap(), None).unwrap();
        drop(ready);
        other.release();

        let kept = on(first.path());
        open(&kept).await;
        assert_eq!(kept.connections().await.unwrap().len(), 1);
    }

    fn draft(name: &str) -> ConnectionDraft {
        crate::testing::draft(name, &format!("{name}.example"), vec![AuthRef::Password], Vec::new())
    }

    async fn served(backend: &RealBackend, home: &Path, answers: &ExecAnswers) -> (TestServer, ConnectionProfile) {
        let config = ServerConfig {
            sftp: Some(SftpConfig::new(home.to_owned())),
            exec_answers: Some(answers.clone()),
            ..Default::default()
        };
        let public = config.host_key.public_key().clone();
        let server = TestServer::start(config).await;
        let mut d = draft("web");
        d.user = "u".into();
        d.host = "127.0.0.1".into();
        d.port = server.port();
        let password = SecretChange::Set(Zeroizing::new(server.exec_password().unwrap().to_owned()));
        let profile = backend.save_connection(None, d, None, password, SecretChange::Keep).await.unwrap();
        let endpoint = Endpoint {
            host: profile.host.clone(),
            port: profile.port,
        };
        backend
            .engine
            .ready()
            .unwrap()
            .vault
            .lock()
            .unwrap()
            .trust_host_key_if_unknown(&endpoint, &public)
            .unwrap();
        (server, profile)
    }

    #[tokio::test]
    async fn policy_or_grant_changes_end_active_tool_calls() {
        for grant in [false, true] {
            let (data, home) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
            let backend = ready_backend(data.path(), home.path()).await;
            let answers = ExecAnswers::new();
            let _hold = answers.hold("");
            let (_server, profile) = served(&backend, home.path(), &answers).await;
            let scope = access::Scope::Connections(vec![profile.id]);
            let mut ids = vec![];
            if grant {
                backend
                    .save_platform_secret(
                        None,
                        rokan_core::platform_secrets::SecretDraft {
                            name: "cloud".into(),
                            platform: rokan_core::platform_secrets::Platform::Aws,
                            note: String::new(),
                            vars: vec![],
                        },
                    )
                    .await
                    .unwrap();
                ids.push(backend.platform_secrets().await.unwrap()[0].0.id);
            }
            let (key, secret) = backend
                .create_access_key("ops".into(), access::Tier::Full, access::DesktopTier::None, scope.clone(), None, ids.clone())
                .await
                .unwrap();
            let tools = backend.tools.clone();
            let mut task = tokio::spawn(async move {
                tools
                    .call(
                        &secret,
                        rokan_tools_proto::ToolName::Exec,
                        serde_json::json!({"connection":"web","command":"example"}),
                    )
                    .await
            });
            timeout(Duration::from_secs(5), async {
                while answers.requests().iter().all(|(_, input)| input.is_empty()) {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            })
            .await
            .unwrap();
            backend
                .update_access_key(key.id, "new".into(), key.tier, key.desktop, scope.clone(), None, ids)
                .await
                .unwrap();
            assert!(timeout(Duration::from_millis(50), &mut task).await.is_err());
            backend
                .update_access_key(key.id, "new".into(), key.tier, key.desktop, scope, (!grant).then_some(1), vec![])
                .await
                .unwrap();
            let err = timeout(Duration::from_secs(2), task).await.unwrap().unwrap().unwrap_err();
            assert_eq!(err.code, rokan_tools_proto::ErrorCode::RemoteStateUnknown, "grant={grant}");
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn backend_lock_waits_for_root_commit() {
        let (data, home) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let backend = ready_backend(data.path(), home.path()).await;
        let (entered, started) = tokio::sync::oneshot::channel();
        let (release, held) = mpsc::channel();
        let engine = backend.engine.clone();
        let holding = tokio::task::spawn_blocking(move || {
            let _commit = engine.commit();
            entered.send(()).unwrap();
            let _ = held.recv();
        });
        started.await.unwrap();
        let mut locking = tokio::spawn({
            let backend = backend.clone();
            async move { backend.lock().await }
        });
        assert!(timeout(Duration::from_millis(150), &mut locking).await.is_err());
        assert!(!backend.manager().unwrap().is_locked());
        release.send(()).unwrap();
        holding.await.unwrap();
        locking.await.unwrap().unwrap();
        assert!(backend.manager().unwrap().is_locked());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn vault_lifecycle_rejects_unready_reads_and_pending_writes_after_release() {
        let (data, home) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let keystore: Arc<dyn KeyStore> = Arc::new(MemoryKeyStore::new());
        let first = backend_on(data.path(), home.path(), keystore.clone());

        let unready = |opened: Result<Arc<dyn MonitorLink>, MonitorError>| matches!(opened, Err(MonitorError::Failed(BackendError::Unavailable)));
        assert!(unready(first.open_monitor(Uuid::from_u128(7), Line(1)).await));
        first.lock_data_dir().await.unwrap();
        assert!(unready(first.open_monitor(Uuid::from_u128(7), Line(1)).await));
        assert!(matches!(
            first.open_vault(Arc::new(NoPrompts)).await,
            Ok(OpenState::Ready { locked: false, .. })
        ));
        assert!(!first.protection().await.unwrap());
        first.record_command("ls".into()).await.unwrap();
        let connection = first
            .save_connection(None, draft("srv"), None, SecretChange::Keep, SecretChange::Keep)
            .await
            .unwrap()
            .id;
        first.record_recent_paths(connection, vec![(true, "/srv".into())]).await.unwrap();
        first.set_password(None, Zeroizing::new("pw".into())).await.unwrap().write().await.unwrap();
        assert!(first.protection().await.unwrap());

        first.lock().await.unwrap();
        let root = first.derive_root(Zeroizing::new("pw".into())).await.unwrap();
        let removing = first.remove_password(Zeroizing::new("pw".into())).await.unwrap();
        let manager = first.manager().unwrap();
        let installing = first.install_root(root);
        first.release();
        assert!(matches!(installing.await, Err(BackendError::Unavailable)));
        assert!(manager.is_locked());
        assert!(matches!(removing.write().await, Err(BackendError::Unavailable)));
        drop((first, manager));

        let second = backend_on(data.path(), home.path(), keystore);
        second.lock_data_dir().await.unwrap();
        assert!(matches!(
            second.open_vault(Arc::new(NoPrompts)).await,
            Ok(OpenState::Ready { locked: true, .. })
        ));
        assert!(second.commands().await.is_err());
        assert!(second.recent_paths().await.is_err());
        let deriving = tokio::spawn({
            let second = second.clone();
            async move { second.derive_root(Zeroizing::new("pw".into())).await }
        });
        let meanwhile = timeout(Duration::from_secs(2), async {
            second.save_settings(b"{}".to_vec()).await.unwrap();
            second.connections().await.unwrap()
        });
        assert_eq!(meanwhile.await.expect("a settings write or a metadata read waited for Argon2").len(), 1);
        assert!(!deriving.is_finished());
        let root = deriving.await.unwrap().unwrap();
        second.install_root(root).await.unwrap();
        let lines: Vec<String> = second.commands().await.unwrap().into_iter().map(|command| command.line).collect();
        assert_eq!(lines, ["ls"]);
        let recent: Vec<(Uuid, bool, String)> = second
            .recent_paths()
            .await
            .unwrap()
            .into_iter()
            .map(|recent| (recent.connection, recent.folder, recent.path))
            .collect();
        assert_eq!(recent, [(connection, true, "/srv".to_owned())]);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn real_unlock_falls_back_to_the_stored_slot() {
        let (data, home) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let backend = ready_backend(data.path(), home.path()).await;
        backend.set_password(None, Zeroizing::new("pw".into())).await.unwrap().write().await.unwrap();
        let removing = backend.remove_password(Zeroizing::new("pw".into())).await.unwrap();
        assert!(backend.protection().await.unwrap());
        backend.lock().await.unwrap();
        removing.write().await.unwrap();
        assert!(!backend.protection().await.unwrap());
        assert!(backend.commands().await.is_err());
        let root = backend.derive_root(Zeroizing::new("anything".into())).await.unwrap();
        backend.install_root(root).await.unwrap();
        assert!(backend.commands().await.unwrap().is_empty());
    }

    mod backup_tests {
        use super::*;

        #[tokio::test]
        async fn paused_key_is_rejected() {
            let data = tempfile::tempdir().unwrap();
            let home = tempfile::tempdir().unwrap();
            let backend = ready_backend(data.path(), home.path()).await;
            let profile = backend
                .save_connection(None, draft("test"), None, SecretChange::Keep, SecretChange::Keep)
                .await
                .unwrap();
            let (key, secret) = backend
                .create_access_key(
                    "test".into(),
                    access::Tier::Full,
                    access::DesktopTier::None,
                    access::Scope::Connections(vec![profile.id]),
                    None,
                    vec![],
                )
                .await
                .unwrap();
            let outside = tempfile::tempdir().unwrap();
            let file = outside.path().join("test.rokanbackup");
            backend.export_backup(file.clone(), None, b"{}".to_vec()).await.unwrap();
            let Ok(Inspection::Ready(checked)) = backend.inspect_backup(file, None, None).await else {
                panic!()
            };
            checked.stage.stage(b"{}".to_vec(), None, None).await.unwrap();
            let config = backend_with(
                data.path(),
                home.path(),
                backend.keystore.clone().unwrap(),
                backend.restore_item.clone().unwrap(),
            );
            backend.release();
            drop(backend);
            fs::remove_file(data.path().join("device-id")).unwrap();
            let rec = Arc::new(crate::testing::Recorder::default());
            let app = crate::app::App::with_backend(config.clone(), rec.clone(), Handle::current());
            app.start(crate::testing::system("en-US"));
            rec.until(|_| app.state().boot != crate::app::BootState::Starting).await;
            assert_eq!(app.paused_key_count().await.unwrap(), 1);
            assert!(app.ai().keys().await.unwrap()[0].paused);
            let err = config.tools.list(&secret).await.err().unwrap();
            assert_eq!(err.message, crate::i18n::t("error-access-paused"));
            app.resume_keys(vec![key.id.to_string()]).await.unwrap();
            assert_eq!(app.paused_key_count().await.unwrap(), 0);
            assert!(config.tools.list(&secret).await.is_ok());
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn real_export_and_restore_across_data_dirs() {
        use crate::app::{App, BootState, Listener, ModelId};

        struct Quiet;
        impl Listener for Quiet {
            fn changed(&self, _: ModelId) {}
            fn clipboard(&self, _: String, _: u64, _: String) {}
        }

        let (a, b, home, outside) = (
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
            tempfile::tempdir().unwrap(),
        );
        let file = outside.path().join("a.rokanbackup");
        let source = ready_backend(a.path(), home.path()).await;
        let password = SecretChange::Set(Zeroizing::new("synthetic-secret-3".into()));
        let saved = source.save_connection(None, draft("theirs"), None, password, SecretChange::Keep).await.unwrap();
        source.record_command("uptime".into()).await.unwrap();
        source.record_recent_paths(saved.id, vec![(true, "/srv".into())]).await.unwrap();
        source.export_backup(file.clone(), None, br#"{"scrollback":20000}"#.to_vec()).await.unwrap();
        let (words, root) = source.recovery_words(None).await.unwrap();

        let (main, item): (Arc<dyn KeyStore>, Arc<dyn KeyStore>) = (Arc::new(MemoryKeyStore::new()), Arc::new(MemoryKeyStore::new()));
        let target = backend_with(b.path(), home.path(), main.clone(), item.clone());
        target.lock_data_dir().await.unwrap();
        target.open_vault(Arc::new(NoPrompts)).await.unwrap();
        assert!(matches!(target.inspect_backup(file.clone(), None, None).await, Ok(Inspection::NeedsWords)));
        let Ok(Inspection::Ready(checked)) = target.inspect_backup(file, None, Some(words)).await else {
            panic!("the backup did not check");
        };
        assert!(!checked.same_root && !checked.replaces_data);
        assert_eq!(&**checked.prefs, br#"{"scrollback":20000}"#);
        checked
            .stage
            .stage(br#"{"format":1,"scrollback":20000,"welcome_done":true}"#.to_vec(), None, None)
            .await
            .unwrap();
        assert!(item.load().unwrap().is_some());
        target.release();
        drop(target);

        let reopened = backend_with(b.path(), home.path(), main.clone(), item.clone());
        let app = App::with_backend(reopened.clone(), Arc::new(Quiet), Handle::current());
        app.start(crate::testing::system("en-US"));
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while app.state().boot == BootState::Starting {
            assert!(std::time::Instant::now() < deadline, "the boot did not finish");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert_eq!(app.state().boot, BootState::Ready);
        assert!(!app.state().welcome);
        assert_eq!(app.settings().state().scrollback, 20_000);
        assert_eq!(app.core.root_id(), Some(crate::app::hex(root)));
        let names: Vec<String> = reopened.connections().await.unwrap().into_iter().map(|profile| profile.name).collect();
        assert_eq!(names, ["theirs"]);
        assert!(reopened.has_password(saved.id).await.unwrap());
        let lines: Vec<String> = reopened.commands().await.unwrap().into_iter().map(|command| command.line).collect();
        assert_eq!(lines, ["uptime"]);
        assert!(reopened.recent_paths().await.unwrap().is_empty());
        assert_eq!(item.load().unwrap(), None);
        assert!(main.load().unwrap().is_some());
    }

    #[tokio::test]
    async fn settings_io_never_blocks_async_callers() {
        let (data, home) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let backend = ready_backend(data.path(), home.path()).await;

        let (entered, started) = tokio::sync::oneshot::channel();
        let (release, held) = mpsc::channel();
        let engine = backend.engine.clone();
        let writer = tokio::spawn(async move {
            engine
                .with_data_dir(move |_| {
                    entered.send(()).unwrap();
                    let _ = held.recv();
                    Ok::<_, EngineError>(())
                })
                .await
        });
        started.await.unwrap();
        let save = tokio::spawn({
            let backend = backend.clone();
            async move { backend.save_settings(b"{}".to_vec()).await }
        });
        let listed = timeout(Duration::from_secs(2), backend.connections()).await;
        assert!(listed.expect("a vault call waited for settings I/O").unwrap().is_empty());
        assert!(!save.is_finished());
        release.send(()).unwrap();
        writer.await.unwrap().unwrap();
        timeout(Duration::from_secs(5), save).await.unwrap().unwrap().unwrap();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn remove_local_takes_a_file_or_an_empty_directory() {
        let (data, home, local) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let backend = ready_backend(data.path(), home.path()).await;
        assert_eq!(backend.edits_dir(), data.path().join("edits"));
        assert!(!data.path().join("edits").exists());
        let (file, full, empty) = (local.path().join("a.txt"), local.path().join("full"), local.path().join("empty"));
        let (target, link) = (local.path().join("target.txt"), local.path().join("lnk"));
        fs::write(&file, b"1").unwrap();
        fs::create_dir(&full).unwrap();
        fs::write(full.join("inner.txt"), b"2").unwrap();
        fs::create_dir(&empty).unwrap();
        fs::write(&target, b"3").unwrap();
        std::os::unix::fs::symlink(&target, &link).unwrap();

        backend.remove_local(file.clone()).await.unwrap();
        assert!(!file.exists());
        let refused = backend.remove_local(full.clone()).await;
        assert!(
            matches!(refused, Err(BackendError::File(FileError::Local(ErrorKind::DirectoryNotEmpty)))),
            "{refused:?}"
        );
        assert!(full.join("inner.txt").is_file());
        backend.remove_local(empty.clone()).await.unwrap();
        assert!(!empty.exists());
        backend.remove_local(link.clone()).await.unwrap();
        assert!(fs::symlink_metadata(&link).is_err());
        assert_eq!(fs::read(&target).unwrap(), b"3");
    }

    #[test]
    fn local_entry_reports_the_sub_second_part() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.txt");
        fs::write(&path, b"1").unwrap();
        let secs = 1_700_000_000;
        let file = fs::File::options().write(true).open(&path).unwrap();
        file.set_modified(UNIX_EPOCH + Duration::new(secs, 123_456_789)).unwrap();
        drop(file);
        let at = fs::metadata(&path).unwrap().modified().unwrap().duration_since(UNIX_EPOCH).unwrap();
        let entry = local_entry(&path).unwrap();
        assert_eq!((entry.modified, entry.nanos), (Some(secs), at.subsec_nanos()));
        assert_ne!(entry.nanos, 0);
    }

    #[test]
    fn a_probe_is_classified_against_the_bundled_executable() {
        let (ours, other) = ([1; 32], [2; 32]);
        let probe = |sum: Option<[u8; 32]>, running: bool| rokan_core::ssh::AgentProbe {
            foreign: false,
            init: true,
            root: rokan_core::ssh::RootAccess::Root,
            others: 0,
            version: sum.map(|_| rokan_core::collect::AGENT_VERSION.into()),
            target: Some(AgentTarget {
                system: AgentSystem::Linux,
                arch: AgentArch::X86_64,
            }),
            sum,
            run: if running {
                rokan_core::ssh::AgentRun::Running { protocol: 1 }
            } else {
                rokan_core::ssh::AgentRun::Stopped
            },
        };
        assert_eq!(Installed::classify(&probe(None, false), ours), Installed::Absent);
        assert_eq!(Installed::classify(&probe(Some(ours), true), ours), Installed::Running);
        assert_eq!(Installed::classify(&probe(Some(other), true), ours), Installed::Outdated);
        assert_eq!(Installed::classify(&probe(Some(ours), false), ours), Installed::Stopped);
    }

    #[test]
    fn a_server_without_commands_is_not_a_passing_failure() {
        assert_eq!(fault(AgentError::Unsupported), AgentFault::Rejected);
    }

    #[test]
    fn executable_names_follow_system_and_arch() {
        let dir = tempfile::tempdir().unwrap();
        for (system, arch, name) in [
            (AgentSystem::Linux, AgentArch::X86_64, "rokan-agent-linux-x86_64"),
            (AgentSystem::Linux, AgentArch::Aarch64, "rokan-agent-linux-aarch64"),
            (AgentSystem::Mac, AgentArch::X86_64, "rokan-agent-darwin-x86_64"),
            (AgentSystem::Mac, AgentArch::Aarch64, "rokan-agent-darwin-aarch64"),
            (AgentSystem::Windows, AgentArch::X86_64, "rokan-agent-windows-x86_64.exe"),
            (AgentSystem::Windows, AgentArch::Aarch64, "rokan-agent-windows-aarch64.exe"),
        ] {
            fs::write(dir.path().join(name), name).unwrap();
            assert_eq!(executable(Some(dir.path()), AgentTarget { system, arch }).unwrap(), name.as_bytes());
        }
    }

    #[test]
    fn a_missing_or_unreadable_executable_offers_nothing() {
        let x86 = AgentTarget {
            system: AgentSystem::Linux,
            arch: AgentArch::X86_64,
        };
        let arm = AgentTarget {
            system: AgentSystem::Linux,
            arch: AgentArch::Aarch64,
        };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().to_str().unwrap().to_owned();
        assert_eq!(agents(String::new()), None);
        let missing = dir.path().join("agent");
        assert_eq!(agents(missing.to_str().unwrap().to_owned()), None);
        fs::write(&missing, b"").unwrap();
        assert_eq!(agents(missing.to_str().unwrap().to_owned()), None);
        assert_eq!(agents(path.clone()), Some(dir.path().to_owned()));
        assert_eq!(sum(agents(String::new()).as_deref(), x86), None);
        assert_eq!(sum(agents(path.clone()).as_deref(), x86), None);
        fs::create_dir(dir.path().join("rokan-agent-linux-aarch64")).unwrap();
        assert_eq!(sum(agents(path.clone()).as_deref(), arm), None);
        fs::write(dir.path().join("rokan-agent-linux-x86_64"), b"abc").unwrap();
        let abc = [
            0xba, 0x78, 0x16, 0xbf, 0x8f, 0x01, 0xcf, 0xea, 0x41, 0x41, 0x40, 0xde, 0x5d, 0xae, 0x22, 0x23, 0xb0, 0x03, 0x61, 0xa3, 0x96, 0x17, 0x7a, 0x9c,
            0xb4, 0x10, 0xff, 0x61, 0xf2, 0x00, 0x15, 0xad,
        ];
        assert_eq!(sum(agents(path.clone()).as_deref(), x86), Some(abc));
        assert_eq!(executable(agents(path).as_deref(), x86), Some(b"abc".to_vec()));
    }

    #[test]
    fn windows_shell_choices() {
        use LocalShell::*;
        let native = |value: &str| {
            if cfg!(unix) {
                PathBuf::from(format!("/{}", value.replace(':', "").replace('\\', "/")))
            } else {
                PathBuf::from(value)
            }
        };
        let root = native(r"D:\Windows");
        let bin = native(r"C:\Program Files\PowerShell\7");
        let ps = native(r"D:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe");
        let pwsh = bin.join("pwsh.exe");
        let relative = PathBuf::from(r".\bin");
        let missing = native(r"D:\missing");
        for (choice, system, dirs, expected, args) in [
            (Auto, &root, vec![&relative, &missing, &bin, &root], pwsh, vec!["-NoLogo"]),
            (Auto, &root, vec![&relative], ps.clone(), vec!["-NoLogo"]),
            (Auto, &root, vec![&missing], ps.clone(), vec!["-NoLogo"]),
            (Auto, &root, vec![], ps.clone(), vec!["-NoLogo"]),
            (PowerShell, &root, vec![&bin], ps, vec!["-NoLogo"]),
            (Cmd, &root, vec![&bin], root.join("System32/cmd.exe"), vec![]),
            (Wsl, &root, vec![&bin], root.join("System32/wsl.exe"), vec!["--cd", "~"]),
            (Cmd, &relative, vec![], Path::new(r"C:\Windows").join("System32/cmd.exe"), vec![]),
        ] {
            let path = (!dirs.is_empty()).then(|| env::join_paths(dirs).unwrap());
            let (program, actual) = windows_shell(choice, system, path.as_deref(), |exe| !exe.starts_with(&missing));
            assert_eq!(program, expected, "{choice:?}");
            assert_eq!(actual, args);
        }
    }

    #[cfg(unix)]
    #[test]
    fn local_terminals_start_supported_shells_through_the_bootstrap() {
        for shell in ["/bin/zsh", "/opt/homebrew/bin/fish", "/usr/local/bin/bash"] {
            let (program, args) = local_shell(shell.into());
            assert_eq!(program, PathBuf::from("/bin/sh"));
            assert_eq!(args, ["-c".to_owned(), rokan_core::shell::local_script(), shell.to_owned()]);
        }
        for shell in ["/bin/sh", "/bin/ksh", "/usr/local/bin/nu", "/opt/zsh-wrapper"] {
            assert_eq!(local_shell(shell.into()), (PathBuf::from(shell), vec!["-l".to_owned()]));
        }
    }
}
