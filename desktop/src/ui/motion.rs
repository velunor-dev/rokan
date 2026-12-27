//! Timing comes from the current core theme. No spatial movement while inactive or reduced.
//! `selection` is the one sliding-selection track. It returns the start and length of the moving block, or None at
//! rest, when it only reads its state. It keeps the span it last drew the selection at, keyed by the caller's layout
//! hash, and asks `span` for the current selection's span only when the selection or that layout changes. A new
//! selection slides from the span last drawn, or from where the block is mid-flight, keeping the spring's velocity; a
//! new layout under the same selection only moves the target.
//! popover is the entry for every surface that enters and exits (menus, popovers, and ui::Modal's dialog lifecycle):
//! the first sample of each appearance starts hidden, in the same frame, so the surface always animates in. popup is its
//! raw sampler; desktop/clippy.toml allows it only here.
//! A menu samples `menu`, passes `Popup::place` to its positioner and moves by `rise`: it slides in from the trigger's
//! side, down when placed below it and up when flipped above, as the Mac PopupMotion does. `menu` holds the appearance
//! hidden, asking for frames, until the positioner has placed the surface once, then starts it from its first hidden
//! sample, so a menu created on demand (whose popup measures its anchor a frame before it places) neither shows
//! unplaced nor slides from the wrong side. The placement is forgotten once the menu has faded out. Menus do not scale
//! their width, which would reflow their rows.
//! desktop/clippy.toml keeps the gpui-base spring inside this file and `selection` inside the strip and row components.
//! `fade` shows a small part of a control within `instant`. `travel` is how far something is on its way to a new place: it
//! starts anew with every id, and its caller stops asking once it is there. Both are there at once under reduced motion.
//! `page` is how much of a page or of a part shows while it comes in. `entrance` is that for a page of the window, with
//! how far below its place the page still is. `swap` is that for a part whose content changes in
//! place: the first content it sees is there at once.
//! `extent` is the width or height of a part that the user opens or closes: it moves there from `shown`, or is there at
//! once when nobody asked for the change. Sent back on its way, it turns where it is.
//! `feedback` is the one hover and press colour transition: `instant` on the enter curve, the end state at once in an
//! inactive window or under reduced motion, and the exact target at rest. `Feedback` paints it under a control's content
//! (it must be the control's first child, as the fill paints in child order) and tracks the pointer with its own
//! hitbox, so a row stays lit while the pointer is over a button inside it; `lit` drives it from outside instead, as a
//! menu's cursor does, appearing at once and fading out over `press`. A press ends on any left release or on a move
//! that reports the left button up, so a release between draws or outside the window does not leave it pressed. A dark
//! row fades to the colour it last showed, so a menu changing its highlight colour leaves rows that stay dark at rest.
//! Its pointer state is keyed by the element id, so two siblings under one id would share it and relight each other
//! every frame: rows without an id of their own get
//! no `Feedback` (see ui::selectable).
use super::*;
use base::motion::{self, Easing, MotionStatus, Presence, Spring, Transition};
use gpui_kit::{
    AbsoluteLength, DispatchPhase, Element, GlobalElementId, Hitbox, HitboxBehavior, Hsla, InspectorElementId, LayoutId, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, Refineable, Style, StyleRefinement,
};
use rokan_app::{
    settings::ReduceMotion,
    theme::{MotionCurve, MotionTokens},
};
use std::{cell::Cell, rc::Rc, time::Duration};
pub fn active(w: &Window) -> bool {
    w.is_window_active() && w.visibility().is_visible()
}
#[allow(clippy::disallowed_methods)]
pub(super) fn reduced(cx: &App) -> bool {
    cx.reduce_motion()
}
/// Without a GPU every frame costs the processor, so following the system means less motion there.
pub(crate) fn preference(chosen: ReduceMotion, software: bool) -> base::ReduceMotionPreference {
    match chosen {
        ReduceMotion::System if !software => base::ReduceMotionPreference::System,
        ReduceMotion::Off => base::ReduceMotionPreference::Allow,
        _ => base::ReduceMotionPreference::Reduce,
    }
}
pub fn enabled(w: &Window, cx: &App) -> bool {
    active(w) && !reduced(cx)
}
pub(super) fn policy(seconds: f64, curve: MotionCurve, w: &Window) -> Transition {
    Transition::new(if active(w) { Duration::from_secs_f64(seconds) } else { Duration::ZERO }).easing(easing(curve))
}
pub(super) fn easing(curve: MotionCurve) -> Easing {
    Easing::CubicBezier {
        x1: curve.x1 as f32,
        y1: curve.y1 as f32,
        x2: curve.x2 as f32,
        y2: curve.y2 as f32,
    }
}
#[allow(clippy::disallowed_methods)]
fn slide(id: ElementId, target: f32, m: MotionTokens, w: &mut Window, cx: &mut App) -> f32 {
    motion::spring(
        id,
        target,
        Spring::new(Duration::from_secs_f64(m.slide_response))
            .with_damping(m.slide_damping_fraction as f32)
            .with_travel(active(w)),
        w,
        cx,
    )
}

#[derive(Clone, Copy)]
struct Leg {
    from: [f32; 2],
    to: [f32; 2],
    base: f32,
}
#[derive(Clone, Copy)]
struct Track {
    selected: Option<usize>,
    layout: u64,
    drawn: Option<[f32; 2]>,
    goal: f32,
    leg: Option<Leg>,
}
pub fn selection(
    id: &ElementId,
    selected: Option<usize>,
    layout: u64,
    m: MotionTokens,
    w: &mut Window,
    cx: &mut App,
    span: impl FnOnce(&Window) -> [f32; 2],
) -> Option<[f32; 2]> {
    let mut span = Some(span);
    let mut measure = |w: &Window| selected.and(span.take()).map(|span| span(w));
    let state = w.use_keyed_state(id.clone(), cx, |w, _| Track {
        selected,
        layout,
        drawn: measure(w),
        goal: 0.,
        leg: None,
    });
    let mut track = *state.read(cx);
    if track.selected == selected && track.layout == layout && track.leg.is_none() {
        return None;
    }
    let place = |leg: Leg, goal: f32, at: f32| {
        let progress = (at - leg.base) / (goal - leg.base);
        [0, 1].map(|i| leg.from[i] + (leg.to[i] - leg.from[i]) * progress)
    };
    let moving = track.leg.is_some() || track.selected != selected;
    let mut at = if moving { slide(id.clone(), track.goal, m, w, cx) } else { track.goal };
    if track.selected != selected || track.layout != layout {
        let drawn = measure(w);
        if track.selected != selected {
            let from = track.leg.map(|leg| place(leg, track.goal, at)).or(track.drawn);
            track.leg = from.zip(drawn).map(|(from, to)| Leg { from, to, base: at });
            if track.leg.is_some() {
                track.goal += 1.;
                at = slide(id.clone(), track.goal, m, w, cx);
            }
        } else if let (Some(leg), Some(to)) = (track.leg.as_mut(), drawn) {
            leg.to = to;
        }
        (track.selected, track.layout, track.drawn) = (selected, layout, drawn);
    }
    track.leg = track.leg.filter(|_| at != track.goal);
    state.update(cx, |s, _| *s = track);
    track.leg.map(|leg| place(leg, track.goal, at))
}

pub fn page(id: impl Into<ElementId>, m: MotionTokens, w: &mut Window, cx: &mut App) -> f32 {
    let id = id.into();
    if reduced(cx) {
        let seen = w.use_keyed_state(id.clone(), cx, |_, _| false);
        let target = if *seen.read(cx) {
            1.
        } else {
            seen.update(cx, |s, _| *s = true);
            if active(w) {
                w.request_animation_frame();
                0.
            } else {
                1.
            }
        };
        return motion::transition(
            (id, "fade"),
            target,
            policy(m.reduced_fade, m.enter, w).reduced_motion(motion::ReducedMotion::Continue),
            w,
            cx,
        );
    }
    Presence::new(id, true).transition(policy(m.page, m.enter, w)).sample(w, cx).progress
}
pub fn entrance(m: MotionTokens, w: &mut Window, cx: &mut App) -> (f32, f32) {
    let shown = page("page", m, w, cx);
    (shown, if reduced(cx) { 0. } else { (1. - shown) * m.offset as f32 })
}
pub fn swap<T: PartialEq + 'static>(id: &'static str, shown: T, m: MotionTokens, w: &mut Window, cx: &mut App) -> f32 {
    let seen = w.use_keyed_state(id, cx, |_, _| (None, 0usize));
    let turn = seen.update(cx, |(last, turn), _| {
        if last.as_ref() != Some(&shown) {
            *turn += 1;
            *last = Some(shown);
        }
        *turn
    });
    if turn == 1 { 1. } else { page((id, turn), m, w, cx) }
}

pub struct Popup {
    pub id: ElementId,
    pub opacity: f32,
    pub scale: f32,
    pub offset: f32,
    below: Rc<Cell<Option<bool>>>,
}
impl Popup {
    pub fn place(&self) -> impl Fn(base::ResolvedPosition, gpui_kit::Bounds<Pixels>) + 'static {
        let below = self.below.clone();
        move |at, trigger| below.set(Some(at.bounds.top() >= trigger.bottom()))
    }
    pub fn rise(&self) -> f32 {
        if self.below.get() == Some(true) { -self.offset } else { self.offset }
    }
}
#[allow(clippy::disallowed_methods)]
pub fn popover(id: &ElementId, open: bool, m: MotionTokens, w: &mut Window, cx: &mut App) -> Popup {
    let mut first = false;
    w.use_keyed_state(ElementId::NamedChild(id.clone().into(), "enter".into()), cx, |_, _| first = true);
    if first && open {
        popup(id, false, m, w, cx);
    }
    popup(id, open, m, w, cx)
}
pub fn menu(id: &ElementId, open: bool, m: MotionTokens, w: &mut Window, cx: &mut App) -> Popup {
    let below = w.use_keyed_state((id.clone(), "below"), cx, |_, _| Rc::new(Cell::new(None))).read(cx).clone();
    let placed = below.get().is_some();
    if open && !placed {
        w.request_animation_frame();
    }
    let phase = if placed { "placed" } else { "placing" };
    let mut sample = popover(&ElementId::NamedChild(id.clone().into(), phase.into()), open && placed, m, w, cx);
    if !open && sample.opacity == 0. {
        below.set(None)
    }
    sample.below = below;
    sample
}
pub fn popup(id: &ElementId, open: bool, m: MotionTokens, w: &mut Window, cx: &mut App) -> Popup {
    let reduced = reduced(cx);
    let (duration, curve) = if open {
        (if reduced { m.reduced_fade } else { m.appear_opacity }, m.enter)
    } else {
        (if reduced { 0. } else { m.disappear }, m.exit)
    };
    let target = if open { 1. } else { 0. };
    let opacity = motion::transition(
        (id.clone(), "opacity"),
        target,
        policy(duration, curve, w).reduced_motion(motion::ReducedMotion::Continue),
        w,
        cx,
    );
    let progress = motion::transition(
        (id.clone(), "transform"),
        target,
        policy(if open { m.appear_transform } else { m.disappear }, curve, w),
        w,
        cx,
    );
    let delta = if reduced { 0. } else { 1. - progress };
    Popup {
        below: Rc::default(),
        id: id.clone(),
        opacity,
        scale: 1. - (1. - m.appear_scale as f32) * delta,
        offset: m.offset as f32 * delta,
    }
}

pub fn fade(id: impl Into<ElementId>, shown: bool, m: MotionTokens, w: &mut Window, cx: &mut App) -> f32 {
    motion::transition(id.into(), if shown { 1. } else { 0. }, policy(m.instant, m.enter, w), w, cx)
}
pub fn travel(id: impl Into<ElementId>, m: MotionTokens, w: &mut Window, cx: &mut App) -> f32 {
    Presence::new(id.into(), true)
        .transition(policy(m.appear_transform, m.move_curve, w))
        .sample(w, cx)
        .progress
}
pub fn extent(id: impl Into<ElementId>, target: f32, shown: f32, asked: bool, m: MotionTokens, w: &mut Window, cx: &mut App) -> f32 {
    let seconds = match asked {
        false => 0.,
        true if target < shown => m.collapse,
        true => m.appear_transform,
    };
    motion::transition(id.into(), target, policy(seconds, m.enter, w), w, cx)
}

pub(super) fn feedback(id: impl Into<ElementId>, target: Hsla, seconds: f64, m: MotionTokens, w: &mut Window, cx: &mut App) -> Hsla {
    let id = id.into();
    let sample = motion::transition_with_status(id.clone(), target, policy(seconds, m.enter, w), w, cx);
    if matches!(sample.status, MotionStatus::Running | MotionStatus::Delayed) {
        sample.value
    } else {
        target
    }
}

#[derive(Clone, Copy, Default)]
pub struct Pointer {
    over: bool,
    down: bool,
    shown: Option<Hsla>,
}
pub struct Feedback {
    pub(super) fill: Hsla,
    press: Option<Hsla>,
    radius: AbsoluteLength,
    outline: Option<Pixels>,
    lit: Option<bool>,
    motion: MotionTokens,
}
impl Feedback {
    pub(super) fn new(fill: Hsla, radius: AbsoluteLength, motion: MotionTokens) -> Self {
        Self {
            fill,
            press: None,
            radius,
            outline: None,
            lit: None,
            motion,
        }
    }
    pub(super) fn press(mut self, press: Hsla) -> Self {
        self.press = Some(press);
        self
    }
    pub(super) fn outline(mut self, width: f32) -> Self {
        self.outline = Some(px(width));
        self
    }
    pub(super) fn lit(mut self, lit: bool) -> Self {
        self.lit = Some(lit);
        self
    }
}
impl Element for Feedback {
    type RequestLayoutState = (Hsla, Rc<Cell<Pointer>>);
    type PrepaintState = Option<Hitbox>;

    fn id(&self) -> Option<ElementId> {
        Some("feedback".into())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        w: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let pointer = w.with_element_state(id.unwrap(), |kept: Option<Rc<Cell<Pointer>>>, _| {
            let kept = kept.unwrap_or_default();
            (kept.clone(), kept)
        });
        let Pointer { over, down, shown } = pointer.get();
        let lit = self.lit.unwrap_or(over);
        let shown = shown.unwrap_or(self.fill);
        let target = match self.press {
            Some(press) if down && over => press,
            _ if lit => self.fill,
            _ => shown.opacity(0.),
        };
        pointer.set(Pointer {
            shown: Some(if target.a > 0. { target } else { shown }),
            ..pointer.get()
        });
        let seconds = match self.lit {
            Some(true) => 0.,
            Some(false) => self.motion.press,
            None => self.motion.instant,
        };
        let color = feedback("fill", target, seconds, self.motion, w, cx);
        let mut style = Style::default();
        style.refine(&StyleRefinement::default().absolute().inset_0());
        (w.request_layout(style, None, cx), (color, pointer))
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: gpui_kit::Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        w: &mut Window,
        _: &mut App,
    ) -> Option<Hitbox> {
        (self.lit.is_none() || self.press.is_some()).then(|| w.insert_hitbox(bounds, HitboxBehavior::Normal))
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: gpui_kit::Bounds<Pixels>,
        (color, pointer): &mut Self::RequestLayoutState,
        hitbox: &mut Option<Hitbox>,
        w: &mut Window,
        cx: &mut App,
    ) {
        if color.a > 0. {
            let radius = self.radius.to_pixels(w.rem_size());
            w.paint_quad(match self.outline {
                Some(width) => gpui_kit::quad(bounds, radius, gpui_kit::transparent_black(), width, *color, Default::default()),
                None => gpui_kit::fill(bounds, *color).corner_radii(radius),
            })
        }
        let Some(hitbox) = hitbox.take() else { return };
        let view = w.current_view();
        let set = move |pointer: &Rc<Cell<Pointer>>, next: Pointer, cx: &mut App| {
            let last = pointer.replace(next);
            if (last.over, last.down) != (next.over, next.down) {
                cx.notify(view)
            }
        };
        let now = Pointer {
            over: hitbox.is_hovered(w) && !cx.has_active_drag(),
            ..pointer.get()
        };
        if now.over != pointer.get().over {
            let pointer = pointer.clone();
            w.defer(cx, move |_, cx| set(&pointer, now, cx));
        }
        let moved = (pointer.clone(), hitbox.clone());
        w.on_mouse_event(move |event: &MouseMoveEvent, phase, w, cx| {
            let (pointer, hitbox) = &moved;
            if phase == DispatchPhase::Capture {
                let over = hitbox.is_hovered(w) && !cx.has_active_drag();
                let down = pointer.get().down && event.pressed_button == Some(gpui_kit::MouseButton::Left);
                set(pointer, Pointer { over, down, ..pointer.get() }, cx)
            }
        });
        if self.press.is_none() {
            return;
        }
        let pressed = pointer.clone();
        w.on_mouse_event(move |event: &MouseDownEvent, phase, w, cx| {
            if phase == DispatchPhase::Bubble && event.button == gpui_kit::MouseButton::Left && hitbox.is_hovered(w) {
                set(&pressed, Pointer { down: true, ..pressed.get() }, cx)
            }
        });
        let released = pointer.clone();
        w.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
            if phase == DispatchPhase::Capture && event.button == gpui_kit::MouseButton::Left {
                set(&released, Pointer { down: false, ..released.get() }, cx)
            }
        });
    }
}

pub(super) fn press(button: base::Button, id: ElementId, m: MotionTokens, icon: bool, height: f32, w: &mut Window, cx: &mut App) -> (base::Button, bool) {
    if button.is_disabled() {
        return (button, false);
    }
    let down = w.use_keyed_state(ElementId::NamedChild(id.clone().into(), "pressed".into()), cx, |_, _| false);
    let pressed = *down.read(cx) && enabled(w, cx);
    let target = if !pressed {
        1.
    } else if icon {
        m.icon_press_scale as f32
    } else {
        m.press_scale as f32
    };
    let scale = motion::transition((id, "press"), target, policy(if pressed { m.press } else { m.release }, m.enter, w), w, cx);
    let held = *down.read(cx);
    let release = down.clone();
    let reset = move |_: &gpui_kit::MouseUpEvent, _: &mut Window, cx: &mut App| {
        if *release.read(cx) {
            release.update(cx, |s, cx| {
                *s = false;
                cx.notify()
            });
        }
    };
    let button = button
        .on_mouse_down(gpui_kit::MouseButton::Left, move |_, _, cx| {
            down.update(cx, |s, cx| {
                *s = true;
                cx.notify()
            })
        })
        .on_mouse_up(gpui_kit::MouseButton::Left, reset.clone())
        .on_mouse_up_out(gpui_kit::MouseButton::Left, reset)
        .when(scale != 1., |b| {
            let inset = px(height * (1. - scale) * 0.5);
            b.h(px(height * scale)).my(inset).when(icon, |b| b.w(px(height * scale)).mx(inset))
        });
    (button, held)
}

#[derive(IntoElement)]
pub(super) struct ToolbarButton {
    pub(super) button: base::Button,
    pub(super) id: ElementId,
    pub(super) motion: MotionTokens,
    pub(super) height: f32,
    pub(super) icon: bool,
}
impl RenderOnce for ToolbarButton {
    fn render(self, w: &mut Window, cx: &mut App) -> impl IntoElement {
        press(self.button, self.id, self.motion, self.icon, self.height, w, cx).0
    }
}

pub const HEIGHT_LIMIT: usize = 50;
pub fn fold(open: bool, m: MotionTokens, w: &Window, cx: &App) -> Transition {
    let duration = match (open, reduced(cx)) {
        (true, true) => m.reduced_fade,
        (false, true) => 0.,
        (true, false) => m.expand,
        (false, false) => m.collapse,
    };
    policy(duration, if open { m.enter } else { m.exit }, w).reduced_motion(motion::ReducedMotion::Continue)
}
pub fn row_delay(index: usize, m: MotionTokens) -> Duration {
    Duration::from_secs_f64(m.row_delay * index.min(m.row_delay_limit as usize) as f64)
}
pub fn row_progress(progress: f32, index: usize, count: usize, m: MotionTokens) -> f32 {
    if count > HEIGHT_LIMIT || progress == 1. {
        return progress;
    }
    ((progress as f64 * m.expand - row_delay(index, m).as_secs_f64()) / m.row).clamp(0., 1.) as f32
}

#[derive(Clone, Copy)]
pub struct Expansion {
    pub progress: f32,
    open: bool,
    animate: bool,
    rows: usize,
    m: MotionTokens,
}
pub fn expansion(id: impl Into<ElementId>, open: bool, m: MotionTokens, w: &mut Window, cx: &mut App) -> Expansion {
    Expansion {
        progress: motion::transition(id.into(), if open { 1. } else { 0. }, fold(open, m, w, cx), w, cx),
        open,
        animate: enabled(w, cx),
        rows: 0,
        m,
    }
}
impl Expansion {
    pub fn rows(mut self, count: usize) -> Self {
        self.rows = count;
        self.animate &= count <= HEIGHT_LIMIT;
        self
    }
    pub fn shown(self) -> bool {
        self.progress > 0.
    }
    pub fn full_height(self) -> bool {
        self.progress == 1. || self.open && !self.animate
    }
    pub fn height(self, full: f32) -> f32 {
        if self.animate {
            full * self.progress
        } else if self.shown() {
            full
        } else {
            0.
        }
    }
    pub fn body(self, id: impl Into<ElementId>, content: impl IntoElement) -> super::Folded {
        super::folded(id, self.open, content)
    }
    pub fn clip(self, id: impl Into<ElementId>, body: gpui_kit::Div, full: f32) -> super::Folded {
        self.body(
            id,
            body.when(self.animate && self.progress < 1., |e| e.max_h(px(full * self.progress)).overflow_hidden()),
        )
    }
    pub fn reveal(self, id: impl Into<ElementId>, body: gpui_kit::Div, full: f32) -> super::Folded {
        self.clip(id, body.opacity(self.progress), full)
    }
    pub fn row(self, index: usize, count: usize) -> f32 {
        if self.open && self.animate {
            row_progress(self.progress, index, count, self.m)
        } else {
            self.progress
        }
    }
    pub fn fades(self, name: &'static str, group: usize, w: &mut Window, cx: &mut App) -> Fades {
        let limit = self.m.row_delay_limit as usize + 1;
        let steps = if self.animate {
            (0..self.rows.min(limit))
                .map(|i| {
                    let delay = if self.open { row_delay(i, self.m) } else { Duration::ZERO };
                    motion::transition(
                        ElementId::from((name, group * limit + i)),
                        if self.open { 1. } else { 0. },
                        policy(self.m.row, self.m.enter, w).delay(delay),
                        w,
                        cx,
                    )
                })
                .collect()
        } else {
            vec![]
        };
        Fades {
            progress: self.progress,
            steps,
        }
    }
}
#[derive(Clone)]
pub struct Fades {
    progress: f32,
    steps: Vec<f32>,
}
impl Fades {
    pub fn row(&self, index: usize) -> f32 {
        self.steps.get(index).or(self.steps.last()).copied().unwrap_or(self.progress)
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::*;
    #[gpui_kit::test]
    fn a_menu_stays_hidden_until_placed_then_slides_in_from_its_side(cx: &mut TestAppContext) {
        struct Probe(bool, Option<bool>, Vec<(f32, f32)>);
        impl Render for Probe {
            fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                let sample = super::menu(&"probe".into(), self.0, rokan_app::theme::MOTION, w, cx);
                self.2.push((sample.opacity, sample.rise()));
                if let Some(below) = self.1 {
                    let trigger = gpui_kit::Bounds::new(point(px(0.), px(100.)), gpui_kit::size(px(10.), px(10.)));
                    let top = px(if below { 120. } else { 20. });
                    let bounds = gpui_kit::Bounds::new(point(px(0.), top), gpui_kit::size(px(50.), px(50.)));
                    sample.place()(base::ResolvedPosition { bounds, placement: None }, trigger);
                }
                div()
            }
        }
        cx.update(base::init);
        let (view, cx) = cx.add_window_view(|_, _| Probe(false, None, vec![]));
        cx.update(|w, _| w.activate_window());
        draw(cx);
        let run = |cx: &mut VisualTestContext, open: bool, below: Option<bool>| {
            view.update(cx, |p, cx| {
                (p.0, p.1) = (open, below);
                p.2.clear();
                cx.notify()
            });
            draw(cx);
            for _ in 0..30 {
                frame(cx, std::time::Duration::from_millis(16));
            }
            view.read_with(cx, |p, _| p.2.clone())
        };
        assert!(run(cx, true, None).iter().all(|s| s.0 == 0.), "hidden until placed");
        for below in [false, true] {
            let seen = run(cx, true, Some(below));
            let shown: Vec<_> = seen.iter().filter(|s| s.0 > 0.).collect();
            assert!(shown.iter().any(|s| s.0 < 1. && s.1 != 0.), "{seen:?}");
            assert!(shown.iter().all(|s| (s.1 < 0.) == below || s.1 == 0.), "below {below}: {seen:?}");
            assert_eq!(*seen.last().unwrap(), (1., 0.));
            assert_eq!(run(cx, false, None).last().unwrap().0, 0.);
        }
    }

    #[test]
    fn software_rendering_reduces_motion_unless_it_is_asked_for() {
        use super::{ReduceMotion, preference};
        use base::ReduceMotionPreference as Is;
        for (chosen, gpu, software) in [
            (ReduceMotion::System, Is::System, Is::Reduce),
            (ReduceMotion::On, Is::Reduce, Is::Reduce),
            (ReduceMotion::Off, Is::Allow, Is::Allow),
        ] {
            assert_eq!([preference(chosen, false), preference(chosen, true)], [gpu, software]);
        }
    }
    #[gpui_kit::test]
    fn motion_is_enabled_only_in_an_active_window_without_reduce_motion(cx: &mut TestAppContext) {
        let (_, cx) = fixture(cx, 100, |_, _| div());
        let enabled = |cx: &mut VisualTestContext| cx.update(|w, cx| super::enabled(w, cx));
        assert!(enabled(cx));
        cx.update(|_, cx| base::set_reduce_motion_preference(base::ReduceMotionPreference::Reduce, cx));
        assert!(!enabled(cx));
        cx.update(|_, cx| base::set_reduce_motion_preference(base::ReduceMotionPreference::Allow, cx));
        assert!(enabled(cx));
        cx.deactivate_window();
        assert!(!enabled(cx));
    }
}
