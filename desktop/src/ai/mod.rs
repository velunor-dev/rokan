//! Mirrors RokanViews/Ai. All four surfaces observe the same model publication.
mod calls;
mod clients;
mod inspector;
mod keys;
mod page;
mod prompt;
mod secret_form;
mod secrets;
pub mod settings;
mod sheets;
pub mod shot;
mod sidebar;
pub mod store;
#[cfg(test)]
mod tests;

use crate::{
    bridge::Store,
    dock::PanelDef,
    icons::icon,
    overview::arg,
    theme::{Theme, ThemeColorName::*},
    ui,
};
use gpui_kit::{AnyView, App, Context, Div, Entity, Task, Window, base, div, prelude::*, px};
use jiff::Timestamp;
pub use prompt::approving;
use rokan_app::{ai::*, app::AppPage, format, i18n::t, icons::Icon as Glyph, layout::Dock};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};
use store::AiStore;
use ui::{
    ButtonKind::{Primary, Secondary},
    ButtonState::Normal,
    ControlSize::*,
    clipboard::copy,
};

fn detail(s: &Store, cx: &App) -> bool {
    let state = &s.features.ai.read(cx).state;
    match state.section {
        AiSection::Keys => state.selection.is_some(),
        AiSection::Secrets => state.secret_selection.is_some(),
        _ => false,
    }
}
pub fn panel(id: &'static str, store: Entity<Store>, cx: &mut App) -> PanelDef {
    let mut def = match id {
        "ai-sidebar" => PanelDef::new(id, Dock::Leading, "ui-nav-ai", sidebar::view(store, cx)),
        "ai-history" => PanelDef {
            shown: |s, cx| s.features.ai.read(cx).state.section == AiSection::Keys,
            ..PanelDef::new(id, Dock::Bottom, "ui-ai-calls", calls::view(store, true, cx))
        },
        "ai-detail" => PanelDef {
            shown: detail,
            ..PanelDef::new(id, Dock::Trailing, "ui-ai-details", inspector::view(store, cx))
        },
        _ => unreachable!(),
    };
    def.own_header = true;
    def
}
pub use page::page;
fn observe<T: 'static>(store: &Entity<Store>, cx: &mut Context<T>) {
    cx.observe(&store.read(cx).features.ai.clone(), |_, _, cx| cx.notify()).detach();
    cx.subscribe(store, |_, _, _: &crate::bridge::SettingsChanged, cx| cx.notify()).detach();
}
fn header(title: impl IntoElement, theme: &Theme) -> Div {
    let m = &theme.metrics;
    line(theme)
        .h(px(m.h44))
        .border_b(px(m.separator))
        .border_color(theme.color(Hairline))
        .child(div().text_size(px(m.title)).font_weight(ui::SEMIBOLD).child(title))
}
fn line(theme: &Theme) -> Div {
    let m = &theme.metrics;
    div().flex_none().flex().items_center().gap(px(m.spacing[2])).px(px(m.spacing[2])).h(px(m.h32))
}
fn column(theme: &Theme) -> Div {
    div()
        .size_full()
        .flex()
        .flex_col()
        .overflow_hidden()
        .text_size(px(theme.metrics.body))
        .text_color(theme.color(Text))
}
fn cell(text: String) -> Div {
    div().flex_1().min_w_0().truncate().child(text)
}
fn now() -> i64 {
    Timestamp::now().as_second()
}
fn date(ts: i64) -> String {
    format::display_date(ts, format::DateStyle::Calendar, Some(now()))
}
fn time(ts: i64, seconds: bool) -> String {
    rokan_app::format::day_time(ts, seconds, Some(now()))
}
fn button(id: &'static str, key: &str) -> ui::Button {
    ui::button(t(key), Secondary, Regular).id(id)
}
fn run(request: Option<Arc<AiRequest>>, cx: &mut App) {
    if let Some(request) = request {
        cx.spawn(async move |_| {
            let _ = request.wait().await;
        })
        .detach()
    }
}
