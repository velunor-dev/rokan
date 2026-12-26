//! Mirrors RokanViews/EmptyPage.swift without an icon and ContentUnavailableView with `emptyStateLabel` with one.
use super::*;
pub fn empty_state(glyph: Option<Glyph>, title: impl Into<SharedString>, detail: Option<(SharedString, f32)>, t: &Theme) -> gpui_kit::Stateful<gpui_kit::Div> {
    let title = title.into();
    let m = &t.metrics;
    let root = div()
        .id(title.clone())
        .role(gpui_kit::Role::Status)
        .aria_label(title.clone())
        .when_some(detail.as_ref(), |e, (text, _)| e.aria_description(text.clone()))
        .flex()
        .flex_col()
        .items_center()
        .text_center()
        .text_color(t.color(TextTertiary));
    let root = match glyph {
        None => root.justify_center().text_size(px(m.body)).child(title),
        Some(glyph) => root
            .gap(px(m.spacing[1]))
            .text_size(px(m.title))
            .line_height(px(m.h20))
            .child(icon(glyph, px(m.h36), t.tertiary_label).mb(px(15. * m.scale)))
            .child(div().font_weight(SEMIBOLD).child(title)),
    };
    root.when_some(detail, |e, (text, width)| {
        e.child(
            div()
                .max_w(px(width))
                .whitespace_normal()
                .text_color(t.color(TextTertiary).opacity(0.93))
                .mb(px(13. * m.scale))
                .child(text),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::super::tests::*;
    use gpui_kit::{Element as _, Role, accesskit::Node};
    #[test]
    fn empty_state_names_its_title_and_detail_and_draws_the_icon() {
        let (t, drawn) = sprites(|t| empty_state(Some(Glyph::Globe), "No sites", None, t));
        for (detail, spoken) in [(Some(("Install nginx".into(), 200.)), Some("Install nginx")), (None, None)] {
            let state = empty_state(None, "No sites", detail, &t);
            let mut node = Node::new(Role::Status);
            state.write_a11y_info(&mut node);
            assert_eq!(
                (state.a11y_role(), node.label(), node.description()),
                (Some(Role::Status), Some("No sites"), spoken)
            );
        }
        assert!(drawn.contains(&(t.tertiary_label, px(t.metrics.h36).scale(1.))), "{drawn:?}");
    }
    #[gpui_kit::test]
    fn the_detail_is_drawn_with_or_without_an_icon(cx: &mut TestAppContext) {
        let (_, cx) = fixture(cx, 100, |f, _| {
            let t = &f.theme;
            let detail = || Some(("Install nginx".into(), 200.));
            div()
                .child(empty_state(None, "No sites", None, t).debug_selector(|| "plain".into()))
                .child(empty_state(None, "No sites", detail(), t).debug_selector(|| "plain-detail".into()))
                .child(empty_state(Some(Glyph::Globe), "No sites", None, t).debug_selector(|| "icon".into()))
                .child(empty_state(Some(Glyph::Globe), "No sites", detail(), t).debug_selector(|| "icon-detail".into()))
        });
        draw(cx);
        let mut height = |id: &'static str| cx.debug_bounds(id).unwrap().size.height;
        assert!(height("plain-detail") > height("plain"));
        assert!(height("icon-detail") > height("icon"));
    }
}
