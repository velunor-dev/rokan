//! The list of forwards with its states and what is done from it. `Net` is that of the form, with the firewall page of
//! `web` open. The boards come from the scenes of the mock.

use super::graph_tests::agrees;
use super::tests::{Net, is_done, net, plain, rule};
use super::*;
use crate::activity::ActivityKind;
use crate::backend::Installed;
use crate::backend::mock::{Gate, MockBackend, MockBreak, MockScenario, MockTunnelScene as Scene, MockTunnels, method};
use crate::latency::LatencyTone;
use crate::manage::ManageSection;
use crate::monitor::Watched;
use crate::testing::{agent, make, seconds, turn};
use rokan_core::collect::manage::{FirewallChange, FirewallState, GuardedChange, LastKind, LastOutcome, ManageError, PendingChange};
use rokan_core::collect::tunnel::{
    LinkState, ListenFault, ListenFaults, Opening, Protocol, PublicKey, RuleFault, RuleStatus, Side, Transport, TunnelKind, TunnelRule,
};
use rokan_core::ssh::ManageFault;

pub(super) struct Board {
    pub(super) app: Arc<crate::app::App>,
    pub(super) mock: Arc<MockBackend>,
    hosts: Vec<(Uuid, String, bool)>,
}

impl Board {
    pub(super) async fn new(scene: Scene, away: &[&str]) -> Self {
        let mut there = vec!["prod-web-01", "prod-db-01", "prod-web-02", "nas-home"];
        there.retain(|name| !away.contains(name));
        Self::with(scene, &there).await
    }

    pub(super) async fn with(scene: Scene, there: &[&str]) -> Self {
        let (app, mock, _) = make(MockScenario::Showcase).await;
        mock.set_tunnel_scene(scene);
        app.hosts().reload().await.unwrap();
        let hosts = app.hosts().names();
        let board = Self { app, mock, hosts };
        let watched = |i| Watched {
            token: 1,
            line: Line(900 + i as u64),
        };
        let lines = there.iter().enumerate().map(|(i, name)| (board.id(name), watched(i))).collect();
        board.app.monitor().sessions(1000, lines);
        seconds(8).await;
        board
    }

    pub(super) fn id(&self, name: &str) -> Uuid {
        self.hosts.iter().find(|host| host.1 == name).unwrap().0
    }

    pub(super) async fn show(&self, name: &str) -> HostForwardsView {
        show(&self.app, self.id(name)).await
    }
}

pub(super) async fn show(app: &crate::app::App, host: Uuid) -> HostForwardsView {
    let manage = app.manage();
    manage.watch(host.to_string());
    seconds(8).await;
    manage.select_section(ManageSection::Firewall);
    manage.show_forwards(true);
    manage.refresh(false).wait().await;
    seconds(3).await;
    app.tunnels().forwards(host.to_string())
}

pub(super) fn joined(net: &Net) {
    net.mock.join_tunnels((net.web, "prod-web-01"), (net.db, "prod-db-01"), "203.0.113.31:28417");
    net.mock.edit_firewall(net.db, |state| state.entries.push(rule(28417, Some("203.0.113.24"))));
    net.mock.edit_firewall(net.web, |state| state.entries.push(rule(15432, None)));
}

fn status(id: u32, active: u32, fault: Option<RuleFault>) -> RuleStatus {
    RuleStatus {
        id,
        active,
        refused: 0,
        received: 0,
        sent: 0,
        fault,
    }
}

pub(super) fn select(app: &crate::app::App, key: &HostForwardKey) {
    app.manage().select_forward(Some(key.clone()));
}

pub(super) fn line(row: &HostForwardRow) -> String {
    let state = row.state.as_ref().map(|state| format!(" [{}]", state.text)).unwrap_or_default();
    format!(
        "{}/{} {} → {} {} {}{state}",
        row.port, row.protocol, row.source, row.target, row.target_port, row.via
    )
}

pub(super) fn incoming(row: &IncomingForward) -> String {
    let button = row.button.as_ref().map(|button| button.text.as_str()).unwrap_or_default();
    format!("{} {} {} {:?} {button}", row.source, row.service, row.via, row.dot)
}

#[tokio::test(start_paused = true)]
async fn the_forwards_of_the_firewall_come_first_and_all_are_counted() {
    let board = Board::new(Scene::List, &[]).await;
    let web = board.show("prod-web-01").await;
    assert!(web.shown);
    assert_eq!(web.count, 5);
    let rows: Vec<_> = web.rows.iter().map(line).collect();
    assert_eq!(
        rows,
        [
            "8443/TCP Any → Local 443 —",
            "2201/TCP Any → 10.0.3.8 22 —",
            "51820/UDP Any → 10.0.3.9 51820 —",
            "5432/TCP 10.0.0.0/8 → prod-db-01 5432 Direct TLS",
            "22000/UDP Any → nas-home 22000 Direct TLS · QUIC",
        ]
    );
    assert!(web.rows.iter().all(|row| row.delete.is_some() && !row.selected));
    assert_eq!((web.rows[0].dot, web.rows[3].dot), (None, Some(TunnelDot::Good)));
    assert_eq!((web.rows[0].route.is_some(), web.rows[1].route.is_some()), (false, true));
    assert_eq!((web.incoming, web.banners, web.error), (vec![], vec![], None));
    let note = "For forwarding to other hosts, return traffic uses address translation on this host.";
    assert_eq!(web.note.as_deref(), Some(note));

    let db = board.show("prod-db-01").await;
    assert_eq!((db.count, db.rows.len()), (3, 2));
    let rows: Vec<_> = db.incoming.iter().map(incoming).collect();
    assert_eq!(rows, ["From prod-web-01 127.0.0.1:5432 Direct TLS Good View"]);
    assert_eq!((db.labels.incoming.as_str(), db.labels.read_only.as_str()), ("From other hosts", "Read-only"));
}

#[tokio::test(start_paused = true)]
async fn the_inspector_shows_the_forward_and_its_tunnel() {
    let board = Board::new(Scene::List, &["nas-home"]).await;
    let manage = board.app.manage();
    let tunnels = board.app.tunnels();
    let web = board.id("prod-web-01");
    let view = board.show("prod-web-01").await;
    assert_eq!(view.detail, None);
    let detail = |row: &HostForwardRow| {
        select(&board.app, &row.key);
        let view = tunnels.forwards(web.to_string());
        assert_eq!(view.rows.iter().filter(|row| row.selected).count(), 1);
        view.detail.unwrap()
    };
    let facts = |section: &HostForwardSection| {
        let fact = |fact: &HostForwardFact| {
            let note = fact.note.as_ref().map(|note| format!(" ({note})")).unwrap_or_default();
            format!("{}: {}{note}", fact.label, fact.value.text)
        };
        section.facts.iter().map(fact).collect::<Vec<_>>()
    };
    let plain = detail(&view.rows[1]);
    assert_eq!((plain.title.as_str(), plain.sections.len(), plain.dot), ("2201 → 10.0.3.8", 1, None));
    assert_eq!(
        facts(&plain.sections[0]),
        [
            "Protocol: TCP",
            "External port: 2201",
            "Source: Any",
            "Destination address: 10.0.3.8",
            "Target port: 22"
        ]
    );
    let tls = detail(&view.rows[3]);
    assert_eq!((tls.title.as_str(), tls.dot), ("5432 → prod-db-01", Some(TunnelDot::Good)));
    assert_eq!((tls.route.is_some(), tls.delete.is_some(), &tls.banner), (true, true, &None));
    assert_eq!(
        facts(&tls.sections[0]),
        [
            "Protocol: TCP",
            "External port: 5432",
            "Source: 10.0.0.0/8",
            "Target service: 127.0.0.1:5432",
            "Connections now: 3",
            "Received: 84.0 MB",
            "Sent: 1.2 GB",
        ]
    );
    assert_eq!(tls.sections[1].note.as_deref(), Some("Direct TLS"));
    let tunnel = facts(&tls.sections[1]);
    assert_eq!(
        tunnel[..7],
        [
            "Entry: prod-web-01",
            "Target Host: prod-db-01",
            "Connection direction: prod-web-01 connects to prod-db-01",
            "Transport: TCP",
            "Tunnel port: 28417/TCP",
            "Status: Normal",
            "Latency: 0.8 ms",
        ]
    );
    assert!(tunnel[7].starts_with("Last connected: ") && !tunnel[7].contains('—'), "{}", tunnel[7]);
    assert!(manage.state().detail_shown);
    let nas = detail(&view.rows[4]);
    assert_eq!(
        facts(&nas.sections[1])[1..5],
        [
            "Target Host: nas-home (Not connected)",
            "Connection direction: nas-home connects to prod-web-01",
            "Transport: QUIC",
            "Tunnel port: 31764/UDP",
        ]
    );
}

type Case = (
    &'static str,
    fn(&Net),
    TunnelDot,
    Option<(&'static str, LatencyTone)>,
    &'static str,
    &'static str,
    Option<&'static str>,
);

#[tokio::test(start_paused = true)]
async fn every_state_has_its_dot_its_texts_and_its_way_out() {
    use LatencyTone::{Alert, Muted, Warning};
    let cases: [Case; 15] = [
        ("up", |_| {}, TunnelDot::Good, None, "Normal", "", None),
        (
            "down for a moment",
            |net| {
                net.mock.edit_tunnels(net.db, |own| own.closed = true);
                net.mock.edit_tunnels(net.web, |own| own.down = Some(20));
            },
            TunnelDot::Connecting,
            Some(("Connecting", Muted)),
            "Connecting",
            "and is reconnecting. New connections to this port fail until it is back.",
            None,
        ),
        (
            "never up yet",
            |net| net.mock.edit_tunnels(net.db, |own| own.closed = true),
            TunnelDot::Connecting,
            Some(("Connecting", Muted)),
            "Connecting",
            "The tunnel is connecting. New connections to this port fail until it is back.",
            None,
        ),
        (
            "down for long",
            |net| {
                net.mock.edit_tunnels(net.db, |own| own.closed = true);
                net.mock.edit_tunnels(net.web, |own| own.down = Some(600));
            },
            TunnelDot::Alert,
            Some(("Target host unreachable", Alert)),
            "Target host unreachable",
            "Check whether that host is online and whether its 28417/TCP can be reached from this host.",
            None,
        ),
        (
            "a key that is not accepted",
            |net| {
                net.mock.edit_tunnels(net.db, |own| own.closed = true);
                net.mock.edit_tunnels(net.web, |own| own.link = Some(LinkState::Refused));
            },
            TunnelDot::Alert,
            Some(("Connection refused", Alert)),
            "Connection refused",
            "The tunnel from prod-web-01 to prod-db-01 is refused. The two hosts do not hold each other's key.",
            None,
        ),
        (
            "another service",
            |net| {
                net.mock.edit_tunnels(net.db, |own| {
                    own.peers[0].rules[0].side = Side::Exit { address: None, port: 8000 };
                })
            },
            TunnelDot::Warning,
            Some(("Settings differ", Warning)),
            "Settings differ",
            "prod-web-01 forwards to 127.0.0.1:5432/TCP, prod-db-01 allows 8000/TCP.",
            Some("Reapply…"),
        ),
        (
            "another transport",
            |net| {
                net.mock
                    .edit_tunnels(net.db, |own| own.peers[0].kind = TunnelKind::Direct { transport: Transport::Quic })
            },
            TunnelDot::Warning,
            Some(("Settings differ", Warning)),
            "Settings differ",
            "prod-web-01 uses TCP, prod-db-01 uses QUIC.",
            Some("Reapply…"),
        ),
        (
            "no rule on the other side",
            |net| net.mock.edit_tunnels(net.db, |own| own.peers[0].rules.clear()),
            TunnelDot::Warning,
            Some(("Settings differ", Warning)),
            "Settings differ",
            "prod-web-01 forwards to 127.0.0.1:5432/TCP, for which prod-db-01 has no setting.",
            Some("Reapply…"),
        ),
        (
            "a silent service",
            |net| {
                net.mock
                    .edit_tunnels(net.web, |own| own.traffic.insert(1, status(1, 0, Some(RuleFault::Target))));
            },
            TunnelDot::Good,
            Some(("Service does not answer", Warning)),
            "Normal",
            "127.0.0.1:5432 on prod-db-01 refuses connections. Check whether postgres is running.",
            Some("Show Service"),
        ),
        (
            "as many connections as there can be",
            |net| {
                net.mock.edit_tunnels(net.web, |own| own.traffic.insert(1, status(1, 1024, None)));
            },
            TunnelDot::Good,
            None,
            "Normal",
            "",
            None,
        ),
        (
            "the port of the entry is taken",
            |net| {
                net.mock
                    .edit_tunnels(net.web, |own| own.traffic.insert(1, status(1, 0, Some(RuleFault::PortInUse))));
            },
            TunnelDot::Alert,
            Some(("Port in use", Alert)),
            "Port in use",
            "15432/TCP on prod-web-01 is in use by another program.",
            None,
        ),
        (
            "the port of the entry is taken and the settings differ",
            |net| {
                net.mock.edit_tunnels(net.db, |own| own.peers[0].rules.clear());
                net.mock
                    .edit_tunnels(net.web, |own| own.traffic.insert(1, status(1, 0, Some(RuleFault::PortInUse))));
            },
            TunnelDot::Alert,
            Some(("Port in use", Alert)),
            "Port in use",
            "15432/TCP on prod-web-01 is in use by another program.",
            None,
        ),
        (
            "the process does not answer",
            |net| net.mock.edit_tunnels(net.web, |own| own.silent = true),
            TunnelDot::Warning,
            Some(("Status unknown", Warning)),
            "Status unknown",
            "The tunnel service on prod-web-01 does not answer.",
            Some("Show Service"),
        ),
        (
            "the other host does not know the rule and is not connected",
            |net| {
                net.mock
                    .edit_tunnels(net.web, |own| own.traffic.insert(1, status(1, 0, Some(RuleFault::Unknown))));
                leave(net, net.db);
            },
            TunnelDot::Warning,
            Some(("Settings differ", Warning)),
            "Settings differ",
            "for which prod-db-01 has no setting.",
            None,
        ),
        (
            "the other host is not connected",
            |net| {
                net.mock
                    .edit_tunnels(net.db, |own| own.peers[0].kind = TunnelKind::Direct { transport: Transport::Tcp });
                leave(net, net.db);
            },
            TunnelDot::Good,
            None,
            "Normal",
            "",
            None,
        ),
    ];
    for (name, prepare, dot, state, status, banner, button) in cases {
        let net = net().await;
        joined(&net);
        prepare(&net);
        let view = show(&net.app, net.web).await;
        let row = &view.rows[0];
        assert_eq!(row.dot, Some(dot), "{name}: {row:?}");
        let shown = row.state.as_ref().map(|state| (state.text.as_str(), state.tone));
        assert_eq!(shown, state, "{name}");
        select(&net.app, &row.key);
        let detail = net.tunnels.forwards(net.web.to_string()).detail.unwrap();
        assert_eq!(detail.sections[1].facts[5].value.text, status, "{name}");
        let text = detail
            .banner
            .as_ref()
            .map(|banner| format!("{} {}", banner.title, banner.text))
            .unwrap_or_default();
        assert_eq!(text.is_empty(), banner.is_empty(), "{name}: {text}");
        assert!(text.contains(banner), "{name}: {text}");
        let shown = detail.banner.and_then(|banner| banner.button).map(|button| button.text);
        assert_eq!(shown.as_deref(), button, "{name}");
        let active = &detail.sections[0].facts[4];
        let full = name.starts_with("as many");
        assert_eq!((active.value.tone == Warning, active.note.is_some()), (full, full), "{name}");
        if full {
            assert_eq!((active.value.text.as_str(), active.note.as_deref()), ("1,024", Some("limit reached")));
        }
        agrees(&net.app, net.web, &view).await;
    }
}

pub(super) fn leave(net: &Net, gone: Uuid) {
    let stay = [net.web, net.db, net.nas].into_iter().enumerate().filter(|(_, id)| *id != gone);
    let line = |(i, id)| {
        (
            id,
            Watched {
                token: 1,
                line: Line(100 + i as u64),
            },
        )
    };
    net.app.monitor().sessions(2, stay.map(line).collect());
}

pub(super) fn probed_slowly(net: &Net, round: u64) -> Gate {
    let probes = net.mock.calls().into_iter().filter(|call| call.starts_with(method::AGENT_PROBE)).count();
    let gate = net.mock.gate(method::AGENT_PROBE, probes as u32 + 1);
    let line = |(id, line)| (id, Watched { token: 1, line: Line(line) });
    let lines = [(net.web, 100), (net.db, 300 + round), (net.nas, 102)].map(line);
    net.app.monitor().sessions(3 + round, lines.into());
    gate
}

#[tokio::test(start_paused = true)]
async fn a_host_whose_agent_is_not_found_yet_is_not_taken_for_unconnected() {
    let net = net().await;
    joined(&net);
    let view = show(&net.app, net.web).await;
    select(&net.app, &view.rows[0].key);
    let note = || {
        let detail = net.tunnels.forwards(net.web.to_string()).detail.unwrap();
        let mut facts = detail.sections.into_iter().flat_map(|section| section.facts);
        facts.find(|fact| fact.label == "Target Host").unwrap().note
    };
    let delete = || net.tunnels.act(net.web.to_string(), view.rows[0].delete.clone().unwrap().action);
    let question = || match net.form().stage {
        TunnelStage::Question { message, .. } => message,
        stage => panic!("{stage:?}"),
    };
    leave(&net, net.db);
    seconds(2).await;
    assert_eq!(note().as_deref(), Some("Not connected"));

    let gate = probed_slowly(&net, 0);
    seconds(2).await;
    assert_eq!(note(), None);
    delete();
    seconds(5).await;
    let form = net.form();
    assert_eq!((form.stage, form.title.as_str()), (TunnelStage::Reading, "Delete this port forward?"));
    assert_eq!((form.reading.as_deref(), form.next), (Some("Reading the hosts…"), None));
    gate.release();
    seconds(3).await;
    assert_eq!(net.form().title, "Delete this port forward?");
    assert!(question().contains("prod-db-01"), "{}", question());
    net.tunnels.close();

    for (round, installed, remark, reason) in [
        (1, Installed::Absent, "Agent not installed", "The agent is not installed on prod-db-01"),
        (2, Installed::Outdated, "Agent update required", "The agent on prod-db-01 needs an update"),
    ] {
        net.mock.set_agent(net.db, agent(installed));
        let gate = probed_slowly(&net, round);
        seconds(1).await;
        delete();
        assert_eq!(net.form().stage, TunnelStage::Reading);
        gate.release();
        seconds(4).await;
        assert_eq!(note().as_deref(), Some(remark));
        assert_eq!(net.form().title, "Delete only the part on prod-web-01?");
        assert_eq!(question(), format!("{reason}, so only the part on prod-web-01 can be deleted now."));
        net.tunnels.close();
    }

    net.mock.set_agent(net.db, agent(Installed::Running));
    net.mock.edit_tunnels(net.web, |own| own.peers[0].host = None);
    let gate = probed_slowly(&net, 3);
    seconds(6).await;
    assert_eq!(note(), None, "it can be the host that was not asked for its key yet");
    gate.release();
}

fn enters(net: &Net, host: Uuid) {
    net.mock.edit_tunnels(host, |own| {
        own.revision += 1;
        own.peers[0].rules = vec![TunnelRule {
            id: 3,
            protocol: Protocol::Tcp,
            side: Side::Entry { port: 9000, source: None },
            opened: true,
            service: None,
        }];
    });
}

#[tokio::test(start_paused = true)]
async fn a_question_for_the_whole_tunnel_is_only_put_while_nothing_uses_it() {
    type Case = (&'static str, fn(&Net), bool);
    let cases: [Case; 4] = [
        ("still empty", |net| net.mock.edit_tunnels(net.db, |own| own.peers[0].rules.clear()), true),
        ("only an exit there", |_| {}, true),
        ("an entry there", |net| enters(net, net.db), false),
        (
            "an entry here by now",
            |net| {
                net.mock.edit_tunnels(net.db, |own| own.peers.clear());
                enters(net, net.web);
            },
            false,
        ),
    ];
    for (name, change, put) in cases {
        let net = net().await;
        joined(&net);
        net.mock.edit_tunnels(net.web, |own| own.peers[0].rules.clear());
        show(&net.app, net.web).await;
        let gate = probed_slowly(&net, 0);
        seconds(2).await;
        let view = net.tunnels.forwards(net.web.to_string());
        let delete = view.banners[0].button.clone().unwrap().action;
        net.tunnels.act(net.web.to_string(), delete);
        assert_eq!(net.form().stage, TunnelStage::Reading, "{name}");
        change(&net);
        let before = net.sides();
        seconds(6).await;
        gate.release();
        seconds(6).await;
        let form = net.form();
        assert_eq!(form.title, "Delete the tunnel to prod-db-01?", "{name}");
        if put {
            assert!(matches!(form.stage, TunnelStage::Question { .. }), "{name}: {form:?}");
            continue;
        }
        assert_eq!((form.stage, form.reading, form.next), (TunnelStage::Reading, None, None), "{name}");
        assert_eq!(
            form.error.as_deref(),
            Some("The state of the hosts has changed, so the operation was stopped."),
            "{name}"
        );
        net.tunnels.start();
        seconds(2).await;
        assert_eq!(net.sides(), before, "{name}");
        net.tunnels.close();
        assert_eq!(net.tunnels.form(), None, "{name}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_deletion_does_not_wait_for_ever_for_the_other_host() {
    type Case = (&'static str, fn(&Net), &'static str);
    let whole = "Delete the tunnel to prod-db-01?";
    let cases: [Case; 3] = [
        ("a forward", |_| {}, "Delete only the part on prod-web-01?"),
        ("an empty tunnel", |net| net.mock.edit_tunnels(net.web, |own| own.peers[0].rules.clear()), whole),
        ("an orphaned one", |net| net.mock.edit_tunnels(net.db, |own| own.peers.clear()), whole),
    ];
    for (name, prepare, title) in cases {
        let net = net().await;
        joined(&net);
        prepare(&net);
        let view = show(&net.app, net.web).await;
        let button = view.rows.first().and_then(|row| row.delete.clone()).or_else(|| view.banners[0].button.clone());
        let _gate = probed_slowly(&net, 0);
        seconds(2).await;
        net.tunnels.act(net.web.to_string(), button.unwrap().action);
        seconds(18).await;
        assert_eq!(net.form().stage, TunnelStage::Reading, "{name}");
        seconds(4).await;
        let form = net.form();
        let TunnelStage::Question { message, .. } = &form.stage else {
            panic!("{name}: {form:?}")
        };
        assert_eq!(form.title, title, "{name}");
        assert!(message.contains("cannot be read"), "{name}: {message}");
        let there = net.side(net.db);
        net.tunnels.start();
        net.settle().await;
        assert_eq!((net.tunnels.form(), net.side(net.web).0, net.side(net.db)), (None, vec![], there), "{name}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_host_that_was_read_before_it_had_a_key_is_read_again() {
    for marked in [true, false] {
        let net = net().await;
        let key = net.mock.edit_tunnels(net.db, |own| own.key.take());
        show(&net.app, net.web).await;
        show(&net.app, net.db).await;
        net.mock.edit_tunnels(net.db, |own| own.key = key);
        joined(&net);
        net.mock
            .edit_tunnels(net.db, |own| own.peers[0].rules[0].side = Side::Exit { address: None, port: 8000 });
        if !marked {
            net.mock.edit_tunnels(net.web, |own| own.peers[0].host = None);
        }
        let view = show(&net.app, net.web).await;
        assert_eq!(view.rows[0].dot, Some(TunnelDot::Warning), "{marked}: {view:?}");
        assert_eq!(view.rows[0].state.as_ref().unwrap().text, "Settings differ", "{marked}");
    }
}

#[tokio::test(start_paused = true)]
async fn an_old_reading_does_not_say_that_the_tunnel_is_gone() {
    let net = net().await;
    joined(&net);
    net.mock.edit_tunnels(net.db, |own| own.peers.clear());
    let view = show(&net.app, net.web).await;
    assert_eq!((view.rows[0].dot, view.banners.len()), (Some(TunnelDot::Off), 1));
    net.app.monitor().uninstall_agent(net.db.to_string(), false).await.unwrap();
    seconds(4).await;
    let view = net.tunnels.forwards(net.web.to_string());
    assert_eq!((view.rows[0].dot, view.banners.len()), (Some(TunnelDot::Connecting), 0), "{view:?}");
}

#[tokio::test(start_paused = true)]
async fn the_side_that_is_called_names_its_own_port() {
    let board = Board::new(Scene::Unreachable, &[]).await;
    let view = board.show("prod-web-01").await;
    select(&board.app, &view.rows[4].key);
    let detail = board.app.tunnels().forwards(board.id("prod-web-01").to_string()).detail.unwrap();
    let banner = detail.banner.unwrap();
    assert_eq!(
        (detail.dot, banner.title.as_str()),
        (Some(TunnelDot::Alert), "The target host cannot be reached.")
    );
    assert!(banner.text.starts_with("nas-home has not connected since "), "{}", banner.text);
    assert!(
        banner
            .text
            .ends_with(". Check whether that host is online and can reach 31764/UDP of prod-web-01."),
        "{}",
        banner.text
    );
    let web = board.id("prod-web-01");
    let taken = Some(ListenFault::PortInUse);
    for (listen, state) in [
        (ListenFaults { tcp: taken, quic: None }, "Target host unreachable"),
        (ListenFaults { tcp: None, quic: taken }, "Tunnel port in use"),
    ] {
        board.mock.edit_tunnels(web, |own| own.listen = listen);
        seconds(6).await;
        let detail = board.app.tunnels().forwards(web.to_string()).detail.unwrap();
        assert_eq!(detail.sections[1].facts[5].value.text, state);
    }
    let nas = board.show("nas-home").await;
    assert_eq!(nas.incoming[0].state.as_ref().unwrap().text, "Connecting");
}

#[tokio::test(start_paused = true)]
async fn the_choice_survives_a_read_and_falls_on_nothing_when_its_row_goes() {
    let net = net().await;
    joined(&net);
    let manage = net.app.manage();
    let view = show(&net.app, net.web).await;
    select(&net.app, &view.rows[0].key);
    seconds(12).await;
    manage.refresh(false).wait().await;
    seconds(1).await;
    assert!(manage.state().detail_shown);
    let id = net.mock.edit_tunnels(net.web, |own| {
        own.revision += 1;
        own.peers[0].rules.pop().unwrap().id
    });
    assert_eq!(id, 1);
    seconds(6).await;
    let view = net.tunnels.forwards(net.web.to_string());
    assert_eq!((view.detail, view.rows.len()), (None, 0));
    assert!(!manage.state().detail_shown);
}

#[tokio::test(start_paused = true)]
async fn the_note_is_for_forwards_of_the_firewall_to_other_hosts() {
    let net = net().await;
    joined(&net);
    let to = |address: Option<&str>| rokan_core::collect::manage::Forward {
        protocol: rokan_core::collect::manage::RuleProtocol::Tcp,
        port: 8443,
        source: None,
        to_address: address.map(str::to_owned),
        to_port: 443,
    };
    for (forwards, noted) in [(vec![], false), (vec![to(None)], false), (vec![to(None), to(Some("10.0.3.8"))], true)] {
        net.mock.edit_firewall(net.web, |state| state.forwards = forwards);
        let view = show(&net.app, net.web).await;
        assert_eq!(view.note.is_some(), noted, "{:?}", view.rows);
    }
}

#[tokio::test(start_paused = true)]
async fn what_only_one_host_still_has_is_named_and_can_go() {
    let net = net().await;
    joined(&net);
    net.mock.edit_tunnels(net.web, |own| {
        own.revision += 1;
        own.peers.clear();
    });
    net.mock.edit_firewall(net.web, |state| state.entries.truncate(1));
    let view = show(&net.app, net.db).await;
    let rows: Vec<_> = view.incoming.iter().map(incoming).collect();
    assert_eq!(rows, ["From prod-web-01 127.0.0.1:5432 Direct TLS Off Delete…"]);
    let banner = &view.banners[0];
    assert_eq!(view.banners.len(), 1);
    assert_eq!(banner.title, "prod-web-01 no longer has the tunnel to this host.");
    assert_eq!(banner.text, "The direct TLS service and the rule that allows 28417/TCP are still on this host.");
    assert_eq!(net.writes(), [] as [&str; 0], "nothing goes by itself");
    net.tunnels.act(net.db.to_string(), banner.button.clone().unwrap().action);
    let form = net.form();
    assert_eq!(
        (form.title.as_str(), form.next.as_deref()),
        ("Delete the tunnel to prod-web-01?", Some("Delete"))
    );
    let TunnelStage::Question { message, tunnel: None } = form.stage else {
        panic!("{:?}", form.stage)
    };
    assert_eq!(
        message,
        "The direct TLS service on prod-db-01 and the rule that allows 28417/TCP are removed too."
    );
    net.tunnels.start();
    net.settle().await;
    assert_eq!(net.tunnels.form(), None);
    assert_eq!(net.writes(), ["db closes 28417/tcp from 203.0.113.24", "db confirms", "db forgets"]);
    seconds(2).await;
    assert_eq!(net.tunnels.forwards(net.db.to_string()).count, 0);

    // The entry has a tunnel that nothing uses.
    joined(&net);
    net.mock.edit_tunnels(net.web, |own| own.peers[0].rules.clear());
    net.mock.edit_tunnels(net.db, |own| own.peers.clear());
    let view = show(&net.app, net.web).await;
    assert_eq!((view.count, view.banners.len()), (0, 1));
    assert_eq!(view.banners[0].title, "prod-db-01 no longer has the tunnel to this host.");
    assert_eq!(view.banners[0].text, "The direct TLS service is still on this host.");
}

#[tokio::test(start_paused = true)]
async fn a_tunnel_without_a_forward_goes_from_both_hosts() {
    let net = net().await;
    joined(&net);
    net.mock.edit_tunnels(net.web, |own| own.peers[0].rules.clear());
    let view = show(&net.app, net.web).await;
    assert_eq!(view.banners[0].title, "No port forward uses the tunnel to prod-db-01.");
    net.tunnels.act(net.web.to_string(), view.banners[0].button.clone().unwrap().action);
    assert_eq!(net.form().title, "Delete the tunnel to prod-db-01?");
    net.tunnels.start();
    net.settle().await;
    assert_eq!((net.side(net.web).0.len(), net.side(net.db).0.len()), (0, 0));

    // A forward whose target lost its rule is named by its entry, not here as a tunnel without a use.
    joined(&net);
    net.mock.edit_tunnels(net.db, |own| own.peers[0].rules.clear());
    assert_eq!(show(&net.app, net.db).await.banners, []);
}

#[tokio::test(start_paused = true)]
async fn each_scene_of_the_list_shows_its_state() {
    for (scene, row, state) in [
        (Scene::List, 3, None),
        (Scene::Connecting, 3, Some("Connecting")),
        (Scene::Unreachable, 4, Some("Target host unreachable")),
        (Scene::Differs, 5, Some("Settings differ")),
        (Scene::NoService, 3, Some("Service does not answer")),
        (Scene::Limit, 3, None),
    ] {
        let view = Board::new(scene, &[]).await.show("prod-web-01").await;
        let shown = view.rows[row].state.as_ref().map(|state| state.text.as_str());
        assert_eq!(shown, state, "{scene:?}");
    }
    let view = Board::new(Scene::Orphaned, &[]).await.show("prod-db-01").await;
    assert_eq!((view.incoming[0].dot, view.banners.len()), (TunnelDot::Off, 1));
}

#[tokio::test(start_paused = true)]
async fn a_forward_goes_from_both_hosts_with_its_tunnel_or_without() {
    for connected in [true, false] {
        for whole in [true, false] {
            let name = format!("connected {connected}, whole {whole}");
            let net = net().await;
            joined(&net);
            net.mock.edit_tunnels(net.web, |own| own.traffic.insert(1, status(1, 3, None)));
            if !connected {
                leave(&net, net.db);
            }
            let view = show(&net.app, net.web).await;
            let there = net.side(net.db);
            net.tunnels.act(net.web.to_string(), view.rows[0].delete.clone().unwrap().action);
            let form = net.form();
            let TunnelStage::Question { message, tunnel: Some(tunnel) } = form.stage else {
                panic!("{name}: {:?}", form.stage)
            };
            assert_eq!((tunnel.title.as_str(), tunnel.on), ("Delete the tunnel to prod-db-01 as well", true));
            if connected {
                assert_eq!((form.title.as_str(), form.next.as_deref()), ("Delete this port forward?", Some("Delete")));
                assert_eq!(
                    message,
                    "prod-web-01:15432 will no longer forward to prod-db-01. Connections that will be cut: 3."
                );
                assert_eq!(
                    tunnel.text,
                    "No other forward uses this tunnel. The direct TLS service on both hosts and the rule that allows 28417/TCP are removed too."
                );
            } else {
                assert_eq!(
                    (form.title.as_str(), form.next.as_deref()),
                    ("Delete only the part on prod-web-01?", Some("Delete This Part"))
                );
                assert!(message.starts_with("prod-db-01 is not connected"), "{message}");
            }
            net.edit([TunnelChange::WithTunnel { on: whole }]);
            net.tunnels.start();
            net.settle().await;
            assert_eq!(net.tunnels.form(), None, "{name}");
            let mut expected = vec!["web closes 15432/tcp", "web confirms"];
            expected.push(if whole { "web forgets" } else { "web drops rule 1" });
            if connected && whole {
                expected.extend(["db closes 28417/tcp from 203.0.113.24", "db confirms", "db forgets"]);
            } else if connected {
                expected.push("db drops rule 1");
            }
            assert_eq!(net.writes(), expected, "{name}");
            if !connected {
                assert_eq!(net.side(net.db), there);
            }
            let (kind, text) = &net.activity()[0];
            assert_eq!(*kind, ActivityKind::ManagementDone);
            assert!(text.contains("prod-web-01:15432 → prod-db-01"), "{text}");
            assert_eq!(net.tunnels.forwards(net.web.to_string()).rows.len(), 0);
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_deletion_can_be_left_and_does_what_it_can() {
    let net = net().await;
    joined(&net);
    let before = net.sides();
    let view = show(&net.app, net.web).await;
    let action = view.rows[0].delete.clone().unwrap().action;
    net.tunnels.act(net.web.to_string(), action.clone());
    net.tunnels.close();
    assert_eq!((net.tunnels.form(), net.sides() == before), (None, true));

    net.tunnels.act(net.web.to_string(), action);
    net.mock.set_reachable(net.web, vec![false, false]);
    net.tunnels.start();
    assert_eq!(net.form().back, None, "it cannot be undone");
    net.tunnels.cancel();
    net.settle().await;
    let form = net.form();
    let (failure, left, reason) = net.failure();
    assert_eq!(failure.title, "The deletion failed.");
    assert_eq!(left, ["Could not be deleted on prod-web-01: firewall rule 15432/TCP, tunnel to prod-db-01."]);
    assert!(reason.contains("No new SSH connection to prod-web-01"), "{reason}");
    assert_eq!(form.next.as_deref(), Some("Retry"));
    assert_eq!((net.side(net.web).0.len(), net.side(net.db).0.len()), (1, 0), "the other host is done");
    assert_eq!(net.activity()[0].0, ActivityKind::ManagementFailed);
    net.tunnels.retry();
    net.settle().await;
    assert_eq!(net.tunnels.form(), None);
    assert_eq!((net.side(net.web).0.len(), net.side(net.web).1.len()), (0, 1));
}

#[tokio::test(start_paused = true)]
async fn a_deletion_ends_well_wherever_an_answer_is_lost() {
    let count = {
        let net = net().await;
        joined(&net);
        let view = show(&net.app, net.web).await;
        net.app.manage().unwatch();
        net.tunnels.act(net.web.to_string(), view.rows[0].delete.clone().unwrap().action);
        let before = net.asked();
        net.tunnels.start();
        net.settle().await;
        net.asked() - before
    };
    for at in 0..count {
        for broken in [
            MockBreak::Lost(ManageFault::Timeout),
            MockBreak::Unanswered(ManageFault::Timeout),
            MockBreak::Refused(ManageError::Busy),
            MockBreak::Refused(ManageError::Conflict),
        ] {
            let net = net().await;
            joined(&net);
            let view = show(&net.app, net.web).await;
            net.tunnels.act(net.web.to_string(), view.rows[0].delete.clone().unwrap().action);
            net.app.manage().unwatch();
            turn().await;
            net.tunnels.start();
            net.mock.break_agents(at, broken);
            net.settle().await;
            if net.tunnels.form().is_some() {
                net.tunnels.retry();
                net.settle().await;
            }
            assert_eq!(net.tunnels.form(), None, "{at}: {:?}", net.writes());
            for host in [net.web, net.db] {
                let (peers, rules, pending, ..) = net.side(host);
                assert_eq!((peers.len(), rules.len(), pending), (0, 1, false), "{at}");
            }
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_shared_port_stays_open_until_its_last_tunnel_goes() {
    let forward = |net: &Net, host: Uuid| {
        let view = net.tunnels.forwards(host.to_string());
        view.rows[0].delete.clone().unwrap().action
    };
    for source in [None, Some("203.0.113.24")] {
        let net = net().await;
        net.mock.join_tunnels((net.web, "prod-web-01"), (net.db, "prod-db-01"), "203.0.113.31:28417");
        net.mock.join_tunnels((net.nas, "nas-home"), (net.db, "prod-db-01"), "203.0.113.31:28417");
        net.mock.edit_firewall(net.db, |state| state.entries.push(rule(28417, source)));
        if source.is_some() {
            net.mock.edit_firewall(net.db, |state| state.entries.push(rule(28417, None)));
        }
        show(&net.app, net.web).await;
        net.tunnels.act(net.web.to_string(), forward(&net, net.web));
        let TunnelStage::Question { tunnel: Some(tunnel), .. } = net.form().stage else {
            panic!()
        };
        assert_eq!(
            tunnel.text,
            "No other forward uses this tunnel. The direct TLS service and the rules that other tunnels need stay."
        );
        net.tunnels.start();
        net.settle().await;
        let sources = |net: &Net| net.side(net.db).1.into_iter().skip(1).map(|rule| rule.source).collect::<Vec<_>>();
        assert_eq!(sources(&net), [None], "{source:?}");
        show(&net.app, net.nas).await;
        net.tunnels.act(net.nas.to_string(), forward(&net, net.nas));
        net.tunnels.start();
        net.settle().await;
        assert_eq!((net.side(net.db).0.len(), sources(&net)), (0, vec![]));
    }
}

#[tokio::test(start_paused = true)]
async fn an_undo_leaves_the_port_to_a_tunnel_that_came_meanwhile() {
    let net = net().await;
    net.choose_db().await;
    net.edit([TunnelChange::Transport { quic: false }]);
    net.mock.edit_tunnels(net.web, |own| own.egress = "10.0.0.5".parse().ok());
    net.choose_db().await;
    net.mock.set_reachable(net.web, vec![false, false]);
    let gate = net.mock.gate("reachable", 2);
    net.start();
    seconds(20).await;
    net.mock.join_tunnels((net.nas, "nas-home"), (net.db, "prod-db-01"), "203.0.113.31:28417");
    gate.release();
    net.settle().await;
    let (peers, rules, ..) = net.side(net.db);
    assert_eq!((peers.len(), peers[0].name.as_str()), (1, "nas-home"));
    assert_eq!(rules[1..], [plain(rule(28417, None)).unwrap()]);
}

#[tokio::test(start_paused = true)]
async fn an_undo_takes_only_what_was_written_here() {
    type Case = (&'static str, fn(&mut MockTunnels), usize, &'static str);
    let cases: [Case; 2] = [
        (
            "another rule with the same number",
            |own| own.peers[0].rules[0].side = Side::Exit { address: None, port: 9999 },
            1,
            "prod-web-01",
        ),
        ("another name", |own| own.peers[0].name = "renamed".into(), 0, "renamed"),
    ];
    for (name, change, rules, peer) in cases {
        let net = net().await;
        net.choose_db().await;
        net.mock.edit_tunnels(net.db, |own| own.closed = true);
        net.start();
        seconds(10).await;
        net.mock.edit_tunnels(net.db, |own| {
            own.revision += 1;
            change(own);
        });
        net.tunnels.cancel();
        net.settle().await;
        let peers = net.side(net.db).0;
        assert_eq!(
            (peers.len(), peers[0].rules.len(), peers[0].name.as_str()),
            (1, rules, peer),
            "{name}: {:?}",
            net.writes()
        );
    }

    // What was half there gets its old name and mark back.
    let net = net().await;
    joined(&net);
    net.mock.edit_tunnels(net.web, |own| own.peers.clear());
    net.mock
        .edit_tunnels(net.db, |own| (own.peers[0].name, own.peers[0].host) = ("old name".into(), None));
    let before = net.side(net.db).0;
    net.choose_db().await;
    net.mock.edit_tunnels(net.web, |own| {
        own.refusal = Some(ManageError::Failed { message: "x".into() });
    });
    net.start();
    net.settle().await;
    assert!(net.writes().iter().any(|line| line.starts_with("db knows prod-web-01")));
    assert_eq!(net.side(net.db).0, before);
}

#[tokio::test(start_paused = true)]
async fn another_server_at_the_address_is_left_alone() {
    let net = net().await;
    net.choose_db().await;
    net.mock.edit_tunnels(net.db, |own| own.closed = true);
    net.start();
    seconds(10).await;
    let writes = net.writes();
    net.mock.edit_tunnels(net.db, |own| own.key = PublicKey::from_raw(&[9; 32]));
    net.tunnels.cancel();
    net.settle().await;
    let after = net.writes();
    assert!(after[writes.len()..].iter().all(|line| line.starts_with("web ")), "{after:?}");
    assert_eq!(net.failure().1.len(), 1);
}

#[tokio::test(start_paused = true)]
async fn an_answer_that_is_lost_is_looked_up_once_the_agent_is_done() {
    let net = net().await;
    net.choose_db().await;
    let before = net.asked();
    net.start();
    // Reading takes eight requests and the look before the first write one.
    net.mock.break_agents(9, MockBreak::Lost(ManageFault::Timeout));
    net.settle().await;
    assert!(is_done(&net), "{:?}", net.form().stage);
    assert!(net.asked() > before);
    let start = format!("{} {} ", method::MANAGE, net.db);
    let calls = net.mock.calls();
    let calls: Vec<_> = calls.iter().filter_map(|call| call.strip_prefix(&start)).collect();
    let lost = calls.iter().position(|call| call.ends_with("tunnel_apply")).unwrap();
    assert!(calls[lost + 1].ends_with("tunnel_prepare"), "{calls:?}");
    assert!(calls[lost + 2].ends_with("tunnel_list"), "{calls:?}");
}

#[tokio::test(start_paused = true)]
async fn the_monitor_learns_of_a_change_that_waits() {
    let net = net().await;
    let change = |port| GuardedChange::Firewall {
        change: FirewallChange::Add {
            rule: plain(rule(port, None)).unwrap(),
            first: false,
        },
    };
    let pending = PendingChange {
        id: "theirs".into(),
        change: change(9),
        seconds: 60,
    };
    net.mock.edit_firewall(net.db, |state| state.pending = Some(pending.clone()));
    net.choose_db().await;
    let monitor = net.app.monitor();
    assert_eq!(monitor.pending_firewall(net.db).map(|pending| pending.id), Some("theirs".into()));
    net.mock.edit_firewall(net.db, |state| state.pending = None);
    net.choose(net.nas, None, 5000).await;
    net.choose_db().await;
    assert_eq!(monitor.pending_firewall(net.db), None);
}

#[tokio::test(start_paused = true)]
async fn what_others_changed_and_was_reverted_too_is_said() {
    let others = |state: &mut FirewallState| {
        let revert = LastOutcome {
            id: "old".into(),
            at: 0,
            change: GuardedChange::Firewall {
                change: FirewallChange::Disable,
            },
            kind: LastKind::RevertFailed { message: "x".into() },
        };
        state.last = Some(revert);
    };
    let net = net().await;
    net.choose_db().await;
    net.mock.set_reachable(net.db, vec![false, false]);
    let gate = net.mock.gate("reachable", 1);
    net.start();
    seconds(3).await;
    net.mock.edit_firewall(net.db, others);
    gate.release();
    net.settle().await;
    assert!(net.failure().2.contains("Other changes made in the meantime"), "{}", net.failure().2);

    let net = super::tests::net().await;
    net.choose_db().await;
    let gate = net.mock.gate("reachable", 1);
    net.start();
    seconds(3).await;
    net.mock.edit_firewall(net.db, others);
    net.tunnels.cancel();
    gate.release();
    net.settle().await;
    assert_eq!(
        net.failure().1,
        ["The change to the firewall of prod-db-01 was reverted, and with it other changes made meanwhile."]
    );
}

#[tokio::test(start_paused = true)]
async fn the_entrys_settings_are_written_to_the_target_again() {
    type Case = (&'static str, fn(&Net), &'static str, &'static [&'static str]);
    let cases: [Case; 3] = [
        (
            "service",
            |net| {
                net.mock.edit_tunnels(net.db, |own| {
                    own.peers[0].rules[0].side = Side::Exit { address: None, port: 8000 };
                })
            },
            "127.0.0.1:5432 · prod-web-01 only (Was 8000/TCP)",
            &["db knows prod-web-01 exit 5432"],
        ),
        (
            "rule",
            |net| net.mock.edit_tunnels(net.db, |own| own.peers[0].rules.clear()),
            "127.0.0.1:5432 · prod-web-01 only",
            &["db knows prod-web-01 exit 5432"],
        ),
        (
            "transport and the port for it",
            |net| {
                net.mock
                    .edit_tunnels(net.web, |own| own.peers[0].kind = TunnelKind::Direct { transport: Transport::Quic });
                net.mock.edit_tunnels(net.db, |own| own.peers[0].rules[0].id = 1);
            },
            "28417/UDP · Source 203.0.113.24",
            &[
                "db knows prod-web-01 exit 5432",
                "db opens 28417/udp from 203.0.113.24",
                "db confirms",
                "db closes 28417/tcp from 203.0.113.24",
                "db confirms",
            ],
        ),
    ];
    for (name, prepare, row, writes) in cases {
        for fails in [false, true] {
            let net = net().await;
            joined(&net);
            prepare(&net);
            let before = net.sides();
            let view = show(&net.app, net.web).await;
            select(&net.app, &view.rows[0].key);
            let detail = net.tunnels.forwards(net.web.to_string()).detail.unwrap();
            net.tunnels.act(net.web.to_string(), detail.banner.unwrap().button.unwrap().action);
            let form = net.form();
            assert_eq!((form.stage, form.reading.is_some()), (TunnelStage::Reading, true), "{name}");
            assert_eq!(form.title, "Reapply port forwarding");
            turn().await;
            let form = net.form();
            let TunnelStage::Confirm { sides, .. } = form.stage else {
                panic!("{name}: {:?}", form.stage)
            };
            assert_eq!((form.back.as_deref(), form.next.as_deref()), (Some("Cancel"), Some("Reapply")));
            assert_eq!((sides[0].rows.len(), sides[0].rows[0].note.as_deref()), (1, Some("Stays as it is")));
            let rows = sides[1].rows.iter();
            let rows: Vec<_> = rows
                .map(|row| match &row.note {
                    Some(note) => format!("{} ({note})", row.text),
                    None => row.text.clone(),
                })
                .collect();
            assert!(rows.contains(&row.to_owned()), "{name}: {rows:?}");
            if fails {
                net.mock.edit_tunnels(net.db, |own| own.closed = true);
            }
            net.tunnels.start();
            seconds(10).await;
            assert_eq!(net.writes(), writes[..if fails { writes.len().min(3) } else { writes.len() }], "{name}");
            if fails {
                net.tunnels.cancel();
                net.settle().await;
                assert_eq!(net.sides(), before, "{name}: {:?}", net.writes());
                continue;
            }
            assert!(is_done(&net), "{name}: {:?}", net.form().stage);
            assert_eq!(net.activity()[0].0, ActivityKind::ManagementDone);
            net.tunnels.close();
            seconds(3).await;
            let row = &net.tunnels.forwards(net.web.to_string()).rows[0];
            assert_eq!((row.dot, &row.state), (Some(TunnelDot::Good), &None), "{name}");
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_jump_arrives_with_the_host_it_was_meant_for() {
    let net = net().await;
    joined(&net);
    let manage = net.app.manage();
    let view = show(&net.app, net.db).await;
    let action = view.incoming[0].button.clone().unwrap().action;
    let jump = net.tunnels.act(net.db.to_string(), action.clone()).unwrap();
    assert_eq!((&jump.connection, jump.section), (&net.web.to_string(), ManageSection::Firewall));
    let view = show_only(&net, net.web).await;
    assert!(view.shown && view.rows[0].selected && view.detail.is_some());

    net.tunnels.act(net.db.to_string(), action);
    show_only(&net, net.nas).await;
    let view = show_only(&net, net.web).await;
    assert!(!view.rows.iter().any(|row| row.selected), "it was for the host after the jump only");

    let named = |unit: Option<&str>| {
        net.mock.edit_tunnels(net.web, |own| {
            own.revision += 1;
            own.traffic.insert(1, status(1, 0, Some(RuleFault::Target)));
            own.peers[0].rules[0].service.as_mut().unwrap().unit = unit.map(str::to_owned);
        });
    };
    named(None);
    let view = show(&net.app, net.web).await;
    select(&net.app, &view.rows[0].key);
    let detail = net.tunnels.forwards(net.web.to_string()).detail.unwrap();
    assert_eq!(detail.banner.unwrap().button, None, "only the process is known");
    named(Some("fail2ban.service"));
    seconds(6).await;
    let detail = net.tunnels.forwards(net.web.to_string()).detail.unwrap();
    let jump = net.tunnels.act(net.web.to_string(), detail.banner.unwrap().button.unwrap().action).unwrap();
    assert_eq!((&jump.connection, jump.section), (&net.db.to_string(), ManageSection::Services));
    manage.watch(net.db.to_string());
    seconds(3).await;
    assert_eq!(manage.state().section, ManageSection::Services);
    manage.refresh(false).wait().await;
    assert_eq!(manage.service_state().selected.unwrap().unit, "fail2ban.service");
}

#[tokio::test(start_paused = true)]
async fn a_jump_to_a_service_that_is_not_there_chooses_nothing() {
    let net = net().await;
    let manage = net.app.manage();
    let shown = || {
        let state = manage.state();
        assert_eq!(state.section, ManageSection::Services);
        let unit = manage.service_state().selected.map(|service| service.unit);
        (unit, state.issue.map(|issue| issue.message))
    };
    let jump = |name: &str| {
        let action = HostForwardAction::ShowService {
            connection: net.db.to_string(),
            name: name.into(),
        };
        net.tunnels.act(net.web.to_string(), action).unwrap()
    };
    jump("postgresql-14");
    manage.watch(net.db.to_string());
    for _ in 0..2 {
        seconds(3).await;
        manage.refresh(false).wait().await;
        assert_eq!(shown(), (None, Some("Item not found".into())));
    }

    // The ordinary way into the page chooses as ever.
    manage.select_section(ManageSection::Firewall);
    manage.select_section(ManageSection::Services);
    manage.refresh(false).wait().await;
    let (first, issue) = shown();
    assert_eq!((first.is_some(), issue), (true, None));
    jump("fail2ban");
    manage.refresh(false).wait().await;
    assert_eq!(shown(), (Some("fail2ban.service".into()), None));
}

#[tokio::test(start_paused = true)]
async fn what_a_jump_does_not_find_is_let_go() {
    let net = net().await;
    joined(&net);
    let peer = net.mock.edit_tunnels(net.db, |own| own.key.clone().unwrap().into());
    net.mock.edit_tunnels(net.web, |own| own.peers.clear());
    let key = HostForwardKey::Tunnel { peer, rule: Some(1) };
    let action = HostForwardAction::Show {
        connection: net.web.to_string(),
        key: key.clone(),
    };
    net.tunnels.act(net.db.to_string(), action);
    show_only(&net, net.web).await;
    let selected = || net.app.manage().forward_page().unwrap().selected.is_some();
    assert!(!selected());
    {
        let mut state = net.tunnels.inner.lock();
        let seen = state.seen.get_mut(&net.web).unwrap();
        (seen.state, seen.failure) = (None, Some(Text::new("manage-timeout")));
    }
    select(&net.app, &key);
    assert!(selected());
    seconds(1).await;
    assert!(!selected(), "the host has not said that it has it");
}

async fn show_only(net: &Net, host: Uuid) -> HostForwardsView {
    let manage = net.app.manage();
    manage.watch(host.to_string());
    manage.select_section(ManageSection::Firewall);
    seconds(3).await;
    net.tunnels.forwards(host.to_string())
}

#[tokio::test(start_paused = true)]
async fn an_uninstall_names_the_forwards_that_stop() {
    let board = Board::new(Scene::List, &[]).await;
    let ask = async |name| board.app.monitor().uninstall_confirmation(board.id(name).to_string()).await.unwrap();
    let lines = |prompt: &crate::monitor::UninstallPrompt| shown(&prompt.stops);
    let web = ask("prod-web-01").await;
    assert_eq!((web.keeps_title.as_deref(), web.keeps.len()), (None, 0));
    let open = |prompt: &crate::monitor::UninstallPrompt| {
        let line = prompt.message.lines().find(|line| line.starts_with("The firewall will still allow "));
        line.map(str::to_owned)
    };
    assert_eq!(
        open(&web).as_deref(),
        Some("The firewall will still allow 5432/TCP, 22000/UDP, 31764/UDP. Rules that are no longer needed have to be deleted there by hand.")
    );
    assert_eq!(web.stops_title.as_deref(), Some("These port forwards will stop"));
    assert_eq!(lines(&web), ["5432/TCP → prod-db-01 Direct TLS", "22000/UDP → nas-home Direct TLS · QUIC"]);
    let db = ask("prod-db-01").await;
    assert_eq!(lines(&db), ["127.0.0.1:5432 From prod-web-01 Direct TLS"]);
    assert_eq!(
        open(&db).as_deref(),
        Some("The firewall will still allow 28417/TCP. Rules that are no longer needed have to be deleted there by hand.")
    );
    let other = ask("prod-web-02").await;
    assert_eq!(open(&other), None);
    assert_eq!((other.stops_title, other.stops.len()), (None, 0));
    let calm = other.message;
    for (broken, warned) in [
        (MockBreak::Unanswered(ManageFault::Timeout), true),
        (MockBreak::Unanswered(ManageFault::NeedsUpdate), false),
        (MockBreak::Refused(ManageError::UNAVAILABLE), false),
    ] {
        board.mock.break_agents(2, broken);
        let prompt = ask("prod-web-02").await;
        assert_eq!(prompt.message.contains("The list of port forwards could not be read."), warned);
        assert_eq!(prompt.message == calm, !warned);
    }
}

fn shown(lines: &[HostForwardLine]) -> Vec<String> {
    let line = |line: &HostForwardLine| format!("{} {} {}", line.port, line.target, line.via);
    lines.iter().map(line).collect()
}

#[tokio::test(start_paused = true)]
async fn an_uninstall_names_the_forwards_that_stay() {
    let board = Board::new(Scene::WireGuard, &[]).await;
    let ask = async |name| board.app.monitor().uninstall_confirmation(board.id(name).to_string()).await.unwrap();
    for name in ["prod-web-01", "prod-web-02"] {
        board.mock.edit_tunnels(board.id(name), |own| {
            let peers = own.peers.iter_mut().filter(|peer| matches!(peer.kind, TunnelKind::WireGuard { .. }));
            peers.for_each(|peer| peer.opened = Some(Opening { source: None }));
        });
    }
    let web = ask("prod-web-01").await;
    assert_eq!(web.stops_title.as_deref(), Some("These port forwards will stop"));
    assert_eq!(
        shown(&web.stops),
        ["5432/TCP → prod-db-01 Direct TLS", "22000/UDP → nas-home Direct TLS · QUIC"]
    );
    assert_eq!(web.keeps_title.as_deref(), Some("These port forwards will stay"));
    assert_eq!(shown(&web.keeps), ["8081/TCP → prod-web-02 WireGuard"]);
    assert!(web.message.contains("will still allow 5432/TCP, 22000/UDP, 31764/UDP."), "{}", web.message);
    let other = ask("prod-web-02").await;
    assert_eq!((other.stops_title, other.stops.len()), (None, 0));
    assert_eq!(shown(&other.keeps), ["8080/TCP From prod-web-01 WireGuard"]);
    assert!(!other.message.contains("will still allow"), "{}", other.message);
}

#[tokio::test(start_paused = true)]
async fn the_tunnels_are_read_only_while_they_are_shown() {
    let net = net().await;
    joined(&net);
    let manage = net.app.manage();
    let during = async |time| net.reads_during(time, "tunnel_list").await;
    assert_eq!(during(60).await, [0, 0, 0], "no page");
    show(&net.app, net.web).await;
    assert_eq!(during(60).await, [12, 2, 0]);
    manage.show_forwards(false);
    seconds(1).await;
    assert_eq!(during(60).await, [0, 0, 0], "another tab");
    manage.show_forwards(true);
    seconds(1).await;
    net.app.set_password(None, "pw".into()).await.unwrap();
    net.app.lock().await;
    seconds(1).await;
    assert_eq!(during(60).await, [0, 0, 0], "locked");
    net.app.unlock("pw".into()).await;
    show(&net.app, net.web).await;
    assert_eq!(during(60).await, [12, 2, 0], "unlocked");
    manage.unwatch();
    seconds(1).await;
    assert_eq!(during(60).await, [0, 0, 0]);
}

#[tokio::test(start_paused = true)]
async fn a_host_is_asked_once_for_its_key() {
    let net = net().await;
    joined(&net);
    leave(&net, net.db);
    let count = || net.reads(net.nas, "tunnel_list");
    show(&net.app, net.web).await;
    net.app.manage().show_forwards(false);
    seconds(1).await;
    assert_eq!(count(), 1, "the host that is marked is not connected");

    let net = super::tests::net().await;
    joined(&net);
    net.mock.edit_tunnels(net.web, |own| own.peers[0].host = None);
    leave(&net, net.db);
    let count = || net.reads(net.nas, "tunnel_list");
    let manage = net.app.manage();
    show(&net.app, net.web).await;
    assert_eq!(count(), 1);
    let failure = |net: &Net| {
        let mut state = net.tunnels.inner.lock();
        let seen = state.seen.get_mut(&net.nas).unwrap();
        (seen.state, seen.failure) = (None, Some(Text::new("manage-unavailable")));
    };
    failure(&net);
    seconds(90).await;
    assert_eq!(count(), 1, "one that cannot answer is not asked again");
    manage.unwatch();
}

#[tokio::test(start_paused = true)]
async fn another_name_of_the_host_leads_to_it_too() {
    let net = net().await;
    joined(&net);
    let (key, peers) = net.mock.edit_tunnels(net.db, |own| (own.key.clone(), own.peers.clone()));
    net.mock.edit_tunnels(net.nas, |own| (own.key, own.peers) = (key, peers));
    leave(&net, net.db);
    let view = show(&net.app, net.web).await;
    assert_eq!(view.rows[0].target, "nas-home");
    net.tunnels.act(net.web.to_string(), view.rows[0].delete.clone().unwrap().action);
    assert_eq!(net.form().title, "Delete this port forward?");
}

#[tokio::test(start_paused = true)]
async fn only_a_reading_that_succeeded_says_what_is_gone() {
    let net = net().await;
    joined(&net);
    net.mock.edit_tunnels(net.db, |own| own.peers.clear());
    let view = show(&net.app, net.web).await;
    assert_eq!((view.banners.len(), view.rows[0].dot), (1, Some(TunnelDot::Off)));
    net.tunnels.inner.lock().seen.get_mut(&net.db).unwrap().failure = Some(Text::new("manage-timeout"));
    let view = net.tunnels.forwards(net.web.to_string());
    assert_eq!((view.banners.len(), view.rows[0].dot), (0, Some(TunnelDot::Connecting)));
}
