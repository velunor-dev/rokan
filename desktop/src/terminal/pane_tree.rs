//! Mirrors PaneTree.swift. Round the first edge in device pixels and give the
//! remainder to the second child. Only the release callback publishes a ratio.
use super::page::*;
use gpui_kit::{MouseButton, canvas};

pub(super) fn divide(length: f32, line: f32, ratio: f32, scale: f32) -> (f32, f32) {
    let space = (length - line).max(0.);
    let first = (space * ratio * scale).round() / scale;
    (first, (space - first).max(0.))
}
impl TerminalPage {
    pub(super) fn resize(&mut self, tab: &str, path: &[u32], ratio: f32, commit: bool, cx: &mut Context<Self>) {
        let ratio = ratio.clamp(0.1, 0.9);
        if commit {
            self.preview = None;
            if let Err(err) = self.store.read(cx).core().sessions().set_ratio(tab.to_owned(), path.to_vec(), ratio) {
                self.error = Some(err.to_string())
            }
        } else {
            self.preview = Some((tab.to_owned(), path.to_vec(), ratio))
        }
        cx.notify()
    }
    pub(super) fn tree(&self, w: &Window, cx: &Context<Self>) -> Div {
        let mut tree = div().relative().size_full().overflow_hidden();
        let Some(tab) = active(self.store.read(cx).sessions()) else { return tree };
        let owner = cx.weak_entity();
        let size = self.size;
        tree = tree.child(
            canvas(
                |_, _, _| (),
                move |b, _, w, cx| {
                    let next = (f32::from(b.size.width), f32::from(b.size.height));
                    if next != size {
                        w.defer(cx, move |_, cx| {
                            let _ = owner.update(cx, |p, cx| {
                                if p.size != next {
                                    p.size = next;
                                    cx.notify()
                                }
                            });
                        })
                    }
                },
            )
            .absolute()
            .size_full(),
        );
        if self.expanded.contains(&tab.id) {
            tree.child(self.leaf(tab, &tab.focused, size.0, cx))
        } else {
            tree.child(self.node(tab, &tab.layout, &mut Vec::new(), size, w.scale_factor(), cx))
        }
    }
    fn leaf(&self, tab: &TabView, id: &str, width: f32, cx: &Context<Self>) -> Div {
        let root = div().size_full().flex().flex_col().overflow_hidden();
        let Some(view) = self.views.get(id) else { return root };
        let Some(s) = session(self.store.read(cx).sessions(), id) else { return root };
        let pane = view.clone();
        let root = root
            .child(self.header(tab, s, width, cx))
            .children(self.banners(s, cx))
            .children(self.sync_banner(s, cx))
            .child(view.clone().cached(gpui_kit::StyleRefinement::default().flex_1().min_h_0().w_full()));
        if id == tab.focused {
            root
        } else {
            root.on_mouse_down(MouseButton::Left, move |_, w, cx| pane.update(cx, |p, cx| p.activate(w, cx)))
        }
    }
    fn node(&self, tab: &TabView, node: &Pane, path: &mut Vec<u32>, size: (f32, f32), scale: f32, cx: &Context<Self>) -> Div {
        let Pane::Split { axis, ratio, first, second } = node else {
            let Pane::Leaf { session } = node else { unreachable!() };
            return self.leaf(tab, session, size.0, cx);
        };
        let theme = self.store.read(cx).theme();
        let m = &theme.metrics;
        let line = m.separator / scale;
        let horizontal = *axis == Axis::Horizontal;
        let length = if horizontal { size.0 } else { size.1 };
        let ratio = self.preview.as_ref().filter(|(id, p, _)| id == &tab.id && p == path).map_or(*ratio, |v| v.2);
        let (a, b) = divide(length, line, ratio, scale);
        let mut child = |i, pane, len| {
            path.push(i);
            let result = self.node(tab, pane, path, if horizontal { (len, size.1) } else { (size.0, len) }, scale, cx);
            path.pop();
            result
        };
        let left = child(0, first, a);
        let right = child(1, second, b);
        let resize = |commit| {
            let id = tab.id.clone();
            let path = path.clone();
            cx.listener(move |p, r: &f32, _, cx| p.resize(&id, &path, *r, commit, cx))
        };
        let axis = if horizontal { gpui_kit::Axis::Horizontal } else { gpui_kit::Axis::Vertical };
        let label = format!("{} {}", t("ui-splitter"), path.iter().fold(1u64, |n, i| n.wrapping_mul(2) + u64::from(*i)));
        let handle = ui::splitter(label, axis, ratio, (length - line).max(0.), theme)
            .on_preview(resize(false))
            .on_change(resize(true))
            .line(m.spacing[1] * 0.5)
            .build()
            .when(horizontal, |e| e.h_full())
            .when(!horizontal, |e| e.w_full());
        let offset = px(a + (line - m.spacing[1]) * 0.5);
        div()
            .relative()
            .size_full()
            .bg(theme.color(Separator))
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .when(horizontal, |e| e.h_full().w(px(a)))
                    .when(!horizontal, |e| e.w_full().h(px(a)))
                    .child(left),
            )
            .child(
                div()
                    .absolute()
                    .bottom_0()
                    .right_0()
                    .when(horizontal, |e| e.h_full().w(px(b)))
                    .when(!horizontal, |e| e.w_full().h(px(b)))
                    .child(right),
            )
            .child(
                div()
                    .absolute()
                    .when(horizontal, |e| e.h_full().left(offset))
                    .when(!horizontal, |e| e.w_full().top(offset))
                    .child(handle),
            )
    }
}
