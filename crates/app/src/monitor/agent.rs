//! Agent operations and history import. Reserve operations per connection across row changes.
//! Match replies by operation number. A reply that comes too late still tells that the host is no longer busy, and has
//! the line that took over looked at, since that may be waiting for it. Keep failed upgrade information per line so a probe
//! does not automatically repeat it. A locked probe leaves discovery pending.
//! A monitored host about which a probe learned nothing is probed again by the ticks, and nothing of that shows before
//! it changes what is known. While the app is locked that waits, and it ends with the line.
//! A server that refuses to run commands will do so again, so that is not repeated.
//! What is known of a running agent can be out of date: another computer can have replaced it. So an update of one
//! that looks current probes it first, and an answer that no current agent gives makes the caller ask for a new probe.
//! An operation belongs to the line it starts on. Ask for the password of that line's user and server, because the
//! record can already name another one.
//! Uninstall can end kept sessions before replying. Track execution separately from the
//! password prompt. Use monotonic time for the two-second grace period for queued exits
//! even without a monitor ticker. Only sessions attached before completion qualify.
//!
//! A Windows line has an `account`, and its agent has its own sentences. A probe without an answer is a failure there, not
//! a host without an agent: its card has to stay. That failure (`silence`) ends with the next answer, unlike the one of
//! a change (`failure`). A Windows host that cannot have an agent still counts as one that needs it.
//! `AgentRefusal::Shell` is a host that logs in to neither PowerShell nor the command prompt, through one of which the
//! agent is reached.
//! A first install that does not start is undone on the host.
//! The one install that adding a Windows computer asked for follows the first probe that answers, on the computer that is
//! saved, and only starts where nothing is installed. It is asked for until it has started, or until there is nothing to
//! install: a busy host gets it on the next probe. Hosts that wait for it are probed as soon as they connect, because
//! without monitoring nothing else would do so before a page opens. An uninstall is refused once the line differs from
//! the one that `Monitor::uninstall_confirmation` showed.
//! Once OpenSSH is removed the host is disconnected, and the row goes with the line. So how far that is stays in
//! `Versions::openssh` until the agent is changed again or the host gets another line, and what keeps the host connected
//! is ended.
//!
//! Treat remote timestamps as untrusted. Convert checked ages within one day to local time
//! at arrival, keeping only increasing points. Merge only for the original collector.

use super::history::{JOIN_GAP_MS, Values};
use super::{Gone, Inner, MonitorStatus, Row, SYSTEM_RETRY, Versions, now};
use crate::activity::Event;
use crate::app::{AppError, ModelId, app_error};
use crate::backend::{AgentFault, AgentInfo, Backend, Installed, MonitorError};
use crate::i18n::{Arg, Text};
use crate::manage::ManageStatus;
use crate::prompts::SudoAction;
use rokan_core::collect::{Past, Summary};
use rokan_core::ssh::{AgentFailure, AgentSystem, AgentTarget, Line, OpensshRemoval, RootAccess};
use std::collections::HashMap;
use std::sync::Arc;
use tokio::time::{Duration, Instant};
use uuid::Uuid;

const UNSUPPORTED: &str = "monitor-agent-unsupported-system";
const NO_ROOT: &str = "monitor-agent-fail-root";
const BLOCKED: &str = "win-agent-blocked";
const EXIT_GRACE: Duration = Duration::from_secs(2);
const DAY_SECS: u64 = 86_400;
const DAY_POINTS: usize = 8640;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum MonitorAgentState {
    Unsupported,
    Absent,
    Installing,
    Running,
    Upgrading,
    Stopped,
    Denied,
    AppOutdated,
    Removing,
    Blocked,
}

/// Why a Windows host cannot get an agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum AgentRefusal {
    OldSystem,
    Shell,
    StandardUser,
}

impl AgentRefusal {
    pub(crate) fn texts(self, user: &str) -> (&'static str, Text) {
        match self {
            Self::OldSystem | Self::Shell => ("win-agent-old", Text::new("win-agent-old-note")),
            Self::StandardUser => ("win-agent-admin", Text::new("win-agent-admin-note").arg("user", Arg::Str(user.into()))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct MonitorAgent {
    pub state: MonitorAgentState,
    pub text: String,
    /// The line below `text`.
    pub detail: Option<String>,
    /// What the agent is for, to go with the sentence that asks for one. `text` says it already for a Windows host.
    #[cfg_attr(feature = "uniffi", uniffi(default = None))]
    pub purpose: Option<String>,
    pub note: String,
    pub failed: bool,
    pub others: u32,
}

#[derive(Clone, Copy)]
pub(super) enum Operation {
    Probing,
    Retrying,
    ManagementProbe,
    ProbeForInstall,
    Installing(AgentTarget, RootAccess, SudoAction),
    Upgrading(AgentTarget),
    Removing { root: RootAccess, openssh: bool },
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Change {
    Install,
    Uninstall { openssh: bool },
}

impl Operation {
    fn installs(self) -> bool {
        matches!(self, Self::ProbeForInstall | Self::Installing(..) | Self::Upgrading(_))
    }
}

#[derive(Clone, Copy)]
enum Removal {
    Running,
    Completed(Instant),
}

#[derive(Clone, Default)]
pub(super) struct Agent {
    pub(super) checked: bool,
    again: Option<u64>,
    removal: Option<Removal>,
    pub(super) info: Option<AgentInfo>,
    account: Option<String>,
    unsupported: Option<&'static str>,
    shell: bool,
    operation: Option<(Operation, u64)>,
    failure: Option<Text>,
    silence: Option<Text>,
    pub(super) asked: bool,
}

enum Answer {
    Probed(Result<Option<AgentInfo>, AgentFault>),
    Cancelled,
    Changed(Option<AgentInfo>),
    Failed(AgentFault, String, Option<AgentInfo>),
}

impl Agent {
    fn shown(&self) -> Option<Operation> {
        self.operation
            .map(|(operation, _)| operation)
            .filter(|operation| !matches!(operation, Operation::Retrying))
    }

    pub(super) fn repeats(&self) -> bool {
        self.again.is_some()
    }

    pub(super) fn removed_session(&self, attached: Instant) -> bool {
        match self.removal {
            Some(Removal::Running) => true,
            Some(Removal::Completed(end)) => attached < end && end.elapsed() < EXIT_GRACE,
            None => false,
        }
    }

    fn observed(&mut self, info: AgentInfo) {
        self.checked = true;
        self.removal = None;
        self.unsupported = (!info.init).then_some("monitor-agent-no-init");
        if info.foreign {
            self.failure = Some(Text::new("monitor-agent-fail-foreign"));
        }
        self.info = Some(info);
    }

    pub(super) fn system(&self) -> Option<AgentSystem> {
        Some(self.info.as_ref()?.target.system)
    }

    pub(super) fn distribution(&self) -> Option<&'static str> {
        match self.system()? {
            AgentSystem::Linux => None,
            AgentSystem::Mac => Some("macos"),
            AgentSystem::Windows => Some("windows"),
        }
    }

    pub(super) fn needs_agent(&self) -> bool {
        let refused = self.account.is_some() && self.unsupported == Some(UNSUPPORTED);
        refused
            || self
                .info
                .as_ref()
                .is_some_and(|info| info.target.system != AgentSystem::Linux && !matches!(info.installed, Installed::Running | Installed::Outdated))
    }

    pub(super) fn needed(&self, lang: &str) -> Option<String> {
        self.account.as_ref().filter(|_| self.needs_agent())?;
        let settled = Agent {
            operation: None,
            ..self.clone()
        };
        Some(settled.written(lang)?.text)
    }

    pub(super) fn runs(&self) -> bool {
        let changing = matches!(
            self.operation,
            Some((Operation::Installing(..) | Operation::Upgrading(_) | Operation::Removing { .. }, _))
        );
        !changing && self.info.as_ref().is_some_and(|info| info.init && info.installed == Installed::Running)
    }

    pub(super) fn missing(&self) -> bool {
        matches!(self.operation, Some((Operation::Removing { .. }, _))) || self.info.as_ref().is_some_and(|info| info.version.is_none())
    }

    pub(super) fn management(&self) -> ManageStatus {
        use ManageStatus as Status;
        if self.shown().is_some() || !self.checked {
            return Status::Checking;
        }
        if self.info.is_none() && self.silence.is_some() {
            return Status::ProbeFailed;
        }
        if self.unsupported.is_some() {
            return Status::Unsupported;
        }
        match self.info.as_ref().map(|i| i.installed) {
            None | Some(Installed::AppOutdated) => Status::Unsupported,
            Some(Installed::Absent | Installed::Denied) => Status::NotInstalled,
            Some(Installed::Outdated | Installed::Stopped) => Status::NeedsUpdate,
            Some(Installed::Running) => Status::Available,
            #[cfg(any(test, feature = "mock"))]
            Some(Installed::Installing | Installed::Upgrading | Installed::Removing) => Status::Checking,
        }
    }

    fn install(&self) -> Option<Operation> {
        let info = self.info.as_ref().filter(|i| i.init)?;
        match info.installed {
            Installed::Outdated => Some(Operation::Upgrading(info.target)),
            Installed::Denied => Some(Operation::Installing(info.target, info.root, SudoAction::Authorize)),
            Installed::Absent | Installed::Stopped => Some(Operation::Installing(info.target, info.root, SudoAction::Install)),
            _ => None,
        }
    }

    fn vacant(&self) -> bool {
        self.operation.is_none() && self.refusal().is_none() && self.info.as_ref().is_some_and(|info| info.installed == Installed::Absent && !info.foreign)
    }

    /// None: this does not tell whether the host has a working agent.
    fn works(&self) -> Option<bool> {
        match self.info.as_ref()?.installed {
            Installed::Running => Some(true),
            Installed::Outdated if self.installing() => Some(true),
            Installed::Absent => Some(false),
            _ => None,
        }
    }

    pub(super) fn uninstall(&self, openssh: bool) -> Option<Operation> {
        let info = self.info.as_ref()?;
        (info.init && (info.installed == Installed::Running || info.installed == Installed::Outdated && self.failure.is_some()))
            .then_some(Operation::Removing { root: info.root, openssh })
    }

    pub(super) fn installing(&self) -> bool {
        self.operation.is_some_and(|(operation, _)| operation.installs())
    }

    pub(super) fn message(&self) -> Option<Text> {
        if self.shown().is_some() {
            return None;
        }
        self.silence.as_ref().or(self.failure.as_ref()).cloned()
    }

    fn failed_with(&self, key: &str) -> bool {
        self.failure.as_ref().is_some_and(|failure| failure.id == key)
    }

    pub(super) fn refusal(&self) -> Option<AgentRefusal> {
        self.account.as_ref()?;
        if self.unsupported == Some(UNSUPPORTED) {
            return Some(if self.shell { AgentRefusal::Shell } else { AgentRefusal::OldSystem });
        }
        let info = self.info.as_ref()?;
        let missing = matches!(info.installed, Installed::Absent | Installed::Stopped | Installed::Denied);
        (missing && (info.root == RootAccess::None || self.failed_with(NO_ROOT))).then_some(AgentRefusal::StandardUser)
    }

    pub(super) fn written(self, lang: &str) -> Option<MonitorAgent> {
        use MonitorAgentState as S;
        let windows = self.account.is_some();
        let own = |windows_key, key| if windows { windows_key } else { key };
        let refused = self
            .refusal()
            .filter(|_| self.shown().is_none())
            .map(|refusal| refusal.texts(self.account.as_deref().unwrap_or_default()));
        let (state, text) = match self.shown() {
            Some(Operation::Installing(_, _, SudoAction::Authorize)) => (S::Installing, "monitor-agent-authorizing"),
            Some(Operation::Installing(..)) => (S::Installing, "monitor-agent-installing"),
            Some(Operation::Removing { .. }) => (S::Removing, "monitor-agent-removing"),
            Some(Operation::Upgrading(_)) => (S::Upgrading, "monitor-agent-upgrading"),
            _ if let Some((text, _)) = &refused => (S::Unsupported, *text),
            _ if let Some(reason) = self.unsupported => (S::Unsupported, reason),
            _ => match self.info.as_ref()?.installed {
                #[cfg(any(test, feature = "mock"))]
                Installed::Installing => (S::Installing, "monitor-agent-installing"),
                #[cfg(any(test, feature = "mock"))]
                Installed::Upgrading => (S::Upgrading, "monitor-agent-upgrading"),
                #[cfg(any(test, feature = "mock"))]
                Installed::Removing => (S::Removing, "monitor-agent-removing"),
                Installed::Absent | Installed::Stopped if self.failed_with(BLOCKED) => (S::Blocked, "win-agent-absent"),
                Installed::Absent => (S::Absent, own("win-agent-absent", "monitor-agent-absent")),
                Installed::Stopped => (S::Stopped, own("win-agent-stopped", "monitor-agent-stopped")),
                Installed::Running => (S::Running, "monitor-agent-running"),
                Installed::Outdated => (S::Upgrading, "monitor-agent-running"),
                Installed::Denied => (S::Denied, "monitor-agent-denied"),
                Installed::AppOutdated => (S::AppOutdated, "monitor-agent-app-outdated"),
            },
        };
        let detail = match (&refused, state) {
            (Some((_, detail)), _) => Some(detail.clone()),
            (None, S::Absent | S::Denied | S::Installing) => Some(Text::new(own("win-agent-root-note", "monitor-agent-root-note"))),
            _ => None,
        };
        let failure = self.message().filter(|_| refused.is_none());
        let text = if state == S::Running && failure.is_none() {
            match self.info.as_ref()?.version.as_ref() {
                Some(version) => Text::new("monitor-agent-version").arg("version", Arg::Str(version.clone())),
                None => Text::new("monitor-agent-active"),
            }
        } else {
            Text::new(text)
        };
        Some(MonitorAgent {
            state,
            text: text.render(lang),
            detail: detail.map(|detail| detail.render(lang)),
            purpose: (!windows).then(|| Text::new("monitor-needs-agent-detail").render(lang)),
            note: failure.as_ref().map(|error| error.render(lang)).unwrap_or_default(),
            failed: failure.is_some(),
            others: self.info.map_or(0, |i| i.others),
        })
    }
}

pub(super) fn with_openssh(agent: Option<MonitorAgent>, stage: Option<OpensshRemoval>, name: String, lang: &str) -> MonitorAgent {
    let Some(removal) = stage else {
        return MonitorAgent {
            state: MonitorAgentState::Removing,
            text: Text::new("win-openssh-removing").render(lang),
            detail: None,
            purpose: None,
            note: String::new(),
            failed: false,
            others: 0,
        };
    };
    let agent = agent.unwrap_or_else(|| MonitorAgent {
        state: MonitorAgentState::Absent,
        text: Text::new("win-agent-absent").render(lang),
        detail: None,
        purpose: None,
        note: String::new(),
        failed: false,
        others: 0,
    });
    MonitorAgent {
        note: Text::new(openssh_key(removal)).arg("host", Arg::Str(name)).render(lang),
        failed: removal != OpensshRemoval::Removed,
        ..agent
    }
}

pub(crate) fn openssh_key(removal: OpensshRemoval) -> &'static str {
    match removal {
        OpensshRemoval::Removed => "win-openssh-removed",
        OpensshRemoval::Failed => "win-openssh-failed",
        OpensshRemoval::Unconfirmed => "win-openssh-unconfirmed",
    }
}

fn sentence(fault: AgentFault, user: &str, windows: bool) -> Text {
    use AgentFailure::*;
    let key = match fault {
        AgentFault::Failed(failure) => match failure {
            UnsupportedSystem | UnsupportedShell => UNSUPPORTED,
            NoInit => "monitor-agent-no-init",
            Root => NO_ROOT,
            Password => "monitor-agent-fail-password",
            Sudoer => return Text::new("monitor-agent-fail-sudoer").arg("user", Arg::Str(user.into())),
            Tty => "monitor-agent-fail-tty",
            Foreign => "monitor-agent-fail-foreign",
            Start => "monitor-agent-fail-start",
            Older => "monitor-agent-fail-older",
            Busy => "monitor-agent-busy",
            PendingFirewall => "monitor-agent-pending-firewall",
            PendingSites => "monitor-agent-pending-sites",
            MissingFlock => "monitor-agent-missing-flock",
            Upload => "monitor-agent-failed-upload",
            Checksum => "monitor-agent-failed-checksum",
            Blocked if windows => BLOCKED,
            Execute | Blocked => "monitor-agent-failed-execute",
            Stop => "monitor-agent-failed-stop",
            Remove => "monitor-agent-failed-remove",
            Unknown => "monitor-agent-failed-other",
        },
        AgentFault::Paused => "monitor-agent-failed-paused",
        AgentFault::Locked => "monitor-agent-failed-locked",
        AgentFault::Rejected | AgentFault::Other => "monitor-agent-failed-other",
    };
    Text::new(key)
}

async fn run(inner: &Inner, id: Uuid, line: Line, operation: Operation) -> Answer {
    let backend = &*inner.core.backend;
    let (root, action) = match operation {
        Operation::Probing | Operation::Retrying => return Answer::Probed(backend.agent_probe(id, line).await),
        Operation::ManagementProbe | Operation::ProbeForInstall => {
            let mut result = backend.agent_probe(id, line).await;
            for delay in [250, 1000] {
                if !matches!(result, Err(AgentFault::Paused)) {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
                result = backend.agent_probe(id, line).await;
            }
            return Answer::Probed(result);
        }
        Operation::Upgrading(target) => {
            return changed(backend, id, line, backend.agent_upgrade(id, line, target).await, String::new()).await;
        }
        Operation::Installing(_, root, action) => (root, action),
        Operation::Removing { root, .. } => (root, SudoAction::Uninstall),
    };
    let Some(server) = backend.line_endpoint(id, line) else {
        return Answer::Failed(AgentFault::Other, String::new(), None);
    };
    let mut wrong = false;
    loop {
        let password = match root {
            RootAccess::None => return Answer::Failed(AgentFault::Failed(AgentFailure::Root), server.0, None),
            RootAccess::Password => {
                let Some(password) = inner.prompts.sudo(id, &server, action, wrong).await else {
                    return Answer::Cancelled;
                };
                Some(password)
            }
            RootAccess::Root | RootAccess::Sudo => None,
        };
        let result = if let Operation::Installing(target, ..) = operation {
            backend.agent_install(id, line, target, password).await
        } else {
            let mark = |removal| {
                if let Some(agent) = inner.lock().agent_mut(id)
                    && matches!(agent.operation, Some((Operation::Removing { .. }, _)))
                {
                    agent.removal = removal;
                }
            };
            mark(Some(Removal::Running));
            match backend.agent_uninstall(id, line, password).await {
                Ok(()) => {
                    mark(Some(Removal::Completed(Instant::now())));
                    if matches!(operation, Operation::Removing { openssh: true, .. }) {
                        inner.remove_openssh(id, line).await;
                    }
                    return Answer::Changed(None);
                }
                Err(fault) => {
                    mark(None);
                    Err(fault)
                }
            }
        };
        if root == RootAccess::Password && result == Err(AgentFault::Failed(AgentFailure::Password)) {
            wrong = true;
            continue;
        }
        return changed(backend, id, line, result, server.0).await;
    }
}

async fn changed(backend: &dyn Backend, id: Uuid, line: Line, result: Result<(), AgentFault>, user: String) -> Answer {
    match result {
        Ok(()) => match backend.agent_probe(id, line).await {
            Ok(Some(info)) => Answer::Changed(Some(info)),
            Ok(None) => Answer::Failed(AgentFault::Other, user, None),
            Err(fault) => Answer::Failed(fault, user, None),
        },
        Err(fault) => Answer::Failed(fault, user, backend.agent_probe(id, line).await.ok().flatten()),
    }
}

pub(super) fn imported(past: &Past, anchor_ms: u64) -> Vec<(u64, bool, Values)> {
    let mut kept: Vec<(u64, &Summary)> = Vec::new();
    for point in &past.points {
        let at = past
            .now
            .checked_sub(point.at)
            .filter(|&age| age <= DAY_SECS)
            .and_then(|age| age.checked_mul(1000))
            .and_then(|ms| anchor_ms.checked_sub(ms));
        if let Some(at) = at
            && kept.last().is_none_or(|&(last, _)| at > last)
        {
            kept.push((at, &point.summary));
        }
    }
    let day = kept.first().is_some_and(|&(at, _)| anchor_ms - at + JOIN_GAP_MS >= DAY_SECS * 1000);
    let cut = day || kept.len() > DAY_POINTS;
    let mut last: Option<u64> = None;
    kept[kept.len().saturating_sub(DAY_POINTS)..]
        .iter()
        .map(|&(at, summary)| {
            let gap = last.map_or(!cut, |last| at - last > JOIN_GAP_MS);
            last = Some(at);
            (at, gap, Values::from(summary))
        })
        .collect()
}

impl Inner {
    fn openssh(&self, id: Uuid, stage: Option<OpensshRemoval>) {
        {
            let mut state = self.lock();
            state.versions.openssh.insert(id, stage);
            state.versions.agent += 1;
            state.dirty = true;
        }
        self.core.notify(ModelId::Monitor);
    }

    async fn remove_openssh(&self, id: Uuid, line: Line) {
        self.openssh(id, None);
        let removal = self.core.backend.remove_openssh(id, line).await.unwrap_or(OpensshRemoval::Failed);
        self.openssh(id, Some(removal));
        if self.core.record(Event::Openssh(removal), Some((id, self.hosts.name(id))), None, None) {
            self.core.notify(ModelId::Activity);
        }
        if removal != OpensshRemoval::Failed
            && let Some(app) = self.core.app.get().and_then(std::sync::Weak::upgrade)
        {
            app.disconnect_host(id.to_string());
            let _ = app.background().removed(&[id]).await;
            let forwards = app.forwards();
            for forward in forwards.rows_for(id.to_string()) {
                forwards.stop(forward.id).await;
            }
        }
    }

    async fn install_once(self: Arc<Self>, id: Uuid, line: Line, possible: bool) {
        let backend = &self.core.backend;
        if possible {
            let wanted = matches!(backend.wants_agent_install(id, line).await, Ok(true));
            if !wanted || self.change(&id.to_string(), Change::Install, Some(line)).is_err() {
                return;
            }
        }
        if matches!(backend.take_agent_install(id, line).await, Ok(true)) {
            self.hosts.refresh().await;
        }
    }

    pub(super) fn expect_agents(self: &Arc<Self>, arrived: &[(Uuid, Line)]) {
        for &(id, line) in arrived {
            if self.hosts.profile(id, |profile| profile.options.install_agent) == Some(true) && self.core.backend.line_windows(id, line) {
                self.probe_management(id);
            }
        }
    }

    pub(super) fn probe(self: &Arc<Self>, id: Uuid, row: &mut Row, tick: u64, agents: &mut HashMap<Uuid, Operation>, versions: &mut Versions) {
        let queried = row.disks_at > tick && row.querying.is_none();
        let ready = match row.status {
            MonitorStatus::Live => queried,
            MonitorStatus::Slow => queried && row.sampling.is_none() && row.naming.is_none(),
            MonitorStatus::Unsupported => true,
            _ => false,
        };
        let operation = match row.agent.again {
            _ if !row.agent.checked => Operation::Probing,
            Some(at) if at <= tick && self.core.unlocked().is_some() => Operation::Retrying,
            _ => return,
        };
        if ready && !agents.contains_key(&id) {
            self.begin(id, row.line, &mut row.agent, operation, agents, versions);
        }
    }

    pub(super) fn probe_management(self: &Arc<Self>, id: Uuid) {
        let mut guard = self.lock();
        let state = &mut *guard;
        if state.closed || self.core.settings.monitor_enabled() || state.agents.contains_key(&id) || state.unmonitored.contains_key(&id) {
            return;
        }
        let Some(watched) = state.pinned.get(&id).or_else(|| state.wanted.get(&id)) else {
            return;
        };
        let (watched, agent) = state.unmonitored.entry(id).or_insert_with(|| (watched.clone(), Agent::default()));
        self.begin(id, watched.line, agent, Operation::ManagementProbe, &mut state.agents, &mut state.versions);
    }

    pub(super) fn look_again(self: &Arc<Self>, id: Uuid, line: Line) -> bool {
        let mut guard = self.lock();
        let state = &mut *guard;
        let retrying = matches!(state.agents.get(&id), Some(Operation::Retrying));
        if state.closed || state.agents.contains_key(&id) && !retrying || !state.reads(id, line) {
            return false;
        }
        let agent = match (state.rows.get_mut(&id), state.unmonitored.get_mut(&id)) {
            (Some(row), _) => &mut row.agent,
            (None, Some((_, agent))) => agent,
            (None, None) => return false,
        };
        if retrying {
            let Some((operation, _)) = &mut agent.operation else { return false };
            *operation = Operation::ManagementProbe;
            state.agents.insert(id, *operation);
            return true;
        }
        self.begin(id, line, agent, Operation::ManagementProbe, &mut state.agents, &mut state.versions);
        true
    }

    pub(super) fn change(self: &Arc<Self>, connection: &str, change: Change, asked: Option<Line>) -> Result<(), AppError> {
        let busy = || app_error(&Text::new("monitor-agent-busy"));
        let id = Uuid::parse_str(connection).map_err(|_| busy())?;
        let app = self.core.app.get().and_then(std::sync::Weak::upgrade);
        if let Some(reason) = app.and_then(|app| app.manage().plugin_task_on(id).or_else(|| app.plugins().task_on(id))) {
            return Err(app_error(&reason));
        }
        {
            let mut guard = self.lock();
            let state = &mut *guard;
            if state.closed || state.agents.contains_key(&id) || asked.is_some_and(|line| !state.reads(id, line)) {
                return Err(busy());
            }
            if matches!(change, Change::Uninstall { .. })
                && state
                    .firewall_pending
                    .get(&id)
                    .is_some_and(|(_, until)| until.is_none_or(|time| time > Instant::now()))
            {
                return Err(app_error(&Text::new("monitor-agent-pending-firewall")));
            }
            if let Change::Uninstall { openssh } = change
                && state
                    .confirmed
                    .get(&id)
                    .map_or(openssh, |then| state.uninstall_target(id).as_ref() != Some(then))
            {
                return Err(app_error(&Text::new("monitor-agent-changed")));
            }
            let unavailable = |agent: &Agent| {
                if let Some(reason) = agent.unsupported {
                    app_error(&Text::new(reason))
                } else {
                    busy()
                }
            };
            let (line, agent, monitored) = if let Some(row) = state.rows.get_mut(&id) {
                (row.line, &mut row.agent, true)
            } else if !self.core.settings.monitor_enabled() {
                if change == Change::Install {
                    let watched = state.pinned.get(&id).or_else(|| state.wanted.get(&id)).ok_or_else(busy)?;
                    state.unmonitored.entry(id).or_insert_with(|| (watched.clone(), Agent::default()));
                }
                let (watched, agent) = state.unmonitored.get_mut(&id).ok_or_else(busy)?;
                (watched.line, agent, false)
            } else {
                return Err(busy());
            };
            let operation = if let Change::Uninstall { openssh } = change {
                agent.uninstall(openssh)
            } else if !monitored && !agent.checked || agent.management() == ManageStatus::Available {
                Some(Operation::ProbeForInstall)
            } else {
                agent.install()
            }
            .ok_or_else(|| unavailable(agent))?;
            if matches!(operation, Operation::Upgrading(_) | Operation::ProbeForInstall) {
                state.failed_upgrades.remove(&(id, line));
            }
            self.begin(id, line, agent, operation, &mut state.agents, &mut state.versions);
            state.confirmed.remove(&id);
            state.versions.agent += 1;
        }
        self.core.notify(ModelId::Monitor);
        self.core.notify(ModelId::Manage);
        Ok(())
    }

    pub(super) fn recalled(&self, id: Uuid, generation: u64, past: Result<Option<Past>, MonitorError>) {
        let older = match past {
            Ok(Some(past)) => imported(&past, now()),
            _ => return,
        };
        let mut guard = self.lock();
        let state = &mut *guard;
        if !state.rows.get(&id).is_some_and(|row| row.generation == generation) {
            return;
        }
        let history = state.histories.entry(id).or_default();
        if let Some(merged) = history.merged(&older) {
            *history = merged;
            state.dirty = true;
        }
    }

    fn begin(self: &Arc<Self>, id: Uuid, line: Line, agent: &mut Agent, operation: Operation, agents: &mut HashMap<Uuid, Operation>, versions: &mut Versions) {
        agents.insert(id, operation);
        if !matches!(operation, Operation::Probing | Operation::Retrying | Operation::ManagementProbe) {
            versions.openssh.remove(&id);
        }
        let backend = &self.core.backend;
        agent.account = backend
            .line_windows(id, line)
            .then(|| backend.line_endpoint(id, line).map(|(user, _)| user).unwrap_or_default());
        versions.generation += 1;
        let number = versions.generation;
        if operation.installs() {
            *versions.attempts.entry(id).or_default() += 1;
        }
        agent.operation = Some((operation, number));
        let inner = self.clone();
        drop(self.spawn(async move {
            let answer = run(&inner, id, line, operation).await;
            let removed = matches!(answer, Answer::Changed(None));
            inner.answered(id, line, number, answer);
            if removed {
                let weak = Arc::downgrade(&inner);
                drop(inner);
                tokio::time::sleep(EXIT_GRACE).await;
                if let Some(inner) = weak.upgrade()
                    && let Some(agent) = inner.lock().agent_mut(id)
                    && matches!(agent.removal, Some(Removal::Completed(end)) if end.elapsed() >= EXIT_GRACE)
                {
                    agent.removal = None;
                }
            }
        }));
    }

    fn answered(self: &Arc<Self>, id: Uuid, line: Line, number: u64, answer: Answer) {
        use AgentFailure::{UnsupportedShell, UnsupportedSystem};
        let mut gone = Gone::default();
        let told = matches!(answer, Answer::Probed(Ok(Some(_))) | Answer::Changed(_));
        let probed = matches!(
            answer,
            Answer::Probed(Ok(Some(_)) | Err(AgentFault::Failed(UnsupportedSystem | UnsupportedShell)))
        );
        let applied = 'applied: {
            let mut guard = self.lock();
            let state = &mut *guard;
            if matches!(state.agents.remove(&id), Some(Operation::Upgrading(_)))
                && let Answer::Failed(fault, user, _) = &answer
                && state.reads(id, line)
            {
                let windows = self.core.backend.line_windows(id, line);
                state.failed_upgrades.insert((id, line), sentence(*fault, user, windows));
            }
            let (line, agent, monitored) = if let Some(row) = state.rows.get_mut(&id) {
                (row.line, &mut row.agent, true)
            } else if let Some((watched, agent)) = state.unmonitored.get_mut(&id) {
                (watched.line, agent, false)
            } else {
                break 'applied None;
            };
            let Some((operation, _)) = agent.operation.filter(|(_, ours)| *ours == number) else {
                break 'applied None;
            };
            agent.operation = None;
            let unknown = agent.account.is_some() && agent.info.is_none();
            match answer {
                Answer::Probed(Err(AgentFault::Locked)) => {}
                Answer::Probed(Err(fault)) if !probed && fault != AgentFault::Rejected && agent.info.is_none() => {
                    agent.again = Some(state.tick + SYSTEM_RETRY + 1);
                    if matches!(operation, Operation::Retrying) && agent.silence == unknown.then(|| sentence(fault, "", true)) {
                        return;
                    }
                }
                _ => agent.again = None,
            }
            if probed || matches!(answer, Answer::Changed(_) | Answer::Failed(..)) {
                agent.silence = None;
            }
            match answer {
                Answer::Probed(Err(AgentFault::Failed(failure @ (UnsupportedSystem | UnsupportedShell)))) => {
                    agent.checked = true;
                    agent.unsupported = Some(UNSUPPORTED);
                    agent.shell = failure == UnsupportedShell;
                }
                Answer::Probed(Ok(Some(info))) => {
                    let outdated = info.installed == Installed::Outdated;
                    let runs = info.installed == Installed::Running && info.target.system == AgentSystem::Windows;
                    agent.observed(info);
                    if outdated
                        && !matches!(operation, Operation::ProbeForInstall)
                        && let Some(failure) = state.failed_upgrades.get(&(id, line))
                    {
                        agent.failure = Some(failure.clone());
                    } else if (matches!(operation, Operation::ProbeForInstall) || outdated)
                        && let Some(next) = agent.install()
                    {
                        self.begin(id, line, agent, next, &mut state.agents, &mut state.versions);
                    }
                    if runs && let Some(row) = state.rows.get_mut(&id).filter(|row| row.status == MonitorStatus::Unsupported) {
                        row.let_go(MonitorStatus::Starting, state.tick, 1, &mut state.versions, &mut gone);
                    }
                }
                Answer::Probed(Err(fault)) if (!monitored || unknown) && fault != AgentFault::Locked => {
                    agent.checked = true;
                    agent.silence = Some(sentence(fault, "", agent.account.is_some()));
                }
                Answer::Probed(Ok(None)) if unknown => {
                    agent.checked = true;
                    agent.silence = Some(sentence(AgentFault::Other, "", true));
                }
                Answer::Probed(Err(AgentFault::Locked)) => {
                    state.unmonitored.remove(&id);
                    return;
                }
                Answer::Probed(_) => agent.checked = true,
                Answer::Cancelled => {}
                Answer::Changed(found) => {
                    agent.failure = None;
                    if let Some(info) = found {
                        agent.observed(info);
                    } else if let Some(info) = &mut agent.info {
                        info.installed = Installed::Absent;
                        info.version = None;
                        info.others = 0;
                    }
                    if let Some(row) = state.rows.get_mut(&id) {
                        let panel = row.monitor(id, state.histories.get(&id), state.tick, &crate::i18n::current(), false);
                        let retain = matches!(panel.usage.status, MonitorStatus::Live | MonitorStatus::Slow);
                        if retain {
                            row.filesystems.clear();
                        }
                        row.let_go(MonitorStatus::Starting, state.tick, 1, &mut state.versions, &mut gone);
                        row.retained = retain.then(|| Box::new(panel));
                    }
                }
                Answer::Failed(fault, user, found) => {
                    let absent = found.as_ref().or(agent.info.as_ref()).is_some_and(|info| info.installed == Installed::Absent);
                    let undone = absent && agent.account.is_some() && fault == AgentFault::Failed(AgentFailure::Start);
                    agent.failure = Some(match undone {
                        true => Text::new("win-agent-undone"),
                        false => sentence(fault, &user, agent.account.is_some()),
                    });
                    if let Some(info) = found {
                        agent.observed(info);
                    } else if fault == AgentFault::Failed(AgentFailure::Start)
                        && matches!(operation, Operation::Upgrading(_))
                        && let Some(info) = &mut agent.info
                    {
                        info.installed = Installed::Stopped;
                    }
                }
            }
            if let Some(row) = state.rows.get_mut(&id) {
                row.usage_dirty = true;
            }
            state.versions.agent += 1;
            state.dirty |= monitored;
            let agent = state.agent(id);
            let works = agent.filter(|_| told).and_then(Agent::works);
            Some((monitored, works, agent.filter(|agent| probed && agent.account.is_some()).map(Agent::vacant)))
        };
        drop(gone);
        let Some((monitored, works, vacant)) = applied else {
            let current = self.lock().watched(id).map(|watched| (id, watched.line));
            self.expect_agents(current.as_slice());
            self.core.notify_many(&[ModelId::Monitor, ModelId::Manage]);
            return;
        };
        if let Some(works) = works
            && let Some(app) = self.core.app.get().and_then(std::sync::Weak::upgrade)
        {
            app.background().probed(id, works);
        }
        if let Some(wanted) = vacant
            && self.hosts.profile(id, |profile| profile.options.install_agent) == Some(true)
        {
            drop(self.core.spawn(self.clone().install_once(id, line, wanted)));
        }
        if !monitored {
            self.core.notify(ModelId::Monitor);
        }
        self.core.notify(ModelId::Manage);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rokan_core::collect::Point;

    const NOW: u64 = 1_765_000_000;
    const ANCHOR: u64 = 1_800_000_000_000;

    #[test]
    fn management_guards_have_distinct_messages() {
        use AgentFailure::*;
        for lang in ["en", "zh-Hans"] {
            let messages = [MissingFlock, Busy, PendingSites, PendingFirewall].map(|fault| sentence(AgentFault::Failed(fault), "", false).render(lang));
            assert!(messages[0].contains("flock"));
            assert_eq!(messages.iter().collect::<std::collections::HashSet<_>>().len(), 4);
        }
    }

    fn point(at: u64, cpu: u16) -> Point {
        Point {
            at,
            summary: Summary {
                cpu: Some(cpu),
                ..Summary::default()
            },
        }
    }

    fn cpu(n: u16) -> Values {
        Values {
            cpu: Some(n),
            ..Values::default()
        }
    }

    fn past(now: u64, points: Vec<Point>) -> Past {
        Past { now, epoch: 1, points }
    }

    fn clean(points: &[(u64, bool, Values)]) {
        assert!(points.len() <= 8640);
        assert!(points.windows(2).all(|w| w[0].0 < w[1].0));
        assert!(points.windows(2).all(|w| w[1].1 == (w[1].0 - w[0].0 > 25_000)));
    }

    #[test]
    fn imported_points_are_mapped_and_cleaned() {
        let normal = past(NOW, (0..5).map(|i| point(NOW - 40 + i * 10, i as u16)).collect());
        let expected: Vec<_> = (0..5u16).map(|i| (ANCHOR - 40_000 + u64::from(i) * 10_000, i == 0, cpu(i))).collect();
        assert_eq!(imported(&normal, ANCHOR), expected);

        let messy = past(
            NOW,
            vec![
                point(NOW - 86_401, 1),
                point(NOW - 86_400, 2),
                point(NOW + 1, 3),
                point(NOW - 86_390, 4),
                point(NOW - 86_390, 5),
                point(NOW - 86_395, 6),
                point(NOW - 86_364, 7),
                point(NOW - 86_340, 8),
                point(u64::MAX, 9),
                point(0, 10),
            ],
        );
        let got = imported(&messy, ANCHOR);
        assert_eq!(
            got,
            [
                (ANCHOR - 86_400_000, false, cpu(2)),
                (ANCHOR - 86_390_000, false, cpu(4)),
                (ANCHOR - 86_364_000, true, cpu(7)),
                (ANCHOR - 86_340_000, false, cpu(8)),
            ]
        );
        clean(&got);

        let edges = [
            (
                past(u64::MAX, vec![point(u64::MAX, 1), point(0, 2), point(u64::MAX - 86_400, 3)]),
                5_000,
                vec![(5_000, true, cpu(1))],
            ),
            (
                past(0, vec![point(0, 1), point(1, 2), point(u64::MAX, 3)]),
                ANCHOR,
                vec![(ANCHOR, true, cpu(1))],
            ),
            (past(NOW, vec![point(NOW - 10, 1), point(NOW, 2)]), 3_000, vec![(3_000, true, cpu(2))]),
            (past(NOW, vec![point(NOW - 3 * 86_400, 1), point(NOW, 2)]), ANCHOR, vec![(ANCHOR, true, cpu(2))]),
            (past(NOW, vec![point(NOW, 1)]), 0, vec![(0, true, cpu(1))]),
            (past(NOW, Vec::new()), ANCHOR, Vec::new()),
        ];
        for (past, anchor, expected) in edges {
            let got = imported(&past, anchor);
            assert_eq!(got, expected);
            clean(&got);
        }

        let ring = |ages: Vec<u64>| past(NOW, ages.into_iter().rev().map(|age| point(NOW - age * 10, 1)).collect());
        let missing = |gone: std::ops::Range<u64>| ring((0..8640).filter(|age| !gone.contains(age)).collect());
        for (past, starts) in [
            (missing(0..0), false),
            (missing(4000..4001), false),
            (missing(8639..8640), false),
            (missing(8638..8640), true),
            (ring((0..8000).collect()), true),
        ] {
            let got = imported(&past, ANCHOR);
            assert_eq!(got[0].1, starts, "{}", got.len());
            clean(&got);
        }

        let many = past(NOW, (0..20_000).map(|i| point(NOW - 79_996 + i * 4, (i % 1000) as u16)).collect());
        let got = imported(&many, ANCHOR);
        assert_eq!(got.len(), 8640);
        assert_eq!(got.last().map(|p| p.0), Some(ANCHOR));
        assert_eq!(got[0], (ANCHOR - 8639 * 4000, false, cpu(((20_000 - 8640) % 1000) as u16)));
        clean(&got);
    }
}
