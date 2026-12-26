//! The one message at the bottom of the window, for an action nothing else confirms. `Shell` mounts it last, in a layer
//! above every dialog. `show` replaces the message on screen. Its bubble neither occludes nor takes focus: its hitbox only
//! reports the pointer, so what lies below still gets the click.
//! Copying reports itself: `ui::clipboard` calls `copied` with whether the text was written, so no caller asks for the
//! message. An icon button runs its click inside `copying`, which takes that report for itself and shows a check mark on
//! the button for `CHECK` instead; a copy that finishes after its click (a value read from the vault) has left that scope
//! and gets the message.
//! `Status` is the leaf that assistive technology reads. GPUI has no builder for a live region, so it writes the node
//! itself; each message has an id of its own, as repeating one message would otherwise change nothing in the tree.
//! The pointer counts as over the message even right after a key press, which GPUI's hover otherwise ignores: a shortcut
//! that copies would else start the clock under a resting pointer.
//! `clear` empties the text as well, so a message cut short by hiding or locking the window does not fade out when the
//! window is back.
use super::*;
use gpui_kit::{Bounds, ClickEvent, EntityId, FocusHandle, Global, GlobalElementId, InspectorElementId, LayoutId, Pixels, Role, Style, Task, WeakEntity};
use rokan_app::{i18n::t, theme::toast_seconds};
use std::time::{Duration, Instant};

pub(super) const CHECK: Duration = Duration::from_millis(1200);

#[derive(Default)]
struct Copies {
    caught: Option<bool>,
    checked: Option<(FocusHandle, Task<()>)>,
}
impl Global for Copies {}

pub(super) fn copied(written: bool, cx: &mut App) {
    if !written {
        show_failure(t("ui-cloud-copy-failed"), cx)
    } else if let Some(caught) = &mut cx.default_global::<Copies>().caught {
        *caught = true
    } else {
        show(t("ui-ai-copied"), cx)
    }
}

pub(super) fn copying(button: FocusHandle, view: EntityId, click: impl Fn(&ClickEvent, &mut Window, &mut App)) -> impl Fn(&ClickEvent, &mut Window, &mut App) {
    move |event, w, cx| {
        cx.default_global::<Copies>().caught = Some(false);
        click(event, w, cx);
        if cx.default_global::<Copies>().caught.take() == Some(true) {
            let clear = cx.spawn(async move |cx| {
                cx.background_executor().timer(CHECK).await;
                cx.update(|cx| {
                    cx.default_global::<Copies>().checked = None;
                    cx.notify(view)
                })
            });
            cx.default_global::<Copies>().checked = Some((button.clone(), clear));
            cx.notify(view)
        }
    }
}

pub(super) fn checked(button: &FocusHandle, cx: &App) -> bool {
    cx.try_global::<Copies>()
        .is_some_and(|c| c.checked.as_ref().is_some_and(|(on, _)| on == button))
}

struct Mounted(WeakEntity<Toast>);
impl Global for Mounted {}

pub fn show(text: impl Into<SharedString>, cx: &mut App) {
    let text = text.into();
    mounted(cx, |toast, cx| toast.show(text, false, cx))
}

pub fn show_failure(text: impl Into<SharedString>, cx: &mut App) {
    let text = text.into();
    mounted(cx, |toast, cx| toast.show(text, true, cx))
}

pub fn clear(cx: &mut App) {
    mounted(cx, |toast, cx| {
        (toast.text, toast.open, toast.hovered, toast.leave) = (SharedString::default(), false, false, None);
        cx.notify()
    })
}

fn mounted(cx: &mut App, change: impl FnOnce(&mut Toast, &mut Context<Toast>)) {
    if let Some(toast) = cx.try_global::<Mounted>().and_then(|m| m.0.upgrade()) {
        toast.update(cx, change)
    }
}

pub struct Toast {
    store: Entity<crate::bridge::Store>,
    text: SharedString,
    failed: bool,
    open: bool,
    hovered: bool,
    serial: usize,
    left: Duration,
    leave: Option<(Instant, Task<()>)>,
}

impl Toast {
    pub fn new(store: Entity<crate::bridge::Store>, cx: &mut Context<Self>) -> Self {
        cx.set_global(Mounted(cx.weak_entity()));
        Self {
            store,
            text: SharedString::default(),
            failed: false,
            open: false,
            hovered: false,
            serial: 0,
            left: Duration::ZERO,
            leave: None,
        }
    }

    fn show(&mut self, text: SharedString, failed: bool, cx: &mut Context<Self>) {
        self.left = Duration::from_secs_f64(toast_seconds(text.to_string()));
        (self.text, self.failed, self.open, self.serial) = (text, failed, true, self.serial + 1);
        if !self.hovered {
            self.leave(cx)
        }
        cx.notify()
    }

    fn leave(&mut self, cx: &mut Context<Self>) {
        let left = self.left;
        let task = cx.spawn(async move |toast, cx| {
            cx.background_executor().timer(left).await;
            let _ = toast.update(cx, |toast, cx| {
                toast.open = false;
                cx.notify()
            });
        });
        self.leave = Some((cx.background_executor().now() + left, task))
    }

    fn hover(&mut self, over: bool, linger: Duration, cx: &mut Context<Self>) {
        self.hovered = over;
        if over {
            if let Some((end, _)) = self.leave.take() {
                self.left = end.saturating_duration_since(cx.background_executor().now())
            }
        } else if self.open {
            self.left = self.left.max(linger);
            self.leave(cx)
        }
    }
}

impl Render for Toast {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let motion = self.store.read(cx).theme().motion;
        let sample = motion::popover(&"toast-motion".into(), self.open, motion, w, cx);
        if self.text.is_empty() || (sample.opacity == 0. && !self.open) {
            self.hovered = false;
            return div();
        }
        let t = self.store.read(cx).theme();
        let m = &t.metrics;
        let (glyph, ink) = if self.failed {
            (Glyph::Warning, StatusAlert)
        } else {
            (Glyph::Check, StatusOk)
        };
        let bubble = div()
            .id("toast")
            .debug_selector(|| "toast".into())
            .flex()
            .items_center()
            .gap(px(m.spacing[1]))
            .max_w(px(m.detail_max))
            .px(px(m.spacing[3]))
            .py(px(m.spacing[2]))
            .rounded(px(m.radius_panel))
            .bg(t.color(PanelRaised))
            .text_color(t.color(TextEmphasis))
            .opacity(sample.opacity)
            .hover_listener_mode(gpui_kit::HoverListenerMode::InputModalityIndependent)
            .on_hover(cx.listener(move |toast, over, _, cx| toast.hover(*over, Duration::from_secs_f64(motion.toast_linger), cx)))
            .child(icon(glyph, px(m.icon_small), t.color(ink)).flex_none())
            .child(div().min_w_0().child(self.text.clone()))
            .child(Status::new(("toast-status", self.serial), self.text.clone()));
        div()
            .absolute()
            .left_0()
            .right_0()
            .bottom(px(m.h24 + m.spacing[3] - sample.offset * m.scale))
            .flex()
            .justify_center()
            .px(px(m.spacing[4]))
            .child(lifted(bubble, t.elevation.floating, t))
    }
}

pub(crate) struct Status {
    id: ElementId,
    text: SharedString,
}
impl Status {
    pub(crate) fn new(id: impl Into<ElementId>, text: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            text: text.into(),
        }
    }
}
impl Element for Status {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }
    fn a11y_role(&self) -> Option<Role> {
        Some(Role::Status)
    }
    fn write_a11y_info(&self, node: &mut gpui_kit::accesskit::Node) {
        node.set_label(self.text.to_string());
        node.set_live(gpui_kit::accesskit::Live::Polite)
    }
    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, w: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        let style = Style {
            position: gpui_kit::Position::Absolute,
            ..Style::default()
        };
        (w.request_layout(style, None, cx), ())
    }
    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), _: &mut Window, _: &mut App) {}
    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), _: &mut (), _: &mut Window, _: &mut App) {}
}

#[cfg(test)]
mod tests {
    use super::super::tests::{click, draw, frame};
    use super::*;
    use crate::{
        bridge::{Source, asset_app, attach, quiet, system},
        shell::tests::{open, shutdown},
    };
    use gpui_kit::{Modifiers, TestAppContext, VisualTestContext, point, size, test::TestWindowExt as _};
    use rokan_app::backend::mock::MockScenario;

    struct Stage {
        store: Entity<crate::bridge::Store>,
        toast: Entity<Toast>,
        focus: FocusHandle,
        clicks: usize,
    }
    impl Render for Stage {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let t = self.store.read(cx).theme();
            let button = |name: &'static str| icon_button(name, Glyph::Copy, IconButtonSize::Inline);
            div()
                .id("below")
                .size_full()
                .track_focus(&self.focus)
                .on_click(cx.listener(|s, _, _, _| s.clicks += 1))
                .child(button("copies").on_click(|_, _, cx| clipboard::copy("secret".into(), cx)).build(t))
                .child(
                    button("later")
                        .on_click(|_, _, cx| cx.spawn(async move |cx| cx.update(|cx| clipboard::copy("secret".into(), cx))).detach())
                        .build(t),
                )
                .child(self.toast.clone())
        }
    }

    fn stage(cx: &mut TestAppContext) -> (Entity<Stage>, &mut VisualTestContext) {
        cx.executor().allow_parking();
        let store = cx.update(|cx| {
            base::init(cx);
            attach(Source::Mock(MockScenario::Showcase), system(), cx)
        });
        let mut stage = None;
        let (_, cx) = cx.add_window_view(|w, cx| {
            let view = cx.new(|cx| Stage {
                toast: cx.new(|cx| Toast::new(store.clone(), cx)),
                store,
                focus: cx.focus_handle(),
                clicks: 0,
            });
            stage = Some(view.clone());
            base::Root::new(view, w, cx)
        });
        let stage = stage.unwrap();
        cx.simulate_resize(size(px(800.), px(600.)));
        cx.update(|w, cx| {
            w.activate_window();
            stage.read(cx).focus.clone().focus(w, cx)
        });
        draw(cx);
        (stage, cx)
    }
    fn close(stage: &Entity<Stage>, cx: &mut VisualTestContext) {
        stage.read_with(cx, |s, cx| s.store.read(cx).core().shutdown())
    }
    fn shown(cx: &mut VisualTestContext) -> bool {
        cx.debug_bounds("toast").is_some()
    }
    fn wait(cx: &mut VisualTestContext, seconds: f64) {
        frame(cx, Duration::from_secs_f64(seconds));
        frame(cx, Duration::from_millis(200));
    }
    fn statuses(cx: &mut VisualTestContext) -> Vec<String> {
        cx.simulate_accessibility_activation();
        draw(cx);
        cx.update(|w, _| {
            let tree: serde_json::Value = serde_json::from_str(&w.debug_a11y_tree_json().unwrap()).unwrap();
            let nodes = tree["nodes"].as_object().unwrap().values();
            nodes
                .filter(|n| n["aria"]["role"] == "Status")
                .map(|n| n["aria"]["label"].as_str().unwrap().to_owned())
                .collect()
        })
    }

    #[gpui_kit::test]
    fn a_copy_shows_a_message_that_the_next_replaces_and_time_removes(cx: &mut TestAppContext) {
        let (stage, cx) = stage(cx);
        assert!(!shown(cx));
        cx.update(|_, cx| clipboard::copy("secret".into(), cx));
        frame(cx, Duration::from_millis(300));
        assert_eq!(statuses(cx), [t("ui-ai-copied")]);
        let bounds = cx.debug_bounds("toast").unwrap();
        assert!(
            (f32::from(bounds.center().x) - 400.).abs() < 1. && bounds.bottom() < px(600.) && bounds.top() > px(500.),
            "{bounds:?}"
        );
        assert!(stage.update_in(cx, |s, w, _| s.focus.is_focused(w)), "the message took the focus");
        wait(cx, 2.);
        cx.update(|_, cx| show("Second", cx));
        frame(cx, Duration::from_millis(300));
        assert_eq!(statuses(cx), ["Second"]);
        wait(cx, 2.);
        assert!(shown(cx), "the second message kept the first one's time");
        wait(cx, 1.5);
        assert!(!shown(cx));
        close(&stage, cx);
    }

    #[gpui_kit::test]
    fn a_failed_copy_says_so_even_from_a_button(cx: &mut TestAppContext) {
        let (stage, cx) = stage(cx);
        clipboard::BUSY.set(1);
        cx.update(|_, cx| clipboard::copy("secret".into(), cx));
        frame(cx, Duration::from_millis(300));
        assert_eq!(statuses(cx), [t("ui-cloud-copy-failed")]);
        assert!(cx.update(|_, cx| cx.read_from_clipboard()).is_none());
        cx.update(|_, cx| clear(cx));
        clipboard::BUSY.set(1);
        click(cx, "copies");
        frame(cx, Duration::from_millis(300));
        assert_eq!(statuses(cx), [t("ui-cloud-copy-failed")], "a check mark confirmed a copy that failed");
        assert!(stage.read_with(cx, |s, cx| s.toast.read(cx).failed));
        close(&stage, cx);
    }

    #[gpui_kit::test]
    fn a_glance_keeps_the_time_left_and_clearing_ends_the_message_at_once(cx: &mut TestAppContext) {
        let (stage, cx) = stage(cx);
        cx.update(|_, cx| show("x".repeat(100), cx));
        wait(cx, 0.8);
        let at = cx.debug_bounds("toast").unwrap().center();
        cx.simulate_mouse_move(at, None, Modifiers::default());
        wait(cx, 0.8);
        cx.simulate_mouse_move(point(px(10.), px(300.)), None, Modifiers::default());
        wait(cx, 6.6);
        assert!(shown(cx), "the pointer cut a long message short");
        wait(cx, 0.6);
        assert!(!shown(cx));
        cx.update(|_, cx| show("Hidden", cx));
        frame(cx, Duration::from_millis(300));
        assert!(shown(cx));
        cx.update(|_, cx| clear(cx));
        draw(cx);
        assert!(!shown(cx));
        close(&stage, cx);
    }

    #[gpui_kit::test]
    fn the_pointer_holds_the_message_and_clicks_pass_through(cx: &mut TestAppContext) {
        let (stage, cx) = stage(cx);
        cx.update(|_, cx| show("Hidden", cx));
        wait(cx, 2.);
        let at = cx.debug_bounds("toast").unwrap().center();
        cx.simulate_mouse_move(at, None, Modifiers::default());
        wait(cx, 20.);
        assert!(shown(cx), "the message left under the pointer");
        cx.simulate_click(at, Modifiers::default());
        assert_eq!(stage.read_with(cx, |s, _| s.clicks), 1);
        cx.simulate_mouse_move(point(px(10.), px(300.)), None, Modifiers::default());
        wait(cx, 1.5);
        assert!(shown(cx));
        wait(cx, 0.6);
        assert!(!shown(cx));
        close(&stage, cx);
    }

    #[gpui_kit::test]
    fn an_icon_button_that_copies_shows_a_check_mark_instead(cx: &mut TestAppContext) {
        let (stage, cx) = stage(cx);
        click(cx, "copies");
        assert!(!shown(cx));
        assert_eq!(statuses(cx), [t("ui-ai-copied")]);
        frame(cx, Duration::from_millis(1300));
        assert!(statuses(cx).is_empty());
        click(cx, "later");
        frame(cx, Duration::from_millis(300));
        assert!(shown(cx), "a copy that ends after its click still gets the message");
        close(&stage, cx);
    }

    #[test]
    fn the_check_mark_takes_the_place_of_the_glyph() {
        struct Copies(Theme);
        impl Render for Copies {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div().child(
                    icon_button("copies", Glyph::Copy, IconButtonSize::Inline)
                        .on_click(|_, _, cx| clipboard::copy("secret".into(), cx))
                        .build(&self.0),
                )
            }
        }
        let core = quiet(MockScenario::Showcase);
        let theme = Theme::new(&core.settings().theme());
        core.shutdown();
        let mut app = asset_app();
        let mut window = app.open_window(|_, _| Copies(theme));
        let inks = |window: &mut gpui_kit::TestAppWindow<Copies>| {
            window.draw();
            window.update(|_, w, _| w.painted_scene().monochrome_sprites.iter().map(|s| s.color).collect::<Vec<_>>())
        };
        let ok = window.update(|view, _, _| view.0.color(StatusOk));
        assert!(!inks(&mut window).contains(&ok));
        let at = window.update(|_, w, _| w.find("copies").bounds().center());
        window.simulate_click(at, gpui_kit::MouseButton::Left);
        assert_eq!(inks(&mut window), [ok]);
    }

    #[gpui_kit::test]
    fn the_message_rises_in_and_reduced_motion_only_fades_it(cx: &mut TestAppContext) {
        let (stage, cx) = stage(cx);
        for reduced in [false, true] {
            cx.update(|_, cx| {
                let choice = if reduced {
                    base::ReduceMotionPreference::Reduce
                } else {
                    base::ReduceMotionPreference::Allow
                };
                base::set_reduce_motion_preference(choice, cx);
                show("Moved", cx)
            });
            draw(cx);
            frame(cx, Duration::from_millis(10));
            let entering = cx.debug_bounds("toast").unwrap();
            frame(cx, Duration::from_millis(300));
            draw(cx);
            let rest = cx.debug_bounds("toast").unwrap();
            assert_eq!(entering.top() > rest.top(), !reduced, "{entering:?} {rest:?}");
            cx.executor().advance_clock(Duration::from_millis(3300));
            draw(cx);
            assert_eq!(shown(cx), !reduced, "reduced motion ends the message at once");
            frame(cx, Duration::from_millis(300));
            assert!(!shown(cx));
        }
        close(&stage, cx);
    }

    #[gpui_kit::test]
    fn the_shell_shows_the_message_over_a_dialog(cx: &mut TestAppContext) {
        let (store, shell, cx) = open(cx, MockScenario::Showcase);
        cx.update(|w, cx| {
            w.activate_window();
            shell.update(cx, |s, cx| {
                s.quit = Some((
                    rokan_app::sessions::ConfirmText {
                        title: "Quit".into(),
                        message: "Quit".into(),
                        action: "Quit".into(),
                    },
                    SheetLife::default(),
                ));
                cx.notify()
            })
        });
        cx.update(|_, cx| show("Hidden", cx));
        frame(cx, Duration::from_millis(300));
        let at = cx.debug_bounds("toast").expect("the shell shows the message").center();
        cx.simulate_mouse_move(at, None, Modifiers::default());
        wait(cx, 20.);
        assert!(shown(cx), "the dialog's backdrop took the pointer");
        for lock in [false, true] {
            cx.update(|_, cx| show("Hidden", cx));
            frame(cx, Duration::from_millis(300));
            assert!(shown(cx));
            if lock {
                store.update(cx, |s, cx| {
                    s.lock_epoch += 1;
                    cx.notify()
                });
            } else {
                cx.update(crate::shell::hide);
            }
            draw(cx);
            assert!(!shown(cx), "lock={lock}");
        }
        shutdown(&store, cx);
    }
}
