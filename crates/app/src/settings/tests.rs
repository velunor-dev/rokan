use super::*;
use crate::app::{App, AppError, BootState, SystemInfo};
use crate::backend::BackendError;
use crate::backend::mock::{MockBackend, MockScenario, method};
use crate::layout::{DetailSection, DockState, detail_sections};
use crate::testing::{make, start, start_with, until};
use serde_json::Value;
use std::sync::Arc;

fn pin_document(input: Value) -> Value {
    let prefs = Prefs::read(Some(input.to_string().as_bytes()));
    Value::Object(prefs.document(None))
}

#[tokio::test]
async fn local_shell_round_trips_and_stays_local() {
    let (app, mock, _) = make(MockScenario::FirstRun).await;
    assert_eq!(app.settings().state().local_shell, LocalShell::Auto);
    app.settings().set_local_shell(LocalShell::Wsl).await.unwrap();
    assert_eq!(app.settings().state().local_shell, LocalShell::Wsl);
    assert_eq!(saved(&mock)["local_shell"], "wsl");
    let portable: Value = serde_json::from_slice(&app.core.settings.portable_prefs()).unwrap();
    assert!(portable.get("local_shell").is_none());
    let (again, _) = start(mock, "en").await;
    assert_eq!(again.settings().state().local_shell, LocalShell::Wsl);
    assert_eq!(Prefs::read(Some(br#"{"format":1,"local_shell":"nope"}"#)).local_shell, LocalShell::Auto);
}

#[tokio::test]
async fn the_file_opener_round_trips() {
    let (app, mock, _) = make(MockScenario::FirstRun).await;
    assert_eq!(app.settings().state().file_opener, FileOpener::BuiltIn);
    app.settings().set_file_opener(FileOpener::External).await.unwrap();
    assert_eq!(saved(&mock)["file_opener"], "external");
    let (again, _) = start(mock, "en").await;
    assert_eq!(again.settings().state().file_opener, FileOpener::External);
    assert_eq!(serde_json::to_value(FileOpener::BuiltIn).unwrap(), "built_in");
}

#[test]
fn pin_preferences_round_trip_and_invalid_metrics_use_defaults() {
    let defaults = pin_document(json!({"format":1}));
    assert_eq!(defaults["pinned_hosts"], json!([]));
    assert_eq!(defaults["pinned_style"], "bars");
    assert_eq!(defaults["pinned_metrics"], json!(["cpu", "memory", "disk"]));
    assert_eq!(defaults["pinned_names"], true);
    assert_eq!(defaults["pinned_hide_locked"], false);
    let custom = json!({"format":1,"pinned_hosts":[Uuid::from_u128(8)], "pinned_style":"number",
            "pinned_metrics":["disk","cpu"],"pinned_names":false,"pinned_hide_locked":true});
    let saved = pin_document(custom.clone());
    assert_eq!(saved["pinned_metric_order"], json!(["disk", "cpu", "memory"]));
    for order in [json!(["disk"]), json!(["disk", "disk", "memory"]), json!(["swap", "cpu", "memory"])] {
        let mut invalid = custom.clone();
        invalid["pinned_metric_order"] = order;
        assert_eq!(pin_document(invalid), saved);
    }
    let reordered = pin_document(json!({"format":1,"pinned_metrics":["disk","cpu"],"pinned_metric_order":["memory","cpu","disk"]}));
    assert_eq!(reordered["pinned_metrics"], json!(["cpu", "disk"]));
    for (key, value) in custom.as_object().unwrap() {
        assert_eq!(&saved[key], value);
    }

    for bad in [json!(null), json!([]), json!(["cpu", "cpu"]), json!(["swap", "disk"])] {
        assert_eq!(
            pin_document(json!({"format":1,"pinned_metrics":bad}))["pinned_metrics"],
            defaults["pinned_metrics"],
            "invalid metrics {bad}"
        );
    }
}

#[test]
fn pinned_hosts_deduped_filtered_and_capped_at_four() {
    let [a, b, c, d, e] = [5, 2, 1, 9, 4].map(Uuid::from_u128);
    let saved = pin_document(json!({"format":1,"pinned_hosts":[a,42,b,a,"bad",c,d,e]}));
    assert_eq!(saved["pinned_hosts"], json!([a, b, c, d]));
}

#[tokio::test]
async fn restore_clears_pinned_and_agent_hosts_keeps_options() {
    let mock = MockBackend::new(MockScenario::FirstRun);
    mock.set_settings(Some(
        json!({"format":1,"pinned_hosts":[Uuid::from_u128(1)],"agent_hosts":[Uuid::from_u128(1)],"pinned_style":"rings",
            "pinned_metrics":["disk"],"pinned_names":false,"pinned_hide_locked":true})
        .to_string()
        .into_bytes(),
    ));
    let (app, _) = start(mock, "en").await;
    for same_root in [true, false] {
        let bytes = app.core.settings.merged_for_restore(br#"{"pinned_style":"bars"}"#, same_root).unwrap();
        let doc: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(doc["pinned_hosts"], json!([]));
        assert_eq!(doc["agent_hosts"], json!([]));
        assert_eq!(doc["pinned_style"], "rings");
        assert_eq!(doc["pinned_metrics"], json!(["disk"]));
        assert_eq!(doc["pinned_names"], false);
        assert_eq!(doc["pinned_hide_locked"], true);
    }
}

#[tokio::test]
async fn damaged_quick_command_libraries_cannot_be_overwritten() {
    let good = json!({"id": Uuid::from_u128(1), "name": "one", "command": "example", "modified": 42});
    let partial = json!([good,{"broken":true}]).to_string().into_bytes();
    for (case, raw, name, command) in [("unreadable", b"broken".to_vec(), "one", "example"), ("partial", partial, "two", "other")] {
        let (app, mock, _) = make(MockScenario::FirstRun).await;
        mock.save_quick_commands(raw.clone()).await.unwrap();
        app.core.settings.load_quick().await;
        let settings = app.settings();
        assert!(settings.quick_commands_error().is_some(), "{case}");
        if case == "partial" {
            assert_eq!(settings.quick_commands().len(), 1);
            assert_eq!(settings.quick_commands()[0].modified, 42);
        }
        assert!(
            settings
                .save_quick_command(None, name.into(), command.into(), String::new(), QuickClick::Fill)
                .await
                .is_err(),
            "{case}"
        );
        settings.set_command_bar(false).await.unwrap();
        assert!(saved(&mock).get("quick_commands").is_none(), "{case}");
        assert_eq!(mock.quick_commands().await.unwrap().unwrap(), raw, "{case}");
    }
}

#[tokio::test]
async fn quick_commands_ignore_legacy_host_and_default_to_fill() {
    let (app, mock, _) = make(MockScenario::FirstRun).await;
    let raw = json!([{"id": Uuid::from_u128(1), "name": "one", "command": "example", "host": Uuid::from_u128(2), "modified": 42}]);
    mock.save_quick_commands(raw.to_string().into_bytes()).await.unwrap();
    app.core.settings.load_quick().await;
    let settings = app.settings();
    assert!(settings.quick_commands_error().is_none());
    let item = settings.quick_commands().remove(0);
    assert!(item.group.is_empty());
    assert_eq!(item.click, QuickClick::Fill);
    assert!(json!(item).get("host").is_none());
}

#[tokio::test]
async fn quick_commands_failed_write_never_publishes() {
    let (app, mock, _) = make(MockScenario::FirstRun).await;
    let settings = app.settings();
    mock.fail_next(method::SAVE_QUICK_COMMANDS, BackendError::Unavailable);
    assert!(
        settings
            .save_quick_command(None, "one".into(), "example".into(), String::new(), QuickClick::Fill)
            .await
            .is_err()
    );
    assert!(settings.quick_commands().is_empty());
    settings
        .save_quick_command(None, "one".into(), "example".into(), String::new(), QuickClick::Fill)
        .await
        .unwrap();
    assert_eq!(settings.quick_commands().len(), 1);
    settings.set_command_bar(false).await.unwrap();
    assert!(saved(&mock).get("quick_commands").is_none());
}

#[tokio::test]
async fn quick_commands_move_only_within_interleaved_groups() {
    let (app, _, _) = make(MockScenario::FirstRun).await;
    let settings = app.settings();
    for name in ["A1", "B1", "A2", "B2", "A3"] {
        settings
            .save_quick_command(None, name.into(), "ls".into(), name[..1].into(), QuickClick::Fill)
            .await
            .unwrap();
    }
    let items = settings.quick_commands();
    let id = |i: usize| items[i].id.clone();
    settings.move_quick_command(id(0), id(4)).await.unwrap();
    settings.move_quick_command(id(3), id(1)).await.unwrap();
    assert!(settings.move_quick_command(id(4), id(1)).await.is_err());
    assert_eq!(
        settings.quick_commands().iter().map(|q| q.name.as_str()).collect::<Vec<_>>(),
        ["A2", "B2", "A3", "B1", "A1"]
    );
}

#[tokio::test]
async fn quick_commands_group_in_the_order_of_first_appearance() {
    let (app, _, _) = make(MockScenario::FirstRun).await;
    let settings = app.settings();
    for (name, command, group) in [("disk", "df -h", "tools"), ("memory", "free -m", ""), ("cpu", "top", "tools")] {
        settings
            .save_quick_command(None, name.into(), command.into(), group.into(), QuickClick::Fill)
            .await
            .unwrap();
    }
    let groups = settings.quick_groups(String::new());
    let shown: Vec<_> = groups
        .iter()
        .map(|g| (&*g.name, &*g.title, g.items.iter().map(|q| &*q.name).collect::<Vec<_>>()))
        .collect();
    assert_eq!(shown, [("tools", "tools", vec!["disk", "cpu"]), ("", "Ungrouped", vec!["memory"])]);
    for (query, expected) in [(" ", 3), ("DF", 1), (" disk ", 1), ("DÍSK", 1), ("Tools", 2), ("none", 0)] {
        let found = settings.quick_groups(query.into());
        assert_eq!(found.iter().map(|g| g.items.len()).sum::<usize>(), expected, "{query}");
        assert_eq!(found.len(), usize::from(expected > 0) + usize::from(expected > 2), "{query}");
    }
}

#[tokio::test]
async fn quick_commands_roundtrip_edit_move_delete() {
    let (app, mock, _) = make(MockScenario::FirstRun).await;
    let settings = app.settings();
    for name in ["one", "two"] {
        settings
            .save_quick_command(None, name.into(), "example".into(), " tools ".into(), QuickClick::Execute)
            .await
            .unwrap();
    }
    let original = settings.quick_commands();
    let (first, second) = (original[0].id.clone(), original[1].id.clone());
    assert_ne!(first, second);
    assert!(Uuid::parse_str(&first).is_ok());
    settings
        .save_quick_command(Some(first.clone()), "renamed".into(), "first\nsecond".into(), String::new(), QuickClick::Fill)
        .await
        .unwrap();
    assert!(settings.move_quick_command(second.clone(), first.clone()).await.is_err());
    settings
        .save_quick_command(Some(first.clone()), "renamed".into(), "first\nsecond".into(), "tools".into(), QuickClick::Fill)
        .await
        .unwrap();
    settings.move_quick_command(second.clone(), first.clone()).await.unwrap();
    let saved = serde_json::from_slice::<Vec<QuickCommand>>(&mock.quick_commands().await.unwrap().unwrap()).unwrap();
    assert_eq!(saved, settings.quick_commands());
    assert_eq!(saved[0], original[1]);
    assert_eq!(saved[1].id, first);
    assert!(saved[1].modified >= original[0].modified && saved[1].modified > 0);
    assert_eq!(saved[1].command, "first\nsecond");
    assert_eq!(saved[1].group, "tools");
    assert_eq!(saved[1].click, QuickClick::Fill);
    assert_eq!(saved[0].group, "tools");
    assert_eq!(saved[0].click, QuickClick::Execute);
    assert!(
        settings
            .save_quick_command(None, " ".into(), "example".into(), String::new(), QuickClick::Fill)
            .await
            .is_err()
    );
    assert!(
        settings
            .save_quick_command(None, "bad".into(), "\0".into(), String::new(), QuickClick::Fill)
            .await
            .is_err()
    );
    settings.delete_quick_command(first).await.unwrap();
    assert_eq!(
        serde_json::from_slice::<Vec<QuickCommand>>(&mock.quick_commands().await.unwrap().unwrap()).unwrap(),
        vec![original[1].clone()]
    );
    assert!(
        serde_json::from_slice::<Value>(&app.core.settings.portable_prefs())
            .unwrap()
            .get("quick_commands")
            .is_none()
    );
}

#[tokio::test]
async fn widget_layout_roundtrip_rejects_duplicates_and_resets() {
    let (app, mock, _) = make(MockScenario::FirstRun).await;
    let settings = app.settings();
    let defaults = settings.monitor_widgets();
    assert_eq!(defaults, default_widgets());
    let mut widgets = defaults.clone();
    widgets.swap(0, 1);
    widgets[0].style = WidgetStyle::Ring;
    widgets.pop();
    widgets.push(MonitorWidget {
        id: "load".into(),
        style: WidgetStyle::Value,
    });
    settings.set_monitor_widgets(Some(widgets.clone())).await.unwrap();
    assert_eq!(Prefs::read(mock.settings().as_deref()).monitor_widgets, widgets);
    widgets.push(widgets[0].clone());
    assert!(settings.set_monitor_widgets(Some(widgets)).await.is_err());
    settings.set_monitor_widgets(Some(vec![])).await.unwrap();
    assert!(Prefs::read(mock.settings().as_deref()).monitor_widgets.is_empty());
    settings.set_monitor_widgets(None).await.unwrap();
    assert_eq!(Prefs::read(mock.settings().as_deref()).monitor_widgets, defaults);
}

fn saved(mock: &MockBackend) -> Value {
    serde_json::from_slice(&mock.settings().unwrap()).unwrap()
}

fn defaults(ui_scale: u32) -> SettingsSnapshot {
    SettingsSnapshot {
        language: LanguageChoice::System,
        languages: i18n::languages(),
        ui_scale,
        density: Density::Compact,
        theme: "dark".into(),
        themes: vec![ThemeOption {
            name: "dark".into(),
            title: i18n::t("theme-builtin-dark"),
            valid: true,
            group: None,
        }],
        ui_font: String::new(),
        reduce_motion: ReduceMotion::System,
        auto_collapse: true,
        terminal_font: "JetBrains Mono".into(),
        terminal_font_size: 13,
        scrollback: 10_000,
        osc52_write: true,
        option_as_meta: false,
        local_shell: LocalShell::Auto,
        transfer_notice: true,
        update_auto_download: false,
        update_hidden: None,
        cert_notice: true,
        cost_reminder: Some(30),
        cost_lookup: true,
        cost_currency: CostCurrency::Region,
        command_bar: true,
        file_opener: FileOpener::BuiltIn,
        editor_app: String::new(),
        editor_advanced: false,
        auto_connect: true,
        restore_connections: false,
        desktop_refresh_seconds: 5,
        lock_idle_minutes: 0,
        lock_on_sleep: true,
        recovery_saved: false,
        themes_error: None,
    }
}

#[tokio::test]
async fn interface_and_notification_preferences_survive_restart() {
    let (app, mock, _rec) = make(MockScenario::FirstRun).await;
    let settings = app.settings();
    let read = |state: SettingsSnapshot| {
        [
            state.auto_connect,
            state.restore_connections,
            state.editor_advanced,
            state.transfer_notice,
            state.option_as_meta,
        ]
    };
    assert_eq!(read(settings.state()), [true, false, false, true, false]);
    settings.set_auto_connect(false).await.unwrap();
    settings.set_restore_connections(true).await.unwrap();
    settings.set_editor_advanced(true).await.unwrap();
    settings.set_transfer_notice(false).await.unwrap();
    settings.set_option_as_meta(true).await.unwrap();
    let flipped = [false, true, true, false, true];
    assert_eq!(read(settings.state()), flipped);
    let keys = ["auto_connect", "restore_connections", "editor_advanced", "transfer_notice", "option_as_meta"];

    assert!(!settings.state().update_auto_download);
    settings.set_update_auto_download(true).await.unwrap();
    assert_eq!(saved(&mock)["update_auto_download"], true);

    assert!(saved(&mock).get("update_hidden").is_none());
    settings.hide_update("0.2.0".into()).await.unwrap();
    let hidden = settings.state().update_hidden;
    assert!(crate::update::update_button(crate::update::UpdateStage::Available, Some("0.2.0".into()), hidden.clone()).is_none());

    assert!(app.settings().state().cert_notice);
    app.settings().set_cert_notice(false).await.unwrap();
    assert_eq!(saved(&mock)["cert_notice"], false);

    assert_eq!(settings.theme().fonts.ui, FontRole::System);
    settings.set_ui_font("Avenir Next".into()).await.unwrap();
    settings.set_reduce_motion(ReduceMotion::On).await.unwrap();
    settings.set_auto_collapse(false).await.unwrap();
    let state = settings.state();
    assert_eq!(
        (state.ui_font.as_str(), state.reduce_motion, state.auto_collapse),
        ("Avenir Next", ReduceMotion::On, false)
    );
    assert_eq!(settings.theme().fonts.ui, FontRole::Family { name: "Avenir Next".into() });
    let file = saved(&mock);
    assert_eq!(
        (file["ui_font"].as_str(), file["reduce_motion"].as_str(), file["auto_collapse"].as_bool()),
        (Some("Avenir Next"), Some("on"), Some(false))
    );
    settings.set_ui_font(String::new()).await.unwrap();
    assert_eq!(settings.theme().fonts.ui, FontRole::System);
    assert!(saved(&mock).get("ui_font").is_none());

    let saved = saved(&mock);
    assert_eq!(keys.map(|key| saved[key].as_bool()), flipped.map(Some));
    assert!(keys[1..].iter().all(|key| PORTABLE.contains(key)));
    let (again, _again_rec) = start(mock, "en-US").await;
    assert_eq!(read(again.settings().state()), flipped);
    assert!(again.settings().state().update_auto_download);
    assert_eq!(again.settings().state().update_hidden, hidden);
    assert!(!again.settings().state().cert_notice);
    let doc: Value = serde_json::from_slice(&app.core.settings.portable_prefs()).unwrap();
    assert_eq!(doc["cert_notice"], false);
    for key in [
        "pinned_hosts",
        "pinned_style",
        "pinned_metrics",
        "pinned_metric_order",
        "pinned_names",
        "pinned_hide_locked",
        "agent_hosts",
    ] {
        assert!(app.core.settings.document().contains_key(key));
        assert!(doc.get(key).is_none());
    }
    assert_eq!(again.settings().state().reduce_motion, ReduceMotion::On);

    let mock = MockBackend::new(MockScenario::FirstRun);
    mock.set_settings(Some(br#"{"format":1,"reduce_motion":"sometimes","ui_font":"","auto_collapse":"yes"}"#.to_vec()));
    let (app, _rec) = start(mock, "en-US").await;
    let state = app.settings().state();
    assert_eq!(
        (state.ui_font.as_str(), state.reduce_motion, state.auto_collapse),
        ("", ReduceMotion::System, true)
    );
}

#[tokio::test]
async fn shortcut_layout_maps_suppressed_overrides_and_recordings() {
    let mock = MockBackend::new(MockScenario::FirstRun);
    mock.set_settings(Some(
        json!({"format":1,"shortcuts":{
            "find":{"key":"Ø","modifiers":["primary","shift"]},
            "previous_prompt":{"key":"§","modifiers":["primary","shift"]}
        }})
        .to_string()
        .into_bytes(),
    ));
    let (app, _rec) = start(mock, "en-US").await;
    let settings = app.settings();
    settings.map_shifted_symbols(None, true, |key| matches!(key, "ø" | "§").then(|| "@".into()));
    settings.map_shifted_symbols(Some("£"), false, |_| Some("_".into()));
    let check = |expected: &str| {
        let state = settings.store().state.lock().unwrap();
        for key in ["Ø", "§"] {
            assert_eq!(state.shifted[key], expected);
        }
    };
    check("@");
    assert_eq!(settings.store().state.lock().unwrap().shifted["£"], "_");
    settings.map_shifted_symbols(None, true, |key| matches!(key, "ø" | "§").then(|| "!".into()));
    check("!");
}

#[tokio::test]
async fn shortcut_overrides_persist_replace_reset_and_back_up() {
    use crate::shortcuts::{Modifier::*, ShortcutAction::*, ShortcutCheck, shortcuts};
    let (app, mock, _rec) = make(MockScenario::FirstRun).await;
    let settings = app.settings();
    let mac = cfg!(target_os = "macos");
    let custom = if mac { vec![Primary, Control] } else { vec![Primary, Shift, Alt] };
    let primary = if mac { vec![Primary] } else { vec![Primary, Shift] };
    let keys = |table: Vec<Shortcut>, action| table.into_iter().find(|s| s.action == action).map(|s| (s.key, s.modifiers));
    assert_eq!(settings.shortcuts(), shortcuts());
    assert_eq!(settings.check_shortcut(ToggleSidebar, "S".into(), custom.clone()), ShortcutCheck::Allowed);
    settings.set_shortcut(ToggleSidebar, "S".into(), custom.clone()).await.unwrap();
    settings.set_shortcut(Lock, String::new(), Vec::new()).await.unwrap();
    assert_eq!(keys(settings.shortcuts(), ToggleSidebar), Some(("S".into(), custom.clone())));
    assert_eq!(keys(settings.shortcuts(), Lock), Some((String::new(), Vec::new())));
    assert_eq!(settings.shortcut(Lock), None);
    assert_eq!(settings.shortcut(ToggleSidebar).unwrap().key, "S");
    for (global, expected) in [(true, vec![ToggleSidebar, Lock]), (false, vec![ToggleSidebar, PreviousPrompt, Lock])] {
        let listed = settings.listed_shortcuts(vec![Lock, PreviousPrompt, ToggleSidebar], global);
        assert_eq!(listed.iter().map(|s| s.action).collect::<Vec<_>>(), expected);
        assert!(listed.last().unwrap().key.is_empty());
    }
    assert_eq!(
        saved(&mock)["shortcuts"],
        json!({"toggle_sidebar": {"key": "S", "modifiers": custom}, "lock": null})
    );

    assert_eq!(
        settings.check_shortcut(Find, "J".into(), primary.clone()),
        ShortcutCheck::Conflict {
            actions: vec![ToggleBottomPanel]
        }
    );
    settings.set_shortcut(Find, "J".into(), primary.clone()).await.unwrap();
    assert_eq!(keys(settings.shortcuts(), ToggleBottomPanel), Some((String::new(), Vec::new())));
    assert_eq!(saved(&mock)["shortcuts"]["toggle_bottom_panel"], Value::Null);
    assert_eq!(saved(&mock)["shortcuts"]["find"], json!({"key": "J", "modifiers": primary}));

    let reason = Text::new("settings-shortcut-modifier").render("en");
    assert_eq!(
        settings.check_shortcut(Find, "K".into(), vec![Shift]),
        ShortcutCheck::Refused { reason: reason.clone() }
    );
    let writes = mock.calls().iter().filter(|call| *call == method::SAVE_SETTINGS).count();
    let before = settings.shortcuts();
    assert_eq!(
        settings.set_shortcut(Find, "K".into(), vec![Shift]).await,
        Err(AppError::Failed { message: reason })
    );
    assert_eq!(settings.shortcuts(), before);
    assert_eq!(mock.calls().iter().filter(|call| *call == method::SAVE_SETTINGS).count(), writes);

    let portable: Value = serde_json::from_slice(&app.core.settings.portable_prefs()).unwrap();
    assert_eq!(portable["shortcuts"], saved(&mock)["shortcuts"]);
    let (again, _again_rec) = start(mock.clone(), "en-US").await;
    assert_eq!(again.settings().shortcuts(), before);

    settings.set_shortcut(ToggleSidebar, "B".into(), primary.clone()).await.unwrap();
    assert!(saved(&mock)["shortcuts"].get("toggle_sidebar").is_none());
    let restored = app
        .core
        .settings
        .merged_for_restore(br#"{"shortcuts":{"zoom_in":{"key":"Z","modifiers":["primary","alt"]}}}"#, true);
    let restored: Value = serde_json::from_slice(&restored.unwrap()).unwrap();
    assert_eq!(restored["shortcuts"], json!({"zoom_in": {"key": "Z", "modifiers": ["primary", "alt"]}}));
    settings.reset_shortcuts().await.unwrap();
    assert_eq!(settings.shortcuts(), shortcuts());
    assert_eq!(saved(&mock)["shortcuts"], json!({}));

    let mock = MockBackend::new(MockScenario::FirstRun);
    let file = json!({"format": 1, "scrollback": 5000, "shortcuts": {
        "removed_action": {"key": "X", "modifiers": ["primary"]},
        "find": {"key": "Q", "modifiers": ["primary"]},
        "lock": "bad",
        "split_down": {"key": "E", "modifiers": ["control", "primary", "control"]},
        "split_right": {"key": "=", "modifiers": ["primary"]},
        "global_search": {"key": "+", "modifiers": ["primary"]},
    }});
    mock.set_settings(Some(file.to_string().into_bytes()));
    let (app, _rec) = start(mock, "en-US").await;
    assert_eq!(app.settings().state().scrollback, 5000);
    let table = app.settings().shortcuts();
    assert_eq!(keys(table.clone(), Find), Some(("F".into(), primary)));
    assert_eq!(
        keys(table.clone(), Lock),
        Some(("L".into(), if mac { vec![Control, Primary] } else { custom.clone() }))
    );
    assert_eq!(
        keys(table.clone(), SplitDown),
        Some(if mac { ("E".into(), custom) } else { ("D".into(), custom) })
    );
    assert_eq!(keys(table.clone(), GlobalSearch), Some((if mac { "=" } else { "+" }.into(), vec![Primary])));
    assert_eq!(
        keys(table.clone(), SplitRight),
        Some(if mac { (String::new(), Vec::new()) } else { ("=".into(), vec![Primary]) })
    );
    assert_eq!(keys(table, ZoomIn), Some((String::new(), Vec::new())));
    assert_eq!(
        app.settings().check_shortcut(Find, String::new(), vec![Primary]),
        ShortcutCheck::Refused {
            reason: Text::new("settings-shortcut-key").render("en")
        }
    );
}

#[tokio::test]
async fn lock_preferences_round_trip() {
    let (app, mock, _rec) = make(MockScenario::FirstRun).await;
    let settings = app.settings();
    let state = settings.state();
    assert_eq!((state.lock_idle_minutes, state.lock_on_sleep, state.recovery_saved), (0, true, false));
    settings.set_lock_idle_minutes(15).await.unwrap();
    settings.set_lock_on_sleep(false).await.unwrap();
    assert_eq!(
        (saved(&mock)["lock_idle_minutes"].as_u64(), saved(&mock)["lock_on_sleep"].as_bool()),
        (Some(15), Some(false))
    );
    assert!(saved(&mock).get("recovery_saved").is_none());
    settings.set_lock_idle_minutes(7).await.unwrap();
    assert_eq!(settings.state().lock_idle_minutes, 0);
    assert_eq!(saved(&mock)["lock_idle_minutes"].as_u64(), Some(0));
    settings.set_lock_idle_minutes(60).await.unwrap();

    let root_id = app.recovery_words(None).await.unwrap().root_id;
    settings.set_recovery_saved("00".repeat(16)).await.unwrap();
    assert!(!settings.state().recovery_saved);
    let before = settings.state();
    mock.fail_next(method::SAVE_SETTINGS, BackendError::Unavailable);
    assert!(settings.set_recovery_saved(root_id.clone()).await.is_err());
    assert_eq!(settings.state(), before);
    settings.set_recovery_saved(root_id.clone()).await.unwrap();
    assert!(settings.state().recovery_saved);
    assert_eq!(saved(&mock)["recovery_saved"].as_str(), Some(root_id.as_str()));

    let (again, _again_rec) = start(mock, "en-US").await;
    let state = again.settings().state();
    assert_eq!((state.lock_idle_minutes, state.lock_on_sleep, state.recovery_saved), (60, false, true));

    let mock = MockBackend::new(MockScenario::FirstRun);
    mock.set_settings(Some(br#"{"format":1,"lock_idle_minutes":2}"#.to_vec()));
    let (app, _rec) = start(mock, "en-US").await;
    assert_eq!(app.settings().state().lock_idle_minutes, 0);
}

#[tokio::test]
async fn a_recovery_id_survives_a_settings_write_queued_meanwhile() {
    let (app, mock, _rec) = make(MockScenario::FirstRun).await;
    let settings = app.settings();
    let root_id = app.recovery_words(None).await.unwrap().root_id;
    let writes = mock.calls().iter().filter(|call| *call == method::SAVE_SETTINGS).count() as u32;
    let gate = mock.gate(method::SAVE_SETTINGS, writes + 1);
    let saving = tokio::spawn({
        let (settings, root_id) = (settings.clone(), root_id.clone());
        async move { settings.set_recovery_saved(root_id).await }
    });
    gate.entered().await;
    assert!(!settings.state().recovery_saved);
    let sleeping = tokio::spawn({
        let settings = settings.clone();
        async move { settings.set_lock_on_sleep(false).await }
    });
    tokio::task::yield_now().await;
    gate.release();
    saving.await.unwrap().unwrap();
    sleeping.await.unwrap().unwrap();
    assert!(settings.state().recovery_saved);
    assert_eq!(saved(&mock)["lock_on_sleep"].as_bool(), Some(false));
    assert_eq!(saved(&mock)["recovery_saved"].as_str(), Some(root_id.as_str()));
}

#[tokio::test]
async fn a_later_record_is_not_overwritten_by_an_earlier_one_arriving_late() {
    let (app, mock, _rec) = make(MockScenario::FirstRun).await;
    let (a, b) = (Uuid::from_u128(1), Uuid::from_u128(2));
    app.core.settings.record_connections(1, vec![a]);
    app.core.settings.record_connections(3, vec![a]);
    app.core.settings.record_connections(2, vec![a, b]);
    app.settings().set_command_bar(false).await.unwrap();
    assert_eq!(saved(&mock)["last_connections"], serde_json::json!([a.to_string()]));
}

#[tokio::test]
async fn the_mode_is_kept() {
    for (mode, name) in [(OverviewMode::Topology, "topology"), (OverviewMode::Matrix, "matrix")] {
        let (app, mock, _rec) = make(MockScenario::FirstRun).await;
        assert_eq!(app.settings().overview_mode(), OverviewMode::List);
        app.settings().set_overview_mode(mode);
        let written = || mock.settings().is_some() && saved(&mock)["overview_mode"].as_str() == Some(name);
        until("the mode is saved", written).await;
        let (again, _again_rec) = start(mock.clone(), "en-US").await;
        assert_eq!(again.settings().overview_mode(), mode);
    }
}

#[tokio::test]
async fn the_card_setting_round_trips() {
    let (app, mock, _rec) = make(MockScenario::FirstRun).await;
    assert!(app.settings().desktop_cards());
    app.settings().set_desktop_cards(false);
    let written = || mock.settings().is_some() && saved(&mock)["desktop_cards"].as_bool() == Some(false);
    until("the setting is saved", written).await;
    let (again, _again_rec) = start(mock.clone(), "en-US").await;
    assert!(!again.settings().desktop_cards());
}

#[tokio::test]
async fn the_desktop_refresh_is_one_of_its_choices() {
    for (saved, read) in [(json!(30), 30), (json!(3), 5), (json!(0), 5), (json!(-2), 5), (json!("10"), 5)] {
        let mock = MockBackend::new(MockScenario::FirstRun);
        mock.set_settings(Some(serde_json::to_vec(&json!({"format": 1, "desktop_refresh_seconds": saved})).unwrap()));
        let (app, _rec) = start(mock, "en-US").await;
        assert_eq!(app.settings().state().desktop_refresh_seconds, read, "{saved}");
    }
    let (app, mock, _rec) = make(MockScenario::FirstRun).await;
    for (set, kept) in [(60, 60), (7, 5)] {
        app.settings().set_desktop_refresh_seconds(set).await.unwrap();
        let written = saved(&mock)["desktop_refresh_seconds"].as_u64();
        assert_eq!((app.settings().state().desktop_refresh_seconds, written), (kept, Some(kept.into())), "{set}");
    }
}

#[tokio::test]
async fn the_editor_app_is_kept_only_when_absolute() {
    let (app, mock, _rec) = make(MockScenario::FirstRun).await;
    let settings = app.settings();
    assert_eq!(settings.state().editor_app, "");
    let editor = "/Applications/TextEdit.app";
    settings.set_editor_app(editor.into()).await.unwrap();
    assert_eq!(settings.state().editor_app, editor);
    assert_eq!(saved(&mock)["editor_app"].as_str(), Some(editor));
    let (again, _again_rec) = start(mock.clone(), "en-US").await;
    assert_eq!(again.settings().state().editor_app, editor);
    settings.set_editor_app(String::new()).await.unwrap();
    assert_eq!(settings.state().editor_app, "");
    assert!(saved(&mock).get("editor_app").is_none());

    settings.set_editor_app(editor.into()).await.unwrap();
    let before = settings.state();
    let writes = mock.calls().iter().filter(|call| *call == method::SAVE_SETTINGS).count();
    let refused = Err(AppError::Failed {
        message: Text::new("error-file-invalid").render("en"),
    });
    assert_eq!(settings.set_editor_app("TextEdit.app".into()).await, refused);
    assert_eq!(settings.state(), before);
    assert_eq!(mock.calls().iter().filter(|call| *call == method::SAVE_SETTINGS).count(), writes);

    for value in [r#"7"#, r#""relative""#] {
        let mock = MockBackend::new(MockScenario::FirstRun);
        let file = format!(r#"{{"format":1,"scrollback":5000,"editor_app":{value}}}"#);
        mock.set_settings(Some(file.into_bytes()));
        let (app, _rec) = start(mock, "en-US").await;
        assert_eq!(
            app.settings().state(),
            SettingsSnapshot {
                scrollback: 5000,
                ..defaults(100)
            },
            "{value}"
        );
    }
}

#[tokio::test]
async fn settings_defaults_zoom_limits_and_persistence() {
    let (app, mock, _rec) = make(MockScenario::FirstRun).await;
    let settings = app.settings();
    assert_eq!(settings.state(), defaults(100));
    assert_eq!(app.core.settings.transfer_parallel(), 3);
    assert_eq!((app.core.settings.transfer_rate(), mock.transfer_limit()), (0, 0));
    assert_eq!(app.core.settings.transfer_conflict(), ConflictPolicy::Ask);
    for (scale, expected) in [(125, 130), (124, 120), (300, 150)] {
        settings.set_ui_scale(scale).await.unwrap();
        assert_eq!(settings.state().ui_scale, expected);
    }
    let file = saved(&mock);
    assert_eq!((file["format"].as_u64(), file["ui_scale"].as_u64()), (Some(1), Some(150)));
    for key in ["density", "ui_font", "terminal_font", "terminal_font_size", "editor_app"] {
        assert!(file.get(key).is_none(), "{key} written without a user change");
    }

    for _ in 0..6 {
        settings.zoom_in().await.unwrap();
    }
    assert_eq!(settings.state().ui_scale, 150);
    assert_eq!(settings.theme().metrics.scale, 1.5);
    settings.zoom_reset().await.unwrap();
    assert_eq!(settings.state().ui_scale, 100);
    for _ in 0..3 {
        settings.zoom_out().await.unwrap();
    }
    assert_eq!(settings.state().ui_scale, 80);
    for _ in 0..6 {
        settings.terminal_zoom_out().await.unwrap();
    }
    assert_eq!(settings.state().terminal_font_size, 8);
    settings.terminal_zoom_in().await.unwrap();
    assert_eq!(settings.theme().fonts.terminal_size, 9.0);
    settings.terminal_zoom_reset().await.unwrap();
    assert_eq!(settings.state().terminal_font_size, 13);
    let mock = MockBackend::new(MockScenario::FirstRun);
    mock.set_settings(Some(
            br#"{"format":1,"language":"en","ui_scale":120,"density":"standard","theme":"dark","terminal_font":"Menlo","terminal_font_size":"big","scrollback":5000,"osc52_write":false,"transfer_parallel":9,"transfer_rate":5,"transfer_conflict":"Skip","welcome_done":true}"#.to_vec(),
        ));
    let (app, _rec) = start(mock.clone(), "en-US").await;
    let expected = SettingsSnapshot {
        language: LanguageChoice::Tag { tag: "en".into() },
        density: Density::Standard,
        terminal_font: "Menlo".into(),
        scrollback: 5000,
        osc52_write: false,
        ..defaults(120)
    };
    assert_eq!(app.settings().state(), expected);
    assert_eq!(app.core.settings.transfer_parallel(), 6);
    assert_eq!((app.core.settings.transfer_rate(), mock.transfer_limit()), (5, 5 * 1024 * 1024));
    assert_eq!(app.core.settings.transfer_conflict(), ConflictPolicy::Ask);
    assert!(!app.state().welcome);
    app.settings().set_scrollback(500).await.unwrap();
    assert_eq!(app.settings().state(), SettingsSnapshot { scrollback: 1000, ..expected });
    let file = saved(&mock);
    assert_eq!((file["terminal_font"].as_str(), file["welcome_done"].as_bool()), (Some("Menlo"), Some(true)));
    assert!(file.get("terminal_font_size").is_none());
    app.settings().set_command_bar(false).await.unwrap();
    assert_eq!(saved(&mock)["command_bar"].as_bool(), Some(false));
    let (app, _rec) = start(mock, "en-US").await;
    assert!(!app.settings().state().command_bar);

    let original = br#"{"format":2,"ui_scale":120,"welcome_done":true}"#.to_vec();
    let mock = MockBackend::new(MockScenario::FirstRun);
    mock.set_settings(Some(original.clone()));
    let (app, _rec) = start(mock.clone(), "en-US").await;
    assert_eq!(app.settings().state(), defaults(100));
    assert!(app.state().welcome);
    assert_eq!(mock.settings(), Some(original));
    assert!(!mock.calls().iter().any(|call| call == method::SAVE_SETTINGS));

    let system = SystemInfo {
        locale: "en-US".into(),
        preferred_scale: 120,
    };
    let (app, _rec) = start_with(MockBackend::new(MockScenario::FirstRun), system.clone()).await;
    assert_eq!(app.settings().state().ui_scale, 100);
    let mock = MockBackend::new(MockScenario::FirstRun);
    mock.set_settings(Some(br#"{"format":1,"ui_scale":130}"#.to_vec()));
    let (app, _rec) = start_with(mock, system).await;
    assert_eq!(app.settings().state().ui_scale, 130);
}

#[tokio::test]
async fn monitor_settings_persist_clamp_and_fall_back_alone() {
    let all = |percent| Limits {
        cpu: percent,
        memory: percent,
        disk: percent,
    };
    let (app, mock, _rec) = make(MockScenario::FirstRun).await;
    let store = &app.core.settings;
    assert!(store.monitor_enabled());
    assert!(app.settings().monitor_local());
    assert_eq!(store.monitor_limits(), all(85));
    app.settings().set_osc52_write(false).await.unwrap();
    let file = saved(&mock);
    assert_eq!(file["monitor_enabled"], json!(true));
    for key in ["monitor_cpu_limit", "monitor_memory_limit", "monitor_disk_limit"] {
        assert_eq!(file[key], json!(85), "{key}");
    }

    app.settings().set_monitor_local(false).await.unwrap();
    wait(store.set_monitor_enabled(false).unwrap().1).await.unwrap();
    let (before, after, written) = store.edit_monitor_limits(|limits| *limits = Limits { cpu: 0, memory: 150, disk: 75 }).unwrap();
    wait(written).await.unwrap();
    let stored = Limits { cpu: 0, memory: 99, disk: 75 };
    assert_eq!((before, after), (all(85), stored));
    assert_eq!(store.monitor_limits(), stored);
    let file = saved(&mock);
    assert_eq!(file["monitor_enabled"], json!(false));
    let written = (&file["monitor_cpu_limit"], &file["monitor_memory_limit"], &file["monitor_disk_limit"]);
    assert_eq!(written, (&json!(0), &json!(99), &json!(75)));
    let (again, _rec) = start(mock, "en-US").await;
    assert!(!again.core.settings.monitor_enabled());
    assert!(!again.settings().monitor_local());
    assert_eq!(again.core.settings.monitor_limits(), stored);

    let read = |file: Value| async move {
        let mock = MockBackend::new(MockScenario::FirstRun);
        mock.set_settings(Some(serde_json::to_vec(&file).unwrap()));
        let (app, _rec) = start(mock, "en-US").await;
        (app.core.settings.monitor_enabled(), app.core.settings.monitor_limits())
    };
    let good = Limits { cpu: 40, memory: 0, disk: 75 };
    let valid = json!({"format": 1, "monitor_enabled": false, "monitor_cpu_limit": 40, "monitor_memory_limit": 0, "monitor_disk_limit": 75});
    for bad in [json!("50"), json!(100), json!(-1), json!(50.5)] {
        for key in ["cpu", "memory", "disk"] {
            let mut file = valid.clone();
            file[format!("monitor_{key}_limit")] = bad.clone();
            let expected = match key {
                "cpu" => Limits { cpu: 85, ..good },
                "memory" => Limits { memory: 85, ..good },
                _ => Limits { disk: 85, ..good },
            };
            assert_eq!(read(file).await, (false, expected), "{bad} {key}");
        }
    }
    for bad in [json!("false"), json!(0)] {
        let mut file = valid.clone();
        file["monitor_enabled"] = bad.clone();
        assert_eq!(read(file).await, (true, good), "{bad}");
    }
    assert_eq!(read(json!({"format": 1, "scrollback": 5000})).await, (true, all(85)));
}

#[tokio::test]
async fn table_state_roundtrip() {
    let (app, mock, _rec) = make(MockScenario::FirstRun).await;
    let columns = vec![
        ColumnState {
            id: "name".into(),
            visible: true,
            user_set: true,
            width: Some(220),
        },
        ColumnState {
            id: "port".into(),
            visible: false,
            user_set: false,
            width: None,
        },
    ];
    let sort = SortState {
        column: "host".into(),
        ascending: false,
    };
    let stale = app.settings().table("hosts".into()).unwrap_or_default();
    app.hosts().set_sort(sort.column.clone(), sort.ascending).await.unwrap();
    app.hosts().set_grouped(false).await.unwrap();
    app.settings().set_columns("hosts".into(), stale.columns).wait().await.unwrap();
    app.settings().set_columns("hosts".into(), columns.clone()).wait().await.unwrap();
    app.settings().set_columns("keys".into(), Vec::new()).wait().await.unwrap();
    let (app, _rec) = start(mock, "en-US").await;
    let expected = TableState {
        columns,
        sort: Some(sort),
        grouped: false,
    };
    assert_eq!(app.settings().table("hosts".into()), Some(expected));
    assert_eq!(app.settings().table("keys".into()), Some(TableState::default()));
    assert_eq!(app.settings().table("sessions".into()), None);
}

#[tokio::test]
async fn theme_defaults_and_user_override() {
    let mock = MockBackend::new(MockScenario::FirstRun);
    mock.set_user_themes(vec![ThemeFile {
        name: "big".into(),
        bytes: Some(br#"{"format":1,"name":"Big","colors":{},"terminal_font_size":15}"#.to_vec()),
    }]);
    let (app, _rec) = start(mock.clone(), "en-US").await;
    let settings = app.settings();
    settings.set_theme("big".into()).await.unwrap();
    assert_eq!((settings.state().theme.as_str(), settings.state().terminal_font_size), ("big", 15));
    assert_eq!(settings.theme().fonts.terminal_size, 15.0);
    assert!(saved(&mock).get("terminal_font_size").is_none());
    settings.set_terminal_font_size(14).await.unwrap();
    settings.set_theme("dark".into()).await.unwrap();
    assert_eq!(settings.state().terminal_font_size, 14);
    assert_eq!(saved(&mock)["terminal_font_size"].as_u64(), Some(14));
}

#[tokio::test]
async fn layout_roundtrip_and_size_limits() {
    let (app, mock, _rec) = make(MockScenario::FirstRun).await;
    let layout = PageLayout {
        leading: DockState {
            panels: vec!["hosts".into()],
            active: Some("hosts".into()),
            size: Some(240),
            collapsed: true,
        },
        ..Default::default()
    };
    app.settings()
        .edit_layout("overview".into(), vec![], LayoutEdit::Replace { layout: layout.clone() })
        .wait()
        .await
        .unwrap();
    assert_eq!(saved(&mock)["layouts"]["overview"]["leading"]["size"].as_u64(), Some(240));
    let (app, _rec) = start(mock, "en-US").await;
    assert_eq!(app.settings().layout("overview".into()), Some(layout));
    assert_eq!(app.settings().layout("terminal".into()), None);
    let layout = PageLayout {
        leading: DockState {
            size: Some(10),
            ..Default::default()
        },
        bottom: DockState {
            size: Some(9000),
            ..Default::default()
        },
        ..Default::default()
    };
    app.settings()
        .edit_layout("terminal".into(), vec![], LayoutEdit::Replace { layout })
        .wait()
        .await
        .unwrap();
    let stored = app.settings().layout("terminal".into()).unwrap();
    assert_eq!((stored.leading.size, stored.bottom.size, stored.trailing.size), (Some(160), Some(2000), None));
}

#[tokio::test]
async fn malformed_layouts_and_sizes_preserve_other_pages_across_restart() {
    let sizes = [json!(0), json!(9000), json!(-1), json!(5_000_000_000u64), json!("x")];
    let mut layouts: Map<String, Value> = (sizes.iter().enumerate())
        .map(|(page, size)| {
            let layout = json!({
                "sections": [],
                "leading": {"size": size},
                "bottom": {"panels": ["b"]},
                "trailing": {"panels": ["c"], "collapsed": true}
            });
            (format!("page{page}"), layout)
        })
        .collect();
    layouts.insert("overview".into(), json!(false));
    layouts.insert(
        "terminal".into(),
        json!(PageLayout {
            leading: DockState {
                collapsed: true,
                ..Default::default()
            },
            ..Default::default()
        }),
    );
    let mock = MockBackend::new(MockScenario::FirstRun);
    mock.set_settings(Some(serde_json::to_vec(&json!({"format": 1,"scrollback":2000, "layouts": layouts})).unwrap()));
    let check = |app: &App| {
        assert_eq!(app.settings().layout("overview".into()), None);
        assert!(app.settings().layout("terminal".into()).unwrap().leading.collapsed);
        assert_eq!(app.settings().state().scrollback, 2000);
        for (page, size) in [Some(160), Some(2000), None, None, None].into_iter().enumerate() {
            let layout = app.settings().layout(format!("page{page}")).unwrap();
            assert_eq!(layout.leading.size, size, "page{page}");
            assert_eq!(layout.bottom.panels, ["b"], "page{page}");
            assert_eq!((layout.trailing.panels.as_slice(), layout.trailing.collapsed), (&["c".to_owned()][..], true));
        }
    };
    let (app, _rec) = start(mock.clone(), "en-US").await;
    check(&app);
    app.settings().set_osc52_write(false).await.unwrap();
    let (app, _rec) = start(mock, "en-US").await;
    check(&app);
}

#[tokio::test]
async fn layout_writes_recover_on_the_next_change_and_reset_clears_all_pages() {
    let (app, mock, _rec) = make(MockScenario::FirstRun).await;
    let collapsed = PageLayout {
        leading: DockState {
            collapsed: true,
            ..Default::default()
        },
        ..Default::default()
    };
    mock.fail_next(method::SAVE_SETTINGS, BackendError::Unavailable);
    assert!(
        app.settings()
            .edit_layout("terminal".into(), vec![], LayoutEdit::Replace { layout: collapsed.clone() })
            .wait()
            .await
            .is_err()
    );
    assert_eq!(app.settings().layout("terminal".into()), Some(collapsed.clone()));
    app.settings()
        .edit_layout("overview".into(), vec![], LayoutEdit::Replace { layout: collapsed.clone() })
        .wait()
        .await
        .unwrap();
    let (app, _rec) = start(mock.clone(), "en-US").await;
    assert_eq!(app.settings().layout("terminal".into()), Some(collapsed.clone()));
    assert_eq!(app.settings().layout("overview".into()), Some(collapsed));
    app.settings().set_scrollback(2000).await.unwrap();
    app.settings().reset_layouts().wait().await.unwrap();
    assert_eq!(app.settings().layout("overview".into()), None, "reset overview");
    assert_eq!(saved(&mock)["layouts"], serde_json::json!({}));
    let (app, _rec) = start(mock, "en-US").await;
    assert_eq!(app.settings().layout("terminal".into()), None);
    assert_eq!(app.settings().state().scrollback, 2000);
}

#[cfg(target_os = "macos")]
#[test]
fn the_launch_language_is_the_saved_one_or_the_systems() {
    use rokan_core::{datadir::SETTINGS_FILE, vault::restore::STAGE_DIR};

    let home = tempfile::tempdir().unwrap();
    let (dir, _) = storage(home.path(), true);
    std::fs::create_dir_all(&dir).unwrap();
    let launch = |home: Option<&Path>, locale| launch_language(home.map(|home| home.to_str().unwrap().into()), true, locale);
    assert_eq!(launch(Some(home.path()), "zh-Hant-TW"), "zh-Hans");
    for (saved, expected) in [
        (r#"{"format":1,"language":"ja"}"#, "ja"),
        (r#"{"format":1,"language":"xx"}"#, "ru"),
        ("{", "ru"),
    ] {
        std::fs::write(dir.join(SETTINGS_FILE), saved).unwrap();
        assert_eq!(launch(Some(home.path()), "ru-RU"), expected, "{saved}");
    }
    assert_eq!(launch(None, "ko-KR"), "ko");
    let stage = dir.join(STAGE_DIR);
    std::fs::create_dir(&stage).unwrap();
    std::fs::write(stage.join(SETTINGS_FILE), r#"{"format":1,"language":"zh-Hans"}"#).unwrap();
    assert_eq!(launch(Some(home.path()), "ru-RU"), "ru");
    std::fs::write(stage.join("marker.json"), "{}").unwrap();
    assert_eq!(launch(Some(home.path()), "ru-RU"), "zh-Hans");
}

#[tokio::test]
async fn malformed_language_tags() {
    for tag in ["", "!bad", "und", "en US", "sl-rozaj-rozaj", "EN_us", "system"] {
        let mock = MockBackend::new(MockScenario::FirstRun);
        mock.set_settings(Some(serde_json::to_vec(&serde_json::json!({"format": 1, "language": tag})).unwrap()));
        let (app, _rec) = start(mock.clone(), "en-US").await;
        assert_eq!(app.settings().state().language, LanguageChoice::System, "{tag:?}");
        let choice = LanguageChoice::Tag { tag: tag.into() };
        let refused = Err(AppError::Failed {
            message: Text::new("settings-language-invalid").render("en"),
        });
        assert_eq!(app.settings().set_language(choice).await, refused, "{tag:?}");
        assert_eq!(app.settings().state().language, LanguageChoice::System);
        assert!(!mock.calls().iter().any(|call| call == method::SAVE_SETTINGS));
    }
}

#[tokio::test]
async fn theme_discovery_failure_preserves_theme_and_language_preferences() {
    let mock = MockBackend::new(MockScenario::FirstRun);
    mock.set_settings(Some(
        br#"{"language":"en","format":1,"ui_scale":120,"theme":"big","welcome_done":true}"#.to_vec(),
    ));
    mock.fail_next(method::USER_THEMES, BackendError::ThemesUnreadable("/data/themes".into()));
    let (app, _rec) = start(mock.clone(), "en-US").await;
    assert_eq!(app.state().boot, BootState::Ready);
    let state = app.settings().state();
    assert_eq!((state.ui_scale, state.theme.as_str(), state.themes.len()), (120, "big", 1));
    assert_eq!(
        state.themes_error.as_deref(),
        Some("Themes folder /data/themes could not be read, only the builtin theme is available")
    );
    app.settings().set_ui_scale(110).await.unwrap();
    assert_eq!(saved(&mock)["theme"].as_str(), Some("big"));
    assert_eq!(app.settings().state().language, LanguageChoice::Tag { tag: "en".into() });
    app.settings().set_language(LanguageChoice::System).await.unwrap();
    assert_eq!(saved(&mock)["language"].as_str(), Some("system"));
    let (app, _rec) = start(mock, "en-US").await;
    assert_eq!(app.settings().state().language, LanguageChoice::System, "after restart");
}

#[tokio::test]
async fn writes_in_order() {
    let (app, mock, rec) = make(MockScenario::FirstRun).await;
    let settings = app.settings();
    let gate = mock.gate(method::SAVE_SETTINGS, 1);
    let set = |scale| {
        let settings = Arc::clone(&settings);
        tokio::spawn(async move { settings.set_ui_scale(scale).await })
    };
    let first = set(110);
    gate.entered().await;
    let second = set(120);
    rec.until(|_| settings.state().ui_scale == 120).await;
    gate.release();
    first.await.unwrap().unwrap();
    second.await.unwrap().unwrap();
    assert_eq!(saved(&mock)["ui_scale"].as_u64(), Some(120));
    assert_eq!(mock.calls().iter().filter(|call| *call == method::SAVE_SETTINGS).count(), 2);
}

#[tokio::test]
async fn merged_prefs() {
    let mock = MockBackend::new(MockScenario::FirstRun);
    let local = r#"{"format":1,"scrollback":3000,"terminal_font":"Menlo","theme":"dark","editor_app":"/Applications/Local.app",
            "recovery_saved":"aa","welcome_done":false,"last_connections":["00000000-0000-4000-8000-000000000001"]}"#;
    mock.set_settings(Some(local.as_bytes().to_vec()));
    let (app, _rec) = start(mock, "en-US").await;
    let store = &app.core.settings;

    let portable: Value = serde_json::from_slice(&store.portable_prefs()).unwrap();
    let keys: Vec<&str> = portable.as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(keys.len(), PORTABLE.len());
    assert!(PORTABLE.iter().all(|key| keys.contains(key)), "{keys:?}");
    assert_eq!(
        (portable["terminal_font"].as_str(), portable["scrollback"].as_u64()),
        (Some("Menlo"), Some(3000))
    );
    assert!(portable["density"].is_null() && portable["terminal_font_size"].is_null());

    let backup = br#"{"scrollback":20000,"terminal_font":null,"theme":"alt","editor_app":"/Applications/Other.app","welcome_done":false,
            "recovery_saved":"bb","last_connections":["00000000-0000-4000-8000-000000000002"],"unknown":1}"#;
    let merged: Value = serde_json::from_slice(&store.merged_for_restore(backup, true).unwrap()).unwrap();
    assert_eq!(
        (merged["format"].as_u64(), merged["scrollback"].as_u64(), merged["theme"].as_str()),
        (Some(1), Some(20_000), Some("alt"))
    );
    assert_eq!(merged.get("terminal_font"), None);
    assert_eq!(merged.get("unknown"), None);
    assert_eq!(merged["editor_app"].as_str(), Some("/Applications/Local.app"));
    assert_eq!(merged["welcome_done"].as_bool(), Some(true));
    assert_eq!(merged["last_connections"], serde_json::json!([]));
    assert_eq!(merged["recovery_saved"].as_str(), Some("aa"));
    assert_eq!(merged["osc52_write"].as_bool(), Some(true));

    let other: Value = serde_json::from_slice(&store.merged_for_restore(backup, false).unwrap()).unwrap();
    assert_eq!(other.get("recovery_saved"), None);
    assert!(store.merged_for_restore(b"[1]", true).is_err());
    assert!(!store.welcome_done());
}

#[tokio::test]
async fn cost_settings_travel_with_a_backup() {
    let code = |code: &str| CostCurrency::Code { code: code.into() };
    let read = |prefs: &Prefs| (prefs.costs.reminder, prefs.costs.lookup, prefs.costs.currency.clone());
    let (app, mock, _rec) = make(MockScenario::FirstRun).await;
    let settings = app.settings();
    settings.set_cost_reminder(None).await.unwrap();
    settings.set_cost_lookup(false).await.unwrap();
    settings.set_cost_currency(Some("JPY".into())).await.unwrap();
    assert_eq!(read(&Prefs::read(mock.settings().as_deref())), (None, false, code("JPY")));
    let chosen: Vec<_> = settings.currency_choices().into_iter().filter(|choice| choice.chosen).collect();
    assert_eq!(chosen.iter().map(|choice| choice.title.as_str()).collect::<Vec<_>>(), ["Japanese Yen JPY"]);
    let backup = app.core.settings.portable_prefs();

    let (other, _, _rec) = make(MockScenario::FirstRun).await;
    let restored = other.core.settings.merged_for_restore(&backup, true).unwrap();
    assert_eq!(read(&Prefs::read(Some(&restored))), (None, false, code("JPY")));
    let backup = other.core.settings.portable_prefs();
    let restored = app.core.settings.merged_for_restore(&backup, true).unwrap();
    assert_eq!(read(&Prefs::read(Some(&restored))), (Some(30), true, CostCurrency::Region));

    settings.set_cost_currency(None).await.unwrap();
    assert_eq!(read(&Prefs::read(mock.settings().as_deref())).2, CostCurrency::None);
    settings.set_cost_currency(Some("RUB".into())).await.unwrap();
    assert!(saved(&mock).get("cost_currency").is_none());
    for (file, expected) in [
        (r#"{"format":1,"cost_reminder":7,"cost_currency":"EUR"}"#, (Some(7), true, code("EUR"))),
        (
            r#"{"format":1,"cost_reminder":5,"cost_currency":"RUB"}"#,
            (Some(30), true, CostCurrency::Region),
        ),
        (
            r#"{"format":1,"cost_reminder":"no","cost_lookup":1,"cost_currency":3}"#,
            (Some(30), true, CostCurrency::Region),
        ),
    ] {
        assert_eq!(read(&Prefs::read(Some(file.as_bytes()))), expected, "{file}");
    }
}

#[test]
fn new_columns_and_sections_keep_their_place() {
    let defaults = ["a", "b", "new", "c"];
    for (saved, expected) in [
        (vec![], ["a", "b", "new", "c"].as_slice()),
        (vec!["a", "b", "c"], &["a", "b", "new", "c"]),
        (vec!["c", "b", "a"], &["c", "b", "new", "a"]),
        (vec!["c", "a"], &["c", "a", "b", "new"]),
        (vec!["b", "c"], &["a", "b", "new", "c"]),
        (vec!["c", "new", "gone", "new", "b"], &["a", "c", "new", "b"]),
    ] {
        let columns = |ids: &[&str]| -> Vec<ColumnState> {
            let column = |id: &&str| ColumnState {
                id: (*id).into(),
                visible: true,
                user_set: true,
                width: Some(70),
            };
            ids.iter().map(column).collect()
        };
        let defs = defaults.map(|id| ColumnDef {
            id: id.into(),
            title: id.into(),
            default_width: 80,
            min_width: 64,
            priority: 0,
            default_visible: id != "new",
            sortable: false,
        });
        let merged = merged_columns(defs.into(), columns(&saved));
        assert_eq!(merged.iter().map(|column| column.id.as_str()).collect::<Vec<_>>(), expected, "{saved:?}");
        for column in merged {
            let kept = saved.contains(&column.id.as_str());
            assert_eq!(
                (column.visible, column.user_set, column.width),
                (kept || column.id != "new", kept, kept.then_some(70))
            );
        }
        let sections = |ids: &[&str]| -> Vec<DetailSection> {
            let section = |id: &&str| DetailSection {
                id: (*id).into(),
                collapsed: false,
            };
            ids.iter().map(section).collect()
        };
        assert_eq!(detail_sections(sections(&saved), sections(&defaults)), sections(expected), "{saved:?}");
    }
}

#[tokio::test]
async fn column_edits_wait_for_their_table_and_compose_after_a_failed_write() {
    let (app, mock, _) = make(MockScenario::FirstRun).await;
    let settings = app.settings();
    let defs = app.hosts().state().columns;
    let (a, b) = (defs[0].id.clone(), defs[1].id.clone());
    let table = || settings.table("hosts".into()).unwrap().columns;
    let gate = mock.gate(method::SAVE_SETTINGS, 1);
    mock.fail_next(method::SAVE_SETTINGS, BackendError::Unavailable);
    let visible = ColumnsEdit::Visible { id: a.clone(), on: false };
    let arrange = ColumnsEdit::Arrange {
        order: vec![b.clone(), a.clone()],
        resized: [(a.clone(), 70)].into(),
    };
    let first = settings.edit_columns("hosts".into(), defs.clone(), visible);
    gate.entered().await;
    let second = settings.edit_columns("hosts".into(), defs.clone(), arrange);
    let other = settings.edit_columns("files".into(), defs.clone(), ColumnsEdit::Reset);
    until("independent table", || settings.table("files".into()).is_some()).await;
    assert_eq!(table()[0].id, a);
    gate.release();
    second.wait().await.unwrap();
    other.wait().await.unwrap();
    assert!(first.wait().await.is_err());
    let columns = table();
    assert_eq!(columns[0].id, b);
    assert_eq!(
        columns[1],
        ColumnState {
            id: a,
            visible: false,
            user_set: true,
            width: Some(70)
        }
    );
    let (fresh, _) = start(mock, "en-US").await;
    assert_eq!(fresh.settings().table("hosts".into()).unwrap().columns, columns);
    settings.edit_columns("hosts".into(), defs, ColumnsEdit::Reset).wait().await.unwrap();
    assert!(table().is_empty());
}

#[tokio::test]
async fn rapid_layout_toggles_share_one_queue_across_pages() {
    use crate::layout::Dock;
    let (app, mock, _) = make(MockScenario::FirstRun).await;
    let settings = app.settings();
    let toggle = |page: &str| settings.edit_layout(page.into(), vec![], LayoutEdit::Toggle { dock: Dock::Leading });
    let gate = mock.gate(method::SAVE_SETTINGS, 1);
    let a = toggle("overview");
    let b = toggle("terminal");
    let c = toggle("overview");
    gate.entered().await;
    assert!(settings.layout("overview".into()).unwrap().leading.collapsed);
    assert!(settings.layout("terminal".into()).is_none());
    gate.release();
    c.wait().await.unwrap();
    b.wait().await.unwrap();
    a.wait().await.unwrap();
    assert!(!settings.layout("overview".into()).unwrap().leading.collapsed);
    assert!(settings.layout("terminal".into()).unwrap().leading.collapsed);
}

#[tokio::test]
async fn reset_invalidates_waiting_edits_and_following_edits_start_empty() {
    use crate::layout::Dock;
    let (app, mock, _) = make(MockScenario::FirstRun).await;
    let settings = app.settings();
    let gate = mock.gate(method::SAVE_SETTINGS, 1);
    let reset = mock.gate(method::SAVE_SETTINGS, 2);
    let toggle = |page: &str, dock| settings.edit_layout(page.into(), vec![], LayoutEdit::Toggle { dock });
    let a = toggle("overview", Dock::Leading);
    gate.entered().await;
    let b = toggle("terminal", Dock::Leading);
    drop(settings.reset_layouts());
    let c = toggle("overview", Dock::Trailing);
    gate.release();
    reset.entered().await;
    assert!(settings.layout("overview".into()).is_none());
    assert!(settings.layout("terminal".into()).is_none());
    reset.release();
    c.wait().await.unwrap();
    b.wait().await.unwrap();
    a.wait().await.unwrap();
    let (fresh, _) = start(mock, "en-US").await;
    for settings in [settings, fresh.settings()] {
        let layout = settings.layout("overview".into()).unwrap();
        assert!(!layout.leading.collapsed && layout.trailing.collapsed);
        assert!(settings.layout("terminal".into()).is_none());
    }
}

#[tokio::test]
async fn detail_order_and_collapse_survive_dock_edits_on_their_page() {
    use crate::layout::{DetailSection, Dock};
    let (app, _, _) = make(MockScenario::FirstRun).await;
    let settings = app.settings();
    let defaults = ["resources", "system", "processes"]
        .map(|id| DetailSection {
            id: id.into(),
            collapsed: id == "system",
        })
        .to_vec();
    for edit in [
        LayoutEdit::MoveDetail {
            hidden: vec![],
            defaults: defaults.clone(),
            id: "system".into(),
            target: "resources".into(),
        },
        LayoutEdit::CollapseDetail {
            defaults,
            id: "resources".into(),
            on: true,
        },
        LayoutEdit::Size {
            dock: Dock::Trailing,
            size: Some(384),
        },
        LayoutEdit::Size {
            dock: Dock::Trailing,
            size: None,
        },
    ] {
        settings.edit_layout("overview".into(), vec![], edit).wait().await.unwrap();
    }
    let layout = settings.layout("overview".into()).unwrap();
    assert_eq!(layout.trailing.size, None);
    assert_eq!(
        layout.sections.iter().map(|s| (s.id.as_str(), s.collapsed)).collect::<Vec<_>>(),
        [("system", true), ("resources", true), ("processes", false)]
    );
    assert!(settings.layout("terminal".into()).is_none());
}

#[test]
fn motion_uses_the_system_only_when_requested() {
    for system in [false, true] {
        for (pref, expected) in [(ReduceMotion::System, system), (ReduceMotion::Off, false), (ReduceMotion::On, true)] {
            assert_eq!(effective_motion(pref, system), expected);
        }
    }
}

#[tokio::test]
async fn unchanged_shortcuts_retry_saves_without_notifying() {
    let (app, mock, rec) = make(MockScenario::FirstRun).await;
    let settings = app.settings();
    let before = rec.changed().len();
    settings.reset_shortcuts().await.unwrap();
    let key = settings.shortcuts().remove(0);
    settings.set_shortcut(key.action, key.key, key.modifiers).await.unwrap();
    assert!(!rec.changed()[before..].contains(&ModelId::Settings));
    mock.fail_next(method::SAVE_SETTINGS, BackendError::Unavailable);
    let clear = || settings.set_shortcut(ShortcutAction::Lock, String::new(), vec![]);
    assert!(clear().await.is_err());
    let before = rec.changed().len();
    clear().await.unwrap();
    assert!(!rec.changed()[before..].contains(&ModelId::Settings));
    assert_eq!(saved(&mock)["shortcuts"], json!({"lock": null}));
}

#[test]
fn stepper_clamps_in_the_requested_direction() {
    use NumberSetting::*;
    for (setting, value, up, expected) in [
        (FontSize, 32, true, None),
        (Scrollback, 99500, true, Some(100000)),
        (Scrollback, 1500, false, Some(1000)),
        (AlertLimit, 97, false, Some(92)),
        (AlertLimit, 95, true, None),
        (AlertLimit, 0, false, None),
        (UiScale, 140, true, Some(150)),
    ] {
        assert_eq!(step_number(setting, value, up), expected);
    }
}
#[test]
fn port_range_and_whitespace() {
    for (s, expected) in [
        ("", None),
        ("0", None),
        (" 8080 ", Some(8080)),
        ("1", Some(1)),
        ("65535", Some(65535)),
        ("65536", None),
        ("abc", None),
    ] {
        assert_eq!(mcp_port(s), expected);
    }
}
#[test]
fn only_changed_quick_commands_can_be_saved() {
    let q = QuickCommand {
        id: "one".into(),
        name: "name".into(),
        group: String::new(),
        command: "cmd".into(),
        click: QuickClick::Execute,
        modified: 1,
    };
    for (name, command, group, blocked) in [
        ("name", "cmd", "", true),
        ("name", "cmd\n", "", true),
        ("name", "other", "", false),
        (" name ", "cmd", " ", true),
        ("name", "cmd ", "", false),
    ] {
        assert_eq!(
            quick_edit(Some(&q), name, command, group, QuickClick::Execute).blocked,
            blocked,
            "{name:?} {command:?}"
        );
    }
}
#[test]
fn search_includes_shared_rows_and_filters_platform_rows() {
    for platform in [SettingsPlatform::Mac, SettingsPlatform::Windows, SettingsPlatform::Desktop] {
        for (id, present) in [
            ("ui-cloud-method", true),
            ("ui-cloud-backup", true),
            ("ui-about-credits", true),
            ("ui-desktop-refresh", true),
            ("ui-local-shell", platform == SettingsPlatform::Windows),
            ("ui-pin-show-names", platform == SettingsPlatform::Mac),
            ("ui-pin-hide-when-locked", platform != SettingsPlatform::Desktop),
            ("ui-settings-launch-at-login", platform != SettingsPlatform::Mac),
        ] {
            let hits = settings_search(&crate::i18n::t(id), platform, vec![], true, true);
            assert_eq!(hits.iter().filter(|hit| hit.row.as_deref() == Some(id)).count(), usize::from(present), "{id}");
        }
    }
}
#[test]
fn search_leaves_out_account_and_update_rows_that_are_not_shown() {
    for (account, updates) in [(true, false), (false, true)] {
        for (id, present) in [
            ("ui-cloud-backup", account),
            ("ui-cloud-auto", account),
            ("ui-cloud-last", account),
            ("ui-cloud-history", account),
            ("ui-cloud-add", account),
            ("ui-update-auto-download", updates),
            ("ui-cloud-method", true),
            ("ui-about-software", true),
        ] {
            let hits = settings_search(&crate::i18n::t(id), SettingsPlatform::Mac, vec![], account, updates);
            assert_eq!(hits.iter().any(|hit| hit.row.as_deref() == Some(id)), present, "{id}");
        }
    }
}
#[test]
fn search_lists_a_repeated_shortcut_once() {
    let id = crate::shortcuts::shortcut_label_id(ShortcutAction::Lock);
    let hits = settings_search(&crate::i18n::t(&id), SettingsPlatform::Mac, vec![ShortcutAction::Lock; 2], true, true);
    assert_eq!(hits.iter().filter(|hit| hit.row.as_ref() == Some(&id)).count(), 1);
}
#[test]
fn an_invalid_port_only_blocks_turning_the_server_on() {
    for (enabled, port, allowed) in [(false, "65536", false), (false, "", false), (false, "8080", true), (true, "65536", true)] {
        assert_eq!(mcp_switchable(enabled, port), allowed, "{port}");
    }
}
#[tokio::test]
async fn resetting_a_shortcut_without_a_default_unbinds_it() {
    let (app, _, _) = make(MockScenario::FirstRun).await;
    let settings = app.settings();
    settings.set_shortcut(ShortcutAction::MovePaneLeft, "F6".into(), vec![]).await.unwrap();
    assert_eq!(settings.check_shortcut_reset(ShortcutAction::MovePaneLeft), ShortcutCheck::Allowed);
    assert!(matches!(
        settings.check_shortcut(ShortcutAction::MovePaneLeft, String::new(), vec![]),
        ShortcutCheck::Refused { .. }
    ));
    settings.set_shortcut(ShortcutAction::MovePaneLeft, String::new(), vec![]).await.unwrap();
    let bound = settings.shortcuts().into_iter().find(|s| s.action == ShortcutAction::MovePaneLeft).unwrap();
    assert_eq!(bound.key, "");
    let default = crate::shortcuts::shortcuts().into_iter().find(|s| s.action == ShortcutAction::Lock).unwrap();
    settings
        .set_shortcut(ShortcutAction::MovePaneLeft, default.key, default.modifiers)
        .await
        .unwrap();
    assert_eq!(
        settings.check_shortcut_reset(ShortcutAction::Lock),
        ShortcutCheck::Conflict {
            actions: vec![ShortcutAction::MovePaneLeft]
        }
    );
}
#[tokio::test]
async fn locked_placeholder_raises_even_after_unlock() {
    let (app, _, _) = make(MockScenario::FirstRun).await;
    assert_eq!(app.notice_route("rokan-locked".into()), crate::app::NoticeRoute::Raise);
}
#[test]
fn password_refusal_identifies_the_field() {
    use crate::app::{PasswordIssue::*, password_problem};
    assert_eq!(password_problem(true, true, false), Some(Empty));
    assert_eq!(password_problem(false, false, false), Some(Mismatch));
    assert_eq!(password_problem(false, true, true), None);
}
#[test]
fn unsupported_update_explains_installation() {
    assert_eq!(crate::update::update_reason(true, false), "ui-update-install-required");
    assert_eq!(crate::update::update_reason(false, false), "ui-update-off");
}
#[test]
fn bare_recorder_keys_cancel_or_clear() {
    use crate::shortcuts::{RecordKey::*, record_key};
    for (key, bare, conflict, result) in [
        ("escape", true, true, Cancel),
        ("delete", true, true, Ignore),
        ("delete", true, false, Clear),
        ("backspace", false, false, Check),
    ] {
        assert_eq!(record_key(key, bare, conflict), result);
    }
}

#[test]
fn lock_rules() {
    use crate::app::{LockTrigger::*, should_lock};
    for (trigger, password, minutes, sleep, secs, expected) in [
        (Idle, false, 1, true, 60, false),
        (Sleep, false, 1, true, 0, false),
        (ScreenLocked, false, 1, true, 0, false),
        (Idle, true, 0, true, 3600, false),
        (Idle, true, 1, false, 59, false),
        (Idle, true, 1, false, 60, true),
        (Sleep, true, 0, false, 0, false),
        (ScreenLocked, true, 1, false, 60, false),
        (Sleep, true, 0, true, 0, true),
        (ScreenLocked, true, 0, true, 0, true),
    ] {
        assert_eq!(should_lock(trigger, password, minutes, sleep, secs), expected);
    }
}

#[test]
fn recovery_file_is_trimmed_and_bounded() {
    let data = format!("  {}outside", "w".repeat(4094));
    assert_eq!(crate::app::read_words(data.as_bytes()).unwrap().len(), 4094);
}
