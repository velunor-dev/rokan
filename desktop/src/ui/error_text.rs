//! `error_text` mirrors RokanViews/Controls/ErrorText.swift (body size, `statusAlert`) and `error_text_small` its
//! `role: .small`; `alert_text` mirrors a plain `Text` in `textAlert` at the inherited size, which native uses for
//! many inline failures; `warning_text` mirrors the warning `Label` in TextAlert. Each is an accessibility alert, and
//! gpui drops (debug: panics on) a second node with the same element path, so the id comes from the caller and names
//! what the message is about (a field key, an item id), never the message, which two places can share.
use super::*;
type Text = gpui_kit::Stateful<gpui_kit::Div>;
pub fn error_text(id: impl Into<ElementId>, message: impl Into<SharedString>, t: &Theme) -> Text {
    let message = message.into();
    alert(id, message.clone())
        .text_size(px(t.metrics.body))
        .text_color(t.color(StatusAlert))
        .child(message)
}
pub fn error_text_small(id: impl Into<ElementId>, message: impl Into<SharedString>, t: &Theme) -> Text {
    error_text(id, message, t).text_size(px(t.metrics.caption))
}
pub fn alert_text(id: impl Into<ElementId>, message: impl Into<SharedString>, t: &Theme) -> Text {
    let message = message.into();
    alert(id, message.clone()).text_color(t.color(TextAlert)).child(message)
}
pub fn warning_text(id: impl Into<ElementId>, message: impl Into<SharedString>, t: &Theme) -> Text {
    warning_with_color(id, message, TextAlert, t)
}
pub(crate) fn warning_with_color(id: impl Into<ElementId>, message: impl Into<SharedString>, color: crate::theme::ThemeColorName, t: &Theme) -> Text {
    let message = message.into();
    let m = &t.metrics;
    alert(id, message.clone())
        .flex()
        .items_start()
        .gap(px(m.spacing[1]))
        .text_color(t.color(color))
        .child(icon(Glyph::Warning, px(m.icon), t.color(color)).flex_none())
        .child(div().debug_selector(|| "warning-message".into()).flex_1().min_w_0().child(message))
}
fn alert(id: impl Into<ElementId>, message: SharedString) -> Text {
    div().id(id).role(gpui_kit::Role::Alert).aria_label(message)
}

#[cfg(test)]
mod tests {
    use super::super::tests::*;
    use gpui_kit::{Element as _, Role, accesskit::Node};
    #[test]
    fn errors_and_warnings_are_alerts_and_warnings_draw_the_icon() {
        let (t, drawn) = sprites(|t| warning_text("careful", "Careful", t));
        for text in [
            error_text("error", "Failed", &t),
            alert_text("alert", "Failed", &t),
            warning_text("warning", "Failed", &t),
            warning_with_color("notice", "Failed", StatusWarn, &t),
        ] {
            let mut node = Node::new(Role::Alert);
            text.write_a11y_info(&mut node);
            assert_eq!((text.a11y_role(), node.label()), (Some(Role::Alert), Some("Failed")));
        }
        assert!(drawn.contains(&(t.color(TextAlert), px(t.metrics.icon).scale(1.))), "{drawn:?}");
    }
    #[test]
    fn errors_draw_their_text_in_the_native_colour_and_size() {
        let (t, body) = sprites(|t| error_text("error", "Failed", t));
        let (_, small) = sprites(|t| error_text_small("error", "Failed", t));
        let (_, inherited) = sprites(|t| div().id("parent").text_size(px(20.)).child(alert_text("alert", "Failed", t)));
        for (drawn, color, size) in [
            (body, t.color(StatusAlert), t.metrics.body),
            (small, t.color(StatusAlert), t.metrics.caption),
            (inherited, t.color(TextAlert), 20.),
        ] {
            assert_eq!(drawn, vec![(color, px(size).scale(1.)); "Failed".len()]);
        }
    }
    #[gpui_kit::test]
    fn identical_messages_in_one_view_are_both_alerts(cx: &mut TestAppContext) {
        let (_, cx) = fixture(cx, 100, |f, _| {
            div()
                .child(error_text("rate", "Out of range", &f.theme))
                .child(warning_text("burst", "Out of range", &f.theme))
        });
        cx.simulate_accessibility_activation();
        draw(cx);
        let roles = cx.update(|w, _| {
            let tree: serde_json::Value = serde_json::from_str(&w.debug_a11y_tree_json().unwrap()).unwrap();
            let nodes = tree["nodes"].as_object().unwrap().values();
            nodes
                .filter(|n| n["aria"]["label"] == "Out of range")
                .map(|n| n["aria"]["role"].clone())
                .collect::<Vec<_>>()
        });
        assert_eq!(roles, ["Alert", "Alert"]);
    }
}
