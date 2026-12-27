//! Mirrors RokanViews/Containers/ContainersPage.swift and ContainerPresentation.
mod console;
pub(crate) mod display;
mod inspector;
mod page;
mod sheets;
pub mod shot;
mod sidebar;
pub mod store;
mod table;
#[cfg(test)]
mod tests;
use crate::{
    bridge::Store,
    dock::PanelDef,
    icons::icon,
    sheet,
    theme::{Theme, ThemeColorName::*},
    ui,
};
use base::input::{InputEvent, InputState};
use gpui_kit::{AnyElement, AnyView, App, Context, Div, Entity, Window, base, div, prelude::*, px};
use rokan_app::{
    app::{AppPage, BootScreen},
    containers::*,
    i18n::{Arg, t, tf},
    icons::Icon as Glyph,
    layout::Dock,
};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};
use store::ContainersStore;
use ui::{ButtonKind::Secondary, ControlSize::Compact};

pub fn panel(id: &'static str, root: Entity<Store>, cx: &mut App) -> PanelDef {
    let (dock, title, view): (Dock, _, AnyView) = match id {
        "container-hosts" => (Dock::Leading, "ui-panel-hosts", cx.new(|_| sidebar::Sidebar::new(root)).into()),
        "container-detail" => (Dock::Trailing, "ui-container-details", cx.new(|_| inspector::Inspector::new(root)).into()),
        "container-console" => (Dock::Bottom, "ui-container-logs", cx.new(|_| console::Console(root)).into()),
        _ => unreachable!(),
    };
    let mut panel = PanelDef::new(id, dock, title, view);
    panel.own_header = true;
    if dock == Dock::Trailing {
        panel.shown = |s, cx| s.features.containers.read(cx).snapshot.row_selection.is_some()
    }
    if dock == Dock::Bottom {
        panel.summary = |s, cx| s.features.containers.read(cx).snapshot.selected_row.as_ref().map(|v| v.name.clone());
        panel.shown = |s, cx| s.features.containers.read(cx).snapshot.selected_row.is_some()
    }
    panel
}
pub fn page(root: Entity<Store>, w: &mut Window, cx: &mut App) -> AnyView {
    cx.new(|cx| page::Page::new(root, w, cx)).into()
}
pub fn show(action: &crate::shortcuts::ShowContainer, w: &mut Window, cx: &mut App) {
    let Some(shell) = sheet::root(w, cx) else { return };
    shell.update(cx, |s, cx| {
        let core = s.store.read(cx).core();
        if core.state().lock.locked {
            return;
        }
        core.containers().show(action.connection.clone(), action.id.clone());
        s.show(Some(AppPage::Containers), w, cx)
    })
}
fn enter(model: &Arc<Containers>, job: Result<Arc<ContainerJob>, ContainersError>, w: &mut Window, cx: &mut App) {
    let version = model.state().disclosure_version;
    let model = model.clone();
    w.spawn(cx, async move |cx| {
        let result = match job {
            Ok(job) => job.finish().await,
            Err(e) => Err(e),
        };
        match result {
            Ok(session) => {
                let _ = cx.update(|w, cx| {
                    if let Some(shell) = sheet::root(w, cx) {
                        shell.update(cx, |s, cx| {
                            if s.page() == AppPage::Containers && !s.store.read(cx).boot().lock.locked {
                                s.store.read(cx).core().sessions().focus(session);
                                s.show(Some(AppPage::Terminal), w, cx)
                            }
                        })
                    }
                });
            }
            Err(e) => model.set_error(Some(e.to_string()), version),
        }
    })
    .detach()
}
pub fn inspector_section(id: &str, s: &Store, _: &Window, cx: &App) -> Option<AnyElement> {
    let h = s.features.monitor.read(cx).host.as_ref().filter(|h| h.usage.connection == id)?;
    Some(crate::monitor::container_summary(h, true, s.theme()).into_any_element())
}
fn more(items: Vec<ui::MenuItem>, theme: &Theme) -> AnyElement {
    ui::menu(items)
        .build(
            "container-more",
            ui::icon_button(t("ui-more"), Glyph::DotsThree, ui::IconButtonSize::Inline)
                .id("more")
                .look(ui::IconLook::Bare)
                .boxed(false)
                .trigger(theme),
            theme,
        )
        .into_any_element()
}
fn label(key: &str, arg: &str, value: &str) -> String {
    tf(key, &[(arg, Arg::Str(value.into()))])
}

fn tabs(id: &'static str, choices: Vec<ui::Choice>, selected: usize, theme: &Theme, change: impl Fn(usize) + 'static) -> base::Tabs {
    let change = std::rc::Rc::new(change);
    let m = &theme.metrics;
    base::Tabs::new(id)
        .flex()
        .gap(px(m.spacing[3]))
        .children(choices.into_iter().enumerate().map(|(i, choice)| {
            let change = change.clone();
            ui::panel_tab((id, i), choice, i == selected, theme).on_click(move |_, _, _| change(i))
        }))
}
