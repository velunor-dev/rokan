//! SSH and local terminals, tabs and split panes. Allocate IDs from one counter per model.
//! The view owns each `terminal_handle` reference and must call `rokan_term_release`.
//!
//! Build independently sequenced snapshots under the session lock. `TerminalLink::shell`
//! must be a local read here. Apply effects after unlocking and update Monitor, Hosts and
//! Files before notifying listeners. The newest connected session with a line supplies
//! the monitor transport. Keep its connection's token until the last such session leaves.
//! A record can be pointed at another server while its older terminals stay where they are, so
//! name the server, offer its agent and show its latency by what the session holds, not by the record.
//! shortcut: a pane takes the server's address for its name only when the host or port differ, and the monitor's readings
//! only from its own transport line. A change of the jump route alone is not named, and a pane sees neither agent nor latency
//! when the monitor reads the same server over another line; compare routes once that matters.
//! Suppress replayed directory updates to Files until replay ends. Shutdown clears live
//! tables without replacing the saved restore list. Publish final counts with a fresh
//! sequence so a late update cannot restore old counts.
//!
//! Check admission under the model lock even for local terminals. Locking stops shared
//! input but leaves existing sessions running. Keep the event consumer and sampler weak
//! so a borrowed runtime cannot retain the app through them.

mod broadcast;
mod busy;
mod connect;
mod layout;
mod pane;
mod poster;
mod session;
#[cfg(test)]
pub(crate) mod tests;
mod view;

use crate::activity::Event;
use crate::app::{AppError, Core, ModelId, app_error};
use crate::backend::{Keep, TerminalLink};
use crate::files::{Files, Remote};
use crate::forwards::Forwards;
use crate::hosts::{HostStatus, Hosts, address_of};
use crate::i18n::{self, Arg, Text};
use crate::monitor::{Monitor, MonitorAgent, Watched};
use crate::rechecks::Rechecks;
use crate::tray::{TrayDot, TraySession};
pub(crate) use busy::{Busy, Working};
use connect::{Origin, named};
use jiff::Timestamp;
use poster::{Msg, Poster};
use rokan_core::connections::STARTUP_LIMIT;
use rokan_core::ssh::Line;
use rokan_term::ffi;
use rokan_term::session::Terminal;
use session::{Command, Notice, Session, Status, Target};
use std::collections::{HashMap, HashSet};
use std::ops::RangeInclusive;
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Duration;
use tokio::sync::watch;
use tokio::time::{Instant, sleep};
use uuid::Uuid;

#[cfg(test)]
pub(crate) use view::session_status_text;
#[cfg(test)]
use view::status_text;
pub use view::{
    Axis, ConfirmText, ConnectionBanner, ContainerShell, HostKeyAction, HostKeyIssue, HostKeyKind, KeepBannerContent, KeepNotice, KnownKeyView, LinkPolicy,
    NoticeView, Pane, SessionDot, SessionStatus, SessionTarget, SessionView, SessionsSnapshot, SyncChoice, TabView, bell_age, connection_banner, keep_banner,
    link_policy,
};
use view::{folder, homes, keep_notice, lead, local_title, shown, sync_choices};

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct SyncTarget {
    pub generation: u64,
    pub epoch: u64,
}

impl SyncTarget {
    fn matches(&self, s: &Session) -> bool {
        self.generation == s.generation && self.epoch == s.epoch && matches!(s.status, Status::Connected)
    }
}

#[derive(Clone)]
pub(crate) struct SessionEndpoint {
    pub(crate) user: String,
    pub(crate) host: String,
    pub(crate) port: u16,
    pub(crate) encoding: String,
}

impl SessionEndpoint {
    fn address(&self) -> String {
        let Self { host, port, .. } = self;
        if host.contains(':') {
            format!("[{host}]:{port}")
        } else {
            format!("{host}:{port}")
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct LoginFailure {
    pub connection: String,
    pub address: String,
    pub banner: Option<String>,
    pub attempted: Vec<String>,
    pub remaining: Vec<String>,
    pub raw: String,
}

pub(crate) const SAMPLE: Duration = Duration::from_secs(1);
const QUIET: Duration = Duration::from_secs(3);
pub(crate) const NOTICE_GAP: Duration = Duration::from_secs(5);
const RATIO: RangeInclusive<f32> = 0.1..=0.9;

#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct Sessions {
    inner: Arc<Inner>,
}

struct Inner {
    core: Arc<Core>,
    hosts: Arc<Hosts>,
    forwards: Arc<Forwards>,
    files: Arc<Files>,
    monitor: Arc<Monitor>,
    rechecks: Arc<Rechecks>,
    state: Mutex<State>,
    poster: Poster,
    samples: watch::Sender<u64>,
    busy: Arc<Busy>,
    #[cfg(test)]
    pause: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
}

#[derive(Default)]
struct State {
    serial: u128,
    issues: u64,
    notices: u64,
    clipboard: u64,
    watched: bool,
    sessions: Vec<Session>,
    tabs: Vec<Tab>,
    active: Option<Uuid>,
    sampling: bool,
    counts: HashMap<Uuid, HostStatus>,
    counts_seq: u64,
    remote: HashMap<Uuid, Remote>,
    remote_seq: u64,
    monitored: HashMap<Uuid, Watched>,
    monitored_seq: u64,
    local_session: bool,
    tokens: u64,
    sync_input: bool,
    ending: HashSet<Uuid>,
    end_request: Option<EndRequest>,
    failed_end: Option<(Uuid, u64, String)>,
    last: Vec<Uuid>,
    last_seq: u64,
}

struct EndRequest {
    id: Uuid,
    generation: u64,
    confirmed: bool,
}

struct Tab {
    id: Uuid,
    layout: Pane,
    focused: Uuid,
}

struct Effects<'a> {
    inner: &'a Inner,
    activity: bool,
    notify: bool,
    close: Vec<(Arc<dyn TerminalLink>, Working)>,
    reconnect: Vec<Arc<dyn TerminalLink>>,
    clipboard: Option<(Uuid, u64, String)>,
    touch: Option<Uuid>,
    bound: Option<(Uuid, Line)>,
    counts: Option<(u64, HashMap<Uuid, HostStatus>)>,
    remote: Option<(u64, HashMap<Uuid, Remote>)>,
    monitored: Option<(u64, HashMap<Uuid, Watched>, bool)>,
    last: Option<(u64, Vec<Uuid>)>,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Sessions {
    pub fn state(&self) -> SessionsSnapshot {
        let lang = i18n::current();
        let state = self.inner.lock();
        let names: HashMap<Uuid, String> = state
            .sessions
            .iter()
            .filter_map(|s| match s.target {
                Target::Ssh(c) => Some(c),
                Target::Local => None,
            })
            .chain(state.sessions.iter().filter_map(|s| s.host_key.as_ref().map(|issue| issue.hop)))
            .map(|c| (c, self.inner.hosts.name(c)))
            .collect();
        let local = Text::new("session-local").render(&lang);
        let home = [std::env::home_dir().unwrap_or_default().to_string_lossy().into_owned()];
        let endpoints: HashMap<Uuid, SessionEndpoint> = state
            .sessions
            .iter()
            .filter_map(|s| {
                let shell = s.link.as_ref()?.shell()?;
                let endpoint = SessionEndpoint {
                    user: shell.user,
                    host: shell.endpoint.host,
                    port: shell.endpoint.port,
                    encoding: shell.encoding,
                };
                Some((s.id, endpoint))
            })
            .collect();
        let name = |s: &Session| match (s.target, endpoints.get(&s.id)) {
            (Target::Ssh(c), Some(at)) => self.inner.hosts.name_at(c, &at.host, at.port),
            (Target::Ssh(c), None) => names[&c].clone(),
            (Target::Local, _) => local.clone(),
        };
        let title = |s: &Session| s.title.clone().unwrap_or_else(|| name(s));
        let labels: Vec<(String, String)> = state.sessions.iter().map(|s| (title(s), name(s))).collect();
        let leaves: Vec<Vec<String>> = state.tabs.iter().map(|tab| tab.layout.leaves()).collect();
        let position = |id: &str| {
            let (tab, pane) = leaves
                .iter()
                .enumerate()
                .find_map(|(tab, panes)| Some((tab, panes.iter().position(|pane| pane == id)?)))?;
            let place = |n: usize| Arg::Str((n + 1).to_string());
            Some(
                Text::new("ui-all-sessions-position")
                    .arg("tab", place(tab))
                    .arg("pane", place(pane))
                    .render(&lang),
            )
        };
        let panes = |s: &Session| {
            let tab = leaves.iter().find(|panes| panes.contains(&s.id.to_string()))?;
            let here = state
                .sessions
                .iter()
                .filter(|other| other.target == s.target && tab.contains(&other.id.to_string()));
            u32::try_from(here.count()).ok().filter(|n| *n > 1 && s.target != Target::Local)
        };
        let sessions: Vec<SessionView> = state
            .sessions
            .iter()
            .zip(&labels)
            .map(|(s, label)| {
                let id = s.id.to_string();
                let (title, name) = label.clone();
                let endpoint = match s.target {
                    Target::Ssh(c) => endpoints.get(&s.id).cloned().or_else(|| self.inner.hosts.endpoint(c)),
                    Target::Local => None,
                };
                let user = endpoint.as_ref().map_or("", |at| &at.user);
                let status = s.status.view(&lang);
                let notice = s.notice_view(&lang, |id| names[&id].clone());
                let (dot, status_text) = shown(&status, s.delay.is_some(), notice.as_ref().map(|n| n.body.as_str()), s.result(), &lang);
                SessionView {
                    address: if user.is_empty() { name.clone() } else { format!("{user}@{name}") },
                    cwd: s.cwd.as_ref().map(|path| match s.target {
                        Target::Ssh(_) => folder(path, &homes(user), false),
                        Target::Local => folder(path, &home, cfg!(windows)),
                    }),
                    panes: panes(s),
                    position: (labels.iter().filter(|other| *other == label).count() > 1).then(|| position(&id)).flatten(),
                    container: s.container.clone(),
                    end_failure: state
                        .failed_end
                        .as_ref()
                        .filter(|(id, generation, _)| *id == s.id && *generation == s.generation)
                        .map(|(_, _, message)| message.clone()),
                    generation: s.generation,
                    epoch: s.epoch,
                    target: match s.target {
                        Target::Ssh(c) => SessionTarget::Ssh {
                            connection: c.to_string(),
                            name: name.clone(),
                        },
                        Target::Local => SessionTarget::Local,
                    },
                    host_key: s.host_key.as_ref().map(|issue| issue.view(&names[&issue.hop], &lang)),
                    can_reconnect: !s.container_shell && s.status.reconnectable(),
                    interrupted: s.interrupted,
                    disconnected_at: s.disconnected_at,
                    receiving: s.receiving,
                    keeping: s.keeping.is_some(),
                    keep_notice: s.keep_notice.map(|reason| keep_notice(reason, &lang)),
                    agent_forwarding_refused: s.agent_refused,
                    id,
                    title,
                    name,
                    endpoint: endpoint.as_ref().map(SessionEndpoint::address),
                    encoding: endpoint.map(|at| at.encoding),
                    status,
                    status_text,
                    dot,
                    notice,
                }
            })
            .collect();
        let view = |id: &str| sessions.iter().find(|s| s.id == id);
        SessionsSnapshot {
            tabs: state
                .tabs
                .iter()
                .zip(&leaves)
                .map(|(tab, leaves)| {
                    let focused = tab.focused.to_string();
                    let title = state
                        .session(tab.focused)
                        .map(|s| match s.target {
                            Target::Ssh(_) => s.tab_title.clone().unwrap_or_else(|| name(s)),
                            Target::Local => s.title.as_ref().map_or_else(
                                || name(s),
                                |title| {
                                    let user = crate::backend::real::local_user().unwrap_or_default();
                                    format!("{local} · {}", local_title(title, &user, &rokan_core::cloud::device_name(), &home))
                                },
                            ),
                        })
                        .unwrap_or_default();
                    let panes = || leaves.iter().filter_map(|id| view(id));
                    let lead = lead(panes(), &focused);
                    let status_text = lead.and_then(|s| s.status_text.clone());
                    let focus = view(&focused);
                    let inner = focus.map(|s| s.title.clone()).filter(|inner| *inner != title);
                    let own = focus.is_none_or(|s| s.target != SessionTarget::Local || inner.is_none());
                    let help = [own.then(|| title.clone()), inner, status_text.clone()];
                    TabView {
                        id: tab.id.to_string(),
                        dot: lead.filter(|s| s.target != SessionTarget::Local || status_text.is_some()).map(|s| s.dot),
                        help: help.into_iter().flatten().collect::<Vec<_>>().join("\n"),
                        receiving: panes().any(|s| s.receiving),
                        title,
                        status_text,
                        leaves: leaves.clone(),
                        layout: tab.layout.clone(),
                        focused,
                    }
                })
                .collect(),
            focused: state.focused().map(|id| id.to_string()),
            ending: state.end_request.as_ref().map(|request| request.id.to_string()),
            active: state.active.map(|tab| tab.to_string()),
            sync_input: state.sync_input,
            connected_hosts: state.counts.values().filter(|status| matches!(status, HostStatus::Connected { .. })).count() as u32,
            sync_choices: sync_choices(&sessions, state.sync_input, position),
            sessions,
        }
    }

    pub fn connect(&self, connection: String) -> String {
        self.connect_with(connection, None, None)
    }

    pub fn connect_with(&self, connection: String, startup_once: Option<String>, title: Option<String>) -> String {
        self.open_ssh(Uuid::parse_str(&connection).unwrap_or(Uuid::nil()), startup_once, title, None)
    }

    pub fn open_local(&self) -> String {
        self.inner.open_tab(Origin::New(Target::Local, None), None, None).unwrap_or_default()
    }

    pub fn duplicate(&self, session: String) -> Result<String, AppError> {
        self.inner.open_tab(Origin::Copy(&session), None, None)
    }

    pub fn split(&self, session: String, axis: Axis, before: bool) -> Result<String, AppError> {
        let mut fx = self.inner.effects();
        let id = {
            let mut state = self.inner.lock();
            self.inner.core.admit_unlocked()?;
            let s = state.find(&session).ok_or_else(not_found)?;
            let (from, target) = (s.id, s.target);
            let tab = state.tab_of(from).ok_or_else(not_found)?;
            let keep = named(target)?.map(|name| Keep { name, attach: false });
            let id = self.inner.create(&mut state, target, keep, None, None, None);
            let tab = &mut state.tabs[tab];
            tab.layout.split(&from.to_string(), &id.to_string(), axis, before);
            tab.focused = id;
            state.active = Some(tab.id);
            state.recount(&mut fx);
            id
        };
        fx.notify = true;
        self.inner.apply(fx);
        Ok(id.to_string())
    }

    pub fn move_pane(&self, session: String, axis: Axis, before: bool) -> Result<(), AppError> {
        self.inner.rearrange(&session, |state, t, id| {
            let tab = &mut state.tabs[t];
            if let Some(layout) = tab.layout.moved(&id.to_string(), axis, before) {
                tab.layout = layout;
            }
            tab.id
        })
    }

    pub fn move_to_new_tab(&self, session: String) -> Result<(), AppError> {
        self.inner.rearrange(&session, |state, t, id| {
            let Some(rest) = state.tabs[t].layout.without(&id.to_string()) else {
                return state.tabs[t].id;
            };
            let tab = &mut state.tabs[t];
            if tab.focused == id {
                tab.focused = Uuid::parse_str(rest.first_leaf()).unwrap_or(id);
            }
            tab.layout = rest;
            let tab = Tab {
                id: state.next_id(),
                layout: Pane::Leaf { session: id.to_string() },
                focused: id,
            };
            let new = tab.id;
            state.tabs.insert(t + 1, tab);
            new
        })
    }

    pub fn neighbour(&self, session: String, forward: bool) -> String {
        let state = self.inner.lock();
        let Some(tab) = state.tabs.iter().find(|tab| tab.layout.contains(&session)) else {
            return session;
        };
        let leaves = tab.layout.leaves();
        let Some(index) = leaves.iter().position(|id| id == &session) else {
            return session;
        };
        let offset = if forward { 1 } else { leaves.len() - 1 };
        leaves[(index + offset) % leaves.len()].clone()
    }

    pub fn focus(&self, session: String) {
        self.focus_pane(&session, false);
    }

    pub fn expand_pane(&self, session: String) -> bool {
        self.focus_pane(&session, true)
    }

    pub fn set_ratio(&self, tab: String, path: Vec<u32>, ratio: f32) -> Result<(), AppError> {
        if !ratio.is_finite() {
            return Err(app_error(&Text::new("session-ratio-invalid")));
        }
        {
            let mut state = self.inner.lock();
            let tab = state
                .tabs
                .iter_mut()
                .find(|t| t.id.to_string() == tab)
                .ok_or_else(|| app_error(&Text::new("session-tab-not-found")))?;
            let Some(Pane::Split { ratio: current, .. }) = tab.layout.at(&path) else {
                return Err(app_error(&Text::new("session-pane-not-found")));
            };
            *current = ratio.clamp(*RATIO.start(), *RATIO.end());
        }
        self.inner.core.notify(ModelId::Sessions);
        Ok(())
    }

    pub fn close_session(&self, session: String) {
        let Ok(id) = Uuid::parse_str(&session) else { return };
        let mut fx = self.inner.effects();
        self.inner.lock().close(id, &mut fx);
        #[cfg(test)]
        self.inner.paused();
        self.inner.apply(fx);
    }

    pub fn cancel_connection(&self, session: String) {
        let mut fx = self.inner.effects();
        {
            let mut state = self.inner.lock();
            let Some(s) = state.find(&session) else { return };
            if matches!(s.status, Status::Connecting) {
                let id = s.id;
                state.close(id, &mut fx);
            }
        }
        self.inner.apply(fx);
    }

    pub fn stop_reconnecting(&self, session: String) {
        let mut fx = self.inner.effects();
        {
            let mut state = self.inner.lock();
            let Some(i) = state.position(&session) else { return };
            let s = &mut state.sessions[i];
            if !matches!(s.status, Status::Reconnecting { .. }) {
                return;
            }
            if let Some(link) = &s.link {
                link.stop_reconnecting();
            }
            s.stopped = true;
            s.transition(Status::Disconnected(Text::new("session-disconnect-local")), &mut fx);
            state.recount(&mut fx);
            fx.notify = true;
        }
        self.inner.apply(fx);
    }

    pub fn close_tab(&self, tab: String) {
        let mut fx = self.inner.effects();
        {
            let mut state = self.inner.lock();
            let Some(ids) = state.tabs.iter().find(|t| t.id.to_string() == tab).map(|t| t.layout.sessions()) else {
                return;
            };
            for id in ids {
                state.close(id, &mut fx);
            }
        }
        self.inner.apply(fx);
    }

    pub fn select_tab(&self, tab: String) {
        let selected = {
            let mut state = self.inner.lock();
            let found = state.tabs.iter().find(|t| t.id.to_string() == tab).map(|t| t.id);
            if let Some(id) = found {
                state.activate(id);
            }
            found.is_some()
        };
        if selected {
            self.inner.core.notify(ModelId::Sessions);
        }
    }

    pub fn next_tab(&self) {
        self.inner.cycle(1);
    }

    pub fn previous_tab(&self) {
        self.inner.cycle(-1);
    }

    pub async fn login_password_missing(&self, session: String, generation: u64) -> bool {
        if self.inner.core.unlocked().is_none() {
            return false;
        }
        let Some(login) = self.login_failure(session, generation) else { return false };
        let Ok(id) = Uuid::parse_str(&login.connection) else { return false };
        let backend = self.inner.core.backend.clone();
        self.inner
            .core
            .exec(async move { Ok(matches!(backend.has_password(id).await, Ok(false))) })
            .await
            .unwrap_or(false)
    }

    pub fn reconnect(&self, session: String) -> Result<(), AppError> {
        let mut fx = self.inner.effects();
        {
            let mut guard = self.inner.lock();
            let state = &mut *guard;
            self.inner.core.admit_unlocked()?;
            let i = state.position(&session).ok_or_else(not_found)?;
            let s = &mut state.sessions[i];
            if s.container_shell || !s.status.reconnectable() {
                return Err(app_error(&Text::new("session-not-reconnectable")));
            }
            let live = matches!(
                s.status,
                Status::Disconnected(_) | Status::Reconnecting { .. } | Status::Failed { live: true, .. }
            );
            s.stopped = false;
            match s.link.clone().filter(|_| live) {
                Some(link) => {
                    fx.reconnect.push(link);
                    s.host_key = None;
                    fx.notify = true;
                }
                None => self.inner.reopen(state, i, &mut fx),
            }
            state.recount(&mut fx);
        }
        self.inner.apply(fx);
        Ok(())
    }

    pub async fn resolve_host_key(&self, session: String, issue: u64) -> Result<(), AppError> {
        let inner = self.inner.clone();
        self.inner.core.exec(async move { inner.resolve(session, issue).await }).await
    }

    pub fn terminal_handle(&self, session: String) -> Option<u64> {
        self.terminal(&session).map(handle)
    }

    pub fn login_failure(&self, session: String, generation: u64) -> Option<LoginFailure> {
        let state = self.inner.lock();
        let s = state.find(&session).filter(|s| s.generation == generation)?;
        match &s.status {
            Status::Failed { login, .. } => login.clone(),
            _ => None,
        }
    }

    pub fn set_sync_targets(&self, targets: HashMap<String, SyncTarget>) -> bool {
        let mut state = self.inner.lock();
        if !targets.is_empty()
            && (self.inner.core.unlocked().is_none() || targets.iter().any(|(id, target)| !state.find(id).is_some_and(|s| target.matches(s))))
        {
            return false;
        }
        state.sync_input = !targets.is_empty();
        for s in &mut state.sessions {
            s.receiving = targets.contains_key(&s.id.to_string());
        }
        drop(state);
        self.inner.core.notify(ModelId::Sessions);
        true
    }

    pub fn set_receiving(&self, session: String, target: SyncTarget, on: bool) {
        let changed = {
            let mut state = self.inner.lock();
            let Some(i) = state.position(&session).filter(|_| state.sync_input) else {
                return;
            };
            let s = &mut state.sessions[i];
            if !target.matches(s) || self.inner.core.unlocked().is_none() {
                return;
            }
            std::mem::replace(&mut s.receiving, on) != on
        };
        if changed {
            self.inner.core.notify(ModelId::Sessions);
        }
    }

    pub fn sync_handles(&self, session: String) -> Vec<u64> {
        self.sync_terminals(session).into_iter().map(handle).collect()
    }

    pub fn accept_clipboard(&self, session: String, generation: u64) -> bool {
        let live = self.inner.lock().find(&session).is_some_and(|s| s.generation == generation);
        live && self.inner.core.unlocked().is_some() && self.inner.core.settings.osc52_write()
    }

    pub fn set_watched(&self, on: bool) {
        let cleared = {
            let mut state = self.inner.lock();
            if state.watched == on {
                return;
            }
            state.watched = on;
            state.acknowledge()
        };
        if cleared {
            self.inner.core.notify(ModelId::Sessions);
        }
    }

    pub fn system_woke(&self) {
        let mut fx = self.inner.effects();
        for s in &self.inner.lock().sessions {
            if s.stopped {
                continue;
            }
            if let (Target::Ssh(_), Status::Disconnected(_) | Status::Reconnecting { .. }, Some(link)) = (s.target, &s.status, &s.link) {
                fx.reconnect.push(link.clone());
            }
        }
        self.inner.apply(fx);
    }

    pub fn dismiss_keep_notice(&self, session: String) {
        self.dismiss_notice(&session, |s| s.keep_notice.take().is_some());
    }

    pub fn keep_agent(&self, session: String) -> Option<MonitorAgent> {
        let (connection, line) = self.agent_line(&session)?;
        self.inner.monitor.agent_on(connection, line)
    }

    pub async fn install_agent(&self, session: String) -> Result<(), AppError> {
        let (connection, line) = self.agent_line(&session).ok_or_else(not_found)?;
        self.inner.monitor.install_agent_on(connection, line)
    }

    pub fn monitored(&self, session: String) -> bool {
        let read = {
            let state = self.inner.lock();
            state.find(&session).and_then(|s| Some((s.target, s.line?)))
        };
        matches!(read, Some((Target::Ssh(connection), line)) if self.inner.monitor.reads(connection, line))
    }

    pub fn dismiss_agent_refusal(&self, session: String) {
        self.dismiss_notice(&session, |s| std::mem::take(&mut s.agent_refused));
    }

    pub fn begin_end(&self, session: String, generation: u64) -> Option<ConfirmText> {
        let wording = self.end_confirmation(&session)?;
        {
            let mut state = self.inner.lock();
            let s = state.find(&session)?;
            if state.end_request.is_some() || s.generation != generation || !matches!(s.status, Status::Connected) || s.keeping.is_none() {
                return None;
            }
            state.end_request = Some(EndRequest {
                id: s.id,
                generation,
                confirmed: false,
            });
        }
        self.inner.core.notify(ModelId::Sessions);
        Some(wording)
    }

    pub async fn finish_end(&self, session: String, generation: u64, confirmed: bool) {
        let inner = self.inner.clone();
        let _ = self
            .inner
            .core
            .spawn(async move { inner.finish_end(session, generation, confirmed).await })
            .await;
    }

    pub async fn restore_last(&self) -> u32 {
        let Some(generation) = self.inner.core.unlocked() else { return 0 };
        self.restore_at(generation).await
    }
}

impl Sessions {
    fn end_confirmation(&self, session: &str) -> Option<ConfirmText> {
        let shell = match self.inner.lock().find(session)? {
            Session {
                status: Status::Connected,
                keeping: Some(_),
                link: Some(link),
                ..
            } => link.shell()?,
            _ => return None,
        };
        let lang = i18n::current();
        Some(ConfirmText {
            title: Text::new("session-end-title").render(&lang),
            message: Text::new("session-end-message")
                .arg("host", Arg::Str(address_of(&shell.user, &shell.endpoint.host, shell.endpoint.port)))
                .render(&lang),
            action: Text::new("session-end-action").render(&lang),
        })
    }

    fn agent_line(&self, session: &str) -> Option<(Uuid, Line)> {
        let state = self.inner.lock();
        let s = state.find(session)?;
        let Target::Ssh(connection) = s.target else { return None };
        keep_notice(s.keep_notice?, i18n::current_tag()).agent.then_some((connection, s.line?))
    }

    pub(crate) fn open_ssh(&self, connection: Uuid, startup_once: Option<String>, title: Option<String>, container: Option<ContainerShell>) -> String {
        let startup_once = startup_once.filter(|line| !line.is_empty());
        if startup_once
            .as_ref()
            .is_some_and(|line| line.chars().count() > STARTUP_LIMIT || line.contains(char::is_control))
        {
            return String::new();
        }
        let title = title
            .map(|text| crate::prompts::plain(&text, crate::prompts::TEXT_LIMIT))
            .filter(|title| !title.is_empty());
        self.inner
            .open_tab(Origin::New(Target::Ssh(connection), container), startup_once, title)
            .unwrap_or_default()
    }

    pub(crate) fn notices(&self) -> Vec<(String, NoticeView)> {
        let lang = i18n::current_tag();
        self.inner
            .lock()
            .sessions
            .iter()
            .filter_map(|s| {
                let notice = s.notice_view(lang, |id| self.inner.hosts.name(id))?;
                Some((s.id.to_string(), notice))
            })
            .collect()
    }

    fn focus_pane(&self, session: &str, expand: bool) -> bool {
        {
            let mut state = self.inner.lock();
            let Some(id) = state.find(session).map(|s| s.id) else { return false };
            let Some(tab) = state.tab_of(id) else { return false };
            if expand && matches!(state.tabs[tab].layout, Pane::Leaf { .. }) {
                return false;
            }
            state.tabs[tab].focused = id;
            state.active = Some(state.tabs[tab].id);
            state.acknowledge();
        }
        self.inner.core.notify(ModelId::Sessions);
        true
    }

    pub(crate) fn focused_ssh(&self) -> Option<Uuid> {
        let state = self.inner.lock();
        let id = state.focused()?;
        matches!(state.session(id)?.target, Target::Ssh(_)).then_some(id)
    }

    pub(crate) fn focused_connection(&self) -> Option<String> {
        let state = self.inner.lock();
        match state.session(state.focused()?)?.target {
            Target::Ssh(id) => Some(id.to_string()),
            _ => None,
        }
    }

    pub(crate) fn tab_for(&self, session: &str) -> Option<String> {
        let state = self.inner.lock();
        let index = state.tab_of(state.find(session)?.id)?;
        Some(state.tabs[index].id.to_string())
    }

    pub(crate) fn connected_host(&self, id: &str) -> Option<String> {
        let target = Target::Ssh(Uuid::parse_str(id).ok()?);
        self.inner
            .lock()
            .sessions
            .iter()
            .find(|s| s.target == target && matches!(s.status, Status::Connected))
            .map(|s| s.id.to_string())
    }

    pub(crate) fn host_session(&self, id: &str) -> Option<String> {
        self.connected_host(id).or_else(|| {
            let target = Target::Ssh(Uuid::parse_str(id).ok()?);
            let state = self.inner.lock();
            let sessions = state
                .sessions
                .iter()
                .filter(|s| s.target == target && !matches!(s.status, Status::Exited { .. }));
            let session = sessions.max_by_key(|s| matches!(s.status, Status::Connecting | Status::Reconnecting { .. }))?;
            Some(session.id.to_string())
        })
    }

    pub(crate) fn disconnect_host(&self, id: &str) {
        let Ok(id) = Uuid::parse_str(id) else { return };
        let sessions: Vec<_> = self
            .inner
            .lock()
            .sessions
            .iter()
            .filter(|s| s.target == Target::Ssh(id))
            .map(|s| s.id.to_string())
            .collect();
        for session in sessions {
            self.close_session(session);
        }
    }

    pub(crate) async fn restore_at(&self, generation: u64) -> u32 {
        let inner = self.inner.clone();
        self.inner.core.exec(async move { Ok(inner.restore(generation).await) }).await.unwrap_or(0)
    }

    fn dismiss_notice(&self, session: &str, clear: impl FnOnce(&mut Session) -> bool) {
        let dismissed = {
            let mut state = self.inner.lock();
            let Some(i) = state.position(session) else { return };
            clear(&mut state.sessions[i])
        };
        if dismissed {
            self.inner.core.notify(ModelId::Sessions);
        }
    }

    pub(crate) fn tray_attention(&self) -> bool {
        self.inner
            .lock()
            .sessions
            .iter()
            .any(|s| s.tray_status().is_some_and(|(_, attention)| attention))
    }

    pub(crate) fn tray_sessions(&self, lang: &str) -> Vec<TraySession> {
        let rows: Vec<_> = self
            .inner
            .lock()
            .sessions
            .iter()
            .filter_map(|s| {
                let (status, attention) = s.tray_status()?;
                Some((s.id, s.target, s.title.clone(), status, attention))
            })
            .collect();
        rows.into_iter()
            .map(|(id, target, title, status, attention)| TraySession {
                title,
                id: id.to_string(),
                name: match target {
                    Target::Ssh(connection) => self.inner.hosts.name(connection),
                    Target::Local => Text::new("session-local").render(lang),
                },
                status,
                attention,
                local: target == Target::Local,
            })
            .collect()
    }

    pub fn local_shell(&self, id: &str) -> Option<crate::settings::LocalShell> {
        self.inner.lock().find(id).filter(|s| s.target == Target::Local).map(|s| s.local_shell)
    }

    pub fn terminal(&self, id: &str) -> Option<Arc<Terminal>> {
        self.inner.lock().find(id).map(|s| s.terminal.clone())
    }

    pub(crate) fn repaint(&self) {
        let state = self.inner.lock();
        let palette = self.inner.core.settings.palette();
        for s in &state.sessions {
            s.terminal.set_palette(palette);
        }
    }

    pub(crate) fn close_all(&self) {
        let mut fx = self.inner.effects();
        {
            let mut state = self.inner.lock();
            let ids: Vec<Uuid> = state.sessions.iter().map(|s| s.id).collect();
            for id in ids {
                state.close(id, &mut fx);
            }
            state.remote_seq += 1;
            fx.remote = Some((state.remote_seq, HashMap::new()));
            fx.last = None;
        }
        self.inner.apply(fx);
    }

    pub(crate) fn publish_counts(&self) {
        self.inner.publish_counts();
    }

    #[cfg(test)]
    pub(crate) fn samples(&self) -> watch::Receiver<u64> {
        self.inner.samples.subscribe()
    }
}

impl Inner {
    async fn finish_end(self: &Arc<Self>, session: String, generation: u64, confirmed: bool) {
        let Ok(id) = Uuid::parse_str(&session) else { return };
        let cleared = {
            let mut state = self.lock();
            let Some(request) = &mut state.end_request else { return };
            if request.id != id || request.generation != generation || request.confirmed {
                return;
            }
            if confirmed {
                request.confirmed = true;
                state
                    .failed_end
                    .take()
                    .is_some_and(|(id, generation, _)| state.session(id).is_some_and(|s| s.generation == generation))
            } else {
                state.end_request = None;
                true
            }
        };
        if cleared {
            self.core.notify(ModelId::Sessions);
        }
        if !confirmed {
            return;
        }
        let result = self.end(session, generation).await;
        {
            let mut state = self.lock();
            state.end_request = None;
            if let Err(error) = result
                && state.session(id).is_some_and(|s| s.generation == generation)
            {
                state.failed_end = Some((id, generation, error.to_string()));
            }
        }
        self.core.notify(ModelId::Sessions);
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    #[cfg(test)]
    fn paused(&self) {
        if let Some(pause) = self.pause.lock().unwrap().clone() {
            pause();
        }
    }

    fn effects(&self) -> Effects<'_> {
        Effects {
            inner: self,
            activity: false,
            notify: false,
            close: Vec::new(),
            reconnect: Vec::new(),
            clipboard: None,
            touch: None,
            bound: None,
            counts: None,
            remote: None,
            monitored: None,
            last: None,
        }
    }

    fn publish_counts(&self) {
        let (seq, counts) = {
            let mut state = self.lock();
            let mut fx = self.effects();
            state.recount(&mut fx);
            state.counts_seq += 1;
            (state.counts_seq, state.counts.clone())
        };
        if self.forwards.update_sessions(seq, &counts) {
            self.core.notify_only(ModelId::Forwards);
        }
        self.hosts.set_sessions(seq, counts);
    }

    fn close_links(&self, links: Vec<(Arc<dyn TerminalLink>, Working)>) {
        for (link, working) in links {
            let tracked = self.core.in_flight.track();
            drop(self.core.runtime.spawn_blocking(move || {
                link.close();
                drop((working, tracked));
            }));
        }
    }

    fn apply(&self, fx: Effects) {
        let mut changed = Vec::new();
        if fx.activity {
            changed.push(ModelId::Activity);
        }
        self.close_links(fx.close);
        if let Some((seq, last)) = fx.last {
            self.core.settings.record_connections(seq, last);
        }
        for link in fx.reconnect {
            link.reconnect_now();
        }
        if fx
            .monitored
            .is_some_and(|(seq, monitored, local)| self.monitor.update_sessions(seq, monitored, local))
        {
            changed.push(ModelId::Monitor);
        }
        let hosts_changed = fx.counts.is_some_and(|(seq, counts)| {
            if self.forwards.update_sessions(seq, &counts) {
                changed.push(ModelId::Forwards);
            }
            self.hosts.update_sessions(seq, counts)
        });
        if fx.remote.is_some_and(|(seq, remote)| self.files.update_sessions(seq, remote)) {
            changed.push(ModelId::Files);
        }
        if fx.notify {
            changed.push(ModelId::Sessions);
        }
        if hosts_changed {
            changed.push(ModelId::Hosts);
        }
        self.core.notify_many(&changed);
        if let Some((session, generation, text)) = fx.clipboard {
            self.core.clipboard(session.to_string(), generation, text);
        }
        if let Some((connection, line)) = fx.bound {
            self.rechecks.bound(connection, line);
        }
        if let Some(connection) = fx.touch {
            let (backend, hosts) = (self.core.backend.clone(), self.hosts.clone());
            drop(self.core.spawn(async move {
                if backend.touch_connection(connection, Timestamp::now().as_second()).await.is_ok() {
                    hosts.refresh().await;
                }
            }));
        }
    }
}

fn now() -> i64 {
    (crate::monitor::now() / 1000) as i64
}

async fn sample(model: Weak<Inner>) {
    loop {
        sleep(SAMPLE).await;
        let Some(inner) = model.upgrade() else { return };
        let mut fx = inner.effects();
        {
            let mut guard = inner.lock();
            let state = &mut *guard;
            if state.sessions.is_empty() {
                state.sampling = false;
                return;
            }
            let now = Instant::now();
            let mut countdown = false;
            for s in &mut state.sessions {
                if let Status::Reconnecting { deadline, in_secs, .. } = &mut s.status {
                    let left = deadline.saturating_duration_since(now).as_secs_f64().ceil() as u64;
                    countdown |= std::mem::replace(in_secs, left) != left;
                }
                let fed = s.terminal.fed_bytes();
                if fed > s.fed {
                    s.fed = fed;
                    fx.notify |= s.output.is_none();
                    s.output = Some(now);
                } else if s.output.is_some_and(|at| now - at >= QUIET) {
                    s.output = None;
                    fx.notify = true;
                }
                if let Some(notice) = &mut s.notice
                    && now - notice.at >= NOTICE_GAP
                    && let Some((title, body)) = notice.waiting.take()
                {
                    *notice = Notice::new(&mut state.notices, title, Some(body));
                    s.record(Event::Bell, None, &mut fx);
                    fx.notify = true;
                }
            }
            if countdown {
                state.recount(&mut fx);
                fx.notify = true;
            }
        }
        inner.samples.send_modify(|n| *n += 1);
        inner.apply(fx);
    }
}

impl Session {
    fn tray_status(&self) -> Option<(TrayDot, bool)> {
        let status = match self.status {
            Status::Connecting => TrayDot::Connecting,
            Status::Connected => TrayDot::Connected,
            Status::Reconnecting { .. } => TrayDot::Reconnecting,
            Status::Failed { .. } => TrayDot::Failed,
            Status::Exited { .. } if self.target == Target::Local => return None,
            Status::Disconnected(_) | Status::Exited { .. } => TrayDot::Disconnected,
        };
        Some((status, self.notice.is_some() || status == TrayDot::Failed))
    }

    fn result(&self) -> SessionDot {
        match self.command.as_ref().filter(|_| !self.replaying) {
            Some(Command::Finished(Some(0))) => SessionDot::Succeeded,
            Some(Command::Finished(Some(_))) => SessionDot::Failed,
            Some(Command::Finished(None)) => SessionDot::Finished,
            Some(Command::Running) | None if self.output.is_some() => SessionDot::Output,
            Some(Command::Running) | None => SessionDot::Quiet,
        }
    }

    fn notice_view(&self, lang: &str, name: impl FnOnce(Uuid) -> String) -> Option<NoticeView> {
        let notice = self.notice.as_ref()?;
        Some(NoticeView {
            serial: notice.serial,
            source: match self.target {
                Target::Local => Text::new("session-notice-local").render(lang),
                Target::Ssh(id) => name(id),
            },
            title: notice.title.clone(),
            body: notice.body.clone().unwrap_or_else(|| Text::new("session-notice-bell").render(lang)),
            at: notice.raised,
        })
    }
}

impl State {
    fn next_id(&mut self) -> Uuid {
        self.serial += 1;
        Uuid::from_u128(self.serial)
    }

    fn position(&self, id: &str) -> Option<usize> {
        let id = Uuid::parse_str(id).ok()?;
        self.sessions.iter().position(|s| s.id == id)
    }

    fn find(&self, id: &str) -> Option<&Session> {
        self.position(id).map(|i| &self.sessions[i])
    }

    fn session(&self, id: Uuid) -> Option<&Session> {
        self.sessions.iter().find(|s| s.id == id)
    }

    fn recount(&mut self, fx: &mut Effects) {
        let mut counts = HashMap::new();
        for s in &self.sessions {
            let Target::Ssh(connection) = s.target else { continue };
            if s.delay.is_some() || matches!(s.status, Status::Exited { .. }) {
                continue;
            }
            let current = counts.entry(connection).or_insert(HostStatus::Idle);
            match (&mut *current, &s.status) {
                (HostStatus::Connected { sessions }, Status::Connected) => *sessions += 1,
                (HostStatus::Connected { .. }, _) => {}
                (_, Status::Connected | Status::Connecting | Status::Reconnecting { .. }) => *current = s.host_status(),
                (HostStatus::Connecting { .. } | HostStatus::Reconnecting { .. }, _) => {}
                _ => *current = s.host_status(),
            }
        }
        if counts != self.counts {
            self.counts_seq += 1;
            self.counts = counts.clone();
            fx.counts = Some((self.counts_seq, counts));
        }
        let remote: HashMap<Uuid, Remote> = self
            .sessions
            .iter()
            .filter_map(|s| match s.target {
                Target::Ssh(connection) => Some((
                    s.id,
                    Remote {
                        connection,
                        connected: matches!(s.status, Status::Connected),
                        epoch: s.epoch,
                        line: s.line,
                        cwd: s.cwd.clone().filter(|_| !s.replaying),
                        shell: s.link.as_ref().and_then(|link| link.shell()),
                    },
                )),
                Target::Local => None,
            })
            .collect();
        if remote != self.remote {
            self.remote_seq += 1;
            self.remote = remote.clone();
            fx.remote = Some((self.remote_seq, remote));
        }
        let mut latest = HashMap::new();
        for s in &self.sessions {
            if let (Target::Ssh(c), Status::Connected, Some(line)) = (s.target, &s.status, s.line)
                && latest.get(&c).is_none_or(|&(joined, _)| s.joined > joined)
            {
                latest.insert(c, (s.joined, line));
            }
        }
        let monitored: HashMap<Uuid, Watched> = latest
            .into_iter()
            .map(|(c, (_, line))| {
                let token = self.monitored.get(&c).map(|watched| watched.token).unwrap_or_else(|| {
                    self.tokens += 1;
                    self.tokens
                });
                (c, Watched { token, line })
            })
            .collect();
        let local = self.sessions.iter().any(|s| s.target == Target::Local);
        if monitored != self.monitored || local != self.local_session {
            self.local_session = local;
            self.monitored_seq += 1;
            self.monitored = monitored.clone();
            fx.monitored = Some((self.monitored_seq, monitored, local));
        }
        let mut last = Vec::new();
        for id in self.tabs.iter().flat_map(|tab| tab.layout.sessions()) {
            if let Some(Session {
                target: Target::Ssh(c),
                status,
                ..
            }) = self.session(id)
                && !matches!(status, Status::Exited { .. })
                && !last.contains(c)
            {
                last.push(*c);
            }
        }
        if last != self.last {
            self.last_seq += 1;
            self.last = last.clone();
            fx.last = Some((self.last_seq, last));
        }
    }
}

fn handle(terminal: Arc<Terminal>) -> u64 {
    ffi::into_raw(terminal) as usize as u64
}

fn not_found() -> AppError {
    app_error(&Text::new("session-not-found"))
}
