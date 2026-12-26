//! A forward drawn from the dot of a host, or from a chip, to another host.
//!
//! GPUI's own drag is not used: any button ends that one, it takes its value from what is under the pointer when the
//! pointer has moved far enough, and it tells nobody that it ended. As in `ui/drag.rs`, what was pressed is kept at the
//! press, and the window's mouse events are read in the capture phase, after the chips have cleared their own presses.
//!
//! The drag lives in the state of the drawn stage, so it ends with its view. One that Escape or a lost host has cancelled
//! stays, with `escape` gone, until the button is released, whose release is then no click. While something is lifted a
//! sheet without content lies over the window: nothing below it is hovered, but the wheel still scrolls.
//!
//! The release does not reach a window that is left. The drag ends there at once, and `lost` gives the chips another
//! scope: GPUI keeps a press with its element and would count the next release of any button as its click.
//!
//! The target is that of the last frame or move, as the ring and the text show it. A frame looks for it again, because the
//! graph can scroll or change under a pointer at rest. It is released on only if the pointer still is there.
//! `sight` is the stage and the part of it that can be seen; what is cut off is no target.
use super::{
    face::ADD,
    lines::{Look, pull},
    view::{Graph, Spot},
    *,
};
use gpui_kit::{MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Subscription, anchored, deferred};
use rokan_app::theme::MOTION;

pub(super) struct Drag {
    from: String,
    origin: Point<Pixels>,
    lifted: bool,
    target: Option<(String, SharedString)>,
    escape: Option<Subscription>,
    _activation: Subscription,
}

fn cancel(drag: &mut Option<Drag>, cx: &mut Context<Option<Drag>>) {
    if let Some(drag) = drag {
        (drag.target, drag.escape) = (None, None);
        cx.notify()
    }
}

impl Graph {
    fn held<'a>(&self, cx: &'a App) -> Option<&'a Drag> {
        self.drag.upgrade()?.read(cx).as_ref()
    }

    pub(super) fn drag<'a>(&self, cx: &'a App) -> Option<&'a Drag> {
        self.held(cx).filter(|drag| drag.lifted && drag.escape.is_some())
    }

    pub(super) fn aimed<'a>(&self, cx: &'a App) -> Option<&'a (String, SharedString)> {
        self.drag(cx)?.target.as_ref()
    }

    pub(super) fn dragged(&self, cx: &App) -> Option<Spot> {
        self.source(&self.drag(cx)?.from)
    }

    pub(super) fn grab(&self, from: String, origin: Point<Pixels>, w: &mut Window, cx: &mut Context<Self>) {
        let Some(drag) = self.drag.upgrade() else { return };
        let activation = cx.observe_window_activation(w, |s, w, cx| {
            if !w.is_window_active() {
                s.lose(cx)
            }
        });
        drag.update(cx, |drag, cx| {
            *drag = Some(Drag {
                from,
                origin,
                lifted: false,
                target: None,
                escape: Some(ui::on_escape(w, cx, cancel)),
                _activation: activation,
            })
        })
    }

    fn lose(&mut self, cx: &mut Context<Self>) {
        let _ = self.drag.update(cx, |drag, _| *drag = None);
        self.lost += 1;
        cx.notify()
    }

    fn under(&self, at: Point<Pixels>, from: &str) -> Option<&String> {
        let host = self.spot(at).and_then(|spot| self.host(spot)).filter(|host| host.can_forward);
        host.and_then(|host| host.connection.as_ref()).filter(|id| *id != from)
    }

    pub(super) fn aim(&self, at: Point<Pixels>, cx: &mut App) {
        let (Some(held), Some(drag)) = (self.drag.upgrade(), self.held(cx)) else {
            return;
        };
        let gone = |id: &String| self.source(id).is_none();
        if gone(&drag.from) || drag.target.as_ref().is_some_and(|(id, _)| gone(id)) {
            return held.update(cx, cancel);
        }
        let Some(drag) = self.drag(cx) else { return };
        let id = self.under(at, &drag.from);
        if drag.target.as_ref().map(|(target, _)| target) != id {
            let label = |id: &String| (id.clone(), self.tunnels.drop_label(drag.from.clone(), id.clone()).into());
            let target = id.map(label);
            held.update(cx, |drag, _| drag.as_mut().unwrap().target = target)
        }
    }

    fn moved(&mut self, e: &MouseMoveEvent, cx: &mut Context<Self>) {
        if e.pressed_button != Some(MouseButton::Left) {
            return self.lose(cx);
        }
        let Some(drag) = self.drag.upgrade() else { return };
        drag.update(cx, |held, cx| {
            let Some(drag) = held else { return };
            let way = e.position - drag.origin;
            if f32::from(way.x).hypot(way.y.into()) >= MOTION.drag_threshold as f32 {
                drag.lifted = true
            }
            cx.notify()
        });
        if self.drag(cx).is_some() {
            self.pointer = None;
            self.aim(e.position, cx)
        }
    }

    fn released(&mut self, at: Point<Pixels>, w: &mut Window, cx: &mut Context<Self>) {
        let Some(held) = self.drag.upgrade() else { return };
        let Some(drag) = held.update(cx, |drag, cx| {
            cx.notify();
            drag.take()
        }) else {
            return;
        };
        if drag.lifted || drag.escape.is_none() {
            cx.stop_propagation()
        }
        let target = drag.target.map(|(id, _)| id).filter(|id| self.under(at, &drag.from) == Some(id));
        if self.stale {
            self.refresh(w, cx)
        }
        if let Some(target) = target.filter(|id| self.source(id).is_some()) {
            crate::tunnels::open_between(&self.store, drag.from, Some(target), w, cx)
        }
    }

    pub(super) fn pulled(&self, theme: &Theme, w: &Window, cx: &Context<Self>) -> Div {
        let view = cx.entity();
        let stage = view.clone();
        let listen = canvas(
            move |area, w, cx| {
                let sight = [area, area.intersect(&w.content_mask().bounds)];
                stage.update(cx, |s, cx| {
                    if s.sight != sight {
                        s.sight = sight;
                        cx.notify()
                    }
                })
            },
            move |_, _, w, _| {
                let graph = view.clone();
                w.on_mouse_event(move |e: &MouseDownEvent, phase, _, cx| {
                    if phase.capture() && graph.read(cx).held(cx).is_some() {
                        match e.button {
                            MouseButton::Left => graph.update(cx, |s, cx| s.drag.update(cx, |drag, _| *drag = None).unwrap_or_default()),
                            _ => cx.stop_propagation(),
                        }
                    }
                });
                let graph = view.clone();
                w.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                    if phase.capture() && graph.read(cx).held(cx).is_some() {
                        graph.update(cx, |s, cx| s.moved(e, cx))
                    }
                });
                w.on_mouse_event(move |e: &MouseUpEvent, phase, w, cx| {
                    if phase.capture() && view.read(cx).held(cx).is_some() {
                        match e.button {
                            MouseButton::Left => view.update(cx, |s, cx| s.released(e.position, w, cx)),
                            _ => cx.stop_propagation(),
                        }
                    }
                })
            },
        )
        .absolute()
        .size_full();
        let cover = self.held(cx).filter(|drag| drag.lifted || drag.escape.is_none()).map(|_| {
            let window = w.viewport_size();
            let sheet = div().w(window.width).h(window.height).block_mouse_except_scroll();
            deferred(anchored().position(Point::default()).child(sheet))
        });
        div()
            .absolute()
            .inset_0()
            .children(self.drag(cx).and_then(|drag| self.course(drag, theme, w)))
            .children(cover)
            .child(listen)
    }

    fn course(&self, drag: &Drag, theme: &Theme, w: &Window) -> Option<Div> {
        let from = self.edge(self.source(&drag.from)?)?;
        let to = w.mouse_position() - self.scroll.bounds().origin;
        let (look, line) = (Look::strong(theme.color(TextEmphasis)), theme.metrics.accent_line);
        let paint = move |area: gpui_kit::Bounds<Pixels>, _, w: &mut Window, _: &mut App| pull(area.origin + from, area.origin + to, &look, line, w);
        let reach = px(ADD * theme.metrics.scale);
        let tip = drag.target.as_ref().map(|(_, label)| {
            let at = div().absolute().left(to.x - reach).top(to.y - reach).size(reach * 2.);
            at.child(ui::pinned(label.clone(), theme))
        });
        Some(
            div()
                .debug_selector(|| "topology-pull".into())
                .absolute()
                .inset_0()
                .child(canvas(|_, _, _| (), paint).absolute().size_full())
                .children(tip),
        )
    }
}
