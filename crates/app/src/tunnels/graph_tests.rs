//! The topology on the hosts of the form (`Net`) and on the scenes of the mock (`Board`).

use super::list_tests::{Board, incoming, joined, leave, select, show};
use super::tests::{Net, net};
use super::*;
use crate::app::App;
use crate::backend::mock::{MockBreak, MockTunnelScene as Scene, method};
use crate::backend::{Backend, Installed};
use crate::latency::LatencyTone;
use crate::manage::ManageStatus;
use crate::settings::OverviewMode;
use crate::testing::{add_with_route, agent, draft, seconds, turn};
use rokan_core::collect::manage::{FirewallState, ManageError, RuleProtocol};
use rokan_core::collect::tunnel::{RuleFault, RuleStatus, Side};
use rokan_core::connections::{AuthRef, ConnectionDraft, ProxyConfig, SecretChange};
use rokan_core::ssh::{ManageFault, ProxyKind};

fn listed(app: &App) -> Vec<String> {
    app.hosts().names().into_iter().map(|(id, ..)| id.to_string()).collect()
}

fn topology(app: &App) -> Topology {
    app.tunnels().topology(listed(app))
}

async fn opened(app: &App) -> Topology {
    app.tunnels().claim_topology(true);
    seconds(8).await;
    let topology = topology(app);
    assert!(!topology.loading);
    topology
}

fn lines(topology: &Topology) -> Vec<String> {
    let name = |index: u32| topology.hosts[index as usize].name.as_str();
    let line = |link: &TopologyLink| {
        let arrow = if link.ends.both { "↔" } else { "→" };
        let transport = link.transport.as_ref().map(|transport| format!(" · {transport}")).unwrap_or_default();
        let state = link.state.as_ref().map(|state| format!(" [{}]", state.text)).unwrap_or_default();
        format!("{} {arrow} {} {}{transport}{state}", name(link.ends.from), name(link.ends.to), link.way)
    };
    topology.links.iter().map(line).collect()
}

fn notes(hosts: &[TopologyHost]) -> Vec<(&str, &str)> {
    hosts.iter().map(|host| (host.name.as_str(), host.note.as_str())).collect()
}

pub(super) async fn agrees(app: &App, entry: Uuid, page: &HostForwardsView) {
    let topology = opened(app).await;
    let entry = entry.to_string();
    let from = topology.hosts.iter().position(|host| host.connection.as_ref() == Some(&entry));
    let links: Vec<_> = topology.links.iter().filter(|link| !link.direct).collect();
    let rows: Vec<_> = page.rows.iter().filter(|row| row.dot.is_some()).collect();
    assert_eq!(links.len(), rows.len(), "{links:?}");
    for row in rows {
        let to = |link: &&&TopologyLink| topology.hosts[link.ends.to as usize].name == row.target;
        let link = links.iter().find(to).unwrap();
        assert_eq!((Some(link.ends.from as usize), link.dot), (from, row.dot), "{link:?}");
        select(app, &row.key);
        let detail = app.tunnels().forwards(entry.clone()).detail.unwrap();
        let mut facts = detail.sections.into_iter().flat_map(|section| section.facts);
        let delay = facts.find(|fact| fact.label == "Latency").unwrap().value;
        let wanted = row.state.clone().or(Some(delay).filter(|delay| delay.text != "—"));
        assert_eq!(link.state, wanted);
    }
}

fn fault(net: &Net, id: u32, fault: RuleFault) {
    let status = RuleStatus {
        id,
        active: 0,
        refused: 0,
        received: 0,
        sent: 0,
        fault: Some(fault),
    };
    net.mock.edit_tunnels(net.web, |own| own.traffic.insert(id, status));
}

fn forward(port: u16, to: &str, to_port: u16) -> Forward {
    Forward {
        protocol: RuleProtocol::Tcp,
        port,
        source: None,
        to_address: Some(to.into()),
        to_port,
    }
}

#[tokio::test(start_paused = true)]
async fn a_tunnel_known_from_both_ends_is_one_line() {
    let net = net().await;
    joined(&net);
    let topology = opened(&net.app).await;
    assert_eq!(lines(&topology), ["prod-web-01 → prod-db-01 Direct TLS [0.8 ms]"]);
    assert_eq!(notes(&topology.hosts), [("prod-db-01", "Target 1"), ("prod-web-01", "Entry 1")]);
    assert_eq!(notes(&topology.idle), [("nas-home", "")]);
    assert!(
        topology
            .hosts
            .iter()
            .chain(&topology.idle)
            .all(|host| host.connected && host.can_forward && !host.selected)
    );
    assert_eq!(topology.note, None);
    let link = &topology.links[0];
    assert_eq!(link.spoken, "prod-web-01 forwards to prod-db-01 · Direct TLS · 0.8 ms");
    net.tunnels.select_link(Some(link.key.clone()));
    let detail = net.tunnels.topology_detail().unwrap();
    let ends = (net.web.to_string(), Some(net.db.to_string()));
    assert_eq!((detail.title.as_str(), &detail.connection), ("prod-web-01 → prod-db-01", &ends.0));
    assert_eq!((detail.add.entry, detail.add.target), ends);
    assert_eq!((detail.dot, detail.banner, detail.route.is_some()), (Some(TunnelDot::Good), None, true));
    assert_eq!(detail.sections.iter().map(|section| section.title.as_str()).collect::<Vec<_>>(), ["Tunnel"]);
    let [group] = &detail.groups[..] else { panic!("{:?}", detail.groups) };
    let row = &group.rows[0];
    assert_eq!((group.title.as_str(), group.rows.len()), ("Forward", 1));
    assert_eq!([&row.port, &row.target, &row.source], ["15432/TCP", "127.0.0.1:5432", "Any"]);
    assert!(row.delete.is_some());
    let jump = net.tunnels.act(row.connection.clone(), row.show.action.clone()).unwrap();
    assert_eq!((jump.connection, jump.section), (net.web.to_string(), ManageSection::Firewall));
}

#[tokio::test(start_paused = true)]
async fn the_line_says_what_the_firewall_page_says() {
    for scene in [
        Scene::List,
        Scene::Connecting,
        Scene::Unreachable,
        Scene::Differs,
        Scene::NoService,
        Scene::Limit,
        Scene::WireGuard,
        Scene::WireGuardUnreachable,
        Scene::WireGuardDiffers,
        Scene::WireGuardDown,
        Scene::WireGuardForwardless,
    ] {
        let board = Board::new(scene, &[]).await;
        let page = board.show("prod-web-01").await;
        agrees(&board.app, board.id("prod-web-01"), &page).await;
    }
}

#[tokio::test(start_paused = true)]
async fn the_worst_forward_speaks_for_the_line() {
    let net = net().await;
    joined(&net);
    for host in [net.web, net.db] {
        net.mock.edit_tunnels(host, |own| {
            let rules = &mut own.peers[0].rules;
            let mut second = TunnelRule { id: 2, ..rules[0].clone() };
            if let Side::Entry { port, .. } = &mut second.side {
                *port = 15433;
            }
            rules.push(second);
        });
    }
    fault(&net, 2, RuleFault::Target);
    let topology = opened(&net.app).await;
    assert_eq!(lines(&topology), ["prod-web-01 → prod-db-01 Direct TLS [Service does not answer]"]);
    assert_eq!(notes(&topology.hosts), [("prod-db-01", "Target 2"), ("prod-web-01", "Entry 2")]);
    fault(&net, 1, RuleFault::PortInUse);
    let topology = opened_again(&net).await;
    assert_eq!(lines(&topology), ["prod-web-01 → prod-db-01 Direct TLS [Port in use]"]);
    assert_eq!(topology.links[0].dot, Some(TunnelDot::Alert));
    net.tunnels.select_link(Some(topology.links[0].key.clone()));
    let detail = net.tunnels.topology_detail().unwrap();
    assert_eq!(detail.banner.unwrap().title, "15432/TCP on prod-web-01 is in use by another program.");
    let states: Vec<_> = detail.groups[0].rows.iter().map(|row| row.state.as_ref().unwrap().text.as_str()).collect();
    assert_eq!(states, ["Port in use", "Service does not answer"]);
}

async fn opened_again(net: &Net) -> Topology {
    net.tunnels.refresh_topology();
    seconds(8).await;
    topology(&net.app)
}

#[tokio::test(start_paused = true)]
async fn forwards_in_both_directions_are_one_line() {
    let net = net().await;
    joined(&net);
    let [entry, exit] = [net.web, net.db].map(|host| net.mock.edit_tunnels(host, |own| own.peers[0].rules[0].clone()));
    for (host, rule) in [(net.db, entry), (net.web, exit)] {
        net.mock.edit_tunnels(host, |own| own.peers[0].rules.push(TunnelRule { id: 2, ..rule }));
    }
    let topology = opened(&net.app).await;
    assert_eq!(lines(&topology), ["prod-db-01 ↔ prod-web-01 Direct TLS [0.8 ms]"]);
    assert_eq!(notes(&topology.hosts)[0], ("prod-db-01", "Entry 1 · Target 1"));
    assert_eq!(
        topology.links[0].spoken,
        "prod-db-01 and prod-web-01 forward to each other · Direct TLS · 0.8 ms"
    );
    net.tunnels.select_link(Some(topology.links[0].key.clone()));
    let detail = net.tunnels.topology_detail().unwrap();
    assert!(detail.title.contains('↔'));
    let mut groups: Vec<_> = detail.groups.iter().map(|group| (group.title.as_str(), group.rows.len())).collect();
    groups.sort_unstable();
    assert_eq!(groups, [("prod-db-01 → prod-web-01", 1), ("prod-web-01 → prod-db-01", 1)]);
}

#[tokio::test(start_paused = true)]
async fn a_line_stays_while_its_entry_is_offline() {
    let net = net().await;
    joined(&net);
    let before = opened(&net.app).await;
    let key = before.links[0].key.clone();
    net.tunnels.select_link(Some(key.clone()));
    leave(&net, net.web);
    seconds(40).await;
    let topology = topology(&net.app);
    assert_eq!(lines(&topology), lines(&before));
    assert_eq!(topology.links[0].key, key);
    assert_eq!(notes(&topology.hosts), [("prod-db-01", "Target 1"), ("prod-web-01", "Not connected")]);
    assert_eq!(topology.note.as_deref(), Some("Not connected: 1 · their forwards may be missing"));
    let detail = net.tunnels.topology_detail().unwrap();
    assert_eq!(detail.connection, net.db.to_string());
    assert_eq!((detail.add.entry, detail.add.target), (net.web.to_string(), Some(net.db.to_string())));
    let row = &detail.groups[0].rows[0];
    assert_eq!([&row.port, &row.target, &row.source], ["—", "127.0.0.1:5432", "—"]);
    assert_eq!(row.delete, None);
    let facts = &detail.sections[0].facts;
    assert_eq!((facts[0].value.text.as_str(), facts[0].note.as_deref()), ("prod-web-01", Some("Not connected")));
    assert_eq!((facts[1].value.text.as_str(), &facts[1].note), ("prod-db-01", &None));
}

#[tokio::test(start_paused = true)]
async fn an_orphan_is_a_warning_and_no_forward() {
    let board = Board::new(Scene::Orphaned, &[]).await;
    let topology = opened(&board.app).await;
    let at = lines(&topology)
        .iter()
        .position(|line| line == "prod-web-01 → prod-db-01 Direct TLS [Deleted on the other host]");
    let link = &topology.links[at.unwrap()];
    assert_eq!((link.dot, link.state.as_ref().unwrap().tone), (Some(TunnelDot::Warning), LatencyTone::Warning));
    assert_eq!(notes(&topology.hosts).iter().find(|(name, _)| *name == "prod-db-01"), Some(&("prod-db-01", "")));
    let tunnels = board.app.tunnels();
    tunnels.select_link(Some(link.key.clone()));
    let detail = tunnels.topology_detail().unwrap();
    let button = detail.banner.unwrap().button.unwrap();
    assert_eq!(Some(&button), detail.groups[0].rows[0].delete.as_ref());
    let page = board.show("prod-db-01").await;
    assert_eq!(
        page.incoming.iter().map(incoming).collect::<Vec<_>>(),
        ["From prod-web-01 127.0.0.1:5432 Direct TLS Off Delete…"]
    );
    assert_eq!(page.incoming[0].button.as_ref(), Some(&button));
    assert_eq!(tunnels.act(detail.connection, button.action), None);
    seconds(3).await;
    assert!(matches!(tunnels.form().unwrap().stage, TunnelStage::Question { .. }));
}

#[tokio::test(start_paused = true)]
async fn the_rest_of_one_forward_is_not_that_of_the_tunnel() {
    let net = net().await;
    joined(&net);
    net.mock.edit_tunnels(net.db, |own| {
        let rest = TunnelRule {
            id: 2,
            ..own.peers[0].rules[0].clone()
        };
        own.peers[0].rules.push(rest);
    });
    let topology = opened(&net.app).await;
    assert_eq!(lines(&topology), ["prod-web-01 → prod-db-01 Direct TLS [Deleted on the other host]"]);
    net.tunnels.select_link(Some(topology.links[0].key.clone()));
    let banner = net.tunnels.topology_detail().unwrap().banner;
    assert_eq!(banner.as_ref(), show(&net.app, net.db).await.banners.first());
    assert!(banner.unwrap().title.contains("127.0.0.1:5432"));
}

#[tokio::test(start_paused = true)]
async fn an_unsaved_peer_is_a_card_without_actions() {
    let net = net().await;
    joined(&net);
    leave(&net, net.web);
    net.app.hosts().delete(vec![net.web.to_string()], vec![]).await.unwrap();
    let topology = opened(&net.app).await;
    assert_eq!(lines(&topology), ["prod-web-01 → prod-db-01 Direct TLS [0.8 ms]"]);
    let card = &topology.hosts[1];
    assert_eq!((card.name.as_str(), card.note.as_str()), ("prod-web-01", "Not saved"));
    assert_eq!((&card.connection, &card.os, card.connected, card.can_forward), (&None, &None, false, false));
    net.tunnels.select_link(Some(topology.links[0].key.clone()));
    let detail = net.tunnels.topology_detail().unwrap();
    assert_eq!((detail.add.entry, detail.add.target), (net.db.to_string(), None));
    let row = &detail.groups[0].rows[0];
    assert!(matches!(&row.show.action, HostForwardAction::Show { connection, .. } if *connection == net.db.to_string()));
}

#[tokio::test(start_paused = true)]
async fn a_card_is_known_by_what_the_line_names_it() {
    let net = net().await;
    net.mock
        .join_tunnels((Uuid::from_u128(101), "old"), (net.db, "prod-db-01"), "203.0.113.31:28417");
    net.mock
        .join_tunnels((Uuid::from_u128(102), "old"), (net.nas, "nas-home"), "192.168.1.20:27106");
    let topology = opened(&net.app).await;
    let mut strangers: Vec<_> = topology.hosts.iter().filter(|host| host.name == "old").map(|host| &host.id).collect();
    strangers.dedup();
    assert_eq!((topology.links.len(), strangers.len()), (2, 2));
    for link in &topology.links {
        let mut ends = [link.ends.from, link.ends.to].map(|end| topology.hosts[end as usize].id.as_str());
        ends.sort_unstable();
        let mut key = [link.key.a.as_str(), link.key.b.as_str()];
        key.sort_unstable();
        assert_eq!(ends, key);
    }
    assert_eq!(topology.idle[0].id, net.web.to_string());
}

#[tokio::test(start_paused = true)]
async fn plain_forwards_to_saved_hosts_are_lines() {
    let net = net().await;
    let vpn = add_with_route(&net.mock, "vpn", "vpn.example.com", vec![AuthRef::Agent], vec![]).await.id;
    net.app.hosts().reload().await.unwrap();
    assert_eq!(lines(&opened(&net.app).await), [] as [&str; 0]);
    assert_eq!(looked_up(&net), 0, "nothing could lead there");
    net.mock.set_address("vpn.example.com", "198.51.100.7");
    net.mock.edit_firewall(net.web, |state| {
        state.forwards = vec![
            forward(8443, "198.51.100.7", 443),
            forward(15432, "203.0.113.31", 5432),
            forward(81, "192.0.2.9", 80),
        ];
    });
    let topology = opened_again(&net).await;
    assert_eq!(lines(&topology), ["prod-web-01 → prod-db-01 Not encrypted", "prod-web-01 → vpn Not encrypted"]);
    assert!(topology.links.iter().all(|link| link.direct && link.dot.is_none()));
    assert_eq!(topology.hosts[2].connection, Some(vpn.to_string()));
    seconds(70).await;
    assert_eq!(looked_up(&net), 1);
    net.tunnels.select_link(Some(topology.links[1].key.clone()));
    let detail = net.tunnels.topology_detail().unwrap();
    assert_eq!((detail.dot, detail.banner, detail.sections.len()), (None, None, 0));
    let row = &detail.groups[0].rows[0];
    assert_eq!([&row.port, &row.target], ["8443/TCP", "198.51.100.7:443"]);
    let route = RouteEntry::Firewall {
        connection: net.web.to_string(),
        address: "198.51.100.7".into(),
        port: 443,
        tcp: true,
    };
    assert_eq!(detail.route, Some(route));
}

#[tokio::test(start_paused = true)]
async fn forwards_into_a_tunnel_are_not_drawn_twice() {
    let board = Board::new(Scene::WireGuard, &[]).await;
    let inner = board.mock.edit_tunnels(board.id("prod-web-02"), |own| own.wireguard.address.unwrap());
    add_with_route(&board.mock, "inside", &inner.to_string(), vec![AuthRef::Agent], vec![]).await;
    board.app.hosts().reload().await.unwrap();
    let topology = opened(&board.app).await;
    let wire: Vec<_> = lines(&topology).into_iter().filter(|line| line.contains("prod-web-02")).collect();
    assert_eq!(wire, ["prod-web-01 → prod-web-02 WireGuard [0.6 ms]"]);
    assert!(topology.links.iter().all(|link| !link.direct));
}

#[tokio::test(start_paused = true)]
async fn the_filter_keeps_the_other_end() {
    let net = net().await;
    joined(&net);
    let all = opened(&net.app).await;
    let only = |host: Uuid| net.tunnels.topology(vec![host.to_string()]);
    let names = |hosts: &[TopologyHost]| hosts.iter().map(|host| host.name.clone()).collect::<Vec<_>>();
    let db = only(net.db);
    assert_eq!((names(&db.hosts), names(&db.idle)), (vec!["prod-db-01".into(), "prod-web-01".into()], vec![]));
    let web = only(net.web);
    assert_eq!(names(&web.hosts), ["prod-web-01", "prod-db-01"]);
    assert!(
        [&db, &web]
            .iter()
            .all(|shown| lines(shown) == lines(&all) && shown.links[0].key == all.links[0].key)
    );
    let nas = only(net.nas);
    assert_eq!((names(&nas.hosts), nas.links, names(&nas.idle)), (vec![], vec![], vec!["nas-home".into()]));
}

#[tokio::test(start_paused = true)]
async fn nothing_is_read_unless_shown() {
    let net = net().await;
    joined(&net);
    let during = async |time| net.reads_during(time, "tunnel_list").await;
    assert_eq!(during(60).await, [0, 0, 0]);
    opened(&net.app).await;
    assert_eq!(during(60).await, [2, 2, 2]);
    assert!(net.tunnels.mock_topology_claimed());
    net.tunnels.claim_topology(false);
    assert_eq!(during(60).await, [0, 0, 0], "hidden");
    opened(&net.app).await;
    net.app.set_password(None, "pw".into()).await.unwrap();
    net.app.lock().await;
    seconds(1).await;
    assert_eq!(during(60).await, [0, 0, 0], "locked");
    assert!(!net.tunnels.mock_topology_claimed());
    assert_eq!(topology(&net.app), Topology::default());
    net.app.unlock("pw".into()).await;
    assert_eq!(lines(&opened(&net.app).await).len(), 1);
    assert_eq!(during(60).await, [2, 2, 2], "unlocked");
}

#[tokio::test(start_paused = true)]
async fn firewalls_are_read_once_per_claim() {
    let net = net().await;
    joined(&net);
    let during = async |time| net.reads_during(time, "firewall_state").await;
    net.tunnels.claim_topology(true);
    assert_eq!(during(70).await, [1, 1, 1]);
    net.tunnels.refresh_topology();
    assert_eq!(during(70).await, [1, 1, 1], "refreshed");
    net.tunnels.claim_topology(false);
    assert_eq!(during(70).await, [0, 0, 0]);
    net.tunnels.claim_topology(true);
    assert_eq!(during(70).await, [1, 1, 1], "opened again");
    net.tunnels.refresh_topology();
    seconds(20).await;
    net.tunnels.claim_topology(false);
    seconds(10).await;
    let before = net.reads(net.web, "tunnel_list");
    net.tunnels.claim_topology(true);
    assert_eq!(during(20).await, [0, 0, 0], "after a short break");
    assert!(net.reads(net.web, "tunnel_list") > before);
    net.mock.edit_tunnels(net.db, |own| own.revision += 1);
    assert_eq!(during(70).await, [0, 1, 0], "other tunnels");
    net.mock.break_agents(3, MockBreak::Refused(ManageError::Busy));
    net.tunnels.refresh_topology();
    assert_eq!(during(4).await, [1, 1, 1], "one is busy");
    assert_eq!(during(4).await.iter().sum::<usize>(), 1);
    assert_eq!(during(70).await, [0, 0, 0]);
}

async fn save(net: &Net, name: &str, address: &str, jump: Vec<Uuid>) -> Uuid {
    save_draft(net, draft(name, address, vec![AuthRef::Agent], jump)).await
}

async fn save_draft(net: &Net, draft: ConnectionDraft) -> Uuid {
    let saved = net.mock.save_connection(None, draft, None, SecretChange::Keep, SecretChange::Keep);
    let id = saved.await.unwrap().id;
    net.app.hosts().reload().await.unwrap();
    id
}

async fn save_at_port(net: &Net, name: &str, address: &str, port: u16) -> Uuid {
    let draft = draft(name, address, vec![AuthRef::Agent], vec![]);
    save_draft(net, ConnectionDraft { port, ..draft }).await
}

async fn save_again(net: &Net, host: Uuid, address: &str) -> Uuid {
    let id = save(net, "again", address, vec![]).await;
    let told = net
        .mock
        .edit_tunnels(host, |own| (own.key.clone(), own.port, own.revision, own.egress, own.peers.clone()));
    net.mock.edit_tunnels(id, |own| (own.key, own.port, own.revision, own.egress, own.peers) = told);
    net.mock.set_agent(id, agent(Installed::Running));
    net.mock.set_firewall(id, net.mock.firewall(host));
    id
}

#[tokio::test(start_paused = true)]
async fn a_server_that_is_saved_twice_has_one_card() {
    for entry in [false, true] {
        let net = net().await;
        joined(&net);
        let host = if entry { net.web } else { net.db };
        let plain = forward(8443, "203.0.113.31", 443);
        net.mock
            .edit_firewall(net.web, |state| state.forwards = vec![plain, forward(9443, "198.51.100.24", 443)]);
        let again = save_again(&net, host, if entry { "198.51.100.24" } else { "198.51.100.31" }).await;
        net.connect(5, &[net.web, net.db, net.nas, again]).await;
        let topology = opened(&net.app).await;
        let wanted = if entry { ["again → prod-db-01"; 2] } else { ["prod-web-01 → again"; 2] };
        assert_eq!(
            lines(&topology),
            [format!("{} Direct TLS [0.8 ms]", wanted[0]), format!("{} Not encrypted", wanted[1])]
        );
        let cards: Vec<_> = topology.hosts.iter().map(|card| card.note.as_str()).collect();
        assert_eq!(cards, if entry { ["Entry 2", "Target 2"] } else { ["Target 2", "Entry 2"] });
        assert_eq!(notes(&topology.idle), [("nas-home", "")]);
        for saved in [host, again] {
            assert_eq!(lines(&net.tunnels.topology(vec![saved.to_string()])).len(), 2);
            net.app.hosts().select_host(Some(saved.to_string()));
            let selected = self::topology(&net.app).hosts.into_iter().filter(|card| card.selected);
            assert_eq!(selected.map(|card| card.name).collect::<Vec<_>>(), ["again"]);
        }
        net.tunnels.select_link(Some(topology.links[0].key.clone()));
        let row = net.tunnels.topology_detail().unwrap().groups.remove(0).rows.remove(0);
        let HostForwardAction::Show { connection, key } = row.show.action else {
            panic!("{:?}", row.show)
        };
        assert_eq!(connection, row.connection);
        assert_eq!(Some(HostForwardAction::Delete { key }), row.delete.map(|delete| delete.action));
        net.mock.edit_firewall(net.web, |state| state.forwards.truncate(1));
        net.connect(6, &[net.web, net.db, net.nas]).await;
        let topology = opened_again(&net).await;
        assert_eq!(notes(&topology.hosts), [("prod-db-01", "Target 2"), ("prod-web-01", "Entry 2")]);
        assert_eq!(topology.idle.iter().map(|host| host.name.as_str()).collect::<Vec<_>>(), ["again", "nas-home"]);
    }
}

#[tokio::test(start_paused = true)]
async fn an_address_belongs_to_one_server() {
    for port in [22, 2222] {
        let net = net().await;
        save(&net, "mapped", "::ffff:203.0.113.31", vec![]).await;
        net.app.hosts().select_host(Some(net.db.to_string()));
        let topology = opened(&net.app).await;
        let selected: Vec<_> = topology.idle.iter().filter(|host| host.selected).map(|host| host.name.as_str()).collect();
        assert_eq!(selected, ["prod-db-01"], "without a line each saved host has a card");
        net.mock
            .edit_firewall(net.web, |state| state.forwards = vec![forward(8443, "203.0.113.31", 443)]);
        let topology = opened_again(&net).await;
        assert_eq!(lines(&topology), ["prod-web-01 → prod-db-01 Not encrypted"]);
        assert_eq!(notes(&topology.idle), [("nas-home", "")]);
        assert_eq!(topology.note, None);
        if port == 22 {
            save(&net, "inner", "203.0.113.31", vec![net.nas]).await;
        } else {
            save_at_port(&net, "behind", "203.0.113.31", port).await;
        }
        assert_eq!(lines(&opened_again(&net).await), [] as [&str; 0], "it may lead to either");
    }
}

#[tokio::test(start_paused = true)]
async fn servers_at_one_address_have_a_card_each() {
    for port in [2222, 22] {
        let net = net().await;
        joined(&net);
        let behind = save_at_port(&net, "behind", "203.0.113.31", port).await;
        net.mock.set_agent(behind, agent(Installed::Running));
        net.mock.set_firewall(behind, Some(FirewallState::default()));
        net.mock.join_tunnels((net.db, "prod-db-01"), (behind, "behind"), "203.0.113.31:28418");
        net.mock
            .edit_firewall(net.web, |state| state.forwards = vec![forward(8443, "203.0.113.31", 443)]);
        net.connect(5, &[net.web, net.db, net.nas, behind]).await;
        let topology = opened(&net.app).await;
        let mut drawn = lines(&topology);
        drawn.sort_unstable();
        assert_eq!(
            drawn,
            ["prod-db-01 → behind Direct TLS [0.8 ms]", "prod-web-01 → prod-db-01 Direct TLS [0.8 ms]"],
            "{port}"
        );
        assert_eq!(
            notes(&topology.hosts),
            [("behind", "Target 1"), ("prod-db-01", "Entry 1 · Target 1"), ("prod-web-01", "Entry 1")]
        );
        net.connect(6, &[net.web, net.nas, behind]).await;
        let mut left = lines(&opened_again(&net).await);
        left.retain(|line| !line.ends_with("Not encrypted"));
        left.sort_unstable();
        assert_eq!(left, drawn, "{port}: the other one is not taken for it");
    }
}

#[tokio::test(start_paused = true)]
async fn the_saved_host_that_could_be_read_speaks_for_its_server() {
    let net = net().await;
    joined(&net);
    for host in [net.web, net.db] {
        net.mock.edit_tunnels(host, |own| {
            let second = TunnelRule {
                id: 2,
                ..own.peers[0].rules[0].clone()
            };
            own.peers[0].rules.push(second);
        });
    }
    let again = save_again(&net, net.web, "198.51.100.24").await;
    net.connect(5, &[net.web, net.db, net.nas, again]).await;
    assert_eq!(lines(&opened(&net.app).await), ["again → prod-db-01 Direct TLS [0.8 ms]"]);
    net.mock.edit_tunnels(net.web, |own| own.unlisted = Some(ManageError::Busy));
    for host in [net.web, again] {
        net.mock.edit_tunnels(host, |own| {
            own.revision += 1;
            own.peers[0].rules.remove(0);
        });
    }
    seconds(40).await;
    let topology = topology(&net.app);
    assert_eq!(lines(&topology), ["again → prod-db-01 Direct TLS [Deleted on the other host]"]);
    assert_eq!(notes(&topology.hosts), [("again", "Entry 1"), ("prod-db-01", "Target 1")]);
}

fn looked_up(net: &Net) -> usize {
    let start = format!("{} ", method::ADDRESSES);
    net.mock.calls().iter().filter(|call| call.starts_with(&start)).count()
}

#[tokio::test(start_paused = true)]
async fn a_name_that_another_host_resolves_is_not_looked_up_here() {
    let net = net().await;
    let mut proxied = draft("proxied", "vpn.example.com", vec![AuthRef::Agent], vec![]);
    proxied.proxy = Some(ProxyConfig {
        kind: ProxyKind::Socks5,
        host: "127.0.0.1".into(),
        port: 1080,
        user: None,
    });
    save_draft(&net, proxied).await;
    save(&net, "inner", "vpn.example.com", vec![net.nas]).await;
    save(&net, "by-address", "10.0.0.7", vec![net.nas]).await;
    net.mock.set_address("vpn.example.com", "198.51.100.7");
    net.mock.edit_firewall(net.web, |state| {
        state.forwards = vec![forward(8443, "198.51.100.7", 443), forward(8444, "10.0.0.7", 443)];
    });
    assert_eq!(lines(&opened(&net.app).await), ["prod-web-01 → by-address Not encrypted"]);
    assert_eq!(looked_up(&net), 0);
    save(&net, "vpn", "vpn.example.com", vec![]).await;
    seconds(8).await;
    assert_eq!(lines(&topology(&net.app)).len(), 2);
    assert_eq!(looked_up(&net), 1);
}

#[tokio::test(start_paused = true)]
async fn a_name_is_looked_up_once_while_the_topology_is_shown() {
    let net = net().await;
    net.mock.set_address("vpn.example.com", "198.51.100.7");
    net.mock.set_address("db.example.com", "198.51.100.8");
    net.mock.edit_firewall(net.web, |state| {
        state.forwards = vec![forward(8443, "198.51.100.7", 443), forward(8444, "198.51.100.8", 443)];
    });
    save(&net, "vpn", "vpn.example.com", vec![]).await;
    assert_eq!((lines(&opened(&net.app).await).len(), looked_up(&net)), (1, 1));
    save(&net, "db", "db.example.com", vec![]).await;
    seconds(40).await;
    assert_eq!((lines(&topology(&net.app)).len(), looked_up(&net)), (2, 2), "added later");
    opened_again(&net).await;
    assert_eq!(looked_up(&net), 4, "refreshed");
    for (hidden, wanted) in [(10, 4), (70, 6)] {
        net.tunnels.claim_topology(false);
        seconds(hidden).await;
        opened(&net.app).await;
        assert_eq!(looked_up(&net), wanted, "hidden for {hidden} seconds");
    }
}

#[tokio::test(start_paused = true)]
async fn a_late_address_does_not_replace_a_newer_one() {
    let net = net().await;
    save(&net, "vpn", "vpn.example.com", vec![]).await;
    net.mock
        .edit_firewall(net.web, |state| state.forwards = vec![forward(8443, "198.51.100.7", 443)]);
    net.mock.set_address("vpn.example.com", "198.51.100.8");
    let gate = net.mock.gate_after(method::ADDRESSES, 1);
    assert_eq!(lines(&opened(&net.app).await), [] as [&str; 0]);
    gate.entered().await;
    net.mock.set_address("vpn.example.com", "198.51.100.7");
    let wanted = ["prod-web-01 → vpn Not encrypted"];
    assert_eq!(lines(&opened_again(&net).await), wanted);
    gate.release();
    seconds(1).await;
    assert_eq!((lines(&topology(&net.app)), looked_up(&net)), (wanted.map(str::to_owned).into(), 2));
}

#[tokio::test(start_paused = true)]
async fn a_rule_is_judged_by_the_end_that_could_be_read() {
    for uninstalled in [false, true] {
        let net = net().await;
        joined(&net);
        let state = |topology: &Topology| lines(topology).first().map(|line| line.rsplit_once(" [").unwrap().1.to_owned());
        assert_eq!(state(&opened(&net.app).await).as_deref(), Some("0.8 ms]"));
        let lose = async |host: Uuid| {
            if uninstalled {
                net.app.monitor().uninstall_agent(host.to_string(), false).await.unwrap();
            } else {
                net.mock.edit_tunnels(host, |own| own.unlisted = Some(ManageError::Busy));
            }
        };
        lose(net.web).await;
        net.mock.edit_tunnels(net.db, |own| (own.closed, own.down) = (true, Some(3600)));
        seconds(40).await;
        let topology = topology(&net.app);
        assert_eq!(state(&topology).as_deref(), Some("Entry host unreachable]"));
        assert_eq!(topology.note.as_deref(), Some("Could not be read: 1 · their forwards may be missing"));
        lose(net.db).await;
        seconds(40).await;
        let topology = self::topology(&net.app);
        assert_eq!(state(&topology).as_deref(), Some("Status unknown]"));
        assert_eq!(topology.links[0].dot, Some(TunnelDot::Warning));
        assert_eq!(topology.note.as_deref(), Some("Could not be read: 2 · their forwards may be missing"));
        net.tunnels.select_link(Some(topology.links[0].key.clone()));
        let detail = net.tunnels.topology_detail().unwrap();
        assert_eq!((detail.dot, detail.banner), (Some(TunnelDot::Warning), None));
    }
}

#[tokio::test(start_paused = true)]
async fn a_forward_that_the_readable_end_no_longer_has_is_gone() {
    for host in 0..2 {
        let net = net().await;
        joined(&net);
        assert_eq!(lines(&opened(&net.app).await).len(), 1);
        let [lost, other] = if host == 0 { [net.web, net.db] } else { [net.db, net.web] };
        net.mock.edit_tunnels(lost, |own| own.unlisted = Some(ManageError::Busy));
        net.mock.edit_tunnels(other, |own| (own.revision, own.peers) = (own.revision + 1, vec![]));
        seconds(40).await;
        assert_eq!(lines(&topology(&net.app)), [] as [&str; 0]);
    }
}

#[tokio::test(start_paused = true)]
async fn hosts_that_could_not_be_read_are_counted() {
    let net = net().await;
    joined(&net);
    let mut mac = agent(Installed::Running);
    if let Ok(Some(info)) = &mut mac.probe {
        info.target.system = rokan_core::ssh::AgentSystem::Mac;
    }
    let bare = save(&net, "bare", "192.0.2.1", vec![]).await;
    let old = save(&net, "old", "192.0.2.2", vec![]).await;
    let new = save(&net, "new", "192.0.2.5", vec![]).await;
    let apple = save(&net, "apple", "192.0.2.3", vec![]).await;
    save(&net, "away", "192.0.2.4", vec![]).await;
    for (host, agent) in [
        (bare, agent(Installed::Absent)),
        (old, agent(Installed::Outdated)),
        (new, agent(Installed::AppOutdated)),
        (apple, mac),
    ] {
        net.mock.set_agent(host, agent);
    }
    net.mock.set_firewall(net.nas, None);
    net.connect(5, &[net.web, net.db, net.nas, bare, old, new, apple]).await;
    let note = |topology: Topology| topology.note;
    let wanted = "Not connected: 1 · Could not be read: 4 · their forwards may be missing";
    assert_eq!(note(opened(&net.app).await).as_deref(), Some(wanted));
    assert_eq!(note(net.tunnels.topology(vec![apple.to_string(), net.db.to_string()])), None);
    net.mock.set_firewall(net.nas, Some(FirewallState::default()));
    let nas = vec![net.nas.to_string()];
    opened_again(&net).await;
    assert_eq!(note(net.tunnels.topology(nas)), None, "it has no firewall");
    net.app.monitor().set_enabled(false).await.unwrap();
    opened_again(&net).await;
    for (host, unread) in [(bare, true), (old, true), (new, true), (apple, false), (net.db, false)] {
        let note = note(net.tunnels.topology(vec![host.to_string()]));
        assert_eq!(note.is_some(), unread, "without the monitor: {note:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_deleted_host_is_not_read() {
    let net = net().await;
    joined(&net);
    net.app.hosts().delete(vec![net.web.to_string()], vec![]).await.unwrap();
    net.tunnels.claim_topology(true);
    let read = net.reads_during(70, "tunnel_list").await;
    assert_eq!((read[0], read[1] > 1), (0, true));
    assert_eq!(lines(&opened(&net.app).await), ["prod-web-01 → prod-db-01 Direct TLS [0.8 ms]"]);
}

#[tokio::test(start_paused = true)]
async fn selecting_a_line_lets_go_of_the_host_and_back() {
    let net = net().await;
    joined(&net);
    let key = opened(&net.app).await.links[0].key.clone();
    let hosts = net.app.hosts();
    let selected = || {
        let topology = topology(&net.app);
        let hosts = topology.hosts.iter().chain(&topology.idle).filter(|host| host.selected).count();
        assert_eq!(topology.links[0].selected, net.tunnels.topology_detail().is_some());
        (topology.links[0].selected, hosts)
    };
    assert_eq!(selected(), (false, 0));
    hosts.select_host(Some(net.nas.to_string()));
    assert_eq!(selected(), (false, 1));
    net.tunnels.select_link(Some(key.clone()));
    assert_eq!((selected(), hosts.state().selected), ((true, 0), None));
    hosts.select_host(Some(net.web.to_string()));
    assert_eq!(selected(), (false, 1));
    hosts.select_host(None);
    assert_eq!(selected(), (false, 0));
    net.tunnels.select_link(Some(key));
    net.tunnels.select_link(None);
    assert_eq!(selected(), (false, 0));
}

#[tokio::test(start_paused = true)]
async fn a_selected_line_survives_a_break() {
    let net = net().await;
    joined(&net);
    let key = opened(&net.app).await.links[0].key.clone();
    let settings = net.app.settings();
    let after = async |hidden: &dyn Fn()| {
        settings.set_overview_mode(OverviewMode::Topology);
        net.tunnels.select_link(Some(key.clone()));
        net.tunnels.claim_topology(false);
        hidden();
        seconds(5).await;
        net.tunnels.claim_topology(true);
        seconds(8).await;
        net.tunnels.topology_detail().is_some()
    };
    assert!(after(&|| {}).await);
    assert!(!after(&|| net.app.hosts().select_host(Some(net.nas.to_string()))).await, "a host was chosen");
    net.tunnels.select_link(Some(key.clone()));
    settings.set_overview_mode(OverviewMode::Matrix);
    net.tunnels.claim_topology(false);
    assert_eq!(net.tunnels.topology_detail(), None, "another mode");
    let end = || {
        for host in [net.web, net.db] {
            net.mock.edit_tunnels(host, |own| (own.revision, own.peers) = (own.revision + 1, vec![]));
        }
    };
    assert!(!after(&end).await, "it is gone");
}

#[tokio::test(start_paused = true)]
async fn a_change_on_the_firewall_page_is_there_after_the_break() {
    let plain = || vec![forward(8443, "203.0.113.31", 443)];
    for (twice, unread) in [(false, false), (true, false), (false, true)] {
        let net = net().await;
        let firewall = net.mock.firewall(net.web);
        net.mock.edit_firewall(net.web, |state| state.forwards = plain());
        let mut there = vec![net.web, net.db, net.nas];
        if twice {
            joined(&net);
            there.push(save_again(&net, net.web, "198.51.100.24").await);
        }
        if unread {
            net.mock.set_firewall(net.web, None);
        }
        net.connect(5, &there).await;
        let direct = |topology: &Topology| topology.links.iter().filter(|link| link.direct).count();
        assert_eq!(direct(&opened(&net.app).await), usize::from(!unread));
        net.tunnels.claim_topology(false);
        show(&net.app, net.web).await;
        for host in there.iter().filter(|host| ![net.db, net.nas].contains(host)) {
            net.mock.set_firewall(*host, firewall.clone());
        }
        if unread {
            net.mock.edit_firewall(net.web, |state| state.forwards = plain());
        }
        net.app.manage().refresh(false).wait().await;
        seconds(1).await;
        net.app.manage().unwatch();
        let topology = opened(&net.app).await;
        assert_eq!(direct(&topology), usize::from(unread), "twice: {twice}, unread: {unread}");
    }
}

#[tokio::test(start_paused = true)]
async fn what_the_monitor_finds_is_told_once() {
    let net = net().await;
    opened(&net.app).await;
    seconds(24).await;
    let told = async |time| {
        let count = || net.rec.changed().iter().filter(|model| **model == ModelId::Tunnels).count();
        let before = count();
        seconds(time).await;
        count() - before
    };
    let os = || {
        let topology = topology(&net.app);
        topology.idle.into_iter().find(|host| host.name == "nas-home").unwrap().os
    };
    let known = os();
    assert!(known.is_some());
    assert_eq!(told(5).await, 0, "samples");
    net.app.monitor().set_enabled(false).await.unwrap();
    assert!(told(3).await > 0);
    assert_eq!((os(), told(3).await), (None, 0));
    net.app.monitor().set_enabled(true).await.unwrap();
    assert!(told(4).await > 0);
    assert_eq!((os(), told(3).await), (known, 0));
    leave(&net, net.nas);
    assert_eq!(told(3).await, 1);
}

#[tokio::test(start_paused = true)]
async fn a_gone_line_is_let_go() {
    let net = net().await;
    joined(&net);
    let key = opened(&net.app).await.links[0].key.clone();
    net.tunnels.select_link(Some(key.clone()));
    let peers = [net.web, net.db].map(|host| {
        net.mock.edit_tunnels(host, |own| {
            own.revision += 1;
            std::mem::take(&mut own.peers)
        })
    });
    seconds(40).await;
    assert_eq!((net.tunnels.topology_detail(), topology(&net.app).links), (None, vec![]));
    for (host, peers) in [net.web, net.db].into_iter().zip(peers) {
        net.mock.edit_tunnels(host, |own| (own.revision, own.peers) = (own.revision + 1, peers));
    }
    seconds(40).await;
    let link = &topology(&net.app).links[0];
    assert_eq!((&link.key, link.selected), (&key, false));
}

#[tokio::test(start_paused = true)]
async fn a_plain_forward_from_the_overview_asks_on_the_firewall_page() {
    let net = net().await;
    let manage = net.app.manage();
    let ask = async || {
        net.tunnels.open_between(net.web.to_string(), Some(net.db.to_string()));
        turn().await;
        net.edit([
            TunnelChange::Service { address: None, port: 22 },
            TunnelChange::Port { text: "8022".into() },
            TunnelChange::Via { via: TunnelVia::Plain },
        ]);
        turn().await;
        assert!(net.form().can_continue, "{:?}", net.form());
        net.tunnels.next()
    };
    let jump = Some(ManageJump {
        connection: net.web.to_string(),
        section: ManageSection::Firewall,
    });
    let question = || manage.guard_state().question.map(|question| question.change);
    let go = async || {
        manage.watch(net.web.to_string());
        seconds(8).await;
        manage.refresh(false).wait().await;
        let page = net.app.manage().forward_page().unwrap();
        assert!(page.host == net.web && page.shown);
    };
    let wanted = Some(FirewallChange::AddForward {
        forward: forward(8022, "203.0.113.31", 22),
    });
    for open in [None, Some(net.db)] {
        if let Some(other) = open {
            show(&net.app, other).await;
        }
        assert_eq!((ask().await, net.tunnels.form()), (jump.clone(), None));
        go().await;
        assert_eq!(question(), wanted);
        manage.answer_firewall(manage.guard_state().question.unwrap().ticket, false, false);
        manage.unwatch();
        show(&net.app, net.web).await;
        assert_eq!(question(), None, "it is asked once");
        manage.unwatch();
    }
    let added = forward(8022, "203.0.113.31", 22);
    net.mock.edit_firewall(net.web, |state| state.forwards.push(added.clone()));
    let topology = opened(&net.app).await;
    net.tunnels.select_link(Some(topology.links[0].key.clone()));
    let row = net.tunnels.topology_detail().unwrap().groups.remove(0).rows.remove(0);
    assert_eq!(net.tunnels.act(row.connection, row.delete.unwrap().action), jump);
    go().await;
    assert_eq!(question(), Some(FirewallChange::DeleteForward { forward: added }));
}

#[tokio::test(start_paused = true)]
async fn the_question_of_a_jump_does_not_wait_for_another_page() {
    for case in ["read", "failed", "tab", "section", "files", "host", "line", "aimed", "outdated"] {
        let net = net().await;
        let manage = net.app.manage();
        let change = |port| FirewallChange::DeleteForward {
            forward: forward(port, "203.0.113.31", 22),
        };
        let go = |change| net.tunnels.inner.ask_forward(net.web, change).unwrap();
        go(change(8022));
        manage.watch(net.web.to_string());
        seconds(8).await;
        match case {
            "failed" => {
                let firewall = net.mock.firewall(net.web);
                net.mock.set_firewall(net.web, None);
                manage.refresh(false).wait().await;
                net.mock.set_firewall(net.web, firewall);
            }
            "tab" => {
                manage.show_forwards(false);
                manage.show_forwards(true);
            }
            "section" => {
                manage.select_section(ManageSection::Services);
                manage.select_section(ManageSection::Firewall);
            }
            "files" => {
                manage.set_files_mode(true);
                manage.set_files_mode(false);
            }
            "host" => {
                manage.watch(net.db.to_string());
                manage.watch(net.web.to_string());
                seconds(8).await;
            }
            "line" => net.connect(5, &[net.web, net.db, net.nas]).await,
            "outdated" => {
                net.mock.break_agents(1, MockBreak::Unanswered(ManageFault::NeedsUpdate));
                manage.refresh(false).wait().await;
                assert_eq!(manage.state().status, ManageStatus::NeedsUpdate);
                seconds(3).await;
            }
            "aimed" => drop(net.tunnels.inner.ask_forward(net.db, change(8023))),
            _ => {}
        }
        manage.select_section(ManageSection::Firewall);
        manage.refresh(false).wait().await;
        let question = manage.guard_state().question.map(|question| question.change);
        assert_eq!(question, (case == "read").then(|| change(8022)), "{case}");
        assert_eq!(manage.state().issue.map(|issue| issue.action), None, "{case}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_change_that_the_page_takes_replaces_the_question_of_a_jump() {
    let net = net().await;
    let manage = net.app.manage();
    show(&net.app, net.web).await;
    manage.select_section(ManageSection::Services);
    let ask = |port| {
        let forward = forward(port, "203.0.113.31", 22);
        net.tunnels.inner.ask_forward(net.web, FirewallChange::DeleteForward { forward }).unwrap()
    };
    assert!(ask(8022).is_some(), "it waits for the page");
    assert_eq!(ask(8023), None);
    let question = manage.guard_state().question.unwrap();
    assert!(matches!(&question.change, FirewallChange::DeleteForward { forward } if forward.port == 8023));
    manage.answer_firewall(question.ticket, false, false);
    manage.refresh(false).wait().await;
    assert_eq!(manage.guard_state().question, None);
}

#[tokio::test(start_paused = true)]
async fn a_page_that_does_not_take_the_change_of_a_jump_says_so() {
    let net = net().await;
    let manage = net.app.manage();
    net.mock.set_firewall(net.web, Some(FirewallState::default()));
    let forward = forward(8022, "203.0.113.31", 22);
    net.tunnels.inner.ask_forward(net.web, FirewallChange::AddForward { forward }).unwrap();
    manage.watch(net.web.to_string());
    seconds(8).await;
    manage.refresh(false).wait().await;
    assert_eq!(manage.guard_state().question, None);
    let issue = manage.state().issue.unwrap();
    assert_eq!(issue.message, "Firewall changes were not applied.");
    assert!(issue.action.starts_with("Add port forwarding"), "{issue:?}");
}

#[tokio::test(start_paused = true)]
async fn a_forward_to_another_host_may_still_need_one() {
    let net = net().await;
    net.tunnels.open_between(net.web.to_string(), None);
    turn().await;
    let form = net.form();
    assert_eq!((form.target, form.hosts.iter().any(|host| host.selected)), (TunnelTarget::Host, false));
    let label = net.tunnels.drop_label(net.web.to_string(), net.db.to_string());
    assert_eq!(label, "Add forward: prod-web-01 → prod-db-01");
}

#[tokio::test(start_paused = true)]
async fn the_scenes_of_the_topology_show_the_boards() {
    let there = ["prod-web-01", "prod-web-02", "prod-db-01", "test-api-01", "nas-home"];
    let board = Board::with(Scene::Topology, &there).await;
    let topology = opened(&board.app).await;
    let mut drawn = lines(&topology);
    drawn.sort_unstable();
    assert_eq!(
        drawn,
        [
            "prod-web-01 → nas-home Direct TLS · QUIC [6.2 ms]",
            "prod-web-01 → prod-db-01 Direct TLS [0.8 ms]",
            "prod-web-01 → prod-web-02 WireGuard [0.6 ms]",
            "prod-web-02 → prod-db-01 Direct TLS [0.7 ms]",
            "test-api-01 → prod-db-01 Not encrypted",
        ]
    );
    assert_eq!(topology.note.as_deref(), Some("Not connected: 3 · their forwards may be missing"));
    let faults = opened(&Board::with(Scene::TopologyFaults, &there).await.app).await;
    let mut drawn = lines(&faults);
    drawn.sort_unstable();
    assert_eq!(
        drawn,
        [
            "prod-web-01 → nas-home Direct TLS · QUIC [Target host unreachable]",
            "prod-web-01 → prod-db-01 Direct TLS [Service does not answer]",
            "prod-web-01 → prod-web-02 WireGuard [Settings differ]",
            "prod-web-01 → test-api-01 Direct TLS [Connecting]",
        ]
    );
    let empty = opened(&Board::with(Scene::TopologyEmpty, &there).await.app).await;
    assert_eq!((empty.hosts, empty.links, empty.idle.len()), (vec![], vec![], 8));
    let many = ["edge-hk", "edge-sg", "edge-tyo", "edge-fra", "app-04", "app-05", "db-main"];
    let many = opened(&Board::with(Scene::TopologyMany, &many).await.app).await;
    assert_eq!((many.hosts.len(), many.links.len(), many.idle.len()), (14, 13, 0));
}

#[tokio::test(start_paused = true)]
async fn hosts_that_cannot_have_a_tunnel_take_no_forward() {
    let net = net().await;
    let mut mac = agent(Installed::Running);
    if let Ok(Some(info)) = &mut mac.probe {
        info.target.system = rokan_core::ssh::AgentSystem::Mac;
    }
    net.mock.set_agent(net.nas, mac);
    net.connect(2, &[net.web, net.db, net.nas]).await;
    let topology = opened(&net.app).await;
    let cards: Vec<_> = topology
        .idle
        .iter()
        .map(|host| (host.name.as_str(), host.os.as_deref(), host.can_forward))
        .collect();
    assert_eq!(cards[0], ("nas-home", Some("macos"), false));
    assert!(cards[1..].iter().all(|(.., can)| *can));
    net.app.monitor().set_enabled(false).await.unwrap();
    let topology = opened_again(&net).await;
    assert_eq!(
        (topology.idle[0].os.as_deref(), topology.idle[0].can_forward),
        (Some("macos"), false),
        "not monitored"
    );
}
