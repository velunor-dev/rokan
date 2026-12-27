//! The costs of hosts and domains: the page with its filter and details, and what the overview shows of a host. The core
//! gives every text, number, colour step and order; nothing here reckons with dates or amounts.
//! The dialogs belong to the window (see sheet.rs), as the page and the overview both open them.
mod actions;
mod cells;
mod detail;
mod host;
mod page;
mod settings;
mod sheet;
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
    theme::{Theme, ThemeColorName, ThemeColorName::*},
    ui,
};
use gpui_kit::{AnyElement, AnyView, App, Context, Div, Entity, SharedString, Window, base, div, prelude::*, px};
pub(crate) use host::host;
use rokan_app::{app::ModelId, costs::*, i18n::t, icons::Icon as Glyph, layout::Dock, monitor::MonitorLevel, settings::ColumnsEdit};
pub use settings::SECTION;
use std::{rc::Rc, sync::Arc};
use store::CostsStore;

pub(crate) fn tone(tone: CostTone) -> ThemeColorName {
    let level = match tone {
        CostTone::Muted => return TextTertiary,
        CostTone::Plain => MonitorLevel::Normal,
        CostTone::Warning => MonitorLevel::High,
        CostTone::Alert => MonitorLevel::Alert,
    };
    crate::monitor::level_ink(level, false)
}

fn kind_icon(kind: CostKind) -> Glyph {
    match kind {
        CostKind::Host => Glyph::HardDrives,
        CostKind::Domain => Glyph::Globe,
    }
}

fn fact(id: String, fact: &CostFact, theme: &Theme) -> AnyElement {
    match &fact.tail {
        Some(tail) => ui::key_value_tail(id, &fact.title, &fact.value, &tail.text, tone(tail.tone), theme),
        None => ui::key_value_line_with_truncation(id, &fact.title, &fact.value, false, ui::Truncation::Tail, theme).text_color(theme.color(tone(fact.tone))),
    }
    .into_any_element()
}

pub fn panel(id: &'static str, store: Entity<Store>, cx: &mut App) -> PanelDef {
    match id {
        "costs-filter" => PanelDef {
            own_header: true,
            ..PanelDef::new(id, Dock::Leading, "ui-panel-filter", cx.new(|_| sidebar::Filter { store, input: None }).into())
        },
        "cost-detail" => PanelDef {
            own_header: true,
            shown: |s, cx| s.features.costs.read(cx).snapshot.detail.is_some(),
            ..PanelDef::new(id, Dock::Trailing, "ui-forwards-detail", detail::view(store, cx))
        },
        _ => unreachable!(),
    }
}

pub fn page(store: Entity<Store>, cx: &mut App) -> AnyView {
    page::view(store, cx)
}
