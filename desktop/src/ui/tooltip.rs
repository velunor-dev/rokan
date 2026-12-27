//! `tooltip` wraps any trigger, and buttons and clipped text add `Hover` too: an absolute child over the trigger whose
//! one hitbox and one mouse-move listener paint the hover fill, brighten the glyph it holds and time the tooltip.
//! One slot per thread holds the trigger that owns the tooltip, keyed by window and element path, with its pending
//! delay task and whether its tip shows. Ownership is settled once per frame: every Hover painted under the pointer
//! offers itself, and after the frame the smallest one (the innermost of nested triggers; the first
//! painted on a tie, which is the trigger inside a `tooltip` wrapper) takes the slot. A frame that laid out the owner
//! without it under the pointer (left, hidden, scrolled away or covered) empties the slot; an
//! owner a retained view did not draw again keeps it unless a smaller trigger offers itself. Taking or emptying the slot
//! drops the old delay task and tip, and a frame that changes nothing schedules nothing, so a shown tip comes to rest.
//! The owner alone adds exit and press listeners; a press drops the task and tip until the pointer leaves. Each `Hover`
//! keeps a `Life` in its element state; when the trigger stops being laid out (disabled or removed) GPUI drops it, which
//! empties the slot the same way. The owner's prepaint submits the `Tip` just above the popups of its own layer (a
//! dialog's tip above that dialog, under any dialog stacked on it, whose occluding backdrop also keeps the pointer from
//! the triggers below), behind a `Gate` that paints it only if that frame's paint found the owner foremost under the
//! pointer, as prepaint cannot see hover yet.
//! Placement follows the Mac TooltipHost: the tip hangs `radius` below the trigger with its left edge at the pointer's x
//! when it showed, flips above when it does not fit below and there is more room above, is cut to the height of the
//! side it takes (the dropdown list rule, Dropdown.listFrame), is clamped into the window, and wraps at the window width
//! or `detail_max`. Where neither side of the trigger has room for one line, as for a trigger filling the window, the
//! tip hangs from the pointer instead, by the same rule, so it never vanishes as the Mac's would. It takes no hitbox, so
//! clicks pass through it, and as it sits outside the trigger, moving the pointer onto it leaves the trigger and hides it.
//! Delay, warm-up and fade come from the motion tokens, shadow and edge from the tooltip elevation. A tooltip fades in
//! over `tooltip_fade` (at once in an inactive window or under reduced motion); the fade's state lives in the Hover
//! element, as the Tip is rebuilt every frame. Within `tooltip_warmup` of a shown tooltip hiding, the next trigger in
//! the same window shows its own without the delay, unless it is the trigger that just hid, as the Mac TooltipHost does.
//! Hovering and showing a tip are decided apart: `live` alone says whether a trigger is hovered, which lights it in any
//! window as Windows apps do, and `tips` alone says whether the window may show a tip (only the active one, like the
//! Mac's key-window tracking areas). Settling in a window that may not show one drops the owner's task and tip but keeps
//! the owner; once the window is active again the owner waits its delay afresh, unless a press is resting it.
//! Screenshots add `pinned` over a trigger: it shows that trigger's tip as if the pointer had rested on its centre past
//! the delay and the fade (where the Mac shots point), through the same bubble, placement and layer, without the slot.
//! The text beside a pointer that drags something is one too, as `tips` shows none during a drag.
//! `tooltip` cannot see whether its trigger is disabled, so a button takes its tip through its own `help`, which leaves
//! with the button's disabled state; the wrapper is for content that is no control, or for a tip that explains why a
//! control is disabled.
use super::*;
use gpui_kit::{
    AnyElement, AvailableSpace, Bounds, DispatchPhase, Element, EntityId, GlobalElementId, Hitbox, HitboxBehavior, Hsla, InspectorElementId, LayoutId,
    MouseDownEvent, MouseExitEvent, MouseMoveEvent, Pixels, Point, Refineable, Size, Stateful, Style, StyleRefinement, Svg, Task, WindowId,
};
use std::{
    cell::RefCell,
    time::{Duration, Instant},
};

#[derive(Clone)]
pub(super) struct Tip {
    text: SharedString,
    x: f32,
    y: f32,
    radius: f32,
    font: f32,
    bg: gpui_kit::Hsla,
    ink: gpui_kit::Hsla,
    line: f32,
    edge: gpui_kit::Hsla,
    shadows: Vec<gpui_kit::BoxShadow>,
    widest: f32,
    opacity: f32,
    motion: rokan_app::theme::MotionTokens,
}

impl Tip {
    pub(super) fn clipped(mut self, id: impl Into<ElementId>, text: SharedString) -> Clipped {
        self.text = text.clone();
        Clipped {
            id: id.into(),
            text: text.clone(),
            shown: Some(text),
            body: div().truncate(),
            tip: self,
        }
    }
    pub(super) fn new(text: SharedString, t: &Theme) -> Self {
        let m = &t.metrics;
        let (edge, shadows) = elevation(t.elevation.tooltip, t);
        Self {
            line: m.separator,
            edge,
            shadows,
            widest: m.detail_max,
            opacity: 1.,
            text,
            x: m.spacing[1],
            y: m.spacing[0],
            radius: m.radius,
            font: m.caption,
            bg: t.color(PanelRaised),
            ink: t.color(TextEmphasis),
            motion: t.motion,
        }
    }

    fn bubble(&self) -> Stateful<gpui_kit::Div> {
        let text = self.text.clone();
        div()
            .id("tooltip")
            .debug_selector(move || format!("tooltip: {text}"))
            .px(px(self.x))
            .py(px(self.y))
            .rounded(px(self.radius))
            .bg(self.bg)
            .border(px(self.line))
            .border_color(self.edge)
            .shadow(self.shadows.clone())
            .opacity(self.opacity)
            .text_size(px(self.font))
            .text_color(self.ink)
            .child(self.text.clone())
    }
}

fn place(trigger: Bounds<Pixels>, at: Point<Pixels>, size: Size<Pixels>, gap: Pixels, line: Pixels, window: Size<Pixels>) -> Bounds<Pixels> {
    let room = |top: Pixels, bottom: Pixels| (f32::from(window.height - bottom - gap).max(0.), f32::from(top - gap).max(0.));
    let height = f32::from(size.height);
    let (below, above) = room(trigger.top(), trigger.bottom());
    let (top, bottom) = if below.max(above) < height.min(f32::from(line)) {
        (at.y, at.y)
    } else {
        (trigger.top(), trigger.bottom())
    };
    let (below, above) = room(top, bottom);
    let x = f32::from(at.x).min(f32::from(window.width - size.width)).max(0.);
    let down = height <= below || below >= above;
    let height = height.min(if down { below } else { above });
    let y = if down { bottom + gap } else { top - gap - px(height) };
    Bounds::new(gpui_kit::point(px(x), y), gpui_kit::size(size.width, px(height)))
}

type Key = (WindowId, GlobalElementId);

#[derive(Clone)]
struct Owner {
    key: Key,
    view: EntityId,
    area: f32,
    motion: rokan_app::theme::MotionTokens,
}

struct Frame {
    window: WindowId,
    best: Option<Owner>,
    seen: bool,
}

#[derive(Default)]
struct Pointer {
    on: Option<Owner>,
    at: Point<Pixels>,
    shown: bool,
    rest: bool,
    wait: Option<Task<()>>,
    hidden: Option<(Instant, Key)>,
    frames: Vec<Frame>,
}

impl Pointer {
    fn owns(&self, key: &Key) -> bool {
        self.on.as_ref().is_some_and(|on| on.key == *key)
    }
    fn mute(&mut self, now: Instant) -> bool {
        self.wait = None;
        let shown = std::mem::take(&mut self.shown);
        if shown {
            self.hidden = self.on.as_ref().map(|on| (now, on.key.clone()));
        }
        shown
    }
    fn release(&mut self, now: Instant) -> Option<Owner> {
        self.mute(now);
        self.rest = false;
        self.on.take()
    }
}

struct Life(Key, gpui_kit::BackgroundExecutor);
impl Drop for Life {
    fn drop(&mut self) {
        let now = self.1.now();
        let _ = POINTER.try_with(|p| {
            let mut p = p.borrow_mut();
            if p.owns(&self.0) {
                p.release(now);
            }
        });
    }
}

fn fade(m: rokan_app::theme::MotionTokens, w: &mut Window, cx: &mut App) -> f32 {
    let mut first = false;
    w.use_keyed_state("tip-enter", cx, |_, _| first = true);
    let policy = motion::policy(m.tooltip_fade, m.enter, w);
    if first {
        base::motion::transition("tip-fade", 0., policy.clone(), w, cx);
    }
    base::motion::transition("tip-fade", 1., policy, w, cx)
}

thread_local! {
    static POINTER: RefCell<Pointer> = RefCell::default();
}

fn pointed(window: WindowId, id: &GlobalElementId) -> bool {
    POINTER.with_borrow(|p| p.on.as_ref().is_some_and(|on| on.key.0 == window && on.key.1 == *id))
}

fn visit(w: &mut Window, cx: &mut App, f: impl FnOnce(&mut Frame)) {
    let window = w.window_handle().window_id();
    let first = POINTER.with_borrow_mut(|p| {
        let at = p.frames.iter().position(|frame| frame.window == window);
        let first = at.is_none();
        let at = at.unwrap_or_else(|| {
            p.frames.push(Frame {
                window,
                best: None,
                seen: false,
            });
            p.frames.len() - 1
        });
        f(&mut p.frames[at]);
        first
    });
    if first {
        w.defer(cx, move |w, cx| resolve(window, w, cx))
    }
}

fn foremost(key: &Key) -> bool {
    POINTER.with_borrow(|p| {
        p.frames
            .iter()
            .any(|f| f.window == key.0 && f.best.as_ref().is_some_and(|best| best.key == *key))
    })
}

fn resolve(window: WindowId, w: &mut Window, cx: &mut App) {
    let next = POINTER.with_borrow_mut(|p| {
        let Frame { best, seen, .. } = p.frames.swap_remove(p.frames.iter().position(|f| f.window == window)?);
        Some(match &p.on {
            Some(on) if on.key.0 == window && !seen => best.filter(|best| best.area < on.area).or_else(|| p.on.clone()),
            Some(on) if on.key.0 != window && best.is_none() => return None,
            _ => best,
        })
    });
    if let Some(next) = next {
        settle(next, w, cx)
    }
}

fn tips(w: &Window) -> bool {
    w.is_window_active()
}

fn settle(next: Option<Owner>, w: &mut Window, cx: &mut App) {
    let (now, at, tips) = (cx.background_executor().now(), w.mouse_position(), tips(w));
    let (left, muted, wait) = POINTER.with_borrow_mut(|p| {
        let left = (p.on.as_ref().map(|on| &on.key) != next.as_ref().map(|next| &next.key)).then(|| {
            let left = p.release(now);
            let warm = tips
                && next.as_ref().is_some_and(|next| {
                    p.hidden.as_ref().is_some_and(|(hidden, last)| {
                        last.0 == next.key.0 && *last != next.key && now.duration_since(*hidden).as_secs_f64() < next.motion.tooltip_warmup
                    })
                });
            if warm {
                (p.shown, p.at) = (true, at);
            }
            left.map(|left| left.view)
        });
        p.on = next.clone();
        let muted = !tips && p.mute(now);
        (left, muted, tips && p.on.is_some() && p.wait.is_none() && !p.shown && !p.rest)
    });
    let Some(Owner { view, motion, .. }) = next else {
        if let Some(Some(left)) = left {
            cx.notify(left)
        }
        return;
    };
    if let Some(left) = left.flatten().filter(|left| *left != view) {
        cx.notify(left)
    }
    if left.is_some() || muted {
        cx.notify(view);
    }
    if wait {
        let delay = Duration::from_secs_f64(motion.tooltip_delay);
        let wait = w.spawn(cx, async move |cx| {
            cx.background_executor().timer(delay).await;
            cx.update(|w, cx| {
                let at = w.mouse_position();
                POINTER.with_borrow_mut(|p| (p.shown, p.at) = (true, at));
                cx.notify(view)
            })
            .ok();
        });
        POINTER.with_borrow_mut(|p| p.wait = Some(wait));
    }
}

fn hide(key: &Key, view: EntityId, cx: &mut App) {
    let now = cx.background_executor().now();
    let shown = POINTER.with_borrow_mut(|p| {
        if !p.owns(key) {
            return false;
        }
        p.rest = true;
        p.mute(now)
    });
    if shown {
        cx.notify(view)
    }
}

struct Gate(Option<Key>, AnyElement);
impl Element for Gate {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, w: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        (self.1.request_layout(w, cx), ())
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), w: &mut Window, cx: &mut App) {
        self.1.prepaint(w, cx);
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), _: &mut (), w: &mut Window, cx: &mut App) {
        if self.0.as_ref().is_none_or(foremost) {
            self.1.paint(w, cx)
        }
    }
}

pub(super) struct Hover {
    tip: Tip,
    fill: Option<(Hsla, Pixels)>,
    glyph: Option<(Svg, Hsla)>,
    forced: bool,
    pinned: bool,
    pointed: bool,
}

impl Hover {
    pub(super) fn new(tip: Tip) -> Self {
        Self {
            tip,
            fill: None,
            glyph: None,
            forced: false,
            pinned: false,
            pointed: false,
        }
    }
    pub(super) fn fill(mut self, fill: Hsla, radius: f32) -> Self {
        self.fill = Some((fill, px(radius)));
        self
    }
    pub(super) fn glyph(mut self, glyph: Svg, lit: Hsla) -> Self {
        self.glyph = Some((glyph, lit));
        self
    }
    pub(super) fn forced(mut self, forced: bool) -> Self {
        self.forced = forced;
        self
    }
}

fn live(hitbox: &Hitbox, w: &Window, cx: &App) -> bool {
    hitbox.is_hovered(w) && !cx.has_active_drag()
}

impl Element for Hover {
    type RequestLayoutState = (Option<AnyElement>, Option<Hsla>);
    type PrepaintState = Option<Hitbox>;

    fn id(&self) -> Option<ElementId> {
        Some("hover".into())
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
        let window = w.window_handle().window_id();
        let clock = cx.background_executor().clone();
        self.pointed = !self.pinned
            && id.is_some_and(|id| {
                w.with_element_state(id, |life: Option<Life>, _| ((), life.unwrap_or_else(|| Life((window, id.clone()), clock))));
                pointed(window, id)
            });
        if self.pointed {
            visit(w, cx, |f| f.seen = true);
        }
        let lit = self.forced || self.pointed;
        let m = self.tip.motion;
        let fill = self
            .fill
            .map(|(fill, _)| motion::feedback("fill", if lit { fill } else { fill.opacity(0.) }, m.instant, m, w, cx));
        let mut glyph = self
            .glyph
            .take()
            .map(|(svg, ink)| if lit { svg.text_color(ink) } else { svg }.into_any_element());
        let child = glyph.as_mut().map(|g| g.request_layout(w, cx));
        let mut style = Style::default();
        style.refine(&StyleRefinement::default().absolute().inset_0().flex().items_center().justify_center());
        (w.request_layout(style, child, cx), (glyph, fill))
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (glyph, _): &mut Self::RequestLayoutState,
        w: &mut Window,
        cx: &mut App,
    ) -> Option<Hitbox> {
        if let Some(glyph) = glyph {
            glyph.prepaint(w, cx);
        }
        let at = if self.pinned {
            Some(bounds.center())
        } else {
            POINTER.with_borrow(|p| p.shown.then_some(p.at)).filter(|_| self.pointed && tips(w))
        };
        if let (Some(at), Some(id)) = (at, id) {
            let tip = Tip {
                opacity: if self.pinned { 1. } else { fade(self.tip.motion, w, cx) },
                ..self.tip.clone()
            };
            let (window, frame) = (w.viewport_size(), crate::frame::insets(w));
            let window = gpui_kit::size(window.width - frame.right, window.height - frame.bottom);
            let natural = f32::from(super::key_value::text_width(&tip.text, px(tip.font), w)) + 2. * (tip.x + tip.line);
            let width = px(natural.ceil().min(tip.widest).min(f32::from(window.width)));
            let key = (!self.pinned).then(|| (w.window_handle().window_id(), id.clone()));
            let gate = |height: Option<Pixels>| {
                let bubble = tip
                    .bubble()
                    .w(width)
                    .when_some(height, |b, height| b.h(height).overflow_hidden())
                    .when(self.pinned, |b| b.debug_selector(|| "tooltip-shot".into()));
                Gate(key.clone(), bubble.into_any_element()).into_any_element()
            };
            let mut bubble = gate(None);
            let size = bubble.layout_as_root(gpui_kit::size(AvailableSpace::Definite(width), AvailableSpace::MinContent), w, cx);
            let mut style = w.text_style();
            style.font_size = px(tip.font).into();
            let line = style.line_height_in_pixels(w.rem_size()) + px(2. * (tip.y + tip.line));
            let frame = place(bounds, at, size, px(tip.radius), line, window);
            if frame.size.height < size.height {
                bubble = gate(Some(frame.size.height));
                bubble.layout_as_root(frame.size.map(AvailableSpace::Definite), w, cx);
            }
            w.defer_draw(bubble, frame.origin, base::layer_priority(base::POPUP_PRIORITY + 1), None);
        }
        (!self.pinned).then(|| w.insert_hitbox(bounds, HitboxBehavior::Normal))
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (glyph, fill): &mut Self::RequestLayoutState,
        hitbox: &mut Option<Hitbox>,
        w: &mut Window,
        cx: &mut App,
    ) {
        if let (Some(fill), Some((_, radius))) = (fill.filter(|fill| fill.a > 0.), self.fill) {
            w.paint_quad(gpui_kit::fill(bounds, fill).corner_radii(radius))
        }
        if let Some(glyph) = glyph {
            glyph.paint(w, cx)
        }
        let (Some(hitbox), Some(id)) = (hitbox.take(), id) else {
            return;
        };
        let (key, view): (Key, _) = ((w.window_handle().window_id(), id.clone()), w.current_view());
        let hovered = live(&hitbox, w, cx);
        if hovered {
            let owner = Owner {
                key: key.clone(),
                view,
                area: f32::from(bounds.size.width) * f32::from(bounds.size.height),
                motion: self.tip.motion,
            };
            visit(w, cx, |f| {
                if f.best.as_ref().is_none_or(|best| owner.area < best.area) {
                    f.best = Some(owner)
                }
            });
        }
        if self.pointed {
            let exit = key.clone();
            w.on_mouse_event(move |_: &MouseExitEvent, phase, w, cx| {
                if phase == DispatchPhase::Capture && POINTER.with_borrow(|p| p.owns(&exit)) {
                    settle(None, w, cx)
                }
            });
            w.on_mouse_event(move |_: &MouseDownEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture {
                    hide(&key, view, cx)
                }
            });
        }
        w.on_mouse_event(move |_: &MouseMoveEvent, phase, w, cx| {
            if phase == DispatchPhase::Capture && live(&hitbox, w, cx) != hovered {
                cx.notify(view)
            }
        });
    }
}

pub struct Clipped {
    id: ElementId,
    text: SharedString,
    shown: Option<SharedString>,
    tip: Tip,
    body: gpui_kit::Div,
}
pub fn clipped(id: impl Into<ElementId>, text: impl Into<SharedString>, t: &Theme) -> Clipped {
    let text = text.into();
    Tip::new("".into(), t).clipped(id, text)
}
pub(super) fn clip(id: impl Into<ElementId>, text: SharedString, body: gpui_kit::Div, t: &Theme) -> Clipped {
    Clipped {
        id: id.into(),
        tip: Tip::new(text.clone(), t),
        shown: None,
        body,
        text,
    }
}
impl Clipped {
    pub(crate) fn debug_selector(mut self, f: impl FnOnce() -> String) -> Self {
        self.body = self.body.debug_selector(f);
        self
    }
    pub fn shown(mut self, text: impl Into<SharedString>) -> Self {
        self.shown = Some(text.into());
        self
    }
}
impl Styled for Clipped {
    fn style(&mut self) -> &mut StyleRefinement {
        self.body.style()
    }
}
impl Element for Clipped {
    type RequestLayoutState = (AnyElement, gpui_kit::TextStyleRefinement);
    type PrepaintState = Option<AnyElement>;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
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
        let text = self.body.style().text.clone();
        let mut body = std::mem::replace(&mut self.body, div()).children(self.shown.clone()).into_any_element();
        (body.request_layout(w, cx), (body, text))
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: gpui_kit::Bounds<Pixels>,
        (body, text): &mut Self::RequestLayoutState,
        w: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        body.prepaint(w, cx);
        let abbreviated = self.shown.as_ref().is_some_and(|shown| *shown != self.text);
        if !abbreviated
            && w.with_text_style(Some(text.clone()), |w| {
                let size = w.text_style().font_size.to_pixels(w.rem_size());
                super::key_value::text_width(&self.text, size, w)
            }) <= bounds.size.width
        {
            return None;
        }
        let mut hover = div().size_full().child(Hover::new(self.tip.clone())).into_any_element();
        hover.layout_as_root(bounds.size.map(gpui_kit::AvailableSpace::Definite), w, cx);
        hover.prepaint_at(bounds.origin, w, cx);
        Some(hover)
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: gpui_kit::Bounds<Pixels>,
        (body, _): &mut Self::RequestLayoutState,
        hover: &mut Option<AnyElement>,
        w: &mut Window,
        cx: &mut App,
    ) {
        body.paint(w, cx);
        if let Some(hover) = hover {
            hover.paint(w, cx)
        }
    }
}

pub fn tooltip(id: impl Into<ElementId>, label: impl Into<SharedString>, trigger: impl IntoElement, t: &Theme) -> Stateful<gpui_kit::Div> {
    div().id(id).child(trigger).child(Hover::new(Tip::new(label.into(), t)))
}

pub(crate) fn pinned(label: impl Into<SharedString>, t: &Theme) -> impl IntoElement {
    Hover {
        pinned: true,
        ..Hover::new(Tip::new(label.into(), t))
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::*;
    use gpui_kit::{Bounds, Pixels, Point};
    use std::time::Duration;
    fn hover(cx: &mut VisualTestContext, id: &'static str) {
        let center = cx.update(|w, _| w.find(id).bounds().center());
        cx.simulate_mouse_move(center, None, Default::default());
        draw(cx);
        draw(cx);
    }
    fn after(cx: &mut VisualTestContext, seconds: f64, tip: &'static str) -> bool {
        cx.executor().advance_clock(Duration::from_secs_f64(seconds));
        draw(cx);
        draw(cx);
        cx.debug_bounds(tip).is_some()
    }

    const LONG: &str = "A long hint that cannot fit between its trigger and the right edge of the window";
    fn shown_tip(cx: &mut VisualTestContext, id: &'static str, tip: &'static str) -> (Bounds<Pixels>, Point<Pixels>, Bounds<Pixels>) {
        let rest = cx.update(|w, _| w.viewport_size().center());
        cx.simulate_mouse_move(rest, None, Default::default());
        frame(cx, Duration::from_secs(1));
        let trigger = cx.update(|w, _| w.find(id).bounds());
        let at = trigger.center();
        cx.simulate_mouse_move(at, None, Default::default());
        draw(cx);
        frame(cx, Duration::from_secs(1));
        frame(cx, Duration::from_secs(1));
        (trigger, at, cx.debug_bounds(tip).unwrap_or_else(|| panic!("{tip} not shown")))
    }
    fn near(a: Pixels, b: Pixels) -> bool {
        (a - b).abs() <= px(1.)
    }

    #[gpui_kit::test]
    fn tips_hang_below_their_trigger_from_the_pointer_and_flip_and_clamp_at_the_window_edges(cx: &mut TestAppContext) {
        let (s, cx) = fixture(cx, 100, |s, _| {
            let t = &s.theme;
            let at = |e: Div| e.absolute();
            div()
                .size_full()
                .child(at(div().top(px(8.)).left(px(8.))).child(tooltip("top-tip", "Top hint", control("top", "Top", t).size(px(32.)), t)))
                .child(at(div().bottom(px(8.)).left(px(8.))).child(tooltip("bottom-tip", "Bottom hint", control("bottom", "Bottom", t).size(px(32.)), t)))
                .child(at(div().top(px(8.)).right(px(8.))).child(tooltip("right-tip", LONG, control("right", "Right", t).size(px(32.)), t)))
                .child(at(div().bottom(px(8.)).right(px(8.))).child(icon_button("Corner", Glyph::Bell, IconButtonSize::Toolbar).help(LONG).build(t)))
        });
        let (gap, widest) = s.read_with(cx, |s, _| (px(s.theme.metrics.radius), px(s.theme.metrics.detail_max)));
        let window = cx.update(|w, _| w.viewport_size());
        let tip = format!("tooltip: {LONG}").leak();
        let (trigger, at, shown) = shown_tip(cx, "top", "tooltip: Top hint");
        assert!(
            near(shown.top(), trigger.bottom() + gap) && near(shown.left(), at.x),
            "below, from the pointer: {trigger:?} {shown:?}"
        );
        let (trigger, at, shown) = shown_tip(cx, "bottom", "tooltip: Bottom hint");
        assert!(
            near(shown.bottom(), trigger.top() - gap) && near(shown.left(), at.x),
            "flipped above: {trigger:?} {shown:?}"
        );
        for (id, below) in [("right", true), ("Corner", false)] {
            let (trigger, _, shown) = shown_tip(cx, id, tip);
            assert!(near(shown.right(), window.width), "{id}: clamped to the right edge: {shown:?}");
            assert!(shown.size.width <= widest, "{id}: {shown:?}");
            let edge = if below {
                near(shown.top(), trigger.bottom() + gap)
            } else {
                near(shown.bottom(), trigger.top() - gap)
            };
            assert!(edge, "{id}: {trigger:?} {shown:?}");
        }
    }

    const TALL: &str = "A hint far too long for the room on either side of its trigger, so it has to stop at the edge of the larger side \
        instead of running past the window or over the trigger, the way the Mac lays out its dropdown lists and tooltips, \
        which keeps every line that does fit readable and the trigger itself in plain sight while the pointer rests on it.";

    #[gpui_kit::test]
    fn a_tip_that_fits_neither_side_keeps_to_the_larger_and_always_stays_visible(cx: &mut TestAppContext) {
        let (s, cx) = fixture(cx, 100, |s, _| {
            let t = &s.theme;
            match s.events.len() {
                0 => div().size_full().child(div().absolute().top(px(40.)).left(px(8.)).child(tooltip(
                    "tall-tip",
                    TALL,
                    control("tall", "Tall", t).size(px(32.)),
                    t,
                ))),
                1 => div()
                    .size_full()
                    .child(tooltip("fill-tip", "Fill hint", control("fill", "Fill", t).size_full(), t).absolute().inset_0()),
                _ => div().size_full().child(div().absolute().top(px(8.)).left(px(8.)).child(tooltip(
                    "tiny-tip",
                    "Tiny hint",
                    control("tiny", "Tiny", t).size(px(32.)),
                    t,
                ))),
            }
        });
        let gap = s.read_with(cx, |s, _| px(s.theme.metrics.radius));
        let inside = |shown: Bounds<Pixels>, window: gpui_kit::Size<Pixels>| {
            shown.size.height > px(0.) && shown.top() >= px(0.) && shown.bottom() <= window.height + px(1.)
        };
        cx.simulate_resize(gpui_kit::size(px(260.), px(160.)));
        draw(cx);
        let window = cx.update(|w, _| w.viewport_size());
        let (trigger, _, shown) = shown_tip(cx, "tall", format!("tooltip: {TALL}").leak());
        let (below, above) = (window.height - trigger.bottom() - gap, trigger.top() - gap);
        assert!(below > above && inside(shown, window), "{trigger:?} {shown:?}");
        assert!(
            near(shown.top(), trigger.bottom() + gap) && near(shown.size.height, below),
            "kept to the room below: {shown:?}"
        );
        for (layout, id, tip, size) in [(1, "fill", "tooltip: Fill hint", (260., 160.)), (2, "tiny", "tooltip: Tiny hint", (120., 48.))] {
            s.update(cx, |s, cx| {
                s.events.push(layout);
                cx.notify()
            });
            cx.simulate_resize(gpui_kit::size(px(size.0), px(size.1)));
            cx.simulate_mouse_move(point(px(-8.), px(-8.)), None, Default::default());
            frame(cx, Duration::from_secs(1));
            let window = cx.update(|w, _| w.viewport_size());
            let (trigger, at, shown) = shown_tip(cx, id, tip);
            assert!(inside(shown, window), "{id}: {trigger:?} {shown:?}");
            assert!(
                near(shown.top(), at.y + gap) || near(shown.bottom(), at.y - gap),
                "{id}: hangs from the pointer: {at:?} {shown:?}"
            );
        }
    }

    #[gpui_kit::test]
    fn moving_onto_a_tip_dismisses_it_and_clicks_pass_through_it(cx: &mut TestAppContext) {
        let (s, cx) = fixture(cx, 100, |s, cx| {
            let t = &s.theme;
            div()
                .size_full()
                .child(
                    control("under", "Under", t)
                        .absolute()
                        .top(px(40.))
                        .left_0()
                        .w(px(400.))
                        .h(px(80.))
                        .on_click(cx.listener(|s, _, _, _| s.events.push(1))),
                )
                .child(
                    div()
                        .absolute()
                        .top(px(8.))
                        .left(px(8.))
                        .child(tooltip("top-tip", "Top hint", control("top", "Top", t).size(px(32.)), t)),
                )
                .child(
                    div()
                        .absolute()
                        .top(px(8.))
                        .left(px(80.))
                        .child(icon_button("Bell", Glyph::Bell, IconButtonSize::Toolbar).build(t)),
                )
        });
        for (id, text) in [("top", "tooltip: Top hint"), ("Bell", "tooltip: Bell")] {
            let (_, _, shown) = shown_tip(cx, id, text);
            cx.simulate_click(shown.center(), Default::default());
            draw(cx);
            assert!(cx.debug_bounds(text).is_none(), "{id}: the tip stays after the pointer moved onto it");
            frame(cx, Duration::from_secs(1));
            assert!(cx.debug_bounds(text).is_none(), "{id}: the tip came back");
        }
        s.read_with(cx, |s, _| assert_eq!(s.events, [1, 1], "clicks on the tips reach the control under them"));
    }

    #[gpui_kit::test]
    fn both_entry_points_share_one_warm_up_except_on_the_same_trigger(cx: &mut TestAppContext) {
        let (s, cx) = fixture(cx, 100, |s, _| {
            div()
                .p(px(16.))
                .child(icon_button("Bell", Glyph::Bell, IconButtonSize::Toolbar).build(&s.theme))
                .child(tooltip("hint", "Save changes", control("target", "Target", &s.theme).size(px(32.)), &s.theme))
        });
        let m = s.read_with(cx, |s, _| s.theme.motion);
        hover(cx, "Bell");
        assert!(after(cx, m.tooltip_delay + 0.01, "tooltip: Bell"));
        hover(cx, "target");
        assert!(after(cx, 0.01, "tooltip: Save changes"), "warm from another trigger");
        cx.simulate_mouse_move(point(px(600.), px(400.)), None, Default::default());
        draw(cx);
        hover(cx, "target");
        assert!(!after(cx, 0.01, "tooltip: Save changes"), "the same trigger waits again");
        assert!(after(cx, m.tooltip_delay, "tooltip: Save changes"));
        hover(cx, "Bell");
        assert!(after(cx, 0.01, "tooltip: Bell"), "warm back to the button");
    }

    #[gpui_kit::test]
    fn a_trigger_removed_before_its_tooltip_shows_leaves_no_warm_up(cx: &mut TestAppContext) {
        let (s, cx) = fixture(cx, 100, |s, _| {
            div()
                .p(px(16.))
                .when(s.events.is_empty(), |d| {
                    d.child(icon_button("Bell", Glyph::Bell, IconButtonSize::Toolbar).build(&s.theme))
                })
                .child(
                    div()
                        .mt(px(48.))
                        .child(icon_button("Find", Glyph::MagnifyingGlass, IconButtonSize::Toolbar).build(&s.theme)),
                )
        });
        let m = s.read_with(cx, |s, _| s.theme.motion);
        hover(cx, "Bell");
        cx.executor().advance_clock(Duration::from_secs_f64(m.tooltip_delay / 2.));
        s.update(cx, |s, cx| {
            s.events.push(1);
            cx.notify()
        });
        draw(cx);
        assert!(!after(cx, 1., "tooltip: Bell"));
        hover(cx, "Find");
        assert!(!after(cx, 0.01, "tooltip: Find"), "no warm-up from a tooltip that never showed");
        assert!(after(cx, m.tooltip_delay, "tooltip: Find"));
    }
    fn pending(cx: &mut VisualTestContext) -> usize {
        cx.update(|w, cx| w.simulate_next_frame(cx))
    }
    fn waiting() -> bool {
        super::POINTER.with_borrow(|p| p.wait.is_some())
    }

    #[gpui_kit::test]
    fn nested_triggers_give_the_tooltip_to_the_innermost_and_come_to_rest(cx: &mut TestAppContext) {
        let (s, cx) = fixture(cx, 100, |s, _| {
            let t = &s.theme;
            let cell = tooltip("cell", "Cell hint", control("inner", "Inner", t).size(px(32.)), t);
            let row = div().debug_selector(|| "row".into()).w(px(300.)).h(px(96.)).p(px(32.)).child(cell);
            div().p(px(16.)).child(tooltip("row", "Row hint", row, t))
        });
        let m = s.read_with(cx, |s, _| s.theme.motion);
        hover(cx, "inner");
        assert!(after(cx, m.tooltip_delay + 0.01, "tooltip: Cell hint"));
        frame(cx, Duration::from_secs(1));
        assert_eq!(pending(cx), 0, "at rest once shown");
        assert!(cx.debug_bounds("tooltip: Cell hint").is_some() && cx.debug_bounds("tooltip: Row hint").is_none());
        let corner = cx.debug_bounds("row").unwrap().origin + point(px(8.), px(8.));
        cx.simulate_mouse_move(corner, None, Default::default());
        draw(cx);
        assert!(after(cx, 0.01, "tooltip: Row hint"), "warm from the inner trigger");
        assert!(cx.debug_bounds("tooltip: Cell hint").is_none());
        frame(cx, Duration::from_secs(1));
        assert_eq!(pending(cx), 0);
    }

    #[gpui_kit::test]
    fn a_tooltip_and_its_delay_end_when_the_trigger_is_left_pressed_hidden_removed_or_its_window_deactivates(cx: &mut TestAppContext) {
        for cause in ["leave", "press", "hidden", "removed", "inactive"] {
            for shown in [false, true] {
                let (s, cx) = fixture(cx, 100, |s, _| {
                    let target = tooltip("hint", "Save changes", control("target", "Target", &s.theme).size(px(32.)), &s.theme);
                    div().p(px(16.)).when(s.events.len() < 2, |d| {
                        d.child(div().when(s.events.len() == 1, |d| d.invisible()).child(target))
                    })
                });
                let m = s.read_with(cx, |s, _| s.theme.motion);
                hover(cx, "target");
                assert!(waiting(), "{cause}");
                if shown {
                    assert!(after(cx, m.tooltip_delay + 0.01, "tooltip: Save changes"), "{cause}");
                }
                match cause {
                    "leave" => cx.simulate_mouse_move(point(px(600.), px(400.)), None, Default::default()),
                    "press" => {
                        let at = cx.update(|w, _| w.find("target").bounds().center());
                        cx.simulate_mouse_down(at, Default::default(), Default::default())
                    }
                    "inactive" => cx.deactivate_window(),
                    _ => s.update(cx, |s, cx| {
                        s.events.extend(if cause == "hidden" { &[1][..] } else { &[1, 2] });
                        cx.notify()
                    }),
                }
                draw(cx);
                assert!(cx.debug_bounds("tooltip: Save changes").is_none(), "{cause} shown {shown}");
                assert!(!waiting(), "{cause} shown {shown}: the delay is still pending");
                assert!(!after(cx, 1., "tooltip: Save changes"), "{cause} shown {shown}");
            }
        }
    }

    #[gpui_kit::test]
    fn an_inactive_window_lights_its_buttons_but_shows_no_tooltip(cx: &mut TestAppContext) {
        let (s, cx) = fixture(cx, 100, |s, _| {
            div()
                .p(px(16.))
                .child(icon_button("Bell", Glyph::Bell, IconButtonSize::Toolbar).look(IconLook::Tool).build(&s.theme))
        });
        let m = s.read_with(cx, |s, _| s.theme.motion);
        let lit = |cx: &mut VisualTestContext| {
            cx.update(|w, cx| {
                let fill = s.read(cx).theme.color(crate::theme::ThemeColorName::HoverButton);
                let center = w.find("Bell").bounds().center().scale(w.scale_factor());
                w.painted_scene()
                    .quads
                    .iter()
                    .any(|q| q.bounds.contains(&center) && q.background.as_solid() == Some(fill))
            })
        };
        cx.deactivate_window();
        hover(cx, "Bell");
        assert!(!after(cx, m.tooltip_delay + 0.01, "tooltip: Bell"));
        frame(cx, Duration::from_secs(1));
        assert!(lit(cx), "hovered in an inactive window");
        assert!(!waiting() && pending(cx) == 0, "nothing pending in an inactive window");
        cx.update(|w, _| w.activate_window());
        draw(cx);
        hover(cx, "Bell");
        assert!(after(cx, m.tooltip_delay + 0.01, "tooltip: Bell"));
        cx.deactivate_window();
        draw(cx);
        assert!(cx.debug_bounds("tooltip: Bell").is_none() && !waiting(), "deactivating ends the tip");
        hover(cx, "Bell");
        assert!(!after(cx, m.tooltip_delay + 0.01, "tooltip: Bell"));
        frame(cx, Duration::from_secs(1));
        assert!(lit(cx) && pending(cx) == 0 && !waiting());
    }

    #[gpui_kit::test]
    fn warm_up_stays_in_its_window(cx: &mut TestAppContext) {
        let build = |s: &Fixture, _: &mut Context<Fixture>| {
            div()
                .p(px(16.))
                .child(icon_button("Bell", Glyph::Bell, IconButtonSize::Toolbar).build(&s.theme))
        };
        let (s, first) = fixture(cx, 100, build);
        let m = s.read_with(first, |s, _| s.theme.motion);
        hover(first, "Bell");
        assert!(after(first, m.tooltip_delay + 0.01, "tooltip: Bell"));
        first.simulate_mouse_move(point(px(600.), px(400.)), None, Default::default());
        draw(first);
        let (_, second) = fixture(cx, 100, build);
        hover(second, "Bell");
        assert!(!after(second, 0.01, "tooltip: Bell"), "warm from another window");
        assert!(after(second, m.tooltip_delay, "tooltip: Bell"));
    }

    #[gpui_kit::test]
    fn clipped_text_shows_its_tooltip_only_when_cut(cx: &mut TestAppContext) {
        const LONG: &str = "/var/www/releases/2026-12-21/current/public/index.html";
        let (view, cx) = fixture(cx, 100, |s, _| {
            div()
                .p(px(16.))
                .gap(px(12.))
                .child(div().debug_selector(|| "fits".into()).child(clipped("fits", "Short", &s.theme).w(px(200.))))
                .child(
                    div()
                        .debug_selector(|| "cut".into())
                        .child(clipped("cut", LONG, &s.theme).w(px(s.ratio * 200.))),
                )
        });
        for (name, tip, shown) in [("fits", "Short", false), ("cut", LONG, true)] {
            cx.simulate_mouse_move(point(px(600.), px(400.)), None, Default::default());
            draw(cx);
            let center = cx.debug_bounds(name).unwrap().center();
            cx.simulate_mouse_move(center, None, Default::default());
            cx.executor().advance_clock(Duration::from_millis(301));
            draw(cx);
            let selector = format!("tooltip: {tip}").leak();
            assert_eq!(cx.debug_bounds(selector).is_some(), shown, "{name}");
        }
        let measured = crate::ui::key_value::MEASURED.get();
        assert_eq!(measured, 3, "each clipped text once, and the tip shown for the cut one");
        view.update(cx, |s, cx| {
            s.ratio = 0.6;
            cx.notify()
        });
        draw(cx);
        draw(cx);
        assert_eq!(crate::ui::key_value::MEASURED.get(), measured);
    }

    #[gpui_kit::test]
    fn abbreviated_text_shows_the_full_text_in_its_tooltip(cx: &mut TestAppContext) {
        const FULL: &str = "/srv/app/public";
        let (_, cx) = fixture(cx, 100, |s, _| {
            div()
                .p(px(16.))
                .gap(px(12.))
                .child(
                    div()
                        .debug_selector(|| "short".into())
                        .child(clipped("short", FULL, &s.theme).shown("…/public").w(px(200.))),
                )
                .child(
                    div()
                        .debug_selector(|| "same".into())
                        .child(clipped("same", "Short", &s.theme).shown("Short").w(px(200.))),
                )
        });
        for (name, tip, shown) in [("short", FULL, true), ("same", "Short", false)] {
            cx.simulate_mouse_move(point(px(600.), px(400.)), None, Default::default());
            draw(cx);
            let center = cx.debug_bounds(name).unwrap().center();
            cx.simulate_mouse_move(center, None, Default::default());
            cx.executor().advance_clock(Duration::from_millis(301));
            draw(cx);
            assert_eq!(cx.debug_bounds(format!("tooltip: {tip}").leak()).is_some(), shown, "{name}");
        }
    }

    #[gpui_kit::test]
    fn clipped_text_cut_by_less_than_a_pixel_shows_its_tooltip(cx: &mut TestAppContext) {
        const TEXT: &str = "Sub-pixel overflow, 12";
        let (view, cx) = fixture(cx, 100, |s, _| {
            div().p(px(16.)).child(
                div().debug_selector(|| "sub".into()).child(
                    clipped("sub", TEXT, &s.theme)
                        .font_family(s.theme.terminal_family.clone())
                        .text_size(px(13.))
                        .w(px(s.ratio)),
                ),
            )
        });
        let width = cx.update(|w, cx| {
            let mut style = w.text_style();
            style.font_family = view.read(cx).theme.terminal_family.clone();
            let run = style.to_run(TEXT.len());
            w.text_system().layout_line(SharedString::from(TEXT), px(13.), &[run], None).width
        });
        let fraction = width - width.floor();
        let slack = if fraction == px(0.) || fraction > px(0.2) { px(0.2) } else { fraction / 2. };
        view.update(cx, |s, cx| {
            s.ratio = (width - slack).into();
            cx.notify()
        });
        draw(cx);
        assert!(cx.debug_bounds("sub").unwrap().size.width < width);
        let center = cx.debug_bounds("sub").unwrap().center();
        cx.simulate_mouse_move(center, None, Default::default());
        cx.executor().advance_clock(Duration::from_millis(301));
        draw(cx);
        assert!(cx.debug_bounds(format!("tooltip: {TEXT}").leak()).is_some());
    }

    #[gpui_kit::test]
    fn button_help_shows_only_while_enabled(cx: &mut TestAppContext) {
        let (_s, cx) = fixture(cx, 100, |s, _| {
            let t = &s.theme;
            let text = |name: &'static str| button(name, ButtonKind::Secondary, ControlSize::Regular);
            div()
                .p(px(16.))
                .gap(px(12.))
                .child(text("Save").help("Save changes").build(t))
                .child(text("Busy").help("Busy now").disabled(true).build(t))
                .child(with_help(control("pick", "Pick", t).child("Pick"), "Pick a host", t))
                .child(with_help(control("off", "Off", t).disabled(true).child("Off"), "Unavailable", t))
        });
        for (name, tip, shown) in [
            ("Save", "Save changes", true),
            ("Busy", "Busy now", false),
            ("pick", "Pick a host", true),
            ("off", "Unavailable", false),
        ] {
            cx.simulate_mouse_move(point(px(600.), px(400.)), None, Default::default());
            draw(cx);
            let center = cx.update(|w, _| w.find(name).bounds().center());
            cx.simulate_mouse_move(center, None, Default::default());
            cx.executor().advance_clock(Duration::from_millis(301));
            draw(cx);
            let selector = format!("tooltip: {tip}").leak();
            assert_eq!(cx.debug_bounds(selector).is_some(), shown, "{name}");
        }
    }
}
