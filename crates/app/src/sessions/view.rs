//! Terminal view records and link policy. A reopen replaces the terminal generation.
//! Use the connection epoch from `session.rs` to detect reconnects within it. Prefer the
//! live shell's endpoint and encoding because the saved profile may have changed.
//! Treat terminal links as untrusted. Only validated web URLs may open without confirmation.
//!
//! The dot and its text answer the same question, so `shown` decides both. A lost connection hides a notice. `cwd` is
//! for display: it shows the home folder as `~`, which for a server is a guess from the user and the usual paths.
//!
//! A tab is too narrow for what many shells set as the title, so a local one drops the user and computer in front, which
//! are always the same, and a folder longer than `TAB_PATH` keeps its last part; with a space it may be a command and stays. The full title is in the help.
//!
//! shortcut: the `Disconnected` reason is a fixed text per cause and leaves out the server's
//! message and I/O detail; show them once remote text has a safe place in the view.

use super::SyncTarget;
use super::session::{Issue, Session, Status};
use crate::hosts::HostStatus;
use crate::i18n::{self, Arg, Text};
use rokan_core::ssh::{Disconnect, Keeping, KeySource, TrustKind, TrustState, Undecidable};
use ssh_key::{HashAlg, PublicKey};
use std::net::Ipv6Addr;

const TAB_PATH: usize = 12;

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct SessionsSnapshot {
    pub tabs: Vec<TabView>,
    pub active: Option<String>,
    pub focused: Option<String>,
    pub ending: Option<String>,
    pub sessions: Vec<SessionView>,
    pub sync_input: bool,
    #[cfg_attr(feature = "uniffi", uniffi(default = []))]
    pub sync_choices: Vec<SyncChoice>,
    #[cfg_attr(feature = "uniffi", uniffi(default = 0))]
    pub connected_hosts: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct SyncChoice {
    pub session: String,
    pub name: String,
    pub detail: String,
    pub local: bool,
    pub dot: SessionDot,
    pub target: SyncTarget,
    pub chosen: bool,
}

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct TabView {
    pub id: String,
    pub title: String,
    pub layout: Pane,
    pub focused: String,
    pub leaves: Vec<String>,
    #[cfg_attr(feature = "uniffi", uniffi(default = None))]
    pub dot: Option<SessionDot>,
    #[cfg_attr(feature = "uniffi", uniffi(default = None))]
    pub status_text: Option<String>,
    #[cfg_attr(feature = "uniffi", uniffi(default = ""))]
    pub help: String,
    #[cfg_attr(feature = "uniffi", uniffi(default = false))]
    pub receiving: bool,
}

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum Pane {
    Leaf {
        session: String,
    },
    Split {
        axis: Axis,
        ratio: f32,
        first: Box<Pane>,
        second: Box<Pane>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum Axis {
    Horizontal,
    Vertical,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct SessionView {
    pub id: String,
    pub generation: u64,
    pub epoch: u64,
    pub title: String,
    pub name: String,
    pub address: String,
    pub target: SessionTarget,
    pub endpoint: Option<String>,
    pub encoding: Option<String>,
    pub status: SessionStatus,
    pub status_text: Option<String>,
    pub dot: SessionDot,
    pub notice: Option<NoticeView>,
    pub host_key: Option<HostKeyIssue>,
    pub can_reconnect: bool,
    pub interrupted: bool,
    pub cwd: Option<String>,
    pub receiving: bool,
    pub keeping: bool,
    pub keep_notice: Option<KeepNotice>,
    #[cfg_attr(feature = "uniffi", uniffi(default = false))]
    pub agent_forwarding_refused: bool,
    #[cfg_attr(feature = "uniffi", uniffi(default = 0))]
    pub disconnected_at: i64,
    pub end_failure: Option<String>,
    pub container: Option<ContainerShell>,
    #[cfg_attr(feature = "uniffi", uniffi(default = None))]
    pub panes: Option<u32>,
    #[cfg_attr(feature = "uniffi", uniffi(default = None))]
    pub position: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ContainerShell {
    pub name: String,
    pub image: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct KeepNotice {
    pub text: String,
    pub agent: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ConfirmText {
    pub title: String,
    pub message: String,
    pub action: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct NoticeView {
    pub serial: u64,
    pub source: String,
    pub title: Option<String>,
    pub body: String,
    pub at: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum SessionDot {
    Hidden,
    Busy,
    Alert,
    Ended,
    Succeeded,
    Failed,
    Finished,
    Output,
    Quiet,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum SessionTarget {
    Ssh { connection: String, name: String },
    Local,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum SessionStatus {
    Connecting,
    Connected,
    Disconnected { reason: String },
    Reconnecting { attempt: u32, in_secs: u64 },
    Failed { message: String },
    Exited { code: Option<i64>, agent_removed: bool },
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct HostKeyIssue {
    pub issue: u64,
    pub hop: String,
    pub host: String,
    pub port: u16,
    pub state: String,
    pub kind: HostKeyKind,
    pub algorithm: String,
    pub fingerprint: String,
    pub known: Vec<KnownKeyView>,
    pub action: Option<HostKeyAction>,
    pub connection: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum HostKeyKind {
    Unknown,
    Mismatch,
    Revoked,
    CertAuthority,
    Undecidable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct KnownKeyView {
    pub fingerprint: String,
    pub source: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum HostKeyAction {
    Trust,
    Replace,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum LinkPolicy {
    Open { url: String },
    Confirm { url: String, scheme: String },
    Refuse,
}

impl Session {
    pub(super) fn host_status(&self) -> HostStatus {
        let session = || self.id.to_string();
        match &self.status {
            Status::Connected => HostStatus::Connected { sessions: 1 },
            Status::Connecting => HostStatus::Connecting { session: session() },
            Status::Reconnecting { attempt, in_secs, .. } => HostStatus::Reconnecting {
                session: session(),
                attempt: *attempt,
                in_secs: *in_secs,
            },
            Status::Failed { login: Some(_), message, .. } => HostStatus::LoginFailed { reason: message.id.into() },
            Status::Failed { .. } => match &self.host_key {
                Some(issue) => HostStatus::HostKey {
                    session: session(),
                    changed: matches!(issue.state, TrustState::Mismatch { .. }),
                },
                None => HostStatus::Failed { session: session() },
            },
            Status::Disconnected(_) => HostStatus::Failed { session: session() },
            Status::Exited { .. } => HostStatus::Idle,
        }
    }
}

impl Status {
    pub(super) fn view(&self, lang: &str) -> SessionStatus {
        match self {
            Status::Connecting => SessionStatus::Connecting,
            Status::Connected => SessionStatus::Connected,
            Status::Disconnected(reason) => SessionStatus::Disconnected { reason: reason.render(lang) },
            Status::Reconnecting { attempt, in_secs, .. } => SessionStatus::Reconnecting {
                attempt: *attempt,
                in_secs: *in_secs,
            },
            Status::Failed { message, .. } => SessionStatus::Failed { message: message.render(lang) },
            Status::Exited { code, agent_removed } => SessionStatus::Exited {
                code: *code,
                agent_removed: *agent_removed,
            },
        }
    }
}

impl Issue {
    pub(super) fn view(&self, hop: &str, lang: &str) -> HostKeyIssue {
        let known = match &self.state {
            TrustState::Mismatch { known } => known
                .iter()
                .map(|k| KnownKeyView {
                    fingerprint: fingerprint(&k.key),
                    source: match &k.source {
                        KeySource::Rokan => "Rokan".to_owned(),
                        KeySource::OpenSsh(path) => path.display().to_string(),
                    },
                })
                .collect(),
            _ => Vec::new(),
        };
        HostKeyIssue {
            issue: self.issue,
            hop: hop.to_owned(),
            connection: self.hop.to_string(),
            host: self.endpoint.host.clone(),
            port: self.endpoint.port,
            state: trust_text(&self.state).render(lang),
            kind: match &self.state {
                TrustState::Trusted | TrustState::Unknown => HostKeyKind::Unknown,
                TrustState::Mismatch { .. } => HostKeyKind::Mismatch,
                TrustState::Revoked => HostKeyKind::Revoked,
                TrustState::Undecidable(Undecidable::CertAuthorityOnly) => HostKeyKind::CertAuthority,
                TrustState::Undecidable(_) => HostKeyKind::Undecidable,
            },
            algorithm: self.key.algorithm().as_str().to_owned(),
            fingerprint: self.fingerprint.clone(),
            known,
            action: self.seen().map(|seen| match seen {
                TrustKind::Mismatch => HostKeyAction::Replace,
                TrustKind::Unknown | TrustKind::CertAuthorityOnly => HostKeyAction::Trust,
            }),
        }
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn link_policy(url: String) -> LinkPolicy {
    if url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return LinkPolicy::Refuse;
    }
    let Some((scheme, rest)) = url.split_once(':') else {
        return LinkPolicy::Refuse;
    };
    let mut chars = scheme.chars();
    let valid = chars.next().is_some_and(|c| c.is_ascii_alphabetic()) && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
    if !valid {
        return LinkPolicy::Refuse;
    }
    let scheme = scheme.to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return LinkPolicy::Confirm { url, scheme };
    }
    let Some(rest) = rest.strip_prefix("//") else {
        return LinkPolicy::Refuse;
    };
    let authority = &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())];
    let host_port = authority.rsplit_once('@').map_or(authority, |(_, host)| host);
    if web_authority(host_port) {
        LinkPolicy::Open { url }
    } else {
        LinkPolicy::Refuse
    }
}

pub(super) fn shown(status: &SessionStatus, hidden: bool, notice: Option<&str>, result: SessionDot, lang: &str) -> (SessionDot, Option<String>) {
    let dot = match status {
        _ if hidden => SessionDot::Hidden,
        SessionStatus::Connecting | SessionStatus::Reconnecting { .. } => SessionDot::Busy,
        SessionStatus::Disconnected { .. } | SessionStatus::Failed { .. } => SessionDot::Alert,
        _ if notice.is_some() => return (SessionDot::Alert, notice.map(str::to_owned)),
        SessionStatus::Exited { .. } => SessionDot::Ended,
        SessionStatus::Connected => result,
    };
    let text = match dot {
        SessionDot::Hidden | SessionDot::Output | SessionDot::Quiet => return (dot, None),
        SessionDot::Succeeded => Text::new("ui-session-succeeded"),
        SessionDot::Failed => Text::new("ui-session-failed"),
        SessionDot::Finished => Text::new("ui-session-ended"),
        _ => status_text(status),
    };
    (dot, Some(text.render(lang)))
}

pub(super) fn lead<'a>(panes: impl Iterator<Item = &'a SessionView>, focused: &str) -> Option<&'a SessionView> {
    panes.min_by_key(|s| match s.status {
        SessionStatus::Disconnected { .. } | SessionStatus::Failed { .. } => 0,
        _ if s.dot == SessionDot::Alert => 1,
        _ if s.id == focused => 2,
        _ => 3,
    })
}

pub(super) fn folder(path: &str, homes: &[String], windows: bool) -> String {
    let short = homes.iter().filter(|home| !home.is_empty()).find_map(|home| {
        let (prefix, tail) = path.split_at_checked(home.len())?;
        let same = if windows { prefix.eq_ignore_ascii_case(home) } else { prefix == home };
        (same && (tail.is_empty() || tail.starts_with('/') || windows && tail.starts_with('\\'))).then(|| format!("~{tail}"))
    });
    short.unwrap_or_else(|| path.to_owned())
}

pub(super) fn local_title(title: &str, user: &str, computer: &str, homes: &[String]) -> String {
    let short = |name: &str| name.split('.').next().unwrap_or_default().to_ascii_lowercase();
    let own = title.split_once(':').filter(|(at, rest)| {
        let of = at.split_once('@');
        !rest.trim_start().is_empty() && of.is_some_and(|(who, name)| who == user && short(name) == short(computer))
    });
    let text = own.map_or(title, |(_, rest)| rest.trim_start());
    let drive = text.as_bytes().get(1..3) == Some(b":\\");
    if !(text.starts_with(['/', '~']) || drive) {
        return text.to_owned();
    }
    let path = folder(text, homes, drive);
    match path.rfind(['/', '\\']) {
        Some(last) if !path.contains(' ') && path.chars().count() > TAB_PATH && last + 1 < path.len() => format!("…{}", &path[last..]),
        _ => path,
    }
}

pub(super) fn homes(user: &str) -> Vec<String> {
    match user {
        "" => vec![],
        "root" => vec!["/root".into()],
        _ => vec![format!("/home/{user}"), format!("/Users/{user}")],
    }
}

pub(super) fn sync_choices(sessions: &[SessionView], editing: bool, position: impl Fn(&str) -> Option<String>) -> Vec<SyncChoice> {
    let local = |s: &SessionView| s.target == SessionTarget::Local;
    let connected = || sessions.iter().filter(|s| s.status == SessionStatus::Connected);
    let mut choices: Vec<SyncChoice> = connected()
        .map(|s| {
            let twin = connected().any(|other| other.id != s.id && local(other) == local(s) && other.name == s.name);
            let container = s.container.as_ref().map(|c| c.name.clone());
            let name = [Some(s.name.clone()), container, twin.then(|| position(&s.id)).flatten()];
            SyncChoice {
                session: s.id.clone(),
                name: name.into_iter().flatten().collect::<Vec<_>>().join(" · "),
                detail: match (&s.endpoint, s.address.strip_suffix(&s.name)) {
                    (Some(endpoint), Some(user)) => format!("{user}{endpoint}"),
                    _ => s.title.clone(),
                },
                local: local(s),
                dot: s.dot,
                target: SyncTarget {
                    generation: s.generation,
                    epoch: s.epoch,
                },
                chosen: if editing { s.receiving } else { !local(s) },
            }
        })
        .collect();
    choices.sort_by_key(|choice| choice.local);
    choices
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn bell_age(at: i64) -> String {
    let minutes = ((super::now() - at) / 60).max(1);
    let (id, n) = match minutes {
        ..60 => ("ui-pane-bell-minutes", minutes),
        60..1440 => ("ui-pane-bell-hours", minutes / 60),
        _ => ("ui-pane-bell-days", minutes / 1440),
    };
    i18n::label_count(id.into(), u32::try_from(n).unwrap_or(u32::MAX))
}

pub(crate) fn session_status_text(status: SessionStatus) -> String {
    status_text(&status).render(&i18n::current())
}

pub(super) fn status_text(status: &SessionStatus) -> Text {
    match status {
        SessionStatus::Connecting => Text::new("session-status-connecting"),
        SessionStatus::Connected => Text::new("session-status-connected"),
        SessionStatus::Disconnected { reason } => Text::new("session-status-disconnected").arg("reason", Arg::Str(reason.clone())),
        SessionStatus::Reconnecting { attempt, in_secs } => Text::new("session-status-reconnecting")
            .arg("secs", Arg::Num(i64::try_from(*in_secs).unwrap_or(i64::MAX)))
            .arg("attempt", Arg::Num((*attempt).into())),
        SessionStatus::Failed { message } => Text::new("session-status-failed").arg("message", Arg::Str(message.clone())),
        SessionStatus::Exited { agent_removed: true, .. } => Text::new("session-status-agent-removed"),
        SessionStatus::Exited { code: Some(code), .. } => Text::new("session-status-exited").arg("code", Arg::Num(*code)),
        SessionStatus::Exited { code: None, .. } => Text::new("session-status-exited-unknown"),
    }
}

fn web_authority(host_port: &str) -> bool {
    let (host_ok, port) = match host_port.strip_prefix('[') {
        Some(bracketed) => {
            let Some((inner, after)) = bracketed.split_once(']') else { return false };
            let port = match after {
                "" => None,
                after => match after.strip_prefix(':') {
                    Some(port) => Some(port),
                    None => return false,
                },
            };
            (inner.parse::<Ipv6Addr>().is_ok(), port)
        }
        None => {
            let (host, port) = match host_port.split_once(':') {
                Some((host, port)) => (host, Some(port)),
                None => (host_port, None),
            };
            (
                !host.is_empty() && host.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.')),
                port,
            )
        }
    };
    let port_ok =
        port.is_none_or(|port| !port.is_empty() && port.chars().all(|c| c.is_ascii_digit()) && port.parse::<u32>().is_ok_and(|n| (1..=65535).contains(&n)));
    host_ok && port_ok
}

pub(super) fn fingerprint(key: &PublicKey) -> String {
    key.fingerprint(HashAlg::Sha256).to_string()
}

pub(super) fn keep_notice(reason: Keeping, lang: &str) -> KeepNotice {
    let text = Text::new(match reason {
        Keeping::NoAgent => "session-keep-no-agent",
        Keeping::Version => "session-keep-version",
        Keeping::Encoding => "session-keep-encoding",
        Keeping::Failed | Keeping::On => "session-keep-failed",
    });
    KeepNotice {
        text: text.render(lang),
        agent: matches!(reason, Keeping::NoAgent | Keeping::Version),
    }
}

pub(super) fn disconnect_text(cause: &Disconnect) -> Text {
    Text::new(match cause {
        Disconnect::ByServer(_) => "session-disconnect-server",
        Disconnect::KeepaliveTimeout => "session-disconnect-keepalive",
        Disconnect::Io(_) => "session-disconnect-io",
        Disconnect::Local => "session-disconnect-local",
    })
}

fn trust_text(state: &TrustState) -> Text {
    let file = |id, path: &std::path::Path| Text::new(id).arg("file", Arg::Str(path.display().to_string()));
    match state {
        TrustState::Trusted => Text::new("host-key-state-trusted"),
        TrustState::Unknown => Text::new("host-key-state-unknown"),
        TrustState::Mismatch { .. } => Text::new("host-key-state-mismatch"),
        TrustState::Revoked => Text::new("host-key-state-revoked"),
        TrustState::Undecidable(Undecidable::CertAuthorityOnly) => Text::new("host-key-state-cert-authority"),
        TrustState::Undecidable(Undecidable::FileMissing(path)) => file("host-key-state-file-missing", path),
        TrustState::Undecidable(Undecidable::FileUnreadable(path)) => file("host-key-state-file-unreadable", path),
        TrustState::Undecidable(Undecidable::UnparsedEntry(path)) => file("host-key-state-unparsed", path),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ConnectionBanner {
    pub text: String,
    pub detail: Option<String>,
    pub reconnect: bool,
    pub retrying: bool,
    pub cancel: bool,
    pub edit: bool,
    pub route: bool,
    pub close: bool,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn connection_banner(session: SessionView) -> Option<ConnectionBanner> {
    use crate::format::{DateStyle, display_date};
    use i18n::{t, tf};
    if session.dot == SessionDot::Hidden || session.status == SessionStatus::Connected {
        return None;
    }
    let mut detail = None;
    let mut edit = false;
    let text = match (&session.target, &session.status) {
        (SessionTarget::Ssh { .. }, SessionStatus::Disconnected { reason }) => {
            let mut parts = vec![reason.clone()];
            if session.disconnected_at > 0 {
                parts.push(display_date(session.disconnected_at, DateStyle::LogFile, None));
            }
            if session.keeping {
                parts.push(t("ui-session-keeping"));
            }
            detail = Some(parts.join(" · "));
            t("ui-session-lost")
        }
        (SessionTarget::Ssh { .. }, SessionStatus::Reconnecting { attempt, in_secs }) => HostStatus::Reconnecting {
            session: String::new(),
            attempt: *attempt,
            in_secs: *in_secs,
        }
        .text(false, i18n::current_tag()),
        (SessionTarget::Ssh { .. }, SessionStatus::Failed { message }) if session.interrupted => {
            edit = true;
            detail = Some(tf("ui-session-retry-note", &[("reason", Arg::Str(message.clone()))]));
            t("ui-session-retry-failed")
        }
        _ => session_status_text(session.status.clone()),
    };
    Some(ConnectionBanner {
        text,
        detail,
        reconnect: session.can_reconnect,
        route: matches!(session.target, SessionTarget::Ssh { .. })
            && matches!(session.status, SessionStatus::Failed { .. } | SessionStatus::Disconnected { .. }),
        retrying: matches!(session.status, SessionStatus::Reconnecting { .. }),
        cancel: session.status == SessionStatus::Connecting,
        close: match session.status {
            SessionStatus::Disconnected { .. } => true,
            SessionStatus::Reconnecting { .. } | SessionStatus::Connecting => false,
            _ => session.interrupted,
        },
        edit,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct KeepBannerContent {
    pub text: String,
    pub note: Option<String>,
    pub install: bool,
    pub busy: bool,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn keep_banner(notice: KeepNotice, agent: Option<crate::monitor::MonitorAgent>) -> KeepBannerContent {
    use crate::monitor::MonitorAgentState::*;
    let mut banner = KeepBannerContent {
        text: notice.text,
        note: None,
        install: false,
        busy: false,
    };
    if let Some(agent) = agent.filter(|_| notice.agent) {
        match agent.state {
            Unsupported => banner.text = agent.text,
            Absent | Blocked | Installing | Removing => {
                banner.note = (!agent.note.is_empty()).then_some(agent.note);
                banner.install = matches!(agent.state, Absent | Blocked);
                banner.busy = !banner.install;
            }
            Running | Stopped | Denied | AppOutdated | Upgrading => banner.text = i18n::t("ui-session-keep-ready"),
        }
    }
    banner
}
