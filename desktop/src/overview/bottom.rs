//! Mirrors RokanViews/Overview/OverviewBottom.swift.
use super::*;
struct Bottom {
    store: Entity<Store>,
    activity: Entity<activity::Activity>,
    size: Option<gpui_kit::Size<gpui_kit::Pixels>>,
}
pub(super) fn panel(store: Entity<Store>, cx: &mut App) -> AnyView {
    let activity = cx.new(|_| activity::Activity::new(store.clone(), false));
    cx.new(|cx| {
        cx.observe(&store.read(cx).features.transfers.clone(), |_, _, cx| cx.notify()).detach();
        Bottom { activity, store, size: None }
    })
    .into()
}
impl Render for Bottom {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let size = self.size;
        let m = &self.store.read(cx).theme().metrics;
        let stacked = size.is_some_and(|s| f32::from(s.width) - m.separator < 620. * m.scale);
        if self.activity.read(cx).stacked != stacked {
            self.activity.update(cx, |a, cx| {
                a.stacked = stacked;
                cx.notify()
            });
        }
        let theme = self.store.read(cx).theme();
        let m = &theme.metrics;
        let line = m.separator;
        let height = size.map_or(m.bottom_height, |s| f32::from(s.height));
        let activity = ((height - line) * 0.6).round();
        let rows = |h: f32| px(m.h32 + ((h - m.h32) / m.h28).floor().max(0.) * m.h28);
        let body = div()
            .size_full()
            .flex()
            .overflow_hidden()
            .when(stacked, |e| e.flex_col())
            .child(
                div()
                    .min_w_0()
                    .flex_none()
                    .when(!stacked, |e| e.flex_1())
                    .h(rows(if stacked { activity } else { height }))
                    .child(self.activity.clone()),
            )
            .child(
                div()
                    .flex_none()
                    .bg(theme.color(Separator))
                    .when(stacked, |e| e.h(px(line)))
                    .when(!stacked, |e| e.w(px(line))),
            )
            .child(
                div()
                    .flex_none()
                    .when(!stacked, |e| e.w(gpui_kit::relative(0.4)).max_w(px(m.detail_width)))
                    .h(rows(if stacked { height - line - activity } else { height }))
                    .child(crate::transfers::overview_column(&self.store, stacked, cx)),
            );
        let weak = cx.weak_entity();
        div().size_full().child(body).on_children_prepainted(move |bounds, _, cx| {
            let measured = bounds[0].size;
            if size != Some(measured) {
                let weak = weak.clone();
                cx.defer(move |cx| {
                    let _ = weak.update(cx, |s, cx| {
                        s.size = Some(measured);
                        cx.notify()
                    });
                });
            }
        })
    }
}
