//! In the table of `merge` the author of a package is its version and agent, which tells equal versions apart.

use super::super::testing::{bundle, manifest};
use super::*;
use crate::app::{App, BootState};
use crate::backend::BackendError;
use crate::backend::mock::{MockBackend, MockScenario, method};
use crate::settings::{QuickClick, ThemeOption};
use crate::testing::{Recorder, make, start};
use PluginSource::{File, Official};
use rokan_term::vte::ansi::Rgb;
use serde_json::{Value, json};

const NIGHT: &[u8] = br##"{"format":1,"name":"Night","terminal":{"background":"#010203"}}"##;

fn local_plugin(id: &str, version: &str, origin: PluginSource) -> Arc<Bundle> {
    let more = json!({
        "id": id, "version": version, "name": {"en": "Demo", "zh-Hans": "示例"}, "themes": ["night.json", "odd.json"],
        "commands": [{"name": {"en": "Logs"}, "command": "docker logs "}]
    });
    bundle(manifest(more), &[("night.json", NIGHT), ("odd.json", b"{}")], origin)
}

fn stored(b: &Bundle) -> (String, Vec<u8>) {
    (format!("{}{}{ARCHIVE}", dir(b.origin), b.package.manifest.id), b.bytes.to_vec())
}

fn listed(app: &App) -> Vec<(String, PluginSource, Option<String>)> {
    let version = |b: Arc<Bundle>| b.package.manifest.version.clone();
    app.library.installed().into_iter().map(|p| (p.id, p.source, p.bundle.map(version))).collect()
}

fn background(app: &App) -> Rgb {
    app.settings().palette().background
}

fn saved_theme(mock: &MockBackend) -> Value {
    serde_json::from_slice::<Value>(&mock.settings().unwrap()).unwrap()["theme"].clone()
}

const DARK: Rgb = Rgb { r: 1, g: 2, b: 3 };

#[test]
fn the_newest_package_this_version_can_run_is_offered_and_the_installed_one_stays() {
    let package = |(version, agent, origin): (&str, &str, PluginSource)| {
        let author = format!("{version} {agent}");
        let more = json!({"version": version, "agent": agent, "author": author, "commands": [{"name": {"en": "A"}, "command": "a"}]});
        bundle(manifest(more), &[], origin)
    };
    let official = |version, agent| (version, agent, Official);
    let none = Vec::new;
    for (name, embedded, catalog, local, offered, installed) in [
        ("embedded only", vec![official("1.0.0", "1.0.0")], none(), none(), Some("1.0.0 1.0.0"), None),
        (
            "newer in the catalog",
            vec![official("1.0.0", "1.0.0")],
            vec![official("1.1.0", "2.0.0")],
            none(),
            Some("1.1.0 2.0.0"),
            None,
        ),
        (
            "older in the catalog",
            vec![official("1.10.0", "1.0.0")],
            vec![official("1.9.0", "1.0.0")],
            none(),
            Some("1.10.0 1.0.0"),
            None,
        ),
        (
            "the same version",
            vec![official("1.0.0", "1.0.0")],
            vec![official("1.0.0", "1.1.0")],
            none(),
            Some("1.0.0 1.0.0"),
            None,
        ),
        (
            "for a newer Rokan",
            vec![official("1.0.0", "1.0.0")],
            vec![official("1.2.0", "2.0.1"), official("1.1.0", "2.0.0")],
            none(),
            Some("1.1.0 2.0.0"),
            None,
        ),
        ("only for a newer Rokan", none(), vec![official("1.0.0", "3.0.0")], none(), None, None),
        (
            "installed and outdated",
            vec![official("1.0.0", "1.0.0")],
            vec![official("1.1.0", "1.0.0")],
            vec![official("1.0.0", "1.0.0")],
            Some("1.1.0 1.0.0"),
            Some((Official, "1.0.0")),
        ),
        (
            "no longer offered",
            none(),
            none(),
            vec![official("1.0.0", "1.0.0")],
            None,
            Some((Official, "1.0.0")),
        ),
        (
            "both sources",
            none(),
            none(),
            vec![("2.0.0", "1.0.0", File), official("1.0.0", "1.0.0")],
            None,
            Some((Official, "1.0.0")),
        ),
        (
            "both sources, the other order",
            none(),
            none(),
            vec![official("1.0.0", "1.0.0"), ("2.0.0", "1.0.0", File)],
            None,
            Some((Official, "1.0.0")),
        ),
        (
            "a file whose id became official",
            vec![official("1.0.0", "1.0.0")],
            none(),
            vec![("0.9.0", "1.0.0", File)],
            Some("1.0.0 1.0.0"),
            Some((File, "0.9.0")),
        ),
    ] {
        let packages = |list: Vec<_>| list.into_iter().map(package).collect::<Vec<_>>();
        let here = packages(local).into_iter().map(|b| LocalPlugin {
            id: "demo".into(),
            source: b.origin,
            bundle: Some(b),
        });
        let (shown, used) = merge(&packages(embedded), &packages(catalog), here.collect(), "2.0.0");
        assert_eq!(
            shown.iter().map(|b| b.package.manifest.author.as_str()).collect::<Vec<_>>(),
            Vec::from_iter(offered),
            "{name}"
        );
        let used: Vec<_> = used
            .iter()
            .map(|p| (p.source, p.bundle.as_ref().unwrap().package.manifest.version.as_str()))
            .collect();
        assert_eq!(used, Vec::from_iter(installed), "{name}");
    }
}

#[tokio::test]
async fn installed_plugins_add_themes_and_commands_until_they_are_removed() {
    let (app, mock, rec) = make(MockScenario::FirstRun).await;
    let settings = app.settings();
    settings
        .save_quick_command(None, "Mine".into(), "docker ps".into(), "z".into(), QuickClick::Execute)
        .await
        .unwrap();
    let before = rec.changed().len();
    app.library.install(local_plugin("demo", "1.0.0", File)).await.unwrap();
    assert!(rec.changed()[before..].contains(&ModelId::Settings));

    let option = |name: &str, title: &str, valid, group: Option<&str>| ThemeOption {
        name: name.into(),
        title: title.into(),
        valid,
        group: group.map(Into::into),
    };
    let night = option("demo/night", "Night", true, Some("Demo"));
    assert_eq!(settings.state().themes[1..], [night, option("demo/odd", "demo/odd", false, Some("Demo"))]);
    let groups = settings.quick_groups("DOCKER".into());
    assert_eq!(
        groups.iter().map(|g| (g.title.as_str(), g.plugin)).collect::<Vec<_>>(),
        [("z", false), ("Demo", true)]
    );
    let command = &groups[1].items[0];
    assert_eq!(
        (command.command.as_str(), command.name.as_str(), command.click),
        ("docker logs ", "Logs", QuickClick::Fill)
    );
    assert!(settings.quick_groups("Demo".into()).iter().all(|g| g.plugin) && settings.quick_groups("none".into()).is_empty());
    let found = app.commands().search("docker".into());
    assert_eq!(found.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["docker ps", "docker logs "]);
    let edit = settings.save_quick_command(Some(command.id.clone()), "x".into(), "x".into(), String::new(), QuickClick::Execute);
    assert!(edit.await.is_err());
    assert_eq!(settings.quick_commands().len(), 1, "they are not the user's");

    settings.set_theme("demo/night".into()).await.unwrap();
    assert_eq!((background(&app), saved_theme(&mock)), (DARK, json!("demo/night")));
    app.library.install(local_plugin("demo", "1.1.0", File)).await.unwrap();
    assert_eq!((listed(&app), background(&app)), (vec![("demo".into(), File, Some("1.1.0".into()))], DARK));
    app.library.remove("demo").await.unwrap();
    assert_eq!((settings.state().theme.as_str(), saved_theme(&mock)), ("dark", json!("dark")));
    assert_ne!(background(&app), DARK);
    assert_eq!((settings.state().themes.len(), settings.quick_groups(String::new()).len()), (1, 1));
    assert!(listed(&app).is_empty() && mock.plugin_file("local/file/demo.tar.gz").is_none());
}

#[tokio::test]
async fn plugins_are_read_with_the_user_themes_even_while_locked() {
    let mock = MockBackend::new(MockScenario::Locked);
    let demo = local_plugin("demo", "1.0.0", Official);
    let other = local_plugin("other", "1.0.0", File);
    let host = bundle(manifest(json!({"id": "host"})), &[], File);
    let wrong_id = (format!("local/file/wrong{ARCHIVE}"), demo.bytes.to_vec());
    let mut cut = stored(&other);
    cut.1.pop();
    for (name, bytes) in [stored(&demo), cut, stored(&host), wrong_id, ("local/file/.demo.tar.gz.tmp".into(), vec![])] {
        mock.set_plugin_file(&name, bytes);
    }
    mock.set_settings(Some(br#"{"format":1,"theme":"demo/night","welcome_done":true}"#.to_vec()));
    let (app, _rec) = start(mock.clone(), "en").await;
    assert!(app.state().lock.locked);
    assert_eq!(background(&app), DARK);
    assert!(app.settings().quick_groups(String::new()).is_empty());
    let damaged = |id: &str| (id.to_owned(), File, None);
    assert_eq!(
        listed(&app),
        [
            ("demo".into(), Official, Some("1.0.0".into())),
            damaged("host"),
            damaged("other"),
            damaged("wrong")
        ]
    );

    app.library.remove("other").await.unwrap();
    assert_eq!(listed(&app).len(), 3);
    assert_eq!(app.settings().state().theme, "demo/night", "another plugin");
}

#[tokio::test]
async fn a_theme_of_a_plugin_that_is_not_here_stays_chosen() {
    let mock = MockBackend::new(MockScenario::FirstRun);
    mock.set_settings(Some(br#"{"format":1,"theme":"demo/night"}"#.to_vec()));
    mock.fail_next(method::PLUGIN_FILES, BackendError::Unavailable);
    let (app, _rec) = start(mock.clone(), "en").await;
    let settings = app.settings();
    assert_eq!((app.state().boot, settings.state().theme.as_str()), (BootState::Ready, "demo/night"));
    assert_ne!(background(&app), DARK);
    assert_eq!(app.library.offered().len(), embedded().len());
    app.library.install(local_plugin("other", "1.0.0", File)).await.unwrap();
    app.library.remove("demo").await.unwrap();
    app.library.remove("other").await.unwrap();
    settings.set_ui_scale(110).await.unwrap();
    assert_eq!(saved_theme(&mock), "demo/night");
    app.library.install(local_plugin("demo", "1.0.0", File)).await.unwrap();
    assert_eq!(background(&app), DARK);
}

#[tokio::test]
async fn one_package_stands_for_an_id_and_files_never_take_an_official_one() {
    let (app, mock, _rec): (_, _, Arc<Recorder>) = make(MockScenario::FirstRun).await;
    let install = |b: Arc<Bundle>| app.library.install(b);
    let refused = |b: &Bundle| app.library.admit_file(b).unwrap_err();
    install(local_plugin("demo", "2.0.0", File)).await.unwrap();
    let older = local_plugin("demo", "1.0.0", File);
    assert_eq!(refused(&older), PluginFault::Older { installed: "2.0.0".into() });
    assert!(install(older).await.is_err());
    assert_eq!(refused(&local_plugin("catppuccin", "9.0.0", File)), PluginFault::Official);
    let agent = json!({"agent": "99.0.0", "commands": [{"name": {"en": "A"}, "command": "a"}]});
    let reason = PluginUnsupported::AgentVersion { needs: "99.0.0".into() };
    assert_eq!(refused(&bundle(manifest(agent), &[], File)), PluginFault::Unsupported { reason });

    install(local_plugin("demo", "1.0.0", Official)).await.unwrap();
    assert_eq!(listed(&app), [("demo".into(), Official, Some("1.0.0".into()))]);
    let held = |source: &str| mock.plugin_file(&format!("local/{source}/demo.tar.gz")).is_some();
    assert!(held("official") && !held("file"));
    assert_eq!(refused(&local_plugin("demo", "3.0.0", File)), PluginFault::Official);

    mock.fail_next(method::SAVE_PLUGIN_FILE, BackendError::Unavailable);
    assert!(install(local_plugin("demo", "1.1.0", Official)).await.is_err());
    mock.fail_next(method::SAVE_PLUGIN_FILE, BackendError::Unavailable);
    assert!(app.library.remove("demo").await.is_err());
    assert_eq!(listed(&app), [("demo".into(), Official, Some("1.0.0".into()))]);
}

#[tokio::test]
async fn the_embedded_plugins_of_this_computer_work_whole() {
    let (app, _mock, _rec) = make(MockScenario::FirstRun).await;
    for b in app.library.offered().into_iter().filter(|b| b.package.manifest.is_local()) {
        app.library.install(b).await.unwrap();
    }
    let settings = app.settings();
    let themes = settings.state().themes;
    assert!(themes.len() == 4 && themes.iter().all(|t| t.valid), "{themes:?}");
    let groups = settings.quick_groups(String::new());
    assert_eq!(groups.len(), 1);
    assert!(groups[0].items.iter().any(|item| item.command.ends_with(' ')));
}
