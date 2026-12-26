//! Mirrors RokanViews/Overview/HostCells.swift, HostInspector.swift, Sidebar.swift and PaneHeader.swift.
//! The state that stands in place of usage that is not current covers only neighbouring bars. A bar behind another column
//! is not covered, so `usage` leaves it empty. Windows reports no load, so `load` can be `None`.
use super::*;
use crate::theme::ThemeColorName;
use rokan_app::{
    hosts::HostRow,
    sessions::{SessionTarget, SessionView},
};

const BARS: [&str; 3] = ["cpu", "memory", "disk"];

pub(super) struct Reading<'a> {
    text: &'a str,
    n: Option<u16>,
    pub level: MonitorLevel,
    pub stale: bool,
}
pub(super) fn reading<'a>(u: &'a HostUsage, column: &str) -> Reading<'a> {
    use MonitorLevel::*;
    let (text, n, reported) = match column {
        "cpu" => (&u.cpu_text, u.cpu, u.cpu_reading_level),
        "memory" => (&u.memory_text, u.memory, u.memory_reading_level),
        "disk" => (&u.disk_text, u.disk, u.disk_reading_level),
        "network" => (&u.network_text, None, Normal),
        "load" => (&u.load_text, None, Normal),
        "os" => (&u.os_short_text, None, Normal),
        "kernel" => (&u.kernel_text, None, Normal),
        "latency" => (&u.latency_text, None, if u.latency_high { High } else { Normal }),
        _ => (&u.uptime_text, None, Normal),
    };
    Reading {
        text: display::shown(text),
        n,
        level: reported,
        stale: u.stale && !matches!(column, "os" | "kernel"),
    }
}
pub(crate) fn ink(level: MonitorLevel, stale: bool) -> ThemeColorName {
    match level {
        _ if stale => TextTertiary,
        MonitorLevel::Alert => TextAlert,
        MonitorLevel::High => StatusWarn,
        MonitorLevel::Normal => Text,
    }
}
pub(super) fn usage<'a>(row: &HostRow, column: &str, s: &Store, cx: &'a App) -> Option<&'a HostUsage> {
    let usage = s.features.monitor.read(cx).usage.get(&row.id)?;
    (!BARS.contains(&column) || usage.current(&row.status)).then_some(usage)
}
pub fn cell(row: &HostRow, column: &str, s: &Store, _: &Window, cx: &App) -> Option<AnyElement> {
    let u = usage(row, column, s, cx)?;
    let r = reading(u, column);
    let theme = s.theme();
    let logo = u.os_logo.as_ref().filter(|_| column == "os");
    let logo = logo.and_then(|id| crate::icons::logo(id, px(theme.metrics.icon_small), theme));
    let value: &str = if logo.is_some() { &u.os_version } else { r.text };
    let text = div()
        .debug_selector(|| format!("usage-{column}"))
        .truncate()
        .text_color(theme.color(ink(r.level, r.stale)))
        .when(!r.stale && r.level == MonitorLevel::Alert, |e| e.font_weight(crate::ui::SEMIBOLD))
        .child(value.to_owned());
    if let Some(logo) = logo {
        return Some(
            div()
                .flex()
                .items_center()
                .gap(px(theme.metrics.spacing[1]))
                .child(logo)
                .child(text)
                .into_any_element(),
        );
    }
    if !BARS.contains(&column) {
        return Some(text.into_any_element());
    }
    let bar = div()
        .flex_1()
        .min_w_0()
        .max_w(px(theme.metrics.progress_width))
        .when_some(r.n, |e, n| e.child(ui::meter::bar(n as f64 / 1000., r.level, r.stale, theme)));
    Some(
        div()
            .flex()
            .w_full()
            .items_center()
            .gap(px(theme.metrics.spacing[1]))
            .justify_between()
            .child(bar)
            .child(text)
            .into_any_element(),
    )
}
pub fn cell_tooltip(row: &HostRow, column: &str, s: &Store, _: &Window, cx: &App) -> Option<String> {
    let u = usage(row, column, s, cx)?;
    if column == "os" && !u.os_hint.is_empty() {
        return Some(u.os_hint.clone());
    }
    let r = reading(u, column);
    if r.stale {
        return Some(t("ui-monitor-stale"));
    }
    if !u.note.is_empty() {
        return Some(u.note.clone());
    }
    (column == "cpu").then(|| level_hint(r.level, u.cpu_level).unwrap_or_else(|| format!("{} {}", t("ui-monitor-cpu"), r.text)))
}
pub(super) fn sidebar(u: &HostUsage, selected: bool) -> Option<(String, ThemeColorName)> {
    use rokan_app::hosts::SidebarTone;
    let color = match u.sidebar_tone {
        Some(SidebarTone::Alert) => TextAlert,
        Some(SidebarTone::High) => StatusWarn,
        Some(SidebarTone::Stale) => TextTertiary,
        _ if selected => TextSecondary,
        _ => TextTertiary,
    };
    (!u.sidebar_text.is_empty()).then(|| (u.sidebar_text.clone(), color))
}
pub fn sidebar_usage(id: &str, s: &Store, cx: &App) -> Option<(String, ThemeColorName)> {
    let u = s.features.monitor.read(cx).usage.get(id)?;
    sidebar(u, matches!(store::focused(s),Some(SessionTarget::Ssh{connection,..}) if connection==id))
}
pub fn latency(session: &SessionView, s: &Store, cx: &App) -> Option<String> {
    let SessionTarget::Ssh { connection, .. } = &session.target else {
        return None;
    };
    let text = &s.features.monitor.read(cx).usage.get(connection)?.latency_text;
    (!text.is_empty() && s.core().sessions().monitored(session.id.clone())).then(|| text.clone())
}
pub fn inspector_resources(id: &str, s: &Store, _: &Window, cx: &App) -> Option<AnyElement> {
    let m = s.features.monitor.read(cx);
    let state = display::state(Some(id), m.summary.enabled, true, m.host.as_ref());
    if state != display::State::Live {
        return Some(display::message(state, m.host.as_ref(), s, cx).into_any_element());
    }
    Some(resources(m.host.as_ref()?, s, cx).into_any_element())
}
pub(super) fn load(h: &HostMonitor) -> Option<String> {
    let load = &h.usage.load_text;
    (!load.is_empty()).then(|| format!("{} {load}", t("ui-monitor-load-minute")))
}
pub(super) fn resources(h: &HostMonitor, s: &Store, cx: &App) -> Div {
    let theme = s.theme();
    let load = load(h);
    let cpu = display::shown(&h.text.cpu);
    let cpu = load.as_ref().map_or_else(|| cpu.into(), |load| format!("{cpu} · {load}"));
    let loads = load.map(|_| tf("ui-host-load", &[("values", Arg::Str(h.text.load.clone()))]));
    let row = |key: &str, name: &str, text: &str, n, level, help: Option<String>| {
        let item = h.items.iter().find(|i| i.id == key);
        let stale = item.is_some_and(|i| i.stale_seconds > 0 || i.failed_at.is_some());
        let usage = display::usage(name, text, n, level, stale, theme);
        let usage = match help {
            Some(help) => ui::tooltip("host-load", help, usage, theme).into_any_element(),
            None => usage.into_any_element(),
        };
        div()
            .id(format!("host-{name}"))
            .flex()
            .items_center()
            .child(div().flex_1().min_w_0().child(usage))
            .children(item.and_then(|i| display::stale(key, i, theme)))
    };
    let (u, swap) = (&h.usage, &h.text.swap);
    div()
        .children(
            h.items
                .iter()
                .filter(|i| matches!(i.id.as_str(), "cpu" | "memory" | "disk") && i.failed_at.is_some())
                .map(|i| display::failure(h, i, s, cx)),
        )
        .child(row("cpu", &t("ui-monitor-cpu"), &cpu, u.cpu, u.cpu_reading_level, loads))
        .child(row("memory", &t("ui-monitor-memory"), &h.text.memory, u.memory, u.memory_reading_level, None))
        .when(!swap.is_empty(), |e| {
            e.child(row("memory", &t("ui-monitor-swap"), swap, h.swap, h.swap_level, None))
        })
        .children(
            h.filesystems
                .iter()
                .map(|d| row("disk", &d.display_name, &d.share_text, d.permille, d.level, None)),
        )
}
