use super::*;
use crate::{
    bridge::{draw, wait_until},
    shell::tests::{assert_static, click, open, shutdown},
};
use futures::executor::block_on;
use gpui_kit::{TestAppContext, VisualTestContext, size, test::TestWindowExt as _};
use rokan_app::backend::mock::SHOWCASE_HOSTS;
use rokan_app::{app::AppPage, backend::mock::MockScenario, hosts::Scope};

fn shown(shell: &Entity<crate::shell::Shell>, cx: &mut VisualTestContext) -> Entity<Sheet> {
    let sheet = |cx: &mut TestAppContext| shell.read_with(cx, |s, _| s.sheet.clone()?.downcast::<Sheet>().ok());
    crate::bridge::poll_until(|| {
        draw(cx);
        sheet(cx).is_some()
    });
    draw(cx);
    sheet(cx).unwrap()
}
fn fixture(cx: &mut TestAppContext, advanced: bool) -> (Entity<Store>, Entity<Sheet>, &mut VisualTestContext) {
    let (store, shell, cx) = open(cx, MockScenario::Showcase);
    cx.update(|w, cx| {
        shot::prepare(
            if advanced {
                crate::shot::ShotPage::EditorAdvanced
            } else {
                crate::shot::ShotPage::Editor
            },
            shell.clone(),
            w,
            cx,
        )
    });
    (store, shown(&shell, cx), cx)
}
#[gpui_kit::test]
fn editor_opens_from_entries(cx: &mut TestAppContext) {
    let (store, shell, cx) = open(cx, MockScenario::Showcase);
    cx.simulate_resize(size(px(1600.), px(900.)));
    let core = store.read_with(cx, |s, _| s.core().clone());
    let group = core.hosts().state().groups[0].id.clone();
    core.hosts().set_scope(Scope::Group { id: group.clone() });
    wait_until(cx, |cx| store.read_with(cx, |s, _| matches!(s.hosts().scope, Scope::Group { .. })));
    let center = cx.debug_bounds("dock-center").unwrap();
    cx.update(|w, cx| {
        let m = &store.read(cx).theme().metrics;
        let [batch, import, new] = ["overview-batch", "overview-import", "overview-new"].map(|name| w.find(name).bounds());
        assert!(batch.right() <= import.left() && import.right() <= new.left());
        let refresh = w.find("refresh-hosts").bounds();
        assert_eq!(refresh.right(), center.right() - px(m.spacing[3]));
        assert_eq!(batch.size.height, px(m.h24));
    });
    click(cx, "overview-new");
    shown(&shell, cx);
    assert_eq!(core.editor().state().group, Some(group));
    cx.simulate_keystrokes(if cfg!(target_os = "macos") { "cmd-n" } else { "ctrl-shift-n" });
    crate::bridge::poll_until(|| {
        draw(cx);
        let s = core.editor().state();
        s.open && s.group.is_none()
    });
    click(cx, "editor-cancel");
    draw(cx);
    let id = SHOWCASE_HOSTS[2].to_string();
    assert!(core.hosts().requires_edit(id.clone()));
    assert!(matches!(block_on(core.open_host(id.clone())), Ok(HostOpen::Editing)));
    shown(&shell, cx);
    assert_eq!(core.editor().state().id, Some(id));
    click(cx, "editor-cancel");
    let page = shell.update_in(cx, |s, w, cx| {
        s.show(Some(AppPage::Terminal), w, cx);
        s.terminal_page.clone()
    });
    draw(cx);
    let connection = SHOWCASE_HOSTS[4].to_string();
    page.update(cx, |p, cx| p.show_login_failure(connection.clone(), cx));
    draw(cx);
    crate::shot::tab_to(gpui_kit::SharedString::from(t("ui-host-login-edit")), cx);
    cx.simulate_keystrokes("enter");
    cx.simulate_event(gpui_kit::KeyUpEvent {
        keystroke: gpui_kit::Keystroke::parse("enter").unwrap(),
    });
    shown(&shell, cx);
    assert_eq!(core.editor().state().id, Some(connection));
    shutdown(&store, cx)
}
#[gpui_kit::test]
fn simple_fields_split_address(cx: &mut TestAppContext) {
    let (store, view, cx) = fixture(cx, false);
    view.update_in(cx, |s, w, cx| {
        s.set(Host, "ssh://a:b@host", w, cx);
        assert!(!s.flush(w, cx));
        assert_eq!(s.address_error, Some("ui-editor-address-password"));
        s.set(User, "wrong", w, cx);
        s.set(Port, "9", w, cx);
        s.set(Host, "admin@[::1]:2222", w, cx);
        assert!(s.flush(w, cx));
        let row = s.editor.state();
        assert_eq!((row.user, row.host, row.port), ("admin".into(), "::1".into(), "2222".into()));
    });
    shutdown(&store, cx)
}
#[gpui_kit::test]
fn every_page_opens_from_the_navigation(cx: &mut TestAppContext) {
    let (store, view, cx) = fixture(cx, true);
    let pages = view.read_with(cx, |s, _| {
        assert!(s.advanced);
        assert_eq!(s.section, Section::Network);
        s.editor.state().pages
    });
    for page in pages {
        let id = format!("editor-section-{:?}", page.section).to_lowercase();
        click(cx, gpui_kit::SharedString::from(id));
        assert_eq!(view.read_with(cx, |s, _| s.section), page.section);
    }
    shutdown(&store, cx)
}
#[gpui_kit::test]
fn password_buffers_masked_and_cleared(cx: &mut TestAppContext) {
    let (store, view, cx) = fixture(cx, false);
    view.update_in(cx, |s, w, cx| {
        s.pick(AuthKind::Key, w, cx);
        assert!(s.value(Password, cx).is_empty());
        let key = s.editor.state().options.keys[1].id.clone();
        s.editor.set_auth(vec![AuthChoice::Key { id: key.clone() }]);
        s.pick(AuthKind::Agent, w, cx);
        s.pick(AuthKind::Key, w, cx);
        assert_eq!(s.editor.state().auth, [AuthChoice::Key { id: key }]);
        s.pick(AuthKind::Password, w, cx);
        for i in [Password, ProxyPassword] {
            assert!(s.fields[i as usize].read(cx).presentation().is_masked());
            s.set(i, "temporary", w, cx)
        }
        s.flush(w, cx);
        for i in [Password, ProxyPassword] {
            assert!(s.value(i, cx).is_empty())
        }
    });
    shutdown(&store, cx)
}
#[gpui_kit::test]
fn discard_and_implicit_credential_clear_confirm(cx: &mut TestAppContext) {
    let (store, view, cx) = fixture(cx, false);
    let editor = view.read_with(cx, |s, _| s.editor.clone());
    cx.dispatch_action(OpenEditor::default());
    click(cx, "dialog-cancel");
    assert!(editor.state().open);
    cx.dispatch_action(OpenEditor {
        id: Some(SHOWCASE_HOSTS[4].to_string()),
        ..Default::default()
    });
    click(cx, "dialog-confirm");
    crate::bridge::poll_until(|| {
        draw(cx);
        editor.state().has_password
    });
    drop(view);
    click(cx, ("editor-mode", 0usize));
    let original_host = editor.state().host;
    let shell = cx.update(|w, cx| crate::sheet::root(w, cx).unwrap());
    let current = shown(&shell, cx);
    current.update_in(cx, |s, w, cx| s.set(Host, "moved.example", w, cx));
    click(cx, "editor-save");
    click(cx, "dialog-cancel");
    assert!(editor.state().password_cleared_on_save);
    current.update_in(cx, |s, w, cx| s.set(Host, &original_host, w, cx));
    click(cx, "editor-password-clear");
    click(cx, "editor-save");
    crate::bridge::poll_until(|| {
        draw(cx);
        !editor.state().open
    });
    shutdown(&store, cx)
}
#[gpui_kit::test]
fn a_change_from_elsewhere_survives_the_save_after_a_conflict(cx: &mut TestAppContext) {
    let (store, shell, cx) = open(cx, MockScenario::Showcase);
    let core = store.read_with(cx, |s, _| s.core().clone());
    let editor = core.editor();
    let id = SHOWCASE_HOSTS[4].to_string();
    let edit = OpenEditor {
        id: Some(id.clone()),
        ..Default::default()
    };
    cx.dispatch_action(edit);
    let view = shown(&shell, cx);
    assert!(editor.state().has_password);
    click(cx, ("editor-mode", 0usize));
    click(cx, "editor-password-clear");
    view.update_in(cx, |s, w, cx| s.set(Name, "renamed", w, cx));
    assert!(core.mock_move_host(id.clone(), "moved.example".into()));
    click(cx, "editor-save");
    wait_until(cx, |cx| view.read_with(cx, |s, _| s.pending.is_none()));
    assert!(editor.state().open && !editor.state().errors.is_empty());
    let values = view.read_with(cx, |s, cx| [Host, Name].map(|k| s.value(k, cx)));
    assert_eq!(values, ["moved.example", "renamed"]);
    click(cx, "editor-save");
    wait_until(cx, |_| !editor.state().open);
    block_on(editor.open(Some(id), None)).unwrap();
    let saved = editor.state();
    assert_eq!(
        (saved.host.as_str(), saved.name.as_str(), saved.has_password),
        ("moved.example", "renamed", true)
    );
    shutdown(&store, cx)
}
#[gpui_kit::test]
fn closing_the_window_asks_before_discarding_an_edited_connection(cx: &mut TestAppContext) {
    for hides in [true, false] {
        let (store, shell, cx) = open(cx, MockScenario::Showcase);
        let core = store.read_with(cx, |s, _| s.core().clone());
        if hides {
            core.sessions().open_local();
        }
        let windows = cx.windows().len();
        cx.dispatch_action(OpenEditor::default());
        let view = shown(&shell, cx);
        view.update_in(cx, |s, w, cx| s.set(Host, "draft.example", w, cx));
        let close = |cx: &mut VisualTestContext| {
            cx.update(|w, cx| crate::shell::close_with_tray(true, w, cx));
            draw(cx);
        };
        close(cx);
        assert!(view.read_with(cx, |s, _| matches!(s.question, Some(Question::Discard(_)))), "hides={hides}");
        click(cx, "dialog-cancel");
        cx.run_until_parked();
        assert!(cx.windows().len() == windows && core.editor().state().open);
        assert!(shell.read_with(cx, |s, _| s.sheet.is_some()));
        assert_eq!(view.read_with(cx, |s, cx| s.value(Host, cx)), "draft.example");
        close(cx);
        cx.update(|w, cx| w.click("dialog-confirm", cx));
        cx.run_until_parked();
        assert!(!core.editor().state().open);
        assert_eq!(cx.windows().len(), windows - usize::from(!hides));
        core.shutdown();
    }
}
#[gpui_kit::test]
fn renaming_a_host_keeps_a_note_with_line_breaks(cx: &mut TestAppContext) {
    let (store, shell, cx) = open(cx, MockScenario::Showcase);
    let editor = store.read_with(cx, |s, _| s.core().editor());
    let id = SHOWCASE_HOSTS[3].to_string();
    let note = "imported\r\nsecond line\tend";
    block_on(editor.open(Some(id.clone()), None)).unwrap();
    editor.set_text(Field::Notes, note.into());
    block_on(editor.save(None)).unwrap();
    cx.update(|w, cx| {
        start(
            store.clone(),
            OpenEditor {
                id: Some(id.clone()),
                ..Default::default()
            },
            None,
            w,
            cx,
        )
    });
    shown(&shell, cx).update_in(cx, |s, w, cx| s.set(Name, "renamed", w, cx));
    click(cx, "editor-save");
    wait_until(cx, |_| !editor.state().open);
    block_on(editor.open(Some(id), None)).unwrap();
    assert_eq!((editor.state().name, editor.state().notes), ("renamed".into(), note.into()));
    shutdown(&store, cx)
}
#[gpui_kit::test]
fn save_and_connect(cx: &mut TestAppContext) {
    let (store, view, cx) = fixture(cx, false);
    let core = store.read_with(cx, |s, _| s.core().clone());
    crate::shot::tab_to("editor-save-connect", cx);
    crate::shot::press("enter", cx);
    wait_until(cx, |_| !core.editor().state().open && core.state().page == AppPage::Terminal);
    assert!(view.read_with(cx, |s, cx| s.value(Password, cx).is_empty()));
    shutdown(&store, cx)
}
#[gpui_kit::test]
fn test_connection_states(cx: &mut TestAppContext) {
    let (store, view, cx) = fixture(cx, false);
    let e = view.read_with(cx, |s, _| s.editor.clone());
    let core = store.read_with(cx, |s, _| s.core().clone());
    for pass in [true, false] {
        if !pass {
            core.mock_fail_next("test_connection".into())
        }
        click(cx, "editor-test");
        wait_until(cx, |_| matches!(e.state().test, TestView::Passed { .. } | TestView::Failed { .. }));
        assert_eq!(matches!(e.state().test, TestView::Passed { .. }), pass);
        view.update_in(cx, |s, w, cx| s.fields[Name as usize].focus_handle(cx).focus(w, cx));
        cx.update(|w, cx| w.input("x", cx));
        wait_until(cx, |_| e.state().test == TestView::Idle);
    }
    shutdown(&store, cx)
}
#[gpui_kit::test]
fn a_rejected_test_reveals_its_field_once(cx: &mut TestAppContext) {
    let (store, view, cx) = fixture(cx, false);
    let core = store.read_with(cx, |s, _| s.core().clone());
    for _ in 0..2 {
        core.mock_reject_test();
        click(cx, "editor-test");
        wait_until(cx, |cx| view.read_with(cx, |s, _| s.advanced && s.section == Section::Network));
        view.update_in(cx, |s, w, cx| {
            (s.advanced, s.section) = (false, Section::Basic);
            s.set(Name, "renamed", w, cx);
            s.flush(w, cx);
        });
        draw(cx);
        assert!(!view.read_with(cx, |s, _| s.advanced), "an edit keeps the chosen mode");
    }
    shutdown(&store, cx)
}
#[gpui_kit::test]
fn host_keys_and_deployments(cx: &mut TestAppContext) {
    let (store, shell, cx) = open(cx, MockScenario::Showcase);
    cx.dispatch_action(OpenEditor {
        id: Some(SHOWCASE_HOSTS[7].to_string()),
        ..Default::default()
    });
    let view = shown(&shell, cx);
    let editor = view.read_with(cx, |s, _| s.editor.clone());
    assert_eq!(editor.state().host_keys.len(), 2);
    click(cx, "editor-section-hostkeys");
    click(cx, ("editor-hostkey-remove", 0usize));
    view.update(cx, |s, _| s.saves += 1);
    click(cx, "dialog-confirm");
    assert!(view.read_with(cx, |s, _| !s.removing && s.error.is_none()));
    assert_eq!(editor.state().host_keys.len(), 2);
    click(cx, ("editor-hostkey-remove", 0usize));
    click(cx, "dialog-confirm");
    wait_until(cx, |_| editor.state().host_keys.len() == 1);
    click(cx, "editor-section-deployments");
    assert_eq!(editor.state().deployments.len(), 1);
    let id = SHOWCASE_HOSTS[6].to_string();
    cx.dispatch_action(OpenEditor {
        id: Some(id.clone()),
        ..Default::default()
    });
    crate::bridge::poll_until(|| {
        draw(cx);
        editor.state().id.as_ref() == Some(&id)
    });
    drop(view);
    let view = shown(&shell, cx);
    click(cx, "editor-section-deployments");
    assert_eq!(editor.state().deployments[0].status.action, Some(DeploymentAction::Resume));
    click(cx, ("editor-deploy", 0usize));
    wait_until(cx, |cx| view.read_with(cx, |s, _| !s.deploying));
    assert_ne!(editor.state().deployments[0].status.action, Some(DeploymentAction::Resume));
    assert_eq!(editor.state().deployments[0].status.revoke_action, Some(RevokeAction::Revoke));
    click(cx, ("editor-revoke", 0usize));
    click(cx, "dialog-cancel");
    wait_until(cx, |cx| view.read_with(cx, |s, _| !s.deploying));
    assert_eq!(editor.state().deployments[0].status.revoke_action, Some(RevokeAction::Revoke));
    shutdown(&store, cx)
}
#[gpui_kit::test]
fn editor_forwards_section_uses_sheet(cx: &mut TestAppContext) {
    let (store, shell, cx) = open(cx, MockScenario::Showcase);
    let core = store.read_with(cx, |s, _| s.core().clone());
    let id = SHOWCASE_HOSTS[0].to_string();
    cx.dispatch_action(OpenEditor {
        id: Some(id.clone()),
        ..Default::default()
    });
    let view = shown(&shell, cx);
    click(cx, "editor-section-forwards");
    let rows = core.forwards().rows_for(id.clone());
    assert_eq!(rows.len(), 2);
    click(cx, gpui_kit::SharedString::from(format!("{} · {}", t("ui-forward-auto-start"), rows[0].name)));
    wait_until(cx, |_| core.forwards().rows_for(id.clone())[0].auto_start != rows[0].auto_start);
    click(cx, ("editor-forward-edit", 0usize));
    assert_eq!(core.forwards().presentation().editing.unwrap().id.as_ref(), Some(&rows[0].id));
    click(cx, "forward-cancel");
    draw(cx);
    assert!(view.read_with(cx, |s, _| s.nested.is_none()));
    click(cx, "editor-forward-add");
    let edit = core.forwards().presentation().editing.unwrap();
    assert!(edit.locked_host);
    assert_eq!(Some(edit.input.connection), core.editor().state().id);
    click(cx, "forward-cancel");
    draw(cx);
    assert!(core.forwards().presentation().editing.is_none());
    assert!(view.read_with(cx, |s, _| s.editor.state().open));
    shutdown(&store, cx)
}
#[gpui_kit::test]
fn approve_move_gate(cx: &mut TestAppContext) {
    let (store, view, cx) = fixture(cx, true);
    let core = store.read_with(cx, |s, _| s.core().clone());
    let id = core.editor().state().id.unwrap();
    let group = rokan_app::backend::mock::SHOWCASE_PRODUCTION.to_string();
    let saved = || core.hosts().command_targets().into_iter().find(|h| h.id == id).unwrap().group;
    let before = saved();
    assert_ne!(before.as_ref(), Some(&group));
    view.update_in(cx, |s, w, cx| {
        s.editor.set_text(Field::Group, group.clone());
        s.save(false, w, cx)
    });
    wait_until(cx, |cx| store.read_with(cx, |s, cx| s.features.ai.read(cx).asking()));
    click(cx, "dialog-cancel");
    wait_until(cx, |cx| view.read_with(cx, |s, _| s.pending.is_none()));
    assert_eq!(saved(), before);
    assert!(core.editor().state().open);
    assert_eq!(core.editor().state().group, Some(group));
    shutdown(&store, cx)
}
#[gpui_kit::test]
fn chips_and_ordered_list_keys(cx: &mut TestAppContext) {
    let (store, view, cx) = fixture(cx, false);
    let e = view.read_with(cx, |s, _| s.editor.clone());
    click(cx, ("editor-mode", 1usize));
    view.update_in(cx, |s, w, cx| s.fields[Tags as usize].focus_handle(cx).focus(w, cx));
    cx.update(|w, cx| w.input("a, beta", cx));
    cx.simulate_keystrokes("enter");
    assert_eq!(e.state().tags, ["a", "beta"]);
    cx.simulate_keystrokes("backspace");
    assert_eq!(e.state().tags, ["a"]);
    e.set_auth(vec![AuthChoice::Agent, AuthChoice::Password]);
    click(cx, "editor-section-auth");
    click(cx, ("editor-auth-down", 0usize));
    assert_eq!(e.state().auth[0], AuthChoice::Password);
    shutdown(&store, cx)
}
#[gpui_kit::test]
fn editor_close_on_lock(cx: &mut TestAppContext) {
    let (store, shell, cx) = open(cx, MockScenario::Showcase);
    let core = store.read_with(cx, |s, _| s.core().clone());
    block_on(core.set_password(None, "temporary-password".into())).unwrap();
    cx.update(|w, cx| shot::prepare(crate::shot::ShotPage::Editor, shell.clone(), w, cx));
    let password = shown(&shell, cx).read_with(cx, |s, _| s.fields[Password as usize].clone());
    assert!(!cx.read(|cx| ui::input_value(&password, cx).is_empty()));
    block_on(core.lock());
    wait_until(cx, |cx| shell.read_with(cx, |s, _| s.sheet.is_none()));
    assert!(cx.read(|cx| ui::input_value(&password, cx).is_empty()));
    assert!(!core.editor().state().open);
    shutdown(&store, cx)
}
#[gpui_kit::test]
fn editor_exit_removes_only_itself(cx: &mut TestAppContext) {
    let (store, shell, cx) = open(cx, MockScenario::Showcase);
    cx.update(|w, cx| shot::prepare(crate::shot::ShotPage::Editor, shell.clone(), w, cx));
    let editor = shown(&shell, cx);
    let above = cx.update(|w, cx| {
        let view: gpui_kit::AnyView = cx.new(|_| gpui_kit::Empty).into();
        assert!(crate::sheet::push(view.clone(), w, cx));
        view.entity_id()
    });
    editor.update(cx, |s, cx| {
        s.life.close(cx);
    });
    crate::shot::finish_frames(cx);
    shell.read_with(cx, |s, _| {
        assert_eq!(s.sheet.as_ref().map(|v| v.entity_id()), Some(above));
        assert!(s.underlays.is_empty());
    });
    shutdown(&store, cx)
}
#[gpui_kit::test]
fn editor_reopens_after_its_exit_with_nothing_else_holding_it(cx: &mut TestAppContext) {
    let (store, shell, cx) = open(cx, MockScenario::Showcase);
    let core = store.read_with(cx, |s, _| s.core().clone());
    cx.dispatch_action(OpenEditor::default());
    let first = shown(&shell, cx).downgrade();
    let id = SHOWCASE_HOSTS[4].to_string();
    cx.dispatch_action(OpenEditor {
        id: Some(id.clone()),
        ..Default::default()
    });
    crate::shot::finish_frames(cx);
    assert!(first.upgrade().is_none());
    shown(&shell, cx);
    assert_eq!(core.editor().state().id, Some(id));
    shutdown(&store, cx)
}
#[gpui_kit::test]
fn editor_sheet_static_no_frames(cx: &mut TestAppContext) {
    let (store, _, cx) = fixture(cx, true);
    crate::shot::wait_ready(cx);
    assert_static(cx);
    shutdown(&store, cx)
}

#[gpui_kit::test]
fn editor_header_and_form_layout(cx: &mut TestAppContext) {
    for advanced in [false, true] {
        let (store, sheet, cx) = fixture(cx, advanced);
        cx.executor().advance_clock(std::time::Duration::from_secs(1));
        draw(cx);
        let bounds = cx.debug_bounds("sheet-editor").unwrap();
        cx.update(|w, cx| {
            let m = &store.read(cx).theme().metrics;
            let close = w.find("editor-close").bounds();
            let mode = w.find(("editor-mode", 1usize)).bounds();
            assert_eq!(bounds.right() - close.center().x, px(m.h20));
            if !advanced {
                let password = sheet.read(cx).fields[Password as usize].read(cx);
                assert_eq!(password.line_height(), Some(px(m.h24)));
                assert_eq!(bounds.size.height, px(529.));
            }
            assert!((bounds.right() - mode.right() - px(m.h40)).abs() <= px(m.spacing[0]));
        });
        shutdown(&store, cx);
    }
}

#[gpui_kit::test]
fn sidebar_host_menu_opens_edit_and_duplicate(cx: &mut TestAppContext) {
    for (action, editing) in [("ui-host-action-edit", true), ("ui-host-action-duplicate", false)] {
        let (store, shell, cx) = open(cx, MockScenario::Overview);
        cx.update(|w, cx| crate::shot::prepare(crate::shot::ShotPage::SidebarHostMenu, shell.clone(), w, cx));
        crate::bridge::poll_until(|| {
            cx.executor().advance_clock(std::time::Duration::from_millis(16));
            draw(cx);
            cx.debug_bounds("host-menu").is_some()
        });
        cx.executor().advance_clock(std::time::Duration::from_secs(1));
        draw(cx);
        click(cx, action);
        let state = shown(&shell, cx).read_with(cx, |s, _| s.editor.state());
        assert_eq!(state.id.is_some(), editing);
        assert!(!state.host.is_empty());
        shutdown(&store, cx);
    }
}
#[gpui_kit::test]
fn small_window_reveals_the_port_right_of_the_address(cx: &mut TestAppContext) {
    use gpui_kit::test::TestQueryExt;
    let (store, shell, cx) = open(cx, MockScenario::Showcase);
    cx.simulate_resize(gpui_kit::size(px(960.), px(600.)));
    let core = store.read_with(cx, |s, _| s.core().clone());
    block_on(core.settings().set_ui_scale(150)).unwrap();
    wait_until(cx, |cx| store.read_with(cx, |s, _| s.theme().metrics.scale == 1.5));
    cx.update(|w, cx| super::open(&OpenEditor::default(), w, cx));
    let view = shown(&shell, cx);
    view.update_in(cx, |s, w, cx| {
        s.advanced = true;
        s.section = Section::Basic;
        s.fields[Host as usize].focus_handle(cx).focus(w, cx)
    });
    crate::shot::finish_frames(cx);
    cx.update(|w, cx| w.press("tab", cx));
    crate::shot::finish_frames(cx);
    cx.update(|w, _| {
        let port = w.find_by_label(&t("ui-editor-port"));
        assert_eq!(port.focused(), Some(true));
        let port = port.bounds();
        assert!(port.left() >= px(0.) && port.right() <= px(960.), "{port:?}");
    });
    let title = store.read_with(cx, |s, _| px(s.theme().metrics.h44));
    let sheet = cx.debug_bounds("sheet-editor").unwrap();
    assert!(sheet.top() >= title && sheet.bottom() <= px(600.), "{:?}", sheet.size);
    shutdown(&store, cx)
}
