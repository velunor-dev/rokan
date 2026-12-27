//! Mirrors RokanViews/Files/FilesPanel.swift.
mod actions;
mod cells;
mod forms;
mod model;
mod name_bar;
pub mod shot;
pub mod store;
pub(crate) mod table;
#[cfg(test)]
mod tests;
mod toolbar;
use crate::{
    bridge::Store,
    dock::PanelDef,
    icons::icon,
    theme::{Theme, ThemeColorName::*},
    ui,
};
pub use actions::{reveal, show};
use gpui_kit::{
    AnyElement, App, Context, Div, Entity, Focusable as _, Window, base,
    base::input::{InputEvent, InputState},
    div,
    prelude::*,
    px,
};
use rokan_app::{
    app::{App as Core, AppError, AppPage},
    files::*,
    i18n::t,
    icons::Icon,
    layout::Dock,
    settings::FileOpener,
};
use rokan_core::ssh::shown_path;
use std::sync::Arc;
use store::FilesStore;
pub(crate) use toolbar::focus_path;

struct Panel(Entity<Store>);
pub fn panel(id: &'static str, store: Entity<Store>, cx: &mut App) -> PanelDef {
    let files = store.read(cx).features.files.clone();
    files.update(cx, |f, cx| {
        f.epoch = store.read(cx).lock_epoch;
        cx.observe(&store, |f, s, cx| f.sync(&s, cx)).detach();
    });
    let view = cx.new(|cx| {
        cx.observe(&files, |_, _, cx| cx.notify()).detach();
        Panel(store)
    });
    PanelDef {
        summary: |s, cx| {
            let snap = &s.features.files.read(cx).browser.snapshot;
            Some(toolbar::shown(snap, &snap.path))
        },
        ..PanelDef::new(id, Dock::Bottom, "ui-panel-files", view.into())
    }
}
impl Render for Panel {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let files = self.0.read(cx).features.files.clone();
        let f = files.read(cx);
        if f.filter.is_none() && file_filter_shown(f.filtering, f.browser.snapshot.filter.clone()) {
            toolbar::edit(&files, true, false, w, cx);
        }
        if files.read(cx).needs_open() {
            let f = files.clone();
            w.on_next_frame(move |_, cx| f.update(cx, |s, cx| s.open(cx)));
        }
        let popup = table::menu(&self.0, w, cx);
        let s = self.0.read(cx);
        let f = files.read(cx);
        let theme = s.theme();
        let m = &theme.metrics;
        let snap = &f.browser.snapshot;
        let mut body = div()
            .size_full()
            .flex()
            .flex_col()
            .text_size(px(m.body))
            .text_color(theme.color(Text))
            .child(self.toolbar(cx));
        if let Some(error) = f.error.text() {
            body = body.child(ui::error_text("files-error", error.clone(), theme))
        }
        if let Some(input) = &f.filter {
            body = body.child(ui::text_input(input, theme).build())
        }
        if let Some(name) = &f.naming {
            body = body.child(name_bar::bar(name, &files, theme));
            if let Some(error) = &name.error {
                body = body.child(ui::error_text("files-name-error", error.clone(), theme))
            }
        }
        let note = match snap.status {
            _ if f.browser.session.is_none() => Some(t("ui-files-no-session")),
            FilesStatus::None | FilesStatus::Loading => {
                body = body.child(ui::spinner(theme));
                None
            }
            FilesStatus::Failed => {
                let owner = files.clone();
                body = body.child(
                    ui::button(t("ui-retry"), ui::ButtonKind::Secondary, ui::ControlSize::Compact)
                        .on_click(move |_, _, cx| owner.update(cx, |s, cx| s.navigate(model::Nav::Refresh, cx)))
                        .build(theme),
                );
                snap.error.clone()
            }
            FilesStatus::Offline => Some(t("ui-files-offline")),
            FilesStatus::Ready => None,
        };
        if let Some(note) = note {
            body = body.child(div().p(px(m.spacing[2])).text_color(theme.color(TextSecondary)).child(note))
        }
        if snap.status == FilesStatus::Ready || (snap.status == FilesStatus::Offline && !snap.path.is_empty()) {
            body = body.child(table::list(self.0.clone(), files.clone(), w, cx));
        }
        body.children(popup).when(snap.actionable, |body| {
            body.on_drop::<gpui_kit::ExternalPaths>(move |paths, _, cx| actions::drop_paths(&files, paths, None, cx))
        })
    }
}
