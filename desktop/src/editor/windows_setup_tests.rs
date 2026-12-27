use super::{windows_setup::Setup, *};
use crate::{
    bridge::{draw, wait_until},
    shell::{
        Shell,
        tests::{click, open, shutdown},
    },
    shortcuts::OpenEditor,
    shot::{ShotPage, finish_frames, settles},
};
use gpui_kit::{
    SharedString, TestAppContext, VisualTestContext,
    test::{TestQueryExt as _, TestWindowExt as _},
};
use rokan_app::{
    ai::{DesktopTier, Scope, Tier},
    app::AppPage,
    backend::mock::{MockScenario, SHOWCASE_HOSTS},
    hosts::HostStatus,
    windows_setup::{SetupError, SetupField, SetupSource},
};

const LINE: &str = "li@192.168.1.40:22 SHA256:TlXanakcMvRniYeplmhLLJ1G0MTb9X2BEPF4izNYqkA";

fn sheet(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Entity<Setup> {
    let find = |cx: &mut TestAppContext| shell.read_with(cx, |s, _| s.sheet.clone()?.downcast::<Setup>().ok());
    settles(cx, |cx| find(cx).is_some());
    find(cx).unwrap()
}

fn fixture(cx: &mut TestAppContext, page: ShotPage) -> (Entity<Store>, Entity<Setup>, &mut VisualTestContext) {
    let (store, shell, cx) = open(cx, MockScenario::Showcase);
    cx.update(|w, cx| {
        w.activate_window();
        shot::prepare(page, shell.clone(), w, cx)
    });
    let view = sheet(&shell, cx);
    (store, view, cx)
}

fn label(key: &str) -> SharedString {
    t(key).into()
}

#[gpui_kit::test]
fn the_entry_is_only_in_new_connections(cx: &mut TestAppContext) {
    let (store, shell, cx) = open(cx, MockScenario::Showcase);
    let core = store.read_with(cx, |s, _| s.core().clone());
    let shown = |cx: &mut VisualTestContext| settles(cx, |cx| shell.read_with(cx, |s, _| s.sheet.is_some()));
    let entry = |cx: &mut VisualTestContext| cx.update(|w, _| w.try_find("win-setup-entry").is_some());
    cx.dispatch_action(OpenEditor {
        id: Some(SHOWCASE_HOSTS[4].to_string()),
        ..Default::default()
    });
    shown(cx);
    assert!(!entry(cx));
    let group = core.hosts().state().groups[0].id.clone();
    cx.dispatch_action(OpenEditor {
        group: Some(group.clone()),
        ..Default::default()
    });
    settles(cx, entry);
    cx.update(|w, cx| w.input("li", cx));
    draw(cx);
    click(cx, "win-setup-entry");
    click(cx, "dialog-cancel");
    assert!(core.editor().state().open && !core.windows_setup().state().open);
    click(cx, "win-setup-entry");
    click(cx, "dialog-confirm");
    sheet(&shell, cx);
    assert!(!core.editor().state().open);
    assert_eq!(core.windows_setup().state().group, Some(group));
    shutdown(&store, cx)
}

#[gpui_kit::test]
fn the_entry_has_room_in_every_language(cx: &mut TestAppContext) {
    use rokan_app::i18n::LanguageChoice::Tag;
    if crate::shot::check_output(&[]) {
        return;
    }
    let (store, _, cx) = open(cx, MockScenario::Showcase);
    let settings = store.read_with(cx, |s, _| s.core().settings());
    let inset = store.read_with(cx, |s, _| px(s.theme().metrics.spacing[2]));
    cx.dispatch_action(OpenEditor::default());
    settles(cx, |cx| cx.update(|w, _| w.try_find("win-setup-entry").is_some()));
    for tag in ["zh-Hans", "en", "ja", "ko", "ru"] {
        futures::executor::block_on(settings.set_language(Tag { tag: tag.into() })).unwrap();
        finish_frames(cx);
        let widths = [0usize, 1].map(|mode| {
            click(cx, ("editor-mode", mode));
            finish_frames(cx);
            let sheet = cx.debug_bounds("sheet-editor").unwrap();
            let [entry, test, save] = cx.update(|w, _| ["win-setup-entry", "editor-test", "editor-save-connect"].map(|id| w.find(id).bounds()));
            if mode == 0 {
                assert!(entry.bottom() <= test.top() && entry.top() > sheet.top(), "{tag}: {entry:?} {test:?}");
                assert_eq!(entry.left() + inset, test.left(), "{tag}: the icon is in line with the buttons");
            } else {
                assert!(entry.right() < test.left() && entry.center().y == test.center().y, "{tag}: {entry:?} {test:?}");
            }
            assert!(
                entry.right() < sheet.right() && save.right() < sheet.right() && save.bottom() < sheet.bottom(),
                "{tag} {mode}"
            );
            entry.size.width
        });
        assert_eq!(widths[0], widths[1], "{tag}: the text is not cut");
    }
    shutdown(&store, cx)
}

#[gpui_kit::test]
fn reopening_shows_the_same_command(cx: &mut TestAppContext) {
    let (store, view, cx) = fixture(cx, ShotPage::WinSetupFilled);
    let setup = view.read_with(cx, |s, _| s.setup.clone());
    let command = setup.state().command;
    assert!(cx.update(|w, _| w.find("win-setup-copy").focused()) == Some(true));
    click(cx, "win-setup-copy");
    assert_eq!(cx.read_from_clipboard().and_then(|item| item.text()), Some(command.clone()));
    drop(view);
    click(cx, "win-setup-cancel");
    finish_frames(cx);
    assert!(cx.debug_bounds("sheet-windows-setup").is_none());
    let shell = cx.update(|w, cx| {
        let shell = crate::sheet::root(w, cx).unwrap();
        shot::prepare(ShotPage::WinSetup, shell.clone(), w, cx);
        shell
    });
    sheet(&shell, cx);
    let state = setup.state();
    assert_eq!((state.command, state.info.as_str()), (command, ""));
    shutdown(&store, cx)
}

#[gpui_kit::test]
fn pasted_lines_keep_their_breaks(cx: &mut TestAppContext) {
    let (store, view, cx) = fixture(cx, ShotPage::WinSetup);
    let (setup, info) = view.read_with(cx, |s, _| (s.setup.clone(), s.info.clone()));
    info.update_in(cx, |i, w, cx| i.focus_handle(cx).focus(w, cx));
    let paste = if cfg!(target_os = "macos") { "cmd-v" } else { "ctrl-v" };
    for (text, kept, name) in [
        ("li@192.168.1.40\nrest\nmore", "li@192.168.1.40\nrest\nmore", ""),
        (&format!("Ready:\n\n{LINE}\nPS C:\\>"), LINE, "192.168.1.40"),
    ] {
        info.update_in(cx, |i, w, cx| i.select_all(w, cx));
        cx.update(|_, cx| ui::clipboard::copy(text.into(), cx));
        cx.simulate_keystrokes(paste);
        finish_frames(cx);
        let state = setup.state();
        assert_eq!((state.info.as_str(), state.name.as_str()), (kept, name));
        assert_eq!(cx.read(|cx| ui::input_value(&info, cx)), kept);
        assert_eq!(view.read_with(cx, |s, cx| ui::input_value(&s.name, cx)), name);
    }
    shutdown(&store, cx)
}

#[gpui_kit::test]
fn errors_stand_under_their_field(cx: &mut TestAppContext) {
    let (store, view, cx) = fixture(cx, ShotPage::WinSetup);
    let core = store.read_with(cx, |s, _| s.core().clone());
    let setup = core.windows_setup();
    let info = view.read_with(cx, |s, _| s.info.clone());
    let below = |field: &'static str, text: &'static str, cx: &mut VisualTestContext| {
        settles(cx, |cx| cx.debug_bounds(text).is_some());
        let (field, text) = (cx.debug_bounds(field).unwrap(), cx.debug_bounds(text).unwrap());
        assert!(text.top() >= field.top() && text.left() >= field.left() && text.right() <= field.right() + px(1.));
    };
    click(cx, "win-setup-save");
    below("win-setup-info", "win-setup-error", cx);
    assert!(info.update_in(cx, |i, w, cx| i.focus_handle(cx).is_focused(w)));
    assert!(cx.debug_bounds("win-setup-paste-hint").is_none());
    setup.set_info(LINE.into());
    settles(cx, |cx| cx.debug_bounds("win-setup-error").is_none());
    core.mock_fail_next("test_connection".into());
    click(cx, "win-setup-save-connect");
    settles(cx, |cx| cx.debug_bounds("win-setup-error").is_some());
    assert!(matches!(
        setup.state().error,
        Some(SetupError {
            field: SetupField::Connection,
            ..
        })
    ));
    assert!(info.update_in(cx, |i, w, cx| i.focus_handle(cx).is_focused(w)));
    view.update_in(cx, |s, w, cx| s.port.focus_handle(cx).focus(w, cx));
    cx.update(|w, cx| w.input("x", cx));
    below("win-setup-port", "field-error", cx);
    shutdown(&store, cx)
}

#[gpui_kit::test]
fn any_address_shows_the_warning(cx: &mut TestAppContext) {
    let (store, view, cx) = fixture(cx, ShotPage::WinSetup);
    let setup = view.read_with(cx, |s, _| s.setup.clone());
    let command = setup.state().command;
    assert!(cx.debug_bounds("win-setup-any-warning").is_none());
    click(cx, label("win-setup-source"));
    finish_frames(cx);
    let any = cx.update(|w, _| w.find_by_label(&t("win-setup-source-any")).bounds().center());
    cx.simulate_click(any, Default::default());
    finish_frames(cx);
    settles(cx, |cx| cx.debug_bounds("win-setup-any-warning").is_some());
    let state = setup.state();
    assert_eq!(state.source, SetupSource::Any);
    assert_ne!(state.command, command);
    shutdown(&store, cx)
}

#[gpui_kit::test]
fn busy_locks_the_form(cx: &mut TestAppContext) {
    let (store, view, cx) = fixture(cx, ShotPage::WinSetupFilled);
    let core = store.read_with(cx, |s, _| s.core().clone());
    assert!(core.mock_hold("test_connection".into()));
    click(cx, "win-setup-save-connect");
    settles(cx, |cx| cx.debug_bounds("win-setup-busy").is_some());
    view.read_with(cx, |s, cx| {
        assert!(!s.port.read(cx).is_editable() && !s.name.read(cx).is_editable() && !s.info.read(cx).is_editable())
    });
    let agent = core.windows_setup().state().install_agent;
    for id in [
        label("win-setup-agent"),
        label("ui-editor-group"),
        "win-setup-save".into(),
        "win-setup-save-connect".into(),
    ] {
        click(cx, id);
    }
    assert_eq!(core.windows_setup().state().install_agent, agent);
    assert_eq!(core.mock_calls("test_connection".into()), 1);
    drop(view);
    click(cx, "win-setup-cancel");
    finish_frames(cx);
    assert!(cx.debug_bounds("sheet-windows-setup").is_none() && !core.windows_setup().state().open);
    core.mock_release("test_connection".into());
    finish_frames(cx);
    assert_eq!(core.mock_calls("save_connection".into()), 0);
    shutdown(&store, cx)
}

#[gpui_kit::test]
fn trials_that_fail_name_the_reason(cx: &mut TestAppContext) {
    for (page, text) in [
        (
            ShotPage::WinSetupUnreachable,
            rokan_app::i18n::label_args("win-setup-unreachable".into(), [("address".into(), "192.168.1.40:22".into())].into()),
        ),
        (ShotPage::WinSetupMismatch, t("win-setup-key-mismatch")),
    ] {
        let (store, view, cx) = fixture(cx, page);
        settles(cx, |cx| cx.debug_bounds("win-setup-error").is_some());
        assert_eq!(view.read_with(cx, |s, _| s.setup.state().error.unwrap().text), text);
        drop(view);
        shutdown(&store, cx)
    }
}

#[gpui_kit::test]
fn saving_and_connecting_opens_a_terminal(cx: &mut TestAppContext) {
    let (store, view, cx) = fixture(cx, ShotPage::WinSetupFilled);
    let core = store.read_with(cx, |s, _| s.core().clone());
    view.update_in(cx, |s, w, cx| s.name.focus_handle(cx).focus(w, cx));
    drop(view);
    crate::shot::press("enter", cx);
    wait_until(cx, |_| core.state().page == AppPage::Terminal);
    settles(cx, |cx| cx.debug_bounds("sheet-windows-setup").is_none());
    let selected = core.hosts().state().selected.unwrap();
    assert_eq!(selected.name, "office-pc");
    wait_until(cx, |_| {
        matches!(core.hosts().row(selected.id.clone()).unwrap().status, HostStatus::Connected { .. })
    });
    shutdown(&store, cx)
}

#[gpui_kit::test]
fn enter_on_the_close_button_saves_nothing(cx: &mut TestAppContext) {
    let (store, view, cx) = fixture(cx, ShotPage::WinSetupFilled);
    let core = store.read_with(cx, |s, _| s.core().clone());
    drop(view);
    crate::shot::tab_to("win-setup-close", cx);
    crate::shot::press("enter", cx);
    settles(cx, |cx| cx.debug_bounds("sheet-windows-setup").is_none());
    assert_eq!(core.mock_calls("save_connection".into()), 0);
    shutdown(&store, cx)
}

#[gpui_kit::test]
fn a_group_that_a_key_covers_is_asked_about(cx: &mut TestAppContext) {
    let (store, view, cx) = fixture(cx, ShotPage::WinSetupFilled);
    let core = store.read_with(cx, |s, _| s.core().clone());
    let group = rokan_app::backend::mock::SHOWCASE_PRODUCTION.to_string();
    core.windows_setup().set_group(Some(group.clone()));
    let asked = |key: &'static str| {
        let store = store.clone();
        move |cx: &mut TestAppContext| store.read_with(cx, |s, cx| s.features.ai.read(cx).asks_about(key))
    };
    let saves = || core.mock_calls("save_connection".into());
    click(cx, "win-setup-save");
    wait_until(cx, asked("Codex"));
    click(cx, "dialog-cancel");
    wait_until(cx, |cx| view.read_with(cx, |s, _| s.pending.is_none()));
    assert_eq!((saves(), core.windows_setup().state().open), (0, true));
    click(cx, "win-setup-save");
    wait_until(cx, asked("Codex"));
    let scope = Scope::Groups { ids: vec![group] };
    let ai = core.ai();
    futures::executor::block_on(ai.create_key("Newcomer".into(), Tier::ReadOnly, DesktopTier::None, scope, None, vec![])).unwrap();
    click(cx, "dialog-confirm");
    wait_until(cx, asked("Newcomer"));
    assert_eq!(saves(), 0);
    click(cx, "dialog-confirm");
    drop(view);
    wait_until(cx, |_| !core.windows_setup().state().open);
    assert_eq!(saves(), 1);
    shutdown(&store, cx)
}
