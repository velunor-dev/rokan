use super::*;
pub fn hstack(gap: f32) -> gpui_kit::Div {
    div().flex().items_center().gap(px(gap))
}
pub fn vstack(gap: f32) -> gpui_kit::Div {
    div().flex().flex_col().gap(px(gap))
}
