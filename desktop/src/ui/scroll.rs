//! Keyboard reveal belongs to the scroll area. Every overflow scroll goes through `scroll`, which tracks a ScrollHandle
//! and binds gpui-base's reveal for the axes it scrolls, so Tab onto a control outside the viewport scrolls it in. Every
//! uniform list goes through `uniform_list`, which does the same with a UniformListScrollHandle. An area or list keeps
//! its handle in keyed state under its id unless it passes its own; `reveal_with` swaps in a handle that adjusts the
//! reveal, and a `gpui::list`, which takes no action listeners, binds its ListState on an ancestor through `reveal`.
//! A tracked handle records the area's child bounds each frame (gpui-fast's div prepaint, whatever reads them; reveal
//! itself reads only the bounds and offsets); the binding adds one action listener and no prepaint listener.
//! desktop/clippy.toml forbids raw overflow scrolls, bare uniform lists and bind_scroll_parent outside this file.
//! `Viewport` draws what lies over a scroll area and takes the area's place in layout: `scroll` and `uniform_list` wrap
//! themselves in it, other lists go through `viewport`. The bar mirrors RokanViews/OverlayScrollers.swift: a thin knob
//! that shows while scrolling, never wider under the pointer; strips that scroll sideways turn it off with `bare`. A bar
//! keeps to the visible part of its area, so a table wider than its panel shows it at the panel's edge.
//! Bar timing and paint are application-wide in gpui-base, so `style_base` sets them for the theme and whether
//! the main window is active; the code editor's bars follow them too. It also gives selectable text the selection colour
//! of the inputs.
//! `edge_fade` is only for sidebars, details and menus: it covers the edge that has more content beyond it, has no
//! hitbox and no motion of its own. While the keyboard shows a focus ring inside the area no edge fades, so it never
//! covers the ring; an area that holds the focus itself, as a menu does, has no ring and brings its row clear of the
//! fade with `reveal_item` instead.
use super::*;
use crate::theme::ThemeColorName;
use gpui_kit::{
    AnyElement, Bounds, Corners, Div, Element, FocusHandle, GlobalElementId, Hsla, InspectorElementId, Interactivity, LayoutId, PaintQuad, Pixels,
    ScrollHandle, StyleRefinement, UniformList, UniformListScrollHandle,
    base::{ScrollbarHandle, ScrollbarMotion},
    fill, linear_color_stop, linear_gradient, point, size,
};
use std::{ops::Range, rc::Rc, time::Duration};

pub use gpui_kit::base::ScrollbarAxis as ScrollAxis;

#[derive(IntoElement)]
pub struct Scroll {
    id: ElementId,
    area: Div,
    axis: ScrollAxis,
    handle: Option<ScrollHandle>,
    reveal: Option<Rc<dyn ScrollbarHandle>>,
    bar: bool,
    fade: Option<Fade>,
    focus: Option<FocusHandle>,
}

pub fn scroll(id: impl Into<ElementId>, area: Div, axis: ScrollAxis) -> Scroll {
    Scroll {
        id: id.into(),
        area,
        axis,
        handle: None,
        reveal: None,
        bar: true,
        fade: None,
        focus: None,
    }
}

#[allow(clippy::disallowed_methods)]
pub fn reveal<E: InteractiveElement>(area: E, handle: Rc<dyn ScrollbarHandle>, axis: ScrollAxis) -> E {
    base::Scrollbar::bind_scroll_parent(area, handle, axis)
}

impl Scroll {
    pub fn handle(mut self, handle: &ScrollHandle) -> Self {
        self.handle = Some(handle.clone());
        self
    }
    pub fn reveal_with(mut self, handle: Rc<dyn ScrollbarHandle>) -> Self {
        self.reveal = Some(handle);
        self
    }
    pub fn bare(mut self) -> Self {
        self.bar = false;
        self
    }
    pub fn edge_fade(self, surface: ThemeColorName, t: &Theme) -> Self {
        self.fade(Fade::new(surface, t))
    }
    pub fn panel_fade(self, t: &Theme) -> Self {
        self.edge_fade(Panel, t).bg(t.color(Panel))
    }
    pub(super) fn fade(mut self, fade: Fade) -> Self {
        self.fade = Some(fade);
        self
    }
}

impl Styled for Scroll {
    fn style(&mut self) -> &mut StyleRefinement {
        self.area.style()
    }
}
impl ParentElement for Scroll {
    fn extend(&mut self, elements: impl IntoIterator<Item = gpui_kit::AnyElement>) {
        self.area.extend(elements)
    }
}
impl InteractiveElement for Scroll {
    fn interactivity(&mut self) -> &mut Interactivity {
        self.area.interactivity()
    }
    fn track_focus(mut self, focus: &FocusHandle) -> Self {
        self.area = self.area.track_focus(focus);
        self.focus = Some(focus.clone());
        self
    }
}
impl StatefulInteractiveElement for Scroll {}

impl RenderOnce for Scroll {
    #[allow(clippy::disallowed_methods)]
    fn render(mut self, w: &mut Window, cx: &mut App) -> impl IntoElement {
        let handle = match self.handle {
            Some(handle) => handle,
            None => w.use_keyed_state(self.id.clone(), cx, |_, _| ScrollHandle::new()).read(cx).clone(),
        };
        let style = self.area.style();
        let border = style.border_widths.top.unwrap_or_default().to_pixels(w.rem_size());
        let radius = style.corner_radii.top_left.unwrap_or_default().to_pixels(w.rem_size());
        let opacity = style.opacity.unwrap_or(1.);
        let fade = self.fade.map(|fade| Fade {
            surface: fade.surface.opacity(opacity),
            border,
            radius: (radius - border).max(px(0.)),
            focus: self.focus,
            ..fade
        });
        let area = self.area.id(self.id.clone());
        let area = match self.axis {
            ScrollAxis::Vertical => area.overflow_y_scroll(),
            ScrollAxis::Horizontal => area.overflow_x_scroll(),
            ScrollAxis::Both => area.overflow_scroll(),
        }
        .track_scroll(&handle);
        let area = reveal(area, self.reveal.unwrap_or_else(|| Rc::new(handle.clone())), self.axis);
        let mut view = viewport(self.id, area, handle, self.axis);
        view.fade = fade;
        if !self.bar {
            view.bar = None
        }
        view
    }
}

#[derive(IntoElement)]
pub struct VirtualList {
    id: ElementId,
    list: UniformList,
    handle: Option<UniformListScrollHandle>,
}

#[allow(clippy::disallowed_methods)]
pub fn uniform_list<R: IntoElement>(
    id: impl Into<ElementId>,
    count: usize,
    render: impl Fn(Range<usize>, &mut Window, &mut App) -> Vec<R> + 'static,
) -> VirtualList {
    let id = id.into();
    VirtualList {
        list: gpui_kit::uniform_list(id.clone(), count, render),
        id,
        handle: None,
    }
}

impl VirtualList {
    pub fn handle(mut self, handle: &UniformListScrollHandle) -> Self {
        self.handle = Some(handle.clone());
        self
    }
}

impl Styled for VirtualList {
    fn style(&mut self) -> &mut StyleRefinement {
        self.list.style()
    }
}

impl RenderOnce for VirtualList {
    fn render(self, w: &mut Window, cx: &mut App) -> impl IntoElement {
        let handle = match self.handle {
            Some(handle) => handle,
            None => w.use_keyed_state(self.id.clone(), cx, |_, _| UniformListScrollHandle::new()).read(cx).clone(),
        };
        let list = reveal(self.list.track_scroll(&handle), Rc::new(handle.clone()), ScrollAxis::Vertical);
        viewport(self.id, list, handle, ScrollAxis::Vertical)
    }
}

#[derive(Clone)]
pub struct Fade {
    surface: Hsla,
    pub(super) height: Pixels,
    border: Pixels,
    radius: Pixels,
    focus: Option<FocusHandle>,
}
impl Fade {
    pub(super) fn new(surface: ThemeColorName, t: &Theme) -> Self {
        Self {
            surface: t.color(surface),
            height: px(t.metrics.edge_fade),
            border: px(0.),
            radius: px(0.),
            focus: None,
        }
    }

    fn edges(&self, area: Bounds<Pixels>, handle: &dyn ScrollbarHandle) -> [Option<PaintQuad>; 2] {
        let area = area.inset(self.border);
        let edge = size(area.size.width, self.height.min(area.size.height / 2.));
        let before = -handle.offset().y;
        let after = handle.content_size().height - handle.viewport_bounds().size.height - before;
        let (solid, clear) = (linear_color_stop(self.surface, 0.), linear_color_stop(self.surface.opacity(0.), 1.));
        let (top, bottom) = (
            Corners {
                top_left: self.radius,
                top_right: self.radius,
                ..Default::default()
            },
            Corners {
                bottom_left: self.radius,
                bottom_right: self.radius,
                ..Default::default()
            },
        );
        [
            (before >= px(1.)).then(|| fill(Bounds::new(area.origin, edge), linear_gradient(180., solid, clear)).corner_radii(top)),
            (after >= px(1.)).then(|| {
                let origin = point(area.left(), area.bottom() - edge.height);
                fill(Bounds::new(origin, edge), linear_gradient(0., solid, clear)).corner_radii(bottom)
            }),
        ]
    }

    fn ring_inside(&self, id: &ElementId, w: &mut Window, cx: &mut App) -> bool {
        let inside = w.use_keyed_state((id.clone(), "inside"), cx, |_, cx| cx.focus_handle()).read(cx).clone();
        w.set_focus_handle(&inside, cx);
        keyboard_focus() && inside.contains_focused(w, cx) && !self.focus.as_ref().is_some_and(|area| area.is_focused(w))
    }
}

pub struct Viewport {
    id: ElementId,
    area: AnyElement,
    handle: Rc<dyn ScrollbarHandle>,
    axis: ScrollAxis,
    bar: Option<base::Scrollbar>,
    fade: Option<Fade>,
}

pub fn viewport<H: ScrollbarHandle + Clone>(id: impl Into<ElementId>, area: impl IntoElement, handle: H, axis: ScrollAxis) -> Viewport {
    let id = id.into();
    Viewport {
        bar: Some(base::Scrollbar::new(&handle).id((id.clone(), "bar")).axis(axis)),
        id,
        area: area.into_any_element(),
        handle: Rc::new(handle),
        axis,
        fade: None,
    }
}

impl Viewport {
    pub fn edge_fade(mut self, surface: ThemeColorName, t: &Theme) -> Self {
        self.fade = Some(Fade::new(surface, t));
        self
    }
}

impl Element for Viewport {
    type RequestLayoutState = ();
    type PrepaintState = ([Option<PaintQuad>; 2], Option<AnyElement>);

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, w: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        (self.area.request_layout(w, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        w: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.area.prepaint(w, cx);
        let edges = match &self.fade {
            Some(fade) if !fade.ring_inside(&self.id, w, cx) => fade.edges(bounds, self.handle.as_ref()),
            _ => Default::default(),
        };
        let bar = self.bar.take().map(|bar| {
            let view = self.handle.viewport_bounds();
            let shown = view.intersect(&w.content_mask().bounds);
            let view = if self.axis.is_vertical() {
                Bounds::new(point(shown.left(), view.top()), size(shown.size.width, view.size.height))
            } else {
                view
            };
            let mut bar = bar.viewport_bounds(view).into_any_element();
            bar.prepaint_as_root(view.origin, view.size.into(), w, cx);
            bar
        });
        (edges, bar)
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        (edges, bar): &mut Self::PrepaintState,
        w: &mut Window,
        cx: &mut App,
    ) {
        self.area.paint(w, cx);
        for fade in edges.iter_mut().filter_map(Option::take) {
            w.paint_layer(fade.bounds, |w| w.paint_quad(fade))
        }
        if let Some(bar) = bar {
            bar.paint(w, cx)
        }
    }
}

pub fn reveal_item(handle: &ScrollHandle, index: usize, clear: Pixels) {
    let Some(item) = handle.bounds_for_item(index) else { return };
    let (view, offset) = (handle.bounds(), handle.offset());
    let above = view.top() + clear - item.top() - offset.y;
    let below = item.bottom() + offset.y - view.bottom() + clear;
    let y = if above > px(0.) {
        offset.y + above
    } else if below > px(0.) {
        offset.y - below
    } else {
        return;
    };
    handle.set_offset(point(offset.x, y.clamp(-handle.max_offset().y, px(0.))))
}

pub fn style_base(t: &Theme, active: bool, cx: &mut App) {
    let time = |seconds: f64| if active { Duration::from_secs_f64(seconds) } else { Duration::ZERO };
    let (ink, width, inset) = (Hsla { a: 0.18, ..t.color(Track) }, px(t.metrics.radius), px(t.metrics.accent_line));
    let base = base::Theme::global_mut(cx);
    base.tokens.colors.selection = t.input_selection;
    base.scrollbar = base::ScrollbarTheme::new()
        .with_motion(
            ScrollbarMotion::default()
                .with_idle(Duration::from_secs_f64(t.motion.scrollbar_rest))
                .with_enter(time(t.motion.scrollbar_enter))
                .with_exit(time(t.motion.scrollbar_exit)),
        )
        .with_styles(
            base::ScrollbarStyles::default()
                .track(|track| track.width(width + inset))
                .thumb(|knob| knob.bg(ink).width(width).inset(inset).radius(width / 2.)),
        );
}

#[cfg(test)]
mod tests {
    use super::super::tests::*;
    use super::*;
    use gpui_kit::{ScrollDelta, ScrollEvent};

    fn list(s: &Fixture, cx: &mut Context<Fixture>) -> Div {
        let rows = (0..if s.events.first() == Some(&99) { 3 } else { 20 }).map(|i| {
            let owner = cx.entity();
            control(("row", i), format!("Row {i}"), &s.theme)
                .flex_none()
                .h(px(32.))
                .child("Row")
                .on_click(move |_, _, cx| owner.update(cx, |s, _| s.events.push(i)))
        });
        div().child(
            scroll(
                "list",
                div().debug_selector(|| "list".into()).w(px(200.)).h(px(120.)).flex().flex_col(),
                ScrollAxis::Vertical,
            )
            .edge_fade(Panel, &s.theme)
            .children(rows),
        )
    }
    fn wheel(cx: &mut VisualTestContext, y: f32) {
        let position = cx.debug_bounds("list").unwrap().center();
        cx.simulate_event(ScrollEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(0.), px(y))),
            ..Default::default()
        });
        draw(cx);
    }
    fn faded(cx: &mut VisualTestContext) -> [bool; 2] {
        let area = cx.debug_bounds("list").unwrap();
        cx.update(|w, _| {
            let (area, height) = (area.scale(w.scale_factor()), px(24.).scale(w.scale_factor()));
            let edges: Vec<_> = w
                .painted_scene()
                .quads
                .iter()
                .filter(|q| q.background.as_solid().is_none() && q.bounds.size.height == height && q.bounds.size.width == area.size.width)
                .map(|q| q.bounds)
                .collect();
            [edges.iter().any(|b| b.top() == area.top()), edges.iter().any(|b| b.bottom() == area.bottom())]
        })
    }

    #[gpui_kit::test]
    fn an_edge_fades_only_while_more_content_lies_beyond_it(cx: &mut TestAppContext) {
        let (s, cx) = fixture(cx, 100, list);
        assert_eq!(faded(cx), [false, true], "at the start");
        wheel(cx, -100.);
        assert_eq!(faded(cx), [true, true], "in the middle");
        wheel(cx, -5000.);
        assert_eq!(faded(cx), [true, false], "at the end");
        wheel(cx, 5000.);
        assert_eq!(faded(cx), [false, true], "back at the start");
        s.update(cx, |s, cx| {
            s.events = vec![99];
            cx.notify()
        });
        draw(cx);
        assert_eq!(faded(cx), [false, false], "everything fits");
    }

    #[gpui_kit::test]
    fn a_faded_edge_takes_no_clicks_and_yields_to_a_focus_ring(cx: &mut TestAppContext) {
        let (s, cx) = fixture(cx, 100, list);
        let area = cx.debug_bounds("list").unwrap();
        cx.simulate_click(point(area.center().x, area.bottom() - px(4.)), Default::default());
        draw(cx);
        assert_eq!(s.read_with(cx, |s, _| s.events.clone()), [3], "the row under the fade takes the click");
        assert_eq!(faded(cx), [false, true]);
        key(cx, "tab");
        assert_eq!(faded(cx), [false, false], "the keyboard shows a ring inside");
        wheel(cx, -100.);
        assert_eq!(faded(cx), [false, false], "scrolling keeps the ring");
        cx.simulate_mouse_move(area.center(), None, Default::default());
        draw(cx);
        assert_eq!(faded(cx), [false, false], "moving the pointer keeps the ring");
        cx.simulate_mouse_down(area.center(), MouseButton::Left, Default::default());
        draw(cx);
        assert_eq!(faded(cx), [true, true], "a press hides the ring");
    }

    #[gpui_kit::test]
    fn a_bar_shows_while_scrolling_with_the_mac_knob(cx: &mut TestAppContext) {
        let (s, cx) = fixture(cx, 100, list);
        let track = s.read_with(cx, |s, _| s.theme.color(Track));
        for active in [true, false] {
            s.update(cx, |s, cx| style_base(&s.theme, active, cx));
            let motion = cx.update(|_, cx| base::Theme::global(cx).scrollbar.motion());
            let expected = if active { [100, 300] } else { [0, 0] };
            assert_eq!([motion.enter(), motion.exit()].map(|t| t.as_millis()), expected, "active: {active}");
            assert_eq!(motion.idle().as_millis(), 500);
        }
        let input = s.read_with(cx, |s, _| s.theme.input_selection);
        assert_eq!(cx.update(|_, cx| base::Theme::global(cx).tokens.colors.selection), input);
        let area = cx.debug_bounds("list").unwrap();
        let knob = |cx: &mut VisualTestContext| {
            cx.update(|w, _| {
                let ink = Hsla { a: 0.18, ..track };
                let area = area.scale(w.scale_factor());
                w.painted_scene()
                    .quads
                    .iter()
                    .find(|q| q.background.as_solid() == Some(ink))
                    .map(|q| (q.bounds.size.width, area.right() - q.bounds.right()))
            })
        };
        assert_eq!(knob(cx), None, "hidden at rest");
        wheel(cx, -100.);
        let scale = cx.update(|w, _| w.scale_factor());
        assert_eq!(knob(cx), Some((px(6.).scale(scale), px(2.).scale(scale))));
    }

    #[gpui_kit::test]
    fn scrollbar_leaves_edge_controls_clickable(cx: &mut TestAppContext) {
        let (s, cx) = fixture(cx, 100, list);
        s.update(cx, |s, cx| style_base(&s.theme, false, cx));
        wheel(cx, -100.);
        let area = cx.debug_bounds("list").unwrap();
        let at = point(area.right() - px(9.), area.center().y);
        cx.simulate_mouse_move(at, None, Default::default());
        cx.simulate_click(at, Default::default());
        assert_eq!(s.read_with(cx, |s, _| s.events.len()), 1);
    }

    #[derive(Default)]
    struct Held(ScrollHandle);
    impl gpui_kit::Global for Held {}

    #[gpui_kit::test]
    fn a_revealed_item_stays_clear_of_the_faded_edges(cx: &mut TestAppContext) {
        let (_, cx) = fixture(cx, 100, |s, cx| {
            let handle = cx.default_global::<Held>().0.clone();
            div().child(
                scroll("menu", div().w(px(200.)).h(px(120.)).flex().flex_col(), ScrollAxis::Vertical)
                    .handle(&handle)
                    .edge_fade(PanelRaised, &s.theme)
                    .children((0..20).map(|_| div().flex_none().h(px(28.)))),
            )
        });
        let handle = cx.update(|_, cx| cx.global::<Held>().0.clone());
        let clear = px(24.);
        for (index, top) in [(1, 0.), (6, -100.), (5, -100.), (4, -88.), (19, -440.), (0, 0.)] {
            reveal_item(&handle, index, clear);
            draw(cx);
            assert_eq!(handle.offset().y, px(top), "row {index}");
        }
    }
}
