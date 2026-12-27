//! Each status dot is an accessibility image, and gpui drops (debug: panics on) a second node with the same element
//! path, so `status_dot` takes its id from the caller; a dot inside a list row takes a fixed id and the row carries
//! its item's key as id (host id, key id, path), never its position.
use super::*;
use gpui_kit::Div;
use rokan_app::manage::ManageDot;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Ok,
    Warn,
    Alert,
    Offline,
}
impl From<ManageDot> for Status {
    fn from(dot: ManageDot) -> Self {
        match dot {
            ManageDot::Ok => Self::Ok,
            ManageDot::Warn => Self::Warn,
            ManageDot::Alert => Self::Alert,
            ManageDot::Offline => Self::Offline,
        }
    }
}
impl Status {
    pub fn text(self) -> crate::theme::ThemeColorName {
        if self == Self::Alert { TextAlert } else { Text }
    }
}
pub fn status_dot(id: impl Into<ElementId>, status: Status, t: &Theme) -> impl IntoElement + Styled {
    let dot = div().flex_none().rounded_full().size(px(t.metrics.spacing[1]));
    let dot = match status {
        Status::Ok => dot.bg(t.color(StatusOk)),
        Status::Warn => dot.bg(t.color(StatusWarn)),
        Status::Alert => dot.bg(t.color(StatusAlert)),
        Status::Offline => dot.border(px(0.75 * t.metrics.accent_line)).border_color(t.color(TextDisabled)),
    };
    let dot = dot.id(id);
    #[cfg(test)]
    let dot = {
        use gpui_kit::test::TestSupportExt as _;
        dot.test_support()
    };
    dot.role(gpui_kit::Role::Image).aria_label(t.status_names[status as usize].clone())
}
pub fn leads_on(t: &Theme) -> gpui_kit::Svg {
    icon(Glyph::CaretRight, px(t.metrics.icon_small), t.color(Icon)).flex_none()
}
pub fn count_badge(count: impl Into<SharedString>, t: &Theme) -> Div {
    let m = &t.metrics;
    div()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .min_w(px(m.spacing[3]))
        .h(px(m.spacing[3]))
        .px(px(m.spacing[0]))
        .bg(t.color(SelectionSegment))
        .font_features(numeric())
        .text_size(px(m.count))
        .font_weight(SEMIBOLD)
        .text_color(t.color(TextEmphasis))
        .child(count.into())
}
pub fn tag(label: impl Into<SharedString>, t: &Theme) -> Div {
    let m = &t.metrics;
    div()
        .flex()
        .items_center()
        .rounded_full()
        .h(px(m.h24))
        .px(px(m.spacing[1]))
        .bg(t.color(Control))
        .line_height(gpui_kit::relative(ROW_LINE))
        .text_color(t.color(TextSecondary))
        .text_size(px(m.caption))
        .child(div().min_w_0().truncate().child(label.into()))
}
pub fn drag_grip(t: &Theme) -> Div {
    let dot = t.metrics.accent_line;
    div().flex().gap(px(dot)).children((0..2).map(|_| {
        div()
            .flex()
            .flex_col()
            .gap(px(dot))
            .children((0..3).map(|_| div().size(px(dot)).rounded_full().bg(t.color(Icon))))
    }))
}
pub fn mark(label: impl Into<SharedString>, t: &Theme) -> Div {
    let m = &t.metrics;
    div()
        .flex()
        .items_center()
        .rounded(px(m.radius_mark))
        .h(px(m.h20))
        .px(px(m.radius))
        .bg(gpui_kit::Hsla { a: 0.06, ..t.color(Hairline) })
        .text_color(t.color(TextSecondary))
        .text_size(px(m.caption))
        .child(label.into())
}
