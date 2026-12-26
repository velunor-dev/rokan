//! A folded body leaves the window's interaction the frame its section closes, while its exit animation still draws it:
//! assistive technology skips it (a hidden node over the subtree), the pointer cannot reach it (a hitbox over it), and Tab
//! passes it (its tab stops move behind every other stop). Focus left inside moves to a park stop in its place, so Tab
//! and Shift+Tab go on from there; list_nav::Roving takes focus to its list instead when the selected row is folded.
//! GPUI has no inert subtree, so this element stands in for one. It adds no layout node and keeps its child's ids under
//! its own, open or closed, so the body's state survives a toggle. Every fold body goes through motion::Expansion or
//! `folded`; `inert` answers whether a handle sits in a body that is closing now.
//! Hidden row actions keep their tab stops and the enclosing row's hover hitbox.
use super::*;
use gpui_kit::{AnyElement, Bounds, FocusHandle, GlobalElementId, HitboxBehavior, InspectorElementId, LayoutId, Role};
use std::cell::RefCell;
use std::rc::{Rc, Weak};

struct Scope {
    body: FocusHandle,
    park: FocusHandle,
}
thread_local! { static CLOSING: RefCell<Vec<Weak<Scope>>> = const { RefCell::new(Vec::new()) }; }

pub fn inert(handle: &FocusHandle, w: &Window) -> bool {
    CLOSING.with_borrow(|scopes| scopes.iter().filter_map(Weak::upgrade).any(|s| s.body.contains(handle, w)))
}

pub struct Folded {
    id: ElementId,
    open: bool,
    keep_tab_stops: bool,
    child: AnyElement,
}
pub fn folded(id: impl Into<ElementId>, open: bool, child: impl IntoElement) -> Folded {
    Folded {
        id: id.into(),
        open,
        keep_tab_stops: false,
        child: child.into_any_element(),
    }
}
impl Folded {
    pub(super) fn keep_tab_stops(mut self) -> Self {
        self.keep_tab_stops = true;
        self
    }
}
impl Element for Folded {
    type RequestLayoutState = ();
    type PrepaintState = Option<AnyElement>;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }
    fn a11y_role(&self) -> Option<Role> {
        (!self.open).then_some(Role::Group)
    }
    fn write_a11y_info(&self, node: &mut gpui_kit::accesskit::Node) {
        node.set_hidden()
    }
    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, w: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        (self.child.request_layout(w, cx), ())
    }
    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<gpui_kit::Pixels>,
        _: &mut (),
        w: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        self.child.prepaint(w, cx);
        if self.open || self.keep_tab_stops {
            return None;
        }
        let scope = w.with_element_state(id?, |scope: Option<Rc<Scope>>, _| {
            let scope = scope.unwrap_or_else(|| {
                let scope = Rc::new(Scope {
                    body: cx.focus_handle(),
                    park: cx.focus_handle().tab_stop(false),
                });
                CLOSING.with_borrow_mut(|scopes| {
                    scopes.retain(|s| s.strong_count() > 0);
                    scopes.push(Rc::downgrade(&scope))
                });
                scope
            });
            (scope.clone(), scope)
        });
        w.set_focus_handle(&scope.body, cx);
        if scope.body.contains_focused(w, cx) && !scope.park.is_focused(w) {
            let scope = scope.clone();
            w.defer(cx, move |w, cx| {
                if scope.body.contains_focused(w, cx) && !scope.park.is_focused(w) {
                    scope.park.focus(w, cx)
                }
            });
        }
        let mut park = div().track_focus(&scope.park).into_any_element();
        park.layout_as_root(gpui_kit::Size::default().map(gpui_kit::AvailableSpace::Definite), w, cx);
        park.prepaint_at(bounds.origin, w, cx);
        w.insert_hitbox(bounds, HitboxBehavior::BlockMouseExceptScroll);
        Some(park)
    }
    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<gpui_kit::Pixels>,
        _: &mut (),
        park: &mut Option<AnyElement>,
        w: &mut Window,
        cx: &mut App,
    ) {
        match park {
            Some(park) => {
                park.paint(w, cx);
                w.with_tab_group(Some(isize::MAX), |w| self.child.paint(w, cx))
            }
            None => self.child.paint(w, cx),
        }
    }
}
