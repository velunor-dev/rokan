//! Mirrors CommandHistoryPanel.swift. History selection only fills the command bar.
use super::page::*;
enum Operation {
    Delete(String),
    Clear,
    Reload,
}
pub(super) struct History {
    store: Entity<Store>,
    busy: bool,
    error: Option<String>,
}
impl History {
    pub(super) fn new(store: Entity<Store>, cx: &mut Context<Self>) -> Self {
        let mut epoch = store.read(cx).lock_epoch;
        cx.observe(&store, move |s: &mut Self, store, cx| {
            if epoch != store.read(cx).lock_epoch {
                epoch = store.read(cx).lock_epoch;
                s.error = None;
            }
            cx.notify()
        })
        .detach();
        Self {
            store,
            busy: false,
            error: None,
        }
    }
    fn run(&mut self, op: Operation, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let commands = self.store.read(cx).core().commands();
        let guard = crate::lock::Guard::new(self.store.read(cx));
        self.busy = true;
        self.error = None;
        cx.notify();
        cx.spawn(async move |weak, cx| {
            let result = match op {
                Operation::Delete(id) => commands.delete(id).await,
                Operation::Clear => commands.clear().await,
                Operation::Reload => commands.reload().await,
            };
            let _ = weak.update(cx, |s, cx| {
                s.busy = false;
                if guard.valid() {
                    s.error = result.err().map(|e| e.to_string())
                }
                cx.notify()
            });
        })
        .detach();
    }
    fn clear(&self, w: &mut Window, cx: &mut Context<Self>) {
        let view = cx.weak_entity();
        crate::sheet::ask(
            |_| {
                let title = t("ui-command-history-clear");
                ui::confirm_dialog(title.clone(), t("ui-command-history-clear-confirm"), title, true)
            },
            |s| s.boot().page == rokan_app::app::AppPage::Terminal,
            move |yes, _, cx| {
                if yes {
                    let _ = view.update(cx, |s, cx| s.run(Operation::Clear, cx));
                }
            },
            w,
            cx,
        )
    }
}
impl Render for History {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let store = self.store.read(cx);
        let state = store.commands();
        let theme = store.theme();
        let m = &theme.metrics;
        let mut root = div().size_full().flex().flex_col();
        if !state.entries.is_empty() || state.error.is_some() {
            root = root.child(
                ui::panel_header(theme)
                    .child(label_count("ui-command-history-count".into(), state.entries.len() as u32))
                    .child(div().flex_1())
                    .child(
                        ui::button(t("ui-command-history-clear"), ui::ButtonKind::Text, ui::ControlSize::Compact)
                            .icon(Glyph::Trash)
                            .disabled(self.busy)
                            .on_click(cx.listener(|s, _, w, cx| s.clear(w, cx)))
                            .build(theme),
                    ),
            )
        } else {
            root = root.child(
                div()
                    .p(px(m.spacing[2]))
                    .text_color(theme.color(TextTertiary))
                    .child(t("ui-command-history-empty")),
            )
        }
        if let Some(err) = self.error.as_ref().or(state.error.as_ref()) {
            root = root.child(
                div().flex().items_center().child(ui::error_text("history-error", err.clone(), theme)).child(
                    ui::button(t("ui-retry"), ui::ButtonKind::Text, ui::ControlSize::Compact)
                        .disabled(self.busy)
                        .on_click(cx.listener(|s, _, _, cx| s.run(Operation::Reload, cx)))
                        .build(theme),
                ),
            )
        }
        let rows = state.entries.iter().enumerate().map(|(i, entry)| {
            let line = entry.line.clone();
            let id = entry.id.clone();
            div()
                .id(("history", i))
                .flex()
                .items_center()
                .h(px(m.h28))
                .px(px(m.spacing[2]))
                .hover(|s| s.bg(theme.color(HoverRow)))
                .child(
                    ui::control("fill", line.clone(), theme)
                        .flex_1()
                        .min_w_0()
                        .justify_start()
                        .font_family(theme.terminal_family.clone())
                        .child(div().truncate().child(line.clone()))
                        .on_click(move |_, w, cx| w.dispatch_action(Box::new(FillCommandBar { line: line.clone() }), cx)),
                )
                .child(
                    ui::icon_button(t("ui-delete"), Glyph::Trash, ui::IconButtonSize::Inline)
                        .disabled(self.busy)
                        .on_click(cx.listener(move |s, _, _, cx| s.run(Operation::Delete(id.clone()), cx)))
                        .build(theme),
                )
        });
        root.child(ui::scroll("history-rows", div().flex_1().min_h_0(), ui::ScrollAxis::Vertical).children(rows))
    }
}
#[gpui_kit::test]
fn history_panel_delete_and_clear_confirm(cx: &mut gpui_kit::TestAppContext) {
    use crate::{
        bridge::wait_until,
        shell::tests::{click, shutdown},
    };
    let (store, _, core, cx) = super::page::tests::fixture(cx);
    let session = core.sessions().open_local();
    wait_until(cx, |_| {
        core.sessions()
            .state()
            .sessions
            .iter()
            .any(|s| s.id == session && s.status == SessionStatus::Connected)
    });
    let panel = cx.update(|_, cx| cx.new(|cx| History::new(store.clone(), cx)));
    let commands = core.commands();
    for line in ["pwd", "ls"] {
        assert!(commands.send(Some(session.clone()), line.into(), rokan_app::settings::QuickClick::Execute).sent)
    }
    wait_until(cx, |_| commands.state().entries.len() >= 2);
    let entries = commands.state().entries;
    panel.update(cx, |s, cx| s.run(Operation::Delete(entries[0].id.clone()), cx));
    wait_until(cx, |cx| {
        !panel.read_with(cx, |s, _| s.busy) && commands.state().entries.len() == entries.len() - 1
    });
    for yes in [false, true] {
        panel.update_in(cx, |s, w, cx| s.clear(w, cx));
        click(cx, if yes { "dialog-confirm" } else { "dialog-cancel" });
        crate::shot::finish_frames(cx);
        wait_until(cx, |cx| !panel.read_with(cx, |s, _| s.busy));
        assert_eq!(commands.state().entries.is_empty(), yes)
    }
    shutdown(&store, cx)
}

#[gpui_kit::test]
fn lock_forgets_history_confirmation(cx: &mut gpui_kit::TestAppContext) {
    let (store, page, core, cx) = super::page::tests::fixture(cx);
    futures::executor::block_on(core.set_password(None, "test".into())).unwrap();
    super::page::tests::ready(&page, &core.sessions().open_local(), cx);
    let history = cx.update(|_, cx| cx.new(|cx| History::new(store.clone(), cx)));
    history.update_in(cx, |s, w, cx| s.clear(w, cx));
    let shell = cx.update(|w, cx| crate::sheet::root(w, cx).unwrap());
    assert!(shell.read_with(cx, |s, _| s.sheet.is_some()));
    futures::executor::block_on(core.lock());
    history.update(cx, |s, cx| s.run(Operation::Delete("missing".into()), cx));
    crate::bridge::wait_until(cx, |cx| {
        store.read_with(cx, |s, _| s.boot().lock.locked) && !history.read_with(cx, |s, _| s.busy)
    });
    assert!(shell.read_with(cx, |s, _| s.sheet.is_none()) && history.read_with(cx, |s, _| s.error.is_none()));
    crate::shell::tests::shutdown(&store, cx);
}
