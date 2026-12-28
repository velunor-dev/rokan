//! What a card shows besides its picture: the reason why there is none and what helps, the age of an old picture, the
//! usage and the menu. The usage follows the columns that were chosen for the table, also those that a narrow window
//! leaves out.
//!
//! While the agent changes, the state of a card only says that it is loading: what the work is comes from the agent.

use super::{DesktopCard, DesktopPicture, DesktopState, Desktops};
use crate::format::relative_time;
use crate::hosts::{DetailLine, HostAction, HostRow, HostStatus, MenuItem};
use crate::i18n::{Arg, t, tf};
use crate::icons::Icon;
use crate::monitor::{self, AgentRefusal, HostUsage, MonitorLevel};
use uuid::Uuid;

/// Stands where the picture would be. `icon` is `None` while the picture is on its way.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct DesktopTile {
    pub icon: Option<Icon>,
    pub busy: bool,
    pub title: String,
    pub note: Option<String>,
    /// Whether `note` is an error.
    pub failed: bool,
    pub action: Option<TileAction>,
    pub action_label: Option<String>,
}

/// `Host` is the main button of the host in the table, `Connect` connects it without a terminal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum TileAction {
    InstallAgent,
    UpdateAgent,
    OpenPreview,
    Connect,
    Host,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct DesktopMetric {
    pub id: String,
    pub title: String,
    pub text: String,
    pub permille: Option<u16>,
    pub level: MonitorLevel,
}

/// `metrics` is `None` if there is nothing to show in the chosen columns. `spoken` is what is read out for them.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct DesktopUsage {
    pub metrics: Option<Vec<DesktopMetric>>,
    pub spoken: String,
}

impl DesktopMetric {
    fn spoken(&self) -> String {
        let text = format!("{} {}", self.title, self.text);
        match self.level {
            MonitorLevel::Normal => text,
            MonitorLevel::High => format!("{text}, {}", t("ui-monitor-high")),
            MonitorLevel::Alert => format!("{text}, {}", t("ui-monitor-alert")),
        }
    }
}

impl DesktopTile {
    fn new(icon: Icon, title: String) -> Self {
        Self {
            icon: Some(icon),
            busy: false,
            title,
            note: None,
            failed: false,
            action: None,
            action_label: None,
        }
    }

    fn busy(title: String) -> Self {
        Self {
            icon: None,
            busy: true,
            ..Self::new(Icon::Monitor, title)
        }
    }

    fn note(self, note: String) -> Self {
        Self { note: Some(note), ..self }
    }

    fn action(self, action: TileAction, label: &str) -> Self {
        Self {
            action: Some(action),
            action_label: Some(t(label)),
            ..self
        }
    }
}

fn plain(state: DesktopState, pictured: bool, row: HostRow) -> Option<DesktopTile> {
    use DesktopState as S;
    let tile = |icon, title| DesktopTile::new(icon, t(title));
    Some(match state {
        S::Live => return None,
        S::Failed if pictured => return None,
        S::Failed | S::Unsupported => tile(Icon::Monitor, "desktop-failed"),
        S::Loading => DesktopTile::busy(t("desktop-loading")),
        S::Locked => tile(Icon::Lock, "desktop-locked").note(t("desktop-locked-note")),
        S::NoUser => tile(Icon::User, "desktop-no-user").note(t("desktop-no-user-note")),
        S::OtherUser => tile(Icon::User, "desktop-other-user").note(t("desktop-other-user-note")),
        S::Stopped => tile(Icon::EyeSlash, "desktop-stopped")
            .note(t("desktop-stopped-note"))
            .action(TileAction::OpenPreview, "desktop-reopen"),
        S::Off => tile(Icon::EyeSlash, "desktop-off").action(TileAction::OpenPreview, "desktop-open"),
        S::NeedsAgent {
            refusal: Some(AgentRefusal::OldSystem),
        } => tile(Icon::Monitor, "desktop-agent-unsupported").note(t("desktop-agent-system-note")),
        S::NeedsAgent {
            refusal: Some(AgentRefusal::Shell),
        } => tile(Icon::Monitor, "desktop-agent-unsupported").note(t("desktop-agent-shell-note")),
        S::NeedsAgent {
            refusal: Some(AgentRefusal::StandardUser),
        } => tile(Icon::Monitor, "desktop-agent-admin").note(tf("desktop-agent-admin-note", &[("user", Arg::Str(row.user))])),
        S::NeedsAgent { refusal: None } => tile(Icon::Monitor, "desktop-needs-agent")
            .note(t("desktop-needs-agent-note"))
            .action(TileAction::InstallAgent, "ui-manage-install"),
        S::AgentStopped => tile(Icon::Monitor, "desktop-agent-stopped").action(TileAction::InstallAgent, "monitor-agent-reinstall"),
        S::AppOutdated => tile(Icon::Monitor, "desktop-agent-newer").note(t("desktop-agent-newer-note")),
        S::NeedsUpdate => tile(Icon::Monitor, "manage-needs-update").action(TileAction::UpdateAgent, "ui-route-update-agent"),
        S::Offline => offline(row),
    })
}

fn offline(row: HostRow) -> DesktopTile {
    let label = match &row.status {
        HostStatus::Connected { .. } => return DesktopTile::busy(t("desktop-loading")),
        HostStatus::Idle => "ui-host-action-connect",
        HostStatus::Connecting { .. } => "ui-cancel",
        HostStatus::Reconnecting { .. } => "ui-host-stop",
        HostStatus::LoginFailed { .. } => "ui-host-login-edit",
        HostStatus::Failed { .. } => "ui-retry",
        HostStatus::HostKey { .. } => "ui-host-key-review",
        HostStatus::Background { terminal: true, .. } => "ui-host-action-connect",
        HostStatus::Background { reason: None, .. } => "ui-cancel",
        HostStatus::Background { .. } => "ui-retry",
    };
    let action = if row.status == HostStatus::Idle {
        TileAction::Connect
    } else {
        TileAction::Host
    };
    let tile = DesktopTile::new(Icon::Monitor, row.status_text).action(action, label);
    match row.status {
        HostStatus::Idle if !row.last_used.is_empty() => tile.note(tf("ui-host-last-connected", &[("when", Arg::Str(row.last_used))])),
        _ => tile,
    }
}

/// When the host last said that this is its desktop, if that is too long ago.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn desktop_age(card: DesktopCard) -> Option<String> {
    let picture = card.picture.filter(|_| card.stale)?;
    let seconds = |ms: u64| (ms / 1000) as i64;
    Some(relative_time(seconds(picture.at), Some(seconds(monitor::now()))))
}

/// `columns` are the ids of the columns chosen for the table. What is left from before the connection was lost or a
/// reading failed does not count.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn desktop_usage(usage: Option<HostUsage>, status: HostStatus, columns: Vec<String>) -> DesktopUsage {
    let metrics = metrics(usage.as_ref().filter(|usage| usage.current(&status)), &columns);
    let spoken = match &metrics {
        Some(metrics) => metrics.iter().map(DesktopMetric::spoken).collect::<Vec<_>>().join(", "),
        None => t("desktop-no-metrics"),
    };
    DesktopUsage { metrics, spoken }
}

fn metrics(usage: Option<&HostUsage>, columns: &[String]) -> Option<Vec<DesktopMetric>> {
    let metrics = [
        ("cpu", "hosts-column-cpu", usage.map(|u| (&u.cpu_text, u.cpu, u.cpu_reading_level))),
        (
            "memory",
            "hosts-column-memory",
            usage.map(|u| (&u.memory_text, u.memory, u.memory_reading_level)),
        ),
        ("disk", "hosts-column-disk", usage.map(|u| (&u.disk_text, u.disk, u.disk_reading_level))),
    ];
    let metrics: Vec<_> = metrics.into_iter().filter(|(id, ..)| columns.iter().any(|column| column == id)).collect();
    if !metrics.is_empty() && metrics.iter().all(|(.., value)| value.is_none_or(|(_, permille, _)| permille.is_none())) {
        return None;
    }
    let metric = |(id, title, value): (&str, &str, Option<(&String, _, _)>)| {
        let (text, permille, level) = value?;
        Some(DesktopMetric {
            id: id.into(),
            title: t(title),
            text: text.clone(),
            permille,
            level,
        })
    };
    metrics.into_iter().filter_map(metric).collect::<Vec<_>>().into()
}

/// Who is signed in, if that is known, and the monitors.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn desktop_lines(picture: DesktopPicture) -> Vec<DetailLine> {
    let line = |id, title, value| DetailLine { id, title, value, mono: false };
    let user = (!picture.user.is_empty()).then(|| line("user".into(), t("desktop-user"), picture.user));
    let monitors = picture.monitors.iter().zip(1..).map(|(monitor, n)| {
        line(
            format!("monitor-{n}"),
            tf("desktop-monitor", &[("n", Arg::Num(n))]),
            format!("{} × {} · {}%", monitor.width, monitor.height, monitor.scale),
        )
    });
    user.into_iter().chain(monitors).collect()
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Desktops {
    /// `None` if the card shows its picture. A host that has just come into view has no `card` yet.
    pub fn tile(&self, card: Option<DesktopCard>, row: HostRow) -> Option<DesktopTile> {
        let (state, pictured) = match card {
            Some(card) => (card.state, card.picture.is_some()),
            None if matches!(row.status, HostStatus::Connected { .. }) => (DesktopState::Loading, false),
            None => (DesktopState::Offline, false),
        };
        let host = row.id.clone();
        let tile = plain(state, pictured, row)?;
        let Some(agent) = self.inner.monitor.agent(host).filter(|_| state != DesktopState::Offline) else {
            return Some(tile);
        };
        Some(match tile.action {
            _ if monitor::agent_busy(agent.state, agent.failed) => DesktopTile::busy(agent.text),
            Some(TileAction::InstallAgent | TileAction::UpdateAgent) if agent.failed => DesktopTile {
                failed: true,
                ..tile.note(agent.note)
            },
            _ => tile,
        })
    }

    /// The menu of a card, in groups with a line between them.
    pub fn menu(&self, host: String) -> Vec<Vec<MenuItem>> {
        use DesktopState as S;
        use HostAction as A;
        let hosts = &self.inner.hosts;
        let (Some(row), Ok(id)) = (hosts.row(host.clone()), Uuid::parse_str(&host)) else {
            return Vec::new();
        };
        let connected = hosts.can_disconnect(host.clone());
        let known = hosts.menu(vec![host]);
        let favorite = if row.favorite { A::Unfavorite } else { A::Favorite };
        let listed = [A::Edit, A::CopyAddress, favorite, A::MoveToGroup].map(|action| known.iter().find(|item| item.action == action).cloned());
        let item = |action, enabled| MenuItem { action, enabled };
        let shown = self.inner.lock().cards.get(&id).map(|card| card.state);
        let state = shown.unwrap_or_else(|| self.inner.line(id).err().unwrap_or(S::Live));
        let preview = match state {
            S::Off | S::Stopped => vec![item(A::OpenPreview, true)],
            S::Live | S::Locked | S::NoUser | S::OtherUser | S::Failed => vec![item(A::ClosePreview, true)],
            S::Loading | S::Offline | S::NeedsAgent { .. } | S::AgentStopped | S::NeedsUpdate | S::AppOutdated | S::Unsupported => Vec::new(),
        };
        let groups = [
            vec![item(A::OpenTerminal, true), item(A::OpenFiles, true)],
            listed.into_iter().flatten().collect(),
            preview,
            vec![item(A::Disconnect, connected), item(A::Delete, true)],
        ];
        groups.into_iter().filter(|group| !group.is_empty()).collect()
    }
}
