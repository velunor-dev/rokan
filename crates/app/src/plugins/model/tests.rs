//! The hosts are those of `MockPluginsScene`. `prod-web-01` and `prod-web-02` have no plugins, `prod-db-01` and
//! `test-api-01` have PostgreSQL and an older Redis, `nas-home` has no agent. Three more are saved and not connected.
//! A line belongs to its host, so a host that stays keeps it when others come and go.

use super::super::confirm::FILE_RENDERS;
use super::super::list::PluginButton;
use super::super::testing::{bundle, manifest};
use super::*;
use crate::activity::ActivityKind;
use crate::app::App;
use crate::backend::mock::{MockBackend, MockPluginsScene, MockRun, MockScenario, SHOWCASE_HOSTS, TEST_PASSWORD, method};
use crate::backend::{BackendError, Installed};
use crate::i18n::t;
use crate::manage::{ManageDot, ManageStatus};
use crate::monitor::Watched;
use crate::testing::{agent, make, seconds, settle, turn, until};
use rokan_core::collect::manage::ManageError;
use rokan_core::collect::plugins::{InstalledPlugin, PluginCause, PluginFailure, PluginFault, PluginRows, PluginState, PluginStep, PluginTask};
use rokan_core::ssh::Line;
use serde_json::json;

use PluginCommand::*;

struct Net {
    app: Arc<App>,
    mock: Arc<MockBackend>,
    plugins: Arc<Plugins>,
    hosts: Vec<Uuid>,
}

const WEB: usize = 0;
const SECOND: usize = 1;
const DB: usize = 2;
const API: usize = 3;
const NAS: usize = 4;

async fn net(scene: MockPluginsScene) -> Net {
    let (app, mock, _) = make(MockScenario::Overview).await;
    let _ = app.mock.set(mock.clone());
    assert!(app.mock_plugins_page(scene).await);
    let hosts = [0, 8, 1, 10, 7].map(|place| SHOWCASE_HOSTS[place]).into();
    let net = Net {
        plugins: app.plugins(),
        app,
        mock,
        hosts,
    };
    net.connect(1, &[WEB, SECOND, DB, API, NAS]).await;
    net.plugins.open();
    seconds(2).await;
    net
}

impl Net {
    async fn connect(&self, seq: u64, hosts: &[usize]) {
        let watched = |&i: &usize| {
            let token = i as u64 + 1;
            (self.hosts[i], Watched { token, line: Line(token) })
        };
        self.app.monitor().sessions(seq, hosts.iter().map(watched).collect());
        seconds(8).await;
    }

    fn id(&self, host: usize) -> String {
        self.hosts[host].to_string()
    }

    fn run(&self, id: &str, command: PluginCommand, host: Option<usize>) {
        self.plugins.run(id.into(), command, host.map(|host| self.id(host)));
    }

    fn install(&self) -> PluginInstall {
        match self.plugins.dialog() {
            Some(PluginsDialog::Install { confirm }) => confirm,
            other => panic!("{other:?}"),
        }
    }

    fn refused(&self) -> (u64, String, String, Option<String>) {
        match self.plugins.dialog() {
            Some(PluginsDialog::Refused { ticket, title, message, raw }) => (ticket, title, message, raw),
            other => panic!("{other:?}"),
        }
    }

    fn target(&self, host: usize) -> PluginTarget {
        let id = self.id(host);
        self.install().targets.into_iter().find(|target| target.host == id).unwrap()
    }

    async fn confirm(&self, id: &str, hosts: &[usize], ports: Vec<u32>) {
        self.run(id, Install, None);
        let ticket = self.install().confirm.ticket;
        seconds(1).await;
        hosts.iter().for_each(|&host| self.plugins.set_target(ticket, self.id(host), true));
        seconds(3).await;
        assert!(self.install().confirm.ready, "{:?}", self.install());
        self.plugins.answer(ticket, true, ports);
        assert_eq!(self.plugins.dialog(), None);
    }

    fn entry(&self, id: &str) -> PluginEntry {
        self.plugins.view().rows.into_iter().find(|row| row.id == id).unwrap()
    }

    fn detail(&self, id: &str) -> PluginDetail {
        self.plugins.select(Some(id.into()));
        self.plugins.view().detail.unwrap()
    }

    fn row(&self, id: &str, host: usize) -> Option<PluginHostRow> {
        let host = self.id(host);
        self.detail(id).hosts.unwrap().rows.into_iter().find(|row| row.host == host)
    }

    fn has(&self, id: &str, host: usize) -> Option<InstalledPlugin> {
        self.mock.plugins(self.hosts[host]).into_iter().find(|p| p.id == id)
    }

    fn asked(&self, what: &str, host: usize) -> usize {
        let start = format!("{} {} {what}", method::MANAGE, self.hosts[host]);
        self.mock.calls().iter().filter(|call| call.starts_with(&start)).count()
    }

    fn activity(&self) -> Vec<ActivityKind> {
        let kinds = self.app.activity().state().entries.into_iter().map(|e| e.kind);
        kinds.filter(|kind| *kind != ActivityKind::AlertRaised).collect()
    }
}

fn commands(buttons: &[PluginButton]) -> Vec<(PluginCommand, &str)> {
    buttons.iter().map(|b| (b.command, b.title.as_str())).collect()
}

fn titles(terms: &[super::super::confirm::PluginTerm]) -> Vec<(&str, &str)> {
    terms.iter().map(|t| (t.label.as_str(), t.text.as_str())).collect()
}

fn broken(step: PluginStep) -> MockRun {
    MockRun {
        failure: Some(PluginFailure {
            step,
            cause: PluginCause::Interrupted,
        }),
        ..MockRun::default()
    }
}

#[tokio::test(start_paused = true)]
async fn one_row_for_a_plugin_whatever_has_it() {
    let net = net(MockPluginsScene::Home).await;
    let view = net.plugins.view();
    let rows: Vec<_> = view
        .rows
        .iter()
        .map(|r| (r.id.as_str(), r.place.as_str(), r.source.as_str(), r.status.as_str(), r.note.as_deref(), r.dot))
        .collect();
    assert_eq!(
        rows,
        [
            ("postgresql", "Host", "Official", "2 hosts", None, ManageDot::Ok),
            ("redis", "Host", "Official", "2 hosts", Some("Update available"), ManageDot::Ok),
            ("node-exporter", "Host", "Local file", "1 host", None, ManageDot::Ok),
            ("catppuccin", "This computer", "Official", "Installed", None, ManageDot::Ok),
            ("docker-commands", "This computer", "Official", "Not installed", None, ManageDot::Offline),
        ]
    );
    let buttons: Vec<_> = view.rows.iter().map(|r| r.button.as_ref().map(|b| b.title.as_str())).collect();
    assert_eq!(buttons, [Some("Install…"), Some("Update…"), None, None, Some("Install")]);
    let counts = PluginCounts {
        all: 5,
        installed: 4,
        updates: 1,
        hosts: 3,
        local: 2,
    };
    assert_eq!((view.counts, view.catalog, view.checking, view.issue), (counts, true, false, None));
    assert!(view.checked.unwrap().starts_with("Plugin catalog checked "));

    let shown = || net.plugins.view().rows.into_iter().map(|r| r.id).collect::<Vec<_>>();
    for (filter, ids) in [
        (PluginFilter::Installed, vec!["postgresql", "redis", "node-exporter", "catppuccin"]),
        (PluginFilter::Updates, vec!["redis"]),
        (PluginFilter::Hosts, vec!["postgresql", "redis", "node-exporter"]),
        (PluginFilter::Local, vec!["catppuccin", "docker-commands"]),
    ] {
        net.plugins.set_filter(filter);
        assert_eq!(shown(), ids);
    }
    net.plugins.set_query("red".into());
    assert_eq!(net.plugins.view().empty.as_deref(), Some("No matching plugins"));
    net.plugins.set_filter(PluginFilter::All);
    assert_eq!((shown(), net.plugins.view().counts), (vec!["redis".to_owned()], counts));
}

#[tokio::test(start_paused = true)]
async fn an_official_plugin_stands_before_a_file_with_its_id() {
    let net = net(MockPluginsScene::Home).await;
    let of = |id: &str, version: &str| {
        let b = bundle(
            manifest(json!({"id": id, "version": version, "name": {"en": version}})),
            &[],
            PluginSource::File,
        );
        let mut p = net.has("node-exporter", DB).unwrap();
        p.id = id.into();
        let r = p.current.as_mut().unwrap();
        (r.version, r.manifest) = (version.into(), String::from_utf8(b.package.manifest_json.clone()).unwrap());
        p
    };
    for (host, new) in [
        (WEB, vec![of("postgresql", "0.5.0"), of("other", "1.9.0")]),
        (SECOND, vec![of("other", "1.10.0")]),
    ] {
        net.mock.edit_plugins(net.hosts[host], |list| *list = new);
    }
    net.plugins.check();
    seconds(2).await;
    let row = net.entry("postgresql");
    assert_eq!(
        (row.name.as_str(), row.source.as_str(), row.status.as_str(), row.note),
        ("PostgreSQL", "Official", "3 hosts", None)
    );
    let row = net.entry("other");
    assert_eq!(
        (row.name.as_str(), row.source.as_str(), row.status.as_str()),
        ("1.10.0", "Local file", "2 hosts")
    );
    assert_eq!(net.row("other", WEB).unwrap().text, "1.9.0", "no choice of its software");
    assert!(net.detail("other").buttons.is_empty() && net.detail("other").menu.is_empty());
}

#[tokio::test(start_paused = true)]
async fn the_detail_of_a_plugin_for_hosts() {
    let net = net(MockPluginsScene::Home).await;
    let detail = net.detail("postgresql");
    assert_eq!(commands(&detail.buttons), [(Install, "Install on Hosts…")]);
    let hosts = detail.hosts.unwrap();
    let rows: Vec<_> = hosts.rows.iter().map(|r| (r.name.as_str(), r.text.as_str(), r.alert)).collect();
    assert_eq!(rows, [("prod-db-01", "System packages", false), ("test-api-01", "18 · official source", false)]);
    assert_eq!(hosts.note.as_deref(), Some("3 more hosts are not connected and not listed"));
    assert_eq!(
        titles(&detail.effects),
        [
            ("Install system packages", "postgresql, postgresql-server"),
            ("Add the package source", "when the official source is selected"),
            ("Manage services", "postgresql.service"),
            ("Use ports", "5432/TCP"),
            ("Run scripts as root", "Yes")
        ]
    );
    let facts = [
        ("Plugin Version", "1.1.0"),
        ("Author", "Rokan"),
        ("Source", "Official"),
        ("Supports", "apt, dnf, pacman"),
    ];
    assert_eq!(titles(&detail.facts), facts);

    let detail = net.detail("redis");
    assert_eq!(commands(&detail.buttons), [(Update, "Update…"), (Install, "Install on Hosts…")]);
    let rows: Vec<_> = detail.hosts.unwrap().rows.into_iter().map(|r| r.text).collect();
    assert_eq!(rows, ["8.10 · Update available", "System packages · Update available"]);

    let connected = [WEB, SECOND, API, NAS];
    net.connect(2, &connected).await;
    assert!(net.row("redis", DB).is_none(), "a host that is gone is not listed");
    assert_eq!((net.entry("redis").status.as_str(), net.plugins.view().counts.hosts), ("1 host", 2));
    net.connect(3, &[WEB, SECOND, DB, API, NAS]).await;
    assert!(net.row("redis", DB).is_some());
    net.plugins.select(Some("nothing".into()));
    assert_eq!((net.plugins.view().selected, net.plugins.view().detail), (None, None));
}

#[tokio::test(start_paused = true)]
async fn a_plugin_of_this_computer_comes_and_goes() {
    let net = net(MockPluginsScene::Home).await;
    let detail = net.detail("catppuccin");
    assert_eq!((commands(&detail.buttons), detail.hosts.is_some()), (vec![(Uninstall, "Remove")], false));
    let mocha = ["#1E1E2E", "#CDD6F4", "#F38BA8", "#A6E3A1", "#89B4FA"].map(str::to_owned);
    assert_eq!((detail.themes.len(), &detail.themes[0].colors), (3, &mocha.to_vec()), "{:?}", detail.themes);
    assert!(detail.themes[0].title.contains("Mocha"));
    assert_eq!(titles(&detail.effects), [("Runs code", "No"), ("Uses the network", "No")]);
    assert_eq!(net.detail("docker-commands").commands.len(), 12);

    net.run("docker-commands", Install, None);
    settle(&net.app).await;
    assert_eq!((net.entry("docker-commands").status.as_str(), net.plugins.dialog()), ("Installed", None));

    net.app.settings().set_theme("catppuccin/mocha".into()).await.unwrap();
    assert_eq!(commands(&net.detail("catppuccin").buttons), [(Uninstall, "Remove…")]);
    net.run("catppuccin", Uninstall, None);
    let Some(PluginsDialog::Remove { ticket, title, message, .. }) = net.plugins.dialog() else {
        panic!()
    };
    assert!(title.contains("Catppuccin") && message.contains("Mocha"), "{message}");
    net.plugins.answer(ticket, true, vec![]);
    settle(&net.app).await;
    assert_eq!(
        (net.entry("catppuccin").status.as_str(), net.app.settings().state().theme.as_str()),
        ("Not installed", "dark")
    );
    net.run("docker-commands", Uninstall, None);
    settle(&net.app).await;
    assert_eq!((net.plugins.dialog(), net.plugins.view().counts.installed), (None, 3), "nothing uses it");
}

#[tokio::test(start_paused = true)]
async fn every_host_ends_on_its_own() {
    let net = net(MockPluginsScene::Home).await;
    net.mock.edit_plugins(net.hosts[API], Vec::clear);
    net.plugins.check();
    seconds(2).await;
    let gate = net.mock.gate(method::UPLOAD, 1);
    net.mock.fail_next(method::UPLOAD, BackendError::Unavailable);
    net.mock.hold_plugin_run(net.hosts[SECOND], PluginStep::Packages);
    net.run("postgresql", Install, None);
    let ticket = net.install().confirm.ticket;
    turn().await;
    [WEB, SECOND, API].iter().for_each(|&host| net.plugins.set_target(ticket, net.id(host), true));
    seconds(3).await;
    net.mock.start_foreign_run(net.hosts[SECOND], "redis", PluginTask::Install);
    net.plugins.answer(ticket, true, vec![]);
    gate.entered().await;
    assert_eq!(net.plugins.dialog(), None, "the work goes on without it");
    let row = net.entry("postgresql");
    assert_eq!((row.status.as_str(), row.busy, row.button), ("Installing · 0 of 3", true, None));
    assert_eq!(net.row("postgresql", WEB).unwrap().text, "Uploading the package");

    net.app.monitor().sessions(
        2,
        [SECOND, DB, API, NAS]
            .map(|i| {
                (
                    net.hosts[i],
                    Watched {
                        token: i as u64 + 1,
                        line: Line(i as u64 + 1),
                    },
                )
            })
            .into(),
    );
    gate.release();
    seconds(45).await;
    let web = net.row("postgresql", WEB).unwrap();
    assert_eq!((web.text.as_str(), web.alert, web.busy), ("Installation failed", true, false));
    assert!(web.note.as_ref().unwrap().contains("prod-web-01"), "{web:?}");
    assert_eq!(
        web.note,
        Some(crate::i18n::tf("talk-lost", &[("name", crate::i18n::Arg::Str("prod-web-01".into()))]))
    );
    let second = net.row("postgresql", SECOND).unwrap();
    assert_eq!(
        second.note,
        Some(crate::i18n::tf("talk-busy", &[("name", crate::i18n::Arg::Str("prod-web-02".into()))]))
    );
    assert_eq!(second.button.unwrap().command, Retry);
    assert_eq!(net.row("postgresql", API).unwrap().text, "System packages");
    let row = net.entry("postgresql");
    assert_eq!(
        (row.status.as_str(), row.note.as_deref(), row.dot),
        ("2 hosts", Some("2 failed"), ManageDot::Alert)
    );
    assert!(net.has("postgresql", WEB).is_none() && net.has("postgresql", SECOND).is_none());

    net.mock.release_plugin_run(net.hosts[SECOND]);
    seconds(5).await;
    net.run("postgresql", Retry, Some(SECOND));
    seconds(8).await;
    assert_eq!(net.row("postgresql", SECOND).unwrap().text, "System packages");
    net.connect(3, &[WEB, SECOND, DB, API, NAS]).await;
    net.run("postgresql", Retry, Some(WEB));
    seconds(8).await;
    assert_eq!((net.entry("postgresql").status.as_str(), net.entry("postgresql").note), ("4 hosts", None));
}

#[tokio::test(start_paused = true)]
async fn one_failure_leaves_the_others() {
    let net = net(MockPluginsScene::Installing).await;
    net.mock.edit_plugins(net.hosts[API], Vec::clear);
    net.plugins.check();
    seconds(2).await;
    net.confirm("postgresql", &[WEB, SECOND, API], vec![]).await;
    seconds(8).await;
    let web = net.row("postgresql", WEB).unwrap();
    assert_eq!((web.text.as_str(), web.busy), ("Install system packages", true));
    let second = net.row("postgresql", SECOND).unwrap();
    assert_eq!((second.text.as_str(), second.alert, second.button), ("Installation failed", true, None));
    assert_eq!(net.entry("postgresql").status, "Installing · 2 of 3");
    let order: Vec<_> = net.detail("postgresql").hosts.unwrap().rows.into_iter().map(|r| r.name).collect();
    assert_eq!(order, ["prod-web-01", "prod-web-02", "prod-db-01", "test-api-01"]);
    let error = net.app.monitor().uninstall_agent(net.id(WEB), false).await.unwrap_err();
    assert!(error.to_string().contains("PostgreSQL"), "{error}");
    net.mock.release_plugin_run(net.hosts[WEB]);
    seconds(5).await;
    let row = net.entry("postgresql");
    assert_eq!((row.status.as_str(), row.note.as_deref()), ("3 hosts", Some("1 failed")));
    let mut activity = net.activity();
    activity.sort_by_key(|kind| format!("{kind:?}"));
    use ActivityKind::*;
    assert_eq!(
        activity,
        [
            ManagementDone,
            ManagementDone,
            ManagementFailed,
            ManagementStarted,
            ManagementStarted,
            ManagementStarted
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn another_choice_starts_the_countdown_over() {
    let net = net(MockPluginsScene::Home).await;
    net.run("postgresql", Install, None);
    let first = net.install();
    let ticket = first.confirm.ticket;
    let names: Vec<_> = first.targets.iter().map(|t| (t.name.as_str(), t.note.as_str(), t.on)).collect();
    assert_eq!(names.len(), 8);
    assert!(first.targets.iter().all(|t| !t.on) && first.target_count == "0 selected");
    seconds(3).await;
    assert!(!net.install().confirm.ready, "no host was chosen");
    let action = |text: &str| assert_eq!(net.install().confirm.action, text);
    net.plugins.set_target(ticket, net.id(WEB), true);
    action("Install on 1 host (3)");
    seconds(2).await;
    action("Install on 1 host (1)");
    net.plugins.set_target(ticket, net.id(SECOND), true);
    action("Install on 2 hosts (3)");
    seconds(2).await;
    action("Install on 2 hosts (1)");
    net.plugins.answer(ticket, true, vec![]);
    assert!(net.plugins.dialog().is_some(), "too early is not an answer");
    net.plugins.set_version(ticket, 2);
    action("Install on 2 hosts (3)");
    let view = net.install();
    let versions = view.versions.unwrap();
    assert_eq!(
        (versions.selected, versions.choices[0].title.as_str(), versions.choices[2].title.as_str()),
        (2, "System packages", "18 · official source")
    );
    assert!(titles(&view.confirm.effects).contains(&("Install system packages", "postgresql-18")));
    seconds(2).await;
    net.plugins.set_version(ticket, 2);
    net.plugins.set_target(ticket, net.id(SECOND), true);
    action("Install on 2 hosts (1)");
    seconds(1).await;
    let view = net.install();
    assert!(view.confirm.ready && view.target_count == "2 selected");
    net.plugins.answer(ticket + 1, true, vec![]);
    net.plugins.answer(ticket, true, vec![]);
    net.plugins.answer(ticket, true, vec![]);
    seconds(8).await;
    for host in [WEB, SECOND] {
        assert_eq!(net.row("postgresql", host).unwrap().text, "18 · official source");
        let release = net.has("postgresql", host).unwrap().current.unwrap();
        assert_eq!((release.source_version.as_deref(), release.scripts_ok), (Some("18"), true));
        assert_eq!(net.asked("manage.plugin_install", host), 1, "a ticket counts once");
        assert!(net.mock.uploads(net.hosts[host]).is_empty());
    }
}

#[tokio::test(start_paused = true)]
async fn a_host_that_becomes_free_starts_the_countdown_over() {
    let net = net(MockPluginsScene::Installing).await;
    net.confirm("postgresql", &[WEB], vec![]).await;
    net.run("redis", Install, None);
    let ticket = net.install().confirm.ticket;
    let _ = [WEB, SECOND].map(|host| net.plugins.set_target(ticket, net.id(host), true));
    seconds(4).await;
    let view = net.install();
    assert!(view.confirm.ready && view.target_count == "1 selected", "{view:?}");
    net.mock.release_plugin_run(net.hosts[WEB]);
    while net.install().target_count != "2 selected" {
        seconds(1).await;
    }
    assert!(!net.install().confirm.ready);
    net.plugins.answer(ticket, true, vec![]);
    assert!(net.plugins.dialog().is_some());
}

#[tokio::test(start_paused = true)]
async fn the_host_the_user_comes_from_is_chosen() {
    let net = net(MockPluginsScene::Home).await;
    net.app.open_plugins(net.id(SECOND));
    for chosen in [true, false] {
        net.plugins.open();
        net.run("redis", Install, None);
        seconds(2).await;
        assert_eq!((net.target(SECOND).on, net.target(WEB).on), (chosen, false));
        net.plugins.close(net.install().confirm.ticket);
    }
}

#[tokio::test(start_paused = true)]
async fn a_deleted_host_gets_nothing_more() {
    let net = net(MockPluginsScene::Home).await;
    net.confirm("postgresql", &[WEB, SECOND], vec![]).await;
    net.plugins.forget(&[net.hosts[WEB]]);
    seconds(8).await;
    assert_eq!([WEB, SECOND].map(|host| net.asked("manage.plugin_install", host)), [0, 1]);
}

#[tokio::test(start_paused = true)]
async fn a_host_says_why_it_cannot_be_chosen() {
    let choose = |net: &Net, version: Option<&str>| {
        net.run("redis", Install, None);
        let view = net.install();
        let choices = view.versions.unwrap().choices;
        let at = version.map_or(0, |version| choices.iter().find(|c| c.title.starts_with(version)).unwrap().index);
        net.plugins.set_version(view.confirm.ticket, at);
        view.confirm.ticket
    };
    let offline = "Not connected";
    for (scene, version, notes) in [
        (
            MockPluginsScene::Refusals,
            Some("8.4"),
            ["Has Redis 7.0", "Select 8.10", "Busy", "Has this package source", "Agent not installed"],
        ),
        (MockPluginsScene::Refusals, None, ["", "Select 8.10", "Busy", "", "Agent not installed"]),
        (
            MockPluginsScene::Systems,
            Some("8.4"),
            [
                "Needs apt, dnf or pacman",
                "No official source",
                "Official source has no 8.4",
                "Agent needs an update",
                "Agent not installed",
            ],
        ),
        (MockPluginsScene::Home, None, ["", "", "Installed", "Installed", "Agent not installed"]),
    ] {
        let net = net(scene).await;
        let ticket = choose(&net, version);
        seconds(2).await;
        let targets: Vec<_> = (0..5).map(|host| net.target(host)).collect();
        assert_eq!(targets.iter().map(|t| t.note.as_str()).collect::<Vec<_>>(), notes, "{scene:?}");
        assert!(targets.iter().all(|t| t.blocked != t.note.is_empty() && t.dot == ManageDot::Ok), "{targets:?}");
        let all = net.install().targets;
        assert!(all.iter().filter(|t| t.note == offline).all(|t| t.blocked && t.dot == ManageDot::Offline));
        assert_eq!(all.iter().filter(|t| t.note == offline).map(|t| t.os.as_str()).max(), Some("Ubuntu 22.04"));
        assert!(all.iter().skip_while(|t| t.note != offline).count() == 3, "they come last");
        for host in 0..5 {
            net.plugins.set_target(ticket, net.id(host), true);
        }
        let free = notes.iter().filter(|note| note.is_empty()).count();
        assert_eq!(net.install().target_count, format!("{free} selected"), "{scene:?}");
    }

    let net = net(MockPluginsScene::Refusals).await;
    let ticket = choose(&net, Some("8.10"));
    seconds(1).await;
    net.plugins.set_target(ticket, net.id(SECOND), true);
    assert!(net.target(SECOND).on);
    let version = net.install().versions.unwrap().selected;
    net.plugins.set_version(ticket, 0);
    net.plugins.set_version(ticket, version);
    assert!(!net.target(SECOND).on && !net.target(SECOND).blocked, "it is not chosen again by itself");
    net.plugins.set_version(ticket, 0);
    let detail = net.target(SECOND).detail.unwrap();
    assert!(detail.contains("/etc/apt/sources.list.d/"), "{detail}");
}

#[tokio::test(start_paused = true)]
async fn an_update_keeps_the_choice_of_the_host() {
    let net = net(MockPluginsScene::Home).await;
    net.run("redis", Update, None);
    seconds(1).await;
    let view = net.install();
    let notes: Vec<_> = view.targets.iter().map(|t| (t.name.as_str(), t.os.as_str(), t.note.as_str(), t.on)).collect();
    assert_eq!(
        notes,
        [
            ("prod-db-01", "Debian 12", "1.1.0 → 1.1.1 · 8.10 · official source", true),
            ("test-api-01", "Ubuntu 22.04", "1.1.0 → 1.1.1 · System packages", true)
        ]
    );
    let confirm = &view.confirm;
    assert!(confirm.wide && confirm.facts.is_empty() && view.versions.is_none() && confirm.ports.is_empty());
    assert_eq!(
        titles(&confirm.effects),
        [("Replace the key of the source", "packages.redis.io"), ("Run the script", "server.js")]
    );
    assert!(
        confirm.files_note.contains("1.1.0") && confirm.files_note.contains('4'),
        "{}",
        confirm.files_note
    );
    let changed: Vec<_> = confirm.files.files.iter().filter(|f| f.changed).map(|f| f.path.as_str()).collect();
    assert_eq!(changed, ["server.js", "plugin.json", "redis-deb.asc", "redis-rpm.asc"]);
    net.plugins.set_target(confirm.ticket, net.id(DB), false);
    assert_eq!(
        titles(&net.install().confirm.effects),
        [("Run the script", "server.js")],
        "it has no such source"
    );
    net.plugins.set_target(confirm.ticket, net.id(DB), true);
    seconds(3).await;
    assert_eq!(net.install().confirm.action, "Update 2 hosts");
    net.plugins.answer(confirm.ticket, true, vec![]);
    turn().await;
    assert_eq!(net.entry("redis").status, "Updating · 0 of 2");
    seconds(8).await;
    let version = |host| net.has("redis", host).unwrap().current.map(|r| (r.version, r.source_version)).unwrap();
    assert_eq!([version(DB), version(API)], [("1.1.1".into(), Some("8.10".into())), ("1.1.1".into(), None)]);
    assert_eq!((net.entry("redis").note, net.plugins.view().counts.updates), (None, 0));

    net.run("redis", Reinstall, Some(DB));
    seconds(3).await;
    let view = net.install();
    assert_eq!((view.targets.len(), view.confirm.effects_title), (1, t("plugin-confirm-will-install")));
    net.plugins.answer(view.confirm.ticket, true, vec![]);
    seconds(8).await;
    assert_eq!(version(DB), ("1.1.1".into(), Some("8.10".into())));
}

#[tokio::test(start_paused = true)]
async fn an_update_without_scripts_asks_nothing() {
    let net = net(MockPluginsScene::Home).await;
    let newer = json!({"id": "redis", "version": "1.2.0", "name": {"en": "Redis"}});
    net.app.library.sample(vec![bundle(manifest(newer), &[], PluginSource::Official)], 0, false);
    net.run("redis", Update, Some(API));
    assert_eq!(net.plugins.dialog(), None);
    seconds(8).await;
    let current = net.has("redis", API).unwrap().current.unwrap();
    assert_eq!((current.version.as_str(), current.scripts_ok), ("1.2.0", false));
    assert_eq!(net.has("redis", DB).unwrap().current.unwrap().version, "1.1.0", "only the one it was asked for");
}

#[tokio::test(start_paused = true)]
async fn what_the_agent_refuses_stays_with_the_host() {
    let plugin = |fault| ManageError::Plugin { fault };
    for (error, message, raw, again) in [
        (ManageError::Failed { message: "disk full".into() }, "ui-manage-failed", Some("disk full"), true),
        (plugin(PluginFault::State { state: None }), "plugin-dialog-changed-detail", None, false),
        (plugin(PluginFault::ScriptsNotConfirmed), "plugin-error-scripts", None, false),
    ] {
        let net = net(MockPluginsScene::Home).await;
        net.mock.refuse_plugin_request(net.hosts[WEB], error);
        net.confirm("postgresql", &[WEB], vec![]).await;
        seconds(2).await;
        let row = net.row("postgresql", WEB).unwrap();
        let words = [("name", crate::i18n::Arg::Str("PostgreSQL".into()))];
        assert_eq!((row.note, row.raw.as_deref()), (Some(crate::i18n::tf(message, &words)), raw));
        assert_eq!((row.button.is_some(), net.has("postgresql", WEB)), (again, None));
        assert!(net.mock.uploads(net.hosts[WEB]).is_empty() && net.activity().is_empty());
        assert_eq!(net.asked("manage.plugin_install", WEB), 1);
    }

    let net = net(MockPluginsScene::Home).await;
    net.mock.fail_next(method::UPLOAD, BackendError::Unavailable);
    net.confirm("postgresql", &[WEB], vec![]).await;
    seconds(2).await;
    let row = net.row("postgresql", WEB).unwrap();
    assert!(row.note.unwrap().contains("prod-web-01") && !row.open, "there is no page to open");
    assert_eq!(net.asked("manage.plugin_install", WEB), 0);
    net.confirm("postgresql", &[WEB], vec![]).await;
    seconds(8).await;
    assert!(!net.row("postgresql", WEB).unwrap().alert, "a new installation takes the place of a failed one");
}

#[tokio::test(start_paused = true)]
async fn a_lost_answer_is_not_asked_for_again() {
    let net = net(MockPluginsScene::Home).await;
    net.mock.lose_plugin_reply(net.hosts[WEB]);
    net.confirm("postgresql", &[WEB], vec![]).await;
    seconds(10).await;
    assert_eq!(net.asked("manage.plugin_install", WEB), 1);
    assert_eq!(net.row("postgresql", WEB).unwrap().text, "System packages");
    assert_eq!(net.activity(), [ActivityKind::ManagementDone, ActivityKind::ManagementStarted]);
}

#[tokio::test(start_paused = true)]
async fn what_changed_since_the_dialog_is_not_replaced() {
    let net = net(MockPluginsScene::Home).await;
    net.run("redis", Update, Some(DB));
    seconds(4).await;
    let gate = net.mock.gate(method::UPLOAD, 1);
    net.plugins.answer(net.install().confirm.ticket, true, vec![]);
    gate.entered().await;
    net.mock.edit_plugins(net.hosts[DB], |list| {
        list.iter_mut().for_each(|p| p.current.as_mut().unwrap().sha256 = "0".repeat(64))
    });
    gate.release();
    seconds(2).await;
    assert_eq!(net.asked("manage.plugin_install", DB), 0);
    let row = net.row("redis", DB).unwrap();
    assert!(row.alert && row.button.is_none() && row.note.unwrap().contains("another device"));
    net.plugins.check();
    seconds(2).await;
    assert!(!net.row("redis", DB).unwrap().alert, "the new state is known");
}

#[tokio::test(start_paused = true)]
async fn a_task_of_another_client_is_followed() {
    let net = net(MockPluginsScene::Home).await;
    net.mock.hold_plugin_run(net.hosts[WEB], PluginStep::Packages);
    net.mock.start_foreign_run(net.hosts[WEB], "redis", PluginTask::Install);
    net.plugins.open();
    seconds(3).await;
    let row = net.entry("redis");
    assert_eq!((row.status.as_str(), row.busy), ("Installing", true));
    assert_eq!(net.row("redis", WEB).unwrap().text, "Install system packages");
    net.mock.release_plugin_run(net.hosts[WEB]);
    seconds(4).await;
    assert_eq!((net.entry("redis").status.as_str(), net.activity().len()), ("3 hosts", 0));
}

#[tokio::test(start_paused = true)]
async fn a_lock_stops_following_and_the_host_goes_on() {
    let net = net(MockPluginsScene::Home).await;
    net.app.set_password(None, TEST_PASSWORD.into()).await.unwrap();
    net.mock.hold_plugin_run(net.hosts[WEB], PluginStep::Packages);
    let gate = net.mock.gate(method::UPLOAD, 2);
    net.confirm("postgresql", &[WEB, SECOND], vec![0]).await;
    gate.entered().await;
    seconds(2).await;
    net.run("redis", Install, None);
    net.app.lock().await;
    assert_eq!((net.plugins.view(), net.plugins.dialog()), (PluginsView::default(), None));
    gate.release();
    net.mock.release_plugin_run(net.hosts[WEB]);
    seconds(8).await;
    let p = net.has("postgresql", WEB).unwrap();
    assert_eq!(
        (p.state, net.has("postgresql", SECOND)),
        (PluginState::Installed, None),
        "the second was not told yet"
    );
    net.app.unlock(TEST_PASSWORD.into()).await;
    seconds(2).await;
    assert_eq!(net.activity(), [ActivityKind::ManagementInterrupted, ActivityKind::ManagementStarted]);
    assert_eq!(net.plugins.dialog(), None);
    net.plugins.open();
    seconds(2).await;
    assert_eq!(net.entry("postgresql").status, "3 hosts");
}

#[tokio::test(start_paused = true)]
async fn the_management_page_and_this_one_share_the_list() {
    let net = net(MockPluginsScene::Home).await;
    let manage = net.app.manage();
    manage.watch(net.id(WEB));
    seconds(2).await;
    assert_eq!(manage.state().status, ManageStatus::Available);
    manage.refresh(false).wait().await;
    assert!(manage.state().plugins_nav.is_empty());
    net.mock.hold_plugin_run(net.hosts[WEB], PluginStep::Packages);
    net.confirm("postgresql", &[WEB], vec![]).await;
    seconds(3).await;
    let nav = manage.state().plugins_nav;
    assert!(nav.len() == 1 && nav[0].busy, "{nav:?}");
    net.mock.release_plugin_run(net.hosts[WEB]);
    seconds(5).await;
    assert!(!manage.state().plugins_nav[0].busy && !net.entry("postgresql").busy);

    manage.select_plugin(Some("postgresql".into())).wait().await;
    manage.run_plugin_command("postgresql".into(), Uninstall).wait().await;
    let Some(crate::manage::PluginDialog::Uninstall { confirm }) = manage.plugin_dialog() else {
        panic!()
    };
    let work = manage.answer_plugin_uninstall(confirm.ticket, true, true, false, false);
    seconds(8).await;
    work.wait().await;
    assert_eq!((net.row("postgresql", WEB), manage.state().plugins_nav.len()), (None, 0));

    let library = net.app.library.version();
    let nav = |id: &str| manage.state().plugins_nav.into_iter().find(|p| p.id == id).unwrap().mark;
    manage.watch(net.id(DB));
    seconds(2).await;
    manage.refresh(false).wait().await;
    assert_eq!(nav("redis").as_deref(), Some("Update available"));
    let version = manage.state().plugins_version;
    net.app.library.sample(vec![], 0, false);
    assert!(net.app.library.version() > library && manage.state().plugins_version > version);
    assert_eq!(nav("redis"), None);
}

#[tokio::test(start_paused = true)]
async fn chosen_ports_are_opened_after_a_success() {
    let demo = |ports: &[(u16, &str)]| {
        let ports: Vec<_> = ports
            .iter()
            .map(|(port, kind)| json!({"label": {"en": "Demo"}, "port": port, "protocol": kind}))
            .collect();
        bundle(manifest(json!({"ports": ports})), &[], PluginSource::File)
    };
    let tcp = [(7001, "tcp"), (7002, "tcp")];
    for (case, ports, chosen, calls, note) in [
        ("all", tcp, vec![0, 1], vec!["apply", "confirm", "apply", "confirm"], None),
        ("one", tcp, vec![1, 9], vec!["apply", "confirm"], None),
        ("none", tcp, vec![], vec![], None),
        ("failed", tcp, vec![0], vec![], None),
        ("unreachable", tcp, vec![0, 1], vec!["apply", "revert"], Some("7001")),
        ("refused", tcp, vec![0, 1], vec!["apply"], Some("7001")),
    ] {
        let net = net(MockPluginsScene::Home).await;
        let web = net.hosts[WEB];
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("demo.tar.gz");
        std::fs::write(&path, &demo(&ports).bytes).unwrap();
        net.plugins.open_file(path.to_string_lossy().into_owned());
        until("offered", || net.plugins.dialog().is_some()).await;
        let ticket = net.install().confirm.ticket;
        turn().await;
        net.plugins.set_target(ticket, net.id(WEB), true);
        seconds(3).await;
        let offered = net.install().confirm.ports;
        assert!(offered.len() == 2 && offered.iter().all(|p| p.offered), "{offered:?}");
        match case {
            "failed" => net.mock.script_plugin_run(web, broken(PluginStep::Packages)),
            "unreachable" => net.mock.set_reachable(web, vec![false, false]),
            "refused" => net.mock.fail_firewall(web, ManageError::SshLockout),
            _ => {}
        }
        net.plugins.answer(ticket, true, chosen);
        seconds(30).await;
        let made: Vec<_> = net
            .mock
            .calls()
            .iter()
            .filter_map(|call| {
                let name = call.split_whitespace().nth(2)?;
                name.strip_prefix("manage.guarded_").map(str::to_owned)
            })
            .collect();
        assert_eq!(made, calls, "{case}");
        let row = net.row("demo", WEB).unwrap();
        assert_eq!(row.alert, case == "failed");
        if case != "failed" {
            assert_eq!(row.note.is_some(), note.is_some(), "{case}: {row:?}");
            assert!(row.note.unwrap_or_default().contains(note.unwrap_or_default()), "{case}");
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_port_that_is_another_now_stays_closed() {
    let net = net(MockPluginsScene::Home).await;
    let rows = serde_json::from_value(json!([{"port": 6380}])).unwrap();
    let rows = PluginRows {
        rows,
        truncated: false,
        invalid: vec![],
    };
    net.mock.plugin_rows(net.hosts[WEB], "redis", "settings", Ok(rows));
    net.confirm("redis", &[WEB], vec![0]).await;
    seconds(8).await;
    let note = net.row("redis", WEB).unwrap().note.unwrap();
    assert!(note.contains("6379") && note.contains("6380"), "{note}");
    assert!(!net.mock.calls().iter().any(|call| call.contains("guarded_apply")));
}

#[tokio::test(start_paused = true)]
async fn a_file_is_shown_as_it_is_uploaded() {
    let net = net(MockPluginsScene::Home).await;
    let dir = tempfile::tempdir().unwrap();
    let write = |name: &str, bytes: &[u8]| {
        let path = dir.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        path.to_string_lossy().into_owned()
    };
    let open = async |path: String| {
        net.plugins.open_file(path);
        until("read", || net.plugins.dialog().is_some()).await;
    };
    let shown = bundle(manifest(json!({})), &[("server.js", b"shown")], PluginSource::File);
    let other = bundle(manifest(json!({})), &[("server.js", b"other")], PluginSource::File);
    let path = write("demo-1.0.0.tar.gz", &shown.bytes);
    open(path.clone()).await;
    let view = net.install();
    assert!(view.confirm.facts.iter().any(|fact| fact.text == "demo-1.0.0.tar.gz") && view.confirm.warnings.len() == 2);
    std::fs::write(&path, &other.bytes).unwrap();
    let ticket = view.confirm.ticket;
    let index = view.confirm.files.files.iter().find(|f| f.path == "server.js").unwrap().index;
    let before = FILE_RENDERS.get();
    assert_eq!(net.plugins.file(ticket, index, 0, 2).bytes, b"sh");
    assert_eq!(net.plugins.file(ticket, index, 2, 64).bytes, b"own");
    assert_eq!(FILE_RENDERS.get(), before + 1);
    assert_eq!(net.plugins.file(ticket + 1, index, 0, 64).bytes, b"");
    turn().await;
    net.plugins.set_target(ticket, net.id(WEB), true);
    seconds(3).await;
    net.plugins.answer(ticket, true, vec![]);
    seconds(8).await;
    let release = net.has("demo", WEB).unwrap().current.unwrap();
    assert_eq!(
        (release.sha256, release.source, release.scripts_ok),
        (shown.sha256.clone(), PluginSource::File, true)
    );
    assert_eq!(net.plugins.view().selected.as_deref(), Some("demo"), "its progress is in sight");

    let big = dir.path().join("big");
    let length = rokan_plugin_core::package::MAX_ARCHIVE + 1;
    std::fs::File::create(&big).unwrap().set_len(length).unwrap();
    let official = net.app.library.offered().into_iter().find(|b| b.package.manifest.id == "postgresql").unwrap();
    let old = json!({"agent": "99.0.0", "commands": [{"name": {"en": "A"}, "command": "a"}]});
    let future = bundle(manifest(old), &[], PluginSource::File);
    for (path, message) in [
        (big.to_string_lossy().into_owned(), "not a valid"),
        (dir.path().to_string_lossy().into_owned(), "cannot be read"),
        (write("broken", b"nothing"), "not a valid"),
        (write("official", &official.bytes), "postgresql"),
        (write("future", &future.bytes), "99.0.0"),
    ] {
        open(path.clone()).await;
        let (ticket, title, said, raw) = net.refused();
        assert_eq!(title, t("plugin-dialog-file"));
        assert!(said.contains(message), "{path}: {said}");
        assert!(!raw.unwrap_or_default().contains(dir.path().to_str().unwrap()));
        net.plugins.close(ticket);
        assert_eq!(net.plugins.dialog(), None);
    }

    let commands = json!({"id": "mine", "commands": [{"name": {"en": "A"}, "command": "a"}]});
    open(write("mine", &bundle(manifest(commands), &[], PluginSource::File).bytes)).await;
    let view = net.install();
    assert!(view.targets.is_empty() && !view.confirm.ready && view.confirm.action.starts_with("Install ("));
    seconds(3).await;
    net.plugins.answer(view.confirm.ticket, true, vec![]);
    settle(&net.app).await;
    let row = net.entry("mine");
    assert_eq!(
        (row.source.as_str(), row.status.as_str(), row.place.as_str()),
        ("Local file", "Installed", "This computer")
    );
    let official = bundle(
        manifest(json!({"id": "mine", "version": "2.0.0", "author": "Rokan"})),
        &[],
        PluginSource::Official,
    );
    net.app.library.sample(vec![official], 0, false);
    let detail = net.detail("mine");
    assert_eq!(
        (net.entry("mine").source.as_str(), detail.commands.len(), detail.menu.len()),
        ("Local file", 1, 0)
    );
    assert!(titles(&detail.facts).contains(&("Plugin Version", "1.0.0")), "what is shown is what is in use");
}

#[tokio::test(start_paused = true)]
async fn hosts_that_cannot_be_read_are_named() {
    let net = net(MockPluginsScene::Home).await;
    net.mock.fail_plugin_lists(net.hosts[DB], true);
    net.plugins.check();
    seconds(2).await;
    assert!(net.row("redis", DB).is_none(), "what it had before is not known to be there");
    net.mock.forget_plugin_requests(net.hosts[SECOND]);
    net.connect(2, &[WEB, SECOND, API, NAS]).await;
    net.connect(3, &[WEB, SECOND, DB, API, NAS]).await;
    let note = net.detail("redis").hosts.unwrap().note.unwrap();
    assert!(note.contains("prod-db-01") && !note.contains("prod-web-02"), "{note}");
    net.plugins.open();
    seconds(2).await;
    net.run("redis", Install, None);
    assert_eq!([SECOND, DB].map(|host| net.target(host).note), ["Agent needs an update", "Could not be read"]);
}

#[tokio::test(start_paused = true)]
async fn the_catalog_tells_when_it_could_not_be_renewed() {
    let net = net(MockPluginsScene::Failures).await;
    let issue = net.plugins.view().issue.unwrap();
    assert!(issue.detail.unwrap().starts_with("The catalog of "));
    let row = net.row("redis", WEB).unwrap();
    assert!(row.alert && row.note.unwrap().contains("The official source could not be used"));

    let (app, _, _) = make(MockScenario::Overview).await;
    let view = app.plugins().view();
    assert_eq!((view.catalog, view.checked, view.issue), (false, None, None));
}

#[tokio::test(start_paused = true)]
async fn nothing_is_read_before_the_page_is_opened() {
    let (app, mock, _) = make(MockScenario::Overview).await;
    let _ = app.mock.set(mock.clone());
    assert!(app.mock_plugins_page(MockPluginsScene::Home).await);
    let host = SHOWCASE_HOSTS[0];
    mock.set_agent(host, agent(Installed::Running));
    app.monitor().sessions(1, [(host, Watched { token: 1, line: Line(1) })].into());
    seconds(8).await;
    assert!(!mock.calls().iter().any(|call| call.contains("plugin_list")));
    app.plugins().open();
    seconds(1).await;
    assert_eq!(mock.calls().iter().filter(|call| call.contains("plugin_list")).count(), 1);
}

#[tokio::test(start_paused = true)]
async fn the_controls_of_the_mock_show_the_boards() {
    let (app, mock, _) = make(MockScenario::Overview).await;
    let _ = app.mock.set(mock.clone());
    assert!(app.mock_plugins_page(MockPluginsScene::Installing).await && app.mock_overview().await);
    let plugins = app.plugins();
    plugins.open();
    seconds(8).await;
    app.mock_plugins_install("postgresql".into(), [0, 8].map(|place| SHOWCASE_HOSTS[place].to_string()).into());
    seconds(5).await;
    plugins.select(Some("postgresql".into()));
    let view = plugins.view();
    assert_eq!((view.counts.all, view.rows[0].status.as_str()), (5, "Installing · 1 of 2"));
    let rows = view.detail.unwrap().hosts.unwrap().rows;
    let rows: Vec<_> = rows.iter().map(|r| (r.name.as_str(), r.text.as_str())).collect();
    let expected = [
        ("prod-web-01", "Install system packages"),
        ("prod-web-02", "Installation failed"),
        ("prod-db-01", "System packages"),
        ("test-api-01", "18 · official source"),
    ];
    assert_eq!(rows, expected);
}
