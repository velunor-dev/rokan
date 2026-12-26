//! Mirrors RokanViews/Terminal/SearchBar.swift. Only an explicit close restores terminal focus.

use super::view::TerminalView;
use crate::{
    bridge::Store,
    theme::ThemeColorName::*,
    ui::{self, IconButtonSize},
};
use gpui_kit::{
    Context, Entity, Focusable, WeakEntity, Window,
    base::{
        TestSupportExt as _,
        input::{InputEvent, InputState},
    },
    div,
    prelude::*,
    px,
};
use rokan_app::{i18n::t, icons::Icon};
use rokan_term::session::Terminal;
use std::sync::Arc;

pub(super) struct SearchChanged;
impl gpui_kit::EventEmitter<SearchChanged> for TerminalView {}

pub struct SearchBar {
    store: Entity<Store>,
    view: WeakEntity<TerminalView>,
    terminal: Arc<Terminal>,
    input: Entity<InputState>,
    problem: Option<&'static str>,
    position: Option<String>,
}

impl TerminalView {
    pub fn open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.search.is_none() {
            let Some(terminal) = self.available().cloned() else { return };
            let store = self.store.clone();
            let view = cx.weak_entity();
            self.search = Some(cx.new(|cx| {
                let name = t("ui-search-placeholder");
                let input = ui::input_state(name.clone(), name, false, window, cx);
                cx.subscribe(&input, SearchBar::changed).detach();
                SearchBar {
                    store,
                    view,
                    terminal,
                    input,
                    problem: None,
                    position: None,
                }
            }));
            cx.emit(SearchChanged);
            cx.notify();
        }
        if let Some(bar) = &self.search {
            bar.read(cx).input.focus_handle(cx).focus(window, cx);
        }
    }

    pub fn search_bar(&self) -> Option<Entity<SearchBar>> {
        self.search.clone()
    }

    pub(super) fn dismiss_search(&mut self) {
        if self.search.take().is_some()
            && let Some(t) = &self.terminal
        {
            t.search_clear();
        }
    }
}

impl SearchBar {
    fn changed(&mut self, input: Entity<InputState>, event: &InputEvent, cx: &mut Context<Self>) {
        if matches!(event, InputEvent::Change) && !input.read(cx).is_composing() {
            self.problem = self.terminal.search(&ui::input_value(&input, cx)).err().map(|_| "ui-search-invalid");
            self.position = None;
            cx.notify();
        }
    }

    fn step(&mut self, forward: bool, cx: &mut Context<Self>) {
        if self.problem == Some("ui-search-invalid") {
            return;
        }
        self.problem = (!self.terminal.search_next(forward)).then_some("ui-search-no-match");
        self.position = self.terminal.search_position().map(|(index, total)| format!("{index}/{total}"));
        cx.notify();
    }

    fn close(&self, w: &mut Window, cx: &mut Context<Self>) {
        let _ = self.view.update(cx, |view, cx| {
            view.dismiss_search();
            cx.emit(SearchChanged);
            view.focus_handle(cx).focus(w, cx);
            cx.notify();
        });
    }
}

impl Render for SearchBar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.store.read(cx).theme();
        let button = |name, icon| ui::icon_button(t(name), icon, IconButtonSize::Toolbar).press();
        let m = &theme.metrics;
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(m.spacing[2]))
            .px(px(m.spacing[3]))
            .h(px(m.h36))
            .bg(theme.color(Panel))
            .key_context("TerminalSearch")
            .on_key_down(cx.listener(|this, ev: &gpui_kit::KeyDownEvent, w, cx| {
                if this.input.read(cx).is_composing() {
                    return;
                }
                match ev.keystroke.key.as_str() {
                    "escape" => this.close(w, cx),
                    "enter" if this.input.focus_handle(cx).is_focused(w) => this.step(!ev.keystroke.modifiers.shift, cx),
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .child(
                div().min_w_0().w(px(8. * m.h32)).child(
                    ui::text_input(&self.input, theme)
                        .icon(Icon::MagnifyingGlass)
                        .search_field(self.problem.is_some()),
                ),
            )
            .when_some(self.problem, |d, p| {
                let message = gpui_kit::SharedString::from(t(p));
                d.child(
                    ui::error_text("search-error", message.clone(), theme)
                        .id("search-error")
                        .test_support()
                        .role(gpui_kit::Role::Status)
                        .aria_label(message)
                        .min_w_0()
                        .truncate(),
                )
            })
            .when_some(self.position.clone(), |d, p| d.child(div().text_color(theme.color(TextSecondary)).child(p)))
            .child(
                button("ui-search-previous", Icon::CaretUp)
                    .on_click(cx.listener(|s, _, _, cx| s.step(false, cx)))
                    .build(theme),
            )
            .child(
                button("ui-search-next", Icon::CaretDown)
                    .on_click(cx.listener(|s, _, _, cx| s.step(true, cx)))
                    .build(theme),
            )
            .child(div().flex_1())
            .child(
                button("ui-close-search", Icon::X)
                    .on_click(cx.listener(|s, _, w, cx| s.close(w, cx)))
                    .build(theme),
            )
    }
}
