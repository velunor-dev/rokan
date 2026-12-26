//! The dialog of the forwards between two servers. The core decides, orders and words all that it shows; what is here
//! holds the focus, the scroll position and what is typed but not handed over. The list of the forwards belongs to the
//! firewall page (`manage/forwards.rs`).
use crate::{
    bridge::Store,
    icons::icon,
    sheet,
    theme::{Theme, ThemeColorName::*},
    ui,
};
use gpui_kit::{AnyElement, App, Context, Div, Entity, Window, div, prelude::*, px};
use rokan_app::{
    app::{AppPage, ModelId},
    icons::Icon as Glyph,
    tunnels::*,
};
use std::{rc::Rc, sync::Arc};
use ui::{ButtonKind, ControlSize};

pub(crate) mod dialog;
pub(crate) mod shot;
#[cfg(test)]
mod tests;

pub(crate) fn running(core: &rokan_app::app::App) -> bool {
    core.tunnels().form().is_some_and(|form| matches!(form.stage, TunnelStage::Running { .. }))
}

pub(crate) fn open(store: &Entity<Store>, connection: String, w: &mut Window, cx: &mut App) {
    store.read(cx).core().tunnels().open(connection);
    dialog::show(store, w, cx)
}

pub(crate) fn open_between(store: &Entity<Store>, entry: String, target: Option<String>, w: &mut Window, cx: &mut App) {
    store.read(cx).core().tunnels().open_between(entry, target);
    dialog::show(store, w, cx)
}

pub(crate) fn follow(store: &Entity<Store>, ManageJump { connection, section }: ManageJump, cx: &mut App) {
    let root = store.read(cx);
    let (core, manage) = (root.core().clone(), root.features.manage.clone());
    manage.update(cx, |m, cx| m.jump(connection, section, cx));
    core.navigate(AppPage::Manage);
}

pub(crate) fn act(store: &Entity<Store>, connection: String, action: HostForwardAction, w: &mut Window, cx: &mut App) {
    let tunnels = store.read(cx).core().tunnels();
    match tunnels.act(connection, action) {
        Some(jump) => follow(store, jump, cx),
        None => dialog::show(store, w, cx),
    }
}

pub(crate) fn dot(dot: TunnelDot, theme: &Theme) -> AnyElement {
    let status = match dot {
        TunnelDot::Good => ui::Status::Ok,
        TunnelDot::Warning => ui::Status::Warn,
        TunnelDot::Alert => ui::Status::Alert,
        TunnelDot::Off => ui::Status::Offline,
        TunnelDot::Connecting => return div().flex_none().child(ui::spinner(theme)).into_any_element(),
    };
    ui::status_dot("tunnel-dot", status, theme).into_any_element()
}
