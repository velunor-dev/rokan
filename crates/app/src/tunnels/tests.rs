//! `web`, `db` and `nas` share the network of the mock, with a running agent and ufw. `web` and `db` have public
//! addresses, `nas` has none. The forward under test leads from port 5432 of `web` to the database of `db`, or from
//! `web` to the service of `nas`, which then has to connect.
//!
//! A `HostState` is the tunnels, the rules of the firewall, whether a change of it waits, its forwards and whether
//! `rokan0` is up.

use super::*;
use crate::activity::ActivityKind;
use crate::app::App;
use crate::backend::mock::{MockAgent, MockBackend, MockBreak, MockScenario, MockTunnelScene, method, mock_listener, mock_ufw};
use crate::backend::{AgentInfo, Backend as _, Installed};
use crate::manage::{ManageSection, StepMark};
use crate::monitor::Watched;
use crate::testing::{Recorder, add_with_route, agent, make, seconds, turn};
use crate::tray::QuitStep;
use TunnelChange::*;
use rokan_core::collect::manage::{
    FirewallChange, FirewallEntry, FirewallState, Forward, GuardedChange, ManageError, ManageRequest, PortRange, Rule, RuleProtocol,
};
use rokan_core::collect::tunnel::{ListenFault, Side, TunnelPeer, WireGuardSupport};
use rokan_core::connections::AuthRef;
use rokan_core::ssh::{AgentArch, AgentSystem, AgentTarget, Line, ManageFault};
use std::net::IpAddr;

pub(super) struct Net {
    pub(super) app: Arc<App>,
    pub(super) mock: Arc<MockBackend>,
    pub(super) rec: Arc<Recorder>,
    pub(super) tunnels: Arc<Tunnels>,
    pub(super) web: Uuid,
    pub(super) db: Uuid,
    pub(super) nas: Uuid,
}

pub(super) type HostState = (Vec<TunnelPeer>, Vec<Rule>, bool, Vec<Forward>, bool);

pub(super) async fn net() -> Net {
    let (app, mock, rec) = make(MockScenario::FirstRun).await;
    let save = async |name, address| add_with_route(&mock, name, address, vec![AuthRef::Agent], vec![]).await.id;
    let net = Net {
        web: save("prod-web-01", "203.0.113.24").await,
        db: save("prod-db-01", "203.0.113.31").await,
        nas: save("nas-home", "192.168.1.20").await,
        tunnels: app.tunnels(),
        app,
        mock,
        rec,
    };
    net.app.hosts().reload().await.unwrap();
    for (host, port, egress, service) in [
        (net.web, 31764, "203.0.113.24", mock_listener(false, "", 80, "nginx")),
        (net.db, 28417, "203.0.113.31", mock_listener(false, "127.0.0.1", 5432, "postgres")),
        (net.nas, 27106, "192.168.1.20", mock_listener(false, "", 5000, "synology")),
    ] {
        net.mock.set_agent(host, agent(Installed::Running));
        net.mock.set_firewall(host, Some(mock_ufw()));
        net.mock.edit_tunnels(host, |own| {
            (own.port, own.egress) = (port, egress.parse().ok());
            own.listeners = vec![mock_listener(false, "", 22, "sshd"), service];
        });
    }
    net.connect(1, &[net.web, net.db, net.nas]).await;
    net
}

impl Net {
    pub(super) async fn connect(&self, seq: u64, hosts: &[Uuid]) {
        let line = |i: usize| Line(seq * 100 + i as u64);
        let hosts = hosts.iter().enumerate().map(|(i, &id)| (id, Watched { token: seq, line: line(i) }));
        self.app.monitor().sessions(seq, hosts.collect());
        seconds(8).await;
    }

    pub(super) fn edit(&self, changes: impl IntoIterator<Item = TunnelChange>) {
        changes.into_iter().for_each(|change| self.tunnels.edit(change));
    }

    pub(super) async fn choose(&self, host: Uuid, address: Option<&str>, service: u16) {
        self.choose_from(self.web, host, address, service).await;
    }

    pub(super) async fn choose_from(&self, entry: Uuid, host: Uuid, address: Option<&str>, service: u16) {
        self.tunnels.open(entry.to_string());
        self.edit([
            Target { target: TunnelTarget::Host },
            Host { connection: host.to_string() },
            Port { text: "5432".into() },
        ]);
        turn().await;
        self.edit([Service {
            address: address.map(str::to_owned),
            port: service,
        }]);
    }

    pub(super) async fn choose_db(&self) {
        self.choose(self.db, Some("127.0.0.1"), 5432).await;
    }

    pub(super) async fn choose_wireguard(&self) {
        self.mock.edit_tunnels(self.db, |own| {
            let service = mock_listener(false, "", 8080, "node");
            if !own.listeners.contains(&service) {
                own.listeners.push(service);
            }
        });
        self.choose(self.db, None, 8080).await;
        self.edit([Via { via: TunnelVia::WireGuard }]);
    }

    pub(super) fn form(&self) -> TunnelForm {
        self.tunnels.form().unwrap()
    }

    pub(super) fn start(&self) {
        self.tunnels.next();
        assert!(matches!(self.form().stage, TunnelStage::Confirm { .. }), "{:?}", self.form());
        self.tunnels.start();
    }

    pub(super) async fn settle(&self) {
        turn().await;
        for _ in 0..200 {
            if !self.tunnels.running() {
                return;
            }
            seconds(1).await;
        }
        panic!("still running: {:?}", self.form().stage);
    }

    pub(super) fn side(&self, host: Uuid) -> HostState {
        let firewall = self.mock.firewall(host).unwrap_or_default();
        let (peers, up) = self.mock.edit_tunnels(host, |own| (own.peers.clone(), own.wireguard.up));
        let rules = firewall.entries.into_iter().filter_map(plain).collect();
        (peers, rules, firewall.pending.is_some(), firewall.forwards, up)
    }

    pub(super) fn sides(&self) -> [HostState; 3] {
        [self.web, self.db, self.nas].map(|host| self.side(host))
    }

    pub(super) fn asked(&self) -> u32 {
        let call = format!("{} ", method::MANAGE);
        self.mock.calls().iter().filter(|made| made.starts_with(&call)).count() as u32
    }

    pub(super) fn reads(&self, host: Uuid, request: &str) -> usize {
        let start = format!("{} {host}", method::MANAGE);
        let calls = self.mock.calls();
        calls.iter().filter(|call| call.starts_with(&start) && call.ends_with(request)).count()
    }

    pub(super) async fn reads_during(&self, time: u64, request: &str) -> [usize; 3] {
        let count = || [self.web, self.db, self.nas].map(|host| self.reads(host, request));
        let before = count();
        seconds(time).await;
        let after = count();
        [0, 1, 2].map(|i| after[i] - before[i])
    }

    pub(super) fn writes(&self) -> Vec<String> {
        let port = |rule: &Rule| {
            let end = if rule.protocol == Some(RuleProtocol::Udp) { "udp" } else { "tcp" };
            let source = rule.source.as_ref().map(|source| format!(" from {source}")).unwrap_or_default();
            format!("{}/{end}{source}", rule.ports[0].from)
        };
        let line = |(host, request): (Uuid, ManageRequest)| {
            let what = match request {
                ManageRequest::TunnelPrepare { .. } => return None,
                ManageRequest::TunnelApply { peer, .. } => {
                    let rules = peer.rules.iter().map(|rule| match rule.side {
                        Side::Entry { port, .. } => format!(" entry {port}"),
                        Side::Exit { port, .. } => format!(" exit {port}"),
                    });
                    let dial = peer.dial.map(|dial| format!(" calls {dial}")).unwrap_or_default();
                    format!("knows {}{dial}{}", peer.name, rules.collect::<String>())
                }
                ManageRequest::TunnelRemove { rule: Some(id), .. } => format!("drops rule {id}"),
                ManageRequest::TunnelRemove { .. } => "forgets".into(),
                ManageRequest::GuardedApply {
                    change: GuardedChange::Firewall { change },
                    ..
                } => match change {
                    FirewallChange::Add { rule, .. } => format!("opens {}", port(&rule)),
                    FirewallChange::Delete { rule } => format!("closes {}", port(&rule)),
                    FirewallChange::AddForward { forward } => format!("forwards {} to port {}", forward.port, forward.to_port),
                    FirewallChange::DeleteForward { forward } => format!("ends the forward of {}", forward.port),
                    other => panic!("{other:?}"),
                },
                ManageRequest::GuardedConfirm { .. } => "confirms".into(),
                ManageRequest::GuardedRevert { .. } => "reverts".into(),
                ManageRequest::Package { .. } => "installs the tools".into(),
                other => panic!("{other:?}"),
            };
            let name = [(self.web, "web"), (self.db, "db"), (self.nas, "nas")].into_iter().find(|(id, _)| *id == host);
            Some(format!("{} {what}", name.unwrap().1))
        };
        self.mock.agent_writes().into_iter().filter_map(line).collect()
    }

    pub(super) fn failure(&self) -> (OrderFailure, Vec<String>, String) {
        let TunnelStage::Failed { steps, failure, left } = self.form().stage else {
            panic!("{:?}", self.form().stage)
        };
        let step = steps.into_iter().find(|step| step.mark == StepMark::Failed).unwrap();
        (failure, left, step.detail.unwrap())
    }

    pub(super) fn activity(&self) -> Vec<(ActivityKind, String)> {
        let entries = self.app.activity().state().entries;
        entries
            .into_iter()
            .filter(|entry| entry.text.contains("port forwarding"))
            .map(|entry| (entry.kind, entry.text))
            .collect()
    }
}

pub(super) fn plain(entry: FirewallEntry) -> Option<Rule> {
    match entry {
        FirewallEntry::Rule { rule, .. } => Some(rule),
        FirewallEntry::Raw { .. } => None,
    }
}

pub(super) fn rule(port: u16, source: Option<&str>) -> FirewallEntry {
    let rule = Rule {
        ports: vec![PortRange { from: port, to: port }],
        source: source.map(str::to_owned),
        ..mock_ufw().entries.into_iter().find_map(plain).unwrap()
    };
    FirewallEntry::Rule {
        rule,
        listener: None,
        current: false,
        sole: false,
    }
}

pub(super) fn is_done(net: &Net) -> bool {
    matches!(net.form().stage, TunnelStage::Done { .. })
}

#[tokio::test(start_paused = true)]
async fn the_called_side_comes_first_and_the_entry_opens_last() {
    type Case = (&'static str, fn(&Net), bool, &'static [&'static str]);
    let cases: [Case; 7] = [
        (
            "entry calls",
            |_| {},
            false,
            &[
                "db knows prod-web-01 exit 5432",
                "db opens 28417/tcp from 203.0.113.24",
                "db confirms",
                "web knows prod-db-01 calls 203.0.113.31:28417",
                "web knows prod-db-01 calls 203.0.113.31:28417 entry 5432",
                "web opens 5432/tcp",
                "web confirms",
            ],
        ),
        (
            "target calls",
            |_| {},
            true,
            &[
                "web knows nas-home",
                "web opens 31764/tcp",
                "web confirms",
                "nas knows prod-web-01 calls 203.0.113.24:31764 exit 5000",
                "web knows nas-home entry 5432",
                "web opens 5432/tcp",
                "web confirms",
            ],
        ),
        (
            "a tunnel is there",
            |net| net.mock.join_tunnels((net.web, "prod-web-01"), (net.db, "prod-db-01"), "203.0.113.31:28417"),
            false,
            &[
                "db knows prod-web-01 exit 5432 exit 5432",
                "web knows prod-db-01 calls 203.0.113.31:28417 entry 15432 entry 5432",
                "web opens 5432/tcp",
                "web confirms",
            ],
        ),
        (
            "no firewall on the target",
            |net| net.mock.set_firewall(net.db, Some(FirewallState::default())),
            false,
            &[
                "db knows prod-web-01 exit 5432",
                "web knows prod-db-01 calls 203.0.113.31:28417",
                "web knows prod-db-01 calls 203.0.113.31:28417 entry 5432",
                "web opens 5432/tcp",
                "web confirms",
            ],
        ),
        (
            "both rules are there",
            |net| {
                net.mock.edit_firewall(net.db, |state| state.entries.push(rule(28417, Some("203.0.113.24"))));
                net.mock.edit_firewall(net.web, |state| state.entries.push(rule(5432, None)));
            },
            false,
            &[
                "db knows prod-web-01 exit 5432",
                "web knows prod-db-01 calls 203.0.113.31:28417",
                "web knows prod-db-01 calls 203.0.113.31:28417 entry 5432",
            ],
        ),
        (
            "an inactive firewall",
            |net| net.mock.edit_firewall(net.web, |state| state.enabled = false),
            false,
            &[
                "db knows prod-web-01 exit 5432",
                "db opens 28417/tcp from 203.0.113.24",
                "db confirms",
                "web knows prod-db-01 calls 203.0.113.31:28417",
                "web knows prod-db-01 calls 203.0.113.31:28417 entry 5432",
            ],
        ),
        (
            "half a tunnel is there",
            |net| {
                net.mock.join_tunnels((net.web, "prod-web-01"), (net.db, "prod-db-01"), "203.0.113.31:1");
                net.mock.edit_tunnels(net.db, |own| own.peers.clear());
            },
            false,
            &[
                "db knows prod-web-01 exit 5432",
                "db opens 28417/tcp from 203.0.113.24",
                "db confirms",
                "web knows prod-db-01 calls 203.0.113.31:28417 entry 15432",
                "web knows prod-db-01 calls 203.0.113.31:28417 entry 15432 entry 5432",
                "web opens 5432/tcp",
                "web confirms",
            ],
        ),
    ];
    for (name, prepare, nas, expected) in cases {
        let net = net().await;
        prepare(&net);
        if nas {
            net.choose(net.nas, None, 5000).await;
        } else {
            net.choose_db().await;
        }
        net.start();
        net.settle().await;
        assert!(is_done(&net), "{name}: {:?}", net.form().stage);
        assert_eq!(net.writes(), expected, "{name}");
        assert_eq!(net.activity().len(), 1, "{name}");
        assert_eq!(net.activity()[0].0, ActivityKind::ManagementDone, "{name}");
        for host in [net.web, net.db, net.nas] {
            assert!(!net.side(host).2, "{name}");
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_finished_forward_says_how_it_runs() {
    let net = net().await;
    net.choose_db().await;
    net.start();
    let TunnelStage::Running { steps, slow: None } = net.form().stage else {
        panic!()
    };
    let titles: Vec<_> = steps.iter().map(|step| step.title.as_str()).collect();
    assert_eq!(
        titles,
        [
            "Check both hosts",
            "Set up prod-db-01",
            "Set up prod-web-01",
            "Wait for the tunnel",
            "Add forward"
        ]
    );
    assert_eq!((net.form().back.as_deref(), net.form().next), (Some("Cancel and Undo"), None));
    net.tunnels.close();
    net.edit([Port { text: "1".into() }]);
    net.settle().await;
    let form = net.form();
    assert_eq!(form.preview.as_deref(), Some("prod-web-01:5432 → prod-db-01 127.0.0.1:5432"));
    let TunnelStage::Done { title, facts } = form.stage else {
        panic!("{:?}", form.stage)
    };
    assert_eq!(title, "The port forward has been added.");
    let facts: Vec<_> = facts.iter().map(|fact| (fact.label.as_str(), fact.text.as_str(), fact.good)).collect();
    assert_eq!(
        facts,
        [("Via", "Direct TLS · TCP", false), ("Status", "Normal", true), ("Latency", "0.8 ms", false)]
    );
    let [web, db, _] = net.sides();
    let rules = [&web.0[0].rules[0], &db.0[0].rules[0]];
    assert_eq!((rules[0].id, &rules[0].service), (rules[1].id, &rules[1].service));
    assert_eq!(web.0[0].host, Some(net.db.to_string()));
    net.tunnels.close();
    assert_eq!(net.tunnels.form(), None);
}

type Prepare = fn(&Net);

const STARTS: [(&str, bool, Prepare); 6] = [
    ("nothing", false, |_| {}),
    ("no tools", true, |_| {}),
    ("the tools", true, |net| {
        for host in [net.web, net.db] {
            net.mock.edit_tunnels(host, |own| own.wireguard.support = WireGuardSupport::Ready);
        }
    }),
    ("a tunnel over WireGuard", true, |net| {
        net.mock.join_wireguard((net.web, "prod-web-01"), (net.db, "prod-db-01"), "203.0.113.31:41873")
    }),
    ("a tunnel", false, |net| {
        net.mock.join_tunnels((net.web, "prod-web-01"), (net.db, "prod-db-01"), "203.0.113.31:28417")
    }),
    ("rules and half a tunnel", false, |net| {
        net.mock.edit_firewall(net.db, |state| state.entries.push(rule(28417, Some("203.0.113.24"))));
        net.mock.join_tunnels((net.web, "prod-web-01"), (net.db, "prod-db-01"), "203.0.113.31:1");
        net.mock.edit_tunnels(net.db, |own| own.peers.clear());
    }),
];

async fn choose(net: &Net, wireguard: bool) {
    if wireguard {
        net.choose_wireguard().await;
    } else {
        net.choose_db().await;
    }
}

async fn clean(wireguard: bool, prepare: Prepare) -> (u32, [HostState; 3]) {
    let net = net().await;
    prepare(&net);
    choose(&net, wireguard).await;
    let before = net.asked();
    net.start();
    net.settle().await;
    assert!(is_done(&net), "{:?}", net.form().stage);
    (net.asked() - before, net.sides())
}

#[tokio::test(start_paused = true)]
async fn a_failure_at_any_request_leaves_both_hosts_as_they_were() {
    let failed = ManageError::Failed { message: "exit 1".into() };
    let taken = ManageError::Listen {
        port: 41873,
        fault: ListenFault::PortInUse,
    };
    for (start, wireguard, prepare) in STARTS {
        let (count, after) = clean(wireguard, prepare).await;
        for at in 0..count {
            for (kind, broken) in [
                ("refused", MockBreak::Refused(failed.clone())),
                ("taken", MockBreak::Refused(taken.clone())),
                ("timed out", MockBreak::Refused(ManageError::Timeout)),
                ("unanswered", MockBreak::Unanswered(ManageFault::Timeout)),
                ("lost", MockBreak::Lost(ManageFault::Timeout)),
            ] {
                let name = format!("{start}, {kind} at {at}");
                let net = net().await;
                prepare(&net);
                let before = net.sides();
                choose(&net, wireguard).await;
                net.start();
                net.mock.break_agents(at, broken);
                net.settle().await;
                if kind != "refused" && is_done(&net) {
                    assert_eq!(net.sides(), after, "{name}");
                    continue;
                }
                let (failure, left, reason) = net.failure();
                assert_eq!(left, [] as [&str; 0], "{name}");
                assert!(!reason.is_empty(), "{name}");
                assert_eq!(failure.title, "The forward could not be added. Both hosts are as they were.");
                assert_eq!(failure.detail.is_some(), kind == "refused", "{name}: {failure:?}");
                assert_eq!(net.sides(), before, "{name}: {:?}", net.writes());
                assert_eq!(net.activity().len(), 1, "{name}");
                assert_eq!(net.activity()[0].0, ActivityKind::ManagementFailed, "{name}");
                net.tunnels.retry();
                net.settle().await;
                assert!(is_done(&net), "{name}: {:?}", net.form().stage);
                assert_eq!(net.sides(), after, "{name}");
            }
        }
    }
}

#[tokio::test(start_paused = true)]
async fn canceling_after_any_request_leaves_both_hosts_as_they_were() {
    for (start, wireguard, prepare) in STARTS {
        for at in 1..=clean(wireguard, prepare).await.0 {
            let net = net().await;
            prepare(&net);
            let before = net.sides();
            choose(&net, wireguard).await;
            let gate = net.mock.gate_after(method::MANAGE, net.asked() + at);
            net.start();
            for _ in 0..20 {
                seconds(1).await;
            }
            assert!(net.tunnels.running(), "{start}, {at}");
            net.tunnels.cancel();
            gate.release();
            net.settle().await;
            assert_eq!(net.tunnels.form(), None, "{start}, {at}");
            assert_eq!(net.sides(), before, "{start}, {at}: {:?}", net.writes());
            assert_eq!(net.activity(), [], "{start}, {at}");
        }
    }
}

#[tokio::test(start_paused = true)]
async fn the_undo_goes_backwards() {
    let net = net().await;
    net.choose_db().await;
    net.mock.set_reachable(net.web, vec![false, false]);
    net.start();
    net.settle().await;
    assert_eq!(
        net.writes(),
        [
            "db knows prod-web-01 exit 5432",
            "db opens 28417/tcp from 203.0.113.24",
            "db confirms",
            "web knows prod-db-01 calls 203.0.113.31:28417",
            "web knows prod-db-01 calls 203.0.113.31:28417 entry 5432",
            "web opens 5432/tcp",
            "web reverts",
            "web drops rule 1",
            "web forgets",
            "db closes 28417/tcp from 203.0.113.24",
            "db confirms",
            "db forgets",
        ]
    );
    let (_, left, reason) = net.failure();
    assert_eq!(left, [] as [&str; 0]);
    assert_eq!(
        reason,
        "No new SSH connection to prod-web-01 could be made after the change to its firewall. The change was reverted."
    );
}

#[tokio::test(start_paused = true)]
async fn what_stays_on_a_host_that_is_gone_is_named() {
    let net = net().await;
    net.choose_db().await;
    net.mock.edit_tunnels(net.db, |own| own.closed = true);
    net.start();
    seconds(10).await;
    let web = net.side(net.web);
    assert_eq!(web.0.len(), 1);
    net.app.monitor().sessions(2, [(net.web, Watched { token: 1, line: Line(100) })].into());
    turn().await;
    net.tunnels.cancel();
    net.settle().await;
    let (failure, left, reason) = net.failure();
    assert_eq!(failure.title, "The forward could not be added.");
    assert_eq!(reason, "Canceled");
    assert_eq!(left, ["It could not be confirmed whether prod-db-01 was restored."]);
    assert_eq!(net.side(net.web).0, []);
    assert_eq!(net.side(net.db).0.len(), 1);
    assert_eq!(net.activity()[0].0, ActivityKind::ManagementFailed);
}

#[tokio::test(start_paused = true)]
async fn a_line_that_comes_back_in_time_goes_on() {
    for (away, done) in [(20, true), (40, false)] {
        let net = net().await;
        net.choose_db().await;
        net.mock.edit_tunnels(net.db, |own| own.closed = true);
        net.start();
        seconds(10).await;
        net.app.monitor().sessions(2, [(net.db, Watched { token: 1, line: Line(101) })].into());
        seconds(away).await;
        net.mock.edit_tunnels(net.db, |own| own.closed = false);
        net.app.monitor().sessions(
            3,
            [
                (net.web, Watched { token: 3, line: Line(300) }),
                (net.db, Watched { token: 1, line: Line(101) }),
            ]
            .into(),
        );
        net.settle().await;
        assert_eq!(is_done(&net), done, "{away}: {:?}", net.form().stage);
        if !done {
            let (_, left, reason) = net.failure();
            assert_eq!(reason, "The connection to prod-web-01 was lost and did not come back within 30 seconds.");
            assert_eq!(left, [] as [&str; 0]);
            assert_eq!([net.side(net.web).0, net.side(net.db).0], [[], []]);
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_slow_link_names_the_port_and_goes_on() {
    for wait in [true, false] {
        let net = net().await;
        let before = net.sides();
        net.choose_db().await;
        net.mock.edit_tunnels(net.db, |own| own.closed = true);
        net.start();
        let slow = || match net.form().stage {
            TunnelStage::Running { slow, .. } => slow,
            other => panic!("{other:?}"),
        };
        seconds(58).await;
        assert_eq!(slow(), None);
        seconds(8).await;
        let hint = slow().unwrap();
        assert!(hint.title.starts_with("prod-web-01 has not connected to prod-db-01 for 6"), "{}", hint.title);
        assert_eq!(hint.hint, "Check the security group at the provider of prod-db-01. It has to allow:");
        let facts: Vec<_> = hint.facts.iter().map(|fact| (fact.label.as_str(), fact.text.as_str())).collect();
        assert_eq!(facts, [("Port", "28417/TCP"), ("Source", "203.0.113.24")]);
        if wait {
            net.tunnels.keep_waiting();
            assert_eq!(slow(), None);
            seconds(50).await;
            assert_eq!(slow(), None);
            seconds(14).await;
            assert!(slow().is_some());
            net.mock.edit_tunnels(net.db, |own| own.closed = false);
            net.settle().await;
            assert!(is_done(&net));
        } else {
            net.tunnels.cancel();
            net.settle().await;
            assert_eq!(net.tunnels.form(), None);
            assert_eq!(net.sides(), before);
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_busy_agent_is_asked_again_for_ten_seconds() {
    for entry in [true, false] {
        for (answers, done) in [(4, true), (100, false)] {
            let net = net().await;
            net.choose_db().await;
            net.start();
            let (host, name) = if entry { (net.web, "prod-web-01") } else { (net.db, "prod-db-01") };
            net.mock.edit_tunnels(host, |own| own.busy = answers);
            net.settle().await;
            assert_eq!(is_done(&net), done, "{name}");
            if !done {
                assert_eq!(net.failure().2, format!("The agent on {name} is busy with another change."));
            }
        }
    }
}

#[tokio::test(start_paused = true)]
async fn another_computer_may_change_the_tunnels_meanwhile() {
    for foreign in [true, false] {
        let net = net().await;
        net.choose_db().await;
        let gate = net.mock.gate(method::MANAGE, net.asked() + 10);
        net.start();
        seconds(3).await;
        if foreign {
            net.mock.join_tunnels((net.nas, "nas-home"), (net.db, "prod-db-01"), "203.0.113.31:28417");
        } else {
            net.mock.join_tunnels((net.web, "prod-web-01"), (net.db, "prod-db-01"), "203.0.113.31:28417");
        }
        let there = net.side(net.db).0;
        gate.release();
        net.settle().await;
        if foreign {
            assert!(is_done(&net), "{:?}", net.form().stage);
            assert_eq!(net.side(net.db).0.len(), 2);
            let applied = net.writes().iter().filter(|line| *line == "db knows prod-web-01 exit 5432").count();
            assert_eq!(applied, 2, "once more");
        } else {
            assert_eq!(net.failure().2, "The state of the hosts has changed, so the operation was stopped.");
            assert_eq!(net.side(net.db).0, there);
        }
    }
}

#[tokio::test(start_paused = true)]
async fn what_was_confirmed_is_what_is_done() {
    let net = net().await;
    net.choose_db().await;
    net.tunnels.next();
    net.mock.edit_tunnels(net.web, |own| own.egress = "203.0.113.99".parse().ok());
    net.tunnels.start();
    net.settle().await;
    assert_eq!(net.failure().2, "The state of the hosts has changed, so the operation was stopped.");
    assert_eq!(net.writes(), [] as [&str; 0]);
    net.tunnels.retry();
    let TunnelStage::Confirm { sides, .. } = net.form().stage else {
        panic!("{:?}", net.form().stage)
    };
    assert_eq!(sides[1].rows[0].text, "28417/TCP · Source 203.0.113.99");
    net.tunnels.start();
    net.settle().await;
    assert!(is_done(&net));
}

#[tokio::test(start_paused = true)]
async fn the_page_of_another_host_neither_matters_nor_changes() {
    let net = net().await;
    let manage = net.app.manage();
    manage.watch(net.nas.to_string());
    manage.select_section(ManageSection::Firewall);
    seconds(3).await;
    net.choose_db().await;
    let gate = net.mock.gate("reachable", 1);
    net.start();
    seconds(3).await;
    assert!(net.mock.firewall(net.db).unwrap().pending.is_some());
    let TunnelStage::Running { steps, .. } = net.form().stage else { panic!() };
    assert_eq!(steps[1].detail.as_deref(), Some("28417/TCP is open, checking the SSH connection."));
    assert!(steps[1].deadline.is_some());
    assert_eq!(tunnel_countdown(52), "52 seconds left. The change is reverted if it cannot be confirmed.");
    let guard = manage.guard_state();
    assert_eq!((guard.verifying, guard.question), (None, None));
    manage.select_section(ManageSection::Services);
    manage.watch(net.web.to_string());
    turn().await;
    manage.unwatch();
    gate.release();
    net.settle().await;
    assert!(is_done(&net), "{:?}", net.form().stage);
}

#[tokio::test(start_paused = true)]
async fn after_a_lock_nothing_is_written_any_more() {
    for quit in [false, true] {
        let net = net().await;
        net.app.set_password(None, "pw".into()).await.unwrap();
        net.choose_db().await;
        let gate = net.mock.gate("reachable", 1);
        net.start();
        seconds(3).await;
        let QuitStep::Ask(text) = net.app.tray().request_quit(false) else {
            panic!("no question")
        };
        assert!(text.message.contains("port forwards being changed: 1"), "{}", text.message);
        net.app.tray().answer_quit(false);
        assert!(matches!(net.app.tray().request_relaunch(), QuitStep::Ask(_)));
        net.app.tray().answer_quit(false);
        assert!(net.mock.firewall(net.db).unwrap().pending.is_some());
        assert_eq!(net.side(net.db).1.len(), 2);
        if quit {
            let app = net.app.clone();
            std::thread::spawn(move || app.shutdown()).join().unwrap();
        } else {
            net.app.lock().await;
        }
        let writes = net.writes();
        gate.release();
        if !quit {
            seconds(5).await;
            net.app.unlock("pw".into()).await;
        }
        seconds(90).await;
        assert_eq!(net.writes(), writes);
        assert_eq!(net.tunnels.form(), None);
        let kinds: Vec<_> = net.activity().into_iter().map(|(kind, _)| kind).collect();
        let recorded: &[_] = if quit { &[] } else { &[ActivityKind::ManagementInterrupted] };
        assert_eq!(kinds, recorded, "a closed app keeps no records");
        if quit {
            assert!(net.side(net.db).2, "left to the agent's timer");
            continue;
        }
        let read = net.mock.manage(net.db, Line(101), ManageRequest::FirewallState { link: None }, None);
        read.await.unwrap();
        let (_, rules, pending, ..) = net.side(net.db);
        assert_eq!((rules.len(), pending), (1, false), "the agent's timer");
    }
}

#[tokio::test(start_paused = true)]
async fn a_server_learns_only_the_other_ones_name() {
    let net = net().await;
    net.choose_db().await;
    net.mock.set_reachable(net.web, vec![false, false]);
    net.start();
    net.settle().await;
    let shown = format!(
        "{:?} {:?}",
        net.form(),
        net.app.activity().state().entries.iter().map(|e| (&e.text, &e.detail)).collect::<Vec<_>>()
    );
    assert!(!shown.contains("PRIVATE") && !shown.contains("MCowBQYDK2VwAyEA"), "{shown}");
    let names = [(net.web, "prod-web-01", "prod-db-01"), (net.db, "prod-db-01", "prod-web-01")];
    for (host, request) in net.mock.agent_writes() {
        let text = format!("{request:?}");
        let (_, own, other) = names.into_iter().find(|(id, ..)| *id == host).unwrap();
        assert!(!text.contains(own) && !text.contains("PRIVATE") && !text.contains("nas-home"), "{text}");
        if let ManageRequest::TunnelApply { peer, .. } = &request {
            assert_eq!((peer.name.as_str(), text.matches(other).count()), (other, 1));
        }
    }
}

#[tokio::test(start_paused = true)]
async fn the_direction_follows_what_each_side_finds() {
    let ip = |text: &str| text.parse::<IpAddr>().unwrap();
    type Case = (
        &'static str,
        &'static str,
        &'static str,
        Option<&'static str>,
        &'static str,
        Option<&'static str>,
        bool,
    );
    let entry = "Automatic: front connects to box";
    let target = "Automatic: box connects to front";
    let cases: [Case; 8] = [
        ("public", "203.0.113.24", "198.51.100.8", None, entry, None, true),
        (
            "only the entry is public",
            "203.0.113.24",
            "192.168.1.8",
            None,
            target,
            Some("box has no public address"),
            true,
        ),
        (
            "carrier network",
            "203.0.113.24",
            "100.64.0.8",
            None,
            target,
            Some("box has no public address"),
            true,
        ),
        ("both private", "10.0.0.2", "10.0.0.3", None, entry, None, true),
        (
            "a name the entry resolves",
            "203.0.113.24",
            "box.example",
            Some("198.51.100.8"),
            entry,
            None,
            true,
        ),
        (
            "a name only this computer resolves",
            "10.0.0.2",
            "box.local",
            None,
            target,
            Some("front cannot resolve the address of box"),
            true,
        ),
        ("neither resolves", "web.local", "box.local", None, entry, None, false),
        ("IPv6 only", "203.0.113.24", "2001:db8::8", None, entry, None, true),
    ];
    for (name, web, address, resolves, way, note, usable) in cases {
        let net = net().await;
        let front = add_with_route(&net.mock, "front", web, vec![AuthRef::Agent], vec![]).await.id;
        let host = add_with_route(&net.mock, "box", address, vec![AuthRef::Agent], vec![]).await.id;
        net.app.hosts().reload().await.unwrap();
        for id in [front, host] {
            net.mock.set_agent(id, agent(Installed::Running));
            net.mock.set_firewall(id, Some(mock_ufw()));
        }
        net.mock.edit_tunnels(host, |own| own.listeners = vec![mock_listener(false, "", 5000, "app")]);
        if let Some(resolved) = resolves {
            net.mock.edit_tunnels(front, |own| own.names.insert(address.into(), ip(resolved)));
        }
        net.connect(2, &[front, host]).await;
        net.choose_from(front, host, None, 5000).await;
        let form = net.form();
        assert_eq!(form.ways[0].text, way, "{name}");
        assert_eq!(form.way_note.as_deref(), note, "{name}");
        assert_eq!(form.can_continue, usable, "{name}: {:?}", form.problems);
        if name == "IPv6 only" {
            net.start();
            net.settle().await;
            assert_eq!(net.side(front).0[0].dial.as_deref(), Some("[2001:db8::8]:28417"));
        }
        if !usable {
            assert_eq!(form.problems[0].field, TunnelField::Way);
            assert_eq!(form.problems[0].text, "front cannot resolve the address of box");
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_host_behind_a_jump_host_connects_itself() {
    let net = net().await;
    let inner = add_with_route(&net.mock, "inner", "198.51.100.8", vec![AuthRef::Agent], vec![net.db]).await.id;
    net.app.hosts().reload().await.unwrap();
    net.mock.set_agent(inner, agent(Installed::Running));
    net.mock.set_firewall(inner, Some(mock_ufw()));
    net.mock.edit_tunnels(inner, |own| own.listeners = vec![mock_listener(false, "", 5000, "app")]);
    net.connect(2, &[net.web, inner]).await;
    net.choose(inner, None, 5000).await;
    let form = net.form();
    assert_eq!(form.ways[0].text, "Automatic: inner connects to prod-web-01");
    assert_eq!(form.way_note.as_deref(), Some("inner is reached through a jump host or proxy"));
    net.edit([Way { way: TunnelWay::Entry }]);
    let form = net.form();
    assert_eq!((form.way_note, form.can_continue), (None, true));
    assert!(form.ways[1].selected);
}

#[tokio::test(start_paused = true)]
async fn the_source_of_the_tunnels_port_is_as_narrow_as_it_can_be() {
    let rows = |net: &Net, side: usize| {
        let TunnelStage::Confirm { sides, footer } = net.form().stage else { panic!() };
        assert!(footer.is_some());
        let rows = sides[side].rows.iter();
        rows.map(|row| (row.label.clone(), row.text.clone(), row.note.clone())).collect::<Vec<_>>()
    };
    let row = |label: &str, text: &str, note: Option<&str>| (label.to_owned(), text.to_owned(), note.map(str::to_owned));
    let service = || row("New services", "rokan-tunnel.service", Some("Provided by the agent, runs as an ordinary user"));

    let net = net().await;
    net.choose_db().await;
    net.edit([Source { text: "10.0.0.0/8".into() }]);
    net.tunnels.next();
    assert_eq!(
        rows(&net, 0),
        [
            row("Open port", "5432/TCP · Source 10.0.0.0/8", None),
            service(),
            row("Add forward", "5432 → prod-db-01 5432", None),
        ]
    );
    assert_eq!(
        rows(&net, 1),
        [
            row("Open port", "28417/TCP · Source 203.0.113.24", None),
            service(),
            row("Allow access", "127.0.0.1:5432 · prod-web-01 only", None),
        ]
    );
    net.tunnels.back();
    assert_eq!(net.form().stage, TunnelStage::Form);

    net.mock.edit_tunnels(net.web, |own| own.egress = "10.0.0.5".parse().ok());
    net.choose_db().await;
    net.tunnels.next();
    let translated = "The outgoing address of prod-web-01 cannot be determined, so the source is not limited. Connections from other hosts are refused.";
    assert_eq!(rows(&net, 1)[0], row("Open port", "28417/TCP · Any source", Some(translated)));

    net.choose(net.nas, None, 5000).await;
    net.edit([Transport { quic: true }]);
    net.tunnels.next();
    let moving = "The address of nas-home changes, so the source is not limited. Connections from other hosts are refused.";
    assert_eq!(rows(&net, 0)[1], row("Open port", "31764/UDP · Any source", Some(moving)));
    assert_eq!(rows(&net, 1)[0], row("Open port", "None", None));
    assert!(rows(&net, 1).contains(&row("Connects to", "prod-web-01 31764/UDP", None)));
}

#[tokio::test(start_paused = true)]
async fn the_ways_to_a_service_and_why_one_is_missing() {
    let net = net().await;
    net.mock.edit_tunnels(net.db, |own| {
        own.listeners.extend([
            mock_listener(false, "", 8080, "node"),
            mock_listener(true, "", 53, "named"),
            mock_listener(false, "", 28417, "rokan-tunnel"),
        ]);
    });
    net.tunnels.open(net.web.to_string());
    turn().await;
    net.edit([Target { target: TunnelTarget::Host }]);
    assert_eq!((net.form().service.as_str(), net.form().vias.len()), ("—", 0));
    net.choose_db().await;
    let services = |form: &TunnelForm| {
        form.services
            .iter()
            .map(|row| format!("{} {} {}", row.port, row.name, row.address))
            .collect::<Vec<_>>()
    };
    let form = net.form();
    assert_eq!(services(&form), ["22 sshd All addresses", "5432 postgres 127.0.0.1", "8080 node All addresses"]);
    assert_eq!(form.service, "5432 postgres 127.0.0.1");
    let plain = |net: &Net| {
        let via = net.form().vias.pop().unwrap();
        (via.enabled, via.note.unwrap())
    };
    let bound = "Not available: postgres listens on 127.0.0.1 only and has to listen on the public address";
    assert_eq!(plain(&net), (false, bound.into()));
    net.edit([Via { via: TunnelVia::Plain }]);
    assert!(net.form().vias[0].selected, "what is refused cannot be chosen");

    net.edit([Service { address: None, port: 8080 }, Via { via: TunnelVia::Plain }]);
    let form = net.form();
    assert!(form.vias[2].enabled && form.vias[2].selected);
    assert_eq!((form.transports.len(), form.ways.len()), (0, 0));
    assert_eq!(form.preview.as_deref(), Some("prod-web-01:5432 → 203.0.113.31:8080"));
    assert_eq!(
        form.note.as_deref(),
        Some(
            "Whether the content is encrypted between the two hosts depends on the service itself. The firewall of prod-db-01 has to allow 8080/TCP from 203.0.113.24."
        )
    );
    let docker = "Docker is running on this host. Its address translation rules may conflict with these rules.";
    net.mock.edit_firewall(net.web, |state| state.docker = true);
    for (target, via, note) in [
        (TunnelTarget::ThisHost, TunnelVia::Plain, Some(docker.to_owned())),
        (TunnelTarget::Address, TunnelVia::Plain, Some(docker.to_owned())),
        (TunnelTarget::Host, TunnelVia::Plain, form.note.map(|note| format!("{note} {docker}"))),
        (TunnelTarget::Host, TunnelVia::Direct, None),
    ] {
        net.choose(net.db, None, 8080).await;
        net.edit([Target { target }, Via { via }]);
        assert_eq!(net.form().note, note, "{target:?}, {via:?}");
    }
    assert_eq!(net.form().preview.as_deref(), Some("prod-web-01:5432 → prod-db-01:8080"));

    net.edit([Protocol { udp: true }]);
    assert_eq!(services(&net.form()), ["53 named All addresses"]);
    net.edit([Service { address: None, port: 53 }]);
    let form = net.form();
    assert_eq!((form.transports[0].enabled, form.transports[1].selected), (false, true));
    assert_eq!(form.transports[0].note.as_deref(), Some("UDP needs QUIC"));
    net.start();
    net.settle().await;
    assert_eq!(net.side(net.web).0[0].transport(), rokan_core::collect::tunnel::Transport::Quic);
    assert_eq!(net.writes()[1], "db opens 28417/udp from 203.0.113.24");

    net.choose(net.nas, None, 5000).await;
    assert_eq!(plain(&net), (false, "Not available: nas-home has no public address".into()));
    net.mock.set_firewall(net.web, Some(FirewallState::default()));
    net.choose(net.db, None, 8080).await;
    let none = "This host has no firewall that Rokan can manage.";
    assert_eq!(plain(&net), (false, format!("Not available: {none}")));
    let form = net.form();
    assert_eq!(form.target, TunnelTarget::Host);
    assert!(form.targets[..2].iter().all(|target| !target.enabled && target.note.as_deref() == Some(none)));
}

#[tokio::test(start_paused = true)]
async fn a_tunnel_that_is_there_is_used_as_it_is() {
    let net = net().await;
    net.mock.join_tunnels((net.web, "prod-web-01"), (net.db, "prod-db-01"), "203.0.113.31:28417");
    net.mock.edit_tunnels(net.db, |own| own.listeners.push(mock_listener(true, "", 53, "named")));
    net.choose_db().await;
    net.edit([Transport { quic: true }]);
    let form = net.form();
    assert_eq!(form.vias[0].text, "Direct TLS · TCP");
    assert_eq!(
        form.vias[0].note.as_deref(),
        Some("There is a tunnel between prod-web-01 and prod-db-01 already.")
    );
    assert_eq!((form.transports.len(), form.ways.len(), form.can_continue), (0, 0, true));
    net.edit([Port { text: "15432".into() }]);
    assert_eq!(net.form().problems[0].text, "In use by another port forward");
    net.edit([Port { text: "53".into() }, Protocol { udp: true }, Service { address: None, port: 53 }]);
    let form = net.form();
    assert_eq!((form.problems[0].field, form.can_continue), (TunnelField::Via, false));
}

#[tokio::test(start_paused = true)]
async fn the_port_of_the_entry_has_to_be_free() {
    let net = net().await;
    net.mock.edit_firewall(net.web, |state| {
        state.forwards.push(rokan_core::collect::manage::Forward {
            protocol: RuleProtocol::Tcp,
            port: 8443,
            source: None,
            to_address: None,
            to_port: 443,
        });
    });
    net.mock
        .edit_tunnels(net.web, |own| own.listeners.push(mock_listener(false, "127.0.0.1", 3306, "mysqld")));
    net.choose_db().await;
    for (port, problem) in [
        ("5432", None),
        ("", None),
        ("0", Some("Port must be 1–65535")),
        ("22", Some("In use by “sshd”")),
        ("80", Some("In use by “nginx”")),
        ("3306", Some("In use by “mysqld”")),
        ("8443", Some("In use by another port forward")),
        ("31764", Some("In use by “rokan-tunnel”")),
    ] {
        net.edit([Port { text: port.into() }]);
        let form = net.form();
        assert_eq!(
            form.problems.first().map(|problem| (problem.field, problem.text.as_str())),
            problem.map(|text| (TunnelField::Port, text))
        );
        assert_eq!(form.can_continue, port == "5432", "{port}");
    }
    for (source, valid) in [("203.0.113.0/24", true), ("2001:db8::/32", true), ("10.0.0", false), ("10.0.0.0/33", false)] {
        net.edit([Port { text: "5432".into() }, Source { text: source.into() }]);
        let form = net.form();
        assert_eq!(form.can_continue, valid, "{source}");
        assert_eq!(form.problems.first().map(|problem| problem.field), (!valid).then_some(TunnelField::Source));
    }
    net.edit([
        Source { text: String::new() },
        Target { target: TunnelTarget::Address },
        Address { text: "10.0.0.7".into() },
        ToPort { text: "3306".into() },
        Port { text: "3306".into() },
    ]);
    turn().await;
    assert!(net.form().can_continue, "nobody outside reaches a loopback listener: {:?}", net.form().problems);
}

#[tokio::test(start_paused = true)]
async fn forwards_of_the_firewall_end_in_its_question() {
    let net = net().await;
    let manage = net.app.manage();
    net.tunnels.open(net.web.to_string());
    net.edit([Port { text: "8080".into() }, ToPort { text: "80".into() }]);
    turn().await;
    let form = net.form();
    assert_eq!((form.preview.as_deref(), form.can_continue), (Some("prod-web-01:8080 → prod-web-01:80"), true));
    manage.watch(net.web.to_string());
    seconds(8).await;
    manage.select_section(ManageSection::Firewall);
    assert_eq!(net.tunnels.next(), None);
    assert_eq!(
        net.form().error.as_deref(),
        Some("The firewall page of this host is not ready. Refresh it and try again.")
    );
    manage.refresh(false).wait().await;
    let question = || manage.guard_state().question.map(|question| question.change);
    let forward = |source: Option<&str>, to: Option<&str>, to_port| {
        Some(FirewallChange::AddForward {
            forward: rokan_core::collect::manage::Forward {
                protocol: RuleProtocol::Tcp,
                port: 8080,
                source: source.map(str::to_owned),
                to_address: to.map(str::to_owned),
                to_port,
            },
        })
    };
    let answer = || manage.answer_firewall(manage.guard_state().question.unwrap().ticket, false, false);
    net.tunnels.next();
    assert_eq!((net.tunnels.form(), question()), (None, forward(None, None, 80)));
    answer();
    net.tunnels.open(net.web.to_string());
    net.edit([
        Target { target: TunnelTarget::Address },
        Port { text: "8080".into() },
        ToPort { text: "443".into() },
        Source { text: "10.0.0.0/8".into() },
    ]);
    turn().await;
    assert!(!net.form().can_continue, "no address yet");
    net.edit([Address { text: "192.0.2.7".into() }]);
    net.tunnels.next();
    assert_eq!((net.tunnels.form(), question()), (None, forward(Some("10.0.0.0/8"), Some("192.0.2.7"), 443)));
    answer();
    net.mock.edit_tunnels(net.db, |own| own.listeners.push(mock_listener(false, "", 443, "nginx")));
    net.choose(net.db, None, 443).await;
    net.edit([Port { text: "8080".into() }, Via { via: TunnelVia::Plain }]);
    net.tunnels.next();
    assert_eq!((net.tunnels.form(), question()), (None, forward(None, Some("203.0.113.31"), 443)));
    assert_eq!(net.writes(), [] as [&str; 0]);
}

#[tokio::test(start_paused = true)]
async fn a_host_that_cannot_be_read_says_what_helps() {
    let net = net().await;
    let save = async |name, address| add_with_route(&net.mock, name, address, vec![AuthRef::Agent], vec![]).await.id;
    let off = save("off", "198.51.100.1").await;
    let bare = save("bare", "198.51.100.2").await;
    let old = save("old", "198.51.100.3").await;
    let mac = save("mac", "198.51.100.4").await;
    net.app.hosts().reload().await.unwrap();
    net.mock.set_agent(bare, agent(Installed::Absent));
    net.mock.set_agent(old, agent(Installed::Outdated));
    let target = AgentTarget {
        system: AgentSystem::Mac,
        arch: AgentArch::Aarch64,
    };
    let info = AgentInfo {
        target,
        ..AgentInfo::linux(Installed::Running)
    };
    let probe = Ok(Some(info));
    net.mock.set_agent(
        mac,
        MockAgent {
            probe,
            ..agent(Installed::Running)
        },
    );
    net.connect(2, &[net.web, bare, old, mac]).await;
    net.tunnels.open(net.web.to_string());
    net.edit([Target { target: TunnelTarget::Host }]);
    for (host, text, action, button) in [
        (off, "Not connected", Some(TunnelAction::Connect), Some("Connect")),
        (bare, "Agent not installed", Some(TunnelAction::InstallAgent), Some("Install agent")),
        (old, "Agent update required", Some(TunnelAction::UpdateAgent), Some("Update agent")),
        (mac, "mac is not a Linux host, so it cannot be reached through a tunnel", None, None),
    ] {
        net.edit([Host { connection: host.to_string() }]);
        seconds(8).await;
        let form = net.form();
        let missing = form.missing.unwrap();
        assert_eq!((missing.connection, missing.text.as_str()), (host.to_string(), text));
        assert_eq!((missing.action, missing.action_text.as_deref()), (action, button));
        assert_eq!((form.reading, form.can_continue, form.services.len()), (None, false, 0));
    }
    net.edit([Host { connection: bare.to_string() }]);
    net.mock.set_agent(bare, agent(Installed::Running));
    net.mock.set_firewall(bare, Some(mock_ufw()));
    net.mock.edit_tunnels(bare, |own| own.listeners = vec![mock_listener(false, "", 5000, "app")]);
    net.tunnels.install_agent(bare.to_string()).await;
    seconds(3).await;
    let form = net.form();
    assert_eq!((form.missing, form.services.len()), (None, 1), "read as soon as it can be");
    net.mock.edit_tunnels(net.db, |own| own.key = None);
    let key = net.mock.edit_tunnels(net.web, |own| own.key.clone());
    net.mock.edit_tunnels(bare, |own| own.key = key);
    net.edit([Host { connection: off.to_string() }, Host { connection: bare.to_string() }]);
    turn().await;
    let problem = net.form().problems.remove(0);
    assert_eq!(
        (problem.field, problem.text.as_str()),
        (TunnelField::Host, "This is the same host as the entry.")
    );
}

#[tokio::test(start_paused = true)]
async fn a_chosen_host_whose_agent_is_not_found_yet_is_being_read() {
    let net = net().await;
    super::list_tests::leave(&net, net.db);
    seconds(1).await;
    let gate = super::list_tests::probed_slowly(&net, 0);
    net.choose_db().await;
    seconds(2).await;
    let form = net.form();
    assert_eq!((form.missing, form.reading.as_deref()), (None, Some("Reading the hosts…")));
    gate.release();
    seconds(2).await;
    let form = net.form();
    assert_eq!((form.missing, form.reading, form.services.len()), (None, None, 2));
}

#[tokio::test(start_paused = true)]
async fn a_host_whose_agent_does_not_answer_is_named_in_the_end() {
    let net = net().await;
    super::list_tests::leave(&net, net.db);
    seconds(1).await;
    let gate = super::list_tests::probed_slowly(&net, 0);
    net.choose_db().await;
    let waits = |form: TunnelForm| (form.missing, form.reading.is_some()) == (None, true);
    seconds(18).await;
    assert!(waits(net.form()));
    seconds(4).await;
    let form = net.form();
    let missing = form.missing.unwrap();
    assert_eq!(
        (missing.connection, missing.text.as_str(), missing.action),
        (net.db.to_string(), "The agent on prod-db-01 is not ready", Some(TunnelAction::Retry))
    );
    assert_eq!(form.reading, None);
    net.tunnels.retry();
    assert!(waits(net.form()));
    seconds(22).await;
    assert!(net.form().missing.is_some());
    gate.release();
    seconds(2).await;
    let form = net.form();
    assert_eq!((form.missing, form.reading, form.services.len()), (None, None, 2));
}

#[tokio::test(start_paused = true)]
async fn a_failed_update_is_named_in_the_form_it_was_started_from() {
    let net = net().await;
    net.mock.set_agent(net.db, agent(Installed::Outdated));
    net.connect(2, &[net.web, net.db, net.nas]).await;
    let failure = || net.form().missing.unwrap().failure;
    net.choose_db().await;
    assert_eq!(failure(), None, "the update on connecting failed");
    net.tunnels.install_agent(net.db.to_string()).await;
    seconds(3).await;
    assert_eq!(failure().as_deref(), Some("The agent could not be changed."));
    net.choose_db().await;
    assert_eq!(failure(), None, "another form");
}

#[tokio::test(start_paused = true)]
async fn only_another_protocol_lets_go_of_the_service() {
    let net = net().await;
    net.choose_db().await;
    for (udp, kept) in [(false, true), (true, false)] {
        net.edit([Protocol { udp }]);
        assert_eq!(net.form().service != "—", kept, "udp {udp}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_forward_of_the_firewall_waits_for_the_change_before_it() {
    let net = net().await;
    super::list_tests::show(&net.app, net.web).await;
    net.tunnels.open(net.web.to_string());
    net.edit([Port { text: "8080".into() }, ToPort { text: "80".into() }]);
    seconds(1).await;
    let state = || (net.form().can_continue, net.form().error);
    assert_eq!(state(), (true, None));
    net.mock.set_reachable(net.web, vec![false, false]);
    let manage = net.app.manage();
    let gate = net.mock.gate("reachable", 1);
    let change = FirewallChange::Policy {
        direction: rokan_core::collect::manage::Direction::Out,
        action: rokan_core::collect::manage::PolicyAction::Reject,
    };
    assert!(manage.request_forward(net.web, change));
    manage.answer_firewall(manage.guard_state().question.unwrap().ticket, true, false);
    seconds(2).await;
    assert_eq!(state(), (false, Some("Agent busy".into())));
    net.edit([Target { target: TunnelTarget::Host }]);
    assert_eq!(net.form().error, None, "a tunnel does not go through the page");
    net.edit([Target {
        target: TunnelTarget::ThisHost,
    }]);
    gate.release();
    seconds(70).await;
    assert_eq!(state(), (true, None));
}

#[tokio::test(start_paused = true)]
async fn an_answer_for_an_earlier_choice_is_dropped() {
    let net = net().await;
    net.tunnels.open(net.web.to_string());
    net.edit([Target { target: TunnelTarget::Host }]);
    turn().await;
    let gates = [1, 2].map(|at| net.mock.gate_after(method::MANAGE, net.asked() + at));
    net.edit([Host {
        connection: net.db.to_string(),
    }]);
    turn().await;
    assert!(net.form().reading.is_some());
    net.edit([Host {
        connection: net.nas.to_string(),
    }]);
    turn().await;
    gates.iter().for_each(|gate| gate.release());
    turn().await;
    let form = net.form();
    assert_eq!(form.reading, None);
    let services: Vec<_> = form.services.iter().map(|row| row.name.as_str()).collect();
    assert_eq!(services, ["sshd", "synology"]);
    net.mock.break_agents(0, MockBreak::Refused(ManageError::Failed { message: "x".into() }));
    net.edit([Host {
        connection: net.db.to_string(),
    }]);
    turn().await;
    assert_eq!(net.form().error.as_deref(), Some("The tunnel on prod-web-01 could not be changed."));
    net.tunnels.retry();
    turn().await;
    assert_eq!((net.form().error, net.form().services.len()), (None, 2));
}

#[tokio::test(start_paused = true)]
async fn the_scenes_show_the_boards() {
    for scene in [
        MockTunnelScene::Fresh,
        MockTunnelScene::Standing,
        MockTunnelScene::Slow,
        MockTunnelScene::Failing,
    ] {
        let (app, mock, _) = make(MockScenario::Showcase).await;
        mock.set_tunnel_scene(scene);
        app.hosts().reload().await.unwrap();
        let hosts = app.hosts().names();
        let id = |name: &str| hosts.iter().find(|host| host.1 == name).unwrap().0;
        let (web, db) = (id("prod-web-01"), id("prod-db-01"));
        let lines = [web, db].into_iter().enumerate();
        let lines = lines.map(|(i, host)| {
            (
                host,
                Watched {
                    token: 1,
                    line: Line(900 + i as u64),
                },
            )
        });
        app.monitor().sessions(1000, lines.collect());
        seconds(8).await;
        let tunnels = app.tunnels();
        tunnels.open(web.to_string());
        for change in [
            Target { target: TunnelTarget::Host },
            Host { connection: db.to_string() },
            Port { text: "5432".into() },
        ] {
            tunnels.edit(change);
        }
        turn().await;
        tunnels.edit(Service {
            address: Some("127.0.0.1".into()),
            port: 5432,
        });
        let form = tunnels.form().unwrap();
        assert_eq!(
            form.preview.as_deref(),
            Some("prod-web-01:5432 → prod-db-01 127.0.0.1:5432"),
            "{scene:?}: {form:?}"
        );
        assert_eq!(form.ways.is_empty(), scene == MockTunnelScene::Standing);
        tunnels.next();
        tunnels.start();
        seconds(70).await;
        let stage = tunnels.form().unwrap().stage;
        let expected = match scene {
            MockTunnelScene::Fresh | MockTunnelScene::Standing => matches!(stage, TunnelStage::Done { .. }),
            MockTunnelScene::Slow => matches!(stage, TunnelStage::Running { slow: Some(_), .. }),
            MockTunnelScene::Failing => matches!(&stage, TunnelStage::Failed { failure, left, .. } if failure.detail.is_some() && left.is_empty()),
            _ => unreachable!(),
        };
        assert!(expected, "{scene:?}: {stage:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn windows_never_polls_docker_certs_or_tunnels() {
    let net = net().await;
    net.mock.set_windows(net.db, true);
    net.connect(2, &[]).await;
    let before = net.mock.calls().len();
    net.app.tunnels().claim_topology(true);
    net.connect(3, &[net.web, net.db]).await;
    net.app.check_certs().await;
    seconds(20).await;
    let calls = net.mock.calls().split_off(before);
    let asked = |host: Uuid| {
        let of = format!(" {host} ");
        calls
            .iter()
            .filter(|call| call.contains(&of) && !call.starts_with(method::LATENCY_CALL))
            .count()
    };
    assert!(asked(net.web) > 0 && asked(net.db) == 0, "{calls:?}");
    let containers = |host: Uuid| net.app.monitor().host(host.to_string()).unwrap().containers.len();
    assert!(containers(net.web) > 0 && containers(net.db) == 0);
}
