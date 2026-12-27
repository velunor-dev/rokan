//! Per-terminal events and trust decisions. `Bound` confirms a first dial even if departure
//! beats the open result. Record that connection before its departure. Only transitions
//! into Connected advance the epoch, which spans reopens. A new shell can report command
//! marks before reconnect completes. Suppress bells and notices during replay and retain
//! only a still-running command when replay ends.
//!
//! Treat titles, notices and OSC 7 directories as untrusted. Decode the file URL path as
//! strict UTF-8 without controls. Its host is ignored and cannot establish identity.
//! Host-key issues belong to one attempt and carry the hop revision. Only an interactively
//! prompted unknown key or a CA-only case offers trust. An unprompted unknown needs a new
//! interactive dial. Offer replacement only when every known key comes from Rokan.

use super::view::disconnect_text;
use super::{Effects, Msg, NOTICE_GAP};
use crate::activity::Event;
use crate::backend::{BackendError, TerminalLink};
use crate::errors::error_text;
use crate::i18n::{Arg, Text};
use crate::prompts::{TEXT_LIMIT, plain};
use rokan_core::ssh::{AuthError, ConnectError, Endpoint, Keeping, KeySource, Line, ManagerError, SessionEvent, TrustKind, TrustState, Undecidable};
use rokan_term::session::{TermEvent, Terminal};
use ssh_key::PublicKey;
use std::sync::Arc;
use tokio::task::JoinHandle;
use tokio::time::Instant;
use uuid::Uuid;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Target {
    Ssh(Uuid),
    Local,
}

pub(super) enum Status {
    Connecting,
    Connected,
    Disconnected(Text),
    Reconnecting {
        attempt: u32,
        in_secs: u64,
        deadline: Instant,
    },
    Failed {
        message: Text,
        live: bool,
        login: Option<super::LoginFailure>,
    },
    Exited {
        code: Option<i64>,
        agent_removed: bool,
    },
}

pub(super) struct Issue {
    pub(super) issue: u64,
    pub(super) hop: Uuid,
    pub(super) revision: u64,
    pub(super) endpoint: Endpoint,
    pub(super) key: PublicKey,
    pub(super) state: TrustState,
    pub(super) fingerprint: String,
    pub(super) prompted: bool,
    pub(super) claimed: bool,
}

pub(super) struct Session {
    pub(super) id: Uuid,
    pub(super) target: Target,
    pub(super) generation: u64,
    pub(super) terminal: Arc<Terminal>,
    pub(super) link: Option<Arc<dyn TerminalLink>>,
    pub(super) open: Option<JoinHandle<()>>,
    pub(super) status: Status,
    pub(super) title: Option<String>,
    pub(super) local_shell: crate::settings::LocalShell,
    pub(super) container_shell: bool,
    pub(super) container: Option<super::ContainerShell>,
    pub(super) delay: Option<JoinHandle<()>>,
    pub(super) tab_title: Option<String>,
    pub(super) fed: u64,
    pub(super) output: Option<Instant>,
    pub(super) notice: Option<Notice>,
    pub(super) command: Option<Command>,
    pub(super) interrupted: bool,
    pub(super) stopped: bool,
    pub(super) disconnected_at: i64,
    pub(super) host_key: Option<Issue>,
    pub(super) cwd: Option<String>,
    pub(super) epoch: u64,
    pub(super) joined: u64,
    pub(super) line: Option<Line>,
    pub(super) receiving: bool,
    pub(super) name: Option<Uuid>,
    pub(super) attach: bool,
    pub(super) keeping: Option<Instant>,
    pub(super) keep_notice: Option<Keeping>,
    pub(super) agent_refused: bool,
    pub(super) replaying: bool,
}

pub(super) struct Notice {
    pub(super) serial: u64,
    pub(super) at: Instant,
    pub(super) raised: i64,
    pub(super) title: Option<String>,
    pub(super) body: Option<String>,
    pub(super) waiting: Option<(Option<String>, String)>,
}

pub(super) enum Command {
    Running,
    Finished(Option<i32>),
}

impl Session {
    pub(super) fn shut(&mut self, fx: &mut Effects) {
        self.cancel_delay();
        self.terminal.close();
        if let Some(open) = self.open.take()
            && let Target::Ssh(_) = self.target
        {
            open.abort();
        }
        if let Some(link) = self.link.take() {
            let working = fx.inner.busy.start();
            fx.close.push((link, working));
        }
    }

    pub(super) fn handle(&mut self, msg: Msg, seen: bool, osc52: bool, issues: &mut u64, notices: &mut u64, fx: &mut Effects) {
        let serial = *notices;
        fx.notify = true;
        match msg {
            Msg::Term(TermEvent::Wakeup) | Msg::Merged(_) | Msg::Listed(..) => fx.notify = false,
            Msg::Term(TermEvent::Bell | TermEvent::Notify { .. }) if self.replaying => fx.notify = false,
            Msg::Term(TermEvent::Replay(true)) => {
                self.replaying = true;
                self.cwd = None;
                self.command = None;
            }
            Msg::Term(TermEvent::Replay(false)) => {
                self.replaying = false;
                if matches!(self.command, Some(Command::Finished(_))) {
                    self.command = None;
                }
            }
            Msg::Ssh(SessionEvent::Keeping(Keeping::On)) => self.keeping = Some(Instant::now()),
            Msg::Ssh(SessionEvent::Keeping(reason)) => self.keep_notice = Some(reason),
            Msg::Ssh(SessionEvent::AgentForwardingRefused) => self.agent_refused = true,
            Msg::Term(TermEvent::Title(title)) => {
                let title = plain(&title, TEXT_LIMIT);
                self.title = (!title.is_empty()).then_some(title);
            }
            Msg::Term(TermEvent::ResetTitle) => self.title = None,
            Msg::Term(TermEvent::Bell) => {
                fx.notify = !seen && self.notice.is_none();
                if fx.notify {
                    self.notice = Some(Notice::new(notices, None, None));
                }
            }
            Msg::Term(TermEvent::Notify { title, body }) => {
                fx.notify = false;
                if let Some((title, body)) = notice_text(title.as_deref(), &body)
                    && !seen
                {
                    fx.notify = self.alert(title, body, notices);
                }
            }
            Msg::Term(TermEvent::ClipboardStore(text)) => {
                fx.notify = false;
                if osc52 {
                    fx.clipboard = Some((self.id, self.generation, text));
                }
            }
            Msg::Term(TermEvent::ChildExit(code)) => {
                self.transition(
                    Status::Exited {
                        code: code.map(i64::from),
                        agent_removed: false,
                    },
                    fx,
                );
                self.cwd = None;
            }
            Msg::Term(TermEvent::CommandStart) => {
                fx.notify = matches!(self.command, Some(Command::Finished(_)));
                self.command = Some(Command::Running);
            }
            Msg::Term(TermEvent::CommandEnd(code)) => {
                fx.notify = matches!(self.command, Some(Command::Running));
                if fx.notify {
                    self.command = Some(Command::Finished(code));
                }
            }
            Msg::Term(TermEvent::WorkingDirectory(url)) => {
                let cwd = directory(&url);
                fx.notify = cwd != self.cwd;
                self.cwd = cwd;
            }
            Msg::Ssh(SessionEvent::Disconnected(_)) if self.container_shell => {
                self.transition(
                    Status::Exited {
                        code: None,
                        agent_removed: false,
                    },
                    fx,
                );
                self.line = None;
                self.cwd = None;
            }
            Msg::Ssh(SessionEvent::Disconnected(cause)) => {
                self.transition(Status::Disconnected(disconnect_text(&cause)), fx);
                self.interrupted = true;
                self.disconnected_at = super::now();
                self.command = None;
                self.cwd = None;
            }
            Msg::Ssh(SessionEvent::Reconnecting { .. } | SessionEvent::ReconnectFailed(_)) if self.stopped => {}
            Msg::Ssh(SessionEvent::Reconnecting { attempt, delay }) => {
                self.transition(
                    Status::Reconnecting {
                        attempt: attempt.saturating_add(1),
                        deadline: Instant::now() + delay,
                        in_secs: delay.as_secs_f64().ceil() as u64,
                    },
                    fx,
                );
                self.host_key = None;
                self.cwd = None;
            }
            Msg::Ssh(SessionEvent::Bound(line)) => {
                self.line = Some(line);
                fx.notify = false;
                if let Target::Ssh(connection) = self.target {
                    fx.bound = Some((connection, line));
                }
            }
            Msg::Ssh(SessionEvent::Reconnected) => {
                self.transition(Status::Connected, fx);
                self.interrupted = false;
                self.host_key = None;
            }
            Msg::Ssh(SessionEvent::ReconnectFailed(e)) => self.fail(BackendError::Manager(e), true, issues, fx),
            Msg::Ssh(SessionEvent::Exited(code)) => {
                let agent_removed = match (self.target, self.keeping.take()) {
                    (Target::Ssh(id), Some(attached)) => fx.inner.monitor.removed_session(id, attached),
                    _ => false,
                };
                self.transition(
                    Status::Exited {
                        code: code.map(i64::from),
                        agent_removed,
                    },
                    fx,
                );
                self.cwd = None;
                self.line = None;
                self.keep_notice = None;
            }
            Msg::Opened(Ok(())) => {
                self.open = None;
                if matches!(self.status, Status::Connecting) {
                    self.transition(Status::Connected, fx);
                }
                if let Target::Ssh(connection) = self.target {
                    fx.touch = Some(connection);
                }
            }
            Msg::Opened(Err(e)) => {
                self.open = None;
                if matches!(self.status, Status::Connecting) {
                    self.fail(e, false, issues, fx);
                }
            }
        }
        if *notices != serial {
            self.record(Event::Bell, None, fx);
        }
        if !matches!(self.status, Status::Connected) {
            self.receiving = false;
        }
    }

    fn cancel_delay(&mut self) {
        if let Some(timer) = self.delay.take() {
            timer.abort();
        }
    }

    pub(super) fn transition(&mut self, status: Status, fx: &mut Effects) {
        if matches!(self.status, Status::Connecting)
            && self.line.is_some()
            && matches!(status, Status::Disconnected(_) | Status::Reconnecting { .. } | Status::Exited { .. })
        {
            self.transition(Status::Connected, fx);
        }
        let event = match &status {
            Status::Connected if !matches!(self.status, Status::Connected) => {
                self.stopped = false;
                self.epoch += 1;
                let detail = match self.target {
                    Target::Ssh(id) => fx
                        .inner
                        .hosts
                        .login_key(id)
                        .map(|name| Text::new("activity-detail-key").arg("key", Arg::Str(name))),
                    Target::Local => None,
                };
                Some((Event::Connected, detail))
            }
            Status::Disconnected(_) | Status::Reconnecting { .. } | Status::Exited { .. } if matches!(self.status, Status::Connected) => {
                let detail = match &status {
                    Status::Disconnected(reason) => Some(reason.clone()),
                    Status::Exited { code: Some(code), .. } => Some(Text::new("activity-detail-exit").arg("code", Arg::Num(*code))),
                    _ => None,
                };
                Some((Event::Disconnected, detail))
            }
            Status::Failed { message, .. } if !matches!(self.status, Status::Failed { .. }) => Some((Event::Failed, Some(message.clone()))),
            _ => None,
        };
        if !matches!(status, Status::Connected) {
            self.agent_refused = false;
        }
        self.cancel_delay();
        self.status = status;
        if let Some((event, detail)) = event {
            self.record(event, detail, fx);
        }
    }

    pub(super) fn record(&self, event: Event, detail: Option<Text>, fx: &mut Effects) {
        let host = match self.target {
            Target::Ssh(connection) => Some((connection, fx.inner.hosts.name(connection))),
            Target::Local if matches!(event, Event::Bell) => None,
            Target::Local => return,
        };
        fx.activity |= fx.inner.core.record(event, host, Some(self.id), detail);
    }

    fn alert(&mut self, title: Option<String>, body: String, notices: &mut u64) -> bool {
        match &mut self.notice {
            Some(notice) if notice.body.is_some() && notice.at.elapsed() < NOTICE_GAP => {
                notice.waiting = Some((title, body));
                false
            }
            _ => {
                self.notice = Some(Notice::new(notices, title, Some(body)));
                true
            }
        }
    }

    pub(super) fn holds(&self) -> bool {
        self.keeping.is_some() || matches!(self.status, Status::Connecting | Status::Failed { live: false, .. })
    }

    pub(super) fn fail(&mut self, e: BackendError, live: bool, issues: &mut u64, fx: &mut Effects) {
        self.host_key = Issue::new(*issues + 1, Some(&e), !live);
        if self.host_key.is_some() {
            *issues += 1;
        }
        let login = match &e {
            BackendError::Manager(ManagerError::Login(server)) => {
                let (attempted, remaining) = match &server.cause {
                    ConnectError::Auth {
                        error: AuthError::Exhausted { attempted, remaining },
                        ..
                    } => (attempted.clone(), remaining.clone()),
                    _ => (Vec::new(), Vec::new()),
                };
                Some(super::LoginFailure {
                    connection: server.connection.to_string(),
                    address: server.address.clone(),
                    banner: server
                        .banner
                        .as_deref()
                        .map(|s| crate::prompts::sanitize(s, true, crate::prompts::BANNER_LIMIT))
                        .filter(|s| !s.trim().is_empty()),
                    attempted,
                    remaining,
                    raw: server.cause.to_string(),
                })
            }
            _ => None,
        };
        self.transition(
            Status::Failed {
                message: match &login {
                    Some(login) if !login.attempted.is_empty() => Text::new("login-rejected"),
                    Some(_) => Text::new("login-incomplete"),
                    None => error_text(&e),
                },
                live,
                login,
            },
            fx,
        );
        self.cwd = None;
        self.line = None;
        self.prompt_again();
    }

    pub(super) fn prompt_again(&mut self) {
        if self
            .host_key
            .as_ref()
            .is_some_and(|issue| issue.state == TrustState::Unknown && !issue.prompted)
            && let Status::Failed { live, .. } = &mut self.status
        {
            *live = false;
        }
    }
}

impl Notice {
    pub(super) fn new(notices: &mut u64, title: Option<String>, body: Option<String>) -> Notice {
        *notices += 1;
        Notice {
            serial: *notices,
            at: Instant::now(),
            raised: super::now(),
            title,
            body,
            waiting: None,
        }
    }
}

impl Status {
    pub(super) fn reconnectable(&self) -> bool {
        !matches!(self, Status::Connecting | Status::Connected)
    }
}

impl Issue {
    pub(super) fn new(issue: u64, e: Option<&BackendError>, prompted: bool) -> Option<Issue> {
        let Some(BackendError::Manager(ManagerError::HostKey {
            connection,
            endpoint,
            state,
            fingerprint,
            key,
            revision,
        })) = e
        else {
            return None;
        };
        Some(Issue {
            issue,
            hop: *connection,
            revision: *revision,
            endpoint: endpoint.clone(),
            key: (**key).clone(),
            state: state.clone(),
            fingerprint: fingerprint.clone(),
            prompted: prompted && *state == TrustState::Unknown,
            claimed: false,
        })
    }

    pub(super) fn seen(&self) -> Option<TrustKind> {
        match &self.state {
            TrustState::Unknown if self.prompted => Some(TrustKind::Unknown),
            TrustState::Undecidable(Undecidable::CertAuthorityOnly) => Some(TrustKind::CertAuthorityOnly),
            TrustState::Mismatch { known } if known.iter().all(|k| k.source == KeySource::Rokan) => Some(TrustKind::Mismatch),
            _ => None,
        }
    }
}

pub(super) fn notice_text(title: Option<&str>, body: &str) -> Option<(Option<String>, String)> {
    let (title, body) = (title.map(clean).filter(|title| !title.is_empty()), clean(body));
    if body.is_empty() {
        title.map(|title| (None, title))
    } else {
        Some((title, body))
    }
}

fn clean(text: &str) -> String {
    plain(text, usize::MAX).trim().chars().take(TEXT_LIMIT).collect()
}

fn directory(url: &str) -> Option<String> {
    let rest = url.strip_prefix("file://")?;
    let mut bytes = rest[rest.find('/')?..].bytes();
    let digit = |byte: Option<u8>| char::from(byte?).to_digit(16);
    let mut path = Vec::new();
    while let Some(byte) = bytes.next() {
        path.push(if byte == b'%' {
            (digit(bytes.next())? * 16 + digit(bytes.next())?) as u8
        } else {
            byte
        });
    }
    String::from_utf8(path).ok().filter(|path| !path.chars().any(char::is_control))
}
