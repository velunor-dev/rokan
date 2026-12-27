//! Decorate published readings without changing the collector's sustained-alert state.
//! The `*_level` fields of `HostUsage` stay the collector's alarm: `High` while the value is over the limit, `Alert`
//! once that has lasted. The sidebar, pinned icons and search show them. The `*_reading_level` fields follow the value
//! at once and colour the reading itself.
//! Local metrics are separate from the remote overview and pins. The processes panel also needs the local collector.
//!
//! Windows keeps its name in the host table and has no logo: 2022 alone would not tell the server from another system.
use super::*;
use crate::{
    app::{AppPage, BootScreen},
    hosts::{DetailLine, HostRow, HostStatus},
    layout::DetailSection,
    processes::ProcessesStatus,
    settings::MonitorWidget,
};

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn local_readings(panel: &str) -> bool {
    matches!(panel, "monitor" | "processes" | "system")
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn local_watch(visible: bool, screen: BootScreen, page: AppPage, focused_local: bool, readings: bool) -> bool {
    visible && screen == BootScreen::Shell && page == AppPage::Terminal && focused_local && readings
}

pub(super) fn level_for(value: Option<u16>, limit: u32, reported: MonitorLevel) -> MonitorLevel {
    match value {
        _ if reported == MonitorLevel::Alert => MonitorLevel::Alert,
        Some(n) if limit > 0 && u32::from(n) >= limit * 10 => MonitorLevel::Alert,
        Some(n) if limit > 0 && n >= 750 => MonitorLevel::High,
        _ => MonitorLevel::Normal,
    }
}

pub fn process_level(permille: u32) -> MonitorLevel {
    level_for(Some(permille.min(1000) as u16), 85, MonitorLevel::Normal)
}

pub(super) fn reading_level(text: &str, n: Option<u16>, limit: u32, reported: MonitorLevel) -> (Option<u16>, MonitorLevel) {
    if text.is_empty() {
        (None, MonitorLevel::Normal)
    } else {
        (n, level_for(n, limit, reported))
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn level_hint(reading: MonitorLevel, alarm: MonitorLevel) -> Option<String> {
    let key = match (reading, alarm) {
        (MonitorLevel::Normal, _) => return None,
        (MonitorLevel::High, _) => "ui-tip-bar-high",
        (MonitorLevel::Alert, MonitorLevel::Alert) => "ui-tip-level-alert",
        (MonitorLevel::Alert, _) => "ui-tip-bar-alert",
    };
    Some(i18n::t(key))
}

pub(super) fn os_hint(os: &str, note: &str) -> String {
    if os.is_empty() {
        note.into()
    } else if note.is_empty() {
        os.into()
    } else {
        format!("{os}\n{note}")
    }
}

pub(super) fn os_cell(id: &str, short: &str) -> (Option<String>, String) {
    let logo = !matches!(id, "" | "windows") && !short.is_empty();
    let version = short.split_whitespace().next_back().filter(|word| word.starts_with(char::is_numeric));
    (logo.then(|| id.into()), version.unwrap_or(short).into())
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct HostDetails {
    pub summary: String,
    pub lines: Vec<DetailLine>,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn host_details(row: HostRow, usage: Option<HostUsage>) -> HostDetails {
    let (short, os, kernel, uptime) = usage.map(|u| (u.os_short_text, u.os_text, u.kernel_text, u.uptime_text)).unwrap_or_default();
    let mut summary = vec![short];
    if !uptime.is_empty() {
        summary.push(i18n::tf("ui-running-for", &[("time", Arg::Str(uptime.clone()))]));
    }
    summary.retain(|part| !part.is_empty());
    let jump = if row.jump.is_empty() { i18n::t("ui-host-detail-jump-none") } else { row.jump };
    let lines = [
        ("os", "hosts-column-os", os),
        ("kernel", "ui-host-detail-kernel", kernel),
        ("uptime", "hosts-column-uptime", uptime),
        ("auth", "hosts-column-auth", row.auth),
        ("jump", "ui-host-detail-jump", jump),
        ("tags", "hosts-column-tags", row.tags.join(" · ")),
        ("last-used", "hosts-column-last-used", row.last_used),
    ];
    HostDetails {
        summary: summary.join(" · "),
        lines: lines
            .into_iter()
            .map(|(id, title, value)| DetailLine {
                id: id.into(),
                title: i18n::t(title),
                value: if value.is_empty() { "—".into() } else { value },
                mono: id == "kernel",
            })
            .collect(),
    }
}

impl HostUsage {
    /// Whether the load speaks of the host as it is, and not of before the connection was lost or a reading failed.
    pub fn current(&self, status: &HostStatus) -> bool {
        matches!(status, HostStatus::Connected { .. } | HostStatus::Idle) && self.failure.is_empty()
    }

    pub(super) fn displayed(mut self, limits: Limits) -> Self {
        (self.cpu, self.cpu_reading_level) = reading_level(&self.cpu_text, self.cpu, limits.cpu, self.cpu_level);
        (self.memory, self.memory_reading_level) = reading_level(&self.memory_text, self.memory, limits.memory, self.memory_level);
        (self.disk, self.disk_reading_level) = reading_level(&self.disk_text, self.disk, limits.disk, self.disk_level);
        let disk = if self.disk.is_some() { self.disk_level } else { MonitorLevel::Normal };
        self.sidebar_tone = Some(crate::hosts::sidebar_tone(self.stale, self.cpu_level, disk));
        self.latency_high = !self.stale && !self.latency_text.is_empty() && self.latency >= Some(100);
        self.os_hint = os_hint(&self.os_text, &self.note);
        (self.os_logo, self.os_version) = os_cell(&self.distro_id, &self.os_short_text);
        let (key, percent) = if self.disk_level == MonitorLevel::Alert && !self.disk_text.is_empty() {
            ("ui-sidebar-disk", &self.disk_text)
        } else {
            ("ui-sidebar-cpu", &self.cpu_text)
        };
        if !percent.is_empty() {
            self.sidebar_text = i18n::tf(key, &[("percent", Arg::Str(percent.clone()))]);
        }
        self
    }
}

pub(super) fn busiest_gpu(gpus: &[HostGpu]) -> Option<&HostGpu> {
    gpus.iter().min_by_key(|g| std::cmp::Reverse(g.busy))
}

impl HostMonitor {
    pub(super) fn displayed(mut self, limits: Limits) -> Self {
        self.usage = self.usage.displayed(limits);
        self.swap_level = level_for(self.swap, limits.memory, MonitorLevel::Normal);
        for disk in &mut self.filesystems {
            disk.level = level_for(disk.permille, limits.disk, disk.level);
        }
        for gpu in &mut self.gpus {
            gpu.level = level_for(gpu.busy, 90, MonitorLevel::Normal);
        }
        if let Some(gpu) = busiest_gpu(&self.gpus) {
            self.gpu_meta = if self.gpus.len() > 1 && gpu.busy.is_some() {
                i18n::tf("ui-monitor-gpu-max", &[("value", Arg::Str(gpu.busy_text.clone()))])
            } else {
                gpu.busy_text.clone()
            };
        }
        self
    }
}

#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct StaleReading {
    pub hint: String,
    pub updated: String,
    pub stopped: String,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn stale_reading(seconds: u64) -> StaleReading {
    let (id, n) = match seconds {
        0..60 => ("ui-chart-seconds-ago", seconds),
        60..3600 => ("time-minutes-ago", seconds / 60),
        _ => ("time-hours-ago", seconds / 3600),
    };
    let age = Text::new(id).arg("n", Arg::Num(n as i64)).render(i18n::current_tag());
    let args = [("seconds", Arg::Str(seconds.to_string()))];
    StaleReading {
        hint: format!("{} · {age}", i18n::t("ui-monitor-stale")),
        updated: i18n::tf("ui-monitor-updated", &args),
        stopped: i18n::tf("ui-monitor-stopped", &args),
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn widget_title(id: &str) -> String {
    i18n::t(match id {
        "cpu" => "ui-monitor-cpu",
        "memory" => "ui-monitor-memory",
        "disk" => "ui-monitor-disks",
        "network" => "ui-monitor-network",
        "load" => "ui-monitor-load",
        "processes" => "ui-panel-processes",
        "io" => "ui-monitor-io",
        "latency" | "targets" => "ui-widgets-latency",
        "forwards" => "ui-nav-forwards",
        "swap" => "ui-monitor-swap",
        "gpu" => "ui-monitor-gpu",
        _ => "ui-nav-containers",
    })
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn missing_widget(id: &str) -> String {
    if id == "load" { i18n::t("ui-monitor-unavailable") } else { "—".into() }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum PanelState {
    Empty,
    Off,
    LocalOff,
    Waiting,
    Status,
    NeedsAgent,
    Failure,
    Live,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn panel_state(
    target: bool,
    enabled: bool,
    local_enabled: bool,
    matched: bool,
    status: Option<MonitorStatus>,
    failed: bool,
    unsupported: bool,
) -> PanelState {
    use PanelState::*;
    if !target {
        return Empty;
    }
    if !enabled {
        return Off;
    }
    if !local_enabled {
        return LocalOff;
    }
    if !matched {
        return Waiting;
    }
    match status {
        None => Waiting,
        Some(MonitorStatus::NeedsAgent) => NeedsAgent,
        _ if failed => Failure,
        Some(MonitorStatus::Starting) if !unsupported => Waiting,
        Some(MonitorStatus::Starting | MonitorStatus::Paused | MonitorStatus::Unsupported) => Status,
        _ => Live,
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn show_agent(panel: PanelState, state: MonitorAgentState, failed: bool) -> bool {
    !matches!(panel, PanelState::Off | PanelState::LocalOff | PanelState::Empty | PanelState::NeedsAgent)
        && (state != MonitorAgentState::Running || failed)
        && (panel == PanelState::Live || state != MonitorAgentState::Unsupported)
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn show_system_agent(state: MonitorAgentState, failed: bool) -> bool {
    state == MonitorAgentState::Removing || state == MonitorAgentState::Running && !failed
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum MonitorAction {
    Install,
    Reinstall,
    Authorize,
    Uninstall,
    Retry,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn agent_actions(state: MonitorAgentState, failed: bool) -> Vec<MonitorAction> {
    use MonitorAction::*;
    use MonitorAgentState::*;
    match state {
        Absent => vec![Install],
        Stopped => vec![Reinstall],
        Denied => vec![Authorize],
        Running => vec![Uninstall],
        Blocked => vec![Retry],
        Upgrading if failed => vec![Retry, Uninstall],
        _ => vec![],
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn monitor_sections(items: &[MonitorWidget]) -> Vec<DetailSection> {
    let mut rows: Vec<_> = items
        .iter()
        .map(|w| DetailSection {
            id: w.id.clone(),
            collapsed: false,
        })
        .collect();
    let at = ["memory", "cpu"]
        .iter()
        .find_map(|key| items.iter().position(|v| v.id == *key))
        .map_or(0, |i| i + 1);
    rows.insert(
        at,
        DetailSection {
            id: "gpu".into(),
            collapsed: true,
        },
    );
    let after_network = rows.iter().position(|row| row.id == "network").map_or(rows.len(), |i| i + 1);
    rows.insert(
        after_network,
        DetailSection {
            id: "targets".into(),
            collapsed: true,
        },
    );
    rows.push(DetailSection {
        id: "containers".into(),
        collapsed: true,
    });
    rows
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn hidden_sections(local: bool, gpus: bool, same_host: bool, status: ProcessesStatus, has_rows: bool) -> Vec<String> {
    let mut hidden = Vec::new();
    if !same_host || !has_rows || !matches!(status, ProcessesStatus::Live | ProcessesStatus::Stale) {
        hidden.push("processes".into())
    }
    if !gpus {
        hidden.push("gpu".into())
    }
    if local {
        hidden.extend(["targets", "containers"].map(String::from))
    }
    hidden
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn monitor_action_label(action: MonitorAction) -> String {
    use MonitorAction::*;
    match action {
        Install => "ui-manage-install",
        Reinstall => "monitor-agent-reinstall",
        Authorize => "monitor-agent-authorize",
        Retry => "monitor-agent-retry",
        Uninstall => "ui-agent-uninstall",
    }
    .into()
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn agent_busy(state: MonitorAgentState, failed: bool) -> bool {
    use MonitorAgentState::*;
    matches!(state, Installing | Removing) || state == Upgrading && !failed
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct UninstallPrompt {
    pub title: String,
    pub message: String,
    pub action: String,
    #[cfg_attr(feature="uniffi",uniffi(default=None))]
    pub warning: Option<String>,
    /// The heading of `stops`, which are the port forwards that go with the agent.
    #[cfg_attr(feature="uniffi",uniffi(default=None))]
    pub stops_title: Option<String>,
    #[cfg_attr(feature="uniffi",uniffi(default=[]))]
    pub stops: Vec<crate::tunnels::HostForwardLine>,
    /// The heading of `keeps`, which are the port forwards that go on without the agent.
    #[cfg_attr(feature="uniffi",uniffi(default=None))]
    pub keeps_title: Option<String>,
    #[cfg_attr(feature="uniffi",uniffi(default=[]))]
    pub keeps: Vec<crate::tunnels::HostForwardLine>,
    /// Offers to remove the OpenSSH server as well. Off until chosen.
    #[cfg_attr(feature="uniffi",uniffi(default=None))]
    pub openssh: Option<OpensshOption>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct OpensshOption {
    pub label: String,
    pub note: String,
}
