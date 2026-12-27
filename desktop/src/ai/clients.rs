//! Mirrors RokanViews/Ai/AiClients.swift. Only the explicit directory action
//! opens a picker. The default skill destination belongs to the backend.
use super::*;
use crate::settings::controls::{group, row};
fn choose(model: Arc<AiModel>, w: &mut Window, cx: &mut App) {
    let ticket = model.state().presentation;
    let picker = cx.prompt_for_paths(gpui_kit::PathPromptOptions {
        files: false,
        directories: true,
        multiple: false,
        prompt: None,
    });
    w.spawn(cx, async move |cx| {
        let paths = picker.await;
        if !model.presented(ticket) {
            return;
        }
        match paths {
            Ok(Ok(Some(mut paths))) => {
                if let Some(path) = paths.pop() {
                    let _ = cx.update(|w, cx| {
                        prompt::ask(
                            AiQuestion::InstallSkill {
                                dir: Some(path.to_string_lossy().into_owned()),
                            },
                            w,
                            cx,
                        )
                        .detach()
                    });
                }
            }
            Ok(Err(e)) => model.set_error(Some(e.to_string())),
            _ => {}
        }
    })
    .detach()
}
pub fn page(store: &Entity<Store>, w: &Window, cx: &App) -> Div {
    let s = store.read(cx);
    let ai = s.features.ai.read(cx);
    let model = ai.model.clone();
    let picker = model.clone();
    let state = &ai.state;
    let theme = s.theme();
    let m = &theme.metrics;
    let url = ai.servers.mcp_address.clone();
    let mcp = group(
        div(),
        "ui-ai-mcp",
        [
            div()
                .flex()
                .items_center()
                .min_h(px(m.h56))
                .px(px(m.spacing[3]))
                .gap(px(m.spacing[3]))
                .child(
                    div().flex_1().child(div().font_weight(ui::MEDIUM).child(url.clone())).child(
                        div()
                            .text_color(theme.color(TextSecondary))
                            .text_size(px(m.caption))
                            .child(t("ui-ai-setup-mcp")),
                    ),
                )
                .child(
                    ui::icon_button(t("ui-menu-copy"), Glyph::Copy, ui::IconButtonSize::Inline)
                        .on_click(move |_, _, cx| copy(url.clone(), cx))
                        .build(theme),
                ),
            row(div(), "ui-ai-key", None, None, theme).child(keys::new_key(store.clone()).build(theme)),
        ],
        w,
        theme,
    );
    let install = button(
        "ai-install-cli",
        if state.cli == Some(InstallResult::Installed) {
            "ui-ai-installed"
        } else {
            "ui-ai-install-cli"
        },
    )
    .disabled(state.installing)
    .on_click(move |_, _, cx| run(model.install(), cx))
    .build(theme);
    let setup = Some(t("ui-ai-setup-cli"));
    let mut rows = vec![if cfg!(target_os = "linux") {
        let path = rokan_app::ai::packaged_cli().map_or_else(|| "—".into(), |path| path.display().to_string());
        row(div().debug_selector(|| "ai-cli-path".into()), "ui-ai-cli-tool", setup, None, theme)
            .child(div().text_color(theme.color(TextSecondary)).text_size(px(m.caption)).child(path))
    } else {
        row(div(), "ui-ai-install-cli", setup, None, theme).child(install)
    }];
    if let Some(InstallResult::NeedsAdmin { command }) = &state.cli {
        let value = command.clone();
        rows.push(
            row(div(), "ui-ai-admin", Some(command.clone()), None, theme).child(
                button("ai-copy-admin", "ui-menu-copy")
                    .on_click(move |_, _, cx| copy(value.clone(), cx))
                    .build(theme),
            ),
        );
    }
    rows.push(
        row(
            div(),
            "ui-ai-install-skill",
            Some(state.skill.clone().unwrap_or_else(|| t("ui-ai-skill"))),
            None,
            theme,
        )
        .child(
            button("ai-install-skill", "ui-ai-install-skill")
                .disabled(state.installing)
                .on_click(|_, w, cx| prompt::ask(AiQuestion::InstallSkill { dir: None }, w, cx).detach())
                .build(theme),
        )
        .child(
            ui::button(t("ui-ai-install-other"), ui::ButtonKind::Text, Regular)
                .disabled(state.installing)
                .on_click(move |_, w, cx| choose(picker.clone(), w, cx))
                .build(theme),
        ),
    );
    div().debug_selector(|| "ai-clients".into()).size_full().child(ui::scroll(
        "ai-client-scroll",
        div().size_full().p(px(m.spacing[5])).child(
            div()
                .max_w(px(m.spacing[6] * 25.))
                .flex()
                .flex_col()
                .gap(px(m.spacing[4]))
                .child(div().font_weight(ui::SEMIBOLD).text_size(px(m.dialog_title)).child(t("ui-ai-clients")))
                .child(mcp)
                .child(group(div(), "ui-ai-cli", rows, w, theme)),
        ),
        ui::ScrollAxis::Vertical,
    ))
}
