//! One dialog on the one route test of the core, which decides and words all that it shows. The dialog holds what is
//! typed but not entered, the focus and the scroll position.
//! The test ends when the dialog begins to close, not when its exit has played. `on_release` ends it where the sheet
//! goes at once: a lock, hiding the window, quitting. A dialog that closed by itself leaves the core alone there, as
//! the next test may run by then.
//! The dialog draws again only for another snapshot, so a signal without news costs one comparison.
//! The rows begin at the first one again when the question changes, the places, the method, the port or the direction,
//! and with a new round.
//! Enter in a field enters its text and leaves the dialog open. The address field takes the place of the menu of the
//! end while it is typed in. Its text counts on Enter or when the field loses the focus; Esc and an empty field keep
//! the end as it was.
use crate::{bridge::Store, sheet, shortcuts::OpenRoute, ui};
use gpui_kit::{App, Context, Entity, Focusable, ScrollHandle, Window, base::input::InputState, prelude::*};
use rokan_app::{app::ModelId, i18n::t, route::*};
use std::{rc::Rc, sync::Arc};
use ui::list_nav::ListFocus;

pub(crate) mod shot;
mod view;
pub(crate) use view::{spoken, title};

pub(crate) struct Dialog {
    store: Entity<Store>,
    route: Arc<RouteTest>,
    shown: Rc<RouteSnapshot>,
    address: Entity<InputState>,
    port: Entity<InputState>,
    typing: bool,
    start: ListFocus,
    end: ListFocus,
    rows: ListFocus,
    row: usize,
    scroll: ScrollHandle,
    life: ui::SheetLife,
}

pub fn open(action: &OpenRoute, w: &mut Window, cx: &mut App) {
    let Some(shell) = sheet::root(w, cx) else { return };
    let store = shell.read(cx).store.clone();
    let route = store.read(cx).core().route();
    route.open(action.entry.clone());
    present(store, route, w, cx)
}

fn present(store: Entity<Store>, route: Arc<RouteTest>, w: &mut Window, cx: &mut App) {
    let Some(shown) = route.snapshot() else { return };
    let view = cx.new(|cx| Dialog::new(store, route, shown, w, cx));
    sheet::present(view.into(), w, cx);
}

fn question(shown: &RouteSnapshot) -> (&RoutePlace, &RoutePlace, bool, &str, RouteSide) {
    (&shown.start, &shown.end, shown.tcp, &shown.port, shown.selected)
}

impl Dialog {
    fn new(store: Entity<Store>, route: Arc<RouteTest>, shown: RouteSnapshot, w: &mut Window, cx: &mut Context<Self>) -> Self {
        let address = ui::input_state(t("ui-route-end"), t("ui-route-address-placeholder"), false, w, cx);
        let port = ui::input_state(t("ui-editor-port"), "", false, w, cx);
        ui::fill_input(&port, shown.port.clone(), w, cx);
        ui::on_commit(&address, w, cx, |s, text, w, cx| s.enter_address(&text, w, cx));
        ui::on_commit(&port, w, cx, |s, text, _, _| s.route.set_port(text.into()));
        let pulse = store.read(cx).pulse(ModelId::Route).clone();
        cx.observe(&pulse, |s, _, cx| s.refresh(cx)).detach();
        cx.on_release(|s, _| {
            if !s.life.closing() {
                s.route.close()
            }
        })
        .detach();
        Self {
            store,
            route,
            shown: shown.into(),
            address,
            port,
            typing: false,
            start: ListFocus::new(cx),
            end: ListFocus::new(cx),
            rows: ListFocus::new(cx),
            row: 0,
            scroll: ScrollHandle::new(),
            life: Default::default(),
        }
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.life.closing() {
            return;
        }
        let Some(shown) = self.route.snapshot() else {
            self.life.close(cx);
            return;
        };
        if question(&self.shown) != question(&shown) {
            self.rewind()
        }
        if *self.shown != shown {
            self.shown = shown.into();
            cx.notify()
        }
    }

    fn typed(&self) -> String {
        match &self.shown.end {
            RoutePlace::Address { text } => text.clone(),
            _ => String::new(),
        }
    }

    fn type_address(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        ui::fill_input(&self.address, self.typed(), w, cx);
        self.typing = true;
        self.address.update(cx, |input, cx| {
            input.focus(w, cx);
            input.select_all(w, cx)
        });
        cx.notify()
    }

    fn enter_address(&mut self, text: &str, w: &mut Window, cx: &mut Context<Self>) {
        if !self.typing {
            return;
        }
        self.route.set_end(RoutePlace::Address { text: text.into() });
        self.refresh(cx);
        self.leave_address(w, cx)
    }

    fn leave_address(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.typing = false;
        if self.address.focus_handle(cx).is_focused(w) {
            self.end.row().focus(w, cx)
        }
        cx.notify()
    }

    fn rewind(&mut self) {
        self.row = 0;
        self.scroll.set_offset(Default::default())
    }

    fn reply(&mut self, done: &bool, w: &mut Window, cx: &mut Context<Self>) {
        let typing = [&self.address, &self.port].into_iter().any(|input| input.focus_handle(cx).is_focused(w));
        if !(*done && typing) {
            self.close(cx)
        }
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        if self.life.close(cx) {
            self.route.close()
        }
    }
}

#[cfg(test)]
mod tests;
