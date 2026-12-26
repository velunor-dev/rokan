//! Mirrors AiSettings in RokanViews/Ai/AiClients.swift.
use super::*;
use crate::settings::{Section, SettingsView};
pub const SECTION: Section = Section {
    id: "settings-ai",
    title: "ui-ai-settings",
    view,
};
use rokan_app::settings::{mcp_port, mcp_switchable};
fn view(view: &mut SettingsView, w: &mut Window, cx: &mut Context<SettingsView>) -> Div {
    let store = view.store.clone();
    let feature = store.read(cx).features.ai.clone();
    let model = feature.read(cx).model.clone();
    let server = model.servers();
    let parent = cx.weak_entity();
    let input = w.use_keyed_state(("ai-port", server.mcp_port as usize), cx, |w, cx| {
        let input = ui::input_state(t("ui-ai-port"), "", false, w, cx);
        ui::fill_input(&input, server.mcp_port.to_string(), w, cx);
        let service = model.clone();
        ui::on_commit(&input, w, cx, move |_, text, _, cx| {
            let current = service.servers();
            if let Some(value) = mcp_port(&text)
                && value != current.mcp_port
            {
                run(Some(service.configure_mcp_port(value)), cx)
            }
        });
        let notify = parent.clone();
        cx.observe(&input, move |_, _, cx| {
            let _ = notify.update(cx, |_, cx| cx.notify());
        })
        .detach();
        cx.observe(&feature, move |_, _, cx| {
            let _ = parent.update(cx, |_, cx| cx.notify());
        })
        .detach();
        input
    });
    w.use_keyed_state("ai-settings-visit", cx, |_, cx| run(Some(model.reload(true)), cx));
    let input = input.read(cx);
    let theme = store.read(cx).theme();
    let m = &theme.metrics;
    let ai = feature.read(cx);
    let mut page = view.groups(cx).debug_selector(|| "ai-settings".into());
    if ai.state.paused_key_count > 0 {
        page = page.child(page::paused(ai, theme));
        let names = keys::Names::new(store.read(cx));
        for key in ai.catalog.keys.iter().filter(|r| r.paused && r.revoked_at.is_none()) {
            let id = key.id.clone();
            let enable = model.clone();
            page = page.child(
                line(theme)
                    .child(cell(format!("{} · {} · {}", key.name, tier_label(key.tier), names.summary(&key.scope))))
                    .child(
                        ui::button(t("ui-cloud-key-enable"), Secondary, Compact)
                            .id(gpui_kit::SharedString::from(key.id.clone()))
                            .disabled(ai.state.saving)
                            .on_click(move |_, _, cx| run(enable.enable_key(Some(id.clone())), cx))
                            .build(theme),
                    ),
            )
        }
    }
    let status = |listening| Some(t(if listening { "ui-ai-listening" } else { "ui-ai-stopped" }));
    let mcp = model.clone();
    let cli = model.clone();
    let draft = input.clone();
    let text = ui::input_value(input, cx);
    let state = if mcp_switchable(server.mcp_enabled, &text) {
        Normal
    } else {
        ui::ButtonState::Disabled
    };
    let toggle = ui::toggle(t("ui-ai-mcp"), server.mcp_enabled, state, theme).on_change(move |v, _, _, cx| {
        let value = mcp_port(&ui::input_value(&draft, cx)).unwrap_or_else(|| mcp.servers().mcp_port);
        run(Some(mcp.configure_mcp(v, value)), cx)
    });
    let mut field = ui::text_input(input, theme).mono(true);
    if !text.is_empty() && mcp_port(&text).is_none() {
        field = field.error(t("ui-ai-port-hint"))
    }
    let explained = |id: &'static str, help: &str, row: Div| div().child(ui::tooltip(id, t(help), row, theme));
    let rows = [
        explained("ai-mcp-tip", "ui-tip-mcp", view.row("ui-ai-mcp", status(server.mcp_listening), toggle, cx)),
        view.row(
            "ui-ai-port",
            Some(t("ui-ai-port-hint")),
            div().w(px(m.editor_nav_width)).child(field.build()),
            cx,
        ),
        explained(
            "ai-cli-tip",
            "ui-tip-cli",
            view.row(
                "ui-ai-cli",
                status(server.socket_listening),
                ui::toggle(t("ui-ai-cli"), server.cli_enabled, Normal, theme).on_change(move |v, _, _, cx| run(Some(cli.configure_cli(v)), cx)),
                cx,
            ),
        ),
        view.row(
            "ui-ai-keys",
            None,
            button("ai-open", "ui-ai-open")
                .on_click(move |_, w, cx| {
                    model.select_section(AiSection::Keys);
                    if let Some(root) = crate::sheet::root(w, cx) {
                        root.update(cx, |s, cx| s.show(Some(AppPage::Ai), w, cx))
                    }
                })
                .build(theme),
            cx,
        ),
    ];
    page.child(view.group("ui-ai-services", rows, w, cx))
        .when_some(ai.state.error.clone().or(server.last_error), |e, error| {
            e.child(ui::error_text_small("ai-settings-error", error, theme))
        })
}
