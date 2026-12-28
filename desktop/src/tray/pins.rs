//! PinPanel.swift uses a distinct monitor slot so opening a pin never retargets the dock.
//! GPUI rasterizes an SVG image at SMOOTH_SVG_SCALE_FACTOR times its declared size whatever the
//! window scale, so previews declare their device size over that factor to draw pixel for pixel.
use super::panel::{dot, row, separator, title};
use super::*;
use icons::Image;
use rokan_app::{
    monitor::{HostUsage, MonitorLevel, MonitorStatus},
    pins::{PinMetric, PinRow, PinState, PinStyle, PinsSnapshot},
};

pub(crate) fn metric(m: PinMetric) -> &'static str {
    match m {
        PinMetric::Cpu => "ui-monitor-cpu",
        PinMetric::Memory => "ui-monitor-memory",
        PinMetric::Disk => "ui-pin-disk",
    }
}
pub(crate) fn status(s: PinState) -> &'static str {
    match s {
        PinState::Live => "ui-host-status-connected",
        PinState::Connecting => "ui-pin-connecting",
        PinState::Reconnecting => "ui-tray-reconnecting",
        PinState::NeedsTrust => "ui-pin-needs-trust",
        PinState::Failed => "ui-failed",
    }
}
pub(crate) fn sample(m: PinMetric, u: Option<&HostUsage>) -> (Option<u16>, bool) {
    let Some(u) = u.filter(|u| matches!(u.status, MonitorStatus::Live | MonitorStatus::Slow)) else {
        return (None, false);
    };
    let (n, l) = match m {
        PinMetric::Cpu => (u.cpu, u.cpu_level),
        PinMetric::Memory => (u.memory, u.memory_level),
        PinMetric::Disk => (u.disk, u.disk_level),
    };
    (n, n.is_some() && l == MonitorLevel::Alert)
}
#[cfg(any(not(target_os = "macos"), test))]
pub(crate) fn caption(mut text: String, state: PinState, samples: impl IntoIterator<Item = (PinMetric, Option<u16>)>) -> String {
    use std::fmt::Write as _;
    if state != PinState::Live {
        let _ = write!(text, " · {}", t(status(state)));
    }
    for (m, n) in samples {
        let _ = write!(text, " · {} {}", t(metric(m)), n.map_or_else(|| "–".into(), rokan_app::format::percent));
    }
    text
}
pub(crate) fn image(style: PinStyle, metrics: &[PinMetric], live: bool, usage: Option<&HostUsage>) -> Image {
    let mut samples = [(None, false); 3];
    if live {
        for (slot, &m) in samples.iter_mut().zip(metrics) {
            *slot = sample(m, usage)
        }
    }
    Image::pin(style, live, &samples[..metrics.len()])
}

pub(crate) fn preview(store: &Store, pins: &PinsSnapshot, style: PinStyle, count: usize, w: &Window, cx: &App) -> Div {
    let theme = store.theme();
    let m = &theme.metrics;
    let side = icons::SIDE * m.scale;
    let mut bar = div().flex().items_center().gap(px(m.spacing[2])).text_size(px(m.caption));
    let usage = &store.features.monitor.read(cx).usage;
    let light = theme.color(PanelRaised).l > 0.5;
    let icon = |key: Image, side: f32| {
        let raster = (side * w.scale_factor()).round() / gpui_kit::SMOOTH_SVG_SCALE_FACTOR;
        let svg = key.themed(theme).svg(light, raster);
        gpui_kit::img(std::sync::Arc::new(gpui_kit::Image::from_bytes(gpui_kit::ImageFormat::Svg, svg.into_bytes()))).size(px(side))
    };
    if pins.rows.is_empty() {
        bar = bar.child(t("ui-pin-example"))
    }
    let mut zoom = None;
    for index in 0..if pins.rows.is_empty() { 2 } else { pins.rows.len().min(count) } {
        let key = if let Some(r) = pins.rows.get(index) {
            image(style, &pins.metrics, r.state == PinState::Live, usage.get(&r.connection))
        } else {
            let values = [[240, 650, 480], [510, 840, 320]][index];
            let samples = pins.metrics.iter().map(|m| (Some(values[*m as usize]), false)).collect::<Vec<_>>();
            Image::pin(style, true, &samples)
        };
        bar = bar.child(icon(key, side));
        if count == 2 && index == 0 {
            zoom = Some(key);
        }
    }
    if let Some(key) = zoom {
        let mut description = match style {
            PinStyle::Bars => t("ui-pin-left-right"),
            PinStyle::Rings => t("ui-pin-outer-inner"),
            PinStyle::Number => t(metric(pins.metrics[0])),
        };
        if style != PinStyle::Number {
            for &m in &pins.metrics {
                description.push_str(" · ");
                description.push_str(&t(metric(m)));
            }
        }
        return div()
            .flex()
            .items_center()
            .gap(px(m.spacing[4]))
            .child(bar.bg(theme.color(PanelRaised)).rounded(px(m.radius)).px(px(m.spacing[1])).h(px(m.h24)))
            .child(icon(key, side * 3.))
            .child(
                div()
                    .text_size(px(m.caption))
                    .text_color(theme.color(TextTertiary))
                    .child(div().child(t("ui-pin-zoom")))
                    .child(div().child(description)),
            );
    }
    bar
}

impl Panel {
    pub(super) fn pin_panel(&self, r: PinRow, cx: &Context<Self>) -> Div {
        let store = self.store.read(cx);
        let theme = store.theme();
        let m = &theme.metrics;
        let live = r.state == PinState::Live;
        let color = match r.state {
            PinState::Live => StatusOk,
            PinState::Failed | PinState::NeedsTrust => StatusAlert,
            _ => StatusWarn,
        };
        let id = r.connection.clone();
        let mut detail = store.core().monitor().detail(MonitorSlot::Pin, None);
        let host = detail
            .host
            .filter(|h| live && h.usage.connection == r.connection && matches!(h.usage.status, MonitorStatus::Live | MonitorStatus::Slow));
        let body = div()
            .flex()
            .flex_col()
            .min_h_0()
            .debug_selector(|| "pin-panel".into())
            .child(
                row(theme, m.h40)
                    .child(dot(color, theme))
                    .child(title(r.name).font_weight(FontWeight::BOLD))
                    .child(
                        div()
                            .truncate()
                            .text_size(px(m.caption))
                            .font_family(theme.terminal_family.clone())
                            .text_color(theme.color(TextSecondary))
                            .child(r.address),
                    ),
            )
            .child(separator(theme));
        let mut details = ui::scroll("pin-sections", div().min_h_0(), ui::ScrollAxis::Vertical);
        if !live {
            let reason = r.reason.unwrap_or_else(|| t(status(r.state)));
            details = details.child(
                row(theme, m.h32)
                    .child(title(reason))
                    .when(matches!(r.state, PinState::NeedsTrust | PinState::Failed), |e| {
                        e.child(
                            ui::button(t("ui-retry"), ButtonKind::Secondary, ControlSize::Compact)
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    if s.allowed(cx) {
                                        s.store.read(cx).core().background().retry(id.clone())
                                    }
                                }))
                                .build(theme),
                        )
                    }),
            );
        }
        for key in [PinMetric::Cpu, PinMetric::Memory, PinMetric::Disk] {
            let mut name = t(metric(key));
            let (raw, value, level) = if let Some(h) = &host {
                let u = &h.usage;
                match key {
                    PinMetric::Cpu => (u.cpu, &u.cpu_text, u.cpu_reading_level),
                    PinMetric::Memory => (u.memory, &h.text.memory, u.memory_reading_level),
                    PinMetric::Disk => {
                        let disk = h.filesystems.iter().max_by_key(|d| d.permille);
                        if let Some(disk) = disk {
                            name.clone_from(&disk.path)
                        }
                        (u.disk, disk.map_or(&u.disk_text, |d| &d.share_text), u.disk_reading_level)
                    }
                }
            } else {
                (None, &String::new(), MonitorLevel::Normal)
            };
            details = details.child(crate::monitor::usage(&name, if raw.is_some() { value } else { "–" }, raw, level, false, theme))
        }
        if let Some(h) = &host {
            if !self.popup {
                crate::monitor::shot::seed_points(&mut detail.delta.points);
            }
            details = details.child(crate::monitor::grid::Plot::cpu(h.at, &detail.delta.points).draw(m.h40 * 2. / m.scale, theme, false));
        }
        let rates = host.as_ref().map_or_else(|| "↓ – ↑ –".into(), |h| format!("↓ {} ↑ {}", h.text.rx, h.text.tx));
        details = details
            .child(
                row(theme, m.h28)
                    .text_size(px(m.caption))
                    .text_color(theme.color(TextSecondary))
                    .child(title(t("ui-monitor-network")))
                    .child(rates),
            )
            .child(separator(theme));
        let mut actions = div().flex().p(px(m.spacing[2])).gap(px(m.spacing[1]));
        for label in ["ui-nav-terminal", "ui-panel-files", "ui-nav-containers"] {
            if label == "ui-nav-containers" && host.as_ref().is_none_or(|h| h.containers.is_empty()) {
                continue;
            }
            let id = r.connection.clone();
            actions = actions.child(
                ui::button(t(label), ButtonKind::Secondary, ControlSize::Compact)
                    .id(label)
                    .on_click(cx.listener(move |s, _, w, cx| {
                        if !s.allowed(cx) {
                            return;
                        }
                        let core = s.store.read(cx).core().clone();
                        let id = id.clone();
                        s.dispatch(w, cx, move |w, cx| {
                            if core.state().lock.locked {
                                return;
                            }
                            match label {
                                "ui-panel-files" => {
                                    crate::shell::raise(None, w, cx);
                                    crate::files::show(&crate::shortcuts::ShowFiles { connection: id }, w, cx)
                                }
                                "ui-nav-containers" => {
                                    core.containers().watch_target(id, None, true);
                                    crate::shell::raise(Some(AppPage::Containers), w, cx)
                                }
                                _ => {
                                    if !core.focus_host(id.clone()) {
                                        core.sessions().connect(id);
                                    }
                                    crate::shell::raise(Some(AppPage::Terminal), w, cx)
                                }
                            }
                        })
                    }))
                    .build(theme)
                    .flex_1(),
            )
        }
        body.child(
            details
                .child(actions)
                .when_some(self.error.clone(), |e, msg| e.child(ui::error_text("pin-error", msg, theme))),
        )
        .child(separator(theme))
        .child(
            row(theme, m.h28)
                .justify_between()
                .child(
                    ui::button(t("ui-pin-unpin"), ButtonKind::Text, ControlSize::Compact)
                        .disabled(!self.pending.is_empty())
                        .on_click(cx.listener(move |s, _, _, cx| {
                            let pins = s.store.read(cx).core().pins();
                            let id = r.connection.clone();
                            s.run("unpin".into(), true, async move { pins.unpin(id).await }, cx)
                        }))
                        .build(theme),
                )
                .child(
                    ui::button(t("ui-tray-open"), ButtonKind::Text, ControlSize::Compact)
                        .on_click(cx.listener(|s, _, w, cx| s.open(None, w, cx)))
                        .build(theme),
                ),
        )
    }
}

#[test]
fn caption_rounds_like_the_panel() {
    let (cpu, memory, disk) = (t(metric(PinMetric::Cpu)), t(metric(PinMetric::Memory)), t(metric(PinMetric::Disk)));
    let samples = [(PinMetric::Cpu, Some(145)), (PinMetric::Memory, Some(345)), (PinMetric::Disk, Some(995))];
    assert_eq!(
        caption("web".into(), PinState::Live, samples),
        format!("web · {cpu} 15% · {memory} 35% · {disk} 100%")
    );
    let offline = format!("web · {} · {cpu} –", t(status(PinState::Failed)));
    assert_eq!(caption("web".into(), PinState::Failed, [(PinMetric::Cpu, None)]), offline);
}
