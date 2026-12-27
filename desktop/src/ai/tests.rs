//! Buttons follow the store's copy of the model state, which trails the model by a notification, so a test waits on
//! that copy before it clicks.
use super::*;
use crate::{
    bridge::{draw, poll_until, wait_until},
    shell::{
        Shell,
        tests::{assert_static, click, open, shutdown},
    },
    shot::ShotPage,
};
use futures::executor::block_on;
use gpui_kit::{
    TestAppContext, VisualTestContext,
    test::{TestQueryExt as _, TestWindowExt as _},
};
use rokan_app::backend::mock::{MockScenario, SHOWCASE_PRODUCTION};

fn edit_key(store: &Entity<Store>, change: impl FnOnce(&mut KeyRow), cx: &mut VisualTestContext) {
    let mut key = store.read_with(cx, |s, cx| s.features.ai.read(cx).catalog.keys[0].clone());
    change(&mut key);
    cx.update(|w, cx| sheets::edit(store.clone(), Some(key), w, cx))
}
fn fixture(cx: &mut TestAppContext, page: ShotPage) -> (Entity<Store>, Entity<Shell>, Arc<AiModel>, &mut VisualTestContext) {
    let (store, shell, cx) = open(cx, MockScenario::Showcase);
    let model = store.read_with(cx, |s, _| s.core().ai());
    cx.update(|w, cx| shot::prepare(page, shell.clone(), w, cx));
    wait_until(cx, |cx| store.read_with(cx, |s, cx| s.features.ai.read(cx).catalog.keys.len() >= 4));
    draw(cx);
    (store, shell, model, cx)
}
fn shown(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Entity<sheets::Sheet> {
    let view = |cx: &mut TestAppContext| shell.read_with(cx, |s, _| s.sheet.clone()?.downcast::<sheets::Sheet>().ok());
    poll_until(|| {
        cx.executor().advance_clock(std::time::Duration::from_millis(16));
        draw(cx);
        view(cx).is_some()
    });
    view(cx).unwrap()
}
fn asking(store: &Entity<Store>, cx: &mut VisualTestContext) {
    wait_until(cx, |cx| store.read_with(cx, |s, cx| s.features.ai.read(cx).question.is_some()));
    draw(cx)
}
#[gpui_kit::test]
fn ai_sections_and_panels(cx: &mut TestAppContext) {
    let (store, _, ai, cx) = fixture(cx, ShotPage::AiKeys);
    for (n, sec) in [AiSection::Secrets, AiSection::Calls, AiSection::Clients, AiSection::Keys]
        .into_iter()
        .enumerate()
    {
        click(cx, ("ai-section", (n + 1) % 4));
        wait_until(cx, |cx| store.read_with(cx, |s, cx| s.features.ai.read(cx).state.section == sec));
        assert_eq!(store.read_with(cx, detail), matches!(sec, AiSection::Keys | AiSection::Secrets));
        assert!(ai.state().section == sec)
    }
    shutdown(&store, cx)
}
#[gpui_kit::test]
fn key_form_scope_tier_expiry_and_created_sheet(cx: &mut TestAppContext) {
    let (store, shell, ai, cx) = fixture(cx, ShotPage::AiKeys);
    let core = store.read_with(cx, |s, _| s.core().clone());
    block_on(core.set_password(None, "temporary-password".into())).unwrap();
    click(cx, "ai-new");
    let sheet = shown(&shell, cx);
    click(cx, ("ai-tier", 1usize));
    click(cx, ("ai-scope", 0usize));
    sheet.update_in(cx, |s, w, cx| {
        ui::fill_input(&s.name, "Test", w, cx);
        s.ids.insert(SHOWCASE_PRODUCTION.to_string());
        s.expiry = 0;
        cx.notify()
    });
    draw(cx);
    click(cx, "ai-save");
    wait_until(cx, |cx| sheet.read_with(cx, |s, _| s.created.is_some()));
    sheet.read_with(cx, |s, _| {
        let key = s.created.as_ref().unwrap();
        assert!(matches!(key.row.scope, Scope::Groups { .. }));
        assert_eq!(key.row.tier, Tier::Full);
        assert!(key.row.expires_at.unwrap() > now() + 6 * 86400);
        assert!(!key.secret.is_empty() && key.env_line.starts_with("ROKAN_KEY=") && key.mcp_config.is_some());
    });
    block_on(core.lock());
    wait_until(cx, |cx| shell.read_with(cx, |s, _| s.sheet.is_none()));
    assert!(sheet.read_with(cx, |s, _| s.created.is_none()));
    assert!(ai.state().sheet.is_none());
    shutdown(&store, cx)
}
#[gpui_kit::test]
fn key_draft_refuses_an_expiry_it_cannot_compute(cx: &mut TestAppContext) {
    let (store, shell, _, cx) = fixture(cx, ShotPage::AiKeys);
    click(cx, "ai-new");
    let sheet = shown(&shell, cx);
    let (utc, later, past) = (Some(jiff::tz::TimeZone::UTC), "2999-01-01 00:00", "2000-01-01 00:00");
    sheet.update_in(cx, |s, w, cx| {
        ui::fill_input(&s.name, "Test", w, cx);
        s.ids.insert(SHOWCASE_PRODUCTION.to_string());
        for (expiry, custom, zone, saved) in [
            (0, later, None, None),
            (2, later, None, None),
            (4, later, None, None),
            (4, past, utc.clone(), None),
            (4, later, utc.clone(), Some(true)),
            (3, later, None, Some(false)),
        ] {
            s.expiry = expiry;
            ui::fill_input(&s.custom, custom, w, cx);
            let draft = s.draft(now(), zone.as_ref(), cx);
            assert_eq!(draft.map(|d| d.expires_at.is_some()), saved, "{expiry} {custom} {zone:?}");
        }
    });
    shutdown(&store, cx)
}
#[gpui_kit::test]
fn calls_page_filters_and_pages(cx: &mut TestAppContext) {
    let (store, shell, ai, cx) = fixture(cx, ShotPage::AiCalls);
    let bounds = cx.debug_bounds("ai-calls").unwrap();
    cx.update(|w, cx| {
        let m = &store.read(cx).theme().metrics;
        let [key, host, result] = ["ui-ai-key", "ui-ai-host", "ui-ai-result"].map(|k| w.find(gpui_kit::SharedString::from(t(k))).bounds());
        assert_eq!(key.left(), bounds.left() + px(m.spacing[2]));
        assert_eq!(result.right(), bounds.right() - px(m.spacing[2]));
        assert!((key.size.width - host.size.width).abs() <= px(1.));
        assert!((key.size.width - result.size.width).abs() <= px(1.));
    });
    ai.set_filter(CallFilter {
        result: Some(CallResult::Denied),
        ..Default::default()
    });
    wait_until(cx, |cx| store.read_with(cx, |s, cx| s.features.ai.read(cx).state.count == 4));
    draw(cx);
    click(cx, ("ai-call", 1usize));
    let view = shown(&shell, cx);
    assert!(view.read_with(cx, |s, _| s.arguments.is_some()));
    click(cx, "ai-done");
    assert!(view.read_with(cx, |s, _| s.arguments.is_none()));
    shutdown(&store, cx)
}
#[gpui_kit::test]
fn ai_prompts_confirm(cx: &mut TestAppContext) {
    let (store, _, ai, cx) = fixture(cx, ShotPage::AiCalls);
    for (button, count) in [("dialog-cancel", 15), ("dialog-confirm", 0)] {
        click(cx, "ai-clear");
        asking(&store, cx);
        click(cx, button);
        wait_until(cx, |cx| {
            ai.state().count == count && store.read_with(cx, |s, cx| s.features.ai.read(cx).question.is_none())
        });
    }
    shutdown(&store, cx)
}
#[gpui_kit::test]
fn paused_keys_banner_resume(cx: &mut TestAppContext) {
    let (store, _, ai, cx) = fixture(cx, ShotPage::AiKeys);
    store.read_with(cx, |s, _| s.core().mock_paused_keys());
    block_on(ai.reload(true).wait()).unwrap();
    wait_until(cx, |cx| store.read_with(cx, |s, cx| s.features.ai.read(cx).state.paused_key_count == 2));
    click(cx, "ai-enable-all");
    wait_until(cx, |_| ai.state().paused_key_count == 0);
    shutdown(&store, cx)
}
#[gpui_kit::test]
fn ai_page_static_no_frames(cx: &mut TestAppContext) {
    let (store, _, model, cx) = fixture(cx, ShotPage::AiKeys);
    crate::shot::wait_ready(cx);
    for section in [AiSection::Keys, AiSection::Secrets, AiSection::Calls, AiSection::Clients] {
        model.select_section(section);
        wait_until(cx, |cx| store.read_with(cx, |s, cx| s.features.ai.read(cx).state.section == section));
        draw(cx);
        assert_static(cx);
    }
    shutdown(&store, cx)
}
#[gpui_kit::test]
fn clients_mcp_cli_skill(cx: &mut TestAppContext) {
    let (store, _, ai, cx) = fixture(cx, ShotPage::AiClients);
    assert!(ai.servers().mcp_enabled);
    let ready =
        |done: fn(&AiSnapshot) -> bool, cx: &mut VisualTestContext| wait_until(cx, |cx| store.read_with(cx, |s, cx| done(&s.features.ai.read(cx).state)));
    if cfg!(target_os = "linux") {
        assert!(cx.debug_bounds("ai-cli-path").is_some() && cx.debug_bounds("ai-install-cli").is_none());
    } else {
        click(cx, "ai-install-cli");
        ready(|s| s.cli == Some(InstallResult::Installed) && !s.installing, cx);
    }
    click(cx, "ai-install-skill");
    ready(|s| s.skill.is_some() && !s.installing, cx);
    click(cx, "ai-install-skill");
    asking(&store, cx);
    click(cx, "dialog-cancel");
    wait_until(cx, |_| !ai.state().installing);
    assert!(ai.state().skill.is_none());
    shutdown(&store, cx)
}
#[gpui_kit::test]
fn secrets_import_env_preview_accept_save(cx: &mut TestAppContext) {
    let (store, shell, ai, cx) = fixture(cx, ShotPage::AiSecrets);
    cx.update(|w, cx| secret_form::preview(store.clone(), "/home/mock/project/sample.env".into(), w, cx));
    let view = shown(&shell, cx);
    assert!(ai.state().sheet == Some(AiSheet::SecretPreview));
    let value = view.read_with(cx, |s, _| s.secret.as_ref().unwrap().fields[0].1.clone());
    assert!(!cx.read(|cx| ui::input_value(&value, cx).is_empty()));
    click(cx, "ai-accept");
    view.update_in(cx, |s, w, cx| ui::fill_input(&s.name, "production", w, cx));
    draw(cx);
    click(cx, "ai-save");
    poll_until(|| {
        draw(cx);
        ai.state().imported_path.is_some() && shell.read_with(cx, |s, _| s.sheet.is_none()) && ai.catalog().secrets.iter().any(|r| r.name == "production")
    });
    assert!(cx.read(|cx| ui::input_value(&value, cx).is_empty()));
    assert_eq!(ai.state().selected_secret.unwrap().name, "production");
    draw(cx);
    assert_eq!(cx.debug_bounds("ai-secret-imported").unwrap().size.height, px(44.));
    assert!(cx.debug_bounds("ai-no-grants").is_some());
    cx.update(|w, _| assert_eq!(w.find("ai-trash").bounds().size.height, px(24.)));
    click(cx, "ai-trash");
    wait_until(cx, |_| ai.state().imported_path.is_none());
    shutdown(&store, cx)
}
#[gpui_kit::test]
fn secret_values_concealed_on_hide_collapse_and_lock(cx: &mut TestAppContext) {
    let (store, _, ai, cx) = fixture(cx, ShotPage::AiSecrets);
    let core = store.read_with(cx, |s, _| s.core().clone());
    block_on(core.set_password(None, "temporary-password".into())).unwrap();
    let visible = |cx: &mut TestAppContext| store.read_with(cx, |s, cx| !s.features.ai.read(cx).values.is_empty());
    for action in ["hide", "collapse", "lock"] {
        click(cx, ("ai-show", 0usize));
        wait_until(cx, visible);
        let state = ai.state();
        let row = state.selected_secret.unwrap();
        let name = row.vars[0].clone();
        assert!(ai.permits_variable(row.id.clone(), name.clone(), state.detail));
        match action {
            "hide" => click(cx, ("ai-show", 0usize)),
            "collapse" => click(cx, "ui-ai-secret-vars"),
            _ => block_on(core.lock()),
        }
        wait_until(cx, |cx| !visible(cx));
        assert!(!ai.permits_variable(row.id, name, state.detail));
        if action == "collapse" {
            cx.update(|w, _| assert!(w.try_find(("ai-show", 0usize)).is_none()));
            click(cx, "ui-ai-secret-vars");
            cx.executor().advance_clock(std::time::Duration::from_secs(1));
            draw(cx);
        }
    }
    shutdown(&store, cx)
}
#[gpui_kit::test]
fn an_invalid_port_only_allows_turning_the_server_off(cx: &mut TestAppContext) {
    let (store, _, cx) = open(cx, MockScenario::Showcase);
    let model = store.read_with(cx, |s, _| s.core().ai());
    for enabled in [false, true] {
        assert!(block_on(model.configure_mcp(enabled, 8080).wait()).is_ok());
        open_settings(cx);
        type_port("65536", cx);
        let toggle = gpui_kit::SharedString::from(t("ui-ai-mcp"));
        cx.update(|w, _| assert_eq!(w.find(toggle.clone()).disabled() == Some(true), !enabled));
        click(cx, toggle);
        wait_until(cx, |_| !model.servers().mcp_enabled);
        assert_eq!(model.servers().mcp_port, 8080);
    }
    shutdown(&store, cx)
}
fn open_settings(cx: &mut VisualTestContext) {
    cx.update(|w, cx| {
        w.dispatch_action(
            Box::new(crate::shortcuts::OpenSettings {
                category: Some("settings-ai".into()),
            }),
            cx,
        )
    });
    poll_until(|| {
        draw(cx);
        cx.debug_bounds("ai-settings").is_some()
    });
}
fn type_port(port: &str, cx: &mut VisualTestContext) {
    let point = cx.update(|w, _| w.find_by_label(&t("ui-ai-port")).bounds().center());
    cx.simulate_click(point, gpui_kit::Modifiers::none());
    cx.simulate_keystrokes(if cfg!(target_os = "macos") { "cmd-a" } else { "ctrl-a" });
    cx.update(|w, cx| w.input(port, cx));
    draw(cx);
}
#[gpui_kit::test]
fn ai_settings_section(cx: &mut TestAppContext) {
    let (store, shell, cx) = open(cx, MockScenario::Showcase);
    open_settings(cx);
    let model = store.read_with(cx, |s, _| s.core().ai());
    for (key, mcp) in [("ui-ai-mcp", true), ("ui-ai-cli", false)] {
        let enabled = || {
            let server = model.servers();
            if mcp { server.mcp_enabled } else { server.cli_enabled }
        };
        let old = enabled();
        if mcp {
            type_port("47821", cx);
        }
        click(cx, gpui_kit::SharedString::from(t(key)));
        wait_until(cx, |cx| {
            store.read_with(cx, |s, cx| {
                let server = &s.features.ai.read(cx).servers;
                (if mcp { server.mcp_enabled } else { server.cli_enabled }) != old
            })
        });
        assert_ne!(old, enabled());
        assert_eq!(model.servers().mcp_port, 47821);
    }
    click(cx, "ai-open");
    wait_until(cx, |cx| shell.read_with(cx, |s, _| s.page() == AppPage::Ai));
    shutdown(&store, cx)
}

#[gpui_kit::test]
fn overview_move_refusal(cx: &mut TestAppContext) {
    let (store, _, cx) = open(cx, MockScenario::Showcase);
    let (hosts, actions) = store.read_with(cx, |s, _| (s.core().hosts(), s.overview.clone()));
    let target = hosts.command_targets().into_iter().find(|h| h.group.is_none()).unwrap();
    let index = hosts.state().groups.iter().position(|g| g.id == SHOWCASE_PRODUCTION.to_string()).unwrap() + 1;
    for accept in [false, true] {
        actions.update(cx, |s, cx| s.menu(vec![target.id.clone()], gpui_kit::point(px(40.), px(60.)), cx));
        click(cx, "ui-host-action-move");
        click(cx, ("move-to", index));
        asking(&store, cx);
        click(cx, if accept { "dialog-confirm" } else { "dialog-cancel" });
        let group = || hosts.command_targets().into_iter().find(|h| h.id == target.id).unwrap().group;
        if accept {
            wait_until(cx, |_| group() == Some(SHOWCASE_PRODUCTION.to_string()))
        } else {
            wait_until(cx, |cx| store.read_with(cx, |s, cx| !s.features.ai.read(cx).asking()));
            assert!(group().is_none())
        }
    }
    shutdown(&store, cx)
}
#[gpui_kit::test]
fn secret_editor_close_on_lock(cx: &mut TestAppContext) {
    let (store, shell, _, cx) = fixture(cx, ShotPage::AiSecretEdit);
    let core = store.read_with(cx, |s, _| s.core().clone());
    block_on(core.set_password(None, "temporary-password".into())).unwrap();
    let view = shown(&shell, cx);
    let value = view.read_with(cx, |s, _| s.secret.as_ref().unwrap().fields[0].1.clone());
    assert!(!cx.read(|cx| ui::input_value(&value, cx).is_empty()));
    block_on(core.lock());
    wait_until(cx, |cx| shell.read_with(cx, |s, _| s.sheet.is_none()));
    assert!(cx.read(|cx| ui::input_value(&value, cx).is_empty()));
    shutdown(&store, cx)
}

#[gpui_kit::test]
fn renaming_a_secret_keeps_a_value_with_a_tab_and_a_line_break(cx: &mut TestAppContext) {
    let (store, shell, ai, cx) = fixture(cx, ShotPage::AiSecrets);
    let draft = SecretDraftInput {
        name: "tabbed".into(),
        platform: SecretPlatform::Other,
        note: String::new(),
        vars: vec![SecretVar {
            name: "TOKEN".into(),
            value: "a\tb\nc".into(),
        }],
    };
    block_on(ai.save_platform_secret(None, draft)).unwrap();
    block_on(ai.reload(false).wait()).unwrap();
    let row = |name: &str| ai.catalog().secrets.into_iter().find(|r| r.name == name);
    wait_until(cx, |_| row("tabbed").is_some());
    let id = row("tabbed").unwrap().id;
    cx.update(|w, cx| sheets::open(store.clone(), ai.edit_secret(row("tabbed")), w, cx));
    let view = shown(&shell, cx);
    view.update_in(cx, |s, w, cx| ui::fill_input(&s.name, "renamed", w, cx));
    draw(cx);
    click(cx, "ai-save");
    poll_until(|| {
        draw(cx);
        shell.read_with(cx, |s, _| s.sheet.is_none()) && row("renamed").is_some()
    });
    assert_eq!(block_on(ai.secret_values(id)).unwrap()[0].value, "a\tb\nc");
    shutdown(&store, cx)
}
#[gpui_kit::test]
fn key_filter_and_destructive_actions(cx: &mut TestAppContext) {
    let (store, _, ai, cx) = fixture(cx, ShotPage::AiKeys);
    click(cx, ("ai-state", 2usize));
    let state = |cx: &mut TestAppContext| store.read_with(cx, |s, cx| s.features.ai.read(cx).state.clone());
    wait_until(cx, |cx| state(cx).selected.is_some_and(|r| r.expires_at.is_some()));
    click(cx, ("ai-state", 1usize));
    let first = ai.catalog().keys[0].id.clone();
    let point = cx.update(|w, _| w.within(first).find("ai-key").bounds().center());
    cx.simulate_click(point, Default::default());
    cx.simulate_keystrokes("down");
    wait_until(cx, |cx| state(cx).selection.as_ref() == Some(&ai.catalog().keys[1].id));
    cx.simulate_keystrokes("delete");
    asking(&store, cx);
    click(cx, "dialog-cancel");
    assert!(ai.catalog().keys.iter().all(|r| r.revoked_at.is_none()));
    click(cx, ("ai-section", 1usize));
    wait_until(cx, |cx| state(cx).section == AiSection::Secrets);
    click(cx, ("ai-secret", 0usize));
    wait_until(cx, |cx| state(cx).secret_selection.as_ref() == Some(&ai.catalog().secrets[0].id));
    cx.simulate_keystrokes("delete");
    asking(&store, cx);
    assert!(store.read_with(cx, |s, cx| s.features.ai.read(cx).question.as_ref().unwrap().grants().len() == 2));
    click(cx, "dialog-confirm");
    wait_until(cx, |_| ai.catalog().secrets.len() == 2);
    shutdown(&store, cx)
}

#[gpui_kit::test]
fn a_question_that_no_longer_stands_goes_without_a_change_elsewhere(cx: &mut TestAppContext) {
    let (store, shell, ai, cx) = fixture(cx, ShotPage::AiKeys);
    let id = ai.catalog().keys[0].id.clone();
    let _answer = cx.update(|w, cx| prompt::ask(AiQuestion::Revoke { id }, w, cx));
    asking(&store, cx);
    ai.set_error(Some("failed".into()));
    ai.dismiss();
    wait_until(cx, |cx| {
        shell.read_with(cx, |s, _| s.sheet.is_none()) && store.read_with(cx, |s, cx| s.features.ai.read(cx).question.is_none())
    });
    shutdown(&store, cx)
}

#[gpui_kit::test]
fn keys_history_and_inspector_layout(cx: &mut TestAppContext) {
    let (store, _, ai, cx) = fixture(cx, ShotPage::AiKeys);
    let fourth = ai.catalog().keys[3].id.clone();
    let keys = cx.debug_bounds("ai-keys").unwrap();
    let history = cx.debug_bounds("ai-history").unwrap();
    let list = cx.debug_bounds("ai-inspector").unwrap();
    let row = cx.debug_bounds("ai-details-body").unwrap();
    cx.update(|w, cx| {
        let m = &store.read(cx).theme().metrics;
        assert_eq!(keys.size.height, px(m.h44 * 2. + m.h28 + m.h32 * 5.));
        assert!(history.size.height >= px(m.h32 * 16.));
        let refresh = w.find(gpui_kit::SharedString::from(t("ui-files-refresh"))).bounds();
        let expand = w.find(gpui_kit::SharedString::from(t("ui-dock-maximize"))).bounds();
        let collapse = w.find(("dock-menu", Dock::Bottom as usize)).bounds();
        assert!(w.try_find(("dock-menu", Dock::Leading as usize)).is_none());
        assert_eq!(expand.left() - refresh.right(), px(m.spacing[1]));
        assert_eq!(collapse.left() - expand.right(), px(m.spacing[1]));
        let last = w.within(fourth).find("ai-key").bounds();
        assert!(last.bottom() <= keys.bottom(), "{last:?} {keys:?}");
        assert_eq!(row.left() - list.left(), px(m.spacing[2]));
        assert_eq!(list.right() - row.right(), px(m.spacing[2]));
    });
    click(cx, "ui-ai-details");
    cx.executor().advance_clock(std::time::Duration::from_secs(1));
    draw(cx);
    assert!(cx.debug_bounds("ai-details-body").is_none());
    shutdown(&store, cx)
}

#[gpui_kit::test]
fn created_key_copy_actions_fit(cx: &mut TestAppContext) {
    let (store, shell, _, cx) = fixture(cx, ShotPage::AiKeyCreated);
    shown(&shell, cx);
    cx.executor().advance_clock(std::time::Duration::from_secs(1));
    draw(cx);
    let fields = cx.debug_bounds("ai-fields").unwrap();
    cx.update(|w, _| {
        let env = w.find(("ai-copy", 2usize)).bounds();
        assert!(env.bottom() <= fields.bottom(), "{env:?} {fields:?}");
        assert!(w.try_find(("ai-copy", 0usize)).is_none());
    });
    shutdown(&store, cx)
}
#[gpui_kit::test]
fn secret_editor_tab_reveals_a_variable_below_the_fold(cx: &mut TestAppContext) {
    let (store, shell, _, cx) = fixture(cx, ShotPage::AiSecretEdit);
    let view = shown(&shell, cx);
    view.update_in(cx, |s, w, cx| {
        for i in 0..8 {
            let var = SecretVar {
                name: format!("VAR_{i}"),
                value: "value".into(),
            };
            let field = secret_form::variable(var, w, cx);
            s.secret.as_mut().unwrap().fields.push(field)
        }
        cx.notify()
    });
    crate::shot::finish_frames(cx);
    let vars = cx.debug_bounds("ai-vars").unwrap();
    let keys = view.read_with(cx, |s, _| s.secret.as_ref().unwrap().fields.iter().map(|f| f.0.clone()).collect::<Vec<_>>());
    let below = cx.update(|w, _| {
        let rows = w.find_all_by_label(&t("ui-ai-secret-var-name"));
        rows.iter().position(|r| r.bounds().bottom() > vars.bottom()).unwrap()
    });
    let before = keys[below - 1].clone();
    view.update_in(cx, |_, w, cx| before.update(cx, |i, cx| i.focus(w, cx)));
    draw(cx);
    for _ in 0..3 {
        cx.update(|w, cx| w.press("tab", cx));
        crate::shot::finish_frames(cx);
    }
    let vars = cx.debug_bounds("ai-vars").unwrap();
    cx.update(|w, cx| {
        assert!(gpui_kit::Focusable::focus_handle(keys[below].read(cx), cx).is_focused(w));
        let field = w.find_all_by_label(&t("ui-ai-secret-var-name"))[below].bounds();
        assert!(field.top() >= vars.top() && field.bottom() <= vars.bottom(), "{field:?} {vars:?}");
    });
    shutdown(&store, cx)
}
#[gpui_kit::test]
fn key_sheet_motion_follows_tokens(cx: &mut TestAppContext) {
    let (store, _, _, cx) = fixture(cx, ShotPage::AiKeys);
    cx.update(|w, _| w.activate_window());
    draw(cx);
    let motion = store.read_with(cx, |s, _| s.theme().motion);
    cx.update(|w, cx| sheets::edit(store.clone(), None, w, cx));
    draw(cx);
    ui::assert_motion_timing(cx, "form-dialog", motion, |cx| click(cx, "ai-cancel"));
    shutdown(&store, cx)
}

#[gpui_kit::test]
fn a_key_that_expires_leaves_the_active_ones(cx: &mut TestAppContext) {
    let (store, _, ai, cx) = fixture(cx, ShotPage::AiKeys);
    let scope = Scope::Connections { ids: vec![] };
    block_on(ai.create_key("short".into(), Tier::Full, DesktopTier::None, scope, Some(now() + 3), vec![])).unwrap();
    block_on(ai.reload(true).wait()).unwrap();
    click(cx, ("ai-state", 1usize));
    let label = format!("short · {}", tier_label(Tier::Full));
    let mut listed = |shown: bool| {
        wait_until(cx, |cx| store.read_with(cx, |s, cx| s.features.ai.read(cx).state == ai.state()));
        poll_until(|| {
            draw(cx);
            cx.update(|w, _| w.find_all_by_label(&label).is_empty()) != shown
        })
    };
    listed(true);
    listed(false);
    shutdown(&store, cx)
}

#[gpui_kit::test]
fn the_permission_of_a_key_follows_the_language(cx: &mut TestAppContext) {
    use rokan_app::i18n::LanguageChoice::Tag;
    if crate::shot::check_output(&[]) {
        return;
    }
    let (store, _, _, cx) = fixture(cx, ShotPage::AiKeys);
    let settings = store.read_with(cx, |s, _| s.core().settings());
    for (tag, permission) in [("en", "Run commands"), ("zh-Hans", "执行命令")] {
        block_on(settings.set_language(Tag { tag: tag.into() })).unwrap();
        let label = format!("Claude Code · {permission}");
        poll_until(|| {
            draw(cx);
            cx.update(|w, _| !w.find_all_by_label(&label).is_empty())
        });
    }
    shutdown(&store, cx)
}

fn spoken(cx: &mut VisualTestContext) -> Vec<String> {
    let tree = cx.update(|w, _| w.debug_a11y_tree_json()).unwrap();
    let tree: serde_json::Value = serde_json::from_str(&tree).unwrap();
    let nodes = tree["nodes"].as_object().unwrap().values();
    nodes.filter_map(|node| Some(node["aria"]["label"].as_str()?.to_owned())).collect()
}

fn draft(sheet: &Entity<sheets::Sheet>, cx: &mut VisualTestContext) -> (Tier, DesktopTier) {
    let utc = jiff::tz::TimeZone::UTC;
    let draft = sheet.read_with(cx, |s, cx| s.draft(now(), Some(&utc), cx)).unwrap();
    (draft.tier, draft.desktop)
}

#[gpui_kit::test]
fn control_is_disabled_for_read_only_keys(cx: &mut TestAppContext) {
    let (store, shell, _, cx) = fixture(cx, ShotPage::AiKeys);
    let control = ("ai-desktop", 2usize);
    cx.update(|w, _| w.activate_window());
    let needs = t("ai-desktop-needs-run");
    edit_key(&store, |key| (key.tier, key.desktop) = (Tier::Full, DesktopTier::None), cx);
    let sheet = shown(&shell, cx);
    crate::shot::finish_frames(cx);
    let state = |cx: &mut VisualTestContext| {
        cx.update(|w, _| {
            let choice = w.find(control);
            (choice.disabled() == Some(true), choice.label().unwrap().contains(&needs))
        })
    };
    assert_eq!(state(cx), (false, false));
    click(cx, control);
    assert_eq!(draft(&sheet, cx), (Tier::Full, DesktopTier::Control));
    click(cx, ("ai-tier", 0usize));
    assert_eq!(draft(&sheet, cx), (Tier::ReadOnly, DesktopTier::View));
    assert_eq!(state(cx), (true, true));
    click(cx, control);
    assert_eq!(draft(&sheet, cx), (Tier::ReadOnly, DesktopTier::View));
    let at = cx.update(|w, _| w.find(control).bounds().center());
    for point in [gpui_kit::point(px(1.), px(1.)), at] {
        cx.simulate_mouse_move(point, None, Default::default());
        crate::shot::finish_frames(cx);
    }
    assert!(cx.debug_bounds(format!("tooltip: {needs}").leak()).is_some());
    click(cx, ("ai-tier", 1usize));
    assert_eq!(draft(&sheet, cx), (Tier::Full, DesktopTier::View), "the level does not come back");
    shutdown(&store, cx)
}

#[gpui_kit::test]
fn the_warning_follows_the_tier(cx: &mut TestAppContext) {
    let (store, shell, _, cx) = fixture(cx, ShotPage::AiKeys);
    edit_key(&store, |key| (key.tier, key.desktop) = (Tier::Full, DesktopTier::None), cx);
    shown(&shell, cx);
    cx.simulate_accessibility_activation();
    crate::shot::finish_frames(cx);
    for (level, warned) in [(0usize, false), (1, true), (2, true), (0, false)] {
        click(cx, ("ai-desktop", level));
        crate::shot::finish_frames(cx);
        let warning = spoken(cx).contains(&t("ai-desktop-warning"));
        assert_eq!((warning, cx.debug_bounds("ai-desktop-hosts").is_some()), (warned, warned), "{level}");
    }
    shutdown(&store, cx)
}

#[gpui_kit::test]
fn a_short_window_keeps_the_buttons_of_the_key_form(cx: &mut TestAppContext) {
    let (store, shell, _, cx) = fixture(cx, ShotPage::AiKeys);
    edit_key(&store, |key| (key.tier, key.desktop) = (Tier::Full, DesktopTier::Control), cx);
    shown(&shell, cx);
    let mut heights = vec![];
    for height in [1000., 640., 600.] {
        cx.simulate_resize(gpui_kit::size(px(960.), px(height)));
        crate::shot::finish_frames(cx);
        let save = cx.update(|w, _| w.find("ai-save").bounds());
        assert!(save.bottom() <= px(height), "{height}: {save:?}");
        heights.push(cx.debug_bounds("ai-fields").unwrap().size.height)
    }
    assert!(heights[0] > heights[1] && heights[1] > heights[2], "{heights:?}");
    shutdown(&store, cx)
}

#[gpui_kit::test]
fn the_choices_of_the_key_form_are_as_wide_as_their_text(cx: &mut TestAppContext) {
    let (store, shell, _, cx) = fixture(cx, ShotPage::AiKeys);
    edit_key(&store, |key| key.tier = Tier::Full, cx);
    shown(&shell, cx);
    crate::shot::finish_frames(cx);
    let left = cx.debug_bounds("ai-fields").unwrap().left();
    for (id, bar, last) in [
        ("ai-tier", "ai-tier-bar", 1),
        ("ai-desktop", "ai-desktop-bar", 2),
        ("ai-scope", "ai-scope-bar", 1usize),
    ] {
        let bar = cx.debug_bounds(bar).unwrap();
        let [first, last] = cx.update(|w, _| [0, last].map(|i| w.find((id, i)).bounds()));
        assert_eq!(bar.right() - last.right(), first.left() - bar.left(), "{id}");
        assert!(bar.left() - left < px(40.), "{id}: {bar:?}");
    }
    shutdown(&store, cx)
}

#[gpui_kit::test]
fn details_list_what_is_allowed(cx: &mut TestAppContext) {
    let (store, _, ai, cx) = fixture(cx, ShotPage::AiKeyDesktopDetail);
    crate::shot::wait_ready(cx);
    cx.simulate_accessibility_activation();
    crate::shot::finish_frames(cx);
    let key = ai.state().selected.unwrap();
    assert_eq!((key.tier, key.desktop), (Tier::Full, DesktopTier::View));
    let refused = t("ai-desktop-none");
    let expected: Vec<_> = [("ui-ai-tier", tier_label(key.tier)), ("ai-desktop", desktop_label(key.desktop))]
        .map(|(id, level)| format!("{} {level}", t(id)))
        .into_iter()
        .chain(key_abilities(key.tier, key.desktop).into_iter().map(|ability| match ability.allowed {
            true => ability.text,
            false => format!("{} · {refused}", ability.text),
        }))
        .collect();
    assert_eq!(expected.iter().filter(|text| text.ends_with(&refused)).count(), 1);
    let spoken = spoken(cx);
    for label in expected {
        assert!(spoken.contains(&label), "{label}: {spoken:?}")
    }
    assert!(spoken.iter().any(|label| label.starts_with(&t("ui-ai-run"))), "{spoken:?}");
    shutdown(&store, cx)
}

#[gpui_kit::test]
fn desktop_calls_name_what_was_done(cx: &mut TestAppContext) {
    let (store, _, ai, cx) = fixture(cx, ShotPage::AiCallsDesktop);
    crate::shot::wait_ready(cx);
    assert_eq!(ai.state().count, 8);
    let done = [
        ("office-pc", "ai-tool-type"),
        ("office-pc", "ai-tool-click"),
        ("office-pc", "ai-tool-elements"),
        ("office-pc", "ai-tool-screenshot"),
        ("home-pc", "ai-tool-screenshot"),
        ("office-pc", "ai-tool-click"),
        ("office-pc", "ai-tool-screenshot"),
        ("render-01", "ai-tool-windows"),
    ];
    for (i, (host, tool)) in done.into_iter().enumerate() {
        let part = format!("{host} {}", t(tool));
        poll_until(|| {
            draw(cx);
            cx.update(|w, _| w.find(("ai-call", i)).label().unwrap().contains(&part))
        })
    }
    shutdown(&store, cx)
}
