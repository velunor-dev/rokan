//! Mirrors RokanViews/Settings/MonitorSection.swift. A zero limit disables that alert.
use super::*;
use crate::settings::{Section, SettingsView};
use rokan_app::{i18n::label_count, settings::DESKTOP_REFRESH_SECONDS};

pub const SECTION: Section = Section {
    id: "settings-monitor",
    title: "ui-settings-monitor",
    view: section,
};
fn section(view: &mut SettingsView, w: &mut Window, cx: &mut Context<SettingsView>) -> Div {
    let s = view.store.read(cx);
    let summary = &s.features.monitor.read(cx).summary;
    let limits = &summary.limits;
    let enabled = view.toggle("ui-monitor-enabled", summary.enabled, cx, |s, on, cx| {
        let model = s.store.read(cx).core().monitor();
        s.pick("ui-monitor-enabled", on, cx, async move |_, v| model.set_enabled(v).await);
    });
    let local = view.toggle("ui-monitor-local", s.core().settings().monitor_local(), cx, |s, on, cx| {
        s.pick("ui-monitor-local", on, cx, async |m, v| m.set_monitor_local(v).await);
    });
    let cert = view.toggle("ui-cert-notice", s.settings().cert_notice, cx, |s, on, cx| {
        s.pick("ui-cert-notice", on, cx, async |m, v| m.set_cert_notice(v).await);
    });
    let seconds = view.pending("ui-desktop-refresh").copied().unwrap_or(s.settings().desktop_refresh_seconds);
    let refresh = ui::dropdown(
        t("ui-desktop-refresh"),
        DESKTOP_REFRESH_SECONDS
            .map(|n| ui::Choice::new(label_count("ui-container-duration-second".into(), n)))
            .into(),
        DESKTOP_REFRESH_SECONDS.iter().position(|n| *n == seconds).unwrap_or_default(),
        s.theme(),
        cx.listener(|s, i: &usize, _, cx| {
            s.pick("ui-desktop-refresh", DESKTOP_REFRESH_SECONDS[*i], cx, async |m, v| {
                m.set_desktop_refresh_seconds(v).await
            })
        }),
    );
    let rows = [
        ("ui-monitor-cpu-limit", MonitorMetric::Cpu, limits.cpu),
        ("ui-monitor-memory-limit", MonitorMetric::Memory, limits.memory),
        ("ui-monitor-disk-limit", MonitorMetric::Disk, limits.disk),
    ]
    .map(|(id, metric, saved)| {
        let control = view.number_stepper(id, saved, rokan_app::settings::NumberSetting::AlertLimit, true, cx, move |s, n, cx| {
            let model = s.store.read(cx).core().monitor();
            s.pick(id, n, cx, async move |_, value| model.set_limit(metric, value).await)
        });
        div().child(ui::tooltip(id, t("ui-tip-limit"), view.row(id, None, control, cx), s.theme()))
    });
    view.groups(cx)
        .child(view.group(
            "ui-monitor-collection",
            [
                view.row("ui-monitor-enabled", Some(t("ui-monitor-enabled-hint")), enabled, cx),
                view.row("ui-monitor-local", Some(t("ui-monitor-local-hint")), local, cx),
                view.row("ui-desktop-refresh", None, refresh, cx),
                view.row("ui-cert-notice", Some(t("ui-cert-notice-hint")), cert, cx),
            ],
            w,
            cx,
        ))
        .child(view.group("ui-monitor-limits", rows, w, cx))
        .child(
            div()
                .text_color(s.theme().color(TextTertiary))
                .text_size(px(s.theme().metrics.caption))
                .child(t("ui-monitor-limit-hint")),
        )
}
