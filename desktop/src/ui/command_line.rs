//! Mirrors ManageCommand in ManagePage.swift: a command to run, or with `output_text` what one said. Small monospaced text uses a 15 px line height.
use super::*;
pub fn command_line(id: impl Into<ElementId>, command: impl Into<SharedString>, theme: &Theme) -> gpui_kit::Div {
    copied(id.into(), command.into(), "ui-copy-command", theme)
}
pub(crate) fn command_below(id: impl Into<ElementId>, command: impl Into<SharedString>, note: String, theme: &Theme) -> gpui_kit::Div {
    let (id, command, m) = (id.into(), command.into(), &theme.metrics);
    div()
        .flex()
        .flex_col()
        .gap(px(m.spacing[1]))
        .child(
            div()
                .debug_selector(|| "command-preview".into())
                .w_full()
                .px(px(m.spacing[2]))
                .py(px(m.spacing[1]))
                .rounded(px(m.radius))
                .bg(theme.color(Background))
                .font_family(theme.terminal_family.clone())
                .text_size(px(m.caption))
                .line_height(px(m.h20))
                .text_color(theme.color(TextEmphasis))
                .child(base::SelectableText::new((id.clone(), "command"), command.clone())),
        )
        .child(
            hstack(m.spacing[1])
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(m.caption))
                        .text_color(theme.color(TextTertiary))
                        .child(note),
                )
                .child(
                    button(rokan_app::i18n::t("ui-copy-command"), ButtonKind::Secondary, ControlSize::Compact)
                        .id(id)
                        .icon(Glyph::Copy)
                        .on_click(move |_, _, cx| super::clipboard::copy(command.to_string(), cx))
                        .build(theme)
                        .initial(),
                ),
        )
}
pub fn output_text(id: impl Into<ElementId>, output: impl Into<SharedString>, theme: &Theme) -> gpui_kit::Div {
    copied(id.into(), output.into(), "ui-site-copy", theme)
}
fn copied(id: ElementId, command: SharedString, copy: &str, theme: &Theme) -> gpui_kit::Div {
    let m = &theme.metrics;
    div()
        .flex()
        .items_start()
        .gap(px(m.spacing[1]))
        .bg(theme.color(Field))
        .w_full()
        .rounded(px(m.radius))
        .pl(px(m.spacing[2]))
        .pr(px(m.spacing[0]))
        .py(px(m.spacing[1]))
        .child(
            scroll(
                (id.clone(), "preview"),
                div().debug_selector(|| "command-preview".into()).max_h(px(m.h32 * 3.)),
                ScrollAxis::Vertical,
            )
            .flex_1()
            .min_w_0()
            .font_family(theme.terminal_family.clone())
            .text_size(px(m.caption))
            .line_height(px(15. * m.scale))
            .child(base::SelectableText::new((id.clone(), "command"), command.clone())),
        )
        .child(
            icon_button(rokan_app::i18n::t(copy), Glyph::Copy, IconButtonSize::Inline)
                .id(id)
                .look(IconLook::Bare)
                .on_click(move |_, _, cx| super::clipboard::copy(command.to_string(), cx))
                .build(theme),
        )
}
