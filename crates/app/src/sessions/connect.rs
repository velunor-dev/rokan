//! Terminal opens, reopens and kept-session attachment. Register links under the model lock
//! only for the original session generation and close late arrivals. Recheck the unlock
//! generation before opening a local PTY. Claim the displayed host-key issue before resolving
//! it and retire it if the route changed.
//!
//! Only a current connecting placeholder can consume a kept listing. Exclude names held by
//! other sessions or being ended. Rejection and command limits count as an empty listing.
//! Drain queued input before attaching. Attachment is one-shot, and a startup command must
//! never reattach to an existing shell. Container shells bypass keeping and exit on reopen.
//! Reuse names across reopens only while unclaimed. Closing detaches. Explicit end claims
//! the name under the lock, calls the backend on the captured line outside it and closes
//! only the same generation on success. Shutdown does not wait for that call.
//!
//! A probe without an agent stops keeping only for the server it ran on. Compare the login and address of its line with
//! the record this attempt dials. For any other server the connection reports for itself.
//!
//! Consume the one-shot restore list while unlocked. Recheck the unlock generation and existing
//! sessions under the model lock before creating each tab.

use super::session::{Issue, Session, Status, Target};
use super::view::fingerprint;
use super::{Effects, Inner, Msg, Pane, State, Tab, not_found, sample};
use crate::app::{AppError, app_error, failed};
use crate::backend::{BackendError, Keep, SessionEvents, TerminalLink};
use crate::format::{DateStyle, display_date};
use crate::i18n::{Arg, Text, tf};
use rokan_core::connections::ConnectionError;
use rokan_core::ssh::{ChannelError, Kept, ManagerError, SessionEvent, TrustState};
use rokan_core::vault::open::{VaultError, random_uuid};
use rokan_term::session::{OutboundRx, TermEvent, TermSize, Terminal, TryRecv, outbound_channel};
use std::collections::HashSet;
use std::sync::Arc;
use uuid::Uuid;

const SIZE: TermSize = TermSize {
    cols: 80,
    rows: 24,
    cell_width: 8,
    cell_height: 16,
};
const OUTBOUND: usize = 1024;
const REATTACH: usize = 8;

struct Claim<'a>(&'a Inner, Uuid);

pub(super) enum Origin<'a> {
    New(Target, Option<super::ContainerShell>),
    Copy(&'a str),
    Restore(Uuid, u64),
}

impl Drop for Claim<'_> {
    fn drop(&mut self) {
        self.0.lock().ending.remove(&self.1);
    }
}

impl Inner {
    pub(super) fn open_tab(self: &Arc<Self>, origin: Origin, startup_once: Option<String>, title: Option<String>) -> Result<String, AppError> {
        let mut fx = self.effects();
        let id = {
            let mut state = self.lock();
            self.core.admit_unlocked()?;
            let mut container = None;
            let (target, at, name) = match origin {
                Origin::New(target, shell) => {
                    container = shell;
                    (
                        target,
                        state.tabs.len(),
                        if startup_once.is_some() && !rokan_core::collect::docker::is_container_shell(startup_once.as_deref()) {
                            named(target)?
                        } else {
                            None
                        },
                    )
                }
                Origin::Copy(session) => {
                    let s = state.find(session).ok_or_else(not_found)?;
                    (s.target, state.tab_of(s.id).map_or(state.tabs.len(), |i| i + 1), named(s.target)?)
                }
                Origin::Restore(connection, generation) => {
                    if self.core.unlocked() != Some(generation) {
                        return Err(crate::app::locked());
                    }
                    let target = Target::Ssh(connection);
                    if state.sessions.iter().any(|s| s.target == target && !matches!(s.status, Status::Exited { .. })) {
                        return Err(not_found());
                    }
                    (target, state.tabs.len(), None)
                }
            };
            let keep = name.map(|name| Keep { name, attach: false });
            let id = self.create(&mut state, target, keep, startup_once, title, container);
            let tab = Tab {
                id: state.next_id(),
                layout: Pane::Leaf { session: id.to_string() },
                focused: id,
            };
            state.active = Some(tab.id);
            state.tabs.insert(at, tab);
            state.recount(&mut fx);
            id
        };
        fx.notify = true;
        self.apply(fx);
        Ok(id.to_string())
    }

    pub(super) fn create(
        self: &Arc<Self>,
        state: &mut State,
        target: Target,
        keep: Option<Keep>,
        startup_once: Option<String>,
        tab_title: Option<String>,
        container: Option<super::ContainerShell>,
    ) -> Uuid {
        let id = state.next_id();
        let (terminal, outbound) = self.terminal(id, 1);
        let mut session = Session {
            id,
            target,
            generation: 1,
            terminal,
            link: None,
            open: None,
            status: Status::Connecting,
            container,
            delay: None,
            title: None,
            local_shell: Default::default(),
            container_shell: rokan_core::collect::docker::is_container_shell(startup_once.as_deref()),
            tab_title,
            fed: 0,
            output: None,
            notice: None,
            command: None,
            interrupted: false,
            stopped: false,
            disconnected_at: 0,
            host_key: None,
            cwd: None,
            epoch: 0,
            joined: 0,
            line: None,
            receiving: false,
            name: keep.map(|keep| keep.name),
            attach: keep.is_some_and(|keep| keep.attach),
            keeping: None,
            keep_notice: None,
            agent_refused: false,
            replaying: false,
        };
        session.delay = Some(self.delay(id, session.generation));
        self.start(&mut session, outbound, startup_once);
        state.sessions.push(session);
        if !state.sampling {
            state.sampling = true;
            self.core.runtime.spawn(sample(Arc::downgrade(self)));
        }
        id
    }

    fn delay(self: &Arc<Self>, id: Uuid, generation: u64) -> tokio::task::JoinHandle<()> {
        let model = Arc::downgrade(self);
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_millis(400);
        self.core.runtime.spawn(async move {
            tokio::time::sleep_until(deadline).await;
            let Some(inner) = model.upgrade() else { return };
            let mut fx = inner.effects();
            {
                let mut state = inner.lock();
                if state
                    .sessions
                    .iter_mut()
                    .find(|s| s.id == id && s.generation == generation)
                    .and_then(|s| s.delay.take())
                    .is_none()
                {
                    return;
                }
                state.recount(&mut fx);
            }
            fx.notify = true;
            inner.apply(fx);
        })
    }

    fn terminal(&self, id: Uuid, generation: u64) -> (Arc<Terminal>, OutboundRx) {
        let (tx, rx) = outbound_channel(OUTBOUND);
        let poster = self.poster.clone();
        let events = Box::new(move |event| {
            if event != TermEvent::Wakeup {
                poster.term(id, generation, event);
            }
        });
        let settings = &self.core.settings;
        let terminal = Terminal::new(SIZE, settings.palette(), settings.scrollback() as usize, tx, events);
        (terminal, rx)
    }

    fn start(self: &Arc<Self>, session: &mut Session, outbound: OutboundRx, startup_once: Option<String>) {
        let (id, generation, target, terminal) = (session.id, session.generation, session.target, session.terminal.clone());
        if terminal.is_closed() {
            self.poster.post(id, generation, Msg::Opened(Err(BackendError::TerminalThread)));
            return;
        }
        let keep = session.name.map(|name| Keep {
            name,
            attach: std::mem::take(&mut session.attach),
        });
        let (backend, poster, model) = (self.core.backend.clone(), self.poster.clone(), Arc::downgrade(self));
        let (core, unlocked) = (self.core.clone(), self.core.unlocked());
        if target == Target::Local {
            session.local_shell = core.settings.local_shell();
        }
        let local_shell = session.local_shell;
        let working = self.busy.start();
        session.open = Some(self.core.spawn(async move {
            let _working = working;
            let result = match target {
                Target::Ssh(connection) => {
                    if keep.is_none() && startup_once.is_none() {
                        match backend.kept(connection).await {
                            Ok(None) => {}
                            Ok(Some(kept)) => return poster.post(id, generation, Msg::Listed(kept, outbound)),
                            Err(BackendError::Manager(ManagerError::Channel(ChannelError::Rejected(_)) | ManagerError::CommandLimit(_))) => {
                                return poster.post(id, generation, Msg::Listed(Vec::new(), outbound));
                            }
                            Err(e) => return poster.post(id, generation, Msg::Opened(Err(e))),
                        }
                    }
                    let missing = keep
                        .filter(|keep| !keep.attach)
                        .and_then(|_| model.upgrade()?.monitor.missing_agent(connection));
                    let keep = if let Some(line) = missing
                        && match backend.connection(connection).await {
                            Ok(profile) => profile.filter(|p| p.options.keep).is_some_and(|p| {
                                backend
                                    .line_endpoint(connection, line)
                                    .is_some_and(|(user, at)| (user, at.host, at.port) == (p.user, p.host, p.port))
                            }),
                            Err(e) => return poster.post(id, generation, Msg::Opened(Err(e))),
                        } {
                        poster.post(id, generation, Msg::Ssh(SessionEvent::Keeping(rokan_core::ssh::Keeping::NoAgent)));
                        None
                    } else {
                        keep
                    };
                    let events_poster = poster.clone();
                    let screen = terminal.clone();
                    let events: SessionEvents = Box::new(move |event| {
                        match event {
                            SessionEvent::Disconnected(_) => {
                                let lost = super::now();
                                screen.next_shell(move || reconnected_note(lost));
                            }
                            SessionEvent::Reconnected => screen.feed(&[]),
                            _ => {}
                        }
                        events_poster.post(id, generation, Msg::Ssh(event));
                    });
                    backend
                        .open_ssh_terminal(connection, id, keep, startup_once, (terminal, outbound), events)
                        .await
                }
                Target::Local if unlocked.is_some() && core.unlocked() == unlocked => backend.open_local_terminal(terminal, outbound, local_shell).await,
                Target::Local => Err(BackendError::Vault(VaultError::Locked)),
            };
            match (result, model.upgrade()) {
                (Ok(link), Some(model)) => model.opened(id, generation, Arc::from(link)),
                (Ok(link), None) => drop(link),
                (Err(e), _) => poster.post(id, generation, Msg::Opened(Err(e))),
            }
        }));
    }

    fn opened(&self, id: Uuid, generation: u64, link: Arc<dyn TerminalLink>) {
        let current = {
            let mut state = self.lock();
            let session = state.sessions.iter_mut().find(|s| s.id == id && s.generation == generation);
            session.map(|s| s.link = Some(link.clone())).is_some()
        };
        if current {
            self.poster.post(id, generation, Msg::Opened(Ok(())));
        } else {
            self.close_links(vec![(link, self.busy.start())]);
        }
    }

    pub(super) fn reopen(self: &Arc<Self>, state: &mut State, i: usize, fx: &mut Effects) {
        let renamed = state.sessions[i].name.filter(|name| state.taken(*name, i)).map(|_| random_uuid());
        let s = &mut state.sessions[i];
        s.shut(fx);
        if s.container_shell {
            s.transition(
                Status::Exited {
                    code: None,
                    agent_removed: false,
                },
                fx,
            );
            return;
        }
        s.generation += 1;
        let (terminal, outbound) = self.terminal(s.id, s.generation);
        s.terminal = terminal;
        s.transition(Status::Connecting, fx);
        s.delay = Some(self.delay(s.id, s.generation));
        s.title = None;
        s.fed = 0;
        s.output = None;
        s.notice = None;
        s.command = None;
        s.interrupted = false;
        s.disconnected_at = 0;
        s.host_key = None;
        s.cwd = None;
        s.line = None;
        s.receiving = false;
        s.keeping = None;
        s.keep_notice = None;
        s.replaying = false;
        fx.notify = true;
        match renamed {
            Some(Err(e)) => s.fail(BackendError::Vault(e), false, &mut state.issues, fx),
            renamed => {
                if let Some(Ok(name)) = renamed {
                    s.name = Some(name);
                }
                self.start(s, outbound, None);
            }
        }
    }

    pub(super) async fn resolve(self: &Arc<Self>, session: String, issue: u64) -> Result<(), AppError> {
        let (id, hop, revision, endpoint, key, seen, shown) = {
            let mut state = self.lock();
            let i = state.position(&session).ok_or_else(not_found)?;
            let s = &mut state.sessions[i];
            let current = s.host_key.as_mut().filter(|current| current.issue == issue);
            let current = current.ok_or_else(|| app_error(&Text::new("host-key-issue-stale")))?;
            let seen = current.seen().ok_or_else(|| app_error(&Text::new("host-key-no-action")))?;
            if current.claimed {
                return Err(app_error(&Text::new("host-key-resolving")));
            }
            current.claimed = true;
            let shown = match &current.state {
                TrustState::Mismatch { known } => known.iter().map(|k| fingerprint(&k.key)).collect(),
                _ => Vec::new(),
            };
            (s.id, current.hop, current.revision, current.endpoint.clone(), current.key.clone(), seen, shown)
        };
        let result = self.core.backend.resolve_host_key(hop, revision, endpoint, key, seen, shown).await;
        let mut fx = self.effects();
        {
            let mut guard = self.lock();
            let state = &mut *guard;
            let next = state.issues + 1;
            if let Some(i) = state
                .sessions
                .iter()
                .position(|s| s.id == id && s.host_key.as_ref().is_some_and(|i| i.issue == issue))
            {
                let s = &mut state.sessions[i];
                match &result {
                    Ok(()) => self.reopen(state, i, &mut fx),
                    Err(BackendError::Manager(ManagerError::HostKey { .. })) => {
                        let prompted = s.host_key.as_ref().is_some_and(|issue| issue.prompted);
                        s.host_key = Issue::new(next, result.as_ref().err(), prompted);
                        s.prompt_again();
                        state.issues = next;
                        fx.notify = true;
                    }
                    Err(BackendError::Manager(ManagerError::Profile(ConnectionError::RouteChanged))) => {
                        s.host_key = None;
                        fx.notify = true;
                    }
                    Err(_) => {
                        if let Some(current) = &mut s.host_key {
                            current.claimed = false;
                        }
                    }
                }
            }
            state.recount(&mut fx);
        }
        self.apply(fx);
        result.map_err(|e| failed(&e))
    }

    pub(super) fn listed(self: &Arc<Self>, id: Uuid, generation: u64, kept: Vec<Kept>, outbound: OutboundRx) {
        let mut fx = self.effects();
        {
            let mut guard = self.lock();
            let state = &mut *guard;
            let placeholder = state
                .sessions
                .iter()
                .position(|s| s.id == id && s.generation == generation && matches!(s.status, Status::Connecting));
            let (Some(i), Ok(())) = (placeholder, self.core.admit()) else { return };
            let held = state.sessions.iter().filter(|s| s.holds()).filter_map(|s| s.name);
            let mut taken: HashSet<Uuid> = held.chain(state.ending.iter().copied()).collect();
            let mut kept: Vec<Kept> = kept.into_iter().filter(|kept| taken.insert(kept.session)).collect();
            kept.sort_by_key(|kept| (kept.created, kept.session));
            let names: Vec<Uuid> = kept[kept.len().saturating_sub(REATTACH)..].iter().map(|kept| kept.session).collect();
            let s = &mut state.sessions[i];
            s.open = None;
            match names.first().copied().map_or_else(random_uuid, Ok) {
                Ok(name) => (s.name, s.attach) = (Some(name), !names.is_empty()),
                Err(e) => s.fail(BackendError::Vault(e), false, &mut state.issues, &mut fx),
            }
            let (target, at) = (s.target, state.tab_of(id).map_or(state.tabs.len(), |t| t + 1));
            for (n, name) in names.iter().skip(1).enumerate() {
                let session = self.create(state, target, Some(Keep { name: *name, attach: true }), None, None, None);
                let tab = Tab {
                    id: state.next_id(),
                    layout: Pane::Leaf { session: session.to_string() },
                    focused: session,
                };
                state.tabs.insert(at + n, tab);
            }
            let s = &mut state.sessions[i];
            if s.attach {
                while let TryRecv::Msg(_) = outbound.try_recv() {}
            }
            if s.name.is_some() {
                self.start(s, outbound, None);
            }
            state.recount(&mut fx);
        }
        fx.notify = true;
        self.apply(fx);
    }

    pub(super) async fn end(self: &Arc<Self>, session: String, generation: u64) -> Result<(), AppError> {
        let end_failed = || app_error(&Text::new("session-end-failed"));
        let (id, line, claim) = {
            let mut state = self.lock();
            self.core.admit()?;
            let s = state.find(&session).filter(|s| s.generation == generation).ok_or_else(not_found)?;
            let (id, Status::Connected, Some(_), Some(line), Some(name)) = (s.id, &s.status, s.keeping, s.line, s.name) else {
                return Err(end_failed());
            };
            if !state.ending.insert(name) {
                return Err(end_failed());
            }
            (id, line, Claim(self, name))
        };
        let ended = self.core.backend.end_kept(line, claim.1).await;
        drop(claim);
        let mut fx = self.effects();
        {
            let mut state = self.lock();
            if ended.is_ok() && state.sessions.iter().any(|s| s.id == id && s.generation == generation) {
                state.close(id, &mut fx);
            }
        }
        self.apply(fx);
        ended.map_err(|_| end_failed())
    }

    pub(super) async fn restore(self: &Arc<Self>, generation: u64) -> u32 {
        let mut restored = 0;
        let claimed = self.core.while_unlocked(|| {
            #[cfg(test)]
            self.paused();
            self.core.settings.take_restore()
        });
        for connection in claimed.unwrap_or_default() {
            if self.core.unlocked() != Some(generation) {
                break;
            }
            if matches!(self.core.backend.connection(connection).await, Ok(Some(_)))
                && self.open_tab(Origin::Restore(connection, generation), None, None).is_ok()
            {
                restored += 1;
            }
        }
        restored
    }
}

impl State {
    fn taken(&self, name: Uuid, except: usize) -> bool {
        let mut others = self.sessions.iter().enumerate().filter(|&(j, s)| j != except && s.holds());
        self.ending.contains(&name) || others.any(|(_, s)| s.name == Some(name))
    }
}

fn reconnected_note(lost: i64) -> String {
    let time = |at| Arg::Str(display_date(at, DateStyle::LogFile, None));
    tf("session-reconnected-note", &[("lost", time(lost)), ("back", time(super::now()))])
}

pub(super) fn named(target: Target) -> Result<Option<Uuid>, AppError> {
    match target {
        Target::Ssh(_) => random_uuid().map(Some).map_err(|e| failed(&BackendError::Vault(e))),
        Target::Local => Ok(None),
    }
}
