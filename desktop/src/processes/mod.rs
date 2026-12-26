//! Mirrors RokanViews/Processes and the HostInspector summary.
//! In tests, let the mock collector open before GPUI mounts the first process watcher.
//! A first round without a lease waits for the next five-second sampling tick.
mod actions;
mod panel;
pub mod shot;
pub mod store;
mod table;
use crate::{bridge::Store, dock::PanelDef, monitor, sheet, theme::ThemeColorName::*, ui};
use gpui_kit::{App, Context, Entity, Window, base, div, prelude::*, px};
use rokan_app::{i18n::t, icons::Icon as Glyph, layout::Dock, processes::*};
pub fn panel(id: &'static str, root: Entity<Store>, cx: &mut App) -> PanelDef {
    PanelDef::new(id, Dock::Trailing, "ui-panel-processes", cx.new(|cx| panel::Panel::new(root, cx)).into())
}
pub fn inspector_section(id: &str, s: &Store, _: &Window, cx: &App) -> Option<gpui_kit::AnyElement> {
    let rows = s.features.processes.read(cx).summary(id);
    (!rows.is_empty()).then(|| monitor::process_summary(rows, s.theme()).into_any_element())
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        bridge::{draw, poll_until, wait_until},
        shell::{
            Shell,
            tests::{open, shutdown},
        },
    };
    use futures::executor::block_on;
    use gpui_kit::{TestAppContext, VisualTestContext};
    use rokan_app::{
        app::AppPage,
        backend::mock::{MockScenario, MockSignalAnswer},
    };
    fn listing(cx: &mut TestAppContext) -> (Entity<Store>, Entity<Shell>, &mut VisualTestContext) {
        let (root, shell, cx) = open(cx, MockScenario::Showcase);
        let core = root.read_with(cx, |s, _| s.core().clone());
        let id = core.hosts().rows(0, 1).rows.remove(0).id;
        core.sessions().connect(id.clone());
        poll_until(|| {
            let usage = core.monitor().usage_since(None).changed;
            usage.iter().any(|u| u.connection == id && u.status == rokan_app::monitor::MonitorStatus::Live)
        });
        wait_until(cx, |cx| root.read_with(cx, |s, _| s.boot().page == AppPage::Terminal));
        shell.update_in(cx, |s, _, cx| s.dock().unwrap().update(cx, |d, cx| d.activate("processes", cx)));
        wait_until(cx, |cx| {
            root.read_with(cx, |s, cx| {
                !s.features.processes.read(cx).summary(&id).is_empty() && s.features.monitor.read(cx).summary.dock.is_none()
            })
        });
        draw(cx);
        (root, shell, cx)
    }
    #[gpui_kit::test]
    fn processes_table_pages_sorts_filters(cx: &mut TestAppContext) {
        let (root, _, cx) = listing(cx);
        let (model, store) = root.read_with(cx, |s, _| (s.core().processes(), s.features.processes.clone()));
        block_on(model.set_sort("pid".into(), true)).unwrap();
        wait_until(cx, |cx| store.read_with(cx, |s, _| s.snapshot.sort.column == "pid"));
        let first = store.read_with(cx, |s, _| {
            let last = s.snapshot.shown - 1;
            assert!(s.with_row(0, |r| r.pid) <= s.with_row(last, |r| r.pid));
            s.with_row(0, Clone::clone).unwrap()
        });
        model.select(Some(first.id));
        wait_until(cx, |cx| store.read_with(cx, |s, _| s.snapshot.selected_index == Some(0)));
        model.set_filter("app-worker".into());
        wait_until(cx, |cx| {
            store.read_with(cx, |s, _| {
                s.snapshot.filter == "app-worker" && s.with_row(0, |r| r.name == "app-worker") == Some(true)
            })
        });
        shutdown(&root, cx)
    }
    #[gpui_kit::test]
    fn process_signal_confirms_and_reports(cx: &mut TestAppContext) {
        let (root, _, cx) = listing(cx);
        let core = root.read_with(cx, |s, _| s.core().clone());
        let model = core.processes();
        let conn = model.state().connection.unwrap();
        for (answer, reported) in [(MockSignalAnswer::Denied, true), (MockSignalAnswer::Gone, false)] {
            let row = model.rows(0, 200).rows.into_iter().find(|r| r.name == "app-worker").unwrap();
            assert!(core.mock_signal_answer(conn.clone(), answer));
            let request = actions::Request::new(&model, row.id, ProcessAction::End).unwrap();
            assert!(request.text.message.contains(&row.pid.to_string()));
            assert_eq!(block_on(request.send(&model)).is_some(), reported);
        }
        shutdown(&root, cx)
    }
    #[gpui_kit::test]
    fn processes_claim_only_while_shown(cx: &mut TestAppContext) {
        let (root, shell, cx) = listing(cx);
        let model = root.read_with(cx, |s, _| s.core().processes());
        assert!(model.state().connection.is_some());
        shell.update_in(cx, |s, w, cx| s.show(Some(AppPage::Settings), w, cx));
        draw(cx);
        assert!(model.state().connection.is_none());
        shutdown(&root, cx)
    }
    #[gpui_kit::test]
    fn inspector_processes_three_rows(cx: &mut TestAppContext) {
        let (root, shell, cx) = listing(cx);
        let core = root.read_with(cx, |s, _| s.core().clone());
        let id = core.processes().state().connection.unwrap();
        core.hosts().select_host(Some(id.clone()));
        shell.update_in(cx, |s, w, cx| s.show(Some(AppPage::Overview), w, cx));
        wait_until(cx, |cx| root.read_with(cx, |s, cx| s.features.processes.read(cx).summary(&id).len() == 3));
        draw(cx);
        assert_eq!(core.processes().state().connection.as_ref(), Some(&id));
        shutdown(&root, cx)
    }

    #[gpui_kit::test]
    fn processes_shot_layout(cx: &mut TestAppContext) {
        let page = crate::shot::ShotPage::ProcessBars;
        if crate::shot::check_output(&[page]) {
            return;
        }
        let (root, shell, cx) = open(cx, MockScenario::Overview);
        cx.update(|w, cx| crate::shot::prepare(page, shell.clone(), w, cx));
        wait_until(cx, |cx| {
            cx.executor().advance_clock(std::time::Duration::from_millis(10));
            root.read_with(cx, |s, cx| {
                let p = s.features.processes.read(cx);
                let Some(first) = p.rows.first() else { return false };
                if first.cpu_permille.is_none() {
                    assert_eq!(p.with_row(0, |r| r.pid), Some(1204));
                }
                first.cpu_permille.is_some() && first.memory_permille.is_some()
            })
        });
        crate::shot::finish_frames(cx);
        root.read_with(cx, |s, cx| {
            let p = s.features.processes.read(cx);
            assert_eq!((p.rows[0].pid, p.rows[0].cpu_permille), (1205, Some(318)));
            for (i, row) in p.rows.iter().take(6).enumerate() {
                assert!(row.cpu_permille.is_some() && row.memory_permille.is_some());
                assert_eq!(p.with_row(i as u32, Clone::clone).as_ref(), Some(row));
            }
            assert!(p.rows.windows(2).all(|r| r[0].cpu_permille >= r[1].cpu_permille));
        });
        let name = cx.debug_bounds("process-name-1205").unwrap();
        let (scale, height) = root.read_with(cx, |s, _| (s.theme().metrics.scale, s.theme().metrics.h32));
        assert_eq!(name.size.width, px(160. * scale));
        for (i, key) in [(1., "process-name-1204"), (5., "process-name-704"), (6., "process-name-1")] {
            let row = cx.debug_bounds(key).unwrap();
            assert_eq!(row.origin.y - name.origin.y, px(height * i));
        }
        assert!(cx.debug_bounds("processes-panel").is_some());
        assert!(cx.update(|w, cx| !shell.read(cx).dock().unwrap().read(cx).center_visible(w, cx)));
        shutdown(&root, cx)
    }

    #[gpui_kit::test]
    fn the_header_opens_the_columns(cx: &mut TestAppContext) {
        use gpui_kit::test::TestWindowExt as _;
        let (root, _, cx) = listing(cx);
        let store = root.read_with(cx, |s, _| s.features.processes.clone());
        let id = store.read_with(cx, |s, _| s.with_row(0, |r| r.id.clone()).unwrap());
        root.read_with(cx, |s, _| s.core().processes().select(Some(id.clone())));
        wait_until(cx, |cx| store.read_with(cx, |s, _| s.snapshot.selection.as_ref() == Some(&id)));
        draw(cx);
        let sort = store.read_with(cx, |s, _| (s.snapshot.sort.column.clone(), s.snapshot.sort.ascending));
        assert!(cx.update(|w, _| w.try_find("processes-columns").is_none()));
        let at = cx.update(|w, _| w.within("processes-table").find(("heading", 0usize)).bounds().center());
        crate::ui::assert_column_menu(at, cx);
        store.read_with(cx, |s, _| {
            assert_eq!((s.snapshot.sort.column.clone(), s.snapshot.sort.ascending), sort);
            assert_eq!(s.snapshot.selection.as_ref(), Some(&id));
        });
        shutdown(&root, cx)
    }
}
