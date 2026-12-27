//! Mirrors RokanViews/Transfers. Share the committed header across all three listings.
mod actions;
mod cells;
mod conflict;
mod detail;
mod page;
mod panel;
pub mod shot;
mod sidebar;
pub mod store;
mod table;
#[cfg(test)]
mod tests;
mod toolbar;
use crate::{
    bridge::Store,
    dock::PanelDef,
    icons::icon,
    overview::arg,
    theme::{Theme, ThemeColorName::*},
    ui,
};
pub use conflict::conflict;
use gpui_kit::{AnyElement, App, Context, Div, Entity, Window, base, div, prelude::*, px};
pub use page::page;
pub use panel::{overview_column, popover, sidebar_footer};
use rokan_app::{
    app::AppPage,
    format::rate,
    i18n::{label_count, t},
    icons::Icon,
    layout::Dock,
    monitor::MonitorLevel,
    transfers::*,
};
use store::TransfersStore;
struct Surface {
    store: Entity<Store>,
    id: &'static str,
    filter: Option<Entity<base::input::InputState>>,
    last: Option<(TransferRow, TransferHeader)>,
}
fn surface(id: &'static str, store: Entity<Store>, cx: &mut App) -> gpui_kit::AnyView {
    cx.new(|cx| {
        cx.observe(&store.read(cx).features.transfers.clone(), |_, _, cx| cx.notify()).detach();
        Surface {
            store,
            id,
            filter: None,
            last: None,
        }
    })
    .into()
}
pub fn panel(id: &'static str, store: Entity<Store>, cx: &mut App) -> PanelDef {
    let view = surface(id, store, cx);
    match id {
        "transfers" => PanelDef {
            count: |s, cx| s.features.transfers.read(cx).header.running,
            summary: |s, cx| Some(s.features.transfers.read(cx).header.summary.clone()).filter(|v| !v.is_empty()),
            ..PanelDef::new(id, Dock::Bottom, "ui-nav-transfers", view)
        },
        "transfers-filter" => PanelDef {
            own_header: true,
            ..PanelDef::new(id, Dock::Leading, "ui-panel-filter", view)
        },
        "transfer-detail" => PanelDef {
            own_header: true,
            shown: |s, cx| s.features.transfers.read(cx).header.selected.is_some(),
            ..PanelDef::new(id, Dock::Trailing, "ui-transfers-detail", view)
        },
        _ => unreachable!(),
    }
}
