//! Each list registers only its movable records, in display order. Measure before offsetting, keep
//! the real row in layout and defer its paint while lifted. The same move callback handles a drop
//! and a keyboard step. Cancel on a changed record set so stale positions cannot reorder new data.
//! Register release after the lifted row. GPUI clears child presses in capture, then fires clicks
//! in bubble. Stopping earlier would leave the next mouse-up holding an old press. Give the lift
//! its own element scope so the original press also expires if no release reaches the window.
//! While the subscription of `on_escape` is kept, nothing else in the window gets Escape.
use super::*;
use gpui_kit::{
    AnyElement, Axis, Bounds, Element, GlobalElementId, Hsla, InspectorElementId, LayoutId, MouseButton, MouseMoveEvent, MouseUpEvent, Pixels, Point,
    Subscription, point,
};
use rokan_app::theme::{MOTION, MotionTokens};
use std::{
    cell::{OnceCell, RefCell},
    rc::Rc,
};

#[derive(Clone, PartialEq)]
struct Drag {
    from: usize,
    origin: f32,
    grab: f32,
    position: f32,
    delta: f32,
    pitch: f32,
    target: Option<usize>,
    slot: f32,
    cancelled: bool,
}
impl Drag {
    fn start(from: usize, origin: f32, top: f32) -> Self {
        Self {
            from,
            origin,
            grab: origin - top,
            position: origin,
            delta: 0.,
            pitch: 0.,
            target: None,
            slot: 0.,
            cancelled: false,
        }
    }
    fn update(&mut self, position: f32, spans: &[(f32, f32)]) {
        if self.cancelled || self.target.is_none() && (position - self.origin).abs() < MOTION.drag_threshold as f32 {
            return;
        }
        self.position = position;
        let (top, height) = spans[self.from];
        let delta = position - self.grab - top;
        self.delta = delta;
        let mut next = self.from;
        if delta < 0. {
            while next > 0 {
                let (y, h) = spans[next - 1];
                if top + delta > y + h / 2. {
                    break;
                }
                next -= 1;
            }
        } else {
            while let Some(&(y, h)) = spans.get(next + 1) {
                if top + height + delta < y + h / 2. {
                    break;
                }
                next += 1;
            }
        }
        self.target = Some(next);
        self.pitch = height;
        let (y, h) = spans[next];
        self.slot = if next > self.from { y + h - height - top } else { y - top };
    }
    fn shift(&self, index: usize) -> f32 {
        let Some(to) = self.target else { return 0. };
        if index == self.from {
            self.delta
        } else if self.from < index && index <= to {
            -self.pitch
        } else if to <= index && index < self.from {
            self.pitch
        } else {
            0.
        }
    }
    fn cancel(&mut self) {
        self.cancelled = true;
        self.target = None;
    }
    fn drop_at(&self) -> Option<(usize, usize)> {
        self.target.filter(|&to| to != self.from).map(|to| (self.from, to))
    }
}

pub(crate) fn on_escape<T: 'static>(w: &Window, cx: &mut Context<T>, cancel: fn(&mut T, &mut Context<T>)) -> Subscription {
    let (weak, window) = (cx.weak_entity(), w.window_handle());
    cx.intercept_keystrokes(move |event, w, cx| {
        if event.keystroke.key == "escape" && w.window_handle() == window {
            cx.stop_propagation();
            let _ = weak.update(cx, cancel);
        }
    })
}

struct Session<K> {
    drag: Drag,
    keys: Vec<K>,
    watch: Option<[Subscription; 3]>,
}
impl<K> Session<K> {
    fn cancel(&mut self) {
        self.drag.cancel();
        self.watch = None;
    }
}

struct List<K> {
    id: ElementId,
    axis: Axis,
    keys: RefCell<Vec<K>>,
    spans: RefCell<Vec<(f32, f32)>>,
    state: OnceCell<Entity<Option<Session<K>>>>,
    change: Listener<(K, K)>,
    motion: MotionTokens,
    fill: Hsla,
    slot: Hsla,
    radius: Pixels,
    shadows: Vec<gpui_kit::BoxShadow>,
}
pub struct DragList<K>(Rc<List<K>>);
impl<K: Clone + PartialEq + 'static> DragList<K> {
    pub fn new(id: impl Into<ElementId>, axis: Axis, t: &Theme, change: impl Fn(&(K, K), &mut Window, &mut App) + 'static) -> Self {
        let (edge, mut shadows) = elevation(t.elevation.drag, t);
        shadows.push(gpui_kit::BoxShadow::new(px(0.), px(0.), edge).spread_radius(px(t.metrics.separator)));
        Self(Rc::new(List {
            id: id.into(),
            axis,
            keys: RefCell::default(),
            spans: RefCell::default(),
            state: OnceCell::new(),
            change: Rc::new(change),
            motion: t.motion,
            fill: t.color(PanelRaised),
            slot: t.color(SelectionRow).opacity(0.5),
            radius: px(t.metrics.radius),
            shadows,
        }))
    }
    pub fn item(&self, key: K) -> DragItem<K> {
        let mut keys = self.0.keys.borrow_mut();
        let index = keys.len();
        keys.push(key);
        self.0.spans.borrow_mut().push((0., 0.));
        DragItem { list: self.0.clone(), index }
    }
}
impl<K: Clone + PartialEq + 'static> List<K> {
    fn coord(&self, p: Point<Pixels>) -> f32 {
        f32::from(if self.axis == Axis::Vertical { p.y } else { p.x })
    }
    fn change(&self, from: usize, to: usize, w: &mut Window, cx: &mut App) {
        let keys = self.keys.borrow();
        (self.change)(&(keys[from].clone(), keys[to].clone()), w, cx)
    }
    fn begin(&self, index: usize, position: Point<Pixels>, w: &mut Window, cx: &mut App) {
        let state = self.state.get().unwrap();
        state.update(cx, |s, cx| {
            fn stop<K: 'static>(s: &mut Option<Session<K>>, cx: &mut Context<Option<Session<K>>>) {
                if let Some(session) = s {
                    session.cancel();
                    cx.notify()
                }
            }
            let escape = on_escape(w, cx, stop);
            let cancel = |s: &mut Option<Session<K>>, _: &mut Window, cx: &mut Context<Option<Session<K>>>| stop(s, cx);
            *s = Some(Session {
                drag: Drag::start(index, self.coord(position), self.spans.borrow()[index].0),
                keys: self.keys.borrow().clone(),
                watch: Some([escape, cx.observe_window_activation(w, cancel), cx.observe_window_bounds(w, cancel)]),
            });
        });
    }
    fn listen(self: &Rc<Self>, w: &mut Window) {
        let list = self.clone();
        w.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
            let state = list.state.get().unwrap();
            if phase.capture() && state.read(cx).is_some() {
                state.update(cx, |s, cx| {
                    let session = s.as_mut().unwrap();
                    if e.pressed_button != Some(MouseButton::Left) {
                        *s = None
                    } else if session.keys != *list.keys.borrow() {
                        session.cancel()
                    } else {
                        session.drag.update(list.coord(e.position), &list.spans.borrow())
                    }
                    cx.notify();
                })
            }
        });
        let list = self.clone();
        w.on_mouse_event(move |e: &MouseUpEvent, phase, w, cx| {
            let state = list.state.get().unwrap();
            if phase.capture() && e.button == MouseButton::Left && state.read(cx).is_some() {
                let mut session = state.update(cx, |s, cx| {
                    cx.notify();
                    s.take().unwrap()
                });
                if session.keys != *list.keys.borrow() {
                    session.cancel()
                }
                if session.drag.target.is_some() || session.drag.cancelled {
                    cx.stop_propagation();
                    session.drag.update(list.coord(e.position), &list.spans.borrow());
                    if let Some((a, b)) = session.drag.drop_at() {
                        list.change(a, b, w, cx)
                    }
                }
            }
        });
    }
}

pub struct DragItem<K> {
    list: Rc<List<K>>,
    index: usize,
}
impl<K: Clone + PartialEq + 'static> DragItem<K> {
    pub fn handle<E: InteractiveElement>(&self, e: E) -> E {
        let index = self.index;
        let list = self.list.clone();
        e.on_mouse_down(MouseButton::Left, move |ev, w, cx| list.begin(index, ev.position, w, cx))
    }
    pub fn row<E: IntoElement + Styled + InteractiveElement + 'static>(self, row: E) -> impl IntoElement + use<E, K> {
        let list = self.list.clone();
        let i = self.index;
        let row = row.on_key_down(move |e, w, cx| {
            if !e.keystroke.modifiers.alt {
                return;
            }
            let to = match e.keystroke.key.as_str() {
                "up" if i > 0 => i - 1,
                "down" if i + 1 < list.keys.borrow().len() => i + 1,
                _ => return,
            };
            cx.stop_propagation();
            list.change(i, to, w, cx)
        });
        Moving {
            item: self,
            row: Some(row),
            child: None,
        }
    }
}
struct Moving<K: Clone + PartialEq + 'static, E: IntoElement + Styled + 'static> {
    item: DragItem<K>,
    row: Option<E>,
    child: Option<AnyElement>,
}
impl<K: Clone + PartialEq + 'static, E: IntoElement + Styled + 'static> Element for Moving<K, E> {
    type RequestLayoutState = (bool, f32);
    type PrepaintState = ();
    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }
    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        w: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let DragItem { list, index } = &self.item;
        let state = list.state.get_or_init(|| w.use_keyed_state((list.id.clone(), "drag"), cx, |_, _| None));
        let drag = state.read(cx).as_ref().map(|s| &s.drag);
        let lifted = drag.is_some_and(|d| d.from == *index && d.target.is_some());
        let shift = drag.map_or(0., |d| d.shift(*index));
        let duration = if !lifted && drag.is_some_and(|d| d.target.is_some()) {
            list.motion.row
        } else {
            0.
        };
        let key = ElementId::from(("shift", *index));
        let shift = w.with_global_id(("drag-shift", state.entity_id()).into(), |_, w| {
            base::motion::transition(key, shift, motion::policy(duration, list.motion.enter, w), w, cx)
        });
        let row = self
            .row
            .take()
            .unwrap()
            .when(lifted, |r| r.bg(list.fill).rounded(list.radius).shadow(list.shadows.clone()));
        let child = self.child.insert(row.into_any_element());
        let layout = if lifted {
            w.with_id("lifted", |w| child.request_layout(w, cx))
        } else {
            child.request_layout(w, cx)
        };
        (layout, (lifted, shift))
    }
    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (lifted, shift): &mut Self::RequestLayoutState,
        w: &mut Window,
        cx: &mut App,
    ) {
        let DragItem { list, index } = &self.item;
        let vertical = list.axis == Axis::Vertical;
        list.spans.borrow_mut()[*index] = (
            list.coord(bounds.origin),
            f32::from(if vertical { bounds.size.height } else { bounds.size.width }),
        );
        let state = list.state.get().unwrap();
        if let Some(session) = state.read(cx).as_ref().filter(|s| s.drag.target.is_some()) {
            let drag = &session.drag;
            if *lifted {
                *shift = drag.position - drag.grab - list.coord(bounds.origin);
            }
            if *index + 1 == session.keys.len() && session.keys == *list.keys.borrow() {
                let mut next = drag.clone();
                next.update(drag.position, &list.spans.borrow());
                if next != *drag {
                    state.update(cx, |session, cx| {
                        session.as_mut().unwrap().drag = next;
                        cx.notify();
                    });
                }
            }
        }
        if *index == 0 {
            let list = list.clone();
            let mut listener = gpui_kit::canvas(|_, _, _| (), move |_, _, w, _| list.listen(w)).into_any_element();
            listener.layout_as_root(gpui_kit::Size::default().map(gpui_kit::AvailableSpace::Definite), w, cx);
            w.defer_draw(listener, w.element_offset(), 3, None);
        }
        let offset = if vertical { point(px(0.), px(*shift)) } else { point(px(*shift), px(0.)) };
        if *lifted {
            w.with_id("lifted", |w| w.defer_draw(self.child.take().unwrap(), w.element_offset() + offset, 2, None))
        } else {
            w.with_element_offset(offset, |w| self.child.as_mut().unwrap().prepaint(w, cx));
        }
    }
    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        _: &mut (),
        w: &mut Window,
        cx: &mut App,
    ) {
        if let Some(child) = &mut self.child {
            child.paint(w, cx)
        } else {
            let list = &self.item.list;
            let drag = &list.state.get().unwrap().read(cx).as_ref().unwrap().drag;
            let mut slot = bounds;
            if list.axis == Axis::Vertical {
                slot.origin.y += px(drag.slot)
            } else {
                slot.origin.x += px(drag.slot)
            }
            w.paint_quad(gpui_kit::fill(slot, list.slot).corner_radii(list.radius))
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[gpui_kit::test]
    fn drag_escape_releases_without_a_click_or_reorder(cx: &mut gpui_kit::TestAppContext) {
        use super::super::tests::*;
        let (s, cx) = fixture(cx, 100, |s, cx| {
            let drag = DragList::new(
                "rows",
                Axis::Vertical,
                &s.theme,
                cx.listener(|s, &(a, b): &(usize, usize), _, _| s.events.extend([a, b])),
            );
            div().pt(px(s.ratio * 40.)).flex().flex_col().children((0..3usize).map(|i| {
                let item = drag.item(i);
                let button = item.handle(
                    control(("move", i), "Move", &s.theme)
                        .w(px(120.))
                        .h(px(32.))
                        .on_click(cx.listener(|s, _, _, _| s.events.push(9))),
                );
                item.row(button)
            }))
        });
        let center = |cx: &mut VisualTestContext, i: usize| cx.update(|w, _| w.find(("move", i)).bounds().center());
        let start = center(cx, 0);
        let end = center(cx, 2);
        let escapes = Rc::new(std::cell::Cell::new(0));
        let _observer = cx.update(|_, cx| {
            let seen = escapes.clone();
            cx.observe_keystrokes(move |e, _, _| {
                if e.keystroke.key == "escape" {
                    seen.set(seen.get() + 1);
                }
            })
        });
        for reduced in [false, true] {
            if reduced {
                cx.update(|_, cx| base::set_reduce_motion_preference(base::ReduceMotionPreference::Reduce, cx));
            }
            cx.simulate_mouse_move(start, None, Default::default());
            cx.simulate_mouse_down(start, MouseButton::Left, Default::default());
            cx.simulate_mouse_move(end, Some(MouseButton::Left), Default::default());
            draw(cx);
            assert_eq!(center(cx, 0), end);
            if !reduced {
                frame(cx, std::time::Duration::from_secs(1));
            }
            assert_eq!(center(cx, 1), start);
            let before = escapes.get();
            key(cx, "escape");
            assert_eq!(escapes.get(), before);
            key(cx, "escape");
            assert_eq!(escapes.get(), before + 1);
            assert_eq!(center(cx, 0), start);
            cx.simulate_mouse_move(end, Some(MouseButton::Left), Default::default());
            cx.simulate_mouse_up(end, MouseButton::Left, Default::default());
            draw(cx);
            cx.simulate_mouse_up(start, MouseButton::Right, Default::default());
            assert!(s.read_with(cx, |s, _| s.events.is_empty()));
        }
        cx.simulate_mouse_down(start, MouseButton::Left, Default::default());
        cx.simulate_mouse_move(end, Some(MouseButton::Left), Default::default());
        draw(cx);
        s.update(cx, |s, cx| {
            s.ratio = 0.;
            cx.notify()
        });
        draw(cx);
        assert_eq!(center(cx, 0), end);
        key(cx, "escape");
        s.update(cx, |s, cx| {
            s.ratio = 0.5;
            cx.notify()
        });
        draw(cx);
        cx.simulate_mouse_move(start, None, Default::default());
        draw(cx);
        cx.simulate_mouse_up(start, MouseButton::Right, Default::default());
        assert!(s.read_with(cx, |s, _| s.events.is_empty()));
        cx.update(|w, cx| w.drag(start, end, cx));
        draw(cx);
        cx.simulate_mouse_up(start, MouseButton::Right, Default::default());
        assert_eq!(s.read_with(cx, |s, _| s.events.clone()), [0, 2]);
    }
    #[test]
    fn drag_uses_current_source_frame() {
        let mut drag = Drag::start(0, 10., 0.);
        drag.update(20., &[(0., 32.), (32., 32.)]);
        drag.update(20., &[(-20., 32.), (12., 32.)]);
        assert_eq!(drag.shift(0), 30.);
        assert_eq!(drag.drop_at(), Some((0, 1)));
    }
    #[test]
    fn drag_threshold_cancel_and_drop() {
        let spans = [(0., 32.), (32., 64.), (96., 32.)];
        for (from, delta, expected) in [(0, 3., None), (0, 4., Some(0)), (0, 60., Some(1)), (0, 120., Some(2)), (2, -120., Some(0))] {
            let mut drag = Drag::start(from, 0., spans[from].0);
            drag.update(delta, &spans);
            assert_eq!(drag.target, expected);
            if expected == Some(1) {
                assert_eq!(drag.shift(1), -32.);
                assert_eq!(drag.shift(2), 0.);
            }
            let mut order = vec!["a", "b", "c"];
            if let Some((a, b)) = drag.drop_at() {
                let item = order.remove(a);
                order.insert(b, item);
            }
            assert_eq!(
                order,
                match (from, expected) {
                    (0, Some(2)) => ["b", "c", "a"],
                    (0, Some(1)) => ["b", "a", "c"],
                    (2, Some(0)) => ["c", "a", "b"],
                    _ => ["a", "b", "c"],
                }
            );
            drag.cancel();
            drag.update(96., &spans);
            assert_eq!(drag.drop_at(), None);
        }
    }
}
