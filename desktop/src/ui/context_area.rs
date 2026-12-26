//! Every context menu opens through `context_area`: a right click opens it at the pointer, and the Menu key or
//! Shift+F10 on the focus path opens it from the keyboard at the focused row's bottom-left corner. Both stop there.
//! Pages select the row inside `open` and focus their list before they show the menu, which gives the focus back to what
//! had it when it opened.
//! `Menu::context` adds only the keyboard half (`context_key`) to its trigger, since its popover takes the right click
//! itself and anchors at the trigger's corner either way. A list whose focus sits on the list itself takes
//! `context_list`, which answers the keys only while the list holds focus: a toolbar inside it keeps them, and its rows
//! take `context_area` so the keys from a control inside a row open that row. `context_click` is the pointer half.
//! A page that draws its own menu at a point (a window-level menu, or a menu over such a list) answers
//! `Opening::Keyboard` by marking the row and rendering `context_anchor` on it for one frame; the anchor reports the
//! row's corner after paint. Nothing is drawn while no keyboard opening is pending.
//! An area with one menu for all of it, as the header of a table is, takes `Menu::over`: the menu opens at the pointer, or
//! at the bottom-left corner of the area from the keyboard.
//! The terminal's own surface keeps the Menu key and Shift+F10 for the program running in it.
//! `press_right` is for shots, which have no pointer.
use super::*;
use gpui_kit::{FocusHandle, KeyDownEvent, MouseButton, Pixels, Point, canvas};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Opening {
    Pointer(Point<Pixels>),
    Keyboard,
}

pub fn is_menu_key(e: &KeyDownEvent) -> bool {
    let k = &e.keystroke;
    let m = k.modifiers;
    let plain = !(m.control || m.alt || m.platform);
    plain && (k.key == "menu" && !m.shift || k.key == "f10" && m.shift)
}

pub fn context_click<E: InteractiveElement>(row: E, open: impl Fn(Point<Pixels>, &mut Window, &mut App) + 'static) -> E {
    row.on_mouse_down(MouseButton::Right, move |e, w, cx| {
        cx.stop_propagation();
        open(e.position, w, cx)
    })
}

pub fn context_key<E: InteractiveElement>(area: E, open: impl Fn(&mut Window, &mut App) + 'static) -> E {
    area.on_key_down(move |e, w, cx| {
        if is_menu_key(e) {
            cx.stop_propagation();
            open(w, cx)
        }
    })
}

pub fn context_list<E: InteractiveElement>(list: E, focus: &FocusHandle, open: impl Fn(&mut Window, &mut App) + 'static) -> E {
    let own = focus.clone();
    list.track_focus(focus).on_key_down(move |e, w, cx| {
        if is_menu_key(e) && own.is_focused(w) {
            cx.stop_propagation();
            open(w, cx)
        }
    })
}

pub fn context_area<E: InteractiveElement>(area: E, open: impl Fn(Opening, &mut Window, &mut App) + Clone + 'static) -> E {
    let key = open.clone();
    context_key(context_click(area, move |at, w, cx| open(Opening::Pointer(at), w, cx)), move |w, cx| {
        key(Opening::Keyboard, w, cx)
    })
}

pub fn context_anchor(open: impl FnOnce(Point<Pixels>, &mut Window, &mut App) + 'static) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, w, cx| w.defer(cx, move |w, cx| open(bounds.bottom_left(), w, cx)),
    )
    .absolute()
    .inset_0()
}

pub(crate) fn press_right(position: Point<Pixels>, w: &mut Window, cx: &mut App) {
    let press = gpui_kit::MouseDownEvent {
        button: MouseButton::Right,
        position,
        click_count: 1,
        ..Default::default()
    };
    w.dispatch_event(gpui_kit::PlatformInput::MouseDown(press), cx);
}

#[cfg(test)]
pub(crate) fn right_press(at: Point<Pixels>, cx: &mut gpui_kit::VisualTestContext) {
    cx.simulate_mouse_down(at, MouseButton::Right, Default::default())
}

#[cfg(test)]
pub(crate) fn assert_column_menu(at: Point<Pixels>, cx: &mut gpui_kit::VisualTestContext) {
    use gpui_kit::test::TestQueryExt as _;
    let reset = rokan_app::i18n::t("ui-columns-reset");
    assert!(cx.update(|w, _| w.try_find_by_label(&reset).is_none()));
    right_press(at, cx);
    crate::shot::finish_frames(cx);
    let item = cx.update(|w, _| w.find_by_label(&reset).bounds());
    let window = cx.update(|w, _| w.viewport_size());
    assert!(
        item.right() < window.width && item.left() < at.x + px(16.) && item.right() > at.x,
        "{at:?} {item:?}"
    );
    crate::shot::press("escape", cx);
    assert!(cx.update(|w, _| w.try_find_by_label(&reset).is_none()));
}

#[cfg(test)]
mod tests {
    use super::super::tests::*;
    use super::*;

    #[derive(Default)]
    struct Opened(Vec<Opening>, Option<Point<Pixels>>);
    impl gpui_kit::Global for Opened {}

    #[gpui_kit::test]
    fn right_click_menu_key_and_shift_f10_open_the_area(cx: &mut TestAppContext) {
        let (s, cx) = fixture(cx, 100, |s, cx| {
            let anchor = s.events.contains(&1);
            div()
                .mt(px(40.))
                .on_key_down(cx.listener(|s, _: &KeyDownEvent, _, _| s.events.push(100)))
                .child(
                    context_area(control("row", "Row", &s.theme).w(px(200.)).h(px(32.)), |o, _, cx| {
                        cx.default_global::<Opened>().0.push(o)
                    })
                    .when(anchor, |e| {
                        e.relative().child(context_anchor(|at, _, cx| cx.default_global::<Opened>().1 = Some(at)))
                    }),
                )
        });
        cx.update(|_, cx| cx.set_global(Opened::default()));
        let row = cx.update(|w, _| w.find("row").bounds());
        right_press(row.center(), cx);
        key(cx, "tab");
        s.update(cx, |s, _| s.events.clear());
        for k in ["shift-f10", "menu", "f10", "ctrl-shift-f10"] {
            key(cx, k)
        }
        cx.update(|_, cx| {
            assert_eq!(cx.global::<Opened>().0, [Opening::Pointer(row.center()), Opening::Keyboard, Opening::Keyboard]);
            assert_eq!(cx.global::<Opened>().1, None);
        });
        s.update(cx, |s, cx| {
            assert_eq!(s.events, [100, 100]);
            s.events.push(1);
            cx.notify()
        });
        draw(cx);
        draw(cx);
        cx.update(|_, cx| assert_eq!(cx.global::<Opened>().1, Some(row.bottom_left())));
    }

    #[gpui_kit::test]
    fn context_menu_opens_from_the_keyboard_at_the_trigger_corner(cx: &mut TestAppContext) {
        let (_, cx) = fixture(cx, 100, |s, _| {
            let trigger = control("row", "Row", &s.theme).w(px(200.)).h(px(32.));
            div()
                .mt(px(40.))
                .child(menu(vec![MenuItem::new("Choice", Glyph::Copy, |_, _| {})]).context("row-menu", trigger, &s.theme))
        });
        key(cx, "tab");
        key(cx, "shift-f10");
        frame(cx, std::time::Duration::from_secs(1));
        cx.update(|w, _| {
            let row = w.find("row").bounds();
            let item = w.find_by_label("Choice").bounds();
            assert!(item.top() >= row.bottom() && item.top() < row.bottom() + px(16.), "{row:?} {item:?}");
            assert!(item.left() >= row.left() && item.left() < row.left() + px(16.), "{row:?} {item:?}");
        });
        key(cx, "escape");
        frame(cx, std::time::Duration::from_secs(1));
        cx.update(|w, _| assert!(w.try_find_by_label("Choice").is_none()));
        key(cx, "menu");
        cx.update(|w, _| assert!(w.try_find_by_label("Choice").is_some()));
    }

    struct Owners(FocusHandle, Vec<&'static str>);
    impl gpui_kit::Global for Owners {}

    #[gpui_kit::test]
    fn a_list_answers_only_its_own_focus_and_a_row_answers_its_controls(cx: &mut TestAppContext) {
        let (_, cx) = fixture(cx, 100, |s, cx| {
            if !cx.has_global::<Owners>() {
                let focus = cx.focus_handle();
                cx.set_global(Owners(focus, vec![]))
            }
            let focus = cx.global::<Owners>().0.clone();
            let row = context_area(
                div().id("row").child(control("action", "Action", &s.theme).w(px(80.)).h(px(24.))),
                |_, _, cx| cx.global_mut::<Owners>().1.push("row"),
            );
            div().child(
                context_list(div().id("list").mt(px(40.)), &focus, |_, cx| cx.global_mut::<Owners>().1.push("list"))
                    .child(control("tool", "Tool", &s.theme).w(px(80.)).h(px(24.)))
                    .child(row),
            )
        });
        click(cx, "tool");
        key(cx, "menu");
        click(cx, "action");
        key(cx, "shift-f10");
        cx.update(|w, cx| cx.global::<Owners>().0.clone().focus(w, cx));
        key(cx, "menu");
        cx.update(|_, cx| assert_eq!(cx.global::<Owners>().1, ["row", "list"]));
    }

    #[gpui_kit::test]
    fn a_menu_over_an_area_opens_at_the_pointer_or_at_its_corner(cx: &mut TestAppContext) {
        let (s, cx) = fixture(cx, 100, |s, cx| {
            let press = cx.listener(|s, _, _, _| s.events.push(1));
            let head = div()
                .w(px(1920.))
                .h(px(28.))
                .child(control("head", "Head", &s.theme).w(px(200.)).h_full().on_click(press));
            let items = vec![MenuItem::new("Choice", Glyph::Copy, |_, _| {})];
            div().child(div().mt(px(40.)).child(menu(items).over("head-menu", head, &s.theme)))
        });
        let window = cx.update(|w, _| w.viewport_size());
        let head = cx.update(|w, _| w.find("head").bounds());
        let choice = |cx: &mut VisualTestContext| cx.update(|w, _| w.try_find_by_label("Choice").map(|item| item.bounds()));
        for at in [head.center(), point(px(500.), head.center().y), point(window.width - px(4.), head.center().y)] {
            right_press(at, cx);
            crate::shot::finish_frames(cx);
            let item = choice(cx).unwrap_or_else(|| panic!("nothing at {at:?}"));
            assert!(item.top() >= at.y && item.top() < at.y + px(16.), "{at:?} {item:?}");
            assert!(
                item.left() >= at.x && item.left() < at.x + px(16.) || item.right() > window.width - px(32.),
                "{at:?} {item:?}"
            );
            assert!(item.right() < window.width, "{item:?}");
            crate::shot::press("escape", cx);
            assert_eq!(choice(cx), None);
        }
        key(cx, "tab");
        for k in ["menu", "shift-f10"] {
            crate::shot::press(k, cx);
            let item = choice(cx).unwrap();
            assert!(item.top() >= head.bottom() && item.left() < head.left() + px(16.), "{item:?}");
            crate::shot::press("escape", cx);
            assert_eq!(cx.update(|w, _| w.find("head").focused()), Some(true), "{k}");
        }
        s.read_with(cx, |s, _| assert!(s.events.is_empty()));
        cx.update(|w, cx| assert_eq!(w.simulate_next_frame(cx), 0));
    }
}
