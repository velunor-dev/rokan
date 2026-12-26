//! What goes wrong while a forward is set up, on the servers of `Net`.

use super::list_tests::leave;
use super::tests::{Net, is_done, net, rule};
use super::*;
use crate::backend::Installed;
use crate::backend::mock::{MockAgent, MockBreak, method, mock_listener, mock_ufw};
use crate::testing::{add_with_route, agent, seconds, turn};
use TunnelChange::*;
use rokan_core::collect::manage::{FirewallChange, FirewallEntry, FirewallState, GuardedChange, ManageError, PendingChange, Rule, RuleAction};
use rokan_core::collect::tunnel::{ListenFault, RuleFault, RuleStatus, Side, TunnelRule};
use rokan_core::connections::AuthRef;
use rokan_core::ssh::ManageFault;
use std::time::Duration;

const TAKEN: &str = "5432/TCP on prod-web-01 is in use by another program.";
const LISTEN: &str = "28417/TCP on prod-db-01 is in use by another program.";

async fn waiting() -> Net {
    let net = net().await;
    net.choose_db().await;
    net.mock.edit_tunnels(net.db, |own| own.closed = true);
    net.start();
    seconds(10).await;
    net
}

fn deny(port: u16) -> FirewallEntry {
    let FirewallEntry::Rule { rule, .. } = rule(port, None) else { unreachable!() };
    FirewallEntry::Rule {
        rule: Rule {
            action: RuleAction::Deny,
            ..rule
        },
        listener: None,
        current: false,
        sole: false,
    }
}

#[tokio::test(start_paused = true)]
async fn a_port_that_is_taken_is_not_opened() {
    type Case = (&'static str, fn(&Net), &'static str, usize);
    let cases: [Case; 3] = [
        (
            "the port of the entry",
            |net| {
                let fault = RuleStatus {
                    id: 1,
                    active: 0,
                    refused: 0,
                    received: 0,
                    sent: 0,
                    fault: Some(RuleFault::PortInUse),
                };
                net.mock.edit_tunnels(net.web, |own| own.traffic.insert(1, fault));
            },
            TAKEN,
            5,
        ),
        (
            "the port of the tunnel",
            |net| net.mock.edit_tunnels(net.db, |own| own.listen.tcp = Some(ListenFault::PortInUse)),
            LISTEN,
            1,
        ),
        (
            "a port that cannot be used",
            |net| net.mock.edit_tunnels(net.db, |own| own.listen.tcp = Some(ListenFault::Failed)),
            "prod-db-01 cannot listen on 28417/TCP.",
            1,
        ),
    ];
    for (name, prepare, reason, writes) in cases {
        let net = net().await;
        let before = net.sides();
        net.choose_db().await;
        prepare(&net);
        net.start();
        net.settle().await;
        assert_eq!(net.failure().2, reason, "{name}");
        assert_eq!(net.sides(), before, "{name}");
        assert!(!net.writes()[..writes].contains(&"web opens 5432/tcp".to_owned()), "{name}: {:?}", net.writes());
        assert!(
            net.writes()[writes].contains("forgets") || net.writes()[writes].contains("drops"),
            "{:?}",
            net.writes()
        );
    }
    let net = waiting().await;
    net.mock.edit_tunnels(net.db, |own| own.listen.tcp = Some(ListenFault::PortInUse));
    net.settle().await;
    assert_eq!(net.failure().2, LISTEN);
}

#[tokio::test(start_paused = true)]
async fn a_fault_over_the_other_transport_does_not_matter() {
    let net = net().await;
    net.choose_db().await;
    net.mock.edit_tunnels(net.db, |own| own.listen.quic = Some(ListenFault::PortInUse));
    net.start();
    net.settle().await;
    assert!(is_done(&net), "{:?}", net.form().stage);
}

#[tokio::test(start_paused = true)]
async fn the_wait_looks_at_both_hosts() {
    let net = waiting().await;
    leave(&net, net.db);
    seconds(40).await;
    net.settle().await;
    assert_eq!(
        net.failure().2,
        "The connection to prod-db-01 was lost and did not come back within 30 seconds."
    );

    let net = waiting().await;
    net.mock.edit_tunnels(net.db, |own| {
        own.revision += 1;
        own.peers[0].rules.clear();
        own.closed = false;
    });
    net.settle().await;
    assert_eq!(net.failure().2, "The state of the hosts has changed, so the operation was stopped.");
}

#[tokio::test(start_paused = true)]
async fn only_what_was_confirmed_is_opened() {
    let net = net().await;
    net.choose_db().await;
    net.mock.edit_firewall(net.web, |state| state.enabled = false);
    net.choose_db().await;
    net.tunnels.next();
    net.mock.edit_firewall(net.web, |state| state.enabled = true);
    net.tunnels.start();
    net.settle().await;
    assert_eq!(net.failure().2, "The state of the hosts has changed, so the operation was stopped.");
    assert_eq!(net.writes(), [] as [&str; 0]);

    let net = super::tests::net().await;
    net.mock.edit_firewall(net.web, |state| state.enabled = false);
    net.choose_db().await;
    net.mock.edit_tunnels(net.db, |own| own.closed = true);
    net.start();
    seconds(10).await;
    net.mock.edit_firewall(net.web, |state| state.enabled = true);
    net.mock.edit_tunnels(net.db, |own| own.closed = false);
    net.settle().await;
    assert!(is_done(&net));
    assert!(!net.writes().iter().any(|line| line.starts_with("web opens")), "{:?}", net.writes());
}

#[tokio::test(start_paused = true)]
async fn a_rule_that_refuses_the_port_is_named() {
    let net = net().await;
    net.mock.edit_firewall(net.web, |state| state.entries.push(deny(5432)));
    net.choose_db().await;
    let form = net.form();
    assert_eq!((form.problems[0].field, form.can_continue), (TunnelField::Port, false));
    let text = &form.problems[0].text;
    assert!(text.starts_with("A firewall rule refuses 5432/TCP: "), "{text}");

    let net = super::tests::net().await;
    net.mock.edit_firewall(net.db, |state| state.entries.push(deny(28417)));
    net.choose_db().await;
    net.start();
    net.settle().await;
    assert!(net.failure().2.starts_with("A firewall rule refuses 28417/TCP: "), "{}", net.failure().2);
    assert_eq!(net.writes(), [] as [&str; 0]);
}

#[tokio::test(start_paused = true)]
async fn a_change_of_another_computer_is_neither_confirmed_nor_reverted() {
    let net = waiting().await;
    let FirewallEntry::Rule { rule, .. } = rule(28417, Some("198.51.100.77")) else {
        unreachable!()
    };
    let theirs = PendingChange {
        id: "theirs".into(),
        change: GuardedChange::Firewall {
            change: FirewallChange::Delete { rule },
        },
        seconds: 60,
    };
    let confirmed = |net: &Net| net.writes().iter().filter(|line| *line == "db confirms" || *line == "db reverts").count();
    let before = confirmed(&net);
    net.mock.edit_firewall(net.db, |state| state.pending = Some(theirs));
    net.tunnels.cancel();
    net.settle().await;
    assert_eq!(confirmed(&net), before);
    assert_eq!(
        net.failure().1,
        ["prod-db-01 could not be restored and still has: firewall rule 28417/TCP, tunnel to prod-web-01."]
    );
}

#[tokio::test(start_paused = true)]
async fn a_confirmation_that_meets_another_change_is_sent_again() {
    let net = net().await;
    net.choose_db().await;
    net.start();
    // Reading takes eight requests, the tunnel two, the look at the firewall and the change one each.
    net.mock.break_agents(12, MockBreak::Refused(ManageError::Busy));
    while !net.writes().contains(&"db confirms".to_owned()) {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(net.app.monitor().pending_firewall(net.db).is_some(), "it still waits");
    net.settle().await;
    assert!(is_done(&net), "{:?}", net.form().stage);
    assert_eq!(net.writes()[1..4], ["db opens 28417/tcp from 203.0.113.24", "db confirms", "db confirms"]);
}

#[tokio::test(start_paused = true)]
async fn what_others_use_by_now_is_named_as_left() {
    let net = waiting().await;
    net.mock.edit_tunnels(net.db, |own| {
        own.revision += 1;
        let theirs = TunnelRule {
            id: 7,
            side: Side::Exit { address: None, port: 80 },
            ..own.peers[0].rules[0].clone()
        };
        own.peers[0].rules.push(theirs);
    });
    net.tunnels.cancel();
    net.settle().await;
    assert_eq!(
        net.failure().1,
        ["prod-db-01 still has: firewall rule 28417/TCP, tunnel to prod-web-01. Other settings use this."]
    );
}

#[tokio::test(start_paused = true)]
async fn what_was_left_is_named_until_a_setup_succeeds() {
    let net = waiting().await;
    leave(&net, net.db);
    turn().await;
    net.tunnels.cancel();
    net.settle().await;
    let left = ["It could not be confirmed whether prod-db-01 was restored."];
    assert_eq!(net.failure().1, left);
    net.tunnels.retry();
    if matches!(net.form().stage, TunnelStage::Confirm { .. }) {
        net.tunnels.start();
    }
    net.settle().await;
    assert_eq!(net.failure().1, left);
}

#[tokio::test(start_paused = true)]
async fn a_reason_names_its_host() {
    for (broken, reason) in [
        (MockBreak::Refused(ManageError::Timeout), "The operation on prod-db-01 timed out."),
        (
            MockBreak::Unanswered(ManageFault::Unavailable),
            "The management connection to prod-db-01 is unavailable.",
        ),
        (
            MockBreak::Refused(ManageError::Failed { message: "x".into() }),
            "The tunnel on prod-db-01 could not be changed.",
        ),
        (
            MockBreak::Refused(ManageError::Listen {
                port: 41873,
                fault: ListenFault::PortInUse,
            }),
            "41873/UDP on prod-db-01 is in use by another program.",
        ),
    ] {
        let net = net().await;
        net.choose_db().await;
        net.start();
        net.mock.break_agents(4, broken);
        net.settle().await;
        assert_eq!(net.failure().2, reason);
    }
}

#[tokio::test(start_paused = true)]
async fn without_a_firewall_the_other_host_is_read_at_once() {
    let net = net().await;
    net.mock.set_firewall(net.web, Some(FirewallState::default()));
    net.tunnels.open(net.web.to_string());
    turn().await;
    assert_eq!(net.form().target, TunnelTarget::Host);
    net.edit([Host {
        connection: net.db.to_string(),
    }]);
    seconds(2).await;
    assert_eq!(net.form().services.len(), 2, "{:?}", net.form());
}

#[tokio::test(start_paused = true)]
async fn a_reading_that_failed_can_be_repeated_on_its_side() {
    for (broken, passes) in [
        (MockBreak::Unanswered(ManageFault::Timeout), true),
        (MockBreak::Unanswered(ManageFault::Unavailable), true),
        (MockBreak::Refused(ManageError::Timeout), true),
        (MockBreak::Refused(ManageError::Failed { message: "x".into() }), false),
    ] {
        let net = net().await;
        net.tunnels.open(net.web.to_string());
        turn().await;
        net.edit([Target { target: TunnelTarget::Host }]);
        turn().await;
        net.edit([Host {
            connection: net.db.to_string(),
        }]);
        net.mock.break_agents(0, broken);
        seconds(3).await;
        let form = net.form();
        assert_eq!(
            (form.error.is_none(), form.missing.is_some(), form.can_continue),
            (passes, passes, false),
            "{form:?}"
        );
        if let Some(missing) = form.missing {
            let named = [(net.web, "prod-web-01"), (net.db, "prod-db-01")]
                .into_iter()
                .find(|(_, name)| missing.text.contains(name));
            assert_eq!((missing.connection, missing.action), (named.unwrap().0.to_string(), Some(TunnelAction::Retry)));
            net.tunnels.retry();
            seconds(3).await;
            assert_eq!((net.form().missing, net.form().services.len()), (None, 2));
        }
    }
}

#[tokio::test(start_paused = true)]
async fn the_agent_is_looked_for_again() {
    let net = net().await;
    net.app.monitor().set_enabled(false).await.unwrap();
    let failing = MockAgent {
        probe: Err(crate::backend::AgentFault::Other),
        ..agent(Installed::Running)
    };
    net.mock.set_agent(net.db, failing);
    leave(&net, net.db);
    seconds(2).await;
    net.connect(3, &[net.web, net.db]).await;
    seconds(120).await;
    net.choose_db().await;
    seconds(60).await;
    let missing = net.form().missing.unwrap();
    assert_eq!(missing.action, Some(TunnelAction::Retry), "{missing:?}");
    net.mock.set_agent(net.db, agent(Installed::Running));
    net.tunnels.retry();
    seconds(8).await;
    assert_eq!((net.form().missing, net.form().services.len()), (None, 2));
}

#[tokio::test(start_paused = true)]
async fn an_agent_that_does_not_know_the_request_is_looked_at_once() {
    let net = net().await;
    let probes = || net.mock.calls().iter().filter(|call| call.starts_with(method::AGENT_PROBE)).count();
    let before = probes();
    net.tunnels.open(net.web.to_string());
    for _ in 0..3 {
        net.mock.break_agents(0, MockBreak::Unanswered(ManageFault::Invalid));
        net.edit([
            Target { target: TunnelTarget::Host },
            Host {
                connection: net.nas.to_string(),
            },
            Host {
                connection: net.db.to_string(),
            },
        ]);
        seconds(8).await;
        net.tunnels.retry();
        seconds(8).await;
    }
    assert_eq!(probes() - before, 1);
}

#[tokio::test(start_paused = true)]
async fn a_service_beside_an_entry_and_a_name_nobody_can_resolve() {
    let net = net().await;
    net.mock.join_tunnels((net.db, "prod-db-01"), (net.nas, "nas-home"), "192.168.1.20:27106");
    net.mock.edit_tunnels(net.db, |own| own.listeners.push(mock_listener(true, "", 15432, "game")));
    net.choose_db().await;
    net.edit([Protocol { udp: true }]);
    let names: Vec<_> = net.form().services.into_iter().map(|row| row.name).collect();
    assert_eq!(names, ["game"]);

    let odd = add_with_route(&net.mock, "odd", "bücher.example", vec![AuthRef::Agent], vec![]).await.id;
    net.app.hosts().reload().await.unwrap();
    net.mock.set_agent(odd, agent(Installed::Running));
    net.mock.set_firewall(odd, Some(mock_ufw()));
    net.mock.edit_tunnels(odd, |own| own.listeners = vec![mock_listener(false, "", 5000, "app")]);
    net.connect(2, &[net.web, odd]).await;
    net.choose(odd, None, 5000).await;
    let form = net.form();
    assert_eq!((form.missing, form.error), (None, None));
    assert_eq!(form.ways[0].text, "Automatic: odd connects to prod-web-01");
    assert_eq!(form.way_note.as_deref(), Some("prod-web-01 cannot resolve the address of odd"));
}

#[tokio::test(start_paused = true)]
async fn a_source_is_named_only_if_it_is_known() {
    let net = net().await;
    net.mock.edit_tunnels(net.db, |own| own.listeners.push(mock_listener(false, "", 8080, "node")));
    net.mock.edit_tunnels(net.web, |own| own.egress = "10.0.0.5".parse().ok());
    net.choose(net.db, None, 8080).await;
    net.edit([Via { via: TunnelVia::Plain }]);
    let note = net.form().note.unwrap();
    assert!(note.ends_with("has to allow 8080/TCP."), "{note}");
}

#[tokio::test(start_paused = true)]
async fn an_answer_that_comes_late_finds_no_place() {
    let net = net().await;
    net.tunnels.open(net.web.to_string());
    net.edit([
        Target { target: TunnelTarget::Host },
        Host {
            connection: net.nas.to_string(),
        },
    ]);
    turn().await;
    let slot = |net: &Net| {
        let state = net.tunnels.inner.lock();
        let open = state.open.as_ref().unwrap();
        (open.serial, form::TARGET, open.slots[form::TARGET].serial)
    };
    let old = slot(&net);
    net.edit([Host {
        connection: net.db.to_string(),
    }]);
    turn().await;
    assert_ne!(slot(&net), old);
    let before = net.form();
    net.tunnels.inner.answered(old, net.nas, Err(state::Halt::Changed));
    assert_eq!(net.form(), before);
}

#[tokio::test(start_paused = true)]
async fn the_same_rule_of_another_computer_is_not_taken_for_ours() {
    let net = net().await;
    net.mock.join_tunnels((net.web, "prod-web-01"), (net.db, "prod-db-01"), "203.0.113.31:28417");
    net.choose_db().await;
    // Reading takes eight requests, the next one is the look before the exit is written.
    let gate = net.mock.gate(method::MANAGE, net.asked() + 9);
    net.start();
    gate.entered().await;
    net.mock.edit_tunnels(net.db, |own| {
        own.revision += 1;
        let rule = own.peers[0].rules[0].clone();
        own.peers[0].rules.push(TunnelRule { id: 2, ..rule });
    });
    let there = net.side(net.db).0;
    gate.release();
    net.settle().await;
    assert_eq!(net.failure().2, "The state of the hosts has changed, so the operation was stopped.");
    assert_eq!((net.side(net.db).0, net.writes()), (there, vec![]));
}
