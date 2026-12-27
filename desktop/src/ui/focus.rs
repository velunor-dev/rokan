//! A normal border participates in layout and a drop shadow covers transparent faces, so `focus_ring` draws an inset
//! shadow inside the control's bounds; while it shows it stands in for the control's own shadows.
//! The outer stroke follows the visible face, which may be smaller than the hit target.
//! Rings, and the stroke of a text field, show once Tab moves the focus, until a click, and not on what a dialog focuses as
//! it opens. Arrow keys never bring them up. GPUI counts any key as keyboard input and any mouse move as the end of it, so
//! `NAVIGATING` holds the answer: `track` follows Tab in all windows and `presses` the clicks in one. A dialog or a popup
//! window takes the flag with `pause` and gives it back with `resume` when it closes. Ask `keyboard_focus` for anything drawn by hand; clippy.toml keeps GPUI's own checks out.
//! `ringed` also searches layer scenes and matches a ring by size, not position: a layer paints in its own space.
use super::*;
use gpui_kit::{BoxShadow, ClickEvent, FocusHandle, Hsla};
use std::cell::Cell;

thread_local! { static NAVIGATING: Cell<bool> = const { Cell::new(false) } }

pub(crate) fn track(cx: &mut App) {
    cx.bind_keys([gpui_kit::KeyBinding::new("enter", gpui_kit::NoAction, Some("Dialog > OwnEnter"))]);
    cx.intercept_keystrokes(|e, w, cx| {
        let k = &e.keystroke;
        if k.key != "tab" || k.modifiers.control || k.modifiers.platform {
            return;
        }
        // A terminal sends Tab and an editor indents with it, so there it counts only if the focus moved.
        let types = e.context_stack.iter().any(|c| c.contains("Terminal") || c.contains("Input"));
        let before = w.focused(cx).filter(|_| types);
        w.defer(cx, move |w, cx| {
            if !(types && w.focused(cx) == before) && !NAVIGATING.replace(true) {
                w.refresh()
            }
        })
    })
    .detach()
}

// A control in here takes Enter itself, instead of leaving it to the default button of the dialog.
pub(crate) fn own_enter<E: InteractiveElement>(element: E) -> E {
    element.key_context("OwnEnter")
}

pub(crate) fn presses() -> impl IntoElement {
    let watch = |_, _, w: &mut Window, _: &mut App| {
        w.on_mouse_event(|_: &gpui_kit::MouseDownEvent, phase, w, _| {
            if phase.capture() && NAVIGATING.replace(false) {
                w.refresh()
            }
        })
    };
    gpui_kit::canvas(|_, _, _| (), watch).absolute().size_0()
}

pub(crate) fn pause(w: &mut Window, cx: &mut App) -> bool {
    let navigating = NAVIGATING.replace(false);
    if navigating {
        // A refresh while drawing is lost, and a cached page would keep its ring.
        w.defer(cx, |w, _| w.refresh())
    }
    navigating
}

pub(crate) fn resume(navigating: bool) {
    NAVIGATING.set(navigating)
}

#[allow(clippy::disallowed_methods)]
pub(super) fn keyboard_input(w: &Window) -> bool {
    w.last_input_was_keyboard()
}

pub fn keyboard_focus() -> bool {
    NAVIGATING.get()
}

pub(super) fn focus_ring<E: StatefulInteractiveElement + Styled>(element: E, t: &Theme) -> E {
    focus_border(
        element.line_height(gpui_kit::relative(ROW_LINE)),
        px(t.metrics.accent_line),
        t.color(StatusInfo),
    )
}

pub(super) fn focus_border<E: StatefulInteractiveElement>(element: E, line: gpui_kit::Pixels, ink: Hsla) -> E {
    focus_style(element, |s| s.shadow(vec![inset(line, ink)]))
}

#[allow(clippy::disallowed_methods)]
pub(super) fn focus_style<E: StatefulInteractiveElement>(element: E, style: impl FnOnce(gpui_kit::StyleRefinement) -> gpui_kit::StyleRefinement) -> E {
    if NAVIGATING.get() { element.focus(style) } else { element }
}

fn inset(line: gpui_kit::Pixels, ink: Hsla) -> BoxShadow {
    BoxShadow::new(px(0.), px(0.), ink).spread_radius(line).inset()
}

pub fn focus_line(focus: &FocusHandle, w: &Window, t: &Theme) -> Option<BoxShadow> {
    (focus.is_focused(w) && keyboard_focus()).then(|| inset(px(t.metrics.accent_line), t.color(StatusInfo)))
}

#[derive(IntoElement)]
pub struct Outlined<E: ParentElement + Styled + IntoElement + 'static> {
    pub(super) control: E,
    pub(super) id: ElementId,
    focus: Option<FocusHandle>,
    track: fn(E, &FocusHandle) -> E,
    line: f32,
    radius: f32,
    color: Hsla,
    forced: bool,
    face: Option<(f32, f32, f32)>,
}

impl<E: ParentElement + Styled + IntoElement + 'static> Outlined<E> {
    pub(super) fn new(control: E, id: impl Into<ElementId>, track: fn(E, &FocusHandle) -> E, state: ButtonState, radius: f32, t: &Theme) -> Self {
        Self {
            control,
            id: id.into(),
            focus: None,
            track,
            line: t.metrics.accent_line,
            radius,
            color: t.color(StatusInfo),
            forced: state == ButtonState::Focused,
            face: None,
        }
    }

    pub(super) fn face(mut self, slot: f32, width: f32, height: f32) -> Self {
        self.face = Some(((slot - width) / 2., width, height));
        self
    }

    pub(super) fn focus(&mut self, w: &mut Window, cx: &mut App) -> FocusHandle {
        let id = &self.id;
        self.focus
            .get_or_insert_with(|| w.use_keyed_state(id.clone(), cx, |_, cx| cx.focus_handle()).read(cx).clone())
            .clone()
    }
}

impl<E: ParentElement + Styled + IntoElement + 'static> RenderOnce for Outlined<E> {
    fn render(mut self, w: &mut Window, cx: &mut App) -> impl IntoElement {
        let focus = self.focus(w, cx);
        let mut control = (self.track)(self.control, &focus);
        if !(self.forced || focus.is_focused(w) && keyboard_focus()) {
            return control;
        }
        let pad = self.line * 2.;
        let ring = div()
            .absolute()
            .rounded(px(self.radius + self.line))
            .border(px(self.line))
            .border_color(self.color);
        let ring = match self.face {
            Some((left, width, height)) => ring.left(px(left - pad)).w(px(width + 2. * pad)).h(px(height + 2. * pad)),
            None => {
                let border = control.style().border_widths.top.unwrap_or_default().to_pixels(w.rem_size());
                ring.inset(-px(pad) - border)
            }
        };
        control.child(ring)
    }
}

impl Styled for Outlined<base::Button> {
    fn style(&mut self) -> &mut gpui_kit::StyleRefinement {
        self.control.style()
    }
}

impl Outlined<base::Button> {
    pub(crate) fn sample(mut self) -> Self {
        self.control = self.control.tab_stop(false);
        self
    }
    pub fn on_click(mut self, click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.control = self.control.on_click(click);
        self
    }
    pub(super) fn rove(mut self, selected: bool, focus: &FocusHandle) -> Self {
        if selected {
            self.focus = Some(focus.clone())
        } else {
            self.control = self.control.focusable(false)
        }
        self
    }
}

impl Outlined<base::Switch> {
    pub(crate) fn sample(mut self) -> Self {
        self.control = self.control.tab_stop(false);
        self
    }
    pub fn on_change(mut self, change: impl Fn(bool, &ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.control = self.control.on_change(change);
        self
    }
}

impl Outlined<base::Checkbox> {
    pub(crate) fn sample(mut self) -> Self {
        self.control = self.control.tab_stop(false);
        self
    }
    pub fn on_change(mut self, change: impl Fn(base::CheckboxState, &ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.control = self.control.on_change(change);
        self
    }
}

pub fn raised<E: Styled>(element: E, t: &Theme, primary: bool, selected: bool) -> E {
    let m = &t.metrics;
    let element = if selected {
        element
    } else {
        element
            .border(px(m.separator))
            .border_color(t.color(Terminal).opacity(if primary { 0.60 } else { 0.75 }))
    };
    element.shadow(relief(t, primary, selected))
}

pub fn relief(t: &Theme, primary: bool, selected: bool) -> Vec<BoxShadow> {
    let m = &t.metrics;
    let raised = t.elevation.raised;
    let alpha = if primary {
        0.28
    } else if selected {
        raised.contact.opacity as f32
    } else {
        0.22
    };
    let edge = if primary {
        Hsla { a: 0.65, ..t.color(Separator) }
    } else if selected {
        Hsla {
            a: raised.edge as f32,
            ..t.color(Separator)
        }
    } else {
        t.color(Separator)
    };
    vec![
        BoxShadow::new(px(0.), px(raised.contact.y as f32 * m.scale), t.color(Terminal).opacity(alpha)).blur_radius(px(raised.contact.blur as f32 * m.scale)),
        BoxShadow::new(px(0.), px(m.separator / 2.), edge).inset(),
    ]
}

pub fn floating(t: &Theme) -> gpui_kit::Div {
    lifted(div().bg(t.color(PanelRaised)).rounded(px(t.metrics.radius_dialog)), t.elevation.floating, t)
}

pub fn lifted<E: Styled>(element: E, e: rokan_app::theme::Elevation, t: &Theme) -> E {
    let (edge, shadows) = elevation(e, t);
    element.border(px(t.metrics.separator)).border_color(edge).shadow(shadows)
}

pub fn elevation(e: rokan_app::theme::Elevation, t: &Theme) -> (Hsla, Vec<BoxShadow>) {
    let (m, ink) = (&t.metrics, t.color(Terminal));
    let shadows = [e.contact, e.ambient]
        .into_iter()
        .filter(|l| l.opacity > 0.)
        .map(|l| BoxShadow::new(px(0.), px(l.y as f32 * m.scale), ink.opacity(l.opacity as f32)).blur_radius(px(l.blur as f32 * m.scale)))
        .collect();
    (
        Hsla {
            a: e.edge as f32,
            ..t.color(Separator)
        },
        shadows,
    )
}

#[cfg(test)]
pub(crate) fn aria(w: &Window, label: &str) -> serde_json::Value {
    let tree: serde_json::Value = serde_json::from_str(&w.debug_a11y_tree_json().expect("accessibility is active")).unwrap();
    let mut nodes = tree["nodes"].as_object().unwrap().values().map(|node| &node["aria"]);
    nodes
        .find(|aria| aria["label"] == label)
        .cloned()
        .unwrap_or_else(|| panic!("no node labelled {label}"))
}

#[cfg(test)]
pub(crate) fn ringed(w: &Window, bounds: gpui_kit::Bounds<gpui_kit::Pixels>, t: &Theme) -> bool {
    let (scale, ink) = (w.scale_factor(), t.color(StatusInfo));
    let (line, slack, size) = (px(t.metrics.accent_line).scale(scale), px(1.).scale(scale), bounds.size.scale(scale));
    let fits = |ring: gpui_kit::ScaledPixels, face: gpui_kit::ScaledPixels| ring + slack >= face && ring <= face + line * 4. + slack;
    let scene = w.painted_scene();
    let layers = scene.layers.frames.iter().filter_map(|f| f.content.scene());
    std::iter::once(scene).chain(layers).any(|s| {
        let fit = |b: gpui_kit::Bounds<gpui_kit::ScaledPixels>| fits(b.size.width, size.width) && fits(b.size.height, size.height);
        s.quads
            .iter()
            .any(|q| q.border_color == ink && (q.border_widths == gpui_kit::Edges::all(line) || q.background.as_solid() == Some(ink)) && fit(q.bounds))
            || s.shadows
                .iter()
                .any(|shadow| shadow.inset.as_bool() && shadow.color == ink && fit(shadow.bounds))
    })
}

#[cfg(test)]
mod tests {
    use super::super::tests::*;
    #[gpui_kit::test]
    fn control_rings_take_no_layout(cx: &mut TestAppContext) {
        let (s, cx) = fixture(cx, 100, |s, _| div().p(px(16.)).child(control("auto", "Auto", &s.theme).child("Auto")));
        let before = cx.update(|w, _| w.find("auto").bounds());
        key(cx, "tab");
        cx.update(|w, cx| {
            let auto = w.find("auto");
            assert_eq!(auto.focused(), Some(true));
            assert_eq!(auto.bounds(), before);
            assert!(ringed(w, before, &s.read(cx).theme));
        });
    }

    #[gpui_kit::test]
    fn rings_show_for_keyboard_navigation_only(cx: &mut TestAppContext) {
        let (s, cx) = fixture(cx, 100, |s, _| {
            let t = &s.theme;
            div()
                .p(px(16.))
                .child(control("row", "Row", t).size(px(40.)))
                .child(button("Save", ButtonKind::Primary, ControlSize::Regular).build(t))
                .child(text_input(&s.input, t).build())
        });
        let shown = |cx: &mut VisualTestContext| {
            cx.update(|w, cx| {
                let t = &s.read(cx).theme;
                ["row", "Save"].map(|id| ringed(w, w.find(id).bounds(), t))
            })
        };
        assert_eq!(shown(cx), [false; 2], "a new window");
        for (step, expected) in [
            ("click", [false; 2]),
            ("x", [false; 2]),
            ("enter", [false; 2]),
            ("tab", [false, true]),
            ("enter", [false, true]),
            ("shift-tab", [true, false]),
            ("move", [true, false]),
            ("x", [true, false]),
            ("click", [false; 2]),
            ("down", [false; 2]),
            ("enter", [false; 2]),
        ] {
            match step {
                "click" => click(cx, "row"),
                "move" => {
                    cx.simulate_mouse_move(point(px(90.), px(90.)), None, Default::default());
                    draw(cx)
                }
                _ => key(cx, step),
            }
            assert_eq!(shown(cx), expected, "{step}");
            cx.update(|w, _| assert_eq!(w.find("Save").focused(), Some(expected[1]), "{step}: the focus itself stays"));
        }
    }

    #[gpui_kit::test]
    fn the_button_a_dialog_focuses_is_ringed_once_the_keyboard_moves(cx: &mut TestAppContext) {
        let (s, cx) = fixture(cx, 100, |s, _| {
            let root = div().child(control("row", "Row", &s.theme).size(px(40.)));
            let dialog = confirm_dialog("Delete", "Sure?", "Delete", true).cancel_first();
            root.children((!s.events.is_empty()).then(|| dialog.build(&s.theme, |_, _, _| {})))
        });
        key(cx, "tab");
        s.update(cx, |s, cx| {
            s.events.push(1);
            cx.notify()
        });
        crate::shot::finish_frames(cx);
        for ring in [false, true] {
            cx.update(|w, cx| {
                let cancel = w.find("dialog-cancel");
                assert_eq!(cancel.focused(), Some(true));
                assert_eq!(ringed(w, cancel.bounds(), &s.read(cx).theme), ring);
            });
            key(cx, "tab");
            key(cx, "shift-tab");
        }
    }

    #[gpui_kit::test]
    fn focus_rings_leave_transparent_centers(cx: &mut TestAppContext) {
        let (s, cx) = fixture(cx, 100, |s, _| {
            let t = &s.theme;
            div()
                .p(px(16.))
                .gap(px(12.))
                .child(button("Cancel", ButtonKind::Text, ControlSize::Regular).build(t))
                .child(icon_button("Bell", Glyph::Bell, IconButtonSize::Toolbar).state(ButtonState::Focused).build(t))
                .child(toggle("Power", true, ButtonState::Focused, t))
                .child(checkbox("Check", true, false, ButtonState::Focused, t))
                .child(labeled_checkbox("Notify", true, false, ButtonState::Focused, t))
                .child(button("Save", ButtonKind::Primary, ControlSize::Regular).state(ButtonState::Focused).build(t))
        });
        let before = cx.update(|w, _| w.find("Cancel").bounds());
        key(cx, "tab");
        cx.update(|w, cx| {
            let t = &s.read(cx).theme;
            let ink = t.color(StatusInfo);
            let line = px(t.metrics.accent_line).scale(w.scale_factor());
            assert_eq!(before, w.find("Cancel").bounds());
            let scene = w.painted_scene();
            let m = &t.metrics;
            let side = px(m.spacing[3]);
            for name in ["Cancel", "Bell", "Power", "Check", "Notify", "Save"] {
                let mut face = w.find(name).bounds();
                if name == "Power" {
                    face = gpui_kit::Bounds::centered_at(face.center(), gpui_kit::size(side + px(m.spacing[2]), side));
                } else if matches!(name, "Check" | "Notify") {
                    face.size.width = px(m.h24);
                    face = gpui_kit::Bounds::centered_at(face.center(), gpui_kit::size(side, side));
                }
                let expected = face.dilate(px(2. * m.accent_line)).scale(w.scale_factor());
                let center = expected.center();
                assert!(
                    !scene.shadows.iter().any(|shadow| shadow.color == ink && shadow.shape_bounds.contains(&center)),
                    "solid focus shadow on {name}"
                );
                let ring = scene
                    .quads
                    .iter()
                    .find(|q| {
                        q.bounds.contains(&center)
                            && q.border_color == ink
                            && q.background.is_transparent()
                            && q.border_widths.top == line
                            && q.border_widths.bottom == line
                            && q.border_widths.left == line
                            && q.border_widths.right == line
                    })
                    .unwrap_or_else(|| panic!("missing hollow focus ring on {name}"));
                assert_eq!(ring.bounds, expected, "focus outline on {name}");
            }
        });
    }
}
