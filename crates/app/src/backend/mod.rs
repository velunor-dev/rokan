//! I/O contracts shared by the production and in-memory backends. Keep secret inputs zeroizing
//! and out of errors. Lock the data directory and finish any staged restore before loading
//! settings. Opening or resetting can consume the directory lock even on failure. Release is
//! final for the vault, but existing links have their own lifetimes.
//!
//! A prepared keychain change writes nothing until committed against the item it read.
//! Recheck an orphan before consuming it. Restore inspection owns the checked copy until
//! staging or drop. See `app/backup.rs` for pending restores.
//!
//! Dropping a pending terminal or forward open must cancel its work. Terminal close can block.
//! Only a natural local exit reports `ChildExit`. Pin and transfer callbacks may run before
//! start returns. In production, forward stop ends events and releases the listener, but a remote
//! cancel can fail and an in-flight channel open can outlive it.
//!
//! Check a supplied file route before dialing. `FilesLink::route` must be a local read.
//! `look_up_domain` takes a name in its ASCII form.
//! `list_ahead` never shares the session of a `FilesLink`, never dials and does not say why it failed.
//! `FilesLink::replace` returns the size and time of what it wrote, or `None` if they are not known.
//! `FileReader::read` is short only at the end of the file. Never open what may be a FIFO, it blocks
//! the whole session.
//! Private mkdir needs mode verification. A false `set_mode` result means the operation
//! could follow a link. Local entry metadata follows links while the link flag describes
//! the path itself. Transfer errors arrive through `Finished`. After a run ends, only
//! `stop(true)` can return its leftover for explicit discard. Dropping it keeps the file.
//!
//! Remote monitoring and agent operations use an existing `Line`. Never redial from an edited
//! profile. A failed signal may have reached the server. Never retry it automatically.
//! Probe after failed agent changes because the server may have changed.
//! A Docker probe or refresh returning `None` ends polling without changing the current status.
//! The mock uses this to stay at Connecting or Loading. Only an explicit retry probes interactively.
//!
//! Plugin files are named by their path below the plugins directory, with `/` on every system. One that cannot be
//! read is listed as empty, so its plugin shows as damaged. Saving `None` deletes, and a missing file is no error.
//! `plugin_download` gets a file of the public catalog: the request says nothing about the user or this computer.
//!
//! `Unapproved` names the access keys that would reach `group` although nobody agreed to that yet.
//! `Rejected` is a server that refuses to run commands. `addresses` resolves a name on this
//! computer, not on a server. `wants_agent_install` also asks whether the line leads to the computer
//! that the record names now.

mod keystore;
mod local;
#[cfg(any(test, feature = "mock"))]
pub mod mock;
pub mod real;
mod registry;

use std::future::Future;
use std::io;
use std::ops::Range;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use crate::ai::{EnvSource, InstallResult, SecretGrant};
use crate::app::{RootAccess, RootChangeOutcome};
use crate::costs::lookup as domain;
use rokan_core::cloud::CloudError;
use rokan_core::collect::desktop::DesktopSettings;
use rokan_core::collect::docker;
use rokan_core::collect::route::{RouteRequest, RouteUpdate};
use rokan_core::collect::{Filesystem, Info, Listing, Past, Reading, Signal, Signalled, System, Target};
use rokan_core::commands::Command;
use rokan_core::connections::{ConnectionDraft, ConnectionError, ConnectionProfile, Deployment, SecretChange};
use rokan_core::costs::{Cost, CostEntry};
use rokan_core::datadir::DataDirError;
use rokan_core::forwards::{Forward, ForwardDraft};
use rokan_core::groups::Group;
use rokan_core::import::{Batch, ImportChoices, ImportError, ImportFailure, ImportPreview, ImportReport};
use rokan_core::keys::{KeyError, KeyInfo};
use rokan_core::platform_secrets::SecretDraft;
use rokan_core::recent::RecentPath;
use rokan_core::ssh::{
    AgentFailure, AgentTarget, DeployRequest, Endpoint, Entry, FileError, ForwardChannel, ForwardStats, Kept, Kind, Line, ManagerError, Metadata,
    OpensshRemoval, OpensshSource, Route, SessionEvent, Shell, TransferEvent, TransferProgress, TransferRequest, Tree, TrialReport, TrustKind, Upload,
    UserPrompts,
};
use rokan_core::ssh::{DockerError, ManageFault, Preview, Snapshot, StreamEvent, StreamHandle};
use rokan_core::vault::kdf::RootKey;
use rokan_core::vault::open::VaultError;
use rokan_core::{access, audit};
use rokan_https::Cancel;
use rokan_term::session::{OutboundRx, Terminal};
use ssh_key::PublicKey;
use tokio::sync::watch;
use tokio::time::Instant;
use uuid::Uuid;
use zeroize::Zeroizing;

pub const LIST_LIMIT: usize = 100_000;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

pub type HostInfo = std::collections::HashMap<Uuid, (Info, i64)>;
pub type BResult<T> = Result<T, BackendError>;
pub type GrantedKey = (access::AccessKey, Vec<Uuid>);
pub type CountedSecret = (rokan_core::platform_secrets::PlatformSecret, u32);
pub type EnvRead = (Zeroizing<Vec<u8>>, EnvSource);
pub type SecretValues = Vec<(String, Zeroizing<String>)>;
pub type PluginFile = (String, Vec<u8>);

fn active_key(key: &access::AccessKey, now: i64) -> bool {
    key.revoked_at.is_none() && key.expires_at.is_none_or(|at| at > now)
}

#[derive(Debug)]
pub enum BackendError {
    DataDir(DataDirError),
    Vault(VaultError),
    Connection(ConnectionError),
    Key(KeyError),
    Manager(ManagerError),
    Import(ImportFailure),
    Source(ImportError),
    Io(io::Error),
    ThemesUnreadable(PathBuf),
    LocalUserUnknown,
    TerminalThread,
    #[cfg(windows)]
    Recycle {
        stage: &'static str,
        hresult: i32,
    },
    Unavailable,
    Unapproved {
        group: Uuid,
        keys: String,
    },
    File(FileError),
    InDataDir,
    Staged(Box<BackendError>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenState {
    Ready { locked: bool, root: [u8; 16] },
    RootMissing { recoverable: bool },
    PasswordNeeded,
}

pub trait KeychainWrite: Send {
    fn write(self: Box<Self>) -> BoxFuture<'static, BResult<()>>;
}

pub enum Inspection {
    NeedsPassword,
    NeedsWords,
    Ready(CheckedBackup),
}

pub struct CheckedBackup {
    pub size: u64,
    pub backup: rokan_core::vault::restore::Counts,
    pub current: Option<rokan_core::vault::restore::Counts>,
    pub created: u64,
    pub same_root: bool,
    pub replaces_data: bool,
    pub prefs: Zeroizing<Vec<u8>>,
    pub stage: Box<dyn RestoreStage>,
}

pub trait RestoreStage: Send {
    fn stage(
        self: Box<Self>,
        settings: Vec<u8>,
        record: Option<crate::app::RestoreRecord>,
        password: Option<Zeroizing<String>>,
    ) -> BoxFuture<'static, BResult<()>>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThemeFile {
    pub name: String,
    pub bytes: Option<Vec<u8>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum SourceKind {
    SshConfig,
    FinalShell,
    Csv,
    Json,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceProbe {
    pub kind: SourceKind,
    pub path: Option<PathBuf>,
    pub exists: bool,
    pub count: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportSource {
    SshConfig { config: PathBuf },
    FinalShell { dir: PathBuf },
    Csv { file: PathBuf },
    Json { file: PathBuf },
}

pub trait TerminalLink: Send + Sync {
    fn stop_reconnecting(&self) {}
    fn reconnect_now(&self);
    fn close(&self);
    fn shell(&self) -> Option<Shell>;
}

pub type SessionEvents = Box<dyn Fn(SessionEvent) + Send + Sync>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Keep {
    pub name: Uuid,
    pub attach: bool,
}

pub trait PinLink: Send + Sync {
    fn reconnect_now(&self);
    fn stop(self: Box<Self>) -> BoxFuture<'static, ()>;
}

pub trait ForwardLink: Send + Sync {
    fn port(&self) -> u16;
    fn stats(&self) -> ForwardStats;
    fn channels(&self) -> Vec<ForwardChannel>;
    fn stop(self: Box<Self>) -> BoxFuture<'static, ()>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalEntry {
    pub kind: Kind,
    pub link: bool,
    pub size: u64,
    pub modified: Option<u64>,
    pub nanos: u32,
}

pub trait FilesLink: Send + Sync {
    fn route(&self) -> Route;
    fn windows(&self) -> bool;
    fn home(&self) -> BoxFuture<'_, BResult<String>>;
    fn resolve(&self, path: String) -> BoxFuture<'_, BResult<String>>;
    fn list(&self, dir: String) -> BoxFuture<'_, BResult<Vec<Entry>>>;
    fn stat(&self, path: String) -> BoxFuture<'_, BResult<Metadata>>;
    fn lstat(&self, path: String) -> BoxFuture<'_, BResult<Metadata>>;
    fn make_dir(&self, path: String) -> BoxFuture<'_, BResult<()>>;
    fn make_private_dir(&self, path: String) -> BoxFuture<'_, BResult<()>>;
    fn rename(&self, from: String, to: String) -> BoxFuture<'_, BResult<()>>;
    fn set_mode(&self, path: String, mode: u32) -> BoxFuture<'_, BResult<bool>>;
    fn remove(&self, path: String, tree: bool) -> BoxFuture<'_, BResult<()>>;
    fn tree(&self, root: String) -> BoxFuture<'_, BResult<Tree>>;
    fn open(&self, path: String) -> BoxFuture<'_, BResult<Arc<dyn FileReader>>>;
    fn writable(&self, path: String) -> BoxFuture<'_, BResult<bool>>;
    fn replace(&self, path: String, bytes: Vec<u8>, expect: Option<(u64, u64)>, sent: Arc<AtomicU64>) -> BoxFuture<'_, BResult<Option<(u64, u64)>>>;
}

pub trait FileReader: Send + Sync {
    fn meta(&self) -> BoxFuture<'_, BResult<Metadata>>;
    fn read(&self, range: Range<u64>) -> BoxFuture<'_, BResult<Vec<u8>>>;
}

pub type TransferEvents = Box<dyn Fn(TransferEvent) + Send + Sync>;

pub trait LeftPart: Send {
    fn discard(self: Box<Self>) -> BoxFuture<'static, ()>;
}

pub trait TransferLink: Send {
    fn progress(&self) -> TransferProgress;
    fn stop(self: Box<Self>, keep: bool) -> BoxFuture<'static, Option<Box<dyn LeftPart>>>;
}

#[derive(Debug)]
pub enum MonitorError {
    Unsupported,
    Paused,
    Failed(BackendError),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentInfo {
    pub foreign: bool,
    pub version: Option<String>,
    pub target: AgentTarget,
    pub installed: Installed,
    pub root: rokan_core::ssh::RootAccess,
    pub init: bool,
    pub others: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Installed {
    #[cfg(any(test, feature = "mock"))]
    Installing,
    #[cfg(any(test, feature = "mock"))]
    Upgrading,
    #[cfg(any(test, feature = "mock"))]
    Removing,
    Absent,
    Running,
    Stopped,
    Outdated,
    AppOutdated,
    Denied,
}

impl Installed {
    pub(crate) fn classify(probe: &rokan_core::ssh::AgentProbe, ours: [u8; 32]) -> Self {
        use rokan_core::collect::{AGENT_VERSION, PROTOCOL, newer};
        use rokan_core::ssh::AgentRun;
        let Some(version) = probe.version.as_deref() else { return Self::Absent };
        match probe.run {
            AgentRun::Absent => Self::Absent,
            AgentRun::Denied => Self::Denied,
            AgentRun::Stopped => Self::Stopped,
            AgentRun::Running { protocol } if protocol > PROTOCOL => Self::AppOutdated,
            AgentRun::Running { protocol } if protocol < PROTOCOL || newer(AGENT_VERSION, version) || (version == AGENT_VERSION && probe.sum != Some(ours)) => {
                Self::Outdated
            }
            AgentRun::Running { .. } => Self::Running,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentFault {
    Failed(AgentFailure),
    Paused,
    Locked,
    Rejected,
    Other,
}

pub trait BenchLink: Send {
    fn status(&mut self) -> BoxFuture<'_, Result<rokan_core::ssh::BenchState, rokan_core::ssh::BenchFault>>;
    fn cancel(&mut self) -> BoxFuture<'_, Result<(), rokan_core::ssh::BenchFault>>;
}

pub trait DesktopLink: Send {
    fn picture<'a>(&'a mut self, monitor: u32, known: &'a str) -> BoxFuture<'a, Result<Preview, ManageFault>>;
}

pub trait MonitorLink: Send + Sync {
    fn endpoint(&self) -> Option<&Endpoint> {
        None
    }
    fn slow(&self) -> bool;
    fn current(&self) -> BoxFuture<'_, bool>;
    fn sample(&self) -> BoxFuture<'_, Result<Reading, MonitorError>>;
    fn disks(&self) -> BoxFuture<'_, Result<Option<Vec<Filesystem>>, MonitorError>>;
    fn processes(&self) -> BoxFuture<'_, Result<Listing, MonitorError>>;
    fn signal(&self, target: Target, signal: Signal) -> BoxFuture<'_, Result<Signalled, MonitorError>>;
    fn past(&self) -> BoxFuture<'_, Result<Option<Past>, MonitorError>>;
    fn info(&self) -> BoxFuture<'_, Result<Info, MonitorError>>;
    fn system(&self) -> BoxFuture<'_, Result<System, MonitorError>>;
    fn ping(&self) -> BoxFuture<'_, Result<std::time::Duration, MonitorError>>;
}

pub enum DockerOperation {
    Container(docker::Container, docker::Action),
    Compose(docker::Project, docker::ComposeAction, Vec<(String, String)>),
    Image(docker::Image),
    Prune,
    PruneSystem,
    CreateVolume(String, String),
    CreateNetwork(String, String, String),
    Volume(String),
    Network { id: String, name: String },
    Run(docker::RunSpec),
}

pub enum DockerStream {
    Real(StreamHandle),
    #[cfg(any(test, feature = "mock"))]
    Mock(tokio::sync::mpsc::UnboundedReceiver<StreamEvent>),
}

impl DockerStream {
    pub(crate) async fn recv(&mut self) -> Option<StreamEvent> {
        match self {
            Self::Real(stream) => stream.events().recv().await,
            #[cfg(any(test, feature = "mock"))]
            Self::Mock(stream) => stream.recv().await,
        }
    }
}

pub type DockerFuture<'a, T> = BoxFuture<'a, Result<T, DockerError>>;

pub trait DockerLink: Send + Sync {
    fn probe(&self, interactive: bool) -> DockerFuture<'_, Option<(docker::ProbeResult, docker::Prefix)>>;
    fn refresh(&self) -> DockerFuture<'_, Option<Snapshot>>;
    fn panel(&self, line: Line) -> DockerFuture<'_, Vec<docker::Container>>;
    fn initial_activity(&self) -> &[(&str, &str)] {
        &[]
    }
    fn resource_counts(&self) -> DockerFuture<'_, Vec<u32>>;
    fn references(&self, ids: Vec<String>) -> DockerFuture<'_, Vec<docker::Details>>;
    fn images(&self) -> DockerFuture<'_, Vec<docker::Image>>;
    fn volumes(&self) -> DockerFuture<'_, Vec<docker::Volume>>;
    fn networks(&self) -> DockerFuture<'_, Vec<docker::Network>>;
    fn details<'a>(&'a self, id: &'a str) -> DockerFuture<'a, docker::Details>;
    fn prune_estimate(&self) -> DockerFuture<'_, u64>;
    fn compose_file(&self, paths: Vec<String>) -> DockerFuture<'_, String>;
    fn exec_command<'a>(&'a self, id: &'a str) -> DockerFuture<'a, String>;
    fn apply(&self, op: DockerOperation) -> DockerFuture<'_, String>;
    fn stream<'a>(&'a self, target: &'a str, pull: bool) -> DockerFuture<'a, DockerStream>;
}

#[derive(Default, Clone, Copy)]
pub struct ServerStatus {
    pub mcp_port: Option<u16>,
    pub socket_listening: bool,
    pub error: Option<ServerError>,
}

#[derive(Clone, Copy)]
pub enum ServerError {
    PortInUse,
    Mcp,
    Socket,
}

pub trait Backend: Send + Sync {
    #[cfg(any(test, feature = "mock"))]
    fn mock_language(&self, _language: &str) {}
    #[cfg(any(test, feature = "mock"))]
    fn mock_dns(&self) -> Option<crate::manage::DnsCheck> {
        None
    }
    #[cfg(any(test, feature = "mock"))]
    fn mock_networks(&self) -> Option<fn(std::net::IpAddr) -> Option<rokan_mmdb::Network>> {
        None
    }
    fn server_status(&self) -> ServerStatus;
    fn configure_servers(&self, mcp: Option<u16>, cli: bool) -> BoxFuture<'_, BResult<()>>;
    fn access_keys(&self) -> BoxFuture<'_, BResult<Vec<GrantedKey>>>;
    fn create_access_key(
        &self,
        name: String,
        tier: access::Tier,
        desktop: access::DesktopTier,
        scope: access::Scope,
        expires_at: Option<i64>,
        secret_ids: Vec<Uuid>,
    ) -> BoxFuture<'_, BResult<(access::AccessKey, Zeroizing<String>)>>;
    #[allow(clippy::too_many_arguments)]
    fn update_access_key(
        &self,
        id: Uuid,
        name: String,
        tier: access::Tier,
        desktop: access::DesktopTier,
        scope: access::Scope,
        expires_at: Option<i64>,
        secret_ids: Vec<Uuid>,
    ) -> BoxFuture<'_, BResult<()>>;
    fn platform_secrets(&self) -> BoxFuture<'_, BResult<Vec<CountedSecret>>>;
    fn secret_values(&self, id: Uuid) -> BoxFuture<'_, BResult<SecretValues>>;
    fn save_platform_secret(&self, id: Option<Uuid>, draft: SecretDraft) -> BoxFuture<'_, BResult<()>>;
    fn delete_platform_secret(&self, id: Uuid) -> BoxFuture<'_, BResult<()>>;
    fn secret_delete_impact(&self, id: Uuid) -> BoxFuture<'_, BResult<Vec<SecretGrant>>>;
    fn read_env_file(&self, path: String) -> BoxFuture<'_, BResult<EnvRead>>;
    fn trash_file(&self, source: Arc<EnvSource>) -> BoxFuture<'_, BResult<Option<String>>>;
    fn revoke_access_key(&self, id: Uuid) -> BoxFuture<'_, BResult<()>>;
    fn resume_access_keys(&self, ids: Option<Vec<Uuid>>) -> BoxFuture<'_, BResult<()>>;
    fn pauses(&self) -> BoxFuture<'_, BResult<Vec<access::Pause>>>;
    fn confirm_pause(&self, key: Uuid, connection: Uuid) -> BoxFuture<'_, BResult<()>>;
    fn list_calls(&self, filter: audit::CallFilter) -> BoxFuture<'_, BResult<Vec<audit::CallRow>>>;
    fn call_args(&self, id: Uuid) -> BoxFuture<'_, BResult<String>>;
    fn clear_calls(&self) -> BoxFuture<'_, BResult<()>>;
    fn keys_covering_group(&self, group: Uuid) -> BoxFuture<'_, BResult<Vec<access::AccessKey>>>;
    fn install_skill(&self, dir: Option<String>, overwrite: bool) -> BoxFuture<'_, BResult<String>>;
    fn install_cli(&self) -> BoxFuture<'_, BResult<InstallResult>>;

    fn docker(&self, connection: Uuid) -> BResult<Arc<dyn DockerLink>>;
    fn release(&self);
    fn lock_data_dir(&self) -> BoxFuture<'_, BResult<()>>;
    fn open_vault(&self, prompts: Arc<dyn UserPrompts>) -> BoxFuture<'_, BResult<OpenState>>;
    fn password_only(&self) -> bool;
    fn create_vault(&self, password: Zeroizing<String>, prompts: Arc<dyn UserPrompts>) -> BoxFuture<'_, BResult<[u8; 16]>>;
    fn reset_orphaned(&self, password: Option<Zeroizing<String>>) -> BoxFuture<'_, BResult<[u8; 16]>>;

    fn lock(&self) -> BoxFuture<'_, BResult<()>>;
    fn derive_root(&self, password: Zeroizing<String>) -> BoxFuture<'_, BResult<RootKey>>;
    fn install_root(&self, root: RootKey) -> BoxFuture<'_, BResult<()>>;
    fn protection(&self) -> BoxFuture<'_, BResult<bool>>;
    fn set_password(&self, current: Option<Zeroizing<String>>, new: Zeroizing<String>) -> BoxFuture<'_, BResult<Box<dyn KeychainWrite>>>;
    fn remove_password(&self, current: Zeroizing<String>) -> BoxFuture<'_, BResult<Box<dyn KeychainWrite>>>;
    fn recovery_words(&self, current: Option<Zeroizing<String>>) -> BoxFuture<'_, BResult<(Zeroizing<String>, [u8; 16])>>;
    fn reset_password(&self, words: Zeroizing<String>, new: Zeroizing<String>) -> BoxFuture<'_, BResult<(RootKey, Box<dyn KeychainWrite>)>>;
    fn orphan_matches(&self, words: Zeroizing<String>) -> BoxFuture<'_, BResult<()>>;
    fn recover_orphaned(&self, words: Zeroizing<String>, password: Option<Zeroizing<String>>) -> BoxFuture<'_, BResult<[u8; 16]>>;

    fn cloud_dir(&self) -> Option<PathBuf>;
    fn cloud_session(&self) -> BoxFuture<'_, BResult<Option<Zeroizing<Vec<u8>>>>>;
    fn save_cloud_session(&self, session: Option<Zeroizing<String>>) -> BoxFuture<'_, BResult<()>>;
    fn cloud_vault(&self) -> BoxFuture<'_, BResult<Uuid>>;
    fn cloud_fingerprint(&self, prefs: Vec<u8>, auto: bool) -> BoxFuture<'_, BResult<Option<[u8; 32]>>>;
    fn cloud_export(&self, prefs: Vec<u8>, expected: Option<[u8; 32]>, skip_empty: bool) -> BoxFuture<'_, BResult<Option<Vec<u8>>>>;

    fn components(&self, cancel: Arc<Cancel>) -> BoxFuture<'_, Result<String, CloudError>>;
    fn keystore_reads(&self) -> watch::Receiver<Option<Instant>> {
        watch::channel(None).1
    }
    fn finish_restore(&self) -> BoxFuture<'_, BResult<()>>;
    fn export_backup(&self, path: PathBuf, password: Option<Zeroizing<String>>, prefs: Vec<u8>) -> BoxFuture<'_, BResult<()>>;
    fn inspect_backup(&self, path: PathBuf, password: Option<Zeroizing<String>>, words: Option<Zeroizing<String>>) -> BoxFuture<'_, BResult<Inspection>>;
    fn cancel_restore(&self) -> BoxFuture<'_, BResult<()>>;

    fn load_settings(&self) -> BoxFuture<'_, BResult<Option<Vec<u8>>>>;
    fn save_settings(&self, bytes: Vec<u8>) -> BoxFuture<'_, BResult<()>>;
    fn user_themes(&self) -> BoxFuture<'_, BResult<Vec<ThemeFile>>>;
    fn plugin_files(&self) -> BoxFuture<'_, BResult<Vec<PluginFile>>>;
    fn save_plugin_file(&self, name: String, bytes: Option<Vec<u8>>) -> BoxFuture<'_, BResult<()>>;
    fn plugin_download(&self, name: String, limit: u64) -> BoxFuture<'_, BResult<Vec<u8>>>;

    fn log_known(&self) -> BResult<rokan_core::diag::Known>;
    fn connections(&self) -> BoxFuture<'_, BResult<Vec<ConnectionProfile>>>;
    fn connection(&self, id: Uuid) -> BoxFuture<'_, BResult<Option<ConnectionProfile>>>;
    fn save_connection(
        &self,
        id: Option<Uuid>,
        draft: ConnectionDraft,
        expected_version: Option<u64>,
        password: SecretChange,
        proxy_password: SecretChange,
    ) -> BoxFuture<'_, BResult<ConnectionProfile>>;
    fn set_favorite(&self, ids: Vec<Uuid>, favorite: bool) -> BoxFuture<'_, BResult<()>>;
    fn set_tags(&self, id: Uuid, tags: Vec<String>) -> BoxFuture<'_, BResult<()>>;
    fn enable_shell_integration(&self, id: Uuid) -> BoxFuture<'_, BResult<()>>;
    fn move_connections(&self, ids: Vec<Uuid>, group: Option<Uuid>) -> BoxFuture<'_, BResult<()>>;
    fn wants_agent_install(&self, id: Uuid, line: Line) -> BoxFuture<'_, BResult<bool>>;
    fn take_agent_install(&self, id: Uuid, line: Line) -> BoxFuture<'_, BResult<bool>>;
    fn delete_connection(&self, id: Uuid) -> BoxFuture<'_, BResult<()>>;
    fn has_password(&self, id: Uuid) -> BoxFuture<'_, BResult<bool>>;
    fn has_proxy_password(&self, id: Uuid) -> BoxFuture<'_, BResult<bool>>;
    fn touch_connection(&self, id: Uuid, at: i64) -> BoxFuture<'_, BResult<()>>;

    fn groups(&self) -> BoxFuture<'_, BResult<Vec<Group>>>;
    fn create_group(&self, parent: Option<Uuid>, name: String) -> BoxFuture<'_, BResult<Group>>;
    fn rename_group(&self, id: Uuid, name: String) -> BoxFuture<'_, BResult<Group>>;
    fn delete_group(&self, id: Uuid) -> BoxFuture<'_, BResult<()>>;

    fn keys(&self) -> BoxFuture<'_, BResult<Vec<KeyInfo>>>;
    fn generate_key(&self, name: String) -> BoxFuture<'_, BResult<KeyInfo>>;
    fn import_key(&self, name: String, text: Zeroizing<String>, passphrase: Option<Zeroizing<String>>) -> BoxFuture<'_, BResult<KeyInfo>>;
    fn rename_key(&self, id: Uuid, name: String) -> BoxFuture<'_, BResult<KeyInfo>>;
    fn delete_key(&self, id: Uuid) -> BoxFuture<'_, BResult<()>>;
    fn deployments_for_key(&self, id: Uuid) -> BoxFuture<'_, BResult<Vec<Deployment>>>;
    fn deployments_for_connection(&self, id: Uuid) -> BoxFuture<'_, BResult<Vec<Deployment>>>;
    fn deployment_writes(&self) -> Vec<Uuid>;

    fn deploy(&self, connection: Uuid, key: Uuid, request: DeployRequest) -> BoxFuture<'_, BResult<Deployment>>;
    fn recheck(&self, connection: Uuid, deployment: Uuid, expected: Deployment) -> BoxFuture<'_, BResult<Deployment>>;
    fn revoke(&self, connection: Uuid, deployment: Uuid, expected: Deployment, manual: bool) -> BoxFuture<'_, BResult<Deployment>>;

    fn change_root(&self, access: RootAccess, new_root: RootKey, password: Option<Zeroizing<String>>) -> BoxFuture<'_, BResult<RootChangeOutcome>>;
    fn unlock_recovery(&self, words: Zeroizing<String>) -> BoxFuture<'_, BResult<RootKey>>;

    fn trusted_host_keys(&self, endpoint: Endpoint) -> BoxFuture<'_, BResult<Vec<PublicKey>>>;
    fn all_host_keys(&self) -> BoxFuture<'_, BResult<Vec<rokan_core::trust_store::TrustedHostKey>>>;
    fn remove_host_key(&self, endpoint: Endpoint, key: PublicKey) -> BoxFuture<'_, BResult<()>>;
    fn resolve_host_key(
        &self,
        connection: Uuid,
        revision: u64,
        endpoint: Endpoint,
        key: PublicKey,
        seen: TrustKind,
        shown: Vec<String>,
    ) -> BoxFuture<'_, BResult<()>>;
    fn test_connection(
        &self,
        prompt: Uuid,
        saved: Option<(Uuid, u64)>,
        draft: ConnectionDraft,
        password: SecretChange,
        proxy_password: SecretChange,
    ) -> BoxFuture<'_, BResult<TrialReport>>;

    fn home(&self) -> PathBuf;
    fn import_sources(&self) -> BoxFuture<'_, BResult<Vec<SourceProbe>>>;
    fn read_import(&self, source: ImportSource) -> BoxFuture<'_, BResult<Batch>>;
    fn preview_import(&self, batch: Arc<Batch>) -> BoxFuture<'_, BResult<ImportPreview>>;
    fn commit_import(&self, batch: Arc<Batch>, choices: ImportChoices) -> BoxFuture<'_, BResult<ImportReport>>;

    fn open_ssh_terminal(
        &self,
        connection: Uuid,
        session: Uuid,
        keep: Option<Keep>,
        startup_once: Option<String>,
        io: (Arc<Terminal>, OutboundRx),
        events: SessionEvents,
    ) -> BoxFuture<'_, BResult<Box<dyn TerminalLink>>>;
    fn open_local_terminal(
        &self,
        terminal: Arc<Terminal>,
        outbound: OutboundRx,
        shell: crate::settings::LocalShell,
    ) -> BoxFuture<'_, BResult<Box<dyn TerminalLink>>>;
    fn run_command(
        &self,
        connection: Uuid,
        route: rokan_core::ssh::Route,
        command: String,
        capture: rokan_core::ssh::CommandCapture,
        stopped: tokio::sync::watch::Receiver<bool>,
    ) -> BoxFuture<'_, BResult<rokan_core::ssh::CommandEnd>>;
    // What a line of shell prints. `None` if the host has no such shell, or the script did not exit with 0.
    fn host_output(&self, connection: Uuid, route: rokan_core::ssh::Route, script: String) -> BoxFuture<'_, BResult<Option<Vec<u8>>>>;

    fn kept(&self, connection: Uuid) -> BoxFuture<'_, BResult<Option<Vec<Kept>>>>;
    fn end_kept(&self, line: Line, name: Uuid) -> BoxFuture<'_, BResult<()>>;

    fn forwards(&self) -> BoxFuture<'_, BResult<Vec<Forward>>>;
    fn save_forward(&self, id: Option<Uuid>, draft: ForwardDraft) -> BoxFuture<'_, BResult<Forward>>;
    fn delete_forward(&self, id: Uuid) -> BoxFuture<'_, BResult<()>>;
    fn start_pin(&self, connection: Uuid, events: SessionEvents) -> BResult<Box<dyn PinLink>>;
    fn start_forward(&self, forward: Forward, interactive: bool, events: SessionEvents) -> BoxFuture<'_, BResult<Box<dyn ForwardLink>>>;

    fn quick_commands(&self) -> BoxFuture<'_, BResult<Option<Vec<u8>>>>;
    fn save_quick_commands(&self, bytes: Vec<u8>) -> BoxFuture<'_, BResult<()>>;
    fn commands(&self) -> BoxFuture<'_, BResult<Vec<Command>>>;
    fn record_command(&self, line: String) -> BoxFuture<'_, BResult<Vec<Command>>>;
    fn delete_command(&self, id: Uuid) -> BoxFuture<'_, BResult<()>>;
    fn clear_commands(&self) -> BoxFuture<'_, BResult<()>>;
    fn costs(&self) -> BoxFuture<'_, BResult<Vec<Cost>>>;
    fn save_costs(&self, costs: Vec<(Option<Uuid>, CostEntry)>) -> BoxFuture<'_, BResult<Vec<Cost>>>;
    fn delete_cost(&self, id: Uuid) -> BoxFuture<'_, BResult<()>>;
    fn look_up_domain(&self, name: String) -> BoxFuture<'_, Result<domain::Found, domain::Fault>>;
    fn exchange_rates(&self) -> BoxFuture<'_, BResult<Vec<u8>>>;

    fn recent_paths(&self) -> BoxFuture<'_, BResult<Vec<RecentPath>>>;
    fn record_recent_paths(&self, connection: Uuid, used: Vec<(bool, String)>) -> BoxFuture<'_, BResult<Vec<RecentPath>>>;
    fn delete_recent_path(&self, id: Uuid) -> BoxFuture<'_, BResult<()>>;

    fn open_files(&self, connection: Uuid, interactive: bool, route: Option<Route>) -> BoxFuture<'_, BResult<Arc<dyn FilesLink>>>;
    fn list_ahead(&self, route: Route, dir: String, link: bool) -> BoxFuture<'_, Option<Vec<Entry>>>;
    fn local_entry(&self, path: PathBuf) -> BoxFuture<'_, BResult<LocalEntry>>;
    fn local_tree(&self, root: PathBuf) -> BoxFuture<'_, BResult<Tree>>;
    fn make_local_dir(&self, path: PathBuf) -> BoxFuture<'_, BResult<()>>;
    fn remove_local(&self, path: PathBuf) -> BoxFuture<'_, BResult<()>>;
    fn edits_dir(&self) -> PathBuf;
    fn start_transfer(&self, request: TransferRequest, interactive: bool, events: TransferEvents) -> Box<dyn TransferLink>;
    fn limit_transfers(&self, bytes_per_second: u64);

    fn cert_modified(&self, line: Line, id: String) -> BoxFuture<'_, Option<u64>>;
    fn ssh_link(&self, connection: Uuid, line: Line) -> BoxFuture<'_, Option<rokan_core::collect::manage::SshLink>>;
    fn save_ssh_port(&self, connection: Uuid, line: Line, port: u16) -> BoxFuture<'_, bool>;
    fn reachable(&self, connection: Uuid, line: Line, port: Option<u16>) -> BoxFuture<'_, bool>;
    fn manage(
        &self,
        connection: Uuid,
        line: Line,
        request: rokan_core::collect::manage::ManageRequest,
        chunks: Option<tokio::sync::mpsc::Sender<Vec<u8>>>,
    ) -> BoxFuture<'_, Result<Vec<u8>, rokan_core::ssh::ManageFault>>;
    fn addresses(&self, name: String) -> BoxFuture<'_, Vec<std::net::IpAddr>>;
    fn local_route(&self, request: RouteRequest, updates: tokio::sync::mpsc::Sender<RouteUpdate>) -> BoxFuture<'_, ()>;
    fn bench_results(&self) -> BoxFuture<'_, BResult<Vec<rokan_core::vault::secrets::BenchResult>>>;
    fn save_bench_result(&self, result: rokan_core::vault::secrets::BenchResult, endpoint: Option<Endpoint>) -> BoxFuture<'_, BResult<Option<i64>>>;
    fn bench_start(&self, line: Line, spec: rokan_bench::Spec) -> BoxFuture<'_, Result<Box<dyn BenchLink>, rokan_core::ssh::BenchFault>>;
    fn local_arm_cpu(&self) -> Option<rokan_host::ArmCpu>;
    fn host_info(&self) -> BoxFuture<'_, BResult<HostInfo>>;
    fn save_host_info(&self, connection: Uuid, endpoint: Option<Endpoint>, info: Info) -> BoxFuture<'_, BResult<Option<i64>>>;
    fn open_monitor(&self, connection: Uuid, line: Line) -> BoxFuture<'_, Result<Arc<dyn MonitorLink>, MonitorError>>;
    fn line_endpoint(&self, connection: Uuid, line: Line) -> Option<(String, Endpoint)>;
    fn line_windows(&self, connection: Uuid, line: Line) -> bool;
    fn open_desktop(&self, connection: Uuid, line: Line) -> BoxFuture<'_, Result<Box<dyn DesktopLink>, ManageFault>>;
    fn desktop_settings(&self, connection: Uuid, line: Line) -> BoxFuture<'_, Result<DesktopSettings, ManageFault>>;
    fn set_desktop_preview(&self, connection: Uuid, line: Line, on: bool) -> BoxFuture<'_, Result<DesktopSettings, ManageFault>>;
    fn allow_desktop_use(&self, connection: Uuid, line: Line, on: bool) -> BoxFuture<'_, Result<DesktopSettings, ManageFault>>;
    fn agent_probe(&self, connection: Uuid, line: Line) -> BoxFuture<'_, Result<Option<AgentInfo>, AgentFault>>;
    fn agent_install(&self, connection: Uuid, line: Line, target: AgentTarget, password: Option<Zeroizing<String>>) -> BoxFuture<'_, Result<(), AgentFault>>;
    fn agent_uninstall(&self, connection: Uuid, line: Line, password: Option<Zeroizing<String>>) -> BoxFuture<'_, Result<(), AgentFault>>;
    fn has_windows_agent(&self) -> bool;
    fn openssh_source(&self, connection: Uuid, line: Line) -> BoxFuture<'_, Option<OpensshSource>>;
    fn remove_openssh(&self, connection: Uuid, line: Line) -> BoxFuture<'_, BResult<OpensshRemoval>>;
    fn agent_upgrade(&self, connection: Uuid, line: Line, target: AgentTarget) -> BoxFuture<'_, Result<(), AgentFault>>;
    fn upload(&self, connection: Uuid, line: Line, bytes: Arc<[u8]>) -> BoxFuture<'_, Result<Upload, AgentFault>>;
    fn remove_upload(&self, connection: Uuid, line: Line, upload: Upload) -> BoxFuture<'_, ()>;
}
