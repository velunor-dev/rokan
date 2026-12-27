//! Keep the drag surface separate from interactive siblings. Windows maps control
//! hitboxes to native non-client actions. AppKit needs explicit drag gestures.
//! The drag areas and caption buttons are lifted above every dialog layer (`lift`), each occluding, so a dialog's or
//! sheet's occluding backdrop never hides them from the native hit test: the window still moves, minimises, maximises
//! and closes while a dialog is up, as with a native modal, while the toolbar controls between them stay in the window
//! layer under the backdrop. They paint above the scrim, as a native title bar is never dimmed.
//! The caption buttons take no focus, from Tab or the mouse, so pressing one leaves focus where it was and an open
//! dialog's Esc, Enter and Tab still act on it.
//! Linux has no non-client hit test, so there the drag area and the buttons act themselves. The desktop says which
//! buttons there are and on which side; with a frame from the system the window draws none. A press moves the window only
//! once the pointer moves, as a move that starts at once can take the second press of a double click. That first move
//! counts wherever it lands, as the free parts of the bar are narrow.

use crate::theme::{Theme, ThemeColorName::*};
use crate::ui;
use gpui_kit::base::Button;
use gpui_kit::prelude::*;
use gpui_kit::{App, Corners, Decorations, Div, Pixels, Window, WindowButton, WindowButtonLayout, WindowControlArea, WindowControls, div, px, rgb, white};
use rokan_app::i18n::t;
use rokan_app::icons::Icon;
const CAPTION_WIDTH: f32 = 48.;
type Side = [Option<WindowButton>; 3];

pub(crate) fn captions(w: &Window, cx: &App) -> WindowButtonLayout {
    captions_in(
        cx.button_layout().filter(|_| cfg!(target_os = "linux")),
        w.window_decorations(),
        w.window_controls(),
    )
}

fn captions_in(layout: Option<WindowButtonLayout>, decorations: Decorations, can: WindowControls) -> WindowButtonLayout {
    let all = WindowButtonLayout {
        left: [None; 3],
        right: [WindowButton::Minimize, WindowButton::Maximize, WindowButton::Close].map(Some),
    };
    if cfg!(windows) {
        return all;
    }
    let shown = |button: &WindowButton| {
        decorations != Decorations::Server
            && match button {
                WindowButton::Minimize => can.minimize,
                WindowButton::Maximize => can.maximize,
                WindowButton::Close => true,
            }
    };
    let layout = layout.unwrap_or(all);
    WindowButtonLayout {
        left: layout.left.map(|b| b.filter(shown)),
        right: layout.right.map(|b| b.filter(shown)),
    }
}

pub(crate) fn captions_width(side: Side) -> f32 {
    side.iter().flatten().count() as f32 * CAPTION_WIDTH
}

pub struct TitleBar;
impl TitleBar {
    pub(crate) fn menu(theme: &Theme, store: gpui_kit::Entity<crate::bridge::Store>) -> gpui_kit::AnyElement {
        ui::title_menu(Self::trigger(theme), store, theme)
    }
    fn trigger(theme: &Theme) -> Button {
        ui::icon_button(t("ui-nav-more"), Icon::DotsThree, ui::IconButtonSize::Toolbar)
            .id("title-menu")
            .look(ui::IconLook::Tool)
            .ink(TextSecondary)
            .trigger(theme)
            .debug_selector(|| "title-menu".into())
    }
    pub(crate) fn drag(size: impl FnOnce(Div) -> Div) -> gpui_kit::Deferred {
        let drag = size(area(WindowControlArea::Drag)).occlude();
        #[cfg(target_os = "macos")]
        let drag = drag.on_mouse_down(gpui_kit::MouseButton::Left, |event, window, _| {
            if event.click_count == 2 {
                window.titlebar_double_click();
            } else {
                window.start_window_move();
            }
        });
        #[cfg(target_os = "linux")]
        let drag = linux_drag(drag);
        lift(drag)
    }
    pub(crate) fn render(theme: &Theme, captions: WindowButtonLayout, window: &Window, left: Div, right: Div) -> Div {
        let m = &theme.metrics;
        let corners = crate::frame::corners(window);
        let buttons = |side: Side, first, last| {
            let count = side.iter().flatten().count();
            side.into_iter().flatten().enumerate().map(move |(i, button)| {
                let corners = Corners {
                    top_left: if i == 0 { first } else { px(0.) },
                    top_right: if i + 1 == count { last } else { px(0.) },
                    ..Default::default()
                };
                caption(button, corners, theme, window)
            })
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .w_full()
            .h(px(m.h44))
            .bg(theme.color(Toolbar))
            .child(div().absolute().bottom_0().w_full().h(px(m.separator)).bg(theme.color(Separator)))
            .children(buttons(captions.left, corners.top_left, px(0.)))
            .child(left)
            .child(Self::drag(|d| d.flex_1().h_full()))
            .child(right)
            .children(buttons(captions.right, px(0.), corners.top_right))
    }
}

fn caption(button: WindowButton, corners: Corners<Pixels>, theme: &Theme, window: &Window) -> gpui_kit::Deferred {
    let m = &theme.metrics;
    let maximized = window.is_maximized();
    let (control, label) = match button {
        WindowButton::Minimize => (WindowControlArea::Min, "ui-menu-minimize"),
        WindowButton::Maximize if maximized => (WindowControlArea::Max, "ui-window-restore"),
        WindowButton::Maximize => (WindowControlArea::Max, "ui-window-maximize"),
        WindowButton::Close => (WindowControlArea::Close, "ui-close"),
    };
    let look = ui::control(button.id(), t(label), theme)
        .window_control_area(control)
        .debug_selector(|| format!("{control:?}"))
        .focusable(false)
        .on_click(move |event, w, cx| {
            // Windows answers the mouse itself, and the test window has no controls.
            if cfg!(any(windows, test)) && !matches!(event, gpui_kit::ClickEvent::Keyboard(_)) {
                return;
            }
            match button {
                WindowButton::Minimize => w.minimize_window(),
                WindowButton::Maximize => w.zoom_window(),
                WindowButton::Close => match crate::document::root(w, cx) {
                    Some(document) => document.update(cx, |s, cx| s.close(w, cx)),
                    None => crate::shell::close(w, cx),
                },
            }
        })
        .occlude()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .w(px(CAPTION_WIDTH))
        .h_full()
        .hover(|s| {
            if cfg!(windows) && button == WindowButton::Close {
                s.bg(rgb(0xe81123)).text_color(white())
            } else {
                s.bg(theme.color(HoverButton)).text_color(theme.color(TextEmphasis))
            }
        });
    let look = crate::frame::round(look, corners);
    #[cfg(windows)]
    let look = look
        .text_size(px(m.count))
        .text_color(theme.color(TextSecondary))
        .font_family(caption_font())
        .child(match button {
            WindowButton::Minimize => "\u{e921}",
            WindowButton::Maximize if maximized => "\u{e923}",
            WindowButton::Maximize => "\u{e922}",
            WindowButton::Close => "\u{e8bb}",
        });
    #[cfg(not(windows))]
    let look = look.child(crate::icons::icon(
        match button {
            WindowButton::Minimize => Icon::Minus,
            WindowButton::Maximize if maximized => Icon::CopySimple,
            WindowButton::Maximize => Icon::Stop,
            WindowButton::Close => Icon::X,
        },
        px(m.icon_small),
        theme.color(TextSecondary),
    ));
    lift(look)
}

#[cfg(target_os = "linux")]
fn linux_drag(area: Div) -> Div {
    use gpui_kit::{MouseButton::Left, MouseMoveEvent, canvas};
    thread_local! { static PRESSED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }
    let area = area
        .on_mouse_down(Left, |event, w, _| {
            PRESSED.set(event.click_count == 1);
            if event.click_count == 2 {
                w.zoom_window()
            }
        })
        .on_mouse_up(Left, |_, _, _| PRESSED.set(false))
        .on_mouse_up_out(Left, |_, _, _| PRESSED.set(false))
        .child(canvas(
            |_, _, _| {},
            |_, (), w, _| {
                w.on_mouse_event(|event: &MouseMoveEvent, phase, w, _| {
                    if phase.capture() && event.pressed_button == Some(Left) && PRESSED.take() {
                        w.start_window_move()
                    }
                })
            },
        ));
    ui::context_click(area, |at, w, _| w.show_window_menu(at))
}

pub(crate) fn lift(control: impl IntoElement) -> gpui_kit::Deferred {
    gpui_kit::deferred(control).with_priority(gpui_kit::base::TOP_PRIORITY)
}

fn area(control: WindowControlArea) -> Div {
    div().window_control_area(control).debug_selector(|| format!("{control:?}"))
}

#[cfg(windows)]
fn caption_font() -> &'static str {
    use std::sync::LazyLock;
    use windows_sys::{Wdk::System::SystemServices::RtlGetVersion, Win32::System::SystemInformation::OSVERSIONINFOW};
    static FONT: LazyLock<&str> = LazyLock::new(|| {
        let mut version: OSVERSIONINFOW = unsafe { std::mem::zeroed() };
        version.dwOSVersionInfoSize = size_of::<OSVERSIONINFOW>() as u32;
        if unsafe { RtlGetVersion(&mut version) } == 0 && version.dwBuildNumber >= 22000 {
            "Segoe Fluent Icons"
        } else {
            "Segoe MDL2 Assets"
        }
    });
    *FONT
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::{draw, quiet};
    use gpui_kit::{TestAppContext, VisualTestContext, point, size};
    use rokan_app::backend::mock::MockScenario;

    fn full() -> WindowButtonLayout {
        captions_in(None, Decorations::Client { tiling: Default::default() }, Default::default())
    }

    #[cfg(not(windows))]
    #[test]
    fn captions_follow_the_button_layout() {
        use WindowButton::*;
        let framed = Decorations::Client { tiling: Default::default() };
        let all = WindowControls::default();
        let only = WindowControls { minimize: false, ..all };
        let side = |buttons: &[WindowButton]| std::array::from_fn(|i| buttons.get(i).copied());
        let layout = |left, right| WindowButtonLayout {
            left: side(left),
            right: side(right),
        };
        for (asked, decorations, can, left, right) in [
            (None, framed, all, &[][..], &[Minimize, Maximize, Close][..]),
            (Some(layout(&[], &[Close])), framed, all, &[], &[Close]),
            (Some(layout(&[Close, Minimize, Maximize], &[])), framed, all, &[Close, Minimize, Maximize], &[]),
            (Some(layout(&[Close], &[Minimize, Maximize])), framed, only, &[Close], &[Maximize]),
            (Some(layout(&[Close], &[Maximize])), Decorations::Server, all, &[], &[]),
        ] {
            let shown = captions_in(asked, decorations, can);
            for (side, expected) in [(shown.left, left), (shown.right, right)] {
                assert_eq!(side.into_iter().flatten().collect::<Vec<_>>(), expected, "{asked:?}");
                assert_eq!(captions_width(side), expected.len() as f32 * CAPTION_WIDTH);
            }
        }
    }

    #[gpui_kit::test]
    fn titlebar_hit_areas(cx: &mut TestAppContext) {
        let core = quiet(MockScenario::FirstRun);
        let theme = Theme::new(&core.settings().theme());
        let height = px(theme.metrics.h44);
        let ink = theme.color(StatusInfo);
        cx.update(gpui_kit::base::init);
        cx.update(crate::ui::track);
        let (_, cx) = cx.add_window_view(|w, cx| {
            let bar = cx.new(|_| TestBar(theme));
            gpui_kit::base::Root::new(bar, w, cx)
        });
        cx.simulate_resize(size(px(1440.), px(900.)));
        draw(cx);
        for (name, x) in [("Min", 1296.), ("Max", 1344.), ("Close", 1392.)] {
            let area = cx.debug_bounds(name).unwrap();
            assert_eq!(area.origin, point(px(x), px(0.)));
            assert_eq!(area.size, size(px(48.), height));
        }
        use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
        cx.update(|w, _| {
            for (id, key) in [("minimize", "ui-menu-minimize"), ("maximize", "ui-window-maximize"), ("close", "ui-close")] {
                assert_eq!(w.find(id).role(), Some(gpui_kit::Role::Button));
                assert_eq!(w.find_by_label(&t(key)).bounds(), w.find(id).bounds());
            }
        });
        let drag = cx.debug_bounds("Drag").unwrap();
        let menu = cx.debug_bounds("title-menu").unwrap();
        assert_eq!(drag.origin, point(px(0.), px(0.)));
        assert_eq!(drag.size, size(menu.origin.x, height));
        assert_eq!(menu.right(), px(1296.));
        for dpi in [1.5, 2.] {
            cx.simulate_scale_factor_change(dpi);
            draw(cx);
            cx.update(|w, _| {
                for id in ["minimize", "maximize", "close"] {
                    let area = w.find(id).bounds().scale(w.scale_factor());
                    assert_eq!(area.size, size(px(48.).scale(dpi), height.scale(dpi)));
                }
            });
        }
        cx.simulate_keystrokes("tab");
        draw(cx);
        cx.update(|w, _| {
            assert!(
                w.painted_scene()
                    .shadows
                    .iter()
                    .any(|s| s.inset.as_bool() && s.color == ink && s.bounds.contains(&menu.center().scale(w.scale_factor())))
            )
        });
        cx.simulate_keystrokes("enter");
        draw(cx);
        cx.update(|w, _| assert!(w.try_find(("menu-item", 0usize)).is_some()));
        core.shutdown();
    }

    #[gpui_kit::test]
    fn pressing_a_caption_button_leaves_focus_in_the_dialog(cx: &mut TestAppContext) {
        use gpui_kit::test::TestWindowExt as _;
        let core = quiet(MockScenario::FirstRun);
        let theme = Theme::new(&core.settings().theme());
        cx.update(gpui_kit::base::init);
        let replies = Replies::default();
        let shared = replies.clone();
        let (_, cx) = cx.add_window_view(|w, cx| {
            let behind = cx.new(|_| Behind(theme, 1, Default::default(), shared));
            gpui_kit::base::Root::new(behind, w, cx)
        });
        cx.update(|w, _| w.activate_window());
        cx.simulate_resize(size(px(1440.), px(900.)));
        crate::shot::finish_frames(cx);
        for caption in ["Min", "Max", "Close"] {
            let before = cx.update(|w, cx| w.focused(cx));
            assert!(before.is_some());
            let at = cx.debug_bounds(caption).unwrap().center();
            cx.simulate_click(at, Default::default());
            draw(cx);
            assert_eq!(cx.update(|w, cx| w.focused(cx)), before, "{caption}: focus stays");
            for (key, reply) in [("escape", false), ("enter", true)] {
                cx.simulate_keystrokes(key);
                draw(cx);
                assert_eq!(replies.borrow_mut().pop(), Some(reply), "{caption}: {key} reaches the dialog");
            }
            cx.simulate_keystrokes("tab");
            draw(cx);
            cx.update(|w, _| {
                let inside = ["dialog-cancel", "dialog-confirm"].iter().any(|id| w.find(*id).focused() == Some(true));
                assert!(inside, "{caption}: tab stays in the dialog");
            });
        }
        core.shutdown();
    }

    type Replies = std::rc::Rc<std::cell::RefCell<Vec<bool>>>;
    struct Behind(Theme, usize, std::rc::Rc<std::cell::Cell<usize>>, Replies);
    impl Render for Behind {
        fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let t = &self.0;
            let clicks = self.2.clone();
            let tool = ui::icon_button("Tool", Icon::Gear, ui::IconButtonSize::Toolbar)
                .look(ui::IconLook::Tool)
                .on_click(move |_, _, _| clicks.set(clicks.get() + 1))
                .build(t);
            let dialog = || {
                let replies = self.3.clone();
                ui::confirm_dialog("Save", "Save it?", "Save", false).build(t, move |ok, _, _| replies.borrow_mut().push(*ok))
            };
            div()
                .size_full()
                .flex()
                .flex_col()
                .child(TitleBar::render(t, full(), window, div(), div().child(tool)))
                .child(div().flex_1())
                .when(self.1 == 1, |e| e.child(dialog()))
                .when(self.1 == 2, |e| e.child(div().absolute().inset_0().occlude().child(dialog().dimmed())))
        }
    }

    #[gpui_kit::test]
    fn window_controls_stay_live_over_a_dialog_or_sheet_and_the_toolbar_does_not(cx: &mut TestAppContext) {
        use gpui_kit::{MouseButton, MouseDownEvent, MouseUpEvent, PlatformInput, test::TestWindowExt as _};
        let core = quiet(MockScenario::FirstRun);
        let theme = Theme::new(&core.settings().theme());
        let hover = theme.color(HoverButton);
        let close = if cfg!(windows) { rgb(0xe81123).into() } else { hover };
        cx.update(gpui_kit::base::init);
        let clicks = std::rc::Rc::new(std::cell::Cell::new(0));
        let shared = clicks.clone();
        let mut view = None;
        let (_, cx) = cx.add_window_view(|w, cx| {
            let behind = cx.new(|_| Behind(theme, 0, shared, Default::default()));
            view = Some(behind.clone());
            gpui_kit::base::Root::new(behind, w, cx)
        });
        let view = view.unwrap();
        cx.update(|w, _| w.activate_window());
        cx.simulate_resize(size(px(1440.), px(900.)));
        draw(cx);
        let lit = |cx: &mut VisualTestContext, at: gpui_kit::Point<gpui_kit::Pixels>, hover: gpui_kit::Hsla| {
            cx.simulate_mouse_move(at, None, Default::default());
            crate::shot::finish_frames(cx);
            cx.update(|w, _| {
                let at = at.scale(w.scale_factor());
                w.painted_scene()
                    .quads
                    .iter()
                    .any(|q| q.bounds.contains(&at) && q.background.as_solid() == Some(hover))
            })
        };
        let press = |cx: &mut VisualTestContext, (position, button)| {
            cx.update(|w, cx| {
                let down = MouseDownEvent {
                    button,
                    position,
                    click_count: 1,
                    ..Default::default()
                };
                let up = MouseUpEvent {
                    button,
                    position,
                    click_count: 1,
                    ..Default::default()
                };
                let r#move = gpui_kit::MouseMoveEvent {
                    position,
                    ..Default::default()
                };
                w.dispatch_event(PlatformInput::MouseMove(r#move), cx);
                let propagate = w.dispatch_event(PlatformInput::MouseDown(down), cx).propagate;
                w.dispatch_event(PlatformInput::MouseUp(up), cx);
                propagate
            })
        };
        let mut open = vec![];
        for mode in [0, 1, 2] {
            view.update(cx, |v, cx| {
                v.1 = mode;
                cx.notify()
            });
            crate::shot::finish_frames(cx);
            let drag = cx.debug_bounds("Drag").unwrap().center();
            let captions: Vec<_> = ["Min", "Max", "Close"].map(|c| cx.debug_bounds(c).unwrap().center()).into();
            let passes: Vec<bool> = std::iter::once((drag, MouseButton::Middle))
                .chain(captions.iter().map(|at| (*at, MouseButton::Left)))
                .map(|at| press(cx, at))
                .collect();
            if mode == 0 {
                open = passes;
            } else {
                assert_eq!(
                    passes, open,
                    "mode {mode}: presses on the drag area and captions reach the window as without a dialog"
                );
            }
            for (at, fill) in captions.into_iter().zip([hover, hover, close]) {
                assert!(lit(cx, at, fill), "mode {mode}: caption hover at {at:?}");
            }
            let tool = cx.update(|w, _| w.find("Tool").bounds().center());
            assert_eq!(lit(cx, tool, hover), mode == 0, "mode {mode}: toolbar hover");
            let before = clicks.get();
            cx.simulate_click(tool, Default::default());
            draw(cx);
            assert_eq!(clicks.get() - before, usize::from(mode == 0), "mode {mode}: toolbar click");
        }
        assert!(open[0], "the drag area takes no press itself");
        core.shutdown();
    }

    struct TestBar(Theme);
    impl Render for TestBar {
        fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            TitleBar::render(
                &self.0,
                full(),
                window,
                div(),
                div().child(ui::menu(vec![ui::MenuItem::new("Zoom In", rokan_app::icons::Icon::Plus, |_, _| {})]).build(
                    "title-popover",
                    TitleBar::trigger(&self.0),
                    &self.0,
                )),
            )
        }
    }
}
