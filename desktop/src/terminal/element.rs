//! Custom terminal element. Only the final painted bounds are committed after layout.

use crate::terminal::view::TerminalView;
use gpui_kit::{
    App, Bounds, Element, ElementId, ElementInputHandler, Entity, Focusable as _, GlobalElementId, InspectorElementId, LayoutId, Pixels, Style, Window,
    relative,
};

pub struct TerminalElement {
    view: Entity<TerminalView>,
}

impl TerminalElement {
    pub fn new(view: Entity<TerminalView>) -> TerminalElement {
        TerminalElement { view }
    }
}

impl Element for TerminalElement {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.0).into();
        style.size.height = relative(1.0).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), _: &mut Window, _: &mut App) {}

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        window.handle_input(&self.view.focus_handle(cx), ElementInputHandler::new(bounds, self.view.clone()), cx);
        if self.view.read(cx).bounds() != Some(bounds) {
            let weak = self.view.downgrade();
            window.defer(cx, move |w, cx| {
                let _ = weak.update(cx, |view, cx| view.layout(bounds, w, cx));
            });
        }
        let view = self.view.read(cx);
        view.snapshot(window).paint(bounds, window, cx, view.colors(cx));
        let drag = self.view.downgrade();
        window.on_mouse_event(move |e: &gpui_kit::MouseMoveEvent, phase, _, cx| {
            if phase.capture() && e.pressed_button.is_some() {
                let _ = drag.update(cx, |v, _| v.mouse_move(e));
            }
        });
        let release = self.view.downgrade();
        window.on_mouse_event(move |e: &gpui_kit::MouseUpEvent, phase, w, cx| {
            if phase.capture() {
                let _ = release.update(cx, |v, cx| v.mouse_up(e, w, cx));
            }
        });
    }
}
