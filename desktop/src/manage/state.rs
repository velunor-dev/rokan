//! Mirrors ManageState in ManagePage.swift. Agent actions share the monitor and sudo prompt.
use super::*;
use ManageStatus::*;
use rokan_app::sessions::SessionStatus;
pub(super) fn view(root: &Store, cx: &App) -> Div {
    let store = &root.features.manage;
    let s = store.read(cx);
    let state = &s.snapshot;
    let theme = root.theme();
    let m = &theme.metrics;
    let body = div()
        .size_full()
        .flex()
        .flex_col()
        .justify_center()
        .items_center()
        .gap(px(m.spacing[3]))
        .p(px(m.spacing[6]))
        .text_center()
        .text_color(theme.color(TextSecondary))
        .text_size(px(m.body));
    let heading = |body: Div, glyph, title: String| {
        body.child(icon(glyph, px(m.icon), theme.color(Icon))).child(
            div()
                .id("state-title")
                .role(gpui_kit::Role::Heading)
                .text_color(theme.color(TextEmphasis))
                .text_size(px(m.title))
                .font_weight(ui::SEMIBOLD)
                .child(title),
        )
    };
    if state.connection.is_empty() {
        let has = !s.targets.is_empty();
        let key = if has { "ui-manage-select-host" } else { "ui-manage-no-hosts" };
        return heading(body, Glyph::TerminalWindow, t(key))
            .debug_selector(move || key.into())
            .child(t(if has { "ui-manage-select-note" } else { "ui-manage-no-hosts-note" }))
            .when(!has, |e| {
                e.child(
                    div().debug_selector(|| "manage-add-host".into()).child(
                        ui::button(t("ui-manage-add"), ui::ButtonKind::Primary, ui::ControlSize::Regular)
                            .icon(Glyph::Plus)
                            .id("manage-add-host")
                            .on_click(|_, w, cx| crate::editor::open(&Default::default(), w, cx))
                            .build(theme),
                    ),
                )
            });
    }
    let Some(empty) = &state.empty else {
        return body.child(ui::spinner(theme)).child(t("ui-manage-checking"));
    };
    let host = state.connection.clone();
    let status = state.status;
    let core = root.core().clone();
    let symbol = if empty.locked {
        Glyph::Lock
    } else if status == Disconnected {
        Glyph::TerminalWindow
    } else {
        Glyph::Cpu
    };
    let id = match status {
        Disconnected => "manage-connect",
        ProbeFailed => "manage-retry",
        Unsupported => "manage-terminal",
        _ => "manage-agent",
    };
    let button = ui::button(empty.action.clone(), ui::ButtonKind::Secondary, ui::ControlSize::Regular).id(id);
    let button = if status == Unsupported { button.icon(Glyph::TerminalWindow) } else { button };
    let button = button
        .on_click(move |_, w, cx| match status {
            Disconnected => {
                core.sessions().connect(host.clone());
            }
            ProbeFailed => core.monitor().retry_for(rokan_app::monitor::MonitorSlot::Dock, "agent".into(), host.clone()),
            NotInstalled | NeedsUpdate => crate::monitor::install_agent(&crate::shortcuts::InstallAgent { connection: host.clone() }, w, cx),
            Unsupported => {
                let sessions = core.sessions();
                if let Some(session) = sessions
                    .state()
                    .sessions
                    .iter()
                    .find(|s| s.status == SessionStatus::Connected && matches!(&s.target, SessionTarget::Ssh {connection, ..} if connection == &host))
                {
                    sessions.focus(session.id.clone())
                } else {
                    sessions.connect(host.clone());
                }
                core.navigate(AppPage::Terminal)
            }
            Checking | Available => {}
        })
        .build(theme);
    heading(body, symbol, empty.title.clone())
        .when(!empty.detail.is_empty(), |e| e.child(empty.detail.clone()))
        .when_some(state.agent_error.as_ref(), |e, error| {
            e.child(ui::alert_text("manage-agent-error", error.clone(), theme))
        })
        .child(div().debug_selector(move || id.into()).child(button))
        .children(common::ManageErrorBar::view(store, theme, cx))
}
