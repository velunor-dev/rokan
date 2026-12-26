//! Only the watched host has a Docker handle. A new watch prevents stale results from updating
//! the current page. Already dispatched operations may finish and record activity for the old host.
//! Only non-secret rows and activity survive unwatch.
//! The monitor samples independently, using the line it already owns.
//! What the app says itself is kept beside its text and rendered again when the language changes.
//! What Docker says stays as it came.

mod actions;
mod container;
mod display;
mod images;
mod logs;
mod resources;
mod run;
mod selection;

pub use display::{container_fix, restart_label};
pub use logs::{LogDelta, PullDelta};
pub use run::ContainerJob;

use crate::app::{Core, ModelId};
use crate::backend::{BackendError, DockerLink, DockerOperation as Operation};
use crate::errors::error_text;
use crate::hosts::{Hosts, SearchKind, SearchResult};
use crate::i18n::{self, Arg, Text, t, tf};
use crate::monitor::{self, Monitor};
use crate::sessions::Sessions;
use crate::text::TextQuery;
use display::image_name;
use images::{display_quantity, display_size};
#[cfg(test)]
use resources::reason;
use resources::{Resources, anonymous, resources};
use rokan_core::collect::docker::{self, ProbeResult};
pub use rokan_core::collect::docker::{
    Container, Image as ContainerImage, Level as LogLevel, Mount, Network as ContainerNetwork, Port, Project, RunSpec, Volume as ContainerVolume,
};
use rokan_core::ssh::{DockerError, Snapshot};
use run::run_error;
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::Notify;
use tokio::task::AbortHandle;
use uuid::Uuid;

#[cfg(feature = "uniffi")]
#[uniffi::remote(Record)]
pub struct Project {
    pub name: String,
    pub status: String,
    pub config_files: Vec<String>,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Record)]
pub struct Mount {
    pub kind: String,
    pub source: String,
    pub destination: String,
    pub read_only: bool,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Record)]
pub struct Port {
    pub container_port: String,
    pub host_ip: String,
    pub host_port: String,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Record)]
pub struct RunSpec {
    pub image: String,
    pub name: String,
    pub ports: Vec<String>,
    pub env: Vec<String>,
    pub mounts: Vec<String>,
    pub restart: String,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Enum)]
pub enum LogLevel {
    Info,
    Warn,
    Error,
    Debug,
    Other,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Record)]
pub struct ContainerImage {
    pub id: String,
    pub repository: String,
    pub tag: String,
    pub size: String,
    pub created_at: String,
    pub dangling: bool,
    pub architecture: String,
    pub layers: Option<u32>,
    pub command: String,
    pub workdir: String,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Record)]
pub struct ContainerNetwork {
    pub id: String,
    pub name: String,
    pub driver: String,
    pub scope: String,
    pub subnet: String,
    pub gateway: String,
    pub project: Option<String>,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Record)]
pub struct ContainerVolume {
    pub name: String,
    pub driver: String,
    pub mountpoint: String,
    pub created_at: String,
    pub size: String,
    pub project: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum ContainerStatus {
    #[default]
    Idle,
    Connecting,
    ConnectionFailed,
    Loading,
    Ready,
    Empty,
    PermissionDenied,
    NotInstalled,
    DaemonDown,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum Tab {
    #[default]
    Containers,
    Images,
    Volumes,
    Networks,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum ContainerAction {
    Start,
    Stop,
    Restart,
    Remove { volumes: bool },
    StartAll,
    StopAll,
    RestartAll,
    Rebuild,
    Down,
    RemoveImage,
    PruneImages,
    PruneSystem,
    RemoveVolume,
    RemoveNetwork,
}
#[derive(Debug)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Error))]
pub enum ContainersError {
    Changed { message: String },
    Failed { message: String },
}
#[derive(Debug)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Error))]
pub enum RunError {
    Invalid { message: String },
}
impl std::fmt::Display for ContainersError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Failed { message } | Self::Changed { message } => f.write_str(message),
        }
    }
}
impl std::error::Error for ContainersError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum ContainerSheet {
    Run,
    Pull,
    Volume,
    Network,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum ContainerConsole {
    #[default]
    Logs,
    Environment,
    Mounts,
    Compose,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ContainerRequest {
    pub id: u64,
    pub target: String,
    pub action: ContainerAction,
    pub confirmation: Confirmation,
}

#[derive(Debug, Clone, Default)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ContainerVersions {
    pub revision: u64,
    pub pull_version: u64,
}

#[derive(Debug, Clone, Default)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ContainersSnapshot {
    pub revision: u64,
    pub connection: String,
    pub tab: Tab,
    pub status: ContainerStatus,
    pub version: String,
    pub compose: Option<String>,
    pub message: String,
    pub groups: Vec<ContainerGroup>,
    pub projects: Vec<Project>,
    pub compose_issues: HashMap<String, String>,
    pub counts: Vec<u32>,
    pub rows_version: u64,
    pub container_table: ResourceTable,
    pub resource_table: ResourceTable,
    pub row_selection: Option<String>,
    pub selected_row: Option<ContainerRow>,
    pub interactive: bool,
    pub sheet: Option<ContainerSheet>,
    pub image: String,
    pub console: ContainerConsole,
    pub compose_issue: Option<String>,
    pub pending: Option<ContainerRequest>,
    pub estimating: bool,
    pub error: Option<String>,
    pub enter_ready: bool,
    pub pull_version: u64,
    pub disclosure_version: u64,
    pub selected: Option<String>,
    pub details: Option<ContainerDetails>,
    pub activity: Vec<ContainerActivity>,
    pub loading_resources: bool,
    pub filters: Vec<ContainerFilter>,
    pub summary: String,
    pub note: String,
}
#[derive(Debug, Clone)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ContainerFilter {
    pub title: String,
    pub count: String,
}
#[derive(Debug, Clone)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ContainerGroup {
    pub project: Option<String>,
    pub offset: u32,
    pub count: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ResourceTable {
    pub count: u32,
    pub block_size: u32,
    pub blocks: Vec<u64>,
}

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ContainerRow {
    pub id: String,
    pub short_id: String,
    pub name: String,
    pub image: String,
    pub project: Option<String>,
    pub state: String,
    pub running: bool,
    pub status: String,
    pub uptime: String,
    pub ports: String,
    pub cpu: String,
    pub load: String,
    pub cpu_share: Option<f64>,
    pub memory: String,
    pub memory_usage: String,
    pub memory_limit: String,
    pub memory_share: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct HostContainer {
    pub id: String,
    pub name: String,
    pub running: bool,
    pub load: String,
    pub standing: String,
}

#[derive(Debug, Clone)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum ResourceRow {
    Container(ContainerRow),
    Image(ImageRow),
    Volume(VolumeRow),
    Network(NetworkRow),
}

#[derive(Debug, Default)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ResourcePage {
    pub version: u64,
    pub rows: Vec<ResourceRow>,
    pub ids: Vec<String>,
}

#[derive(Default, Clone)]
struct Rows {
    containers: Vec<ContainerRow>,
    images: Vec<ImageRow>,
    image_users: HashMap<String, Vec<String>>,
    volumes: Vec<VolumeRow>,
    networks: Vec<NetworkRow>,
}
#[derive(Debug, Clone)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ContainerActivity {
    pub at: u64,
    pub target: String,
    pub action: String,
    pub success: bool,
}
#[derive(Debug, Clone)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ContainerDetails {
    pub id: String,
    pub name: String,
    pub image: String,
    pub image_created: String,
    pub command: String,
    pub env_keys: Vec<String>,
    pub ports: String,
    pub forward: Option<Port>,
    pub mounts: Vec<Mount>,
    pub networks: HashMap<String, String>,
    pub restart: String,
    pub restart_count: u64,
    pub health: String,
}
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ImageRow {
    pub row_id: String,
    pub name: String,
    pub short_id: String,
    pub reference: String,
    pub size: String,
    pub usage: String,
    pub image: ContainerImage,
    pub disabled_reason: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct VolumeRow {
    pub name: String,
    pub mounted: String,
    pub size: String,
    pub volume: ContainerVolume,
    pub anonymous: bool,
    pub mounts: HashMap<String, String>,
    pub disabled_reason: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct NetworkRow {
    pub short_id: String,
    pub attached: String,
    pub network: ContainerNetwork,
    pub addresses: HashMap<String, String>,
    pub builtin: bool,
    pub disabled_reason: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
#[cfg_attr(feature = "uniffi", uniffi(name = "ContainerConfirmation"))]
pub struct Confirmation {
    pub key: Arc<ContainerConfirmationKey>,
    pub title: String,
    pub consequence: String,
    pub action: String,
    pub items: Vec<String>,
    pub size: Option<String>,
}
#[derive(Debug, Clone)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct LogLine {
    pub text: String,
    pub level_start: u32,
    pub level_length: u32,
    pub level: LogLevel,
    pub tone: LogTone,
}
#[derive(Debug, Clone, Default)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct LogsSnapshot {
    pub stream: u64,
    pub first: u64,
    pub next: u64,
    pub id: String,
    pub lines: Vec<LogLine>,
    pub following: bool,
    pub ended: Option<String>,
}
#[derive(Debug, Clone)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PullLayer {
    pub id: String,
    pub status: String,
    pub current: Option<u64>,
    pub total: Option<u64>,
}
#[derive(Debug, Clone, Default)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PullState {
    pub summary: String,
    pub image: String,
    pub running: bool,
    pub layers: Vec<PullLayer>,
    pub other: Vec<String>,
    pub ended: Option<String>,
    pub success: bool,
    pub failure: Option<String>,
}

#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct Containers {
    inner: Arc<Inner>,
}

struct Inner {
    core: Arc<Core>,
    hosts: Arc<Hosts>,
    sessions: Arc<Sessions>,
    monitor: Arc<Monitor>,
    state: Mutex<State>,
}

#[derive(Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct ContainerConfirmationKey {
    epoch: u64,
    target: String,
    action: ContainerAction,
    identity: Identity,
}

#[derive(Debug, PartialEq, Eq)]
enum Identity {
    Name(String),
    Compose {
        files: Vec<String>,
        members: Vec<(String, String)>,
    },
    Image {
        id: String,
        repository: String,
        tag: String,
        dangling: bool,
    },
    Prune(Vec<String>),
    Volume,
    System,
}

#[derive(Default)]
struct State {
    lang: &'static str,
    prefix: Option<docker::Prefix>,
    epoch: u64,
    cleared_at: u64,
    paused: bool,
    logging_enabled: bool,
    destination: Option<String>,
    enter_after_run: bool,
    ticket: u64,
    rows: Rows,
    sample: Option<(Instant, u64)>,
    rate: Option<u64>,
    log_bytes: usize,
    host: Option<Uuid>,
    link: Option<Arc<dyn DockerLink>>,
    view: ContainersSnapshot,
    index: HashMap<Uuid, Vec<Container>>,
    history: HashMap<Uuid, Vec<ContainerActivity>>,
    details: Option<docker::Details>,
    env: HashMap<String, String>,
    poll: Option<AbortHandle>,
    inspect: Option<AbortHandle>,
    logging: Option<AbortHandle>,
    pulling: Option<AbortHandle>,
    refresh: Arc<Notify>,
    logs: LogsSnapshot,
    lines: VecDeque<LogLine>,
    pull: PullState,
    message: Option<Said>,
    logs_ended: Option<Said>,
    pull_ended: Option<Said>,
    pull_start: u64,
    layer_versions: Vec<u64>,
    output_next: u64,
}

enum Said {
    App(Text),
    Docker(String),
}

impl Said {
    fn render(&self, lang: &str) -> String {
        match self {
            Self::App(text) => text.render(lang),
            Self::Docker(text) => text.clone(),
        }
    }
}

struct Session {
    host: Uuid,
    epoch: u64,
    link: Arc<dyn DockerLink>,
    ticket: u64,
}

fn stop(job: &mut Option<AbortHandle>) {
    if let Some(task) = job.take() {
        task.abort();
    }
}

impl State {
    fn leave(&mut self) {
        stop(&mut self.poll);
        stop(&mut self.inspect);
        stop(&mut self.logging);
        stop(&mut self.pulling);
        *self = Self {
            lang: i18n::current_tag(),
            epoch: self.epoch + 1,
            ticket: self.ticket + 1,
            paused: self.paused,
            logs: LogsSnapshot {
                stream: self.logs.stream + 1,
                ..Default::default()
            },
            pull_start: self.view.pull_version + 1,
            view: ContainersSnapshot {
                revision: self.view.revision,
                rows_version: self.view.rows_version + u64::from(self.view.container_table.count != 0 || self.view.resource_table.count != 0),
                pull_version: self.view.pull_version + u64::from(!self.pull.summary.is_empty()),
                disclosure_version: self.view.disclosure_version + 1,
                ..Default::default()
            },
            cleared_at: self.cleared_at,
            index: std::mem::take(&mut self.index),
            history: std::mem::take(&mut self.history),
            ..Default::default()
        };
    }
    fn say(&mut self, said: Said) {
        self.view.message = said.render(self.lang);
        self.message = Some(said);
    }
    fn record(&mut self, host: Uuid, target: String, action: &str, success: bool) {
        let history = self.history.entry(host).or_default();
        history.insert(
            0,
            ContainerActivity {
                at: monitor::now(),
                target,
                action: action.into(),
                success,
            },
        );
        history.truncate(100);
    }
    fn session(&self) -> Result<Session, ContainersError> {
        match (self.host, self.link.clone()) {
            (Some(host), Some(link)) if matches!(self.view.status, ContainerStatus::Ready | ContainerStatus::Empty) => Ok(Session {
                host,
                epoch: self.epoch,
                link,
                ticket: self.ticket,
            }),
            _ => Err(failed("containers-unavailable")),
        }
    }
}

fn failed(id: &str) -> ContainersError {
    ContainersError::Failed { message: t(id) }
}
fn changed() -> ContainersError {
    ContainersError::Changed {
        message: t("containers-changed"),
    }
}
impl From<DockerError> for Said {
    fn from(error: DockerError) -> Self {
        Self::App(match error {
            DockerError::Failed(text) => return Self::Docker(text),
            DockerError::Changed => Text::new("containers-changed"),
            DockerError::Manager(e) => error_text(&BackendError::Manager(e)),
            DockerError::Unavailable(result) => Text::new(probe_status(result).1),
            DockerError::InvalidOutput => Text::new("containers-invalid-output"),
            DockerError::Run(e) => Text::new(run_error(e)),
        })
    }
}
impl From<DockerError> for ContainersError {
    fn from(error: DockerError) -> Self {
        if matches!(error, DockerError::Changed) {
            return changed();
        }
        Self::Failed {
            message: Said::from(error).render(i18n::current_tag()),
        }
    }
}

fn probe_status(result: ProbeResult) -> (ContainerStatus, &'static str) {
    match result {
        ProbeResult::NotInstalled => (ContainerStatus::NotInstalled, "containers-not-installed"),
        ProbeResult::DaemonDown => (ContainerStatus::DaemonDown, "containers-daemon-down"),
        ProbeResult::PermissionDenied | ProbeResult::SudoNeedsPassword => (ContainerStatus::PermissionDenied, "containers-denied"),
        ProbeResult::Ready { .. } => (ContainerStatus::Loading, "containers-loading"),
    }
}

fn unavailable(error: DockerError) -> (ContainerStatus, Said) {
    match error {
        DockerError::Unavailable(result) => {
            let (status, id) = probe_status(result);
            (status, Said::App(Text::new(id)))
        }
        error => (ContainerStatus::ConnectionFailed, error.into()),
    }
}

impl Containers {
    pub(crate) fn new(core: Arc<Core>, hosts: Arc<Hosts>, sessions: Arc<Sessions>, monitor: Arc<Monitor>) -> Self {
        Self {
            inner: Arc::new(Inner {
                core,
                hosts,
                sessions,
                monitor,
                state: Mutex::new(State {
                    lang: i18n::current_tag(),
                    ..Default::default()
                }),
            }),
        }
    }
    pub(crate) fn search(&self, query: String) -> Vec<SearchResult> {
        let query = query.trim();
        if query.is_empty() {
            return vec![];
        }
        let matcher = TextQuery::new(query);
        self.inner.core.snapshot(
            || {
                let mut index = self.inner.monitor.container_rows();
                let live: std::collections::HashSet<_> = index.keys().copied().collect();
                let (host, cache) = {
                    let state = self.inner.state.lock().unwrap();
                    (state.host, state.index.clone())
                };
                for (id, rows) in cache {
                    if Some(id) == host || !index.contains_key(&id) {
                        index.insert(id, rows);
                    }
                }
                let mut results = Vec::new();
                for (id, rows) in index {
                    let Some(name) = self.inner.hosts.known(id) else { continue };
                    for row in rows {
                        if ![&row.name, &row.image, &row.id].iter().any(|value| matcher.matches(value)) {
                            continue;
                        }
                        results.push(SearchResult {
                            kind: SearchKind::Container,
                            id: format!("{id}:{}", row.id),
                            name: row.name,
                            detail: format!("{name} · {}", row.image),
                            current: Some(id) == host,
                            connected: live.contains(&id) || Some(id) == host,
                            latency: None,
                            last_used: String::new(),
                            size: String::new(),
                        });
                    }
                }
                results.sort_by(|a, b| b.current.cmp(&a.current).then(a.name.cmp(&b.name)).then(a.id.cmp(&b.id)));
                results.truncate(10);
                results
            },
            Vec::clear,
        )
    }
    pub(crate) fn clear(&self) {
        let mut state = self.inner.state.lock().unwrap();
        let watched = !state.view.connection.is_empty();
        state.leave();
        state.index.clear();
        state.history.clear();
        state.cleared_at = state.epoch;
        drop(state);
        if watched {
            self.inner.notify();
        }
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Containers {
    pub fn watch_target(&self, connection: String, id: Option<String>, interactive: bool) {
        let inner = &self.inner;
        let mut state = inner.state.lock().unwrap();
        let logging = state.logging_enabled;
        state.leave();
        state.logging_enabled = logging;
        state.view.interactive = interactive;
        state.destination = id;
        if inner.core.admit_unlocked().is_err() {
            return;
        }
        state.view.connection = connection.clone();
        state.view.status = ContainerStatus::Connecting;
        state.say(Said::App(Text::new("containers-connecting")));
        if let Ok(host) = Uuid::parse_str(&connection) {
            state.host = Some(host);
            let (inner, epoch, wake) = (inner.clone(), state.epoch, state.refresh.clone());
            state.poll = Some(
                self.inner
                    .core
                    .runtime
                    .spawn(async move { inner.poll(host, epoch, wake, interactive).await })
                    .abort_handle(),
            );
        } else {
            state.view.status = ContainerStatus::ConnectionFailed;
            state.say(Said::App(Text::new("containers-unavailable")));
        }
        drop(state);
        inner.notify();
    }
    pub fn watch_default(&self) {
        let targets = self.inner.hosts.command_targets();
        let find = |id: &String| targets.iter().find(|host| host.id == *id);
        if find(&self.inner.state.lock().unwrap().view.connection).is_some() {
            return;
        }
        let focused = self.inner.sessions.focused_connection();
        match focused.as_ref().and_then(find).or(targets.first()) {
            Some(host) => self.watch_target(host.id.clone(), None, false),
            None => self.unwatch(),
        }
    }
    pub fn refresh(&self) {
        self.inner.state.lock().unwrap().refresh.notify_one();
    }
    pub fn retry(&self) {
        let host = self.inner.state.lock().unwrap().host;
        if let Some(host) = host {
            self.watch_target(host.to_string(), None, true);
        }
    }
    pub fn unwatch(&self) {
        let mut state = self.inner.state.lock().unwrap();
        if state.view.status == ContainerStatus::Idle {
            return;
        }
        state.leave();
        drop(state);
        self.inner.notify();
    }
    pub fn versions(&self) -> ContainerVersions {
        self.inner.core.snapshot(
            || {
                let mut state = self.inner.state.lock().unwrap();
                state.localize();
                ContainerVersions {
                    revision: state.view.revision,
                    pull_version: state.view.pull_version,
                }
            },
            |v| *v = Default::default(),
        )
    }
    pub fn state(&self) -> ContainersSnapshot {
        self.inner.core.snapshot(
            || {
                let mut state = self.inner.state.lock().unwrap();
                state.localize();
                let mut view = state.view.clone();
                if let Some(history) = state.host.and_then(|id| state.history.get(&id)) {
                    view.activity = history.clone();
                    for entry in &mut view.activity {
                        entry.action = i18n::tf_in(state.lang, &entry.action, &[]);
                    }
                }
                state.describe(&mut view);
                view
            },
            |s| *s = Default::default(),
        )
    }
    pub fn reveal_env(&self, id: String, key: String) -> Option<String> {
        self.inner.core.snapshot(
            || {
                let state = self.inner.state.lock().unwrap();
                if state.paused || state.view.selected.as_ref() != Some(&id) {
                    return None;
                }
                state.env.get(&key).cloned()
            },
            |value| *value = None,
        )
    }
    pub async fn available_images(&self) -> Result<Vec<String>, ContainersError> {
        let Session { link, ticket, .. } = self.inner.state.lock().unwrap().session()?;
        let images = link.images().await?;
        if self.inner.state.lock().unwrap().ticket != ticket || self.inner.core.admit_unlocked().is_err() {
            return Err(changed());
        }
        Ok(images.into_iter().filter(|image| !image.dangling).map(|image| image_name(&image)).collect())
    }
}

impl Confirmation {
    async fn down(mut self, link: &dyn DockerLink) -> Result<Self, ContainersError> {
        let (networks, volumes) = tokio::join!(link.networks(), link.volumes());
        let target = &self.key.target;
        let networks = networks
            .unwrap_or_default()
            .into_iter()
            .filter(|n| n.project.as_ref() == Some(target))
            .map(|n| n.name)
            .collect::<Vec<_>>();
        let volumes = volumes
            .unwrap_or_default()
            .into_iter()
            .filter(|v| v.project.as_ref() == Some(target) && !anonymous(&v.name))
            .map(|v| v.name)
            .collect::<Vec<_>>();
        if !networks.is_empty() {
            self.consequence
                .push_str(&tf("containers-down-networks", &[("names", Arg::Str(i18n::list(&networks, &i18n::current())))]));
        }
        if !volumes.is_empty() {
            self.consequence
                .push_str(&tf("containers-down-volumes", &[("names", Arg::Str(i18n::list(&volumes, &i18n::current())))]));
        }
        Ok(self)
    }

    async fn removal(mut self, link: &dyn DockerLink) -> Result<Self, ContainersError> {
        let target = &self.key.target;
        let details = link.details(target).await;
        let sizes = if details
            .as_ref()
            .is_ok_and(|d| d.mounts.iter().any(|m| m.kind == "volume" && anonymous(&m.source)))
        {
            link.volumes()
                .await
                .unwrap_or_default()
                .into_iter()
                .map(|v| (v.name, v.size))
                .collect::<HashMap<_, _>>()
        } else {
            HashMap::new()
        };
        self.items.clear();
        match details {
            Ok(d) if matches!(&self.key.identity,Identity::Name(name) if *name == d.name) => {
                let lang = i18n::current();
                self.items = d
                    .mounts
                    .into_iter()
                    .filter(|m| m.kind == "volume" && anonymous(&m.source))
                    .map(|m| {
                        let size = sizes.get(&m.source).filter(|s| !s.is_empty()).map_or("—", String::as_str);
                        format!("{} · {}", &m.source[..12], display_quantity(size, &lang))
                    })
                    .collect();
            }
            Ok(_) | Err(DockerError::Changed) => return Err(changed()),
            Err(_) => {
                self.consequence.push_str(&t("containers-mounts-unknown"));
            }
        }
        Ok(self)
    }
}

impl State {
    fn confirmation(&self, target: String, action: ContainerAction) -> Option<Confirmation> {
        let state = self;
        let op = state.resolve(&target, action).ok()?;
        let key = Arc::new(state.confirmation_key(&target, action, &op)?);
        let mut items = Vec::new();
        let mut size = None;
        let mut name = target.clone();
        let mut extra = String::new();
        use ContainerAction::*;
        let (title, body) = match op {
            Operation::Container(row, _) if matches!(action, Remove { .. } | Stop) => {
                name = row.name;
                extra = row.image;
                if action == Stop {
                    let mut ports = row
                        .ports
                        .split(',')
                        .filter_map(|binding| {
                            let (address, _) = binding.split_once("->")?;
                            address.rsplit(':').next()?.trim().parse::<u16>().ok()
                        })
                        .collect::<Vec<_>>();
                    ports.sort_unstable();
                    ports.dedup();
                    extra = i18n::list(&ports.iter().map(u16::to_string).collect::<Vec<_>>(), &i18n::current());
                    (
                        "containers-stop-title",
                        if ports.is_empty() { "containers-stop-body" } else { "containers-stop-ports" },
                    )
                } else {
                    if let Some(details) = state.details.as_ref().filter(|d| d.id == target) {
                        items.extend(
                            details
                                .mounts
                                .iter()
                                .filter(|m| m.kind == "volume" && anonymous(&m.source))
                                .map(|m| m.source.clone()),
                        );
                    }
                    ("containers-remove-title", "containers-remove-body")
                }
            }
            Operation::Compose(..) if matches!(action, StopAll | Down) => {
                items = state
                    .containers()
                    .iter()
                    .filter(|c| c.project.as_ref() == Some(&target))
                    .map(|c| c.name.clone())
                    .collect();
                extra = i18n::list(&items, &i18n::current());
                if action == Down {
                    ("containers-down-title", "containers-down-body")
                } else {
                    ("containers-stop-all-title", "containers-stop-all-body")
                }
            }
            Operation::Image(image) => {
                if image.dangling {
                    name = image.id;
                    size = Some(display_quantity(&image.size, &i18n::current()));
                    ("containers-image-title", "containers-image-body")
                } else {
                    name = image_name(&image);
                    ("containers-image-title", "containers-tag-body")
                }
            }
            Operation::Prune => {
                let lang = i18n::current();
                let mut bytes = Some(0u64);
                for image in state.dangling() {
                    items.push(format!("{} · {} · {}", image.id, display_quantity(&image.size, &lang), image.created_at));
                    bytes = bytes.and_then(|sum| sum.checked_add(docker::bytes(&image.size)?));
                }
                size = bytes.map(|n| display_size(n, &lang));
                ("containers-prune-title", "containers-prune-body")
            }
            Operation::Volume(_) => ("containers-volume-title", "containers-volume-body"),
            Operation::Network { name: network, .. } => {
                name = network;
                ("containers-network-title", "containers-network-body")
            }
            _ => return None,
        };
        let args = [
            ("name", Arg::Str(name)),
            ("extra", Arg::Str(extra)),
            ("size", Arg::Str(size.clone().unwrap_or_else(|| "—".into()))),
        ];
        Some(Confirmation {
            key,
            title: tf(title, &args),
            consequence: tf(body, &args),
            action: t(if action == Stop { "containers-stop-button" } else { action.label() }),
            items,
            size,
        })
    }
}

impl Session {
    async fn system_prune_confirmation(&self) -> Result<Confirmation, ContainersError> {
        let bytes = self.link.prune_estimate().await?;
        let epoch = self.epoch;
        let target = self.host.to_string();
        let size = display_size(bytes, &i18n::current());
        Ok(Confirmation {
            key: Arc::new(ContainerConfirmationKey {
                epoch,
                target,
                action: ContainerAction::PruneSystem,
                identity: Identity::System,
            }),
            title: t("containers-system-title"),
            consequence: tf("containers-system-body", &[("size", Arg::Str(size.clone()))]),
            action: t("containers-prune-system"),
            items: [
                "containers-system-stopped",
                "containers-system-networks",
                "containers-system-images",
                "containers-system-cache",
            ]
            .into_iter()
            .map(t)
            .collect(),
            size: Some(size),
        })
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Containers {
    pub fn run_preview(&self, spec: RunSpec) -> Result<String, RunError> {
        let args = docker::run_args(&spec).map_err(|e| RunError::Invalid { message: t(run_error(e)) })?;
        let state = self.inner.state.lock().unwrap();
        Ok(format!("{} {}", state.prefix.unwrap_or(docker::Prefix::Docker).command(), args.join(" ")))
    }
    pub async fn compose_file(&self, project: String) -> Result<String, ContainersError> {
        let (Session { link, ticket, .. }, paths) = {
            let state = self.inner.state.lock().unwrap();
            (state.session()?, state.project(&project)?.config_files.clone())
        };
        let result = link.compose_file(paths).await.map_err(|_| failed("containers-file-error"));
        if self.inner.state.lock().unwrap().ticket != ticket || self.inner.core.admit_unlocked().is_err() {
            return Err(changed());
        }
        result
    }
    pub fn set_error(&self, error: Option<String>, disclosure_version: u64) {
        let mut state = self.inner.state.lock().unwrap();
        if state.view.disclosure_version != disclosure_version || state.view.error == error {
            return;
        }
        state.view.error = error;
        drop(state);
        self.inner.notify();
    }
    pub fn set_following(&self, following: bool) {
        self.inner.state.lock().unwrap().logs.following = following;
    }
    pub fn pull(&self, image: String) {
        let mut state = self.inner.state.lock().unwrap();
        if state.pull.running || !state.selectable() {
            return;
        }
        self.inner.start_stream(&mut state, image, true);
        drop(state);
        self.inner.core.notify_only(ModelId::Containers);
    }
    pub fn cancel_pull(&self) {
        let mut state = self.inner.state.lock().unwrap();
        if !state.pull.running {
            return;
        }
        stop(&mut state.pulling);
        state.pull.running = false;
        state.end_pull(Said::App(Text::new("containers-cancelled")));
        state.sample_pull(Instant::now());
        if let Some(host) = state.host {
            let image = state.pull.image.clone();
            state.record(host, image, "containers-pull", false);
        }
        drop(state);
        self.inner.notify();
    }
}

fn current(job: &Option<AbortHandle>) -> bool {
    job.as_ref().is_some_and(|h| h.id() == tokio::task::id())
}

impl Inner {
    fn notify(&self) {
        self.state.lock().unwrap().view.revision += 1;
        self.core.notify(ModelId::Containers)
    }
    async fn poll(self: Arc<Self>, host: Uuid, epoch: u64, wake: Arc<Notify>, interactive: bool) {
        let result = self.load(host, epoch, wake, interactive).await;
        if let Err((status, reason)) = result {
            let mut state = self.state.lock().unwrap();
            if state.epoch != epoch {
                return;
            }
            state.view.status = status;
            state.say(reason);
            state.index.remove(&host);
            if state.view.container_table.count != 0 || state.view.resource_table.count != 0 {
                state.view.rows_version += 1;
                state.rows = Rows::default();
                state.view.groups.clear();
                state.view.container_table = Default::default();
                state.view.resource_table = Default::default();
            }
            state.invalidate();
            state.close_logs();
            self.reconcile(&mut state);
            drop(state);
            self.notify();
        }
    }
    async fn load(self: &Arc<Self>, host: Uuid, epoch: u64, wake: Arc<Notify>, interactive: bool) -> Result<(), (ContainerStatus, Said)> {
        let backend = &self.core.backend;
        let link = backend
            .docker(host)
            .map_err(|e| (ContainerStatus::ConnectionFailed, Said::App(error_text(&e))))?;
        let Some((probe, prefix)) = link.probe(interactive).await.map_err(unavailable)? else {
            return Ok(());
        };
        let ProbeResult::Ready { version, compose } = probe else {
            return Err(unavailable(DockerError::Unavailable(probe)));
        };
        {
            let mut state = self.state.lock().unwrap();
            if state.epoch != epoch {
                return Ok(());
            }
            if !state.history.contains_key(&host) {
                for &(target, action) in link.initial_activity() {
                    state.record(host, target.into(), action, true);
                }
            }
            state.link = Some(link.clone());
            state.prefix = Some(prefix);
            state.view.version = version;
            state.view.compose = compose;
            state.view.status = ContainerStatus::Loading;
            state.say(Said::App(Text::new("containers-loading")));
        }
        self.notify();
        let mut ticks = tokio::time::interval(Duration::from_secs(2));
        ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut force = true;
        ticks.tick().await;
        loop {
            while self.state.lock().unwrap().paused {
                wake.notified().await;
            }
            let Some(Snapshot { containers, projects }) = link.refresh().await.map_err(unavailable)? else {
                return Ok(());
            };
            let request = {
                let mut state = self.state.lock().unwrap();
                if state.epoch != epoch {
                    return Ok(());
                }
                let first = state.view.status == ContainerStatus::Loading;
                let changed = state.index.get(&host).is_none_or(|old| old != &containers);
                let projects_changed = state.view.projects != projects;
                let refs_changed = changed
                    && state.index.get(&host).is_none_or(|old| {
                        old.len() != containers.len() || old.iter().zip(&containers).any(|(a, b)| a.id != b.id || a.name != b.name || a.image != b.image)
                    });
                if first {
                    state.view.message.clear();
                }
                state.view.status = if containers.is_empty() {
                    ContainerStatus::Empty
                } else {
                    ContainerStatus::Ready
                };
                if projects_changed {
                    state.view.projects = projects;
                }
                if first || changed {
                    state.index.insert(host, containers.clone());
                    state.set_containers(&containers);
                }
                if first || changed || projects_changed {
                    state.update_compose_issues();
                    self.reconcile(&mut state);
                }
                let view = &mut state.view;
                let fetch = view.tab != Tab::Containers && (force || refs_changed || view.loading_resources);
                let notify = first || changed || projects_changed || fetch != view.loading_resources;
                view.loading_resources = fetch;
                let request = fetch.then_some(view.tab);
                drop(state);
                if notify {
                    self.notify();
                }
                request
            };
            if force || request.is_some() {
                let counts = link.resource_counts().await.unwrap_or_default();
                let mut state = self.state.lock().unwrap();
                if state.epoch != epoch {
                    return Ok(());
                }
                if state.view.counts != counts {
                    state.view.counts = counts;
                    drop(state);
                    self.notify();
                }
            }
            if let Some(tab) = request {
                let resources = resources(link.as_ref(), tab, &containers).await;
                let mut state = self.state.lock().unwrap();
                if state.epoch != epoch {
                    return Ok(());
                }
                if state.view.tab == tab {
                    state.view.loading_resources = false;
                    state.set_resources(resources);
                    self.reconcile(&mut state);
                    drop(state);
                    self.notify();
                }
            }
            force = tokio::select! {_ = wake.notified()=>true,_=ticks.tick()=>false};
        }
    }
}

#[cfg(test)]
mod tests;

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn resource_ready(name: String, driver: String) -> bool {
    !name.trim().is_empty() && !driver.is_empty()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum LogTone {
    Normal,
    Muted,
    Warning,
    Alert,
}

fn log_tone(level: LogLevel) -> LogTone {
    match level {
        LogLevel::Error => LogTone::Alert,
        LogLevel::Warn => LogTone::Warning,
        LogLevel::Debug => LogTone::Muted,
        _ => LogTone::Normal,
    }
}

#[derive(Debug, Clone, Copy)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum ContainerCommand {
    Logs,
    Enter,
    Compose,
    Request { action: ContainerAction },
}

#[derive(Debug, Clone)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ContainerMenuItem {
    pub command: ContainerCommand,
    pub title: String,
    pub icon: crate::icons::Icon,
    pub disabled: bool,
    pub danger: bool,
    pub separator: bool,
    pub hint: Option<String>,
}

fn menu_item(command: ContainerCommand, issue: Option<&str>) -> ContainerMenuItem {
    use crate::i18n::t;
    use crate::icons::Icon;
    use ContainerAction::*;
    use ContainerCommand::*;
    let (key, icon) = match command {
        Logs => ("ui-container-logs", Icon::TextAlignLeft),
        Enter => ("ui-container-enter", Icon::TerminalWindow),
        Compose => ("ui-container-view-compose", Icon::FileText),
        Request { action } => match action {
            Start | StartAll => (action.label(), Icon::Play),
            Stop | StopAll => (action.label(), Icon::Stop),
            Restart | RestartAll => (action.label(), Icon::ArrowClockwise),
            Rebuild => (action.label(), Icon::Package),
            Remove { .. } | Down => (action.label(), Icon::Trash),
            _ => ("ui-delete", Icon::Trash),
        },
    };
    let mut title = t(key);
    if matches!(command, Request { action: StopAll | Down }) {
        title.push('…');
    }
    let danger = matches!(icon, Icon::Stop | Icon::Trash);
    let separator = matches!(command, Compose | Request { action: StopAll });
    let hint = issue.map(str::to_owned).or_else(|| match command {
        Enter => Some(t("ui-tip-container-enter")),
        Request { action: Rebuild } => Some(t("ui-tip-compose-rebuild")),
        Request { action: Down } => Some(t("ui-tip-compose-down")),
        _ => None,
    });
    ContainerMenuItem {
        command,
        title,
        icon,
        danger,
        separator,
        hint,
        disabled: issue.is_some(),
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn compose_menu(issue: Option<String>) -> Vec<ContainerMenuItem> {
    use ContainerAction::*;
    use ContainerCommand::*;
    [
        Request { action: StartAll },
        Request { action: RestartAll },
        Request { action: Rebuild },
        Compose,
        Request { action: StopAll },
        Request { action: Down },
    ]
    .map(|command| menu_item(command, issue.as_deref()))
    .into()
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn container_menu(state: String) -> Vec<ContainerMenuItem> {
    use ContainerAction::*;
    use ContainerCommand::*;
    let mut commands = vec![Logs];
    if state == "running" {
        commands.extend([Enter, Request { action: Restart }, Request { action: Stop }]);
    } else {
        commands.push(Request { action: Start });
    }
    commands.push(Request {
        action: Remove { volumes: false },
    });
    commands.into_iter().map(|command| menu_item(command, None)).collect()
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn resource_delete(action: ContainerAction, reason: Option<String>) -> ContainerMenuItem {
    menu_item(ContainerCommand::Request { action }, reason.as_deref())
}
