//! Which rules of a firewall and which side of a tunnel a run takes away: what is recorded as its own, and only while
//! that is still what was shown.
//!
//! The test of a deletion that was taken back lets one request before it go unanswered, so that the change is found
//! waiting when the firewall is read again. The firewall takes it back because the rule cannot be proven to be gone.

use super::list_tests::{joined, select, show};
use super::tests::{Net, is_done, net, plain, rule};
use super::*;
use crate::backend::Backend as _;
use crate::backend::mock::{MockBreak, MockTunnels, method};
use crate::manage::StepMark;
use crate::testing::{seconds, turn};
use rokan_core::collect::manage::{FirewallChange, FirewallEntry, FirewallKind, GuardedChange, LastKind, LastOutcome, ManageRequest, Rule, RuleProtocol};
use rokan_core::collect::tunnel::{ListenFault, Opening, PublicKey, RuleFault, RuleStatus, Side, Transport, TunnelKind, TunnelRule};
use rokan_core::ssh::ManageFault;

fn commented(port: u16, source: Option<&str>) -> FirewallEntry {
    let FirewallEntry::Rule { rule, listener, current, sole } = rule(port, source) else {
        unreachable!()
    };
    let rule = Rule {
        comment: Some("mine".into()),
        ..rule
    };
    FirewallEntry::Rule { rule, listener, current, sole }
}

pub(super) async fn ask(net: &Net) -> Option<TunnelBox> {
    let view = show(&net.app, net.web).await;
    net.tunnels.act(net.web.to_string(), view.rows[0].delete.clone().unwrap().action);
    let TunnelStage::Question { tunnel, .. } = net.form().stage else {
        panic!("{:?}", net.form().stage)
    };
    tunnel
}

pub(super) async fn reapply(net: &Net) {
    let view = show(&net.app, net.web).await;
    select(&net.app, &view.rows[0].key);
    let detail = net.tunnels.forwards(net.web.to_string()).detail.unwrap();
    net.tunnels.act(net.web.to_string(), detail.banner.unwrap().button.unwrap().action);
    turn().await;
    assert!(matches!(net.form().stage, TunnelStage::Confirm { .. }), "{:?}", net.form());
}

fn marks(net: &Net) -> Vec<StepMark> {
    let TunnelStage::Failed { steps, .. } = net.form().stage else {
        panic!("{:?}", net.form().stage)
    };
    steps.into_iter().map(|step| step.mark).collect()
}

fn has(net: &Net, host: Uuid, entry: FirewallEntry) -> bool {
    net.side(host).1.contains(&plain(entry).unwrap())
}

#[tokio::test(start_paused = true)]
async fn rules_that_were_there_before_stay() {
    let net = net().await;
    let management = Some("198.51.100.0/24");
    net.mock.edit_firewall(net.db, |state| {
        state.entries.extend([commented(28417, Some("203.0.113.24")), rule(28417, management)]);
    });
    net.mock.edit_firewall(net.web, |state| state.entries.push(commented(5432, None)));
    let before = net.sides();
    net.choose_db().await;
    net.start();
    net.settle().await;
    assert!(is_done(&net), "{:?}", net.form().stage);
    net.tunnels.close();
    let tunnel = ask(&net).await.unwrap();
    assert_eq!(
        tunnel.text,
        "No other forward uses this tunnel. The direct TLS service on both hosts is removed too."
    );
    net.tunnels.start();
    net.settle().await;
    assert_eq!((net.tunnels.form(), net.sides() == before), (None, true), "{:?}", net.writes());

    // Beside a rule that a setup added, those for other sources stay.
    let net = super::tests::net().await;
    joined(&net);
    net.mock.edit_firewall(net.db, |state| state.entries.push(rule(28417, management)));
    ask(&net).await;
    net.tunnels.start();
    net.settle().await;
    assert_eq!(net.tunnels.form(), None);
    assert!(has(&net, net.db, rule(28417, management)) && !has(&net, net.db, rule(28417, Some("203.0.113.24"))));
}

#[tokio::test(start_paused = true)]
async fn what_a_setup_opened_is_recorded_and_passed_on() {
    let net = net().await;
    net.mock.edit_tunnels(net.web, |own| own.egress = "10.0.0.5".parse().ok());
    net.choose_db().await;
    net.start();
    net.settle().await;
    let opened = |host: Uuid| net.mock.edit_tunnels(host, |own| own.peers.iter().map(|peer| peer.opened).collect::<Vec<_>>());
    assert_eq!((opened(net.db), opened(net.web)), (vec![Some(Opening { source: None })], vec![None]));
    assert!(net.side(net.web).0[0].rules[0].opened);
    net.tunnels.close();

    net.choose_from(net.nas, net.db, Some("127.0.0.1"), 5432).await;
    net.start();
    net.settle().await;
    assert!(is_done(&net), "{:?}", net.form().stage);
    assert_eq!(opened(net.db), [Some(Opening { source: None }); 2]);
    net.tunnels.close();
    ask(&net).await;
    net.tunnels.start();
    net.settle().await;
    assert!(has(&net, net.db, rule(28417, None)), "the other one still comes in");
    let view = show(&net.app, net.nas).await;
    net.tunnels.act(net.nas.to_string(), view.rows[0].delete.clone().unwrap().action);
    net.tunnels.start();
    net.settle().await;
    assert!(!has(&net, net.db, rule(28417, None)), "{:?}", net.writes());
}

fn beside_wireguard(net: &Net) {
    net.mock.join_wireguard((net.nas, "nas-home"), (net.db, "prod-db-01"), "203.0.113.31:41873");
    net.mock
        .edit_tunnels(net.db, |own| own.peers[0].opened = Some(Opening { source: shared_source() }));
}

fn shared_source() -> Option<std::net::IpAddr> {
    "203.0.113.24".parse().ok()
}

#[tokio::test(start_paused = true)]
async fn only_tunnels_of_one_kind_share_an_opening() {
    let udp = |port| Rule {
        protocol: Some(RuleProtocol::Udp),
        ..plain(rule(port, Some("203.0.113.24"))).unwrap()
    };
    let theirs = |net: &Net| {
        net.mock.edit_firewall(net.db, |state| {
            let FirewallEntry::Rule { listener, current, sole, .. } = rule(28417, None) else {
                unreachable!()
            };
            let rule = udp(28417);
            state.entries.push(FirewallEntry::Rule { rule, listener, current, sole });
        });
    };
    let opened = |net: &Net| net.mock.edit_tunnels(net.db, |own| own.peers.last().unwrap().opened);

    // A setup does not take the record of the other kind for its own.
    let net = net().await;
    beside_wireguard(&net);
    theirs(&net);
    net.choose_db().await;
    net.edit([TunnelChange::Transport { quic: true }]);
    net.start();
    net.settle().await;
    assert!(is_done(&net), "{:?}", net.form().stage);
    assert_eq!(opened(&net), None);

    // A deletion closes the port although a peer of the other kind has the same source.
    let net = super::tests::net().await;
    beside_wireguard(&net);
    net.choose_db().await;
    net.edit([TunnelChange::Transport { quic: true }]);
    net.start();
    net.settle().await;
    assert_eq!(opened(&net), Some(Opening { source: shared_source() }));
    assert!(net.side(net.db).1.contains(&udp(28417)));
    net.tunnels.close();
    ask(&net).await;
    net.tunnels.start();
    net.settle().await;
    assert_eq!(net.tunnels.form(), None);
    assert!(!net.side(net.db).1.contains(&udp(28417)), "{:?}", net.writes());
}

#[tokio::test(start_paused = true)]
async fn an_entry_of_the_other_host_with_the_same_number_stays() {
    let net = net().await;
    joined(&net);
    net.mock.edit_tunnels(net.db, |own| {
        own.peers[0].rules[0].side = Side::Entry { port: 9000, source: None };
        own.peers[0].rules[0].opened = true;
    });
    net.mock.edit_firewall(net.db, |state| state.entries.push(rule(9000, None)));
    let there = net.side(net.db);
    assert_eq!(ask(&net).await, None);
    net.tunnels.start();
    net.settle().await;
    assert_eq!((net.tunnels.form(), net.side(net.db)), (None, there));
    assert!(net.side(net.web).0[0].rules.is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_deletion_stops_where_something_else_is_by_now() {
    type Case = (&'static str, fn(&Net));
    let cases: [Case; 2] = [
        ("another forward on the port", |net| {
            net.mock.edit_tunnels(net.web, |own| {
                own.revision += 1;
                own.peers[0].rules[0].service.as_mut().unwrap().port = 8000;
            })
        }),
        ("another server", |net| {
            net.mock.edit_tunnels(net.web, |own| own.key = PublicKey::from_raw(&[9; 32]));
        }),
    ];
    for (name, change) in cases {
        let net = net().await;
        joined(&net);
        ask(&net).await;
        change(&net);
        let here = net.side(net.web);
        net.tunnels.start();
        net.settle().await;
        assert_eq!(net.side(net.web), here, "{name}: {:?}", net.writes());
        let (_, left, reason) = net.failure();
        assert_eq!(reason, "The state of the hosts has changed, so the operation was stopped.", "{name}");
        assert_eq!(
            left,
            ["Could not be deleted on prod-web-01: firewall rule 15432/TCP, tunnel to prod-db-01."],
            "{name}"
        );
        assert_eq!(marks(&net), [StepMark::Failed, StepMark::Complete], "{name}");
        assert_eq!(net.side(net.db).0, [], "{name}: the other side goes on");
    }
}

#[tokio::test(start_paused = true)]
async fn a_reapplication_does_not_write_over_a_later_change() {
    type Case = (&'static str, fn(&mut rokan_core::collect::tunnel::TunnelPeer));
    let cases: [Case; 2] = [
        ("rule", |peer| peer.rules[0].side = Side::Exit { address: None, port: 9000 }),
        ("settings", |peer| peer.name = "renamed".into()),
    ];
    for (name, change) in cases {
        let net = net().await;
        joined(&net);
        net.mock
            .edit_tunnels(net.db, |own| own.peers[0].rules[0].side = Side::Exit { address: None, port: 8000 });
        reapply(&net).await;
        net.mock.edit_tunnels(net.db, |own| {
            own.revision += 1;
            change(&mut own.peers[0]);
        });
        net.tunnels.start();
        net.settle().await;
        assert_eq!(net.failure().2, "The state of the hosts has changed, so the operation was stopped.", "{name}");
        assert_eq!(net.writes(), [] as [&str; 0], "{name}");
    }

    // What does not belong to the forward may have changed.
    let net = net().await;
    joined(&net);
    net.mock
        .edit_tunnels(net.db, |own| own.peers[0].rules[0].side = Side::Exit { address: None, port: 8000 });
    reapply(&net).await;
    net.mock.edit_tunnels(net.db, |own| {
        own.revision += 1;
        let rule = own.peers[0].rules[0].clone();
        own.peers[0].rules.push(TunnelRule { id: 7, ..rule });
    });
    net.tunnels.start();
    net.settle().await;
    assert!(is_done(&net), "{:?}", net.form().stage);
    assert_eq!(net.side(net.db).0[0].rules.len(), 2);
}

#[tokio::test(start_paused = true)]
async fn an_exit_that_was_there_is_not_undone() {
    let net = net().await;
    joined(&net);
    net.mock
        .edit_tunnels(net.web, |own| own.peers[0].kind = TunnelKind::Direct { transport: Transport::Quic });
    let exit = net.side(net.db).0[0].rules.clone();
    reapply(&net).await;
    net.mock.edit_tunnels(net.db, |own| own.closed = true);
    net.tunnels.start();
    seconds(10).await;
    net.mock.edit_tunnels(net.db, |own| {
        own.revision += 1;
        own.peers[0].name = "renamed".into();
    });
    net.tunnels.cancel();
    net.settle().await;
    assert_eq!(net.side(net.db).0[0].rules, exit, "{:?}", net.writes());
}

#[tokio::test(start_paused = true)]
async fn a_deletion_that_was_taken_back_is_no_success() {
    for at in 0..4 {
        let net = net().await;
        joined(&net);
        ask(&net).await;
        net.app.manage().unwatch();
        turn().await;
        net.mock.set_reachable(net.web, vec![false; 8]);
        net.mock.break_agents(at, MockBreak::Lost(ManageFault::Timeout));
        net.tunnels.start();
        net.settle().await;
        assert!(matches!(net.form().stage, TunnelStage::Failed { .. }), "{at}: {:?}", net.writes());
        assert_eq!(marks(&net), [StepMark::Failed, StepMark::Complete], "{at}");
        assert!(has(&net, net.web, rule(15432, None)), "{at}");
        assert_eq!((net.side(net.web).0.len(), net.side(net.db).0.len()), (1, 0), "{at}");
        let unknown = net.failure().1 == ["It could not be confirmed whether the settings on prod-web-01 were deleted."];
        assert_eq!(unknown, at < 2, "{at}: {:?}", net.failure().1);
    }
}

#[tokio::test(start_paused = true)]
async fn the_opening_of_other_settings_goes_too() {
    for again in [true, false] {
        let net = net().await;
        joined(&net);
        net.mock
            .edit_tunnels(net.web, |own| own.peers[0].kind = TunnelKind::Direct { transport: Transport::Quic });
        let old = || rule(28417, Some("203.0.113.24"));
        if again {
            reapply(&net).await;
            net.tunnels.start();
            net.settle().await;
            assert!(is_done(&net), "{:?}", net.form().stage);
            assert_eq!(net.side(net.db).1.len(), 2, "{:?}", net.side(net.db).1);
            net.tunnels.close();
        }
        assert_eq!(has(&net, net.db, old()), !again);
        ask(&net).await;
        net.tunnels.start();
        net.settle().await;
        assert_eq!(net.tunnels.form(), None);
        assert_eq!((net.side(net.db).0.len(), net.side(net.db).1.len()), (0, 1), "{again}: {:?}", net.writes());
    }
}

#[tokio::test(start_paused = true)]
async fn the_port_of_the_tunnel_is_never_opened_for_another_program() {
    let net = net().await;
    net.choose_db().await;
    net.mock.edit_tunnels(net.db, |own| own.listen.tcp = Some(ListenFault::PortInUse));
    net.start();
    net.settle().await;
    assert!(!net.writes().iter().any(|line| line.contains(" opens ")), "{:?}", net.writes());
    assert_eq!(net.failure().2, "28417/TCP on prod-db-01 is in use by another program.");
}

#[tokio::test(start_paused = true)]
async fn a_saved_host_with_another_key_is_not_the_other_end() {
    let net = net().await;
    joined(&net);
    net.mock.edit_tunnels(net.db, |own| {
        own.key = PublicKey::from_raw(&[9; 32]);
        own.peers.clear();
    });
    let view = show(&net.app, net.web).await;
    seconds(8).await;
    select(&net.app, &view.rows[0].key);
    let view = net.tunnels.forwards(net.web.to_string());
    assert_eq!((view.rows[0].dot, view.banners.len()), (Some(TunnelDot::Connecting), 0), "{view:?}");
    let there = net.side(net.db);
    ask(&net).await;
    assert_eq!(net.form().title, "Delete only the part on prod-web-01?");
    net.tunnels.start();
    net.settle().await;
    assert_eq!((net.tunnels.form(), net.side(net.db)), (None, there));

    // The one that was asked for is not the one that answers.
    let net = super::tests::net().await;
    joined(&net);
    net.mock
        .edit_tunnels(net.db, |own| own.peers[0].rules[0].side = Side::Exit { address: None, port: 8000 });
    let view = show(&net.app, net.web).await;
    select(&net.app, &view.rows[0].key);
    let detail = net.tunnels.forwards(net.web.to_string()).detail.unwrap();
    let other = PublicKey::from_raw(&[9; 32]).unwrap();
    net.mock.edit_tunnels(net.db, |own| own.key = Some(other.clone()));
    net.mock.edit_tunnels(net.web, |own| {
        let mut peer = own.peers[0].clone();
        peer.key = other;
        own.peers.push(peer);
    });
    net.tunnels.act(net.web.to_string(), detail.banner.unwrap().button.unwrap().action);
    turn().await;
    let form = net.form();
    assert_eq!(
        (form.stage, form.error.as_deref()),
        (TunnelStage::Reading, Some("The state of the hosts has changed, so the operation was stopped."))
    );
}

#[tokio::test(start_paused = true)]
async fn a_deletion_with_something_to_say_stays() {
    let net = net().await;
    joined(&net);
    ask(&net).await;
    net.mock.edit_firewall(net.web, |state| state.entries.truncate(1));
    let change = GuardedChange::Firewall {
        change: FirewallChange::Add {
            rule: plain(rule(15432, None)).unwrap(),
            first: false,
        },
    };
    let begin = ManageRequest::GuardedApply {
        change: change.clone(),
        link: None,
        force: false,
    };
    let (line, _) = net.app.monitor().management(net.web).unwrap();
    net.mock.manage(net.web, line, begin, None).await.unwrap();
    net.mock.edit_firewall(net.web, |state| {
        state.last = Some(LastOutcome {
            id: "old".into(),
            at: 0,
            change,
            kind: LastKind::RevertFailed { message: "x".into() },
        });
    });
    net.tunnels.start();
    net.settle().await;
    let TunnelStage::Failed { steps, failure, left } = net.form().stage else {
        panic!("{:?}", net.form().stage)
    };
    assert_eq!(
        left,
        ["The change to the firewall of prod-web-01 was reverted, and with it other changes made meanwhile."]
    );
    assert!(steps.iter().all(|step| step.mark == StepMark::Complete), "{steps:?}");
    assert_eq!((failure.title.as_str(), net.form().next), ("The port forward was deleted.", None));
}

#[tokio::test(start_paused = true)]
async fn a_port_that_someone_else_opened_meanwhile_is_theirs() {
    let net = net().await;
    net.choose_db().await;
    // Reading takes eight requests, the next one is the look before the exit is written.
    let gate = net.mock.gate(method::MANAGE, net.asked() + 9);
    net.start();
    gate.entered().await;
    net.mock.edit_firewall(net.db, |state| state.entries.push(rule(28417, Some("203.0.113.24"))));
    gate.release();
    net.settle().await;
    assert_eq!(net.failure().2, "The state of the hosts has changed, so the operation was stopped.");
    assert!(has(&net, net.db, rule(28417, Some("203.0.113.24"))));
    assert_eq!(net.side(net.db).0, []);
}

#[tokio::test(start_paused = true)]
async fn a_reapplication_looks_at_the_entry_too() {
    type Case = (&'static str, fn(&mut MockTunnels), &'static str);
    let fault = |own: &mut MockTunnels| {
        let status = RuleStatus {
            id: 1,
            active: 0,
            refused: 0,
            received: 0,
            sent: 0,
            fault: Some(RuleFault::PortInUse),
        };
        own.traffic.insert(1, status);
    };
    let cases: [Case; 2] = [
        (
            "gone",
            |own| own.peers[0].rules.clear(),
            "The state of the hosts has changed, so the operation was stopped.",
        ),
        ("in use", fault, "15432/TCP on prod-web-01 is in use by another program."),
    ];
    for (name, change, reason) in cases {
        let net = net().await;
        joined(&net);
        net.mock.edit_tunnels(net.db, |own| own.peers[0].rules.clear());
        reapply(&net).await;
        net.mock.edit_tunnels(net.db, |own| own.closed = true);
        net.tunnels.start();
        seconds(10).await;
        net.mock.edit_tunnels(net.web, |own| {
            own.revision += 1;
            change(own);
        });
        net.mock.edit_tunnels(net.db, |own| own.closed = false);
        net.settle().await;
        assert_eq!(net.failure().2, reason, "{name}");
        assert_eq!(net.side(net.db).0[0].rules, [], "{name}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_rule_that_someone_has_labelled_is_theirs() {
    type Case = (&'static str, fn(&mut Rule));
    let cases: [Case; 2] = [
        ("comment", |rule| rule.comment = Some("mine".into())),
        ("label", |rule| rule.label = Some("postgresql".into())),
    ];
    for (name, change) in cases {
        let mut theirs = plain(rule(15432, None)).unwrap();
        change(&mut theirs);
        let net = net().await;
        joined(&net);
        ask(&net).await;
        net.mock.edit_firewall(net.web, |state| {
            state.entries.retain(|entry| plain(entry.clone()) != plain(rule(15432, None)));
            let FirewallEntry::Rule { listener, current, sole, .. } = rule(15432, None) else {
                unreachable!()
            };
            let rule = theirs.clone();
            state.entries.push(FirewallEntry::Rule { rule, listener, current, sole });
        });
        net.tunnels.start();
        net.settle().await;
        assert_eq!(net.tunnels.form(), None, "{name}");
        assert!(net.side(net.web).1.contains(&theirs), "{name}: {:?}", net.writes());
        assert_eq!(net.side(net.web).0, [], "{name}");
    }

    // A change that still waits for its confirmation is not taken back either.
    let net = net().await;
    joined(&net);
    ask(&net).await;
    net.app.manage().unwatch();
    turn().await;
    net.mock.edit_firewall(net.web, |state| state.entries.truncate(1));
    let mut theirs = plain(rule(15432, None)).unwrap();
    theirs.comment = Some("mine".into());
    let change = GuardedChange::Firewall {
        change: FirewallChange::Add { rule: theirs, first: false },
    };
    let begin = ManageRequest::GuardedApply {
        change,
        link: None,
        force: false,
    };
    let (line, _) = net.app.monitor().management(net.web).unwrap();
    net.mock.manage(net.web, line, begin, None).await.unwrap();
    net.tunnels.start();
    net.settle().await;
    assert!(net.side(net.web).2, "it still waits: {:?}", net.writes());
}

#[tokio::test(start_paused = true)]
async fn a_rule_that_a_stopped_firewall_does_not_list_is_named() {
    let net = net().await;
    joined(&net);
    net.mock.edit_firewall(net.web, |state| {
        (state.kind, state.enabled) = (Some(FirewallKind::Firewalld), false);
        state.entries.clear();
    });
    ask(&net).await;
    net.tunnels.start();
    net.settle().await;
    let TunnelStage::Failed { left, failure, .. } = net.form().stage else {
        panic!("{:?}", net.form().stage)
    };
    assert_eq!(
        left,
        ["The firewall on prod-web-01 is not running. The rule that allows 15432/TCP remains and takes effect again once the firewall runs."]
    );
    assert_eq!(failure.title, "The port forward was deleted.");
    assert_eq!((net.side(net.web).0, net.side(net.db).0), (vec![], vec![]));
}

#[tokio::test(start_paused = true)]
async fn a_tunnel_that_has_to_stay_is_named() {
    let net = net().await;
    joined(&net);
    ask(&net).await;
    net.mock.edit_tunnels(net.db, |own| {
        own.revision += 1;
        let rule = own.peers[0].rules[0].clone();
        own.peers[0].rules.push(TunnelRule { id: 7, ..rule });
    });
    net.tunnels.start();
    net.settle().await;
    let TunnelStage::Failed { left, failure, .. } = net.form().stage else {
        panic!("{:?}", net.form().stage)
    };
    assert_eq!(left, ["Could not be deleted on prod-db-01: tunnel to prod-web-01."]);
    assert_eq!(failure.title, "The port forward was deleted.");
    assert_eq!(net.side(net.db).0[0].rules.len(), 1);
}

#[tokio::test(start_paused = true)]
async fn the_opening_of_other_settings_stays_until_the_end() {
    let net = net().await;
    joined(&net);
    let old = Rule {
        protocol: Some(RuleProtocol::Udp),
        ..plain(rule(28417, Some("203.0.113.24"))).unwrap()
    };
    net.mock
        .edit_tunnels(net.db, |own| own.peers[0].kind = TunnelKind::Direct { transport: Transport::Quic });
    net.mock.edit_firewall(net.db, |state| {
        for entry in &mut state.entries {
            if let FirewallEntry::Rule { rule, .. } = entry
                && rule.ports[0].from == 28417
            {
                *rule = old.clone();
            }
        }
    });
    let before = net.side(net.db);
    assert!(before.1.contains(&old));
    net.choose_db().await;
    net.mock.edit_tunnels(net.db, |own| own.closed = true);
    net.start();
    seconds(10).await;
    net.mock.edit_tunnels(net.db, |own| own.closed = false);
    net.mock.edit_tunnels(net.web, |own| {
        let status = RuleStatus {
            id: 2,
            active: 0,
            refused: 0,
            received: 0,
            sent: 0,
            fault: Some(RuleFault::PortInUse),
        };
        own.traffic.insert(2, status);
    });
    net.settle().await;
    assert_eq!(net.failure().2, "5432/TCP on prod-web-01 is in use by another program.");
    assert_eq!(net.side(net.db), before, "{:?}", net.writes());
}
