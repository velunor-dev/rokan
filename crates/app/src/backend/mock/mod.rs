//! In-memory backend for tests and the `mock` feature. Never hold the main state mutex
//! across awaits, hooks, prompts or session callbacks. Docker fixtures lock per host.
//! Record secret presence or comparison results only. Bind failures and scripted import
//! results when numbering the call, before waiting at a gate. Otherwise concurrent calls
//! could consume each other's answers. `gate_after` pauses after computing the result.
//! Tests may advance the paused clock while holding a gate. Bound release waits in real time.
//! Record timeouts for the test thread because an executor can turn a task panic into an ordinary error.
//! A dropped unfinished call counts once. Keep deployment claims until completion or drop.
//!
//! Validation omits connection options and checks jump existence without validating chain
//! structure. With no OpenSSH files, an unknown key can stand in for a CA-only observation.

use super::{
    AgentFault, AgentInfo, BResult, BackendError, BoxFuture, DockerLink, DockerOperation as Operation, FileReader, FilesLink, ForwardLink, Inspection,
    Installed, Keep, KeychainWrite, LocalEntry, MonitorError, MonitorLink, OpenState, PinLink, SessionEvents, SourceKind, TerminalLink, ThemeFile,
    TransferEvents, TransferLink,
};
use crate::app::{App, Listener};
use crate::deployments;
use crate::sessions::HostKeyKind;
use rokan_core::collect::docker as fixture;
use rokan_core::collect::{Filesystem, Info, Listing, Reading, Signal, Signalled, System};
use rokan_core::commands::Command;
use rokan_core::connections::{
    AuthRef, ConnectionDraft, ConnectionError, ConnectionOptions, ConnectionProfile, Deployment, RevokeStatus, SecretChange, VerifyStatus, WriteStatus,
    normalized_tags,
};
use rokan_core::costs::{Cost, CostEntry};
use rokan_core::forwards::{Forward, ForwardDraft, validate};
use rokan_core::groups::Group;
use rokan_core::import::{
    Action, AuthSpec, Batch, ImportChoices, ImportFailure, ImportGroup, ImportPreview, ImportReport, Incomplete, KeyChoice, Record, Skipped, Source,
};
use rokan_core::keys::{KeyError, KeyInfo};
use rokan_core::keystore::KeyStoreError;
use rokan_core::recent::RecentPath;
#[cfg(feature = "mock")]
use rokan_core::ssh::AgentFailure;
use rokan_core::ssh::{
    AgentArch, AgentSystem, AgentTarget, CommandLimit, DeployRequest, Direction, Endpoint, Entry, FileError, ForwardStats, KbdRequest, Keeping, Kept, Kind,
    Line, ManagerError, Metadata, Open, OpensshRemoval, OpensshSource, Route, SessionEvent, SftpError, TransferEvent, TransferProgress, TransferRequest, Tree,
    TreeEntry, TrustKind, TrustState, Upload, UserPrompts,
};
use rokan_core::vault::backup;
use rokan_core::vault::kdf::{RootKey, root_key_id};
use rokan_core::vault::open::VaultError;
use rokan_core::vault::recovery;
use rokan_term::session::{OutboundRx, Terminal};
use ssh_key::public::KeyData;
use ssh_key::{HashAlg, PublicKey};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::future::{Future, ready};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, SystemTime};
use tokio::sync::watch;
use uuid::Uuid;
use zeroize::Zeroizing;

pub(crate) const LINUX_X86_64: AgentTarget = AgentTarget {
    system: AgentSystem::Linux,
    arch: AgentArch::X86_64,
};

mod ai;
mod connections;
#[cfg(feature = "mock")]
mod controls;
pub(crate) mod costs;
mod deployment;
mod desktops;
mod docker;
mod files;
mod forwards;
mod import;
mod latency;
mod latency_scene;
mod manage;
pub mod method;
mod monitor;
mod operations;
mod plugins;
mod route;
mod secrets;
mod showcase;
mod sites;
mod terminal;
mod topology;
mod transfers;
mod tunnels;
mod vault;

pub use costs::MockCostScene;
#[cfg(feature = "mock")]
pub use desktops::MockDesktopScene;
pub use desktops::{MockDesktop, MockScreen};
pub(crate) use docker::MockDocker;
pub use files::*;
pub use forwards::*;
pub use latency::*;
pub use latency_scene::MockLatencyScene;
pub use monitor::*;
#[cfg(feature = "mock")]
pub(crate) use plugins::next_redis;
pub use plugins::{MockPluginsScene, MockRun, PluginScene};
pub use route::*;
pub use showcase::*;
pub use terminal::*;
pub use transfers::*;
pub use tunnels::*;
pub use vault::*;

const NOW: i64 = 1_796_000_000;
pub const TEST_PASSWORD: &str = "test-password";
const ROOT: [u8; 32] = [7; 32];
const RESET_ROOT: [u8; 32] = [8; 32];
const BACKUP_ROOT: [u8; 32] = [9; 32];
const HOME: &str = "/nonexistent/rokan-mock-home";
const THEMES_DIR: &str = "/nonexistent/rokan-mock-data/themes";
pub(crate) const PRESENTED: u8 = 0xa1;
const OLD: u8 = 0xa2;
const P256_X: [u8; 32] = [
    0x6b, 0x17, 0xd1, 0xf2, 0xe1, 0x2c, 0x42, 0x47, 0xf8, 0xbc, 0xe6, 0xe5, 0x63, 0xa4, 0x40, 0xf2, 0x77, 0x03, 0x7d, 0x81, 0x2d, 0xeb, 0x33, 0xa0, 0xf4, 0xa1,
    0x39, 0x45, 0xd8, 0x98, 0xc2, 0x96,
];
const P256_Y: [u8; 32] = [
    0x4f, 0xe3, 0x42, 0xe2, 0xfe, 0x1a, 0x7f, 0x9b, 0x8e, 0xe7, 0xeb, 0x4a, 0x7c, 0x0f, 0x9e, 0x16, 0x2b, 0xce, 0x33, 0x57, 0x6b, 0x31, 0x5e, 0xce, 0xcb, 0xb6,
    0x40, 0x68, 0x37, 0xbf, 0x51, 0xf5,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum MockScenario {
    FirstRun,
    Populated { connections: u32, groups: u32 },
    RootMissing,
    RootMissingRecoverable,
    PasswordNeeded,
    KeyStoreDenied,
    KeyStoreUnavailable,
    KeyStoreWaiting,
    UserThemes,
    ThemesUnreadable,
    Showcase,
    Overview,
    Management,
    Locked,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum MockPrompt {
    Password,
    Keyboard,
    HostKey,
    Banner { text: String },
}

/// How a trial connection ends. `Pending` never does, until it is cancelled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum MockTrial {
    Unreachable,
    KeyMismatch,
    Pending,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum MockKnownSource {
    Rokan,
    Openssh,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostKeyCall {
    pub connection: Uuid,
    pub revision: u64,
    pub endpoint: Endpoint,
    pub key: PublicKey,
    pub seen: TrustKind,
    pub shown: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct TrialCall {
    pub saved: Option<(Uuid, u64)>,
    pub draft: ConnectionDraft,
    pub password: &'static str,
    pub proxy_password: &'static str,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[cfg_attr(all(feature = "uniffi", feature = "mock"), derive(uniffi::Enum))]
pub enum MockAlternative {
    #[default]
    Pass,
    Confirm,
    Reject,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum MockRecheck {
    Keep,
    Reject,
    #[default]
    Pass,
}

#[derive(Debug, Clone)]
pub enum PromptStep {
    Password,
    Keyboard(KbdRequest),
    HostKey,
    Banner(String),
}

#[cfg(feature = "mock")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum MockForwardStep {
    Lost,
    Reconnected,
    GaveUp,
    Traffic { open: u32, total: u64, sent: u64, received: u64 },
}

#[cfg(feature = "mock")]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum MockEntry {
    Folder,
    File { size: u64, modified: u64, mode: u32 },
    Link { to: String },
    Other,
    Unusable,
}

#[cfg(feature = "mock")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum MockMonitorMode {
    Demo,
    Slow,
    Paused,
    Unsupported,
}

#[cfg(feature = "mock")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum MockAgentMode {
    Unavailable,
    Absent,
    Stale,
    Stopped,
    Running,
    Unsupported,
    Installing,
    Upgrading,
    Denied,
    AppOutdated,
    Removing,
    Password,
    AbsentFails,
}

#[cfg(feature = "mock")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum MockProcessesMode {
    Demo,
    Paused,
    Unsupported,
    TooMany,
    Failed,
}

#[cfg(feature = "mock")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum MockSignalAnswer {
    Sent,
    Gone,
    Denied,
    Changed,
    Foreign,
    Unknown,
    Paused,
    Failed,
}

#[cfg(feature = "mock")]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct MockKeptOpen {
    pub name: String,
    pub attach: bool,
}

#[cfg(feature = "mock")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum MockKeeping {
    On,
    NoAgent,
    Version,
    Failed,
    Encoding,
}

#[cfg(feature = "mock")]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum MockTransferStep {
    Started { total: u64, offset: u64 },
    Progress { moved: u64, total: u64 },
    Verifying,
    Lost,
    Reconnected,
    Done,
    Failed,
    Exists,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl App {
    #[cfg_attr(feature = "uniffi", uniffi::constructor)]
    pub fn mock(scenario: MockScenario, listener: Arc<dyn Listener>) -> Arc<App> {
        let mock = MockBackend::new(scenario);
        let app = App::owned(|_| mock.clone(), listener);
        if matches!(scenario, MockScenario::Showcase | MockScenario::Overview | MockScenario::Management) {
            costs::seed(&app);
        }
        #[cfg(feature = "mock")]
        let _ = app.mock.set(mock);
        app
    }
}

const GATE_WAIT: Duration = Duration::from_secs(30);

#[derive(Clone)]
pub struct Gate(Arc<GateState>);

struct GateState {
    call: (&'static str, u32),
    entered: watch::Sender<bool>,
    released: watch::Sender<bool>,
    timed_out: AtomicBool,
}

impl Gate {
    fn new(op: &'static str, call: u32) -> Gate {
        Gate(Arc::new(GateState {
            call: (op, call),
            entered: watch::Sender::new(false),
            released: watch::Sender::new(false),
            timed_out: AtomicBool::new(false),
        }))
    }

    pub async fn entered(&self) {
        let (op, call) = self.0.call;
        let mut entered = self.0.entered.subscribe();
        let waited = tokio::time::timeout(GATE_WAIT, entered.wait_for(|entered| *entered)).await;
        assert!(waited.is_ok(), "{op} call {call}: not entered within {GATE_WAIT:?}");
    }

    pub fn reached(&self) -> bool {
        *self.0.entered.borrow()
    }

    pub fn release(&self) {
        self.0.released.send_replace(true);
        self.assert_not_timed_out();
    }

    pub(crate) fn assert_not_timed_out(&self) {
        let (op, call) = self.0.call;
        assert!(!self.0.timed_out.load(Ordering::SeqCst), "{op} call {call}: not released within {GATE_WAIT:?}");
    }

    async fn wait(&self) {
        self.0.entered.send_replace(true);
        let mut released = self.0.released.subscribe();
        let deadline = std::time::Instant::now() + GATE_WAIT;
        while tokio::time::timeout(
            deadline.saturating_duration_since(std::time::Instant::now()),
            released.wait_for(|released| *released),
        )
        .await
        .is_err()
        {
            if std::time::Instant::now() >= deadline {
                self.0.timed_out.store(true, Ordering::SeqCst);
                self.assert_not_timed_out();
            }
        }
    }
}

fn present<T>(secret: Option<T>) -> &'static str {
    if secret.is_some() { "set" } else { "none" }
}

type Events = Arc<dyn Fn(SessionEvent) + Send + Sync>;

pub struct MockBackend {
    docker: Mutex<HashMap<Uuid, Arc<Mutex<MockDocker>>>>,
    me: Weak<MockBackend>,
    state: Mutex<State>,
    keystore_reads: watch::Sender<Option<tokio::time::Instant>>,
    #[cfg(feature = "mock")]
    floods: Arc<AtomicU32>,
    #[cfg(feature = "mock")]
    flooded: Arc<std::sync::atomic::AtomicU64>,
}

#[derive(Default)]
struct State {
    #[cfg(test)]
    dns_pending: bool,
    ai: ai::Ai,
    management: HashMap<Uuid, manage::Fixture>,
    windows: HashSet<Uuid>,
    without_windows_agent: bool,
    openssh: HashMap<Uuid, OpensshSource>,
    openssh_removals: HashMap<Uuid, OpensshRemoval>,
    desktops: HashMap<Uuid, MockScreen>,
    routes: Vec<MockRoute>,
    route_scene: Option<MockRouteScene>,
    latencies: HashMap<Uuid, MockLatency>,
    tunnels: HashMap<Uuid, MockTunnels>,
    names: HashMap<String, std::net::IpAddr>,
    agent_break: Option<(u32, MockBreak)>,
    agent_writes: Vec<(Uuid, rokan_core::collect::manage::ManageRequest)>,
    data_dir: Option<PathBuf>,
    keystore_error: Option<KeyStoreError>,
    keystore_waits: bool,
    password_needed: bool,
    password_only: bool,
    components_missing: bool,
    root_missing: bool,
    recoverable: bool,
    root: [u8; 32],
    cloud_session: Option<Zeroizing<String>>,
    vault_locked: bool,
    lock_password: Option<Zeroizing<String>>,
    locked: bool,
    released: bool,
    vault: Option<OpenState>,
    prompts: Option<Arc<dyn UserPrompts>>,
    settings: Option<Vec<u8>>,
    transfer_limit: u64,
    themes: Vec<ThemeFile>,
    themes_unreadable: bool,
    plugin_files: BTreeMap<String, Vec<u8>>,
    catalog: BTreeMap<String, Vec<u8>>,
    serial: u128,
    connections: Vec<ConnectionProfile>,
    passwords: HashSet<Uuid>,
    proxy_passwords: HashSet<Uuid>,
    groups: Vec<Group>,
    keys: Vec<KeyInfo>,
    deployments: Vec<Deployment>,
    trusted: HashMap<Endpoint, Vec<PublicKey>>,
    previews: VecDeque<ImportPreview>,
    commits: VecDeque<BResult<ImportReport>>,
    calls: Vec<String>,
    counts: HashMap<&'static str, u32>,
    fail: HashMap<String, BackendError>,
    gates: HashMap<(&'static str, u32), Gate>,
    after: HashMap<(&'static str, u32), Gate>,
    #[cfg(feature = "mock")]
    held: HashMap<String, Gate>,
    dropped: HashMap<&'static str, u32>,
    expected: HashMap<&'static str, Zeroizing<String>>,
    matched: HashMap<&'static str, bool>,
    script: Vec<u8>,
    sessions: Vec<(Uuid, Events)>,
    open_hook: Option<Arc<dyn Fn(Uuid) + Send + Sync>>,
    prompt: Option<PromptStep>,
    once: Option<PromptStep>,
    armed: Option<(HostKeyKind, MockKnownSource)>,
    import_records: Vec<Record>,
    import_skipped: Vec<Skipped>,
    links: Vec<Arc<MockTerminalLink>>,
    host_key_calls: Vec<HostKeyCall>,
    last_trial: Option<TrialCall>,
    next_trial: Option<MockTrial>,
    close_delay: Duration,
    deploying: HashMap<Uuid, u32>,
    writes: rokan_core::ssh::DeploymentWrites,
    forwards: Vec<Forward>,
    forward_links: Vec<Arc<MockForwardLink>>,
    #[cfg(test)]
    pin_links: Vec<Arc<MockPinLink>>,
    #[cfg(test)]
    after_pin_start: Option<Box<dyn FnOnce() + Send>>,
    #[cfg(test)]
    pin_interaction: bool,
    transfer_links: Vec<Arc<MockTransfer>>,
    discards: Vec<TransferRequest>,
    quick_commands: Option<Vec<u8>>,
    commands: Vec<Command>,
    costs: Vec<Cost>,
    registries: costs::Registries,
    recent: Vec<RecentPath>,
    bench_results: Vec<rokan_core::vault::secrets::BenchResult>,
    host_info: super::HostInfo,
    remotes: HashMap<Uuid, Arc<MockRemote>>,
    locals: HashMap<PathBuf, LocalEntry>,
    local_trees: HashMap<PathBuf, Tree>,
    local_dirs: Vec<PathBuf>,
    local_removed: Vec<PathBuf>,
    monitors: HashMap<Uuid, Monitored>,
    monitors_dropped: usize,
    lines: HashMap<Vec<(Uuid, u64)>, Line>,
    servers: HashMap<Line, (String, Endpoint)>,
    monitor_lines: Vec<(Uuid, Line)>,
    uploads: Vec<(Uuid, Upload, Arc<[u8]>)>,
    kept: HashMap<Uuid, Vec<Kept>>,
    keeping: HashMap<Uuid, Keeping>,
    recheck: MockRecheck,
    alternative: MockAlternative,
    confirmations: HashMap<Uuid, u64>,
    revoke_result: Option<RevokeStatus>,
    kept_opens: Vec<(Uuid, Open)>,
    staged: Option<Vec<u8>>,
    checks: Arc<()>,
    needs_restart: bool,
}

impl MockBackend {
    pub fn new(scenario: MockScenario) -> Arc<MockBackend> {
        let locked = scenario == MockScenario::Locked;
        let mut state = State {
            root_missing: matches!(scenario, MockScenario::RootMissing | MockScenario::RootMissingRecoverable),
            recoverable: scenario == MockScenario::RootMissingRecoverable,
            password_needed: scenario == MockScenario::PasswordNeeded,
            password_only: scenario == MockScenario::PasswordNeeded,
            root: ROOT,
            cloud_session: None,
            vault_locked: locked,
            lock_password: locked.then(|| Zeroizing::new(TEST_PASSWORD.to_owned())),
            themes_unreadable: scenario == MockScenario::ThemesUnreadable,
            ..State::default()
        };
        match scenario {
            MockScenario::Populated { connections, groups } => state.populate(connections, groups),
            MockScenario::UserThemes | MockScenario::ThemesUnreadable | MockScenario::Locked => state.populate(3, 1),
            MockScenario::Showcase => state.showcase(),
            MockScenario::Overview => state.overview(),
            MockScenario::Management => state.management(),
            MockScenario::FirstRun | MockScenario::RootMissing | MockScenario::RootMissingRecoverable | MockScenario::PasswordNeeded => {}
            MockScenario::KeyStoreWaiting => state.keystore_waits = true,
            MockScenario::KeyStoreDenied => state.keystore_error = Some(KeyStoreError::Rejected("denied".into())),
            MockScenario::KeyStoreUnavailable => state.keystore_error = Some(KeyStoreError::SystemUnavailable(-25291)),
        }
        state.populate_ai();
        if locked {
            let first = state.connections[0].id;
            let settings = format!(r#"{{"format":1,"welcome_done":true,"restore_connections":true,"last_connections":["{first}"]}}"#);
            state.settings = Some(settings.into_bytes());
        }
        if scenario == MockScenario::UserThemes {
            state.themes = vec![
                ThemeFile {
                    name: "alt".into(),
                    bytes: Some(br##"{"format":1,"name":"Alt","colors":{"background":"#000000","button_primary":"#edcbab","field":"#192839","panel_raised":"#334455","text":"#ffddee"}}"##.to_vec()),
                },
                ThemeFile {
                    name: "broken".into(),
                    bytes: Some(b"{".to_vec()),
                },
            ];
        }
        Arc::new_cyclic(|me| MockBackend {
            docker: Mutex::default(),
            me: me.clone(),
            state: Mutex::new(state),
            keystore_reads: watch::Sender::new(None),
            #[cfg(feature = "mock")]
            floods: Arc::default(),
            #[cfg(feature = "mock")]
            flooded: Arc::default(),
        })
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn fail_next(&self, op: &str, error: BackendError) {
        self.lock().fail.insert(op.to_owned(), error);
    }

    pub fn gate(&self, op: &'static str, call: u32) -> Gate {
        let gate = Gate::new(op, call);
        self.lock().gates.insert((op, call), gate.clone());
        gate
    }

    pub fn gate_after(&self, op: &'static str, call: u32) -> Gate {
        let gate = Gate::new(op, call);
        self.lock().after.insert((op, call), gate.clone());
        gate
    }

    pub fn count(&self, op: &str) -> u32 {
        self.lock().counts.get(op).copied().unwrap_or(0)
    }

    pub fn dropped(&self, op: &str) -> u32 {
        self.lock().dropped.get(op).copied().unwrap_or(0)
    }

    pub fn calls(&self) -> Vec<String> {
        self.lock().calls.clone()
    }

    pub fn expect_secret(&self, slot: &'static str, value: &str) {
        self.lock().expected.insert(slot, Zeroizing::new(value.to_owned()));
    }

    pub fn secret_matched(&self, slot: &str) -> Option<bool> {
        self.lock().matched.get(slot).copied()
    }

    pub fn set_settings(&self, bytes: Option<Vec<u8>>) {
        self.lock().settings = bytes;
    }

    pub fn set_components_missing(&self, missing: bool) {
        self.lock().components_missing = missing;
    }

    pub fn settings(&self) -> Option<Vec<u8>> {
        self.lock().settings.clone()
    }

    pub fn set_user_themes(&self, themes: Vec<ThemeFile>) {
        self.lock().themes = themes;
    }

    pub fn set_plugin_file(&self, name: &str, bytes: Vec<u8>) {
        self.lock().plugin_files.insert(name.into(), bytes);
    }

    pub fn set_catalog(&self, files: impl IntoIterator<Item = (String, Vec<u8>)>) {
        self.lock().catalog = files.into_iter().collect();
    }

    pub fn plugin_file(&self, name: &str) -> Option<Vec<u8>> {
        self.lock().plugin_files.get(name).cloned()
    }

    fn call(&self, op: &'static str, detail: Option<String>) -> Call<'_> {
        self.claim(op, detail, |_| ()).0
    }

    fn claim<Q>(&self, op: &'static str, detail: Option<String>, take: impl FnOnce(&mut State) -> Q) -> (Call<'_>, Q) {
        let mut state = self.lock();
        state.calls.push(detail.unwrap_or_else(|| op.to_owned()));
        let call = self.counted(&mut state, op);
        (call, take(&mut state))
    }

    fn quiet(&self, op: &'static str) -> Call<'_> {
        self.counted(&mut self.lock(), op)
    }

    fn counted(&self, state: &mut State, op: &'static str) -> Call<'_> {
        let count = state.counts.entry(op).or_default();
        *count += 1;
        let key = (op, *count);
        Call {
            mock: self,
            op,
            gate: state.gates.remove(&key),
            after: state.after.remove(&key),
            failure: state.fail.remove(op),
            done: false,
        }
    }

    fn check_secrets(&self, op: &'static str, secrets: [(&'static str, Option<&str>); 2]) {
        let mut state = self.lock();
        state.check_secret(op, secrets[0].1);
        for (slot, value) in secrets {
            state.check_secret(slot, value);
        }
    }

    fn run<'a, T: Send + 'a>(&'a self, op: &'static str, work: impl FnOnce(&mut State) -> BResult<T> + Send + 'a) -> BoxFuture<'a, BResult<T>> {
        self.run_with(op, None, work)
    }

    fn run_with<'a, T: Send + 'a>(
        &'a self,
        op: &'static str,
        detail: Option<String>,
        work: impl FnOnce(&mut State) -> BResult<T> + Send + 'a,
    ) -> BoxFuture<'a, BResult<T>> {
        self.finish(self.call(op, detail), work)
    }

    fn finish<'a, T: Send + 'a>(&'a self, call: Call<'a>, work: impl FnOnce(&mut State) -> BResult<T> + Send + 'a) -> BoxFuture<'a, BResult<T>> {
        Box::pin(call.run(async move { work(&mut self.lock()) }))
    }
}

struct Call<'a> {
    mock: &'a MockBackend,
    op: &'static str,
    gate: Option<Gate>,
    after: Option<Gate>,
    failure: Option<BackendError>,
    done: bool,
}

impl Call<'_> {
    async fn run<T>(mut self, work: impl Future<Output = BResult<T>>) -> BResult<T> {
        let result = match self.enter().await {
            Ok(()) => work.await,
            Err(e) => Err(e),
        };
        if let Some(gate) = self.after.take() {
            gate.wait().await;
        }
        self.done = true;
        result
    }

    async fn enter(&mut self) -> BResult<()> {
        if let Some(gate) = self.gate.take() {
            gate.wait().await;
        }
        self.failure.take().map_or(Ok(()), Err)
    }
}

impl Drop for Call<'_> {
    fn drop(&mut self) {
        if !self.done {
            *self.mock.lock().dropped.entry(self.op).or_default() += 1;
        }
    }
}

impl State {
    fn check_secret(&mut self, key: &str, value: Option<&str>) {
        if let Some((key, expected)) = self.expected.remove_entry(key) {
            self.matched.insert(key, value == Some(expected.as_str()));
        }
    }

    fn next_id(&mut self) -> Uuid {
        self.serial += 1;
        Uuid::from_u128(self.serial)
    }
}

#[cfg(test)]
mod tests;
