//! Mirrors CommandBarModel and applyQuickCommand. A failed or zero-target send
//! leaves the draft untouched. The bar edits a shared command field (ui::command_input),
//! so a multi-line draft reaches the core, which rejects it.
use super::{page::*, sync::receiving};
use gpui_kit::{
    Focusable, KeyDownEvent,
    base::input::{InputEvent, TextareaState},
};
use rokan_app::{
    commands::{BarLine, CommandDelivery},
    settings::QuickClick,
};

pub(super) struct Bar {
    pub input: Entity<TextareaState>,
    pub growth: f32,
    line: BarLine,
    placeholder: String,
    pending_focus: bool,
}
impl Bar {
    pub fn new(w: &mut Window, cx: &mut Context<TerminalPage>) -> Self {
        let placeholder = t("ui-command-bar-placeholder");
        let input = ui::command_input(placeholder.clone(), w, cx);
        cx.subscribe(&input, |p, input, e: &InputEvent, cx| {
            if matches!(e, InputEvent::Change) && p.bar.growth != ui::command_growth(&input, p.store.read(cx).theme(), cx) {
                cx.notify()
            }
        })
        .detach();
        Self {
            input,
            growth: 0.,
            line: BarLine::default(),
            placeholder,
            pending_focus: false,
        }
    }
}
pub(crate) struct Apply(pub String, pub QuickClick);
impl gpui_kit::EventEmitter<Apply> for Store {}
impl TerminalPage {
    pub(super) fn forget_bar(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.show_line(BarLine::default(), w, cx);
        self.bar.pending_focus = false;
        self.error = None;
    }
    pub(super) fn bar_visible(&self, cx: &App) -> bool {
        let s = self.store.read(cx);
        s.settings().command_bar || s.sessions().sync_input
    }
    fn focus_terminal(&self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(v) = &self.view {
            v.focus_handle(cx).focus(w, cx)
        }
    }
    pub(super) fn toggle_bar(&mut self, on: bool, w: &mut Window, cx: &mut Context<Self>) {
        let core = self.store.read(cx).core().clone();
        if !on {
            self.bar.pending_focus = false;
            if self.store.read(cx).sessions().sync_input {
                core.sessions().set_sync_targets(Default::default());
            }
            self.focus_terminal(w, cx)
        }
        cx.spawn(async move |weak, cx| {
            if let Err(e) = core.settings().set_command_bar(on).await {
                let _ = weak.update(cx, |p, cx| {
                    p.bar.pending_focus = false;
                    p.error = Some(e.to_string());
                    cx.notify()
                });
            }
        })
        .detach()
    }
    pub(crate) fn fill_bar(&mut self, line: Option<String>, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = line {
            self.show_line(BarLine { text, ..Default::default() }, w, cx)
        }
        self.bar.pending_focus = true;
        if !self.bar_visible(cx) {
            self.toggle_bar(true, w, cx)
        }
        cx.notify()
    }
    fn show_line(&mut self, line: BarLine, w: &mut Window, cx: &mut Context<Self>) {
        ui::fill_input(&self.bar.input, line.text.clone(), w, cx);
        self.bar.line = line;
        cx.notify()
    }
    fn deliver(&mut self, line: String, click: QuickClick, cx: &mut Context<Self>) -> CommandDelivery {
        let store = self.store.read(cx);
        let delivery = store.core().commands().send(store.sessions().focused.clone(), line, click);
        if !delivery.to_bar {
            self.error = delivery.message.clone();
            cx.notify()
        }
        delivery
    }
    pub(super) fn apply(&mut self, Apply(line, click): &Apply, w: &mut Window, cx: &mut Context<Self>) {
        let delivery = self.deliver(line.clone(), *click, cx);
        let state = self.store.read(cx).sessions();
        if delivery.to_bar {
            self.fill_bar(Some(line.clone()), w, cx)
        } else if delivery.sent && (!state.sync_input || state.focused.as_ref().and_then(|id| session(state, id)).is_some_and(|s| s.receiving)) {
            self.focus_terminal(w, cx)
        }
    }
    fn send(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let line = ui::input_value(&self.bar.input, cx).to_string();
        if self.deliver(line, QuickClick::Execute, cx).sent {
            self.show_line(BarLine::default(), w, cx)
        }
    }
    fn key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let input = self.bar.input.read(cx);
        if !self.bar.input.focus_handle(cx).is_focused(w) || input.is_composing() {
            return;
        }
        let key = event.keystroke.key.as_str();
        match key {
            "escape" => self.focus_terminal(w, cx),
            "up" | "down" => {
                let line = BarLine {
                    text: ui::input_value(&self.bar.input, cx).to_string(),
                    ..self.bar.line.clone()
                };
                if let Some(line) = self.store.read(cx).core().commands().recall(line, key == "up") {
                    self.show_line(line, w, cx)
                }
            }
            _ => return,
        }
        w.prevent_default();
        cx.stop_propagation()
    }
    pub(super) fn command_bar(&mut self, w: &mut Window, cx: &mut Context<Self>) -> Div {
        let state = self.store.read(cx).sessions();
        let sync = state.sync_input;
        let n = receiving(state);
        let placeholder = if sync {
            label_count("ui-command-bar-placeholder-all".into(), n)
        } else {
            t("ui-command-bar-placeholder")
        };
        if self.bar.placeholder != placeholder {
            self.bar.input.update(cx, |i, cx| i.set_placeholder(placeholder.clone(), w, cx));
            self.bar.placeholder = placeholder
        }
        if self.bar.pending_focus {
            self.bar.pending_focus = false;
            let focus = self.bar.input.focus_handle(cx);
            w.defer(cx, move |w, cx| focus.focus(w, cx))
        }
        let store = self.store.read(cx);
        let state = store.sessions();
        let theme = store.theme();
        let m = &theme.metrics;
        let title = if sync {
            label_count("ui-sync-active".into(), n)
        } else {
            state
                .focused
                .as_deref()
                .and_then(|id| session(state, id))
                .map(|s| s.name.clone())
                .unwrap_or_default()
        };
        let btn = |label: &'static str, glyph| {
            ui::button(t(label), ui::ButtonKind::Text, ui::ControlSize::Compact)
                .id(label)
                .icon(glyph)
                .on_click(cx.listener(move |p, _, _, cx| match label {
                    "ui-command-history-button" => p.store.update(cx, |_, cx| cx.emit(super::page::ShowHistory)),
                    _ => p.sync_input(false, cx),
                }))
                .build(theme)
        };
        let mut row = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(m.spacing[2]))
            .px(px(m.spacing[2]))
            .size_full()
            .bg(theme.color(Panel))
            .border_t(px(m.separator))
            .border_color(theme.color(Separator))
            .key_context("CommandHistory")
            .on_key_down(cx.listener(Self::key))
            .child(
                div()
                    .max_w(px(m.detail_width))
                    .truncate()
                    .text_color(theme.color(if sync { StatusWarn } else { TextSecondary }))
                    .child(format!("{title}  ›")),
            )
            .child(ui::command_field(
                "command-input",
                &self.bar.input,
                m.h28,
                theme,
                cx,
                cx.listener(|p, _, w, cx| p.send(w, cx)),
            ));
        if sync {
            for label in ["ui-sync-edit", "ui-sync-stop"] {
                row = row.child(
                    ui::button(t(label), ui::ButtonKind::Text, ui::ControlSize::Compact)
                        .id(label)
                        .on_click(cx.listener(move |s, _, _, cx| s.sync_input(label == "ui-sync-edit", cx)))
                        .build(theme),
                )
            }
        } else {
            row = row
                .child(btn("ui-command-history-button", Glyph::Clock))
                .child(btn("ui-sync-open", Glyph::ArrowLineRight))
        }
        row
    }
}
#[gpui_kit::test]
fn command_bar_focus_fill_recall_and_enter(cx: &mut gpui_kit::TestAppContext) {
    use crate::{
        bridge::{draw, wait_until},
        shell::tests::shutdown,
    };
    use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
    let (store, page, core, cx) = super::page::tests::fixture(cx);
    let session = core.sessions().open_local();
    wait_until(cx, |cx| {
        page.read_with(cx, |p, _| p.view.is_some())
            && core
                .sessions()
                .state()
                .sessions
                .iter()
                .any(|s| s.id == session && s.status == SessionStatus::Connected)
    });
    draw(cx);
    let input = page.read_with(cx, |p, _| p.bar.input.clone());
    core.navigate(rokan_app::app::AppPage::Overview);
    wait_until(cx, |cx| page.read_with(cx, |p, _| p.view.is_none()));
    draw(cx);
    cx.dispatch_action(FillCommandBar { line: "pwd".into() });
    wait_until(cx, |cx| page.read_with(cx, |p, cx| p.view.is_some() && p.bar_visible(cx)));
    draw(cx);
    draw(cx);
    cx.update(|w, cx| assert!(input.focus_handle(cx).is_focused(w)));
    assert_eq!(cx.read(|cx| ui::input_value(&input, cx)), "pwd");
    cx.simulate_keystrokes("enter");
    assert!(cx.read(|cx| ui::input_value(&input, cx).is_empty()));
    wait_until(cx, |cx| {
        store.read_with(cx, |s, _| s.commands().entries.first().is_some_and(|c| c.line == "pwd"))
    });
    cx.update(|w, cx| w.input("ls", cx));
    let lines = |cx: &mut gpui_kit::VisualTestContext| {
        draw(cx);
        cx.update(|w, cx| w.find_by_label(&t("ui-command-bar-placeholder")).bounds().size.height / px(store.read(cx).theme().metrics.h20))
    };
    assert_eq!(lines(cx), 1.);
    cx.simulate_keystrokes("alt-enter");
    assert_eq!(cx.read(|cx| ui::input_value(&input, cx)), "ls\n");
    assert_eq!(lines(cx), 2.);
    cx.simulate_keystrokes("backspace");
    assert_eq!(lines(cx), 1.);
    cx.simulate_keystrokes("shift-enter");
    assert!(cx.read(|cx| ui::input_value(&input, cx).is_empty()));
    wait_until(cx, |cx| {
        store.read_with(cx, |s, _| s.commands().entries.first().is_some_and(|c| c.line == "ls"))
    });
    cx.dispatch_action(FillCommandBar { line: "draft".into() });
    draw(cx);
    for (key, line) in [("up", "ls"), ("down", "draft")] {
        cx.simulate_keystrokes(key);
        assert_eq!(cx.read(|cx| ui::input_value(&input, cx)), line);
    }
    cx.simulate_keystrokes("escape");
    cx.update(|w, cx| assert!(page.read(cx).view.as_ref().unwrap().focus_handle(cx).is_focused(w)));
    store.update(cx, |_, cx| cx.emit(Apply("a\nb".into(), QuickClick::Fill)));
    draw(cx);
    assert_eq!(cx.read(|cx| ui::input_value(&input, cx)), "a\nb");
    assert_eq!(lines(cx), 2.);
    cx.simulate_keystrokes("enter");
    assert_eq!(cx.read(|cx| ui::input_value(&input, cx)), "a\nb");
    let refused = page.read_with(cx, |p, _| p.error.clone());
    assert!(refused.is_some());
    store.update(cx, |_, cx| cx.emit(Apply("c\nd".into(), QuickClick::Fill)));
    draw(cx);
    assert_eq!(cx.read(|cx| ui::input_value(&input, cx)), "c\nd");
    assert_eq!(page.read_with(cx, |p, _| p.error.clone()), refused, "filling the bar alone keeps the banner");
    cx.dispatch_action(FillCommandBar { line: String::new() });
    draw(cx);
    cx.update(|w, cx| {
        let input = gpui_kit::ElementInputHandler::new(Default::default(), input.clone());
        gpui_kit::test::TestInput::new(input, w).compose_text(None, "zhong", None, cx)
    });
    cx.simulate_keystrokes("shift-enter");
    assert_eq!(
        cx.read(|cx| (ui::input_value(&input, cx).to_string(), input.read(cx).is_composing())),
        ("zhong".into(), false)
    );
    cx.update(|w, cx| {
        let input = gpui_kit::ElementInputHandler::new(Default::default(), input.clone());
        gpui_kit::test::TestInput::new(input, w).compose_text(None, "pin", None, cx)
    });
    cx.simulate_keystrokes("escape");
    assert_eq!(
        cx.read(|cx| (ui::input_value(&input, cx).to_string(), input.read(cx).is_composing())),
        ("zhongpin".into(), false)
    );
    cx.update(|w, cx| assert!(input.focus_handle(cx).is_focused(w)));
    shutdown(&store, cx)
}
