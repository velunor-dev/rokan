use super::*;
use crate::{
    bridge::{draw, wait_until},
    shell::tests::{open, shutdown},
};
use gpui_kit::{
    TestAppContext, VisualTestContext,
    test::{TestQueryExt, TestWindowExt},
};
use rokan_app::{
    app::{BootScreen, RestoreStep},
    backend::mock::{MockScenario, mock_backup},
};

fn stage(cx: &mut VisualTestContext, store: &Entity<Store>, other: bool) {
    let core = store.read_with(cx, |s, _| s.core().clone());
    let sample = mock_backup(other);
    let path = std::env::temp_dir().join(format!("w3-{:?}-{}.rokanbackup", std::thread::current().id(), std::process::id()));
    std::fs::write(&path, sample.bytes).unwrap();
    core.inspect_file(core.begin_pick().unwrap(), path.to_str().unwrap().into());
    wait_until(cx, |cx| {
        store.read_with(cx, |s, _| {
            matches!(s.restore.step, Some(RestoreStep::Password | RestoreStep::Words | RestoreStep::Confirm { .. }))
        })
    });
    draw(cx);
    let entry = match core.restore_state().step {
        Some(RestoreStep::Words) if other => Some(("ui-lock-recovery-words", sample.words)),
        Some(RestoreStep::Password) if !other => Some(("ui-lock-password", "temporary-password".into())),
        Some(RestoreStep::Confirm { .. }) if !other && !core.state().lock.password => None,
        _ => panic!("unexpected restore step"),
    };
    if let Some((label, value)) = entry {
        let input = cx.update(|w, _| w.find_by_label(&t(label)).bounds().center());
        cx.simulate_click(input, gpui_kit::Modifiers::none());
        cx.update(|w, cx| w.input(&value, cx));
        draw(cx);
        cx.update(|w, cx| w.click("restore-submit", cx));
    }
    wait_until(cx, |cx| store.read_with(cx, |s, _| matches!(s.restore.step, Some(RestoreStep::Confirm { .. }))));
    draw(cx);
    cx.update(|w, cx| w.click("dialog-confirm", cx));
    wait_until(cx, |cx| store.read_with(cx, |s, _| s.boot().screen == BootScreen::RestorePending));
    std::fs::remove_file(path).unwrap();
    draw(cx);
}
#[gpui_kit::test]
fn restore_flow_steps(cx: &mut TestAppContext) {
    let (store, _, cx) = open(cx, MockScenario::Showcase);
    let core = store.read_with(cx, |s, _| s.core().clone());
    futures::executor::block_on(core.set_password(None, "temporary-password".into())).unwrap();
    for other in [false, true] {
        stage(cx, &store, other);
        core.cancel_pending();
        wait_until(cx, |cx| store.read_with(cx, |s, _| s.boot().screen == BootScreen::Shell));
    }
    shutdown(&store, cx)
}
#[gpui_kit::test]
fn the_restore_method_is_fixed_during_a_request(cx: &mut TestAppContext) {
    let (store, _, cx) = open(cx, MockScenario::Showcase);
    for busy in [true, false] {
        store.update(cx, |s, cx| {
            s.restore.step = Some(RestoreStep::Words);
            s.restore.cloud_backup = Some(rokan_app::cloud::CloudBackup {
                id: "one".into(),
                created: 1,
                device: "Other".into(),
                size: 1,
                needs_old_words: true,
            });
            s.restore.busy = busy;
            cx.notify()
        });
        draw(cx);
        cx.update(|w, cx| {
            for i in 0..2usize {
                assert_eq!(w.find(("restore-method", i)).disabled() == Some(true), busy);
            }
            assert_eq!(w.find("restore-submit").disabled(), Some(true));
            w.input("typed", cx);
        });
    }
    draw(cx);
    cx.update(|w, _| assert_ne!(w.find("restore-submit").disabled(), Some(true)));
    shutdown(&store, cx)
}
#[gpui_kit::test]
fn pending_page_cancel_and_quit(cx: &mut TestAppContext) {
    let (store, shell, cx) = crate::shell::tests::live(cx);
    stage(cx, &store, false);
    cx.update(|w, cx| w.click("pending-quit", cx));
    assert!(shell.read_with(cx, |s, _| s.quit.is_some()));
    crate::shell::tests::click(cx, "dialog-cancel");
    crate::shot::finish_frames(cx);
    for busy in [true, false] {
        store.update(cx, |s, cx| {
            s.restore.busy = busy;
            cx.notify()
        });
        draw(cx);
        cx.update(|w, _| assert_eq!(w.find("pending-quit").disabled() == Some(true), busy));
    }
    cx.update(|w, cx| w.click("pending-cancel", cx));
    wait_until(cx, |cx| store.read_with(cx, |s, _| !s.boot().restore_pending));
    shutdown(&store, cx)
}
#[gpui_kit::test]
fn welcome_and_boot_restore_buttons(cx: &mut TestAppContext) {
    for (scenario, id) in [
        (MockScenario::Populated { connections: 0, groups: 0 }, "overview-restore"),
        (MockScenario::FirstRun, "welcome-restore"),
        (MockScenario::RootMissing, "boot-restore"),
    ] {
        let (store, _, cx) = open(cx, scenario);
        let welcome = (id == "welcome-restore").then(|| cx.debug_bounds("welcome").unwrap());
        cx.update(|w, cx| {
            let restore = w.find(id).bounds();
            if id == "overview-restore" {
                let new = w.find("overview-new").bounds();
                let import = w.find("overview-import").bounds();
                assert!(new.right() < import.left() && import.bottom() < restore.top());
            }
            if let Some(content) = welcome {
                assert_eq!(restore.left(), content.left());
                assert_eq!(w.find("welcome-continue").bounds().right(), content.right());
            }
            w.click("cloud-restore-open", cx)
        });
        wait_until(cx, |cx| store.read_with(cx, |s, _| s.core().cloud().snapshot().restore_after_login));
        shutdown(&store, cx);
    }
}
#[gpui_kit::test]
fn export_sheet_motion_follows_tokens(cx: &mut TestAppContext) {
    let (store, _, cx) = open(cx, MockScenario::Showcase);
    cx.update(|w, _| w.activate_window());
    draw(cx);
    let motion = store.read_with(cx, |s, _| s.theme().motion);
    cx.update(|w, cx| export::present(store.clone(), w, cx));
    draw(cx);
    ui::assert_motion_timing(cx, "form-dialog", motion, |cx| {
        cx.update(|w, cx| w.click("export-cancel", cx));
        draw(cx)
    });
    shutdown(&store, cx)
}
#[gpui_kit::test]
fn backup_error_close_plays_the_exit(cx: &mut TestAppContext) {
    let (store, shell, cx) = open(cx, MockScenario::Showcase);
    shell.update(cx, |s, cx| {
        s.backup_error = Some(("failed".into(), Default::default()));
        cx.notify()
    });
    draw(cx);
    ui::assert_exit_plays(
        cx,
        |cx| shell.read_with(cx, |s, _| s.backup_error.is_some()),
        |cx| cx.update(|w, cx| w.click("backup-error-close", cx)),
    );
    shutdown(&store, cx);
}

#[gpui_kit::test]
fn a_restore_with_a_new_key_asks_for_a_password_here(cx: &mut TestAppContext) {
    let (store, _, cx) = open(cx, MockScenario::Showcase);
    let core = store.read_with(cx, |s, _| s.core().clone());
    core.mock_password_only();
    futures::executor::block_on(core.set_password(None, "temporary-password".into())).unwrap();
    wait_until(cx, |cx| store.read_with(cx, |s, _| s.boot().lock.password_only));
    for same_root in [true, false] {
        store.update(cx, |s, cx| {
            s.restore.step = Some(RestoreStep::Confirm {
                created: "now".into(),
                same_root,
                replaces_data: true,
            });
            cx.notify()
        });
        draw(cx);
        cx.update(|w, _| assert_eq!(w.find("dialog-confirm").disabled() == Some(true), !same_root));
    }
    for label in ["ui-lock-new-password", "ui-lock-repeat-password"] {
        cx.update(|w, _| assert_eq!(w.find("dialog-confirm").disabled(), Some(true)));
        let input = cx.update(|w, _| w.find_by_label(&t(label)).bounds().center());
        cx.simulate_click(input, gpui_kit::Modifiers::none());
        cx.update(|w, cx| w.input("new", cx));
        draw(cx);
    }
    cx.update(|w, _| assert_ne!(w.find("dialog-confirm").disabled(), Some(true)));
    shutdown(&store, cx)
}
