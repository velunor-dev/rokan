//! Which hosts leave the table for a card, and what a card shows. `web` and `db` run Linux and are not connected.

use super::*;
use crate::backend::mock::{MockAgent, method};
use crate::backend::{AgentFault, Backend};
use crate::hosts::{HostAction, HostRow, HostStatus, HostStatusFilter, Hosts, HostsContent, HostsSnapshot, Scope};
use crate::i18n::{Arg, t, tf};
use crate::icons::Icon;
use crate::monitor::{AgentRefusal, HostUsage, MonitorLevel};
use crate::settings::OverviewMode;
use crate::testing::draft;
use rokan_core::connections::SecretChange;
use rokan_core::ssh::AgentFailure;

struct Mixed {
    net: Net,
    hosts: Arc<Hosts>,
    office: Uuid,
}

async fn alone() -> Net {
    let net = net().await;
    let hosts = net.app.hosts();
    let ours = [net.win, net.spare, net.bare].map(|host| host.to_string());
    let others = hosts.ids().iter().map(Uuid::to_string).filter(|id| !ours.contains(id)).collect();
    hosts.delete(others, vec![]).await.unwrap();
    turn().await;
    net
}

async fn mixed() -> Mixed {
    let net = alone().await;
    let group = async |name: &str| net.mock.create_group(None, name.into()).await.unwrap().id;
    let (lab, office) = (group("lab").await, group("office").await);
    for (name, host) in [("web", "192.0.2.11"), ("db", "192.0.2.10")] {
        let mut draft = draft(name, host, vec![AuthRef::Agent], vec![]);
        draft.group = (name == "web").then_some(lab);
        net.mock
            .save_connection(None, draft, None, SecretChange::Keep, SecretChange::Keep)
            .await
            .unwrap();
    }
    net.mock.move_connections(vec![net.win, net.spare], Some(office)).await.unwrap();
    net.app.hosts().reload().await.unwrap();
    turn().await;
    Mixed {
        hosts: net.app.hosts(),
        net,
        office,
    }
}

impl Mixed {
    fn state(&self) -> HostsSnapshot {
        self.hosts.state()
    }

    fn table(&self) -> Vec<String> {
        self.hosts.rows(0, 100).rows.into_iter().map(|row| row.name).collect()
    }

    fn cards(&self) -> Vec<String> {
        self.hosts.desktop_rows().into_iter().map(|row| row.name).collect()
    }
}

#[tokio::test(start_paused = true)]
async fn without_windows_hosts_nothing_changes() {
    let (app, mock, _rec) = make(MockScenario::Showcase).await;
    let hosts = app.hosts();
    hosts.reload().await.unwrap();
    turn().await;
    let with = hosts.state();
    assert_eq!((with.desktops, with.desktops_collapsed), (0, false));
    let rows = hosts.rows(0, 100);
    app.settings().set_desktop_cards(false);
    turn().await;
    assert_eq!((hosts.state(), hosts.rows(0, 100)), (with, rows));
    assert!(hosts.desktop_rows().is_empty() && app.desktops().snapshot().is_empty());
    assert_eq!(
        mock.connections()
            .await
            .unwrap()
            .iter()
            .filter(|host| mock.edit_desktop(host.id, |screen| screen.opened > 0))
            .count(),
        0
    );
}

#[tokio::test(start_paused = true)]
async fn windows_hosts_leave_the_table() {
    let mixed = mixed().await;
    let state = mixed.state();
    assert_eq!((state.total, state.shown, state.desktops, state.content), (5, 2, 3, HostsContent::Table));
    assert_eq!(state.filters.iter().map(|filter| filter.count).collect::<Vec<_>>(), [5, 0, 5, 0]);
    let sections: Vec<_> = state.sections.iter().map(|section| (section.title.as_str(), section.count)).collect();
    assert_eq!((sections, state.display_count), (vec![("lab", 1), ("Ungrouped", 1)], 4));
    let office = mixed.office.to_string();
    assert_eq!(state.groups.iter().find(|group| group.id == office).map(|group| group.members), Some(2));
    assert_eq!(
        (mixed.table(), mixed.cards()),
        (vec!["web".into(), "db".into()], vec!["bare".into(), "spare".into(), "win".into()])
    );

    mixed.hosts.toggle_desktops();
    let folded = mixed.state();
    assert!(folded.desktops_collapsed && folded.desktops == 3 && folded.revision == state.revision);
    mixed.hosts.toggle_desktops();
    assert!(!mixed.state().desktops_collapsed);
}

#[tokio::test(start_paused = true)]
async fn visible_ids_follow_the_table_rows() {
    let mixed = mixed().await;
    let page = mixed.hosts.rows(0, 100);
    let ids = mixed.hosts.visible_ids(page.revision).unwrap();
    let (table, cards) = ids.split_at(page.rows.len());
    assert_eq!(table, page.rows.iter().map(|row| row.id.clone()).collect::<Vec<_>>());
    assert_eq!(cards, mixed.hosts.desktop_rows().into_iter().map(|row| row.id).collect::<Vec<_>>());
}

#[tokio::test(start_paused = true)]
async fn cards_return_to_the_table_when() {
    let mixed = mixed().await;
    let (hosts, settings) = (&mixed.hosts, mixed.net.app.settings());
    hosts.select_host(Some(mixed.net.win.to_string()));
    let counts = || (mixed.state().shown, mixed.state().desktops);
    let selected = || assert_eq!(mixed.state().selected.map(|row| row.name).as_deref(), Some("win"));

    let told = || mixed.net.rec.changed().iter().filter(|model| **model == ModelId::Hosts).count();
    let before = told();
    settings.set_desktop_cards(false);
    turn().await;
    assert_eq!((counts(), told()), ((5, 0), before + 1));
    selected();
    settings.set_desktop_cards(true);
    turn().await;
    assert_eq!(counts(), (2, 3));

    hosts.set_batch("one".into(), true);
    hosts.set_batch("two".into(), true);
    hosts.set_batch("one".into(), false);
    assert_eq!(counts(), (5, 0));
    selected();
    hosts.set_batch("two".into(), false);
    assert_eq!(counts(), (2, 3));

    for mode in [OverviewMode::Matrix, OverviewMode::Topology] {
        settings.set_overview_mode(mode);
        turn().await;
        assert_eq!(counts(), (5, 0));
        settings.set_overview_mode(OverviewMode::List);
        turn().await;
        assert_eq!(counts(), (2, 3));
    }

    let net = &mixed.net;
    net.mock.set_desktop(net.win, MockDesktop::Fail(ManageFault::Unavailable));
    net.show(&[net.win]).await;
    wait(100).await;
    assert_eq!((counts(), mixed.cards()), ((3, 2), vec!["bare".into(), "spare".into()]));
    selected();
    net.show(&[]).await;
    wait(10_000).await;
    net.connect(2, &[net.win, net.spare, net.bare]).await;
    assert_eq!((counts(), net.asked(net.win).len()), ((3, 2), 1), "it stays there, and nothing asks it again");
    net.app.monitor().uninstall_agent(net.win.to_string(), false).await.unwrap();
    wait(5000).await;
    net.app.monitor().install_agent(net.win.to_string()).await.unwrap();
    wait(5000).await;
    assert_eq!(counts(), (2, 3), "a new agent is asked again");

    net.mock.set_desktop(net.win, MockDesktop::Picture);
    net.connect(3, &[net.win]).await;
    net.show(&[net.win]).await;
    wait(100).await;
    assert_eq!(net.state(net.win), DesktopState::Live);
    net.app.monitor().sessions(4, HashMap::new());
    turn().await;
    assert_eq!(counts(), (2, 3), "it has shown a picture");
}

#[tokio::test(start_paused = true)]
async fn a_host_that_is_gone_leaves_no_judgement() {
    for deleted in [true, false] {
        let net = net().await;
        net.mock.set_desktop(net.win, MockDesktop::Fail(ManageFault::Unavailable));
        net.show(&[net.win]).await;
        wait(100).await;
        net.show(&[]).await;
        let judged = || net.desktops.inner.lock().bare.contains_key(&net.win);
        assert!(judged());
        if deleted {
            net.app.hosts().delete(vec![net.win.to_string()], vec![]).await.unwrap();
            turn().await;
        } else {
            net.mock.set_windows(net.win, false);
            net.connect(2, &[net.win]).await;
        }
        assert!(!judged(), "{deleted}");
    }
}

#[tokio::test(start_paused = true)]
async fn an_agent_that_does_not_answer_keeps_the_card() {
    let (other, paused) = (Err(AgentFault::Other), Err(AgentFault::Paused));
    for (monitored, probe, unseen, seen) in [
        (true, other.clone(), 2, 2),
        (true, paused, 2, 2),
        (true, Err(AgentFault::Rejected), 0, 0),
        (true, Ok(None), 0, 0),
        (false, other, 0, 3),
        (false, Err(AgentFault::Rejected), 0, 1),
        (false, Ok(None), 0, 1),
    ] {
        let name = format!("{monitored} {probe:?}");
        let net = net().await;
        net.app.monitor().set_enabled(monitored).await.unwrap();
        let probes = || net.mock.count(method::AGENT_PROBE);
        let repeats = !matches!(probe, Ok(None) | Err(AgentFault::Rejected));
        net.mock.set_agent(
            net.win,
            MockAgent {
                probe,
                ..agent(Installed::Running)
            },
        );
        net.connect(2, &[net.win]).await;
        assert_eq!(net.app.hosts().state().desktops, 3, "{name}");
        let before = probes();
        wait(60_000).await;
        assert_eq!(probes(), before + unseen, "{name}: only the ticks ask");
        net.show(&[net.win]).await;
        assert_eq!(net.state(net.win), DesktopState::Failed, "{name}");
        wait(65_000).await;
        assert_eq!((net.state(net.win), probes()), (DesktopState::Failed, before + unseen + seen), "{name}");
        net.mock.set_agent(net.win, agent(Installed::Running));
        net.mock.set_windows(net.win, true);
        if !repeats {
            assert!(net.app.monitor().look_again(net.win, Line(200)), "{name}");
        }
        wait(35_000).await;
        assert_eq!(net.state(net.win), DesktopState::Live, "{name}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_new_line_does_not_wait_for_the_old_operation() {
    let net = net().await;
    let monitor = net.app.monitor();
    monitor.set_enabled(false).await.unwrap();
    net.show(&[net.bare]).await;
    wait(1000).await;
    let gate = net.mock.gate(method::AGENT_INSTALL, 1);
    monitor.install_agent(net.bare.to_string()).await.unwrap();
    gate.entered().await;
    monitor.sessions(2, [(net.bare, Watched { token: 2, line: Line(900) })].into());
    wait(1000).await;
    assert_eq!(net.state(net.bare), DesktopState::Loading);
    gate.release();
    turn().await;
    wait(100).await;
    assert_eq!(net.state(net.bare), DesktopState::Live);
}

#[tokio::test(start_paused = true)]
async fn cards_follow_search_and_scope() {
    let mixed = mixed().await;
    let hosts = &mixed.hosts;
    hosts.set_query("sp".into());
    assert_eq!((mixed.table(), mixed.cards()), (vec![], vec!["spare".to_owned()]));
    assert_eq!(mixed.state().content, HostsContent::Table);
    hosts.set_query("nothing".into());
    assert_eq!((mixed.state().desktops, mixed.state().content), (0, HostsContent::NoMatch));
    hosts.set_query(String::new());
    hosts.set_scope(Scope::Group { id: mixed.office.to_string() });
    assert_eq!((mixed.table(), mixed.cards()), (vec![], vec!["spare".into(), "win".into()]));
    hosts.set_scope(Scope::All);
    hosts.set_sessions(1, [(mixed.net.win, HostStatus::Connected { sessions: 1 })].into());
    hosts.set_status_filter(HostStatusFilter::Connected);
    assert_eq!((mixed.table(), mixed.cards()), (vec![], vec!["win".to_owned()]));
}

#[tokio::test(start_paused = true)]
async fn cards_follow_the_sort() {
    let mixed = mixed().await;
    mixed.hosts.set_sort("host".into(), false).await.unwrap();
    assert_eq!(mixed.cards(), ["bare", "spare", "win"]);
    mixed.hosts.set_sort("name".into(), false).await.unwrap();
    assert_eq!(mixed.cards(), ["win", "spare", "bare"]);
    assert_eq!(mixed.table(), ["web", "db"], "the table keeps its groups");
}

#[tokio::test(start_paused = true)]
async fn only_windows_hosts_are_not_an_empty_list() {
    let net = alone().await;
    let state = net.app.hosts().state();
    assert_eq!((state.shown, state.desktops, state.content), (0, 3, HostsContent::Table));
    assert!(state.sections.is_empty());
}

#[tokio::test(start_paused = true)]
async fn the_agent_decides_what_the_card_says() {
    let mut standard = agent(Installed::Absent);
    standard.probe.as_mut().unwrap().as_mut().unwrap().root = rokan_core::ssh::RootAccess::None;
    let old = MockAgent {
        probe: Err(AgentFault::Failed(AgentFailure::UnsupportedSystem)),
        ..agent(Installed::Absent)
    };
    let missing = |refusal| DesktopState::NeedsAgent { refusal };
    let net = net().await;
    for (line, (agent, state)) in (2..).zip([
        (agent(Installed::Stopped), DesktopState::AgentStopped),
        (agent(Installed::AppOutdated), DesktopState::AppOutdated),
        (agent(Installed::Absent), missing(None)),
        (standard, missing(Some(AgentRefusal::StandardUser))),
        (old, missing(Some(AgentRefusal::OldSystem))),
    ]) {
        net.mock.set_agent(net.win, agent);
        net.mock.set_windows(net.win, true);
        net.connect(line, &[net.win]).await;
        net.show(&[net.win]).await;
        assert_eq!(net.state(net.win), state);
        assert_eq!(net.app.hosts().state().desktops, 3, "{state:?}");
    }
}

fn row(status: HostStatus) -> HostRow {
    HostRow {
        id: Uuid::from_u128(1).to_string(),
        name: "win".into(),
        host: "192.0.2.1".into(),
        port: 22,
        user: "alex".into(),
        group: String::new(),
        tags: vec![],
        favorite: false,
        last_used: "yesterday".into(),
        auth: String::new(),
        jump: String::new(),
        status_text: status.text(false, "en"),
        status,
        expires: None,
    }
}

fn card(state: DesktopState, picture: Option<DesktopPicture>) -> DesktopCard {
    DesktopCard {
        host: Uuid::from_u128(1).to_string(),
        state,
        picture,
        stale: false,
    }
}

fn picture(at: u64) -> DesktopPicture {
    DesktopPicture {
        id: "1".into(),
        width: 1280,
        height: 720,
        user: "alex".into(),
        monitor: 0,
        monitors: vec![],
        badge: None,
        at,
    }
}

#[tokio::test(start_paused = true)]
async fn tiles_follow_the_work_on_the_agent() {
    let busy = |key| {
        Some(DesktopTile {
            icon: None,
            busy: true,
            title: t(key),
            note: None,
            failed: false,
            action: None,
            action_label: None,
        })
    };
    for monitored in [true, false] {
        let net = net().await;
        let monitor = net.app.monitor();
        monitor.set_enabled(monitored).await.unwrap();
        net.show(&[net.win, net.bare]).await;
        wait(5000).await;
        let tile = |host: Uuid| net.desktops.tile(net.card(host), net.app.hosts().row(host.to_string()).unwrap());
        let heard = || {
            let models = net.rec.changed();
            models.iter().filter(|model| matches!(model, ModelId::Monitor | ModelId::Desktops)).count()
        };
        let follow = async |host: Uuid| {
            let (mut before, mut shown) = (0, None);
            for _ in 0..30 {
                let now = heard();
                if now != before {
                    (before, shown) = (now, tile(host));
                }
                wait(100).await;
            }
            assert_eq!(shown, tile(host), "{monitored}: the last notice comes after the last change");
            shown
        };
        let absent = follow(net.bare).await.unwrap();
        assert_eq!((absent.title.clone(), absent.failed), (t("desktop-needs-agent"), false));

        let broken = MockAgent {
            install: Err(AgentFault::Failed(AgentFailure::Upload)),
            ..agent(Installed::Absent)
        };
        net.mock.set_agent(net.bare, broken);
        net.mock.set_windows(net.bare, true);
        let gate = net.mock.gate(method::AGENT_INSTALL, 1);
        monitor.install_agent(net.bare.to_string()).await.unwrap();
        gate.entered().await;
        assert_eq!(follow(net.bare).await, busy("monitor-agent-installing"), "{monitored}");
        gate.release();
        let failed = DesktopTile {
            note: Some(t("monitor-agent-failed-upload")),
            failed: true,
            ..absent
        };
        assert_eq!(follow(net.bare).await, Some(failed), "{monitored}");

        assert_eq!(tile(net.win), None);
        let gate = net.mock.gate(method::AGENT_UNINSTALL, 1);
        monitor.uninstall_agent(net.win.to_string(), false).await.unwrap();
        gate.entered().await;
        assert_eq!(follow(net.win).await, busy("monitor-agent-removing"), "{monitored}");
        gate.release();

        monitor.sessions(2, HashMap::new());
        let offline = follow(net.bare).await.unwrap();
        assert!(!offline.busy && !offline.failed && offline.action == Some(TileAction::Connect), "{monitored}");
    }
}

#[tokio::test(start_paused = true)]
async fn tiles_match_the_board() {
    let desktops = net().await.desktops;
    use DesktopState as S;
    let online = || HostStatus::Connected { sessions: 1 };
    let session = String::new;
    let missing = |refusal| S::NeedsAgent { refusal };
    let (open, install, update) = (TileAction::OpenPreview, TileAction::InstallAgent, TileAction::UpdateAgent);
    let monitor = Some(Icon::Monitor);
    let admin = tf("desktop-agent-admin-note", &[("user", Arg::Str("alex".into()))]);
    let last = tf("ui-host-last-connected", &[("when", Arg::Str("yesterday".into()))]);
    let host = |label| Some((TileAction::Host, label));
    let background = |terminal| HostStatus::Background { reason: None, terminal };
    let cases = [
        (S::Loading, online(), None, t("desktop-loading"), None, None),
        (S::Locked, online(), Some(Icon::Lock), t("desktop-locked"), Some(t("desktop-locked-note")), None),
        (
            S::NoUser,
            online(),
            Some(Icon::User),
            t("desktop-no-user"),
            Some(t("desktop-no-user-note")),
            None,
        ),
        (
            S::OtherUser,
            online(),
            Some(Icon::User),
            t("desktop-other-user"),
            Some(t("desktop-other-user-note")),
            None,
        ),
        (
            S::Stopped,
            online(),
            Some(Icon::EyeSlash),
            t("desktop-stopped"),
            Some(t("desktop-stopped-note")),
            Some((open, "desktop-reopen")),
        ),
        (S::Off, online(), Some(Icon::EyeSlash), t("desktop-off"), None, Some((open, "desktop-open"))),
        (
            missing(None),
            online(),
            monitor,
            t("desktop-needs-agent"),
            Some(t("desktop-needs-agent-note")),
            Some((install, "ui-manage-install")),
        ),
        (
            missing(Some(AgentRefusal::StandardUser)),
            online(),
            monitor,
            t("desktop-agent-admin"),
            Some(admin),
            None,
        ),
        (
            missing(Some(AgentRefusal::OldSystem)),
            online(),
            monitor,
            t("desktop-agent-unsupported"),
            Some(t("desktop-agent-system-note")),
            None,
        ),
        (
            missing(Some(AgentRefusal::Shell)),
            online(),
            monitor,
            t("desktop-agent-unsupported"),
            Some(t("desktop-agent-shell-note")),
            None,
        ),
        (
            S::NeedsUpdate,
            online(),
            monitor,
            t("manage-needs-update"),
            None,
            Some((update, "ui-route-update-agent")),
        ),
        (
            S::AgentStopped,
            online(),
            monitor,
            t("desktop-agent-stopped"),
            None,
            Some((install, "monitor-agent-reinstall")),
        ),
        (
            S::AppOutdated,
            online(),
            monitor,
            t("desktop-agent-newer"),
            Some(t("desktop-agent-newer-note")),
            None,
        ),
        (S::Failed, online(), monitor, t("desktop-failed"), None, None),
        (
            S::Offline,
            HostStatus::Idle,
            monitor,
            t("ui-host-status-idle"),
            Some(last),
            Some((TileAction::Connect, "ui-host-action-connect")),
        ),
        (
            S::Offline,
            HostStatus::Connecting { session: session() },
            monitor,
            t("ui-host-connecting"),
            None,
            host("ui-cancel"),
        ),
        (
            S::Offline,
            HostStatus::Failed { session: session() },
            monitor,
            t("ui-host-failed"),
            None,
            host("ui-retry"),
        ),
        (S::Offline, background(false), monitor, t("ui-host-connecting"), None, host("ui-cancel")),
        (
            S::Offline,
            background(true),
            monitor,
            t("ui-host-connecting"),
            None,
            host("ui-host-action-connect"),
        ),
        (S::Offline, online(), None, t("desktop-loading"), None, None),
    ];
    for (state, status, icon, title, note, action) in cases {
        assert!(!title.ends_with('.'), "{title}");
        let expected = DesktopTile {
            icon,
            busy: icon.is_none(),
            title,
            note,
            failed: false,
            action: action.map(|(action, _)| action),
            action_label: action.map(|(_, label)| t(label)),
        };
        assert_eq!(desktops.tile(Some(card(state, None)), row(status)), Some(expected), "{state:?}");
    }
    let never = HostRow {
        last_used: String::new(),
        ..row(HostStatus::Idle)
    };
    assert_eq!(desktops.tile(Some(card(S::Offline, None)), never).unwrap().note, None);
    assert_eq!(desktops.tile(Some(card(S::Live, Some(picture(0)))), row(online())), None);
}

#[tokio::test(start_paused = true)]
async fn a_failed_card_keeps_its_picture() {
    let desktops = net().await.desktops;
    crate::testing::set_clock(1_800_000_090_000);
    let mut card = card(DesktopState::Failed, Some(picture(1_800_000_000_000)));
    assert_eq!(desktops.tile(Some(card.clone()), row(HostStatus::Idle)), None);
    assert_eq!(desktop_age(card.clone()), None);
    card.stale = true;
    assert_eq!(desktop_age(card), Some(tf("time-minutes-ago", &[("n", Arg::Num(1))])));
}

#[tokio::test(start_paused = true)]
async fn metrics_follow_the_chosen_columns() {
    let net = net().await;
    let usage = |host: Uuid| -> Option<HostUsage> {
        net.app
            .monitor()
            .usage_since(None)
            .changed
            .into_iter()
            .find(|usage| usage.connection == host.to_string())
    };
    let shown = |usage: Option<HostUsage>, columns: &[&str]| {
        let columns = columns.iter().map(|&column| column.into()).collect();
        desktop_usage(usage, HostStatus::Connected { sessions: 1 }, columns)
            .metrics
            .map(|metrics| metrics.into_iter().map(|metric| metric.id).collect::<Vec<_>>())
    };
    let win = usage(net.win).unwrap();
    assert_eq!(shown(Some(win.clone()), &["name", "disk", "cpu", "memory"]).unwrap(), ["cpu", "memory", "disk"]);
    assert_eq!(shown(Some(win.clone()), &["memory"]).unwrap(), ["memory"]);
    assert_eq!(shown(Some(win.clone()), &["name"]), Some(vec![]));
    assert_eq!((shown(None, &["cpu"]), shown(None, &[])), (None, Some(vec![])));
    let nothing = HostUsage {
        cpu: None,
        disk: None,
        ..win.clone()
    };
    assert_eq!(shown(Some(nothing), &["cpu", "disk"]), None);
    let usage = HostUsage {
        cpu: Some(120),
        cpu_text: "12%".into(),
        cpu_reading_level: MonitorLevel::Normal,
        memory: Some(910),
        memory_text: "91%".into(),
        memory_reading_level: MonitorLevel::High,
        disk: None,
        disk_text: "—".into(),
        disk_reading_level: MonitorLevel::Normal,
        ..win
    };
    let metric = |id: &str, title, text: &str, permille, level| DesktopMetric {
        id: id.into(),
        title: t(title),
        text: text.into(),
        permille,
        level,
    };
    let metrics = vec![
        metric("cpu", "hosts-column-cpu", "12%", Some(120), MonitorLevel::Normal),
        metric("memory", "hosts-column-memory", "91%", Some(910), MonitorLevel::High),
        metric("disk", "hosts-column-disk", "—", None, MonitorLevel::Normal),
    ];
    let columns = ["cpu", "memory", "disk"].map(String::from).to_vec();
    let shown = |usage: &HostUsage, status| desktop_usage(Some(usage.clone()), status, columns.clone());
    let spoken = "CPU 12%, Memory 91%, High, Disk —".to_owned();
    let read = DesktopUsage {
        metrics: Some(metrics),
        spoken,
    };
    let none = DesktopUsage {
        metrics: None,
        spoken: t("desktop-no-metrics"),
    };
    let session = || "1".to_owned();
    for (status, expected) in [
        (HostStatus::Connected { sessions: 1 }, &read),
        (HostStatus::Idle, &read),
        (HostStatus::Failed { session: session() }, &none),
        (HostStatus::Connecting { session: session() }, &none),
    ] {
        assert_eq!(shown(&usage, status.clone()), *expected, "{status:?}");
    }
    let failure = "timed out".into();
    assert_eq!(shown(&HostUsage { failure, ..usage }, HostStatus::Idle), none, "the last reading failed");
    assert_eq!(desktop_usage(None, HostStatus::Idle, vec![]).spoken, "");
}

#[test]
fn the_badge_tells_the_monitor_and_the_next_one() {
    let monitor = |number| DesktopMonitor {
        number,
        width: 1920,
        height: 1080,
        scale: 150,
        primary: number == 4,
    };
    let monitors = [2, 4, 7].map(monitor);
    for (shown, at, next, always) in [(2, 1, 4, true), (4, 2, 7, false), (7, 3, 2, true), (9, 2, 7, false)] {
        let expected = MonitorBadge { at, total: 3, next, always };
        assert_eq!(badge(&monitors, shown), Some(expected), "{shown}");
    }
    assert_eq!((badge(&monitors[..1], 2), badge(&[], 0)), (None, None));
    let lines = |user: &str| {
        let shown = DesktopPicture {
            user: user.into(),
            monitors: monitors[..2].to_vec(),
            ..picture(0)
        };
        desktop_lines(shown).into_iter().map(|line| (line.id, line.value)).collect::<Vec<_>>()
    };
    let size = |id: &str| (id.to_owned(), "1920 × 1080 · 150%".to_owned());
    assert_eq!(lines("alex"), [("user".into(), "alex".into()), size("monitor-1"), size("monitor-2")]);
    assert_eq!(lines(""), [size("monitor-1"), size("monitor-2")]);
}

#[tokio::test(start_paused = true)]
async fn a_host_without_a_card_yet_shows_its_connection() {
    let desktops = net().await.desktops;
    for status in [
        HostStatus::Connected { sessions: 1 },
        HostStatus::Idle,
        HostStatus::Failed { session: "1".into() },
    ] {
        let state = match status {
            HostStatus::Connected { .. } => DesktopState::Loading,
            _ => DesktopState::Offline,
        };
        assert_eq!(desktops.tile(None, row(status.clone())), desktops.tile(Some(card(state, None)), row(status)));
    }
}

#[tokio::test(start_paused = true)]
async fn the_card_menu() {
    use HostAction::*;
    let net = net().await;
    let hosts = net.app.hosts();
    let menu = |host: Uuid| -> Vec<Vec<(HostAction, bool)>> {
        let groups = net.desktops.menu(host.to_string()).into_iter();
        groups
            .map(|group| group.into_iter().map(|item| (item.action, item.enabled)).collect())
            .collect()
    };
    let expected = |favorite, preview: Option<HostAction>, connected| {
        let first = [
            vec![(OpenTerminal, true), (OpenFiles, true)],
            vec![(Edit, true), (CopyAddress, true), (favorite, true), (MoveToGroup, true)],
        ];
        let last = vec![(Disconnect, connected), (Delete, true)];
        first
            .into_iter()
            .chain(preview.map(|action| vec![(action, true)]))
            .chain([last])
            .collect::<Vec<_>>()
    };
    hosts.set_sessions(1, [net.win, net.bare].map(|host| (host, HostStatus::Connected { sessions: 1 })).into());
    hosts.set_favorite(vec![net.win.to_string()], true).await.unwrap();
    assert_eq!(menu(net.win), expected(Unfavorite, Some(ClosePreview), true), "the card is not shown yet");
    net.show(&[net.win]).await;
    assert_eq!(menu(net.win), expected(Unfavorite, Some(ClosePreview), true));
    net.desktops.allow_preview(net.win.to_string(), false);
    turn().await;
    assert_eq!(menu(net.win), expected(Unfavorite, Some(OpenPreview), true));
    assert_eq!(menu(net.bare), expected(Favorite, None, true));
    for (state, preview) in [(DesktopState::Loading, None), (DesktopState::Failed, Some(ClosePreview))] {
        net.desktops.inner.lock().cards.get_mut(&net.win).unwrap().state = state;
        assert_eq!(menu(net.win), expected(Unfavorite, preview, true), "{state:?}");
    }
    net.app.monitor().sessions(2, HashMap::new());
    hosts.set_sessions(2, HashMap::new());
    turn().await;
    assert_eq!(menu(net.win), expected(Unfavorite, None, false));
    assert!(net.desktops.menu("nope".into()).is_empty());
}

#[cfg(feature = "mock")]
#[tokio::test(start_paused = true)]
async fn the_scenes_show_their_cards() {
    use crate::backend::mock::MockDesktopScene as Scene;
    for (scene, table, cards, states) in [
        (Scene::Mixed, 8, 3, 2),
        (Scene::States, 8, 15, 15),
        (Scene::Many, 8, 20, 1),
        (Scene::Only, 0, 3, 2),
    ] {
        let (app, mock, _rec) = make(MockScenario::Showcase).await;
        let _ = app.mock.set(mock);
        let connect = app.mock_desktops(scene).await.unwrap();
        let line = |(i, id): (usize, &String)| {
            (
                Uuid::parse_str(id).unwrap(),
                Watched {
                    token: 1,
                    line: Line(i as u64),
                },
            )
        };
        app.monitor().sessions(1, connect.iter().enumerate().map(line).collect());
        wait(8000).await;
        let state = app.hosts().state();
        assert_eq!((state.shown, state.desktops), (table, cards), "{scene:?}");
        let shown = app.hosts().desktop_rows().into_iter().map(|row| row.id).collect();
        app.desktops().show("overview".into(), shown);
        wait(1000).await;
        let seen: BTreeSet<_> = app.desktops().snapshot().iter().map(|card| format!("{:?}", card.state)).collect();
        assert_eq!(seen.len(), states, "{scene:?}: {seen:?}");
    }
}
