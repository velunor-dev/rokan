use super::*;
use crate::{
    bridge::{draw, wait_until},
    shell::tests::{live, shutdown},
};
use gpui_kit::{
    TestAppContext, VisualTestContext,
    test::{TestQueryExt, TestWindowExt},
};
use rokan_app::app::AppPage;
use rokan_app::backend::mock::MockTransferStep;
use rokan_app::layout::{Dock, LayoutEdit};

fn fixture(cx: &mut TestAppContext) -> (Entity<Store>, &mut VisualTestContext) {
    let (store, shell, cx) = live(cx);
    let core = store.read_with(cx, |s, _| s.core().clone());
    let session = core.sessions().state().sessions[0].id.clone();
    core.sessions().focus(session.clone());
    futures::executor::block_on(core.files().go(session, "/root/app".into())).unwrap();
    shell.update_in(cx, |s, w, cx| s.show(Some(AppPage::Terminal), w, cx));
    wait_until(cx, |cx| {
        store.read_with(cx, |s, cx| s.features.files.read(cx).browser.snapshot.path == "/root/app")
    });
    draw(cx);
    (store, cx)
}
#[gpui_kit::test]
fn files_states_and_paging(cx: &mut TestAppContext) {
    let (store, cx) = fixture(cx);
    cx.update(|w, cx| {
        let header = w.find("files-sort-name").bounds();
        assert!(w.find("files-up").bounds().bottom() <= header.top());
        let edit = gpui_kit::SharedString::from(t("ui-files-edit"));
        let first = w.within("Cargo.toml").find(edit.clone()).bounds();
        let second = w.within("compose.yaml").find(edit).bounds();
        assert_eq!(second.top() - first.top(), px(store.read(cx).theme().metrics.h32));
        let more = gpui_kit::SharedString::from(t("ui-more"));
        assert!(
            w.within("logs").try_find(more).is_some(),
            "the folder menu button is named More, like FileCells.swift"
        );
    });
    store.read_with(cx, |s, cx| {
        let f = s.features.files.read(cx);
        assert_eq!(f.browser.snapshot.shown, 4);
        assert_eq!(f.row(0, |r| r.name.clone()).unwrap(), "logs");
        assert!(f.row(4, |_| ()).is_none());
    });
    shutdown(&store, cx)
}

#[gpui_kit::test]
fn the_header_opens_the_columns(cx: &mut TestAppContext) {
    let (store, cx) = fixture(cx);
    let files = store.read_with(cx, |s, _| s.features.files.clone());
    files.update(cx, |f, cx| f.select(vec![1], cx));
    draw(cx);
    let state = |cx: &mut VisualTestContext| {
        files.read_with(cx, |f, _| {
            let sort = &f.browser.snapshot.sort;
            (sort.column.clone(), sort.ascending, f.browser.indexes.clone())
        })
    };
    let before = state(cx);
    assert_eq!(before.2, [1]);
    let table = cx.debug_bounds("files-table").unwrap();
    let name = cx.update(|w, _| w.find("files-sort-name").bounds().center());
    for at in [name, gpui_kit::point(table.right() - px(4.), name.y)] {
        crate::ui::assert_column_menu(at, cx);
    }
    assert_eq!(state(cx), before);
    shutdown(&store, cx)
}

#[gpui_kit::test]
fn an_empty_listing_says_so_below_the_header(cx: &mut TestAppContext) {
    let (store, cx) = fixture(cx);
    let (files, core) = store.read_with(cx, |s, _| (s.features.files.clone(), s.core().clone()));
    let session = files.read_with(cx, |f, _| f.browser.session.clone().unwrap());
    let below = |cx: &mut VisualTestContext, title: &'static str| {
        draw(cx);
        let note = cx.debug_bounds(title).unwrap();
        let header = cx.update(|w, _| w.find("files-sort-name").bounds());
        assert!(note.top() >= header.bottom(), "{note:?} {header:?}");
        assert_eq!(note, cx.debug_bounds("files-table").unwrap());
    };
    core.files().set_filter(session.clone(), "zzz".into());
    wait_until(cx, |cx| files.read_with(cx, |f, _| f.browser.snapshot.shown == 0));
    below(cx, "ui-files-no-match");
    cx.update(|w, cx| w.click(gpui_kit::SharedString::from(t("ui-clear-filter")), cx));
    wait_until(cx, |cx| files.read_with(cx, |f, _| f.browser.snapshot.shown == 4));
    futures::executor::block_on(core.files().go(session, "/root/app/logs".into())).unwrap();
    wait_until(cx, |cx| files.read_with(cx, |f, _| f.browser.snapshot.path == "/root/app/logs"));
    let total = files.read_with(cx, |f, _| f.browser.snapshot.total);
    assert_eq!(total, 0);
    below(cx, "ui-files-empty");
    shutdown(&store, cx)
}

fn in_line(cx: &mut VisualTestContext, row: &'static str, button: &str) -> gpui_kit::Bounds<gpui_kit::Pixels> {
    let button = gpui_kit::SharedString::from(t(button));
    cx.update(|w, _| w.within(row).find(button).bounds())
}
#[gpui_kit::test]
fn a_spinner_marks_the_folder_being_opened(cx: &mut TestAppContext) {
    let (store, cx) = fixture(cx);
    let (files, core) = store.read_with(cx, |s, _| (s.features.files.clone(), s.core().clone()));
    let marks = ["files-row-opening", "files-path-opening"];
    let shown = |cx: &mut VisualTestContext| {
        draw(cx);
        marks.map(|mark| cx.debug_bounds(mark))
    };
    assert_eq!(shown(cx), [None, None]);
    for (row, editing) in [(true, false), (false, false), (false, true)] {
        let from = files.read_with(cx, |f, _| f.browser.snapshot.path.clone());
        if editing {
            cx.update(|w, cx| toolbar::edit(&files, false, false, w, cx));
        }
        core.mock_hold("files_list".into());
        files.update(cx, |f, cx| {
            let place = f.browser.place.clone().unwrap();
            let model = f.core.files();
            if row {
                f.run(
                    async move { model.enter(place.session, place.dir, place.visit, "logs".into()).await.map(drop) },
                    cx,
                )
            } else {
                f.navigate(model::Nav::Go(if editing { "/root" } else { "/root/app" }.into()), cx)
            }
        });
        wait_until(cx, |cx| files.read_with(cx, |f, _| f.browser.snapshot.opening.is_some()));
        let [in_row, in_path] = shown(cx);
        assert_eq!((in_row.is_some(), in_path.is_some()), (row, !row));
        if let Some(mark) = in_row {
            let button = in_line(cx, "logs", "ui-more");
            assert!(button.top() <= mark.top() && mark.bottom() <= button.bottom(), "{mark:?} {button:?}");
        }
        assert_eq!(files.read_with(cx, |f, _| f.browser.snapshot.path.clone()), from);
        core.mock_release("files_list".into());
        wait_until(cx, |cx| files.read_with(cx, |f, _| f.browser.snapshot.path != from));
        assert_eq!(shown(cx), [None, None]);
    }
    shutdown(&store, cx)
}

#[gpui_kit::test]
fn the_folder_under_the_pointer_is_read_ahead(cx: &mut TestAppContext) {
    let (store, cx) = fixture(cx);
    let (files, core) = store.read_with(cx, |s, _| (s.features.files.clone(), s.core().clone()));
    let lists = || core.mock_calls("files_list".into());
    let before = lists();
    let hover = |cx: &mut VisualTestContext, row: &'static str, button: &str| {
        let at = in_line(cx, row, button).center();
        cx.simulate_mouse_move(at, None, Default::default());
    };
    hover(cx, "logs", "ui-more");
    hover(cx, "Cargo.toml", "ui-files-edit");
    std::thread::sleep(std::time::Duration::from_millis(200));
    assert_eq!(lists(), before);
    hover(cx, "src", "ui-more");
    hover(cx, "logs", "ui-more");
    wait_until(cx, |_| lists() == before + 1);
    files.read_with(cx, |f, _| {
        assert_eq!((f.browser.snapshot.path.as_str(), f.browser.selection.len()), ("/root/app", 0))
    });
    shutdown(&store, cx)
}

fn selected(cx: &mut TestAppContext, index: u32) -> (Entity<Store>, Entity<FilesStore>, Arc<Core>, &mut VisualTestContext) {
    let (store, cx) = fixture(cx);
    let (files, core) = store.read_with(cx, |s, _| (s.features.files.clone(), s.core().clone()));
    files.update_in(cx, |f, w, cx| {
        f.select(vec![index], cx);
        f.focus.focus(w, cx)
    });
    draw(cx);
    (store, files, core, cx)
}
#[gpui_kit::test]
fn files_keys_follow_explorer(cx: &mut TestAppContext) {
    let (store, files, _, cx) = selected(cx, 0);
    cx.simulate_keystrokes("enter");
    wait_until(cx, |cx| files.read_with(cx, |s, _| s.browser.snapshot.path == "/root/app/logs"));
    cx.simulate_keystrokes("alt-up");
    wait_until(cx, |cx| {
        files.read_with(cx, |s, _| s.browser.snapshot.path == "/root/app" && s.browser.snapshot.actionable)
    });
    files.update_in(cx, |f, w, cx| {
        f.select(vec![0], cx);
        f.focus.focus(w, cx)
    });
    draw(cx);
    cx.simulate_keystrokes("f2");
    draw(cx);
    assert!(cx.debug_bounds("file-name-bar").is_some());
    shutdown(&store, cx)
}
#[gpui_kit::test]
fn files_primary_select_all_and_copy(cx: &mut TestAppContext) {
    let (store, files, _, cx) = selected(cx, 1);
    let (primary, other) = if cfg!(target_os = "macos") { ("cmd", "ctrl") } else { ("ctrl", "cmd") };
    cx.simulate_keystrokes(&format!("{primary}-c"));
    assert_eq!(
        cx.update(|_, cx| cx.read_from_clipboard().and_then(|c| c.text())).as_deref(),
        Some("/root/app/src")
    );
    cx.simulate_keystrokes(&format!("{other}-a"));
    assert_eq!(files.read_with(cx, |f, _| f.browser.indexes.clone()), [1]);
    cx.simulate_keystrokes(&format!("{primary}-a"));
    assert_eq!(files.read_with(cx, |f, _| f.browser.indexes.len()), 4);
    cx.simulate_keystrokes("down");
    assert_eq!(files.read_with(cx, |f, _| f.browser.indexes.clone()), [3]);
    shutdown(&store, cx)
}
#[gpui_kit::test]
fn files_action_keys_wait_for_the_list_focus(cx: &mut TestAppContext) {
    let (store, files, _, cx) = selected(cx, 2);
    let open = |cx: &mut VisualTestContext| cx.update(|w, _| w.try_find("dialog-confirm").is_some());
    cx.simulate_keystrokes("tab");
    cx.simulate_keystrokes("delete");
    draw(cx);
    assert!(!open(cx), "a row's control keeps Delete from the selected row");
    cx.simulate_keystrokes("up");
    assert_eq!(files.read_with(cx, |f, _| f.browser.indexes.clone()), [1]);
    cx.simulate_keystrokes("delete");
    draw(cx);
    assert!(open(cx), "the arrows bring focus back to the list");
    shutdown(&store, cx)
}
#[gpui_kit::test]
fn files_forms_move_and_permissions(cx: &mut TestAppContext) {
    let (store, _, _, cx) = selected(cx, 2);
    for a in [FileAction::Move, FileAction::Permissions] {
        cx.update(|w, cx| actions::perform(&store, a, w, cx));
        draw(cx);
        cx.update(|w, _| {
            w.find("files-apply");
        });
        assert_eq!(cx.debug_bounds("files-mode-sheet").is_some(), a == FileAction::Permissions);
        if a == FileAction::Permissions {
            draw(cx);
            let grid = cx.debug_bounds("files-mode-sheet").unwrap();
            cx.update(|w, cx| {
                let read = gpui_kit::SharedString::from(t("ui-files-mode-read"));
                let first = w.within(("perm", 0usize)).find(read.clone()).bounds();
                assert!(first.left() - grid.left() < grid.size.width / 4., "{grid:?} {first:?}");
                assert_eq!(first.left(), w.within(("perm", 6usize)).find(read).bounds().left());
                assert_eq!(w.find_by_label(&t("ui-files-mode-octal")).focused(), Some(true));
                w.input("600", cx);
            });
            draw(cx);
            cx.update(|w, _| assert_eq!(w.find_by_label(&t("ui-files-mode-octal")).value(), Some("600")));
        }
        #[allow(clippy::disallowed_methods)]
        cx.update(crate::sheet::dismiss);
        draw(cx);
    }
    shutdown(&store, cx)
}
#[gpui_kit::test]
fn files_delete_confirms(cx: &mut TestAppContext) {
    let (store, files, _, cx) = selected(cx, 2);
    cx.simulate_keystrokes("delete");
    draw(cx);
    assert_eq!(files.read_with(cx, |s, _| s.browser.snapshot.shown), 4);
    cx.update(|w, cx| w.click("dialog-confirm", cx));
    wait_until(cx, |cx| files.read_with(cx, |s, _| s.browser.snapshot.shown == 3));
    shutdown(&store, cx)
}
#[gpui_kit::test]
fn files_drop_uploads_into_folder_row(cx: &mut TestAppContext) {
    let (store, files, core, cx) = selected(cx, 0);
    let path = std::env::temp_dir().join("upload.txt");
    assert!(core.mock_local(path.to_string_lossy().into_owned(), 7));
    let paths = gpui_kit::ExternalPaths([path].into_iter().collect());
    let into = files.read_with(cx, |f, _| f.row(0, |r| r.id.clone()).unwrap());
    cx.update(|_, cx| actions::drop_paths(&files, &paths, Some(into), cx));
    let model = core.transfers();
    wait_until(cx, |_| {
        model
            .rows(rokan_app::transfers::TransferList::Page, 0, 20)
            .rows
            .into_iter()
            .any(|r| model.remote_path(r.id) == "/root/app/logs/upload.txt")
    });
    shutdown(&store, cx)
}
#[gpui_kit::test]
fn a_double_click_opens_where_the_setting_says(cx: &mut TestAppContext) {
    let (store, files, core, cx) = selected(cx, 2);
    let (windows, copies) = (cx.windows().len(), core.mock_transfers());
    let name = files.read_with(cx, |f, _| f.row(2, |r| r.name.clone()).unwrap());
    let row = in_line(cx, "Cargo.toml", "ui-files-edit").center().y;
    let row = gpui_kit::point(cx.debug_bounds("files-table").unwrap().left() + px(80.), row);
    assert_eq!(name, "Cargo.toml");
    let offers = |cx: &mut VisualTestContext, id: &str| {
        menu_item(&files, id, cx);
        crate::shot::press("escape", cx)
    };
    offers(cx, "ui-files-action-open-external");
    for _ in 0..2 {
        cx.update(|w, cx| click(row, 2, w, cx));
        wait_until(cx, |cx| cx.windows().len() == windows + 1);
    }
    assert_eq!(core.mock_transfers(), copies);
    futures::executor::block_on(core.settings().set_file_opener(FileOpener::External)).unwrap();
    wait_until(cx, |cx| store.read_with(cx, |s, _| s.settings().file_opener == FileOpener::External));
    offers(cx, "ui-files-action-open-built-in");
    cx.update(|w, cx| click(row, 2, w, cx));
    wait_until(cx, |_| core.mock_transfers() > copies);
    assert_eq!(cx.windows().len(), windows + 1);
    shutdown(&store, cx)
}
#[gpui_kit::test]
fn an_edited_copy_is_sent_back_even_without_the_window(cx: &mut TestAppContext) {
    for closes in [false, true] {
        if closes && cfg!(windows) {
            continue;
        }
        let (store, files, core, cx) = selected(cx, 2);
        let index = core.mock_transfers();
        let model = core.transfers();
        futures::executor::block_on(model.set_parallel(6)).unwrap();
        let name = files.read_with(cx, |s, _| s.row(2, |r| r.name.clone()).unwrap());
        drop(files);
        crate::os::open::OPENED.take();
        cx.update(|w, cx| actions::perform(&store, FileAction::OpenExternal, w, cx));
        wait_until(cx, |_| core.mock_transfers() > index);
        let rows = || model.state().rows.into_iter().filter(|r| r.name == name).collect::<Vec<_>>();
        #[cfg(not(windows))]
        if closes {
            crate::main_window::tests::own(&store, cx);
            let main = cx.update(|w, _| w.window_handle());
            cx.update(|w, cx| crate::shell::close_with_tray(true, w, cx));
            cx.run_until_parked();
            assert!(!cx.windows().contains(&main)); // the first round left its own open
        }
        let path = model.local_path(rows()[0].id.clone());
        assert!(core.mock_local(path.clone(), 20));
        assert!(core.mock_transfer_step(index, MockTransferStep::Done));
        let mut opened = None;
        wait_until(cx, |_| {
            opened = opened.take().or_else(|| crate::os::open::OPENED.take());
            opened.is_some()
        });
        assert_eq!(opened, Some((path.clone(), ".txt".into())));
        assert!(core.mock_local(path, 30));
        wait_until(cx, |_| rows().iter().any(|r| r.direction == rokan_app::transfers::TransferDirection::Upload));
        shutdown(&store, cx)
    }
}
#[gpui_kit::test]
fn focus_command_bar_prefers_path_field(cx: &mut TestAppContext) {
    let (store, files, _, cx) = selected(cx, 0);
    cx.update(|w, cx| w.click("files-edit-path", cx));
    draw(cx);
    cx.update(|w, cx| files.read(cx).focus.clone().focus(w, cx));
    cx.dispatch_action(crate::shortcuts::FocusCommandBar);
    draw(cx);
    assert!(cx.update(|w, cx| files.read(cx).path.as_ref().unwrap().focus_handle(cx).is_focused(w)));
    shutdown(&store, cx)
}
fn tabbed_folder(cx: &mut TestAppContext) -> (Entity<Store>, Entity<FilesStore>, Arc<Core>, &mut VisualTestContext) {
    let (store, files, core, cx) = selected(cx, 0);
    let place = files.read_with(cx, |f, _| f.browser.place.clone().unwrap());
    futures::executor::block_on(core.files().make_folder(place.session, place.dir, place.visit, "a\tb".into())).unwrap();
    wait_until(cx, |cx| files.read_with(cx, |f, _| tabbed(f).is_some()));
    draw(cx);
    (store, files, core, cx)
}
fn tabbed(f: &FilesStore) -> Option<String> {
    let session = f.browser.session.clone()?;
    let rows = f.core.files().rows(session, 0, 100).rows;
    assert!(!rows.iter().any(|r| r.name == "ab"));
    rows.into_iter().find(|r| r.name == "a\tb").map(|r| r.id)
}
#[gpui_kit::test]
fn enter_in_an_unedited_name_bar_keeps_a_name_with_a_tab(cx: &mut TestAppContext) {
    let (store, files, _, cx) = tabbed_folder(cx);
    files.update_in(cx, |f, w, cx| {
        let (place, row) = (f.browser.place.clone().unwrap(), tabbed(f));
        f.name(place, row.map(|id| (f.browser.snapshot.revision, id)), w, cx)
    });
    draw(cx);
    cx.simulate_keystrokes("enter");
    wait_until(cx, |cx| files.read_with(cx, |f, _| f.naming.is_none()));
    files.read_with(cx, |f, _| assert!(f.error.text().is_none() && tabbed(f).is_some()));
    shutdown(&store, cx)
}
#[gpui_kit::test]
fn enter_in_an_unedited_path_bar_opens_the_same_path(cx: &mut TestAppContext) {
    let (store, files, core, cx) = selected(cx, 0);
    let place = files.read_with(cx, |f, _| f.browser.place.clone().unwrap());
    let model = core.files();
    futures::executor::block_on(model.make_folder(place.session.clone(), place.dir, place.visit, "logs\t".into())).unwrap();
    let place = files.read_with(cx, |f, _| f.browser.place.clone().unwrap());
    let row = model.rows(place.session.clone(), 0, 100).rows.into_iter().find(|r| r.name == "logs\t").unwrap();
    futures::executor::block_on(model.enter(place.session, place.dir, place.visit, row.id)).unwrap();
    wait_until(cx, |cx| files.read_with(cx, |f, _| f.browser.snapshot.path == "/root/app/logs\t"));
    draw(cx);
    cx.update(|w, cx| w.click("files-edit-path", cx));
    draw(cx);
    cx.simulate_keystrokes("enter");
    wait_until(cx, |cx| files.read_with(cx, |f, _| f.path.is_none() || f.error.text().is_some()));
    files.read_with(cx, |f, _| {
        assert_eq!(f.error.text(), None);
        assert_eq!(f.browser.snapshot.path, "/root/app/logs\t")
    });
    shutdown(&store, cx)
}
#[gpui_kit::test]
fn the_filter_field_follows_a_filter_the_core_cleared(cx: &mut TestAppContext) {
    let (store, files, core, cx) = selected(cx, 0);
    let model = core.files();
    let session = files.read_with(cx, |f, _| f.browser.session.clone().unwrap());
    let recent = model.search("/root/app".into()).remove(0).id;
    let field = |cx: &mut VisualTestContext| {
        draw(cx);
        files.read_with(cx, |f, cx| f.filter.as_ref().map(|i| ui::input_value(i, cx).to_string()))
    };
    for opened in [true, false] {
        if opened {
            cx.update(|w, cx| {
                toolbar::edit(&files, true, true, w, cx);
                w.input("Cargo", cx)
            });
        } else {
            model.set_filter(session.clone(), "Cargo".into());
        }
        wait_until(cx, |cx| files.read_with(cx, |f, _| f.browser.snapshot.shown == 1));
        assert_eq!(field(cx).as_deref(), Some("Cargo"));
        futures::executor::block_on(model.reveal(session.clone(), recent.clone())).unwrap().unwrap();
        wait_until(cx, |cx| files.read_with(cx, |f, _| f.browser.snapshot.shown == 4));
        assert_eq!(field(cx).as_deref(), opened.then_some(""));
        files.update(cx, |f, _| (f.filter, f.filtering) = (None, false));
    }
    shutdown(&store, cx)
}
fn submitted_folder(cx: &mut TestAppContext, fails: bool) -> (Entity<Store>, Entity<FilesStore>, Arc<Core>, &mut VisualTestContext) {
    let (store, files, core, cx) = selected(cx, 1);
    cx.update(|w, cx| actions::perform(&store, FileAction::NewFolder, w, cx));
    draw(cx);
    let call = "files_make_dir";
    if fails {
        core.mock_fail_next(call.into());
    }
    assert!(core.mock_hold(call.into()));
    let calls = core.mock_calls(call.into());
    cx.simulate_keystrokes("l a t e enter");
    wait_until(cx, |_| core.mock_calls(call.into()) == calls + 1);
    draw(cx);
    (store, files, core, cx)
}
#[gpui_kit::test]
fn a_dropped_name_bar_leaves_the_selection_alone(cx: &mut TestAppContext) {
    for way in ["cancel", "lock", "session"] {
        let (store, files, core, cx) = submitted_folder(cx, false);
        let (session, before) = files.read_with(cx, |f, _| (f.browser.session.clone().unwrap(), f.browser.selection.clone()));
        assert!(!before.is_empty());
        match way {
            "cancel" => cx.update(|w, cx| w.click(gpui_kit::SharedString::from(t("ui-cancel")), cx)),
            "session" => {
                let other = core.sessions().state().sessions.iter().find(|s| s.id != session).unwrap().id.clone();
                for id in [other, session.clone()] {
                    core.sessions().focus(id.clone());
                    wait_until(cx, |cx| files.read_with(cx, |f, _| f.browser.session.as_ref() == Some(&id)));
                }
            }
            _ => {
                futures::executor::block_on(core.set_password(None, "first".into())).unwrap();
                futures::executor::block_on(core.lock());
            }
        }
        wait_until(cx, |cx| files.read_with(cx, |f, _| f.naming.is_none()));
        assert!(core.mock_release("files_make_dir".into()));
        let listed = || core.files().rows(session.clone(), 0, 100).rows.iter().any(|r| r.name == "late");
        wait_until(cx, |_| listed());
        futures::executor::block_on(core.files().refresh(session.clone())).unwrap();
        let kept = if way == "session" { vec![] } else { before };
        assert_eq!(core.files().focused_state(None).selection, kept, "{way}");
        shutdown(&store, cx)
    }
}
#[gpui_kit::test]
fn a_refresh_leaves_the_name_bar_to_its_own_result(cx: &mut TestAppContext) {
    for fails in [false, true] {
        let (store, files, core, cx) = submitted_folder(cx, fails);
        let call = "files_make_dir".to_owned();
        let (calls, listed) = (core.mock_calls(call.clone()), files.read_with(cx, |f, _| f.browser.snapshot.revision));
        files.update(cx, |f, cx| f.navigate(model::Nav::Refresh, cx));
        wait_until(cx, |cx| files.read_with(cx, |f, _| f.browser.snapshot.revision > listed));
        assert!(core.mock_release(call.clone()));
        wait_until(cx, |cx| {
            files.read_with(cx, |f, _| match &f.naming {
                Some(name) => fails && name.error.is_some(),
                None => !fails,
            })
        });
        if fails {
            cx.simulate_keystrokes("enter");
            wait_until(cx, |cx| files.read_with(cx, |f, _| f.naming.is_none()));
            assert_eq!(core.mock_calls(call), calls + 1);
        }
        shutdown(&store, cx)
    }
}
fn menu_item(files: &Entity<FilesStore>, id: &str, cx: &mut VisualTestContext) -> gpui_kit::Point<gpui_kit::Pixels> {
    files.update(cx, |f, cx| {
        f.menu = Some((gpui_kit::point(px(200.), px(200.)), cx.new(|_| true)));
        cx.notify()
    });
    let mut at = None;
    crate::bridge::poll_until(|| {
        cx.executor().advance_clock(std::time::Duration::from_millis(16));
        draw(cx);
        at = cx.update(|w, _| w.try_find_by_label(&t(id)).map(|e| e.bounds().center()));
        at.is_some()
    });
    at.unwrap()
}
fn click(position: gpui_kit::Point<gpui_kit::Pixels>, click_count: usize, w: &mut Window, cx: &mut App) {
    let button = gpui_kit::MouseButton::Left;
    for event in [
        gpui_kit::PlatformInput::MouseDown(gpui_kit::MouseDownEvent {
            position,
            button,
            click_count,
            ..Default::default()
        }),
        gpui_kit::PlatformInput::MouseUp(gpui_kit::MouseUpEvent {
            position,
            button,
            click_count,
            ..Default::default()
        }),
    ] {
        w.dispatch_event(event, cx);
    }
}
#[gpui_kit::test]
fn a_menu_item_never_acts_on_a_newer_listing(cx: &mut TestAppContext) {
    let (store, files, core, cx) = selected(cx, 2);
    let (session, name) = files.read_with(cx, |f, _| (f.browser.session.clone().unwrap(), f.browser.selection[0].clone()));
    let delete = menu_item(&files, "ui-delete", cx);
    let place = files.read_with(cx, |f, _| f.browser.place.clone().unwrap());
    let model = core.files();
    let revision = model.state(session.clone()).revision;
    futures::executor::block_on(model.rename(session.clone(), place.dir.clone(), place.visit, revision, name.clone(), "kept".into())).unwrap();
    futures::executor::block_on(model.make_folder(session, place.dir.clone(), place.visit, name.clone())).unwrap();
    model.select_ids(place, vec![name]);
    cx.update(|w, cx| {
        files.update(cx, |f, cx| f.refresh(cx));
        click(delete, 1, w, cx)
    });
    draw(cx);
    assert!(cx.update(|w, _| w.try_find("dialog-confirm").is_none()));
    shutdown(&store, cx)
}

#[gpui_kit::test]
fn windows_paths_are_shown_with_drives(cx: &mut TestAppContext) {
    use rokan_app::backend::mock::{MockDesktopScene, MockEntry};
    let (store, cx) = fixture(cx);
    let (files, core) = store.read_with(cx, |s, _| (s.features.files.clone(), s.core().clone()));
    let host = futures::executor::block_on(core.mock_desktops(MockDesktopScene::Mixed)).unwrap().remove(0);
    for path in ["/C:/Users/li", "/D:"] {
        assert!(core.mock_put(host.clone(), path.into(), MockEntry::Folder));
    }
    let session = core.sessions().connect(host);
    core.sessions().focus(session.clone());
    let visit = |path: &str, cx: &mut VisualTestContext| {
        crate::shot::settles(cx, |cx| {
            let _ = futures::executor::block_on(core.files().go(session.clone(), path.into()));
            files.read_with(cx, |s, _| {
                let snap = &s.browser.snapshot;
                snap.windows && snap.actionable && snap.path == path && s.browser.place.as_ref().is_some_and(|p| p.dir == path)
            })
        })
    };
    let label = |id: gpui_kit::ElementId, cx: &mut VisualTestContext| cx.update(|w, _| w.try_find(id).and_then(|e| e.label().map(str::to_owned)));
    for (path, level, shown) in [
        ("/C:/Users", 1usize, r"C:\"),
        ("/C:/Users", 2, r"C:\Users"),
        ("/C:/Users/li", 3, r"C:\Users\li"),
    ] {
        visit(path, cx);
        assert_eq!(label(("level", level).into(), cx).as_deref(), Some(shown));
    }
    crate::shell::tests::click(cx, "files-edit-path");
    let typed = files.read_with(cx, |s, cx| ui::input_value(s.path.as_ref().unwrap(), cx).to_string());
    assert_eq!(typed, r"C:\Users\li");
    cx.simulate_keystrokes("escape");
    draw(cx);
    crate::shell::tests::click(cx, ("level", 2usize));
    wait_until(cx, |cx| files.read_with(cx, |s, _| s.browser.snapshot.path == "/C:/Users"));
    visit("/", cx);
    assert_eq!(label(("level", 1usize).into(), cx), None);

    let path = std::env::temp_dir().join("drive.txt");
    assert!(core.mock_local(path.to_string_lossy().into_owned(), 7));
    let paths = gpui_kit::ExternalPaths([path].into_iter().collect());
    let place = files.read_with(cx, |s, _| s.browser.place.clone()).unwrap();
    assert!(!core.files().can_drop(place, None));
    let drive = files
        .read_with(cx, |f, _| (0..9).find_map(|i| f.row(i, |r| (r.name == "D:").then(|| r.id.clone())).flatten()))
        .unwrap();
    let model = core.transfers();
    let sent = || {
        let rows = model.rows(rokan_app::transfers::TransferList::Page, 0, 20).rows;
        rows.into_iter()
            .map(|row| model.remote_path(row.id))
            .filter(|path| path.ends_with("drive.txt"))
            .collect::<Vec<_>>()
    };
    cx.update(|_, cx| actions::drop_paths(&files, &paths, None, cx));
    cx.update(|_, cx| actions::drop_paths(&files, &paths, Some(drive), cx));
    wait_until(cx, |_| !sent().is_empty());
    assert_eq!(sent(), ["/D:/drive.txt"]);
    assert_eq!(files.read_with(cx, |s, _| s.error.text().cloned()), None);
    shutdown(&store, cx)
}

fn leave_the_path(enter: bool, cx: &mut TestAppContext) {
    let (store, cx) = fixture(cx);
    let (files, core) = store.read_with(cx, |s, _| (s.features.files.clone(), s.core().clone()));
    let session = files.read_with(cx, |f, _| f.browser.session.clone().unwrap());
    let term = core.sessions().terminal(&session).unwrap();
    cx.update(|w, cx| toolbar::edit(&files, false, true, w, cx));
    draw(cx);
    let typed = term.typed();
    if enter {
        files.update_in(cx, |f, w, cx| ui::fill_input(f.path.as_ref().unwrap(), "/root/app/logs", w, cx));
        cx.simulate_keystrokes("enter");
        wait_until(cx, |cx| files.read_with(cx, |f, _| f.browser.snapshot.path == "/root/app/logs"));
    } else {
        cx.simulate_keystrokes("escape");
    }
    crate::shot::finish_frames(cx);
    assert!(files.read_with(cx, |f, _| f.path.is_none()));
    cx.simulate_keystrokes("up x");
    assert_eq!(term.typed(), typed, "the shell received the keys");
    cx.update(|w, cx| assert!(files.read(cx).focus.is_focused(w)));
    shutdown(&store, cx)
}
#[gpui_kit::test]
fn a_path_that_opens_gives_the_focus_to_the_list(cx: &mut TestAppContext) {
    leave_the_path(true, cx)
}
#[gpui_kit::test]
fn escape_in_the_path_gives_the_focus_to_the_list(cx: &mut TestAppContext) {
    leave_the_path(false, cx)
}

#[gpui_kit::test]
fn a_name_keeps_the_keys_when_the_window_is_shown_again(cx: &mut TestAppContext) {
    use gpui_kit::WindowVisibility::{Hidden, Visible};
    let (store, cx) = fixture(cx);
    let (files, core) = store.read_with(cx, |s, _| (s.features.files.clone(), s.core().clone()));
    let session = files.read_with(cx, |f, _| f.browser.session.clone().unwrap());
    let term = core.sessions().terminal(&session).unwrap();
    files.update_in(cx, |f, w, cx| f.name(f.browser.place.clone().unwrap(), None, w, cx));
    draw(cx);
    cx.simulate_keystrokes("r m");
    let typed = term.typed();
    for visibility in [Hidden, Visible] {
        cx.simulate_visibility_change(visibility);
        crate::shot::finish_frames(cx);
    }
    cx.simulate_keystrokes("x");
    assert_eq!(term.typed(), typed, "the shell received the rest of the name");
    assert!(files.read_with(cx, |f, _| f.naming.is_some()));
    shutdown(&store, cx)
}

#[gpui_kit::test]
fn a_name_that_goes_with_its_folder_keeps_the_keys_from_the_shell(cx: &mut TestAppContext) {
    let (store, cx) = fixture(cx);
    let (files, core) = store.read_with(cx, |s, _| (s.features.files.clone(), s.core().clone()));
    let session = files.read_with(cx, |f, _| f.browser.session.clone().unwrap());
    let term = core.sessions().terminal(&session).unwrap();
    files.update_in(cx, |f, w, cx| f.name(f.browser.place.clone().unwrap(), None, w, cx));
    draw(cx);
    cx.simulate_keystrokes("r m");
    let typed = term.typed();
    futures::executor::block_on(core.files().go(session, "/root".into())).unwrap();
    wait_until(cx, |cx| files.read_with(cx, |f, _| f.naming.is_none()));
    crate::shot::finish_frames(cx);
    cx.simulate_keystrokes("x enter");
    assert_eq!(term.typed(), typed, "the shell received the rest of the name");
    let shell = cx.update(|w, cx| crate::sheet::root(w, cx).unwrap());
    cx.update(|w, cx| {
        assert!(w.focused(cx).is_some_and(|f| f.is_rendered(w) && f.contains(&files.read(cx).focus, w)));
        let view = shell.read(cx).terminal().unwrap().clone();
        gpui_kit::Focusable::focus_handle(&view, cx).focus(w, cx)
    });
    draw(cx);
    cx.simulate_keystrokes("x");
    assert_eq!(term.typed(), typed + 1, "the count follows what the shell receives");
    shutdown(&store, cx)
}

#[gpui_kit::test]
fn a_narrow_dock_keeps_the_toolbar_inside(cx: &mut TestAppContext) {
    let (store, cx) = fixture(cx);
    let dock = cx.update(|w, cx| crate::sheet::root(w, cx).unwrap().read(cx).dock().cloned().unwrap());
    for edit in [
        LayoutEdit::Move {
            panel: "files".into(),
            dock: Dock::Leading,
        },
        LayoutEdit::Size {
            dock: Dock::Leading,
            size: Some(288),
        },
    ] {
        dock.update(cx, |s, cx| s.edit(edit, cx));
    }
    wait_until(cx, |cx| {
        let layout = store.read_with(cx, |s, _| s.core().settings().layout("terminal".into()));
        layout.is_some_and(|l| l.leading.size == Some(288) && l.leading.active.as_deref() == Some("files"))
    });
    crate::shot::finish_frames(cx);
    let switch = cx.update(|w, _| w.find(gpui_kit::SharedString::from(t("ui-files-follow"))).bounds());
    let label = cx.debug_bounds("files-follow").unwrap();
    assert!(label.size.width < px(60.), "the title gives way first: {label:?}");
    let path = cx.update(|w, _| w.find("files-edit-path").bounds());
    let more = cx.update(|w, _| w.find("files-more").bounds());
    assert!(path.right() <= switch.left() && switch.right() < more.left(), "{path:?} {switch:?} {more:?}");
    assert!(more.right() <= px(288.) && path.size.width >= px(24.), "{path:?} {more:?}");
    shutdown(&store, cx)
}

#[gpui_kit::test]
fn following_is_a_switch_that_asks_before_it_turns_on_for_a_silent_session(cx: &mut TestAppContext) {
    let (store, cx) = fixture(cx);
    let (files, core) = store.read_with(cx, |s, _| (s.features.files.clone(), s.core().clone()));
    let session = files.read_with(cx, |f, _| f.browser.session.clone().unwrap());
    let label = || gpui_kit::SharedString::from(t("ui-files-follow"));
    let shown = |cx: &mut VisualTestContext| {
        crate::shot::finish_frames(cx);
        cx.update(|w, _| w.find(label()).checked())
    };
    futures::executor::block_on(core.files().set_follow(false)).unwrap();
    cx.update(|w, cx| w.click(label(), cx));
    crate::shot::finish_frames(cx);
    cx.update(|w, _| assert!(w.try_find("dialog-confirm").is_some()));
    cx.update(|w, cx| w.click("dialog-cancel", cx));
    assert_eq!(shown(cx), Some(false));
    assert!(files.read_with(cx, |f, _| !f.browser.snapshot.follow));

    assert!(core.mock_feed(session, b"\x1b]7;file://host/root/app\x07".into()));
    wait_until(cx, |_| core.sessions().state().sessions[0].cwd.is_some());
    let switch = cx.update(|w, _| w.find(label()).bounds());
    for (part, on) in [(switch, true), (cx.debug_bounds("files-follow").unwrap(), false)] {
        cx.simulate_click(part.center(), gpui_kit::Modifiers::none());
        wait_until(cx, |cx| files.read_with(cx, |f, _| f.browser.snapshot.follow == on));
        assert_eq!(shown(cx), Some(on));
    }
    shutdown(&store, cx)
}
