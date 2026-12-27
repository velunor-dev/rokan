use super::*;
use crate::{
    bridge::{draw, wait_until},
    shell::tests::{live, shutdown},
};
use gpui_kit::{TestAppContext, VisualTestContext};
use rokan_app::app::AppPage;
fn fixture(cx: &mut TestAppContext) -> (Entity<Store>, &mut VisualTestContext) {
    let (store, shell, cx) = live(cx);
    shell.update_in(cx, |s, w, cx| s.show(Some(AppPage::Transfers), w, cx));
    draw(cx);
    (store, cx)
}
#[gpui_kit::test]
fn transfers_page_groups_and_collapse(cx: &mut TestAppContext) {
    let (store, cx) = fixture(cx);
    let top = cx.debug_bounds("dock-Leading").unwrap().top();
    cx.update(|w, cx| {
        let m = &store.read(cx).theme().metrics;
        let pause = w.find(gpui_kit::SharedString::from(t("ui-transfers-pause-all"))).bounds();
        assert_eq!(pause.size.height, px(m.h32));
        let first = w.find(("tr-scope", 0usize)).bounds();
        assert_eq!(first.top() - top, px(m.spacing[1] + m.h32 + m.spacing[3] + m.h28));
        let last = w.find(("tr-scope", 5usize)).bounds();
        let next = w.find("ui-transfers-download").bounds();
        assert_eq!(next.top() - last.bottom(), px(m.h28 + m.spacing[3]));
    });
    let model = store.read_with(cx, |s, _| s.core().transfers());
    for (i, direction) in [TransferDirection::Download, TransferDirection::Upload].into_iter().enumerate() {
        store.read_with(cx, |s, cx| {
            s.features
                .transfers
                .read(cx)
                .row(Some(TransferList::Page), i as u32, |r| {
                    assert_eq!(r.direction, direction);
                    assert_eq!(cells::directory(r, true), "/home/mock/");
                    let mut mixed = r.clone();
                    let local = if direction == TransferDirection::Download {
                        &mut mixed.to
                    } else {
                        &mut mixed.from
                    };
                    *local = "C:/Users/mock/Overview\\".into();
                    assert_eq!(cells::directory(&mixed, false), "C:\\Users\\mock\\Overview\\");
                })
                .unwrap()
        });
    }
    let group = store.read_with(cx, |s, cx| s.features.transfers.read(cx).header.page.sections[0].group);
    model.toggle(group);
    wait_until(cx, |cx| {
        store.read_with(cx, |s, cx| s.features.transfers.read(cx).header.collapsed.contains(&group))
    });
    draw(cx);
    assert!(cx.debug_bounds("transfer-group").is_some());
    shutdown(&store, cx)
}

use gpui_kit::test::{TestQueryExt, TestWindowExt};
use rokan_app::backend::mock::{MockEntry, MockTransferStep};
fn selected(cx: &mut TestAppContext) -> (Entity<Store>, Entity<TransfersStore>, TransferRow, &mut VisualTestContext) {
    let (store, cx) = fixture(cx);
    let owner = store.read_with(cx, |s, _| s.features.transfers.clone());
    let row = owner.read_with(cx, |s, _| {
        let r = s.header.first_running.clone().unwrap();
        s.model.select(Some(r.id.clone()));
        r
    });
    wait_until(cx, |cx| owner.read_with(cx, |s, _| s.header.selected.as_ref() == Some(&row.id)));
    draw(cx);
    (store, owner, row, cx)
}
#[gpui_kit::test]
fn transfers_actions_and_keys(cx: &mut TestAppContext) {
    let (store, owner, row, cx) = selected(cx);
    let menu = actions::menu(&owner, &row);
    assert_eq!(
        menu.iter().map(|m| m.label.as_ref()).collect::<Vec<&str>>(),
        row.actions.iter().map(|a| t(actions::label(*a).0)).collect::<Vec<_>>()
    );
    assert_eq!(row.primary, Some(TransferAction::Pause));
    cx.update(|w, cx| owner.read(cx).focus[TransferList::Page as usize].row().clone().focus(w, cx));
    cx.simulate_keystrokes("enter");
    wait_until(cx, |cx| {
        owner.read_with(cx, |s, _| s.model.row(row.id.clone()).unwrap().state == TransferState::Paused)
    });
    cx.simulate_keystrokes("delete");
    wait_until(cx, |cx| owner.read_with(cx, |s, _| s.model.row(row.id.clone()).is_none()));
    shutdown(&store, cx)
}
#[gpui_kit::test]
fn a_clicked_row_takes_the_list_keys_and_the_menu_key(cx: &mut TestAppContext) {
    let (store, owner, row, cx) = selected(cx);
    let bounds = cx.update(|w, _| w.find(gpui_kit::SharedString::from(row.id.clone())).bounds());
    cx.simulate_click(gpui_kit::point(bounds.left() + px(40.), bounds.center().y), gpui_kit::Modifiers::none());
    draw(cx);
    cx.simulate_keystrokes("enter");
    wait_until(cx, |cx| {
        owner.read_with(cx, |s, _| s.model.row(row.id.clone()).unwrap().state == TransferState::Paused)
    });
    draw(cx);
    cx.simulate_keystrokes("shift-f10");
    cx.executor().advance_clock(std::time::Duration::from_secs(1));
    draw(cx);
    let menu = format!("transfer-menu-{}", row.id);
    let items = cx.update(|w, _| w.find_all_by_label(&t("ui-transfers-action-resume")));
    assert!(
        items
            .iter()
            .any(|e| e.path().iter().any(|id| id.to_string() == menu) && e.path().last() == Some(&("menu-item", 0usize).into()))
    );
    cx.simulate_keystrokes("escape");
    cx.executor().advance_clock(std::time::Duration::from_secs(1));
    draw(cx);
    cx.simulate_keystrokes("delete");
    wait_until(cx, |cx| owner.read_with(cx, |s, _| s.model.row(row.id.clone()).is_none()));
    shutdown(&store, cx)
}
#[gpui_kit::test]
fn row_cells_keep_their_measurements(cx: &mut TestAppContext) {
    let (store, _, _, cx) = selected(cx);
    crate::bridge::poll_until(|| crate::ui::remeasures(cx) == 0);
    shutdown(&store, cx)
}
#[gpui_kit::test]
fn list_keys_skip_a_focused_group_header(cx: &mut TestAppContext) {
    let (store, owner, row, cx) = selected(cx);
    let group = owner.read_with(cx, |s, _| s.header.page.sections[0].group);
    let header = gpui_kit::ElementId::from(("transfer-toggle", group as usize));
    for _ in 0..20 {
        if cx.update(|w, _| w.find(header.clone()).focused()) == Some(true) {
            break;
        }
        cx.simulate_keystrokes("tab");
    }
    assert_eq!(cx.update(|w, _| w.find(header.clone()).focused()), Some(true));
    cx.simulate_keystrokes("enter delete right");
    cx.run_until_parked();
    owner.read_with(cx, |s, _| assert_eq!(s.model.row(row.id.clone()).unwrap().state, TransferState::Running));
    shutdown(&store, cx)
}
#[gpui_kit::test]
fn transfers_filter_sidebar(cx: &mut TestAppContext) {
    let (store, cx) = fixture(cx);
    cx.update(|w, cx| w.click(("tr-scope", 1usize), cx));
    wait_until(cx, |cx| {
        store.read_with(cx, |s, cx| {
            let h = &s.features.transfers.read(cx).header;
            h.filter.scope == TransferScope::Running && h.page.shown_count == 2
        })
    });
    shutdown(&store, cx)
}
#[gpui_kit::test]
fn transfer_detail_chart_and_policy(cx: &mut TestAppContext) {
    let (store, owner, _, cx) = selected(cx);
    assert!(cx.debug_bounds("transfer-chart").is_some());
    let check = |cx: &mut VisualTestContext| {
        let row = cx.debug_bounds("ui-transfers-after").unwrap();
        assert!(!cx.debug_bounds("value-ui-transfers-remote-directory").unwrap().is_empty());
        cx.update(|w, cx| {
            let reveal = w.find(gpui_kit::SharedString::from(t("ui-transfers-action-reveal"))).bounds();
            let notify = w.find(gpui_kit::SharedString::from(t("ui-transfers-notify"))).bounds();
            assert!(
                row.left() <= reveal.left() && reveal.right() < notify.left() && notify.right() <= row.right() && reveal.center().y == notify.center().y,
                "{reveal:?} {notify:?}"
            );
            let conflict = w.find(gpui_kit::SharedString::from(t("ui-transfers-conflict"))).bounds();
            assert!(
                reveal.bottom() + px(store.read(cx).theme().metrics.spacing[2]) < conflict.top(),
                "{reveal:?} {conflict:?}"
            );
        });
        row.size.width
    };
    let width = check(cx);
    let settings = store.read_with(cx, |s, _| s.core().settings());
    let edit = rokan_app::layout::LayoutEdit::Size {
        dock: Dock::Trailing,
        size: Some(288),
    };
    futures::executor::block_on(settings.edit_layout("transfers".into(), vec![], edit).wait()).unwrap();
    crate::bridge::poll_until(|| {
        draw(cx);
        cx.debug_bounds("ui-transfers-after").is_some_and(|row| row.size.width < width)
    });
    check(cx);
    let notice = |cx: &mut TestAppContext| store.read_with(cx, |s, _| s.settings().transfer_notice);
    let before = notice(cx);
    cx.update(|w, cx| w.click(gpui_kit::SharedString::from(t("ui-transfers-notify")), cx));
    wait_until(cx, |cx| notice(cx) != before);
    let m = owner.read_with(cx, |s, _| s.model.clone());
    futures::executor::block_on(m.set_conflict(ConflictPolicy::Skip)).unwrap();
    wait_until(cx, |cx| owner.read_with(cx, |s, _| s.header.conflict == ConflictPolicy::Skip));
    shutdown(&store, cx)
}
#[gpui_kit::test]
fn overview_bottom_and_sidebar_footer(cx: &mut TestAppContext) {
    let (store, shell, cx) = live(cx);
    let column = cx.debug_bounds("overview-transfers").unwrap();
    let progress = cx.debug_bounds("overview-progress-0").unwrap();
    let mut first = String::new();
    let owner = store.read_with(cx, |s, _| s.features.transfers.clone());
    owner.read_with(cx, |owner, _| {
        owner
            .row(None, 0, |r| {
                first = r.id.clone();
                let percent = r.percent.unwrap();
                assert!(!r.speed.is_empty());
                assert_eq!(panel::overview_meta(r), format!("{percent}% · {}", r.speed));
                assert!((progress.size.width - column.size.width * (percent as f32 / 100.)).abs() < px(1.));
            })
            .unwrap();
        owner
            .row(None, 2, |r| {
                assert_eq!(r.state, TransferState::Done);
                assert_eq!(r.done_at.len(), 5);
                assert_eq!(panel::overview_meta(r), format!("{} · {}", r.size, r.done_at));
            })
            .unwrap();
    });
    cx.update(|w, _| {
        let first = w.find(gpui_kit::SharedString::from(format!("overview-transfer-{first}"))).bounds();
        assert_eq!(first.size.height, px(28.));
        assert_eq!(progress.size.height, first.size.height);
        let pause = w.find(gpui_kit::SharedString::from(t("ui-transfers-pause-all"))).bounds();
        let expand = w.find(gpui_kit::SharedString::from(t("ui-dock-maximize"))).bounds();
        assert!(pause.right() <= expand.left());
    });
    cx.dispatch_action(crate::shortcuts::ToggleBottomPanel);
    crate::bridge::poll_until(|| {
        draw(cx);
        cx.debug_bounds("overview-transfer-summary").is_some()
    });
    shell.update_in(cx, |s, w, cx| s.show(Some(AppPage::Terminal), w, cx));
    draw(cx);
    let footer = cx.debug_bounds("sidebar-transfer").unwrap();
    let bar = cx.debug_bounds("sidebar-transfer-bar").unwrap();
    assert_eq!(bar.size.width, footer.size.width);
    assert_eq!(bar.size.height, px(6.));
    cx.update(|w, _| assert_eq!(bar.left(), w.find("sidebar-host-new").bounds().left()));
    shutdown(&store, cx)
}
#[gpui_kit::test]
fn the_top_bar_lists_the_transfers(cx: &mut TestAppContext) {
    let (store, shell, cx) = live(cx);
    cx.simulate_accessibility_activation();
    draw(cx);
    let owner = store.read_with(cx, |s, _| s.features.transfers.clone());
    let row = owner.read_with(cx, |s, _| s.row(None, 1, Clone::clone).unwrap());
    let line = gpui_kit::SharedString::from(format!("popover-transfer-{}", row.id));
    let name = t("ui-nav-transfers");
    cx.update(|w, _| {
        let icon = ui::aria(w, &name);
        assert_eq!(icon["value"].as_str(), Some(label_count("ui-transfers-running-count".into(), 2).as_str()));
        assert_eq!(icon["selected"].as_bool(), Some(false));
    });
    let open = |cx: &mut VisualTestContext| {
        assert!(cx.debug_bounds("transfers-popover").is_none());
        cx.update(|w, cx| w.click("nav-transfers", cx));
        crate::shot::finish_frames(cx);
        assert!(cx.debug_bounds("transfers-popover").is_some());
    };
    open(cx);
    let pause = cx.update(|w, _| {
        let line = w.find(line.clone()).bounds();
        let found = w.find_all_by_label(&t("ui-transfers-action-pause"));
        found.iter().map(|e| e.bounds()).find(|b| line.contains(&b.center())).unwrap().center()
    });
    cx.simulate_click(pause, gpui_kit::Modifiers::none());
    wait_until(cx, |cx| {
        owner.read_with(cx, |s, _| s.model.row(row.id.clone()).unwrap().state == TransferState::Paused)
    });
    crate::shot::finish_frames(cx);
    assert!(cx.debug_bounds("transfers-popover").is_some());
    assert_eq!(shell.read_with(cx, |s, _| s.page()), AppPage::Overview);
    let shown = |cx: &mut VisualTestContext| {
        wait_until(cx, |cx| shell.read_with(cx, |s, _| s.page() == AppPage::Transfers));
        crate::shot::finish_frames(cx);
        assert!(cx.debug_bounds("transfers-popover").is_none());
        cx.update(|w, _| assert_eq!(ui::aria(w, &name)["selected"].as_bool(), Some(true)));
    };
    owner.read_with(cx, |s, _| {
        s.model.toggle(TransferGroup::Paused);
        s.model.set_filter(TransferFilter {
            query: "hidden".into(),
            ..Default::default()
        });
    });
    wait_until(cx, |cx| owner.read_with(cx, |s, _| s.header.filter.query == "hidden"));
    shell.update_in(cx, |s, w, cx| s.show(Some(AppPage::Transfers), w, cx));
    crate::shot::finish_frames(cx);
    shell.update_in(cx, |s, w, cx| s.show(Some(AppPage::Overview), w, cx));
    crate::shot::finish_frames(cx);
    open(cx);
    cx.update(|w, cx| w.click(line.clone(), cx));
    shown(cx);
    owner.read_with(cx, |s, _| {
        assert_eq!(s.header.selected.as_ref(), Some(&row.id));
        assert!(s.header.page.selected_index.is_some() && s.header.collapsed.is_empty());
    });
    let search = cx.update(|w, _| w.find_by_label(&t("ui-transfers-filter")).bounds().center());
    cx.simulate_click(search, Default::default());
    cx.simulate_input("x");
    assert_eq!(owner.read_with(cx, |s, _| s.header.filter.query.clone()), "x");
    shell.update_in(cx, |s, w, cx| s.show(Some(AppPage::Overview), w, cx));
    crate::shot::finish_frames(cx);
    open(cx);
    cx.update(|w, cx| w.click("transfers-view-all", cx));
    shown(cx);
    shutdown(&store, cx)
}
#[gpui_kit::test]
fn a_button_held_while_the_rows_move_up_acts_on_none(cx: &mut TestAppContext) {
    let (store, _, cx) = live(cx);
    let owner = store.read_with(cx, |s, _| s.features.transfers.clone());
    let row = |cx: &mut VisualTestContext, i| owner.read_with(cx, |s, _| s.row(None, i, |r| r.id.clone()).unwrap());
    let (held, next) = (row(cx, 0), row(cx, 1));
    cx.update(|w, cx| w.click("nav-transfers", cx));
    crate::shot::finish_frames(cx);
    let list = cx.debug_bounds("transfers-popover").unwrap();
    let pause = cx.update(|w, _| {
        let found = w.find_all_by_label(&t("ui-transfers-action-pause"));
        found.iter().map(|e| e.bounds().center()).find(|at| list.contains(at)).unwrap()
    });
    cx.simulate_mouse_down(pause, gpui_kit::MouseButton::Left, Default::default());
    owner.read_with(cx, |s, _| s.model.remove(held));
    wait_until(cx, |cx| owner.read_with(cx, |s, _| s.row(None, 0, |r| r.id == next).unwrap()));
    draw(cx);
    cx.simulate_mouse_up(pause, gpui_kit::MouseButton::Left, Default::default());
    cx.run_until_parked();
    assert_eq!(owner.read_with(cx, |s, _| s.model.row(next.clone()).unwrap().state), TransferState::Running);
    cx.simulate_click(pause, Default::default());
    wait_until(cx, |cx| {
        owner.read_with(cx, |s, _| s.model.row(next.clone()).unwrap().state == TransferState::Paused)
    });
    shutdown(&store, cx)
}
#[gpui_kit::test]
fn overview_empty_queue_keeps_its_column(cx: &mut TestAppContext) {
    let (store, _, cx) = crate::shell::tests::open(cx, rokan_app::backend::mock::MockScenario::Overview);
    assert!(cx.debug_bounds("overview-transfers-empty").is_some());
    cx.update(|w, cx| w.click("nav-transfers", cx));
    draw(cx);
    assert!(cx.debug_bounds("transfers-popover-empty").is_some());
    shutdown(&store, cx)
}
fn conflict_fixture(cx: &mut TestAppContext, waiting: u32) -> (Entity<Store>, Entity<TransfersStore>, TransferConflict, &mut VisualTestContext) {
    let (store, cx) = fixture(cx);
    let (owner, core) = store.read_with(cx, |s, _| (s.features.transfers.clone(), s.core().clone()));
    let state = core.sessions().state();
    let first = &state.sessions[0];
    let rokan_app::sessions::SessionTarget::Ssh { connection, .. } = &first.target else {
        panic!()
    };
    for name in ["a", "b"] {
        assert!(core.mock_put(
            connection.clone(),
            format!("/root/app/logs/{name}"),
            MockEntry::File {
                size: 5,
                modified: 10,
                mode: 0o644
            }
        ));
    }
    let index = core.mock_transfers();
    let m = core.transfers();
    futures::executor::block_on(async {
        m.set_parallel(4).await.unwrap();
        let files = core.files();
        files.go(first.id.clone(), "/root/app".into()).await.unwrap();
        let p = files.state(first.id.clone());
        m.download(
            first.id.clone(),
            p.path,
            p.visit,
            vec!["logs".into()],
            std::env::temp_dir().to_string_lossy().into_owned(),
        )
        .await
        .unwrap()
    });
    wait_until(cx, |_| core.mock_transfers() >= index + 2);
    for n in index..index + waiting {
        assert!(core.mock_transfer_step(n, MockTransferStep::Exists));
    }
    wait_until(cx, |cx| {
        owner.read_with(cx, |s, _| s.header.pending.as_ref().is_some_and(|p| p.more == waiting - 1))
    });
    draw(cx);
    let p = owner.read_with(cx, |s, _| s.header.pending.clone().unwrap());
    assert!(p.others);
    assert!(cx.debug_bounds("sheet-transfers-conflict").is_some());
    (store, owner, p, cx)
}
#[gpui_kit::test]
fn conflict_dialog_apply_to_rest_and_defer(cx: &mut TestAppContext) {
    let (store, owner, p, cx) = conflict_fixture(cx, 2);
    owner.update(cx, |s, _| s.rest = Some(p.id.clone()));
    cx.update(|w, cx| w.click("transfer-cancel", cx));
    wait_until(cx, |cx| {
        owner.read_with(cx, |s, _| s.header.pending.as_ref().is_none_or(|next| next.id != p.id))
    });
    let model = owner.read_with(cx, |s, _| s.model.clone());
    model.show_conflict(p.transfer);
    wait_until(cx, |cx| {
        owner.read_with(cx, |s, _| s.header.pending.as_ref().is_some_and(|next| next.id == p.id))
    });
    owner.update(cx, |s, cx| {
        assert!(s.rest.is_none());
        s.rest = Some(p.id.clone());
        s.answer(&p.id, Some(ConflictChoice::Skip), cx)
    });
    wait_until(cx, |cx| owner.read_with(cx, |s, _| s.header.conflict_count == 0 && s.rest.is_none()));
    shutdown(&store, cx)
}
#[gpui_kit::test]
fn a_withdrawn_rest_offer_drops_its_tick(cx: &mut TestAppContext) {
    let (store, owner, p, cx) = conflict_fixture(cx, 1);
    owner.update(cx, |s, _| s.rest = Some(p.id.clone()));
    let core = store.read_with(cx, |s, _| s.core().clone());
    assert!(core.mock_transfer_step(core.mock_transfers() - 1, MockTransferStep::Failed));
    wait_until(cx, |cx| {
        owner.read_with(cx, |s, _| s.header.pending.as_ref().is_some_and(|next| next.id == p.id && !next.others))
    });
    assert!(owner.read_with(cx, |s, _| s.rest.is_none()));
    shutdown(&store, cx)
}
#[gpui_kit::test]
fn transfers_close_on_lock(cx: &mut TestAppContext) {
    let (store, owner, p, cx) = conflict_fixture(cx, 2);
    owner.update(cx, |s, _| s.rest = Some(p.id));
    let core = store.read_with(cx, |s, _| s.core().clone());
    futures::executor::block_on(async {
        core.set_password(None, "temporary-password".into()).await.unwrap();
        core.lock().await
    });
    wait_until(cx, |cx| owner.read_with(cx, |s, _| s.rest.is_none()));
    draw(cx);
    assert!(cx.debug_bounds("sheet-transfers-conflict").is_none());
    shutdown(&store, cx)
}
#[gpui_kit::test]
fn changes_keep_a_newer_failure(cx: &mut TestAppContext) {
    let (store, cx) = fixture(cx);
    let owner = store.read_with(cx, |s, _| s.features.transfers.clone());
    crate::lock::failure::tests::keeps_a_newer_failure(&owner, |s| &s.error, |work, cx| owner.update(cx, |s, cx| s.run(work, cx)), cx);
    shutdown(&store, cx)
}

#[gpui_kit::test]
fn the_header_opens_the_columns(cx: &mut TestAppContext) {
    let (store, owner, row, cx) = selected(cx);
    let sort = |cx: &mut VisualTestContext| owner.read_with(cx, |s, _| s.header.page.sort.as_ref().map(|s| (s.column.clone(), s.ascending)));
    let before = sort(cx);
    assert!(cx.update(|w, _| w.try_find("tr-columns").is_none()));
    for heading in ["transfer-sort-name", "transfer-sort-size"] {
        let at = cx.update(|w, _| w.find(heading).bounds().center());
        crate::ui::assert_column_menu(at, cx);
    }
    assert_eq!(sort(cx), before);
    owner.read_with(cx, |s, _| assert_eq!(s.header.selected.as_ref(), Some(&row.id)));
    shutdown(&store, cx)
}
