//! Mirrors RokanTerminal/ClipboardGate.swift. Subscribe once per window, including hidden sessions.
//! Text a remote program puts on the clipboard is written here and not through `ui::clipboard`: nobody asked for it on
//! this side, and a program that writes often would keep the message on screen.

use super::view::TerminalView;
use crate::{
    bridge::{ClipboardRequest, Store},
    ui::{MenuItem, menu, motion},
};
use gpui_kit::{AnyElement, App, ClipboardItem, Context, Entity, Pixels, Point, Window, div, prelude::*};
use rokan_app::{i18n::t, icons::Icon as Glyph};

#[allow(clippy::disallowed_methods)]
pub(crate) fn subscribe<T: 'static>(store: &Entity<Store>, window: &mut Window, cx: &mut Context<T>) {
    cx.subscribe_in(store, window, |_, store, event: &ClipboardRequest, w, cx| {
        let store = store.read(cx);
        if w.is_window_active() && store.settings().osc52_write && store.core().sessions().accept_clipboard(event.session.clone(), event.generation) {
            cx.write_to_clipboard(ClipboardItem::new_string(event.text.clone()));
        }
    })
    .detach();
}

impl TerminalView {
    pub fn copy(&self, cx: &mut App) -> bool {
        let Some(text) = self.available().and_then(|t| t.selection_text()) else {
            return false;
        };
        crate::ui::clipboard::copy(text, cx);
        true
    }

    pub fn paste(&mut self, cx: &mut Context<Self>) {
        if let Some(item) = cx.read_from_clipboard() {
            self.paste_item(item, cx)
        }
    }

    pub(super) fn show_menu(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let shown = cx.new(|_| true);
        self.menu = Some((at, shown));
        cx.notify();
    }

    pub(super) fn context_menu(&mut self, w: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (at, shown) = self.menu.as_ref()?;
        let open = *shown.read(cx);
        let sample = motion::menu(
            &("terminal-menu-animation", cx.entity_id()).into(),
            open,
            self.store.read(cx).theme().motion,
            w,
            cx,
        );
        if !open && sample.opacity == 0. {
            self.menu = None;
            return None;
        }
        let origin = *at - self.bounds()?.origin;
        let copy = cx.weak_entity();
        let paste = copy.clone();
        let items = vec![
            MenuItem::new(t("ui-terminal-copy"), Glyph::Copy, move |_, cx| {
                let _ = copy.update(cx, |v, cx| v.copy(cx));
            }),
            MenuItem::new(t("ui-terminal-paste"), Glyph::ClipboardText, move |_, cx| {
                let _ = paste.update(cx, |v, cx| v.paste(cx));
            }),
        ];
        Some(
            div()
                .absolute()
                .left(origin.x)
                .top(origin.y)
                .child(menu(items).controlled(("terminal-menu", cx.entity_id()).into(), shown.clone(), sample, self.store.read(cx).theme()))
                .into_any_element(),
        )
    }
}
