use super::*;
pub fn sheet_header(title: impl Into<SharedString>, subtitle: Option<SharedString>, t: &Theme) -> gpui_kit::Div {
    let m = &t.metrics;
    div()
        .flex()
        .items_center()
        .gap(px(m.spacing[2]))
        .pl(px(m.spacing[4]))
        .pr(px(m.spacing[2]))
        .h(px(m.h56))
        .child(
            div()
                .id("heading")
                .role(gpui_kit::Role::Heading)
                .text_size(px(m.dialog_title))
                .font_weight(SEMIBOLD)
                .text_color(t.color(TextEmphasis))
                .min_w_0()
                .child(clipped("sheet-title", title, t)),
        )
        .when_some(subtitle, |e, text| {
            e.child(
                div()
                    .debug_selector(|| "sheet-subtitle".into())
                    .text_size(px(m.caption))
                    .text_color(t.color(TextTertiary))
                    .child(text),
            )
        })
        .child(div().flex_1())
}
