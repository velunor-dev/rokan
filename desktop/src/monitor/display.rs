//! Mirrors RokanViews/Monitor/MonitorDisplay.swift. Never pair a new target with a previous host.
//! A Windows host that needs the agent has the whole sentence for that in its note, which is also its status.
use super::*;

pub use rokan_app::monitor::PanelState as State;

pub fn state(target: Option<&str>, enabled: bool, local_enabled: bool, host: Option<&HostMonitor>) -> State {
    panel_state(
        target.is_some(),
        enabled,
        local_enabled,
        host.is_some_and(|h| Some(h.usage.connection.as_str()) == target),
        host.map(|h| h.usage.status),
        host.is_some_and(|h| h.items.iter().any(|i| i.id == "host")),
        host.is_some_and(unsupported),
    )
}
pub fn unsupported(h: &HostMonitor) -> bool {
    h.agent.as_ref().is_some_and(|a| a.state == MonitorAgentState::Unsupported)
}
pub fn shown(value: &str) -> &str {
    if value.is_empty() { "—" } else { value }
}

pub fn ink(level: MonitorLevel) -> ThemeColorName {
    match level {
        MonitorLevel::Normal => ChartBlue,
        MonitorLevel::High => StatusWarn,
        MonitorLevel::Alert => StatusAlert,
    }
}
pub fn stale(id: &str, item: &MonitorItem, theme: &Theme) -> Option<impl IntoElement + use<>> {
    (item.failed_at.is_none() && item.stale_seconds > 0).then(|| {
        let stale = stale_reading(item.stale_seconds);
        let id = format!("stale-{id}");
        ui::tooltip(
            id.clone(),
            stale.hint,
            div()
                .text_color(theme.color(StatusWarn))
                .text_size(px(theme.metrics.caption))
                .child(stale.updated),
            theme,
        )
        .debug_selector(move || id)
    })
}

pub fn usage(title: &str, value: &str, n: Option<u16>, level: MonitorLevel, stale: bool, theme: &Theme) -> Div {
    let m = &theme.metrics;
    let ink = ink(level);
    div()
        .relative()
        .flex_none()
        .h(px(m.h24))
        .flex()
        .items_center()
        .px(px(m.spacing[2]))
        .gap(px(m.spacing[1]))
        .text_size(px(m.caption))
        .font_features(ui::numeric())
        .when(stale, |e| e.opacity(0.55))
        .when_some(n, |e, n| {
            e.child(
                div()
                    .absolute()
                    .left_0()
                    .top(px(m.scale))
                    .bottom(px(m.scale))
                    .w(gpui_kit::relative(n as f32 / 1000.))
                    .bg(theme.color(if stale { TextTertiary } else { ink }).opacity(0.12)),
            )
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_ellipsis_middle()
                .text_color(theme.color(TextSecondary))
                .child(title.to_owned()),
        )
        .when(level != MonitorLevel::Normal, |e| e.text_color(theme.color(ink)))
        .child(shown(value).to_owned())
}

pub fn message(state: State, host: Option<&HostMonitor>, s: &Store, cx: &App) -> Div {
    let theme = s.theme();
    let m = &theme.metrics;
    let mut body = div().p(px(m.spacing[2])).text_color(theme.color(TextSecondary));
    match state {
        State::Empty => body.child(t("ui-monitor-none")),
        State::Off => body.child(t("ui-monitor-off")),
        State::LocalOff => body.child(t("ui-monitor-local-off")).child(div().child(t("ui-monitor-local-off-hint"))),
        State::Waiting => div()
            .child(usage(&t("ui-monitor-cpu"), "—", None, MonitorLevel::Normal, false, theme))
            .child(
                div().relative().child(grid::Plot::cpu(0, &[]).draw(96., theme, false)).child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(m.caption))
                        .text_color(theme.color(TextTertiary))
                        .child(t("ui-monitor-fetching")),
                ),
            )
            .child(usage(&t("ui-monitor-memory"), "—", None, MonitorLevel::Normal, false, theme))
            .child(usage(&t("ui-monitor-swap"), "—", None, MonitorLevel::Normal, false, theme)),
        State::Status | State::NeedsAgent | State::Failure => {
            let h = host.unwrap();
            if state == State::NeedsAgent {
                if let Some(a) = h.agent.as_ref().filter(|a| a.state != MonitorAgentState::Absent) {
                    return agent::controls(&h.usage.connection, a, s, cx);
                }
                if let Some((_, msg)) = s.features.monitor.read(cx).error.as_ref().filter(|(id, _)| *id == h.usage.connection) {
                    body = body.child(ui::error_text("monitor-agent-error", msg.clone(), theme));
                }
            }
            if let Some(item) = h.items.iter().find(|i| i.id == "host" && state == State::Failure) {
                body = body.child(failure(h, item, s, cx));
            } else {
                body = body.child(h.text.status.clone())
            }
            if unsupported(h) {
                body = body.child(div().child(h.agent.as_ref().unwrap().text.clone()))
            }
            if state == State::Status && h.usage.status == MonitorStatus::Unsupported && !unsupported(h) {
                let connection = h.usage.connection.clone();
                let model = s.core().monitor();
                body = body.child(
                    ui::button(t("ui-retry"), ui::ButtonKind::Secondary, ui::ControlSize::Compact)
                        .id("monitor-retry-host")
                        .on_click(move |_, _, _| model.retry_for(MonitorSlot::Dock, "host".into(), connection.clone()))
                        .build(theme),
                );
            }
            if state == State::NeedsAgent {
                let connection = h.usage.connection.clone();
                body = body
                    .children(
                        h.agent
                            .as_ref()
                            .and_then(|a| a.purpose.clone())
                            .map(|purpose| div().debug_selector(|| "monitor-needs-agent-detail".into()).child(purpose)),
                    )
                    .when_some(h.agent.as_ref().filter(|a| a.failed), |e, a| {
                        e.child(ui::error_text("monitor-agent-note", a.note.clone(), theme))
                    })
                    .children(
                        h.agent
                            .as_ref()
                            .and_then(|a| a.detail.clone())
                            .map(|detail| div().text_size(px(m.caption)).child(detail)),
                    )
                    .child(
                        ui::button(t("ui-manage-install"), ui::ButtonKind::Secondary, ui::ControlSize::Regular)
                            .id("monitor-agent-install")
                            .on_click(move |_, w, cx| {
                                w.dispatch_action(
                                    Box::new(crate::shortcuts::InstallAgent {
                                        connection: connection.clone(),
                                    }),
                                    cx,
                                )
                            })
                            .build(theme),
                    )
            }
            body
        }
        State::Live => unreachable!(),
    }
}

pub fn failure(h: &HostMonitor, item: &MonitorItem, s: &Store, cx: &App) -> Div {
    let theme = s.theme();
    let connection = h.usage.connection.clone();
    let monitor = s.core().monitor();
    let partial = connection != monitor.local_id() && item.id != "host" && h.items.iter().any(|i| i.failed_at.is_none());
    let key = item.id.clone();
    let retry = ui::button(t("ui-retry"), ui::ButtonKind::Secondary, ui::ControlSize::Compact)
        .id(gpui_kit::SharedString::from(format!("monitor-retry-{key}")))
        .disabled(item.updating)
        .icon(Glyph::ArrowClockwise)
        .on_click(move |_, _, _| monitor.retry_for(MonitorSlot::Dock, key.clone(), connection.clone()))
        .build(theme);
    div()
        .text_size(px(theme.metrics.caption))
        .p(px(theme.metrics.spacing[2]))
        .text_color(theme.color(TextSecondary))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(ui::warning_text(format!("monitor-unavailable-{}", item.id), t("ui-monitor-unavailable"), theme))
                .when_some(item.failed_at, |e, ms| {
                    let secs = (ms / 1000) as i64;
                    e.child(rokan_app::format::day_time(secs, true, Some(secs)))
                })
                .child(retry),
        )
        .child(div().child(item.reason.clone()))
        .when(partial, |e| e.child(div().child(t("ui-monitor-partial"))))
        .when(!item.detail.is_empty(), |e| {
            let model = s.features.monitor.clone();
            let open = model.read(cx).expanded.contains(&item.id);
            let id = item.id.clone();
            let key = if item.detail.starts_with("/proc/") || item.detail == "df" {
                "ui-monitor-source"
            } else {
                "ui-monitor-error"
            };
            e.child(
                ui::button(t(key), ui::ButtonKind::Text, ui::ControlSize::Compact)
                    .expanded(open)
                    .id(format!("monitor-detail-{id}"))
                    .on_click(move |_, _, cx| {
                        model.update(cx, |s, cx| {
                            if !s.expanded.remove(&id) {
                                s.expanded.insert(id.clone());
                            }
                            cx.notify()
                        })
                    })
                    .build(theme),
            )
            .when(open, |e| e.child(div().child(item.detail.clone())))
        })
}
