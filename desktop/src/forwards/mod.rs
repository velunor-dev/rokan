//! Mirrors RokanViews/Forwards. The page and panel share actions and folds, but not selection.
mod actions;
mod cells;
mod detail;
mod page;
mod panel;
pub(crate) mod probe;
pub(crate) mod sheet;
pub mod shot;
mod sidebar;
pub mod store;
mod table;
mod toolbar;

use crate::{
    bridge::Store,
    dock::PanelDef,
    icons::icon,
    theme::{Theme, ThemeColorName::*},
    ui,
};
use ForwardAction as Action;
use ForwardKindView as Kind;
use ForwardListing as Listing;
use ForwardState as State;
use gpui_kit::{AnyElement, AnyView, App, Context, Div, Entity, Window, base, div, prelude::*, px};
use rokan_app::{app::AppPage, forwards::*, i18n::t, icons::Icon as Glyph, layout::Dock};
use std::sync::Arc;
use store::ForwardsStore;

const KINDS: [Kind; 3] = [Kind::Local, Kind::Remote, Kind::Dynamic];
fn kind_info(kind: Kind) -> (&'static str, &'static str, &'static str) {
    match kind {
        Kind::Local => ("-L", "ui-forward-kind-local", "ui-forward-about-local"),
        Kind::Remote => ("-R", "ui-forward-kind-remote", "ui-forward-about-remote"),
        Kind::Dynamic => ("-D", "ui-forward-kind-dynamic", "ui-forward-about-dynamic"),
    }
}

pub fn panel(id: &'static str, store: Entity<Store>, cx: &mut App) -> PanelDef {
    match id {
        "forwards" => panel::terminal(store, cx),
        "forwards-filter" => PanelDef {
            own_header: true,
            ..PanelDef::new(id, Dock::Leading, "ui-panel-filter", cx.new(|_| sidebar::Filter { store, input: None }).into())
        },
        "forward-detail" => PanelDef {
            own_header: true,
            shown: |s, cx| s.features.forwards.read(cx).snapshot.selection.is_some(),
            ..PanelDef::new(id, Dock::Trailing, "ui-forwards-detail", detail::view(store, cx))
        },
        _ => unreachable!(),
    }
}
pub fn page(store: Entity<Store>, cx: &mut App) -> AnyView {
    page::view(store, Listing::Page, cx)
}

pub fn new(action: &crate::shortcuts::NewForward, w: &mut Window, cx: &mut App) {
    open_sheet(w, cx, |model| model.begin_new(ForwardOrigin::Page, action.connection.clone()))
}
pub(crate) fn open_sheet(w: &mut Window, cx: &mut App, begin: impl FnOnce(&Forwards)) {
    let Some(root) = crate::sheet::root(w, cx) else { return };
    root.update(cx, |s, cx| s.show(Some(AppPage::Forwards), w, cx));
    let store = root.read(cx).store.clone();
    begin(&store.read(cx).core().forwards());
    sheet::present(store, w, cx);
}
pub fn show(action: &crate::shortcuts::ShowForward, w: &mut Window, cx: &mut App) {
    let Some(root) = crate::sheet::root(w, cx) else { return };
    let model = root.read(cx).store.read(cx).core().forwards();
    model.reveal(action.id.clone());
    model.select(Listing::Page, Some(action.id.clone()));
    root.update(cx, |s, cx| s.show(Some(AppPage::Forwards), w, cx));
}
pub(crate) fn sidebar_row(store: &Entity<Store>, index: usize, cx: &App) -> AnyElement {
    let s = store.read(cx);
    let f = s.features.forwards.read(cx);
    let row = &f.snapshot.running_rows[index];
    let theme = s.theme();
    let id = row.id.clone();
    let button = ui::sidebar_row(("sidebar-forward", index), row.link.clone(), cells::dot(row.state, theme), None, false, theme)
        .px(px(theme.metrics.spacing[1]))
        .text_size(px(theme.metrics.caption))
        .font_family(theme.terminal_family.clone())
        .on_click(move |_, w, cx| w.dispatch_action(Box::new(crate::shortcuts::ShowForward { id: id.clone() }), cx));
    let menu = actions::menu(store, Listing::All, &row.id, &f.model.menu(row.id.clone()));
    ui::tooltip(
        ("sidebar-forward-tip", index),
        row.tip.clone(),
        menu.context(gpui_kit::SharedString::from(format!("sidebar-forward-menu-{}", row.id)), button, theme),
        theme,
    )
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        bridge::{draw, poll_until, wait_until},
        shell::tests::{click, live, open, shutdown},
        shortcuts::NewForward,
    };
    use futures::executor::block_on;
    use gpui_kit::{Modifiers, TestAppContext, VisualTestContext, test::TestWindowExt as _};
    use rokan_app::backend::mock::{MockForwardStep, MockScenario};

    #[gpui_kit::test]
    fn forwards_page_sections_sort_filter(cx: &mut TestAppContext) {
        let (store, shell, cx) = live(cx);
        shell.update_in(cx, |s, w, cx| s.show(Some(AppPage::Forwards), w, cx));
        let model = store.read_with(cx, |s, _| s.core().forwards());
        click(cx, "forward-sort-name");
        wait_until(cx, |_| model.state().sort.column == "name");
        click(cx, ("forward-scope", 1usize));
        assert_eq!(model.state().filter.scope, ForwardScope::Running);
        poll_until(|| {
            draw(cx);
            cx.debug_bounds("forward-row-0").is_some()
        });
        click(cx, "forward-group-0");
        assert!(!model.state().collapsed.is_empty());
        click(cx, "forward-group-0");
        let point = cx.debug_bounds("forward-row-0").unwrap().center();
        cx.simulate_click(point, Modifiers::none());
        draw(cx);
        assert_eq!(model.state().selection.as_ref(), Some(&model.state().rows[0].id));
        cx.update(|w, cx| w.press("enter", cx));
        draw(cx);
        assert_eq!(model.presentation().editing.unwrap().id, model.state().selection);
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn row_cells_keep_their_measurements(cx: &mut TestAppContext) {
        let (store, shell, cx) = live(cx);
        shell.update_in(cx, |s, w, cx| s.show(Some(AppPage::Forwards), w, cx));
        poll_until(|| {
            draw(cx);
            cx.debug_bounds("forward-row-0").is_some()
        });
        crate::ui::remeasures(cx);
        assert_eq!(crate::ui::remeasures(cx), 0);
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn arrows_carry_focus_so_the_menu_key_opens_the_selected_row(cx: &mut TestAppContext) {
        let (store, shell, cx) = live(cx);
        shell.update_in(cx, |s, w, cx| s.show(Some(AppPage::Forwards), w, cx));
        let model = store.read_with(cx, |s, _| s.core().forwards());
        poll_until(|| {
            draw(cx);
            cx.debug_bounds("forward-row-1").is_some()
        });
        let open = |cx: &mut gpui_kit::VisualTestContext| {
            cx.simulate_keystrokes("shift-f10");
            cx.executor().advance_clock(std::time::Duration::from_secs(1));
            draw(cx);
            let state = model.state();
            let k = state.rows.iter().position(|r| Some(&r.id) == state.selection.as_ref()).unwrap();
            let row = cx
                .debug_bounds(["forward-row-0", "forward-row-1", "forward-row-2", "forward-row-3"][k])
                .unwrap();
            let item = cx.update(|w, _| w.try_find("forward-action-stop").unwrap_or_else(|| w.find("forward-action-start")).bounds());
            cx.simulate_keystrokes("escape");
            cx.executor().advance_clock(std::time::Duration::from_secs(1));
            draw(cx);
            (k, item.top() - row.bottom())
        };
        let point = cx.debug_bounds("forward-row-0").unwrap().center();
        cx.simulate_click(point, Modifiers::none());
        draw(cx);
        let (first, below) = open(cx);
        cx.simulate_keystrokes("down");
        draw(cx);
        let (next, offset) = open(cx);
        assert_ne!(first, next);
        assert_eq!(offset, below, "the menu opens under the row the arrow selected");
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn switch_shows_requested_state(cx: &mut TestAppContext) {
        let (store, _, cx) = live(cx);
        let model = store.read_with(cx, |s, _| s.core().forwards());
        let row = model.state().running_rows.remove(0);
        let token = model.begin_switch(row.id.clone(), false);
        assert!(!cells::is_on(&model.state(), &row));
        model.finish_switch(row.id.clone(), token);
        assert!(cells::is_on(&model.state(), &row));
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn forward_sheet_kind_bind_rules(cx: &mut TestAppContext) {
        let (store, _, cx) = open(cx, MockScenario::Showcase);
        cx.dispatch_action(NewForward { connection: None });
        let model = store.read_with(cx, |s, _| s.core().forwards());
        for (button, bind) in [(1usize, "localhost"), (2, "127.0.0.1")] {
            click(cx, ("forward-kind", button));
            assert_eq!(model.presentation().editing.unwrap().input.bind, bind);
        }
        click(cx, "forward-save");
        poll_until(|| {
            draw(cx);
            cx.debug_bounds("forward-host-error").is_some()
        });
        assert!(model.presentation().editing.is_some());
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn occupied_forward_blocks_save_until_the_endpoint_changes_or_it_stops(cx: &mut TestAppContext) {
        let (store, _, cx) = live(cx);
        let model = store.read_with(cx, |s, _| s.core().forwards());
        let row = model.state().running_rows.into_iter().find(|r| r.bind == "127.0.0.1").unwrap();
        cx.dispatch_action(NewForward {
            connection: Some(row.connection.clone()),
        });
        click(cx, ("forward-kind", 2usize));
        let bounds = cx.debug_bounds("forward-port").unwrap();
        let height = store.read_with(cx, |s, _| s.theme().metrics.h32);
        cx.simulate_click(gpui_kit::point(bounds.center().x, bounds.bottom() - px(height / 2.)), Modifiers::none());
        cx.update(|w, cx| w.input(&row.port.to_string(), cx));
        draw(cx);
        assert_eq!(model.presentation().editing.unwrap().input.port, row.port.to_string());
        cx.update(|w, _| assert_eq!(w.find("forward-save").disabled(), Some(true)));
        click(cx, ("forward-kind", 1usize));
        cx.update(|w, _| assert_ne!(w.find("forward-save").disabled(), Some(true)));
        click(cx, ("forward-kind", 2usize));
        cx.update(|w, _| assert_eq!(w.find("forward-save").disabled(), Some(true)));
        block_on(model.stop(row.id));
        poll_until(|| {
            draw(cx);
            cx.update(|w, _| w.find("forward-save").disabled() != Some(true))
        });
        shutdown(&store, cx);
    }

    #[test]
    fn port_in_use_detected() {
        let socket = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = socket.local_addr().unwrap().port();
        assert!(probe::in_use("127.0.0.1", port));
        drop(socket);
        assert!(!probe::in_use("127.0.0.1", port));
    }

    #[gpui_kit::test]
    fn detail_activity_and_actions(cx: &mut TestAppContext) {
        let (store, _, cx) = live(cx);
        let model = store.read_with(cx, |s, _| s.core().forwards());
        let id = model.state().running_rows.remove(0).id;
        cx.dispatch_action(crate::shortcuts::ShowForward { id: id.clone() });
        draw(cx);
        assert_eq!(model.state().selection, Some(id.clone()));
        assert!(store.read_with(cx, |s, _| s.core().mock_forward_step(
            id,
            MockForwardStep::Traffic {
                open: 3,
                total: 5,
                sent: 4000,
                received: 60000
            }
        )));
        poll_until(|| {
            draw(cx);
            cx.debug_bounds("forward-connections").is_some() && model.state().running_rows.iter().any(|r| r.open == 3)
        });
        poll_until(|| {
            draw(cx);
            cx.debug_bounds("forward-events").is_some()
        });
        click(cx, "detail-more");
        click(cx, "forward-action-delete");
        click(cx, "dialog-cancel");
        assert_eq!(model.state().running, 2);
        click(cx, "detail-edit");
        assert!(model.presentation().editing.is_some());
        click(cx, "forward-save");
        wait_until(cx, |_| model.presentation().editing.is_none());
        assert!(model.state().selection.is_some());
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn the_uptime_of_an_idle_forward_keeps_counting(cx: &mut TestAppContext) {
        let (store, shell, cx) = live(cx);
        let model = store.read_with(cx, |s, _| s.core().forwards());
        let id = model.state().running_rows.remove(0).id;
        cx.dispatch_action(crate::shortcuts::ShowForward { id: id.clone() });
        draw(cx);
        let panel = shell.read_with(cx, |s, cx| s.dock().unwrap().read(cx).panel_view("forward-detail"));
        let detail = panel.downcast::<detail::Detail>().unwrap();
        let drawn = |cx: &mut VisualTestContext| {
            draw(cx);
            let before = detail.read_with(cx, |d, _| d.draws);
            cx.executor().advance_clock(std::time::Duration::from_secs(1));
            draw(cx);
            detail.read_with(cx, |d, _| d.draws) - before
        };
        assert_eq!([drawn(cx), drawn(cx)], [1, 1]);
        block_on(model.stop(id.clone()));
        assert_eq!(drawn(cx), 0);
        let shown = |cx: &mut VisualTestContext| detail.read_with(cx, |d, _| d.last.clone().unwrap().1);
        let before = shown(cx);
        block_on(model.delete(id)).unwrap();
        draw(cx);
        assert_eq!(shown(cx).address, before.address, "the panel slides out with what it showed");
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn stop_all_confirms(cx: &mut TestAppContext) {
        let (store, shell, cx) = live(cx);
        shell.update_in(cx, |s, w, cx| s.show(Some(AppPage::Forwards), w, cx));
        let model = store.read_with(cx, |s, _| s.core().forwards());
        click(cx, "forwards-more");
        click(cx, "forwards-stop-all");
        click(cx, "dialog-cancel");
        assert!(model.state().active > 0);
        click(cx, "forwards-more");
        click(cx, "forwards-stop-all");
        click(cx, "dialog-confirm");
        wait_until(cx, |_| model.state().active == 0);
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn a_confirmed_deletion_holds_when_the_forward_left_the_list(cx: &mut TestAppContext) {
        let (store, shell, cx) = live(cx);
        shell.update_in(cx, |s, w, cx| s.show(Some(AppPage::Forwards), w, cx));
        let model = store.read_with(cx, |s, _| s.core().forwards());
        click(cx, ("forward-scope", 1usize));
        let id = model.state().rows[0].id.clone();
        cx.update(|w, cx| actions::perform(&store, Listing::Page, &id, Action::Delete, w, cx));
        block_on(model.stop(id.clone()));
        wait_until(cx, |_| model.state().rows.iter().all(|r| r.id != id));
        click(cx, "dialog-confirm");
        wait_until(cx, |_| model.state().all_rows.iter().all(|r| r.id != id));
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn changes_keep_a_newer_failure(cx: &mut TestAppContext) {
        let (store, _, cx) = open(cx, MockScenario::Showcase);
        let page = store.read_with(cx, |s, _| s.features.forwards.clone());
        crate::lock::failure::tests::keeps_a_newer_failure(&page, |p| &p.error, |work, cx| ForwardsStore::run(&page, cx, work), cx);
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn forwards_close_on_lock(cx: &mut TestAppContext) {
        let (store, _, cx) = open(cx, MockScenario::Showcase);
        let core = store.read_with(cx, |s, _| s.core().clone());
        block_on(core.set_password(None, "temporary-password".into())).unwrap();
        cx.dispatch_action(NewForward { connection: None });
        draw(cx);
        assert!(core.forwards().presentation().editing.is_some());
        block_on(core.lock());
        wait_until(cx, |_| core.forwards().presentation().editing.is_none());
        shutdown(&store, cx);
    }
    #[gpui_kit::test]
    fn sidebar_forwards_section_and_keys(cx: &mut TestAppContext) {
        let (store, _, cx) = live(cx);
        cx.update(|w, cx| {
            let theme = store.read(cx).theme();
            let row = w.find(("sidebar-forward", 0usize)).bounds().scale(w.scale_factor());
            let dot = w
                .painted_scene()
                .quads
                .iter()
                .find(|q| row.contains(&q.bounds.center()) && q.background.as_solid() == Some(theme.color(StatusOk)))
                .unwrap();
            assert_eq!(dot.bounds.size.width, px(theme.metrics.spacing[2]).scale(w.scale_factor()));
            assert_eq!(dot.bounds.center().y, row.center().y);
        });
        for _ in 0..100 {
            if cx.update(|w, _| w.find(("sidebar-forward", 0usize)).focused() == Some(true)) {
                break;
            }
            cx.update(|w, cx| w.focus_next(cx));
            draw(cx);
        }
        cx.update(|w, _| assert_eq!(w.find(("sidebar-forward", 0usize)).focused(), Some(true)));
        cx.update(|w, cx| w.press("enter", cx));
        draw(cx);
        poll_until(|| {
            draw(cx);
            cx.debug_bounds("forward-events").is_some()
        });
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn terminal_panel_lists_all(cx: &mut TestAppContext) {
        let (store, shell, cx) = live(cx);
        let model = store.read_with(cx, |s, _| s.core().forwards());
        model.set_filter(ForwardFilter {
            query: "missing-rule".into(),
            ..Default::default()
        });
        shell.update_in(cx, |s, w, cx| {
            s.show(Some(AppPage::Terminal), w, cx);
            s.dock().unwrap().update(cx, |d, cx| d.activate("forwards", cx));
        });
        draw(cx);
        assert!(model.state().rows.is_empty());
        assert!(cx.debug_bounds("forward-row-0").is_some());

        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn lock_page_counts_forwards(cx: &mut TestAppContext) {
        let (store, _, cx) = live(cx);
        let core = store.read_with(cx, |s, _| s.core().clone());
        let id = core.forwards().state().running_rows.remove(0).id;
        block_on(core.set_password(None, "temporary-password".into())).unwrap();
        core.forwards().set_filter(rokan_app::forwards::ForwardFilter {
            query: "no such forward".into(),
            ..Default::default()
        });
        assert!(core.mock_forward_step(id, MockForwardStep::Lost));
        block_on(core.lock());
        wait_until(cx, |cx| {
            store.read_with(cx, |s, cx| {
                s.boot().lock.locked && rokan_app::app::waiting_forwards(&s.features.forwards.read(cx).snapshot.all_rows) == 1
            })
        });
        draw(cx);
        assert!(cx.debug_bounds("lock-waiting").is_some());
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn the_header_opens_the_columns(cx: &mut TestAppContext) {
        use gpui_kit::test::TestWindowExt as _;
        let (store, shell, cx) = live(cx);
        shell.update_in(cx, |s, w, cx| s.show(Some(AppPage::Forwards), w, cx));
        crate::shot::finish_frames(cx);
        let sort = |cx: &mut gpui_kit::VisualTestContext| {
            store.read_with(cx, |s, cx| {
                let sort = &s.features.forwards.read(cx).snapshot.sort;
                (sort.column.clone(), sort.ascending)
            })
        };
        let before = sort(cx);
        assert!(cx.update(|w, _| w.try_find("forwards-columns").is_none()));
        let at = cx.update(|w, _| w.find("forward-sort-listen").bounds().center());
        crate::ui::assert_column_menu(at, cx);
        assert_eq!(sort(cx), before);
        shutdown(&store, cx)
    }
}
