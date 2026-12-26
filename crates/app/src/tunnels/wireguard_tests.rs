//! Forwards over WireGuard, on the servers of `Net`: from port 5432 of `web` to a service of `db` on port 8080.
//!
//! Every version has to find the same addresses for the same keys, so those in `an_address_comes_from_the_key`
//! never change. A peer that answers no ping is up as long as it shakes hands. An address of the ranges for
//! tunnels may be one of the user's own networks.

use super::list_tests::{Board, incoming, joined, leave, line, select, show};
use super::opening_tests::{ask, reapply};
use super::tests::{HostState, Net, is_done, net, plain, rule};
use super::*;
use crate::backend::mock::{Gate, MockTunnelScene as Scene, MockTunnels, method, mock_listener};
use crate::manage::ManageSection;
use crate::testing::{seconds, turn};
use TunnelChange::*;
use rokan_core::collect::manage::{FirewallKind, FirewallState, Forward, ManageError, ManageRequest, Rule, RuleProtocol};
use rokan_core::collect::sites::InstallFailure;
use rokan_core::collect::tunnel::{Side, TunnelKind, TunnelPeer, TunnelRule, WireGuardSupport};
use std::net::Ipv4Addr;

fn address(net: &Net, host: Uuid) -> Ipv4Addr {
    net.mock.edit_tunnels(host, |own| own.wireguard.address).unwrap()
}

fn planned(net: &Net) -> [Ipv4Addr; 2] {
    net.tunnels.next();
    let TunnelStage::Confirm { sides, .. } = net.form().stage else {
        panic!("{:?}", net.form())
    };
    let address = |side: &TunnelSide| {
        let mut rows = side.rows.iter();
        let row = rows.find(|row| row.label == "New interface").unwrap();
        row.text.strip_prefix("rokan0 · ").unwrap().parse().unwrap()
    };
    net.tunnels.back();
    [address(&sides[0]), address(&sides[1])]
}

async fn set_up() -> Net {
    let net = net().await;
    net.choose_wireguard().await;
    net.start();
    net.settle().await;
    assert!(is_done(&net), "{:?}", net.form().stage);
    net.tunnels.close();
    net
}

fn peer(key: u8, address: Ipv4Addr, like: &TunnelPeer) -> TunnelPeer {
    let TunnelKind::WireGuard { key: wire, .. } = like.kind.clone() else {
        unreachable!()
    };
    TunnelPeer {
        key: PublicKey::from_raw(&[key; 32]).unwrap(),
        kind: TunnelKind::WireGuard { key: wire, address },
        ..like.clone()
    }
}

#[tokio::test(start_paused = true)]
async fn the_tools_come_first_and_the_forward_last() {
    let net = set_up().await;
    assert_eq!(
        net.writes(),
        [
            "db installs the tools",
            "web installs the tools",
            "db knows prod-web-01 exit 8080",
            "db opens 41873/udp from 203.0.113.24",
            "db confirms",
            &format!("db opens 8080/tcp from {}", address(&net, net.web)),
            "db confirms",
            "web knows prod-db-01 calls 203.0.113.31:41873",
            "web knows prod-db-01 calls 203.0.113.31:41873 entry 5432",
            "web forwards 5432 to port 8080",
            "web confirms",
        ]
    );
    let [web, db, _] = net.sides();
    assert_eq!(web.3[0].to_address, Some(address(&net, net.db).to_string()));
    assert_eq!((web.0[0].rules[0].opened, db.0[0].rules[0].opened), (false, true));
    assert!(web.4 && db.4);

    // The next one finds the tunnel, and the server that has no public address calls.
    net.mock.edit_tunnels(net.nas, |own| own.wireguard.support = WireGuardSupport::Ready);
    let done = net.writes().len();
    net.choose(net.nas, None, 5000).await;
    net.edit([Port { text: "5001".into() }, Via { via: TunnelVia::WireGuard }]);
    net.start();
    net.settle().await;
    assert!(is_done(&net), "{:?}", net.form().stage);
    assert_eq!(
        net.writes()[done..],
        [
            "web knows nas-home",
            "web opens 41873/udp",
            "web confirms",
            "nas knows prod-web-01 calls 203.0.113.24:41873 exit 5000",
            &format!("nas opens 5000/tcp from {}", address(&net, net.web)),
            "nas confirms",
            "web knows nas-home entry 5001",
            "web forwards 5001 to port 5000",
            "web confirms",
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn the_confirmation_names_all_that_is_added() {
    let net = net().await;
    net.choose_wireguard().await;
    net.edit([Source { text: "10.0.0.0/8".into() }]);
    let form = net.form();
    assert_eq!(form.note.as_deref(), Some("wireguard-tools will be installed on both hosts."));
    assert_eq!((form.transports.len(), form.ways.len()), (0, 3));
    assert_eq!(form.preview.as_deref(), Some("prod-web-01:5432 → prod-db-01:8080"));
    let [web, db] = planned(&net);
    net.tunnels.next();
    let TunnelStage::Confirm { sides, footer } = net.form().stage else { panic!() };
    assert!(footer.is_some());
    let rows = |side: usize| {
        let rows = sides[side].rows.iter();
        rows.map(|row| (format!("{}: {}", row.label, row.text), row.note.clone())).collect::<Vec<_>>()
    };
    let expected = |rows: [String; 5]| rows.map(|row| (row, None)).to_vec();
    assert_eq!(
        rows(0),
        expected([
            "Install package: wireguard-tools · apt".into(),
            format!("New interface: rokan0 · {web}"),
            "New services: wg-quick@rokan0.service".into(),
            "Open port: 5432/TCP · Source 10.0.0.0/8".into(),
            format!("Add forward: 5432 → {db}:8080"),
        ])
    );
    assert_eq!(
        rows(1),
        expected([
            "Install package: wireguard-tools · apt".into(),
            format!("New interface: rokan0 · {db}"),
            "New services: wg-quick@rokan0.service".into(),
            "Open port: 41873/UDP · Source 203.0.113.24".into(),
            format!("Open port: 8080/TCP · Source {web}"),
        ])
    );
}

#[tokio::test(start_paused = true)]
async fn a_way_that_is_not_possible_says_why() {
    fn support(net: &Net, host: Uuid, support: WireGuardSupport) {
        net.mock.edit_tunnels(host, |own| own.wireguard.support = support);
    }
    type Case = (&'static str, fn(&Net));
    let cases: [Case; 11] = [
        ("node listens on 192.0.2.7 only and has to listen on all addresses", |net| {
            net.mock.edit_tunnels(net.db, |own| {
                own.listeners.pop();
                own.listeners.push(mock_listener(false, "192.0.2.7", 8080, "node"));
            })
        }),
        ("This host has no firewall that Rokan can manage.", |net| {
            net.mock.set_firewall(net.web, Some(FirewallState::default()))
        }),
        ("The firewall is off, so there is nothing to open.", |net| {
            net.mock
                .edit_firewall(net.web, |state| (state.kind, state.enabled) = (Some(FirewallKind::Firewalld), false))
        }),
        ("The firewall is off, so there is nothing to open.", |net| {
            net.mock.edit_firewall(net.web, |state| state.enabled = false)
        }),
        ("The kernel of prod-db-01 does not support WireGuard", |net| {
            support(net, net.db, WireGuardSupport::Kernel)
        }),
        ("prod-web-01 has an interface rokan0 that is not managed by Rokan", |net| {
            support(net, net.web, WireGuardSupport::Foreign)
        }),
        ("The WireGuard key of prod-db-01 is missing or damaged", |net| {
            support(net, net.db, WireGuardSupport::Lost)
        }),
        ("wireguard-tools is not installed on prod-db-01, and neither is apt, dnf or pacman", |net| {
            net.mock.edit_firewall(net.db, |state| state.installer = None)
        }),
        ("The network 10.86.3.0/24 of prod-db-01 contains the tunnel address 10.86.3.8", |net| {
            net.mock.edit_tunnels(net.web, |own| own.wireguard.address = Some(Ipv4Addr::new(10, 86, 3, 8)));
            net.mock
                .edit_tunnels(net.db, |own| own.wireguard.networks = vec!["10.86.3.0/24".parse().unwrap()]);
        }),
        ("The network 10.80.0.0/12 of prod-web-01 contains the tunnel address 10.87.0.1", |net| {
            net.mock.edit_tunnels(net.db, |own| own.wireguard.address = Some(Ipv4Addr::new(10, 87, 0, 1)));
            net.mock
                .edit_tunnels(net.web, |own| own.wireguard.networks = vec!["10.80.0.0/12".parse().unwrap()]);
        }),
        ("No tunnel address between 10.86.0.0 and 10.95.255.255 is free", |net| {
            net.mock
                .edit_tunnels(net.db, |own| own.wireguard.networks = vec!["10.80.0.0/12".parse().unwrap()])
        }),
    ];
    for (reason, prepare) in cases {
        let net = net().await;
        net.choose_wireguard().await;
        assert!(net.form().vias[1].enabled && net.form().vias[1].selected);
        prepare(&net);
        let address = (reason.starts_with("node")).then_some("192.0.2.7");
        net.choose(net.db, address, 8080).await;
        net.edit([Via { via: TunnelVia::WireGuard }]);
        let form = net.form();
        let via = &form.vias[1];
        assert_eq!((via.enabled, via.selected, form.vias[0].selected), (false, false, true), "{reason}");
        assert_eq!(via.note.as_deref(), Some(format!("Not available: {reason}").as_str()));
        assert_eq!(form.note, None, "{reason}");
    }
    let net = net().await;
    net.mock.edit_tunnels(net.web, |own| own.wireguard.address = Some(Ipv4Addr::new(10, 86, 3, 8)));
    net.mock
        .edit_tunnels(net.db, |own| own.wireguard.networks = vec!["10.86.4.0/24".parse().unwrap()]);
    net.choose_wireguard().await;
    let [own, other] = planned(&net);
    assert_eq!(
        (own.octets()[..2].to_vec(), other.octets()[..2].to_vec()),
        (vec![10, 86], vec![10, 87]),
        "a network beside the address"
    );
}

#[tokio::test(start_paused = true)]
async fn an_address_comes_from_the_key() {
    let net = net().await;
    let key = |text: &str| PublicKey::try_from(text.to_owned()).ok();
    net.mock.edit_tunnels(net.web, |own| {
        own.key = key("MCowBQYDK2VwAyEAAAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=");
    });
    net.mock.edit_tunnels(net.db, |own| {
        own.key = key("MCowBQYDK2VwAyEAICEiIyQlJicoKSorLC0uLzAxMjM0NTY3ODk6Ozw9Pj8=");
    });
    net.choose_wireguard().await;
    assert_eq!(planned(&net), [Ipv4Addr::new(10, 86, 17, 114), Ipv4Addr::new(10, 86, 190, 16)]);
}

#[tokio::test(start_paused = true)]
async fn nothing_leads_into_a_tunnel_before_it_is_up() {
    let net = net().await;
    net.choose_wireguard().await;
    net.mock.edit_tunnels(net.db, |own| own.closed = true);
    net.start();
    seconds(30).await;
    let (peers, _, _, forwards, up) = net.side(net.web);
    assert_eq!((peers[0].rules.len(), forwards, up), (0, vec![], true), "{:?}", net.writes());
    net.mock.edit_tunnels(net.db, |own| own.closed = false);
    net.settle().await;
    assert!(is_done(&net), "{:?}", net.form().stage);
    assert_eq!(net.side(net.web).3.len(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_tunnel_without_a_delay_is_up() {
    let net = net().await;
    net.mock.edit_tunnels(net.web, |own| own.wireguard.unmeasured = true);
    net.choose_wireguard().await;
    net.start();
    net.settle().await;
    let TunnelStage::Done { facts, .. } = net.form().stage else {
        panic!("{:?}", net.form().stage)
    };
    assert_eq!(facts.iter().map(|fact| fact.text.as_str()).collect::<Vec<_>>(), ["WireGuard", "Normal"]);
    net.tunnels.close();
    let row = show(&net.app, net.web).await.rows.remove(0);
    assert_eq!((row.dot, &row.state), (Some(TunnelDot::Good), &None));
    select(&net.app, &row.key);
    let detail = net.tunnels.forwards(net.web.to_string()).detail.unwrap();
    let delay = detail.sections[1].facts.iter().find(|fact| fact.label == "Latency").unwrap();
    assert_eq!(delay.value.text, "—");
}

#[tokio::test(start_paused = true)]
async fn an_address_moves_on_when_it_is_taken() {
    let net = set_up().await;
    let known = net.side(net.db).0.remove(0);
    let own = [net.web, net.db].map(|host| address(&net, host));
    let forget = |net: &Net| {
        for host in [net.web, net.db] {
            net.mock.edit_tunnels(host, |own| {
                own.peers.clear();
                (own.wireguard.address, own.wireguard.up) = (None, false);
            });
            net.mock.edit_firewall(host, |state| state.forwards.clear());
        }
    };
    forget(&net);
    let next = |address: Ipv4Addr| Ipv4Addr::from(address.to_bits() + 1);
    type Case = (&'static str, fn(&mut MockTunnels, TunnelPeer), [Ipv4Addr; 2]);
    let away = |address: Ipv4Addr| {
        let [_, _, third, fourth] = address.octets();
        Ipv4Addr::new(10, 88, third, fourth)
    };
    let cases: [Case; 4] = [
        ("free", |_, _| {}, own),
        ("another peer of the target", |target, taken| target.peers.push(taken), [next(own[0]), own[1]]),
        (
            "routes into the first two ranges",
            |target, _| target.wireguard.networks = ["10.86.3.0/24", "10.87.0.0/16"].map(|route| route.parse().unwrap()).into(),
            own.map(away),
        ),
        (
            "the target has one",
            |target, _| target.wireguard.address = Some(Ipv4Addr::new(10, 95, 1, 1)),
            [own[0], Ipv4Addr::new(10, 95, 1, 1)],
        ),
    ];
    for (name, prepare, expected) in cases {
        forget(&net);
        net.mock.edit_tunnels(net.db, |target| {
            target.wireguard.networks.clear();
            prepare(target, peer(9, own[0], &known));
        });
        net.choose_wireguard().await;
        assert_eq!(planned(&net), expected, "{name}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_failed_installation_names_its_host_and_what_it_printed() {
    let locked = "E: Could not get lock /var/lib/dpkg/lock-frontend.";
    for (called, reason) in [
        (
            true,
            "wireguard-tools could not be installed: Another package manager is running. Try again later.",
        ),
        (
            false,
            "wireguard-tools could not be installed on prod-web-01: Another package manager is running. Try again later.",
        ),
    ] {
        let net = net().await;
        let before = net.sides();
        net.choose_wireguard().await;
        let host = if called { net.db } else { net.web };
        net.mock
            .edit_tunnels(host, |own| own.wireguard.failure = Some((InstallFailure::Locked, locked.into())));
        net.start();
        net.settle().await;
        let (failure, left, detail) = net.failure();
        assert_eq!((failure.detail.as_deref(), detail.as_str()), (Some(locked), reason));
        assert_eq!((left, net.sides() == before), (vec![], true));
        net.mock.edit_tunnels(host, |own| own.wireguard.failure = None);
        net.tunnels.retry();
        net.settle().await;
        assert!(is_done(&net), "{:?}", net.form().stage);
    }

    // Whoever stops waiting for an installation is not kept.
    let net = net().await;
    net.choose_wireguard().await;
    net.mock.edit_tunnels(net.db, |own| own.wireguard.endless = true);
    net.start();
    seconds(30).await;
    let TunnelStage::Running { steps, slow: None } = net.form().stage else {
        panic!("{:?}", net.form().stage)
    };
    assert_eq!(steps[1].detail.as_deref(), Some("Installing wireguard-tools on prod-db-01."));
    net.tunnels.cancel();
    net.settle().await;
    assert_eq!((net.tunnels.form(), net.writes()), (None, vec!["db installs the tools".to_owned()]));
}

#[tokio::test(start_paused = true)]
async fn the_rule_for_a_service_is_shared_and_recorded() {
    let service = |net: &Net| Rule {
        source: Some(address(net, net.web).to_string()),
        ..plain(rule(8080, None)).unwrap()
    };
    let opened = |net: &Net| net.side(net.db).0[0].rules.iter().map(|rule| rule.opened).collect::<Vec<_>>();
    for theirs in [false, true] {
        let net = net().await;
        net.choose_wireguard().await;
        let source = planned(&net)[0].to_string();
        if theirs {
            net.mock.edit_firewall(net.db, |state| state.entries.push(rule(8080, Some(&source))));
        }
        for port in ["5432", "5433"] {
            net.choose_wireguard().await;
            net.edit([Port { text: port.into() }]);
            net.start();
            net.settle().await;
            assert!(is_done(&net), "{:?}", net.form().stage);
        }
        assert_eq!(opened(&net), [!theirs; 2]);
        let rules = net.side(net.db).1;
        assert_eq!(rules.iter().filter(|rule| **rule == service(&net)).count(), 1);
        assert_eq!(rules.iter().filter(|rule| rule.protocol == Some(RuleProtocol::Udp)).count(), 1);
    }
}

#[tokio::test(start_paused = true)]
async fn a_server_learns_only_what_its_tunnel_needs() {
    let net = set_up().await;
    for (host, request) in net.mock.agent_writes() {
        let text = format!("{request:?}");
        assert!(!text.contains("nas-home"), "{text}");
        if let ManageRequest::TunnelApply { peer, address: own, .. } = request {
            let other = if host == net.web { net.db } else { net.web };
            assert_eq!(own, Some(address(&net, host)));
            let TunnelKind::WireGuard { address: at, .. } = peer.kind else {
                panic!("{text}")
            };
            assert_eq!(at, address(&net, other));
        }
    }
}

fn close_all(net: &Net) {
    net.mock.edit_tunnels(net.db, |own| own.closed = true);
}

type State = (&'static str, fn(&Net), TunnelDot, Option<&'static str>, &'static str, bool);

#[tokio::test(start_paused = true)]
async fn every_state_of_the_tunnel_has_its_texts_and_its_way_out() {
    let cases: [State; 11] = [
        ("up", |_| {}, TunnelDot::Good, None, "", false),
        (
            "never up yet",
            close_all,
            TunnelDot::Connecting,
            Some("Connecting"),
            "The tunnel is connecting.",
            false,
        ),
        (
            "gone",
            |net| {
                close_all(net);
                net.mock.edit_tunnels(net.web, |own| own.down = Some(300));
            },
            TunnelDot::Alert,
            Some("Target host unreachable"),
            "Check whether that host is online and whether its 41873/UDP can be reached from this host.",
            false,
        ),
        (
            "the interface of the entry is down",
            |net| net.mock.edit_tunnels(net.web, |own| own.wireguard.up = false),
            TunnelDot::Alert,
            Some("Tunnel not running"),
            "The tunnel is not running. The interface rokan0 of prod-web-01 is not up.",
            true,
        ),
        (
            "the interface of the target is down",
            |net| net.mock.edit_tunnels(net.db, |own| own.wireguard.up = false),
            TunnelDot::Alert,
            Some("Tunnel not running"),
            "The tunnel is not running. The interface rokan0 of prod-db-01 is not up.",
            true,
        ),
        (
            "the interface of the entry has no peer",
            |net| net.mock.edit_tunnels(net.web, |own| own.wireguard.bare = true),
            TunnelDot::Alert,
            Some("Tunnel not running"),
            "The tunnel is not running. The interface rokan0 of prod-web-01 does not have this tunnel.",
            true,
        ),
        (
            "the interface of the target has no peer",
            |net| net.mock.edit_tunnels(net.db, |own| own.wireguard.bare = true),
            TunnelDot::Alert,
            Some("Tunnel not running"),
            "The tunnel is not running. The interface rokan0 of prod-db-01 does not have this tunnel.",
            true,
        ),
        (
            "no forward",
            |net| net.mock.edit_firewall(net.web, |state| state.forwards.clear()),
            TunnelDot::Warning,
            Some("Settings differ"),
            "The two hosts have different settings. The firewall of prod-web-01 has no port forward to prod-db-01.",
            true,
        ),
        (
            "another service",
            |net| {
                net.mock.edit_tunnels(net.db, |own| {
                    own.peers[0].rules[0].side = Side::Exit { address: None, port: 8000 };
                });
                net.mock.edit_firewall(net.db, |state| {
                    let last = state.entries.len() - 1;
                    let source = plain(state.entries.remove(last)).unwrap().source;
                    state.entries.push(rule(8000, source.as_deref()));
                });
            },
            TunnelDot::Warning,
            Some("Settings differ"),
            "prod-web-01 forwards to 8080/TCP, prod-db-01 allows 8000/TCP.",
            true,
        ),
        (
            "no rule on the target",
            |net| {
                net.mock.edit_tunnels(net.db, |own| own.peers[0].rules.clear());
                net.mock.edit_firewall(net.db, |state| drop(state.entries.pop()));
            },
            TunnelDot::Warning,
            Some("Settings differ"),
            "prod-web-01 forwards to 8080/TCP, for which prod-db-01 has no setting.",
            true,
        ),
        ("the other host is not connected", |net| leave(net, net.db), TunnelDot::Good, None, "", false),
    ];
    for (name, prepare, dot, state, banner, way_out) in cases {
        let net = set_up().await;
        let before = net.sides();
        prepare(&net);
        let view = show(&net.app, net.web).await;
        let own = view.rows.iter().filter(|row| row.target == "prod-db-01").count();
        assert_eq!((own, view.rows.len()), (1, 1), "{name}: {:?}", view.rows);
        let row = &view.rows[0];
        let shown = row.state.as_ref().map(|state| state.text.as_str());
        assert_eq!((row.dot, shown, row.via.as_str()), (Some(dot), state, "WireGuard"), "{name}");
        select(&net.app, &row.key);
        let detail = net.tunnels.forwards(net.web.to_string()).detail.unwrap();
        let text = detail.banner.as_ref().map(|banner| format!("{} {}", banner.title, banner.text));
        let text = text.unwrap_or_default();
        assert!(text.contains(banner) && text.is_empty() == banner.is_empty(), "{name}: {text}");
        assert_eq!(detail.banner.is_some_and(|banner| banner.button.is_some()), way_out, "{name}");
        if way_out {
            reapply(&net).await;
            net.tunnels.start();
            net.settle().await;
            assert!(is_done(&net), "{name}: {:?}", net.form().stage);
            let sorted = |mut sides: [HostState; 3]| {
                sides.iter_mut().for_each(|side| side.1.sort_by_key(|rule| rule.ports[0].from));
                sides
            };
            assert_eq!(sorted(net.sides()), sorted(before), "{name}: {:?}", net.writes());
        }
    }
}

async fn open_forwards(net: &Net) -> Gate {
    let manage = net.app.manage();
    manage.watch(net.web.to_string());
    seconds(8).await;
    let gate = net.mock.gate(method::MANAGE, net.asked() + 1);
    manage.select_section(ManageSection::Firewall);
    manage.show_forwards(true);
    gate.entered().await;
    manage.refresh(false).wait().await;
    gate
}

#[tokio::test(start_paused = true)]
async fn the_forward_into_a_tunnel_is_never_a_row_of_its_own() {
    let net = set_up().await;
    let forward = net.side(net.web).3.remove(0);
    let manage = net.app.manage();
    let gate = open_forwards(&net).await;
    let selected = || manage.forward_page().unwrap().selected;
    let key = HostForwardKey::Firewall { forward: forward.clone() };
    select(&net.app, &key);
    assert_eq!(manage.forward_page().unwrap().forwards, Some(vec![forward]));
    assert_eq!((net.tunnels.forwards(net.web.to_string()).rows, selected()), (vec![], Some(key)));
    gate.release();
    seconds(3).await;
    let view = net.tunnels.forwards(net.web.to_string());
    let rows: Vec<_> = view.rows.iter().map(|row| row.via.as_str()).collect();
    assert_eq!((rows, view.detail, selected()), (vec!["WireGuard"], None, None));
}

#[tokio::test(start_paused = true)]
async fn an_ordinary_forward_is_held_back_only_until_the_first_answer() {
    for error in [None, Some(ManageError::UNAVAILABLE), Some(ManageError::Invalid)] {
        let net = net().await;
        net.mock.edit_tunnels(net.web, |own| own.unlisted = error.clone());
        net.mock.edit_firewall(net.web, |state| {
            state.forwards.push(Forward {
                protocol: RuleProtocol::Tcp,
                port: 8443,
                source: None,
                to_address: Some("10.90.0.8".into()),
                to_port: 443,
            })
        });
        let gate = open_forwards(&net).await;
        let rows = || net.tunnels.forwards(net.web.to_string()).rows.len();
        assert_eq!(rows(), 0, "{error:?}");
        gate.release();
        seconds(3).await;
        assert_eq!(rows(), 1, "{error:?}");
        net.app.manage().refresh(false).wait().await;
        assert_eq!(rows(), 1, "{error:?}: a later question");
    }
}

#[tokio::test(start_paused = true)]
async fn the_inspector_shows_the_figures_of_the_tunnel() {
    let net = set_up().await;
    let view = show(&net.app, net.web).await;
    select(&net.app, &view.rows[0].key);
    let detail = net.tunnels.forwards(net.web.to_string()).detail.unwrap();
    let labels = |section: &HostForwardSection| section.facts.iter().map(|fact| fact.label.clone()).collect::<Vec<_>>();
    assert_eq!(labels(&detail.sections[0]), ["Protocol", "External port", "Source", "Target service"]);
    assert_eq!(
        labels(&detail.sections[1]),
        [
            "Entry",
            "Target Host",
            "Connection direction",
            "Tunnel port",
            "Status",
            "Latency",
            "Last connected",
            "Received",
            "Sent"
        ]
    );
    let value = |i: usize| detail.sections[1].facts[i].value.text.as_str();
    assert_eq!((value(3), value(5)), ("41873/UDP", "0.6 ms"));
    assert!(!value(6).contains('—') && value(7).ends_with("MB"), "{} {}", value(6), value(7));
    assert_eq!(detail.sections[1].note.as_deref(), Some("WireGuard"));
    let there = show(&net.app, net.db).await;
    assert_eq!(incoming(&there.incoming[0]), "From prod-web-01 8080/TCP WireGuard Good View");
}

#[tokio::test(start_paused = true)]
async fn a_deletion_begins_with_the_forward_and_leaves_what_others_need() {
    let before = net().await.sides();
    let net = shared_service().await;
    let web = address(&net, net.web);
    let done = net.writes().len();
    assert_eq!(ask(&net).await, None);
    net.tunnels.start();
    net.settle().await;
    assert_eq!(net.tunnels.form(), None);
    assert_eq!(
        net.writes()[done..],
        ["web ends the forward of 5432", "web confirms", "web drops rule 1", "db drops rule 1"],
        "the other one leads to the same service"
    );
    let done = net.writes().len();
    let tunnel = ask(&net).await.unwrap();
    assert_eq!(
        tunnel.text,
        "No other forward uses this tunnel. The interface rokan0 of both hosts and the rule that allows 41873/UDP are removed too."
    );
    net.tunnels.start();
    net.settle().await;
    assert_eq!(net.tunnels.form(), None);
    assert_eq!(
        net.writes()[done..],
        [
            "web ends the forward of 5433",
            "web confirms",
            "web forgets",
            &format!("db closes 8080/tcp from {web}"),
            "db confirms",
            "db closes 41873/udp from 203.0.113.24",
            "db confirms",
            "db forgets",
        ]
    );
    assert_eq!(net.sides(), before);
}

#[tokio::test(start_paused = true)]
async fn a_firewall_that_is_switched_off_meanwhile_gets_no_forward() {
    let net = net().await;
    let before = net.sides();
    net.choose_wireguard().await;
    net.mock.edit_tunnels(net.db, |own| own.closed = true);
    net.start();
    seconds(10).await;
    net.mock.edit_firewall(net.web, |state| state.enabled = false);
    net.mock.edit_tunnels(net.db, |own| own.closed = false);
    net.settle().await;
    assert_eq!(net.failure().2, "The firewall is off, so there is nothing to open.");
    assert_eq!(net.sides(), before);
}

async fn shared_service() -> Net {
    let net = net().await;
    for port in ["5432", "5433"] {
        net.choose_wireguard().await;
        net.edit([Port { text: port.into() }]);
        net.start();
        net.settle().await;
        assert!(is_done(&net), "{:?}", net.form().stage);
        net.tunnels.close();
    }
    net
}

#[tokio::test(start_paused = true)]
async fn a_tunnel_that_was_left_takes_a_shared_rule_along() {
    let net = shared_service().await;
    let ssh = net.side(net.nas).1;
    net.mock.edit_tunnels(net.web, |own| own.peers.clear());
    let view = show(&net.app, net.db).await;
    net.tunnels.act(net.db.to_string(), view.banners[0].button.clone().unwrap().action);
    net.tunnels.start();
    net.settle().await;
    assert_eq!(net.tunnels.form(), None);
    let (peers, rules, ..) = net.side(net.db);
    assert_eq!((peers, rules), (vec![], ssh));
}

#[tokio::test(start_paused = true)]
async fn a_rule_that_another_forward_needs_stays_whoever_recorded_it() {
    let net = shared_service().await;
    net.mock.edit_tunnels(net.db, |own| own.peers[0].rules[1].opened = false);
    let before = net.side(net.db).1;
    ask(&net).await;
    net.tunnels.start();
    net.settle().await;
    assert_eq!(net.tunnels.form(), None);
    let (peers, rules, ..) = net.side(net.db);
    assert_eq!((peers[0].rules.len(), peers[0].rules[0].opened, rules), (1, false, before));
}

#[tokio::test(start_paused = true)]
async fn a_forward_that_a_stopped_firewall_does_not_list_is_named() {
    let net = set_up().await;
    ask(&net).await;
    net.mock.edit_firewall(net.web, |state| {
        (state.kind, state.enabled) = (Some(FirewallKind::Firewalld), false);
        state.forwards.clear();
    });
    net.tunnels.start();
    net.settle().await;
    let TunnelStage::Failed { left, .. } = net.form().stage else {
        panic!("{:?}", net.form().stage)
    };
    let text = "The firewall on prod-web-01 is not running. The port forward 5432/TCP remains and takes effect again once the firewall runs.";
    assert_eq!(left, [text]);
}

#[tokio::test(start_paused = true)]
async fn the_scenes_show_the_boards_of_wireguard() {
    for (scene, state) in [
        (Scene::WireGuard, ""),
        (Scene::WireGuardUnreachable, " [Target host unreachable]"),
        (Scene::WireGuardDiffers, " [Settings differ]"),
        (Scene::WireGuardDown, " [Tunnel not running]"),
        (Scene::WireGuardForwardless, " [Settings differ]"),
    ] {
        let board = Board::new(scene, &[]).await;
        let view = board.show("prod-web-01").await;
        let rows: Vec<_> = view.rows.iter().map(line).filter(|line| line.contains("WireGuard")).collect();
        assert_eq!(rows, [format!("8081/TCP Any → prod-web-02 8080 WireGuard{state}")], "{scene:?}");
        assert_eq!(view.rows.len(), 6, "{scene:?}");
    }
    for scene in [
        Scene::Fresh,
        Scene::Installing,
        Scene::Locked,
        Scene::NoKernel,
        Scene::NoFirewall,
        Scene::WireGuardStanding,
    ] {
        let board = Board::new(scene, &[]).await;
        let tunnels = board.app.tunnels();
        tunnels.open(board.id("prod-web-01").to_string());
        for change in [
            Target { target: TunnelTarget::Host },
            Host {
                connection: board.id("prod-web-02").to_string(),
            },
            Port { text: "8081".into() },
        ] {
            tunnels.edit(change);
        }
        seconds(1).await;
        tunnels.edit(Service { address: None, port: 8080 });
        tunnels.edit(Via { via: TunnelVia::WireGuard });
        let form = tunnels.form().unwrap();
        let chosen = form.vias.iter().find(|via| via.selected).unwrap();
        if matches!(scene, Scene::NoKernel | Scene::NoFirewall) {
            assert!(!form.vias[1].enabled && chosen.text == "Direct TLS", "{scene:?}");
            continue;
        }
        let standing = scene == Scene::WireGuardStanding;
        assert_eq!(
            (chosen.text.as_str(), form.vias.len()),
            ("WireGuard", if standing { 2 } else { 3 }),
            "{scene:?}"
        );
        assert_eq!((form.ways.is_empty(), form.note.is_none()), (standing, standing), "{scene:?}");
        tunnels.next();
        tunnels.start();
        seconds(60).await;
        let stage = tunnels.form().unwrap().stage;
        let expected = match scene {
            Scene::Installing => matches!(stage, TunnelStage::Running { .. }),
            Scene::Locked => matches!(&stage, TunnelStage::Failed { failure, .. } if failure.detail.is_some()),
            _ => matches!(stage, TunnelStage::Done { .. }),
        };
        assert!(expected, "{scene:?}: {stage:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn an_entry_that_is_called_keeps_its_port_open() {
    let net = net().await;
    net.mock.edit_tunnels(net.nas, |own| own.wireguard.support = WireGuardSupport::Ready);
    net.choose(net.nas, None, 5000).await;
    net.edit([Via { via: TunnelVia::WireGuard }]);
    net.start();
    net.settle().await;
    assert!(is_done(&net), "{:?}", net.form().stage);
    net.tunnels.close();
    let before = net.sides();
    assert!(before[0].0[0].opened.is_some() && before[0].1.len() == 2, "{:?}", before[0]);
    for gone in [false, true] {
        net.mock.edit_firewall(net.web, |state| {
            state.forwards.clear();
            if gone {
                state.entries.pop();
            }
        });
        reapply(&net).await;
        net.tunnels.start();
        net.settle().await;
        assert!(is_done(&net), "{gone}: {:?}", net.form().stage);
        net.tunnels.close();
        assert_eq!(net.sides(), before, "{gone}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_missing_forward_does_not_take_a_port_from_others() {
    type Case = (&'static str, fn(&Net), Option<&'static str>);
    fn listen(net: &Net, address: &str) {
        let service = mock_listener(false, address, 5432, "postgres");
        net.mock.edit_tunnels(net.web, |own| own.listeners.push(service));
    }
    let elsewhere = |net: &Net| {
        net.mock.edit_firewall(net.web, |state| {
            state.forwards.push(Forward {
                protocol: RuleProtocol::Tcp,
                port: 5432,
                source: None,
                to_address: Some("192.0.2.7".into()),
                to_port: 5432,
            })
        });
    };
    let cases: [Case; 4] = [
        ("a program", |net| listen(net, ""), Some("In use by “postgres”")),
        ("another forward", elsewhere, Some("In use by another port forward")),
        ("a program for this host only", |net| listen(net, "127.0.0.1"), None),
        ("nothing", |_| {}, None),
    ];
    for (name, prepare, error) in cases {
        let net = set_up().await;
        net.mock.edit_firewall(net.web, |state| state.forwards.clear());
        prepare(&net);
        let view = show(&net.app, net.web).await;
        let key = view.rows.iter().find(|row| row.via == "WireGuard").unwrap().key.clone();
        net.tunnels.act(net.web.to_string(), HostForwardAction::Reapply { key });
        turn().await;
        let form = net.form();
        assert_eq!(form.error.as_deref(), error, "{name}");
        assert_eq!(matches!(form.stage, TunnelStage::Confirm { .. }), error.is_none(), "{name}");
    }

    // The port is its own while the forward is there.
    let net = set_up().await;
    listen(&net, "");
    net.mock.edit_tunnels(net.web, |own| own.wireguard.up = false);
    reapply(&net).await;
}

#[tokio::test(start_paused = true)]
async fn a_tunnel_that_one_side_has_left_keeps_its_kind() {
    for (wireguard, on_entry) in [(true, true), (true, false), (false, true), (false, false)] {
        let net = net().await;
        net.choose_wireguard().await;
        if wireguard {
            net.mock.join_wireguard((net.web, "prod-web-01"), (net.db, "prod-db-01"), "203.0.113.31:41873");
        } else {
            joined(&net);
        }
        let (kept, gone) = if on_entry { (net.web, net.db) } else { (net.db, net.web) };
        net.mock.edit_tunnels(gone, |own| own.peers.clear());
        let old = net.side(kept).0.remove(0);
        let other = if wireguard { TunnelVia::Direct } else { TunnelVia::WireGuard };
        net.choose(net.db, None, 8080).await;
        net.edit([Via { via: other }]);
        let form = net.form();
        let vias: Vec<_> = form.vias.iter().map(|via| (via.text.as_str(), via.selected)).collect();
        let kind = if wireguard { "WireGuard" } else { "Direct TLS" };
        assert_eq!(vias, [(kind, true), ("Not encrypted", false)], "{on_entry}");
        assert_eq!(form.ways.len(), 3, "{kind} {on_entry}: the tunnel is set up again");
        net.start();
        net.settle().await;
        assert!(is_done(&net), "{kind} {on_entry}: {:?}", net.form().stage);
        let kinds = [net.web, net.db].map(|host| matches!(net.side(host).0[0].kind, TunnelKind::WireGuard { .. }));
        assert_eq!(kinds, [wireguard; 2], "{on_entry}");
        let now = net.side(kept).0.remove(0);
        assert_eq!((now.kind, &now.rules[0], now.rules.len()), (old.kind, &old.rules[0], 2), "{kind} {on_entry}");
    }
}

#[tokio::test(start_paused = true)]
async fn no_rule_is_turned_into_one_of_the_other_kind() {
    let differs = "prod-web-01 uses TCP, prod-db-01 uses WireGuard.";
    let mixed = async |more: bool| {
        let net = net().await;
        net.choose_wireguard().await;
        net.mock.join_wireguard((net.web, "prod-web-01"), (net.db, "prod-db-01"), "203.0.113.31:41873");
        let wire = net.side(net.db).0.remove(0).kind;
        for host in [net.web, net.db] {
            net.mock.edit_tunnels(host, |own| own.peers.clear());
        }
        net.mock.edit_firewall(net.web, |state| state.forwards.clear());
        joined(&net);
        net.mock.edit_tunnels(net.db, |own| {
            own.peers[0].kind = wire;
            let rule = TunnelRule {
                id: 2,
                ..own.peers[0].rules[0].clone()
            };
            own.peers[0].rules.extend(more.then_some(rule));
        });
        net
    };
    let net = mixed(false).await;
    net.choose(net.db, None, 8080).await;
    let form = net.form();
    let problems: Vec<_> = form.problems.iter().map(|problem| (problem.field, problem.text.as_str())).collect();
    assert_eq!(problems, [(TunnelField::Via, differs)]);
    assert_eq!(
        form.vias.iter().map(|via| via.text.as_str()).collect::<Vec<_>>(),
        ["Direct TLS", "Not encrypted"]
    );
    net.tunnels.next();
    assert_eq!(net.form().stage, TunnelStage::Form);
    net.tunnels.close();

    // The one that the target has of this forward is replaced, as the entry has it.
    reapply(&net).await;
    net.tunnels.start();
    net.settle().await;
    assert!(is_done(&net), "{:?}", net.form().stage);
    assert!(matches!(net.side(net.db).0[0].kind, TunnelKind::Direct { .. }));

    // A target that connects does so at the port of the entry's kind.
    let net = mixed(false).await;
    net.mock.edit_tunnels(net.web, |own| own.peers[0].dial = None);
    net.mock.edit_tunnels(net.db, |own| own.peers[0].dial = Some("203.0.113.24:41873".into()));
    reapply(&net).await;
    net.tunnels.start();
    net.settle().await;
    assert_eq!(net.side(net.db).0[0].dial.as_deref(), Some("203.0.113.24:31764"));

    let net = mixed(true).await;
    let view = show(&net.app, net.web).await;
    let key = view.rows.iter().find(|row| row.via == "Direct TLS").unwrap().key.clone();
    net.tunnels.act(net.web.to_string(), HostForwardAction::Reapply { key });
    seconds(3).await;
    assert_eq!(net.form().error.as_deref(), Some(differs));
}
