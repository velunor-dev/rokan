//! Mirrors RokanViews/Controls/ScaleCards.swift.
use super::*;
use rokan_app::i18n::{label_args, t};
pub fn scale_cards(current: u32, theme: &Theme, pick: impl Fn(&u32, &mut Window, &mut App) + 'static) -> gpui_kit::Div {
    let m = &theme.metrics;
    let pick = std::rc::Rc::new(pick);
    let mut scales = vec![90, 100, 110, current];
    scales.sort_unstable();
    scales.dedup();
    div().flex().gap(px(m.spacing[1])).children(scales.into_iter().map(|scale| {
        let pick = pick.clone();
        let percent = rokan_app::format::percent((scale * 10) as u16);
        let title = if scale == 100 {
            label_args("ui-welcome-scale-default".into(), [("percent".into(), percent)].into())
        } else {
            percent
        };
        let ratio = scale as f32 / current as f32;
        control(("scale", scale as usize), title.clone(), theme)
            .font_features(numeric())
            .selected(scale == current)
            .flex_1()
            .min_w_0()
            .flex_col()
            .items_start()
            .justify_between()
            .py(px(m.spacing[1]))
            .px(px(m.spacing[1]))
            .h(px(m.scale_card_height))
            .rounded(px(m.radius))
            .border(px(m.separator))
            .border_color(theme.color(if current == scale { TextTertiary } else { Separator }))
            .hover(|s| s.bg(theme.color(HoverButton)))
            .child(div().text_size(px(m.caption)).text_color(theme.color(TextTertiary)).child(title))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(m.spacing[0]))
                    .h(px(m.h32 * ratio))
                    .child(div().rounded_full().size(px((m.spacing[1] + m.spacing[0]) * ratio)).bg(theme.color(StatusOk)))
                    .child(div().text_size(px(m.body * ratio)).font_weight(FontWeight::BOLD).child(t("ui-sample-host")))
                    .child(div().text_size(px(m.caption * ratio)).text_color(theme.color(TextSecondary)).child("23%")),
            )
            .on_click(move |_, w, cx| pick(&scale, w, cx))
    }))
}
