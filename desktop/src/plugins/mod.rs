//! The plugins of the app: the page with its list and details, and the dialogs that install, update and show them. The core
//! gives every text, count, button and reason; nothing here decides what can be done where.
//! The dialogs belong to the window (see dialogs.rs), as the page of a host opens the same ones.
mod detail;
mod dialogs;
pub(crate) mod files;
mod install;
mod page;
pub mod shot;
mod sidebar;
pub mod store;
mod table;
#[cfg(test)]
mod tests;

use crate::{
    bridge::Store,
    dock::PanelDef,
    theme::{Theme, ThemeColorName::*},
    ui,
};
pub(crate) use dialogs::{hide, observe, refusal, sheet_height, sheet_width};
use gpui_kit::{AnyElement, AnyView, App, Context, Div, Entity, Hsla, Pixels, SharedString, Window, base, div, prelude::*, px};
use rokan_app::{
    i18n::t,
    icons::Icon as Glyph,
    layout::Dock,
    manage::ManageDot,
    plugins::{
        list::{PluginButton, PluginCommand},
        model::*,
    },
};
use std::{collections::HashMap, sync::Arc};
use store::PluginsStore;

pub(crate) fn mark(icon: Option<&SharedString>, size: Pixels, ink: Hsla) -> gpui_kit::Svg {
    let mark = match icon {
        Some(path) => gpui_kit::svg().path(path.clone()).size(size).text_color(ink),
        None => crate::icons::icon(Glyph::Puzzle, size, ink),
    };
    mark.flex_none()
}

pub(crate) fn glyph(command: PluginCommand) -> Glyph {
    match command {
        PluginCommand::Install => Glyph::Plus,
        PluginCommand::Files => Glyph::Folder,
        PluginCommand::Uninstall | PluginCommand::ForceRemove => Glyph::Trash,
        _ => Glyph::ArrowClockwise,
    }
}

fn dot(dot: ManageDot, busy: bool, theme: &Theme) -> AnyElement {
    if busy {
        return div().flex_none().child(ui::spinner(theme)).into_any_element();
    }
    ui::status_dot("status", dot.into(), theme).into_any_element()
}

fn button(model: &Arc<Plugins>, id: &str, host: Option<&String>, shown: &PluginButton, size: ui::ControlSize) -> ui::Button {
    let (model, id, host, command) = (model.clone(), id.to_owned(), host.cloned(), shown.command);
    let button = ui::button(shown.title.clone(), ui::ButtonKind::Secondary, size).on_click(move |_, _, _| {
        model.select(Some(id.clone()));
        model.run(id.clone(), command, host.clone())
    });
    match &shown.blocked {
        Some(reason) => button.blocked(reason.clone().into()),
        None => button,
    }
}

pub fn panel(id: &'static str, store: Entity<Store>, cx: &mut App) -> PanelDef {
    match id {
        "plugins-filter" => PanelDef {
            own_header: true,
            rail: Some(sidebar::view(store.clone(), true, cx)),
            ..PanelDef::new(id, Dock::Leading, "ui-panel-filter", sidebar::view(store, false, cx))
        },
        "plugins-detail" => PanelDef {
            own_header: true,
            shown: |s, cx| s.features.plugins.read(cx).view.detail.is_some(),
            ..PanelDef::new(id, Dock::Trailing, "ui-forwards-detail", detail::view(store, cx))
        },
        _ => unreachable!(),
    }
}

pub fn page(store: Entity<Store>, cx: &mut App) -> AnyView {
    page::view(store, cx)
}
