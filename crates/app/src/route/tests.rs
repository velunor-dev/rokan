//! In `Net` the hosts `web`, `gate` and `inner` have a running agent, `inner` is reached through `gate`, `old`
//! has an outdated agent, `db` none, and `off` is not connected.

use super::*;
use crate::app::App;
use crate::backend::mock::method;
use crate::backend::mock::{MockAgent, MockBackend, MockRoute, MockRouteScene, MockScenario, PluginScene, SHOWCASE_HOSTS};
use crate::backend::{AgentFault, Backend, Installed};
use crate::i18n::Text;
use crate::manage::{ManageSection, ManageStatus};
use crate::monitor::Watched;
use crate::testing::{Recorder, add_with_route, agent, draft, make, seconds, turn, until};
use rokan_core::collect::manage::{LoginMethod, ManageError, ManageReply, SshLink};
use rokan_core::collect::route::{RouteEnd, RouteFault, RouteHop, RouteMethod, RouteReport, RouteUpdate};
use rokan_core::connections::{AuthRef, ConnectionDraft, ProxyConfig, SecretChange};
use rokan_core::forwards::{ForwardDraft, ForwardKind};
use rokan_core::ssh::{AgentFailure, Line, ManageFault, ProxyKind};
use rokan_core::zone;
use std::collections::HashMap;
use std::net::IpAddr;
use std::time::Duration;
use uuid::Uuid;

mod networks;

const HERE: &str = "192.0.2.77";
const TCP: fn(u16) -> RouteMethod = |port| RouteMethod::Tcp { port };

struct Net {
    app: Arc<App>,
    mock: Arc<MockBackend>,
    rec: Arc<Recorder>,
    route: Arc<RouteTest>,
    web: Uuid,
    gate: Uuid,
    inner: Uuid,
    old: Uuid,
    db: Uuid,
    off: Uuid,
    proxied: Uuid,
}

type Change<'a> = &'a dyn Fn(&RouteTest);

fn host(id: Uuid) -> RoutePlace {
    RoutePlace::Host { connection: id.to_string() }
}

fn address(text: &str) -> RoutePlace {
    RoutePlace::Address { text: text.into() }
}

fn link(client: &str) -> Option<SshLink> {
    Some(SshLink {
        port: 22,
        client: client.into(),
        user: "root".into(),
        method: LoginMethod::Password,
    })
}

async fn net() -> Net {
    let (app, mock, rec) = make(MockScenario::FirstRun).await;
    let save = async |name, address, jump| add_with_route(&mock, name, address, vec![AuthRef::Agent], jump).await.id;
    let web = save("prod-web-01", "203.0.113.24", vec![]).await;
    let gate = {
        let profile = draft("prod-web-02", "203.0.113.40", vec![AuthRef::Agent], vec![]);
        let profile = ConnectionDraft { port: 2200, ..profile };
        mock.save_connection(None, profile, None, SecretChange::Keep, SecretChange::Keep)
            .await
            .unwrap()
            .id
    };
    let inner = save("app-01", "10.0.3.8", vec![gate]).await;
    let old = save("test-api-01", "203.0.113.30", vec![]).await;
    let db = save("nas-home", "203.0.113.31", vec![]).await;
    let off = save("test-worker-01", "192.0.2.18", vec![]).await;
    let proxied = {
        let profile = draft("db-01", "203.0.113.32", vec![AuthRef::Agent], vec![]);
        let proxy = ProxyConfig {
            kind: ProxyKind::Socks5,
            host: "192.0.2.53".into(),
            port: 1080,
            user: None,
        };
        let profile = ConnectionDraft { proxy: Some(proxy), ..profile };
        mock.save_connection(None, profile, None, SecretChange::Keep, SecretChange::Keep)
            .await
            .unwrap()
            .id
    };
    app.hosts().reload().await.unwrap();
    for (id, installed) in [
        (web, Installed::Running),
        (gate, Installed::Running),
        (inner, Installed::Running),
        (old, Installed::Outdated),
        (db, Installed::Absent),
        (proxied, Installed::Running),
    ] {
        mock.set_agent(id, agent(installed));
        mock.set_ssh_link(id, link(if id == inner { "203.0.113.40" } else { HERE }));
    }
    let net = Net {
        route: app.route(),
        app,
        mock,
        rec,
        web,
        gate,
        inner,
        old,
        db,
        off,
        proxied,
    };
    net.connect(1, &[web, gate, inner, old, db, proxied]);
    seconds(8).await;
    net
}

impl Net {
    fn connect(&self, seq: u64, hosts: &[Uuid]) {
        let watched = |(i, &id): (usize, &Uuid)| {
            let line = Line(seq * 100 + i as u64);
            (id, Watched { token: seq, line })
        };
        self.app
            .monitor()
            .sessions(seq, hosts.iter().enumerate().map(watched).collect::<HashMap<_, _>>());
    }

    async fn open(&self, entry: RouteEntry) {
        self.route.open(entry);
        turn().await;
    }

    async fn open_host(&self, id: Uuid) {
        self.open(RouteEntry::Host { connection: id.to_string() }).await;
    }

    async fn places(&self, start: RoutePlace, end: RoutePlace) {
        self.route.set_start(start);
        self.route.set_end(end);
        turn().await;
    }

    fn running(&self) -> Vec<MockRoute> {
        self.mock.routes().into_iter().filter(|run| run.running()).collect()
    }

    fn requests(&self) -> Vec<(Option<Uuid>, String, RouteMethod)> {
        let runs = self.running().into_iter();
        runs.map(|run| (run.host, run.request.target, run.request.method)).collect()
    }

    fn snapshot(&self) -> RouteSnapshot {
        self.route.snapshot().unwrap()
    }

    fn inspect<T>(&self, read: impl FnOnce(&Open) -> Option<T>) -> Option<T> {
        self.route.inner.state.lock().unwrap().open.as_ref().and_then(read)
    }

    fn report(&self, side: RouteSide) -> Option<RouteReport> {
        self.inspect(|open| open.runs[side as usize].as_ref()?.report.clone())
    }

    fn phase(&self, side: RouteSide) -> Option<Phase> {
        self.inspect(|open| Some(open.runs[side as usize].as_ref()?.phase))
    }

    fn agent_calls(&self, name: &str) -> usize {
        self.mock.calls().iter().filter(|call| call.starts_with(name)).count()
    }

    fn reason(&self, side: RouteSide) -> Option<Reason> {
        self.inspect(|open| self.route.inner.plan(open, side).err())
    }
}

fn hop(ttl: u8, ip: &str, received: u32, lost: u32) -> RouteHop {
    let time = (received > 0).then_some(u32::from(ttl) * 1000);
    RouteHop {
        ttl,
        addresses: ip.parse::<IpAddr>().map(|ip| (ip, received)).into_iter().collect(),
        received,
        lost,
        last: time,
        average: time,
        min: time,
        max: time,
        jitter: time,
    }
}

fn reached(target: &str, hops: Vec<RouteHop>) -> RouteReport {
    RouteReport {
        target: target.parse().unwrap(),
        end: RouteEnd::Reached,
        hops,
    }
}

fn one_hop(target: &str) -> RouteReport {
    reached(target, vec![hop(1, target, 10, 0)])
}

#[tokio::test(start_paused = true)]
async fn every_entry_fills_in_its_places() {
    let net = net().await;
    let forward = async |kind, target_port| {
        let draft = ForwardDraft {
            connection: net.web,
            name: String::new(),
            kind,
            bind: "127.0.0.1".into(),
            port: target_port + 1,
            target_host: "10.0.3.9".into(),
            target_port,
            auto_start: false,
        };
        let id = net.mock.save_forward(None, draft).await.unwrap().id.to_string();
        RouteEntry::Forward { id }
    };
    let rule = |port, tcp| RouteEntry::Firewall {
        connection: net.web.to_string(),
        address: "10.0.3.8".into(),
        port,
        tcp,
    };
    let target = |host: Option<Uuid>, port| RouteEntry::Target {
        connection: net.web.to_string(),
        host: host.map(|id| id.to_string()),
        address: "10.0.3.8".into(),
        port,
    };
    let local = forward(ForwardKind::Local, 5432).await;
    let remote = forward(ForwardKind::Remote, 8080).await;
    let dynamic = forward(ForwardKind::Dynamic, 0).await;
    net.app.forwards().reload().await.unwrap();
    let web = net.web.to_string();
    for (entry, start, end, tcp, port) in [
        (RouteEntry::Host { connection: web.clone() }, RoutePlace::Local, host(net.web), false, "22"),
        (local, host(net.web), address("10.0.3.9"), true, "5432"),
        (remote, RoutePlace::Local, address("10.0.3.9"), true, "8080"),
        (rule(443, true), host(net.web), address("10.0.3.8"), true, "443"),
        (rule(53, false), host(net.web), address("10.0.3.8"), false, "53"),
        (target(Some(net.gate), None), host(net.web), host(net.gate), false, "2200"),
        (target(Some(net.gate), Some(443)), host(net.web), host(net.gate), true, "443"),
        (target(Some(Uuid::from_u128(77)), None), host(net.web), address("10.0.3.8"), false, ""),
        (target(None, Some(443)), host(net.web), address("10.0.3.8"), true, "443"),
        (
            RouteEntry::Terminal {
                connection: net.gate.to_string(),
            },
            RoutePlace::Local,
            host(net.gate),
            true,
            "2200",
        ),
    ] {
        net.open(entry.clone()).await;
        let shown = net.snapshot();
        assert_eq!((shown.start, shown.end), (start.clone(), end), "{entry:?}");
        assert_eq!((shown.tcp, shown.port.as_str()), (tcp, port), "{entry:?}");
        let method = if tcp { TCP(port.parse().unwrap()) } else { RouteMethod::Icmp };
        let first = net.requests().into_iter().find(|run| host_place(run.0) == start).unwrap();
        assert_eq!(first.2, method, "{entry:?}");
    }
    net.route.close();
    net.open(dynamic).await;
    assert!(net.route.snapshot().is_none(), "a dynamic forward has no target");
    let names = |choices: Vec<RouteChoice>| choices.into_iter().map(|choice| (choice.name, choice.connected)).collect::<Vec<_>>();
    net.open_host(net.off).await;
    let shown = net.snapshot();
    let on = |name: &str| (name.to_owned(), Some(false));
    assert_eq!(shown.starts[0].place, RoutePlace::Local);
    let english = net.inspect(|open| Some(net.route.inner.view(open, "en"))).unwrap();
    assert_eq!(english.starts[0].name, "Local", "the same name on both systems");
    assert_eq!(names(shown.starts)[1..], ["app-01", "db-01", "prod-web-01", "prod-web-02"].map(on));
    assert_eq!(
        names(shown.ends)[1..],
        ["app-01", "db-01", "nas-home", "prod-web-01", "prod-web-02", "test-api-01", "test-worker-01"].map(on)
    );
}

fn host_place(id: Option<Uuid>) -> RoutePlace {
    id.map_or(RoutePlace::Local, host)
}

#[tokio::test(start_paused = true)]
async fn the_last_jump_becomes_the_start_when_it_is_ready() {
    let net = net().await;
    for ready in [true, false] {
        if !ready {
            net.connect(2, &[net.inner]);
            seconds(2).await;
        }
        net.open_host(net.inner).await;
        assert_eq!(net.snapshot().start, if ready { host(net.gate) } else { RoutePlace::Local });
        assert_eq!(net.inspect(|open| Some(open.moved)), Some(ready));
        let from = ready.then_some(net.gate);
        assert!(net.requests().contains(&(from, "10.0.3.8".into(), RouteMethod::Icmp)));
    }
}

#[tokio::test(start_paused = true)]
async fn the_way_back() {
    let net = net().await;
    let run = |from: Uuid, target: &str, method| Ok((Some(from), target.to_owned(), method));
    net.open_host(net.web).await;
    for (start, end, tcp, expected) in [
        (RoutePlace::Local, host(net.off), false, Err(Reason::Offline)),
        (RoutePlace::Local, host(net.db), false, Err(Reason::NeedsAgent)),
        (RoutePlace::Local, host(net.old), false, Err(Reason::NeedsUpdate)),
        (RoutePlace::Local, address("198.51.100.9"), false, Err(Reason::NotHost)),
        (host(net.web), address("198.51.100.9"), true, Err(Reason::NotHost)),
        (RoutePlace::Local, host(net.web), false, run(net.web, HERE, RouteMethod::Icmp)),
        (RoutePlace::Local, host(net.web), true, run(net.web, HERE, RouteMethod::Icmp)),
        (host(net.gate), host(net.web), false, run(net.web, "203.0.113.40", RouteMethod::Icmp)),
        (host(net.gate), host(net.web), true, run(net.web, "203.0.113.40", TCP(2200))),
        (host(net.gate), RoutePlace::Local, true, Ok((None, "203.0.113.40".into(), TCP(2200)))),
    ] {
        net.route.set_port("443".into());
        net.route.set_tcp(tcp);
        net.places(start.clone(), end.clone()).await;
        let requests = net.requests();
        assert_eq!(requests.len(), 1 + usize::from(expected.is_ok()), "{start:?} {end:?}: {requests:?}");
        match expected {
            Ok(back) => assert!(requests.contains(&back), "{back:?} in {requests:?}"),
            Err(reason) => assert_eq!(net.reason(RouteSide::Back), Some(reason), "{start:?} {end:?}"),
        }
    }
    net.mock.set_ssh_link(net.web, None);
    net.open_host(net.web).await;
    assert_eq!(net.phase(RouteSide::Back), Some(Phase::NoAddress));
}

#[tokio::test(start_paused = true)]
async fn the_address_family_is_the_one_of_a_direct_connection() {
    use rokan_core::collect::route::IpFamily;
    let net = net().await;
    net.mock.set_ssh_link(net.web, link("2001:db8::5"));
    net.mock.set_ssh_link(net.gate, link("::ffff:192.0.2.77"));
    for (id, family) in [
        (net.web, Some(IpFamily::V6)),
        (net.gate, Some(IpFamily::V4)),
        (net.inner, None),
        (net.off, None),
    ] {
        net.open_host(id).await;
        let target = net.app.hosts().endpoint(id).unwrap().host;
        let run = net.running().into_iter().find(|run| run.request.target == target).unwrap();
        assert_eq!(run.request.family, family, "{target}");
    }
    net.open_host(net.web).await;
    net.connect(2, &[]);
    net.route.restart();
    turn().await;
    let runs = net.running();
    assert_eq!((runs.len(), runs[0].request.family), (1, None), "the connection is gone");
}

#[tokio::test(start_paused = true)]
async fn closing_stops_both_runs() {
    for action in ["close", "lock", "quit"] {
        let net = net().await;
        net.app.set_password(None, "pw".into()).await.unwrap();
        net.open_host(net.web).await;
        assert_eq!(net.running().len(), 2);
        match action {
            "close" => net.route.close(),
            "lock" => net.app.lock().await,
            _ => net.app.shutdown(),
        }
        until(action, || net.running().is_empty()).await;
        assert!(net.route.snapshot().is_none(), "{action}");
        if action != "close" {
            net.open_host(net.web).await;
            assert!(net.route.snapshot().is_none(), "opened after {action}");
        }
        assert_eq!(net.mock.routes().len(), 2);
    }
}

#[tokio::test(start_paused = true)]
async fn an_old_run_cannot_write_into_the_new_one() {
    let net = net().await;
    net.open_host(net.web).await;
    let number = net.inspect(|open| Some(open.runs[0].as_ref()?.number)).unwrap();
    net.route.set_end(host(net.gate));
    turn().await;
    net.route.inner.receive(number, RouteUpdate::Report(one_hop("203.0.113.24")));
    assert_eq!(net.report(RouteSide::Out), None);
    let run = net.running().into_iter().find(|run| run.host.is_none()).unwrap();
    run.send(RouteUpdate::Report(one_hop("203.0.113.40")));
    turn().await;
    assert_eq!(net.report(RouteSide::Out), Some(one_hop("203.0.113.40")));
}

#[tokio::test(start_paused = true)]
async fn changing_a_place_starts_again() {
    let net = net().await;
    net.open_host(net.web).await;
    let changes: [(&str, Change, usize); 10] = [
        ("end", &|route| route.set_end(host(net.gate)), 2),
        ("same end", &|route| route.set_end(host(net.gate)), 0),
        ("start", &|route| route.set_start(host(net.web)), 2),
        ("swap", &RouteTest::swap, 2),
        ("method", &|route| route.set_tcp(true), 2),
        ("port", &|route| route.set_port(" 443 ".into()), 2),
        ("same port", &|route| route.set_port("443".into()), 0),
        ("address", &|route| route.set_end(address(" example.com ")), 1),
        ("blank address", &|route| route.set_end(address("  ")), 0),
        ("no swap", &RouteTest::swap, 0),
    ];
    for (what, change, new) in changes {
        let before = net.mock.routes();
        change(&net.route);
        turn().await;
        let after = net.mock.routes();
        assert_eq!(after.len() - before.len(), new, "{what}");
        assert_eq!(before.iter().any(MockRoute::running), new == 0, "{what}");
    }
    let shown = net.snapshot();
    assert_eq!((shown.start, shown.end, shown.can_swap), (host(net.gate), address("example.com"), false));
    net.route.stop();
    until("stopped", || net.running().is_empty()).await;
    assert!(!net.snapshot().running);
    net.route.restart();
    turn().await;
    assert_eq!(net.requests(), [(Some(net.gate), "example.com".into(), TCP(443))]);
}

#[tokio::test(start_paused = true)]
async fn bad_ports_and_equal_places_do_not_start() {
    let net = net().await;
    net.open_host(net.web).await;
    net.route.set_tcp(true);
    for port in ["0", "65536", "x", ""] {
        net.route.set_port(port.into());
        turn().await;
        let shown = net.snapshot();
        assert_eq!((shown.port.as_str(), shown.port_valid, shown.running), (port, false, false));
        assert!(net.running().is_empty(), "{port}");
        net.route.set_port("65535".into());
        turn().await;
        assert_eq!(net.running().len(), 2);
    }
    for (start, end) in [(RoutePlace::Local, RoutePlace::Local), (host(net.web), host(net.web))] {
        net.places(start.clone(), end.clone()).await;
        assert!(net.running().is_empty(), "{start:?} {end:?}");
        assert!(!net.snapshot().running);
    }
}

#[tokio::test(start_paused = true)]
async fn a_report_no_agent_would_send_ends_the_run() {
    use RouteSide::Back;
    let net = net().await;
    let farthest = |count: u8, addresses: u8| {
        let mut report = path(RouteEnd::Reached, &vec![(HERE, 10, 0); count.into()]);
        report.hops[0].addresses = (0..addresses).map(|n| ([192, 0, 2, n].into(), 1)).collect();
        report
    };
    let numbered = |ttls: [u8; 2]| reached(HERE, ttls.map(|ttl| hop(ttl, HERE, 10, 0)).into());
    net.open_host(net.web).await;
    net.answer(Back, farthest(30, 4)).await;
    assert_eq!((net.phase(Back), net.report(Back)), (Some(Phase::Running), Some(farthest(30, 4))));
    for report in [
        path(RouteEnd::Reached, &[(HERE, u32::MAX, 1), (HERE, 10, 0)]),
        farthest(31, 1),
        farthest(1, 5),
        numbered([0, 1]),
        numbered([1, 3]),
    ] {
        net.route.restart();
        turn().await;
        let run = net.run(Back);
        run.send(RouteUpdate::Report(report));
        turn().await;
        net.view();
        assert!(!run.running());
        assert_eq!(net.report(Back), None);
    }
}

#[tokio::test(start_paused = true)]
async fn a_lost_host_keeps_the_last_result() {
    let net = net().await;
    net.open_host(net.web).await;
    let last = one_hop(HERE);
    for run in net.running() {
        run.send(RouteUpdate::Report(last.clone()));
    }
    turn().await;
    let back = net.running().into_iter().find(|run| run.host == Some(net.web)).unwrap();
    back.end(Err(ManageFault::Unavailable));
    net.connect(2, &[]);
    seconds(3).await;
    assert_eq!((net.phase(RouteSide::Back), net.report(RouteSide::Back)), (Some(Phase::Lost), Some(last)));
    assert_eq!(net.phase(RouteSide::Out), Some(Phase::Running), "the way out goes on");
    net.connect(3, &[net.web]);
    seconds(8).await;
    assert_eq!(net.phase(RouteSide::Back), Some(Phase::Lost), "only a click tries again");
    net.route.retry(RouteSide::Back);
    turn().await;
    assert_eq!(net.phase(RouteSide::Back), Some(Phase::Running));
    assert_eq!(net.running().len(), 2);

    for (seq, end, text, action) in [(4, net.gate, "", None), (6, net.db, "nas-home 未安装 agent", Some(RouteAction::InstallAgent))] {
        net.connect(seq, &[net.web]);
        net.places(host(net.web), host(end)).await;
        seconds(8).await;
        net.answer(RouteSide::Out, one_hop("203.0.113.40")).await;
        net.run(RouteSide::Out).end(Err(ManageFault::Unavailable));
        net.connect(seq + 1, &[end]);
        net.route.stop();
        seconds(8).await;
        let card = net.card(RouteSide::Back);
        assert_eq!((card.text.as_str(), card.action), (text, action), "the start is gone");
    }
}

#[tokio::test(start_paused = true)]
async fn a_full_server_can_be_tried_again() {
    let net = net().await;
    net.open_host(net.web).await;
    let back = net.running().into_iter().find(|run| run.host == Some(net.web)).unwrap();
    back.end(Err(ManageFault::Busy));
    turn().await;
    assert_eq!(net.phase(RouteSide::Back), Some(Phase::Busy));
    net.route.retry(RouteSide::Back);
    turn().await;
    assert_eq!(net.phase(RouteSide::Back), Some(Phase::Running));
    assert_eq!(net.mock.routes().len(), 3, "the way out was left alone");
}

#[tokio::test(start_paused = true)]
async fn an_incompatible_agent_is_updated_and_asked_again() {
    use RouteSide::Back;
    let net = net().await;
    let old = |upgrade| MockAgent {
        upgrade,
        ..agent(Installed::Outdated)
    };
    let refuse = |run: MockRoute| run.end(Err(ManageFault::Invalid));
    let old_form = |run: MockRoute| {
        run.send(RouteUpdate::Report(path(RouteEnd::Searching, &[("", 0, 0)])));
        run.send_bytes(br#"{"data":{"report":{"target":"192.0.2.77","end":"searching","hops":[{"ttl":1,"addresses":["203.0.113.1"],"received":1,"lost":0,"last":1,"average":1,"min":1,"max":1,"jitter":0}]}},"truncated":false}"#);
    };
    let update = async || net.app.monitor().install_agent(net.web.to_string()).await;
    for (line, monitored) in [(10, true), (20, false)] {
        net.app.monitor().set_enabled(monitored).await.unwrap();
        net.mock.set_agent(net.web, agent(Installed::Running));
        net.connect(line, &[net.web]);
        net.open_host(net.web).await;
        seconds(8).await;
        for answer in [&refuse as &dyn Fn(MockRoute), &old_form] {
            net.mock.set_agent(net.web, old(Ok(())));
            let upgrades = net.agent_calls("agent_upgrade");
            net.route.restart();
            turn().await;
            answer(net.run(Back));
            seconds(3).await;
            assert_eq!(net.agent_calls("agent_upgrade"), upgrades + 1);
            assert_eq!(net.phase(Back), Some(Phase::Running), "asked again after the update");
        }

        net.mock.set_agent(net.web, old(Err(AgentFault::Other)));
        net.route.restart();
        turn().await;
        refuse(net.run(Back));
        seconds(3).await;
        let card = net.card(Back);
        assert_eq!(
            (card.text.as_str(), card.action),
            ("prod-web-01 的 agent 需要更新", Some(RouteAction::UpdateAgent))
        );
        net.mock.set_agent(net.web, old(Ok(())));
        update().await.unwrap();
        seconds(3).await;
        assert_eq!(net.phase(Back), Some(Phase::Running), "the button updated it");

        net.route.restart();
        turn().await;
        for _ in 0..2 {
            refuse(net.run(Back));
            seconds(3).await;
        }
        let count = net.mock.routes().len();
        assert_eq!(net.phase(Back), Some(Phase::Outdated), "nothing newer is there");
        assert_eq!(net.card(Back).action, Some(RouteAction::UpdateAgent));
        seconds(5).await;
        assert_eq!(net.mock.routes().len(), count, "it is not asked over and over");
        for (seq, other) in [(line + 1, true), (line + 2, false)] {
            let watched = |id, token| {
                (
                    id,
                    Watched {
                        token,
                        line: Line(token * 100),
                    },
                )
            };
            let hosts = [Some(watched(net.web, line)), other.then(|| watched(net.gate, seq))];
            net.app.monitor().sessions(seq, hosts.into_iter().flatten().collect());
            net.app.bench().availability(net.gate.to_string());
            seconds(8).await;
        }
        assert_eq!(net.mock.routes().len(), count, "another host does not matter");
        net.mock.set_agent(net.web, old(Ok(())));
        let gate = net.mock.gate(method::AGENT_UPGRADE, net.agent_calls("agent_upgrade") as u32 + 1);
        update().await.unwrap();
        gate.entered().await;
        seconds(2).await;
        gate.release();
        seconds(3).await;
        assert_eq!(net.phase(Back), Some(Phase::Running), "the button looks first");
    }
    let late = |run: MockRoute| run.send_bytes(&ManageReply::<()>::Error(ManageError::Timeout).encode().unwrap());
    for end in [&refuse as &dyn Fn(MockRoute), &late] {
        net.answer(Back, one_hop(HERE)).await;
        end(net.run(Back));
        turn().await;
        assert_eq!(net.phase(Back), Some(Phase::Lost), "it understood the request");
        net.route.retry(Back);
        turn().await;
    }
}

#[tokio::test(start_paused = true)]
async fn an_update_of_the_other_server_does_not_end_the_wait() {
    use RouteSide::Back;
    let net = net().await;
    let asked = || net.mock.routes().iter().filter(|run| run.host == Some(net.gate)).count();
    let update = async |id: Uuid| {
        net.mock.set_agent(
            id,
            MockAgent {
                upgrade: Ok(()),
                ..agent(Installed::Outdated)
            },
        );
        let gate = net.mock.gate(method::AGENT_UPGRADE, net.agent_calls("agent_upgrade") as u32 + 1);
        net.app.monitor().install_agent(id.to_string()).await.unwrap();
        gate.entered().await;
        seconds(3).await;
        gate.release();
        seconds(3).await;
    };
    net.open_host(net.web).await;
    net.places(host(net.web), host(net.gate)).await;
    for _ in 0..2 {
        net.run(Back).end(Err(ManageFault::Invalid));
        seconds(3).await;
    }
    let count = asked();
    update(net.web).await;
    assert_eq!((asked(), net.phase(Back)), (count, Some(Phase::Outdated)), "the start was updated");
    update(net.gate).await;
    assert_eq!((asked(), net.phase(Back)), (count + 1, Some(Phase::Running)), "its own agent was updated");
}

#[tokio::test(start_paused = true)]
async fn a_failed_look_at_the_agent_can_be_tried_again() {
    use RouteSide::{Back, Out};
    let net = net().await;
    net.app.monitor().set_enabled(false).await.unwrap();
    let fail = async |seq| {
        let failing = MockAgent {
            probe: Err(AgentFault::Paused),
            ..agent(Installed::Running)
        };
        net.mock.set_agent(net.web, failing);
        net.connect(seq, &[net.web]);
        seconds(5).await;
    };
    let shown = |side| {
        let view = net.view();
        let card = view.missing.map(|page| (page.title, page.action));
        card.unwrap_or_else(|| (view.cards[side as usize].text.clone(), view.cards[side as usize].action))
    };
    let pending = |action| ("prod-web-01 的 agent 未就绪".to_owned(), action);
    net.open_host(net.web).await;
    for (seq, start, end, side, count) in [
        (2, host(net.web), RoutePlace::Local, Out, 2),
        (3, host(net.web), address("198.51.100.9"), Out, 1),
        (4, RoutePlace::Local, host(net.web), Back, 2),
    ] {
        fail(seq).await;
        net.places(start.clone(), end.clone()).await;
        seconds(5).await;
        assert_eq!(shown(side), pending(Some(RouteAction::Retry)), "{start:?} {end:?}");
        assert!(net.view().starts.iter().any(|choice| choice.place == host(net.web)));
        net.mock.set_agent(net.web, agent(Installed::Running));
        let asked = net.agent_calls("agent_probe");
        seconds(5).await;
        assert_eq!(net.agent_calls("agent_probe"), asked, "only a click looks again");
        net.route.retry(side);
        seconds(3).await;
        assert_eq!(net.running().len(), count, "{start:?} {end:?}");
    }

    net.places(host(net.web), address("198.51.100.9")).await;
    net.answer(Out, one_hop("198.51.100.9")).await;
    net.run(Out).end(Err(ManageFault::Unavailable));
    net.connect(5, &[]);
    seconds(2).await;
    fail(6).await;
    assert_eq!(shown(Back), ("终点不是已连接的主机，无法测回程".into(), None), "the end has no agent");
    assert_eq!(shown(Out), ("prod-web-01 已断开 · 保留断开前的结果".into(), Some(RouteAction::Retry)));
    net.mock.set_agent(net.web, agent(Installed::Running));
    net.route.retry(Out);
    seconds(3).await;
    assert_eq!(net.running().len(), 1, "tried again after the connection was lost");

    net.places(RoutePlace::Local, host(net.web)).await;
    fail(7).await;
    net.route.restart();
    seconds(610).await;
    assert_eq!(shown(Back), pending(None), "no time is left");
}

#[tokio::test(start_paused = true)]
async fn trying_one_side_again_leaves_the_other_agent_alone() {
    use RouteSide::{Back, Out};
    let net = net().await;
    net.app.monitor().set_enabled(false).await.unwrap();
    let failing = MockAgent {
        probe: Err(AgentFault::Paused),
        ..agent(Installed::Running)
    };
    net.mock.set_agent(net.gate, failing);
    net.connect(2, &[net.web, net.gate]);
    net.open_host(net.web).await;
    net.places(host(net.web), host(net.gate)).await;
    seconds(5).await;
    net.run(Out).end(Err(ManageFault::Busy));
    turn().await;
    assert_eq!([Out, Back].map(|side| net.card(side).action), [Some(RouteAction::Retry); 2]);
    net.mock.set_agent(net.gate, agent(Installed::Outdated));
    let asked = || {
        net.mock
            .calls()
            .iter()
            .filter(|call| call.starts_with("agent_") && call.contains(&net.gate.to_string()))
            .count()
    };
    let before = asked();
    net.route.retry(Out);
    seconds(3).await;
    assert_eq!((net.phase(Out), asked()), (Some(Phase::Running), before));
    net.route.retry(Back);
    seconds(3).await;
    assert!(asked() > before, "its own button");
}

#[tokio::test(start_paused = true)]
async fn the_lists_ask_no_other_host() {
    let net = net().await;
    net.app.monitor().set_enabled(false).await.unwrap();
    let old = MockAgent {
        upgrade: Ok(()),
        ..agent(Installed::Outdated)
    };
    net.mock.set_agent(net.old, old);
    net.connect(2, &[net.web, net.old]);
    let before = net.mock.calls().len();
    let asked = || {
        let calls = net.mock.calls().split_off(before);
        calls.into_iter().filter(|call| call.starts_with("agent_")).collect::<Vec<_>>()
    };
    net.open_host(net.off).await;
    seconds(3).await;
    let starts: Vec<_> = net.snapshot().starts.into_iter().skip(1).map(|choice| choice.name).collect();
    assert_eq!(starts, ["prod-web-01", "test-api-01"], "not known yet");
    assert_eq!(asked(), [""; 0]);
    net.route.set_end(host(net.web));
    seconds(3).await;
    let web = format!("agent_probe {}", net.web);
    assert_eq!((asked(), net.running().len()), (vec![web.clone()], 2));
    net.route.set_start(host(net.old));
    seconds(3).await;
    let old = ["agent_probe", "agent_upgrade", "agent_probe"].map(|call| format!("{call} {}", net.old));
    assert_eq!(asked(), [&[web], &old[..]].concat());
    assert_eq!(net.running().len(), 2);
}

#[tokio::test(start_paused = true)]
async fn a_host_that_becomes_ready_joins_the_test() {
    let net = net().await;
    net.open_host(net.off).await;
    net.mock.set_agent(net.off, agent(Installed::Running));
    net.mock.set_ssh_link(net.off, link(HERE));
    assert_eq!(net.requests(), [(None, "192.0.2.18".into(), RouteMethod::Icmp)]);
    net.connect(2, &[net.off]);
    seconds(8).await;
    assert_eq!(net.running().len(), 2);
    net.route.stop();
    net.places(host(net.db), RoutePlace::Local).await;
    assert_eq!((net.running().len(), net.reason(RouteSide::Out)), (0, Some(Reason::Offline)));
}

#[tokio::test(start_paused = true)]
async fn at_most_four_updates_a_second_are_told() {
    use crate::app::ModelId;
    let net = net().await;
    net.open_host(net.web).await;
    let told = || net.rec.changed().into_iter().filter(|model| *model == ModelId::Route).count();
    seconds(2).await;
    let quiet = told();
    seconds(5).await;
    assert_eq!(told() - quiet, 5, "the clock");
    let before = told();
    for i in 0..100 {
        for run in net.running() {
            run.send(RouteUpdate::Report(reached(HERE, vec![hop(1, HERE, i, 0)])));
        }
        tokio::time::advance(Duration::from_millis(50)).await;
        turn().await;
    }
    let count = told() - before;
    assert!((15..=20).contains(&count), "{count} in five seconds");
    net.route.stop();
    seconds(1).await;
    let stopped = told();
    seconds(5).await;
    assert_eq!(told(), stopped, "nothing to tell after the end");
}

type Told = (String, bool, Option<RouteAction>);

impl Net {
    fn view(&self) -> RouteSnapshot {
        self.inspect(|open| Some(self.route.inner.view(open, "zh-Hans"))).unwrap()
    }

    fn card(&self, side: RouteSide) -> RouteCard {
        self.view().cards.remove(side as usize)
    }

    fn hint(&self, side: RouteSide) -> Option<Told> {
        self.route.select(side);
        self.view().hint.map(|hint| (hint.text, hint.warning, hint.action))
    }

    fn copied(&self) -> String {
        self.route.copy_text()
    }

    fn run(&self, side: RouteSide) -> MockRoute {
        let shown = self.view();
        let from = if side == RouteSide::Out { shown.start } else { shown.end };
        self.running().into_iter().find(|run| host_place(run.host) == from).unwrap()
    }

    async fn answer(&self, side: RouteSide, report: RouteReport) {
        self.run(side).send(RouteUpdate::Report(report));
        turn().await;
    }

    async fn answer_as(&self, side: RouteSide, scene: MockRouteScene) {
        self.answer(side, scene.report(side == RouteSide::Back, RouteMethod::Icmp)).await;
    }
}

fn path(end: RouteEnd, hops: &[(&str, u32, u32)]) -> RouteReport {
    RouteReport {
        end,
        ..reached(
            hops.iter().rev().find(|hop| !hop.0.is_empty()).map_or("203.0.113.24", |hop| hop.0),
            (1..).zip(hops).map(|(ttl, &(ip, received, lost))| hop(ttl, ip, received, lost)).collect(),
        )
    }
}

#[tokio::test(start_paused = true)]
async fn hints() {
    use MockRouteScene::*;
    use RouteSide::{Back, Out};
    let net = net().await;
    let note = |text: &str| Some((text.to_owned(), false, None));
    let warning = |text: &str| Some((text.to_owned(), true, None));
    net.open_host(net.web).await;

    net.route.set_end(address("db.example.com"));
    turn().await;
    net.answer(Out, one_hop("198.18.0.23")).await;
    let fake = warning("域名解析到代理软件的占位地址 198.18.0.23，以下结果不是真实线路。");
    assert_eq!(net.hint(Out), fake);
    net.route.set_end(address("198.18.0.23"));
    turn().await;
    net.answer(Out, one_hop("198.18.0.23")).await;
    assert_eq!(net.hint(Out), None, "the address was asked for");

    let router = ("192.168.1.1", 10, 0);
    for (what, end, hops, proxy) in [
        ("board", "8.8.8.8", &[router, ("8.8.8.8", 10, 0)][..], true),
        ("same network", "10.0.5.9", &[router, ("10.0.5.9", 10, 0)], false),
        ("the router", "192.168.1.1", &[router], false),
        (
            "a public router before",
            "203.0.113.9",
            &[router, ("198.51.100.1", 10, 0), ("203.0.113.9", 10, 0)],
            false,
        ),
        (
            "four hops",
            "203.0.113.9",
            &[router, ("", 0, 10), ("100.64.0.1", 10, 0), ("203.0.113.9", 10, 0)],
            false,
        ),
    ] {
        net.route.set_end(address(end));
        turn().await;
        net.answer(Out, path(RouteEnd::Reached, hops)).await;
        let expected = warning("本地网络中的代理接管了到此地址的连接，以下结果不是真实线路。");
        assert_eq!(net.hint(Out), expected.filter(|_| proxy), "{what}");
    }

    net.open_host(net.inner).await;
    assert_eq!(net.hint(Out), note("此主机经跳板机 prod-web-02 连接，起点已设为该跳板机。"));
    net.route.set_start(RoutePlace::Local);
    turn().await;
    net.answer_as(Out, Cut).await;
    let direct = note("此主机经跳板机 prod-web-02 连接，以下是本机直连的线路，不是实际连接的线路。");
    assert_eq!(net.hint(Out), direct, "comes before the break");
    assert_eq!(net.hint(Back), note("回程终点是跳板机 prod-web-02 的地址，不是本机。"));
    net.route.swap();
    turn().await;
    assert_eq!(net.hint(Out), note("终点是跳板机 prod-web-02 的地址，不是本机。"));
    net.open_host(net.proxied).await;
    assert_eq!(net.hint(Out), note("此主机经代理连接，以下是不经代理的线路。"));
    assert_eq!(net.hint(Back), note("回程终点是代理的地址，不是本机。"));

    net.open_host(net.web).await;
    net.answer_as(Out, Home).await;
    assert_eq!(net.hint(Out), note("第 6 跳丢包而终点没有丢包，通常是该路由器限制回应，不影响连接。"));
    let bench = net.app.bench();
    bench
        .start(net.web.to_string(), vec![crate::bench::BenchItem::Cpu], String::new())
        .await
        .unwrap();
    assert_eq!(net.hint(Out), warning("prod-web-01 正在进行基准测试，延迟和丢包会偏高。"));
    bench.cancel(net.web.to_string());
    seconds(2).await;

    net.answer_as(Out, Silent).await;
    let silent = |action| Some(("终点没有回应 ICMP，主机可能禁止了 ping。".to_owned(), false, action));
    assert_eq!(net.hint(Out), silent(Some(RouteAction::UseTcp)));
    net.answer(Back, Silent.report(false, RouteMethod::Icmp)).await;
    assert_eq!(net.hint(Back), silent(None), "nothing listens on this computer");
    net.answer(Out, path(RouteEnd::Silent, &[("192.168.1.1", 2, 0), ("", 0, 2)])).await;
    assert_eq!(net.hint(Out), None, "two rounds");

    net.answer_as(Back, Home).await;
    assert_eq!(net.hint(Back), warning("丢包从第 5 跳开始，一直延续到终点。"));
    let through = |sixth, end| {
        let [a, b, c, d] = ["198.51.100.1", "198.51.100.2", "198.51.100.3", "198.51.100.4"].map(|ip| (ip, 10, 0));
        let lossy = |ip, lost| (ip, 10 - lost, lost);
        path(
            RouteEnd::Reached,
            &[
                a,
                b,
                c,
                d,
                lossy("198.51.100.5", 3),
                lossy("198.51.100.6", sixth),
                lossy("198.51.100.7", 3),
                end,
            ],
        )
    };
    for (what, report, expected) in [
        ("hop 6 loses nothing", through(0, (HERE, 9, 1)), warning("丢包从第 7 跳开始，一直延续到终点。")),
        ("hop 6 is silent", through(10, (HERE, 9, 1)), warning("丢包从第 5 跳开始，一直延续到终点。")),
        ("nine shots, loss at the end", through(1, (HERE, 8, 1)), None),
        ("nine shots, loss on the way", through(1, (HERE, 9, 0)), None),
    ] {
        net.answer(Back, report).await;
        assert_eq!(net.hint(Back), expected, "{what}");
    }

    net.route.set_tcp(true);
    turn().await;
    net.answer_as(Out, Cut).await;
    let cut = note("第 5 跳之后没有任何回应，线路在此处中断，或之后的路由器和主机都不回应。");
    assert_eq!(net.hint(Out), cut);
    net.answer(Out, path(RouteEnd::Blocked, &[router, ("198.51.100.1", 10, 0)])).await;
    assert_eq!(net.hint(Out), note("第 2 跳报告无法到达终点，线路在此处中断。"));
    let far = |last| path(RouteEnd::Silent, &[&[router; 29][..], &[last]].concat());
    for tcp in [true, false] {
        net.route.set_tcp(tcp);
        turn().await;
        net.answer(Out, far(("198.51.100.1", 1, 2))).await;
        assert_eq!(net.hint(Out), note("已测到第 30 跳，仍未到达终点。"));
        net.answer(Out, far(("", 0, 3))).await;
        let cut = note("第 29 跳之后没有任何回应，线路在此处中断，或之后的路由器和主机都不回应。");
        assert_eq!(net.hint(Out), if tcp { cut } else { silent(Some(RouteAction::UseTcp)) });
    }

    net.route.set_port("0".into());
    net.route.set_tcp(true);
    for start in [RoutePlace::Local, host(net.db)] {
        net.places(start.clone(), host(net.web)).await;
        assert_eq!(net.view().missing.is_some(), start != RoutePlace::Local);
        for side in [Out, Back] {
            assert_eq!(net.hint(side), warning("端口须为 1–65535"), "{start:?}");
        }
    }
    net.route.set_tcp(false);
    assert_eq!(net.hint(Out), None, "ICMP has no port");
}

#[test]
fn silent_hops_fold() {
    use RouteEnd::{Reached, Searching, Silent};
    let (up, quiet, waiting) = (("198.51.100.1", 3, 0), ("", 0, 3), ("", 0, 0));
    for (end, hops, expected) in [
        (Reached, &[up, quiet, up][..], &["1", "2", "3"][..]),
        (Reached, &[up, quiet, quiet, up], &["1", "2–3", "4"]),
        (Reached, &[quiet, quiet, up, quiet, up], &["1–2", "3", "4", "5"]),
        (Silent, &[up, up, quiet, quiet, quiet, quiet, quiet], &["1", "2", "3–30"]),
        (Silent, &[quiet, quiet, quiet, quiet, quiet], &["1–30"]),
        (Silent, &[up; 29], &["28", "29", "30"]),
        (Silent, &[up; 30], &["29", "30"]),
        (Searching, &[up, quiet, quiet, waiting, waiting], &["1", "2–3"]),
        (Searching, &[up, waiting, up], &["1", "2", "3"]),
    ] {
        let rows = view::rows(&path(end, hops), &|ip| ip.to_string(), &Names::default(), "zh-Hans");
        let labels: Vec<_> = rows.iter().map(|row| row.hop.as_str()).collect();
        assert!(labels.ends_with(expected), "{end:?} {hops:?}: {labels:?}");
        for row in &rows {
            assert_eq!(row.silent, row.address == "无回应", "{row:?}");
        }
        assert_eq!(rows.last().unwrap().end, end == Reached);
    }
}

#[test]
fn loss_never_rounds_to_none_or_all() {
    for (received, lost, expected) in [
        (10, 0, "0%"),
        (999, 1, "1%"),
        (28, 20, "42%"),
        (97, 3, "3%"),
        (1, 999, "99%"),
        (u32::MAX / 2, 1, "1%"),
    ] {
        let report = reached(HERE, vec![hop(1, HERE, received, lost)]);
        let row = view::rows(&report, &|ip| ip.to_string(), &Names::default(), "zh-Hans").remove(0);
        assert_eq!((row.loss.as_str(), row.loss_warning, row.lossless), (expected, lost > 0, lost == 0));
    }
}

#[tokio::test(start_paused = true)]
async fn rows_name_every_address_and_time() {
    let net = net().await;
    net.open_host(net.web).await;
    net.answer_as(RouteSide::Out, MockRouteScene::Home).await;
    let rows = net.view().rows;
    let fourth = RouteRow {
        hop: "4".into(),
        address: "202.97.12.9".into(),
        others: 1,
        addresses: "202.97.12.9　回应 98\n202.97.12.13　回应 2".into(),
        loss: "0%".into(),
        lossless: true,
        average: "8.2".into(),
        min: "7.9".into(),
        max: "9.6".into(),
        jitter: "0.4".into(),
        ..RouteRow::default()
    };
    assert_eq!(rows[3], fourth);
    assert_eq!((rows[5].loss.as_str(), rows[5].loss_warning, rows[5].addresses.as_str()), ("42%", false, ""));
    assert!(rows[2].silent && !rows[2].lossless, "nothing is known");
    assert_eq!(rows.iter().filter(|row| row.end).count(), 1);
    assert_eq!(
        net.inspect(|open| Some(net.route.inner.view(open, "ru").rows[3].average.clone())).unwrap(),
        "8,2"
    );
}

#[tokio::test(start_paused = true)]
async fn copied_text_hides_this_computer() {
    let net = net().await;
    net.app.set_password(None, "pw".into()).await.unwrap();
    let here = Text::new("session-local").render(&i18n::current());
    let hops = |end| path(RouteEnd::Reached, &[("10.0.0.1", 10, 0), (HERE, 10, 0), ("", 0, 10), (end, 9, 1)]);
    for (client, hidden) in [
        (HERE, true),
        ("2001:db8::5", true),
        ("::ffff:192.0.2.77", true),
        ("192.168.1.20", false),
        ("100.64.3.9", false),
        ("169.254.0.7", false),
        ("fd00::5", false),
    ] {
        net.mock.set_ssh_link(net.web, link(client));
        net.open_host(net.web).await;
        assert!(net.view().copy_note.is_none(), "no result yet");
        let client = client.trim_start_matches("::ffff:");
        net.answer(RouteSide::Back, hops(client)).await;
        let text = net.copied();
        assert_eq!(text.contains(client), !hidden, "{text}");
        assert!(text.contains(&format!("prod-web-01 → {} · ", if hidden { &here } else { client })), "{text}");
        assert!(text.contains("10.0.0.1 "), "{text}");
        assert_eq!(text.matches("ICMP").count(), 2, "only one side has a result: {text}");
        assert!(net.view().copy_note.is_none(), "{client} was told");
    }

    let new = "192.0.2.78";
    let hides = |what: &str| {
        let text = net.copied();
        assert!(!text.contains(HERE) && !text.contains(new) && text.contains(&here), "{what}: {text}");
        assert!(net.view().copy_note.is_none(), "{what}");
    };
    net.mock.set_ssh_link(net.web, link(HERE));
    net.open_host(net.web).await;
    net.answer(RouteSide::Out, hops("203.0.113.24")).await;
    net.run(RouteSide::Back).end(Err(ManageFault::Unavailable));
    net.connect(2, &[]);
    seconds(2).await;
    hides("disconnected");
    net.mock.set_ssh_link(net.web, link(new));
    net.connect(3, &[net.web]);
    seconds(8).await;
    net.route.retry(RouteSide::Back);
    turn().await;
    net.answer(RouteSide::Back, hops(new)).await;
    hides("tried again from another address");
    net.mock.set_ssh_link(net.web, None);
    net.run(RouteSide::Back).end(Err(ManageFault::Unavailable));
    turn().await;
    net.route.retry(RouteSide::Back);
    turn().await;
    hides("tried again and not told");
    net.app.hosts().delete(vec![net.web.to_string()], vec![]).await.unwrap();
    hides("the host is gone");

    for (start, end) in [
        (RoutePlace::Local, host(net.off)),
        (RoutePlace::Local, address("198.51.100.9")),
        (RoutePlace::Local, host(net.inner)),
        (host(net.proxied), address("198.51.100.9")),
    ] {
        net.connect(4, &[net.gate, net.inner, net.proxied]);
        net.open_host(net.gate).await;
        seconds(8).await;
        net.places(start.clone(), end.clone()).await;
        assert!(net.view().copy_note.is_none(), "no result yet");
        net.answer(RouteSide::Out, hops("203.0.113.40")).await;
        assert!(net.view().copy_note.is_some(), "{start:?} {end:?}");
        assert!(net.copied().contains(HERE), "what the round before learned is gone");
    }

    net.app.lock().await;
    assert_eq!(net.route.copy_text(), "");
    net.app.unlock("pw".into()).await;
    assert_eq!(net.route.copy_text(), "");
}

#[tokio::test(start_paused = true)]
async fn copied_text_hides_a_host_named_by_this_address() {
    use RouteSide::{Back, Out};
    let net = net().await;
    let named = add_with_route(&net.mock, HERE, "203.0.113.50", vec![AuthRef::Agent], vec![]).await.id;
    net.app.hosts().reload().await.unwrap();
    net.mock.set_agent(named, agent(Installed::Running));
    net.mock.set_ssh_link(named, link(HERE));
    net.connect(2, &[net.web, named]);
    net.open_host(net.web).await;
    seconds(8).await;
    net.places(host(named), host(net.web)).await;
    net.answer(Out, one_hop("203.0.113.24")).await;
    net.answer(Back, one_hop("203.0.113.50")).await;
    for connected in [true, false] {
        if !connected {
            for side in [Out, Back] {
                net.run(side).end(Err(ManageFault::Unavailable));
            }
            net.connect(3, &[]);
            seconds(2).await;
        }
        let text = net.copied();
        assert_eq!(text.matches("ICMP").count(), 3, "both sides are there: {text}");
        assert!(!text.contains(HERE), "connected: {connected}: {text}");
        assert!(net.card(Out).text.starts_with(HERE), "the dialog shows the name");
    }
}

#[tokio::test(start_paused = true)]
async fn copied_text_is_a_table() {
    crate::testing::set_clock(1_800_000_000_000);
    let net = net().await;
    net.open_host(net.web).await;
    net.places(host(net.web), address(HERE)).await;
    net.answer(RouteSide::Out, one_hop(HERE)).await;
    let time = crate::format::date_time(1_800_000_008, &zone::system());
    let expected = format!(
        "prod-web-01 → 本机 · ICMP · {time}\n\n\
         去程 · ICMP · prod-web-01 → 本机 · 跳数 1 · 丢包 0% · 1 ms\n\
         跳  地址  丢包  平均 ms  最低 ms  最高 ms  抖动 ms  网络\n\
         1   本机    0%      1.0      1.0      1.0      1.0\n"
    );
    assert_eq!(net.inspect(|open| Some(net.route.inner.copy(open, "zh-Hans"))).unwrap(), expected);
}

#[tokio::test(start_paused = true)]
async fn every_card_state() {
    use MockRouteScene::*;
    use RouteAction::*;
    use RouteSide::{Back, Out};
    let net = net().await;
    let check = |what: &str, side, method: &str, text: &str, (loss, value): (Option<&str>, &str), action: Option<RouteAction>| {
        let card = net.card(side);
        let expected = RouteCard {
            side,
            method: method.into(),
            text: text.into(),
            loss: loss.map(str::to_owned),
            error: what.starts_with("error"),
            value: value.into(),
            busy: what == "start",
            action,
            installing: false,
            failure: (action == Some(UpdateAgent)).then(|| Text::new("monitor-agent-failed-other").render("zh-Hans")),
        };
        assert_eq!(card, expected, "{what}");
    };
    net.open_host(net.web).await;
    check("start", Out, "ICMP", "本机 → 203.0.113.24", (None, ""), None);
    net.answer_as(Out, Home).await;
    check("normal", Out, "ICMP", "本机 → 203.0.113.24 · 跳数 12 · 丢包 0%", (None, "32 ms"), None);
    let mut lossy = Home.report(false, RouteMethod::Icmp);
    let end = lossy.hops.last_mut().unwrap();
    (end.received, end.lost, end.average) = (92, 8, Some(36_400));
    net.answer(Out, lossy).await;
    check("loss", Out, "ICMP", "本机 → 203.0.113.24 · 跳数 12", (Some("丢包 8%"), "36 ms"), None);
    net.answer_as(Out, Silent).await;
    check("silent", Out, "ICMP", "本机 → 203.0.113.24 · 终点无回应", (None, "—"), None);
    net.answer_as(Back, Home).await;
    net.run(Back).end(Err(ManageFault::Unavailable));
    net.connect(2, &[]);
    turn().await;
    check("lost", Back, "ICMP", "prod-web-01 已断开 · 保留断开前的结果", (None, "47 ms"), None);
    net.connect(3, &[net.web, net.gate, net.inner, net.old, net.db]);
    seconds(8).await;

    net.route.set_port("8443".into());
    net.route.set_tcp(true);
    turn().await;
    let closed = RouteReport {
        end: RouteEnd::Refused,
        ..Home.report(false, RouteMethod::Icmp)
    };
    net.answer(Out, closed).await;
    check("closed", Out, "TCP 8443", "本机 → 203.0.113.24 · 跳数 12 · 端口关闭", (None, "32 ms"), None);
    net.answer(Out, Cut.report(false, TCP(8443))).await;
    check("cut", Out, "TCP 8443", "本机 → 192.0.2.18 · 未到达终点", (None, "—"), None);

    net.route.set_tcp(false);
    net.places(RoutePlace::Local, address("db.example.com")).await;
    check("not a host", Back, "", "终点不是已连接的主机，无法测回程", (None, ""), None);
    for (fault, text, action) in [
        (RouteFault::Resolve, "无法解析 db.example.com", Retry),
        (RouteFault::Address, "db.example.com 不是单台主机的地址", Retry),
        (RouteFault::Network, "无法发送到 db.example.com，网络不可用或没有到此地址的路由", Retry),
        (RouteFault::Denied, "系统不允许以 ICMP 测试，可改用 TCP", UseTcp),
    ] {
        net.run(Out).send(RouteUpdate::Failed(fault));
        net.run(Out).end(Ok(()));
        turn().await;
        check("error", Out, "ICMP", text, (None, ""), Some(action));
        net.route.retry(Out);
        turn().await;
    }
    net.places(host(net.web), RoutePlace::Local).await;
    net.run(Out).send(RouteUpdate::Failed(RouteFault::Denied));
    net.run(Out).end(Ok(()));
    turn().await;
    check("error, no TCP", Out, "ICMP", "系统不允许以 ICMP 测试", (None, ""), Some(Retry));
    net.places(host(net.web), address("db.example.com")).await;
    net.run(Out).end(Err(ManageFault::Busy));
    turn().await;
    check("error busy", Out, "ICMP", "主机忙，已有其他测试在运行", (None, ""), Some(Retry));

    for (id, text, action) in [
        (net.off, "连接 test-worker-01 后可测回程", None),
        (net.db, "nas-home 未安装 agent", Some(InstallAgent)),
        (net.old, "test-api-01 的 agent 需要更新", Some(UpdateAgent)),
    ] {
        net.open_host(id).await;
        check("no way back", Back, "", text, (None, ""), action);
    }
    net.open_host(net.db).await;
    net.route.swap();
    turn().await;
    let shown = net.view();
    let missing = shown.missing.unwrap();
    assert_eq!((missing.title.as_str(), missing.action), ("nas-home 未安装 agent", Some(InstallAgent)));
    assert_eq!(missing.text, "从主机发起的路由测试由 agent 执行。起点改为本机时不需要。");
    assert_eq!((shown.cards.len(), shown.status_text.as_str()), (0, ""));
}

#[tokio::test(start_paused = true)]
async fn both_sides_share_ten_minutes() {
    use RouteSide::Back;
    let net = net().await;
    let shown = || (net.running().len(), net.view().status_text);
    let is = |count: usize, status: &str| (count, status.to_owned());
    net.open_host(net.web).await;
    seconds(48).await;
    assert_eq!(shown(), is(2, "进行中 · 48 秒"));
    net.run(Back).end(Err(ManageFault::Busy));
    seconds(12).await;
    assert_eq!(shown(), is(1, "进行中 · 1 分 0 秒"));
    assert_eq!(net.card(Back).action, Some(RouteAction::Retry));
    seconds(480).await;
    net.route.retry(Back);
    turn().await;
    assert_eq!(shown(), is(2, "进行中 · 9 分 0 秒"), "tried again");
    net.run(Back).end(Err(ManageFault::Busy));
    seconds(62).await;
    assert_eq!(shown(), is(0, "已停止 · 10 分钟"));
    assert_eq!(net.card(Back).action, None, "no time is left");
    net.route.retry(Back);
    turn().await;
    assert_eq!(shown(), is(0, "已停止 · 10 分钟"));

    net.route.restart();
    seconds(7).await;
    net.route.stop();
    seconds(5).await;
    assert_eq!(shown(), is(0, "已停止 · 7 秒"));

    net.mock.set_agent(net.off, agent(Installed::Running));
    net.mock.set_ssh_link(net.off, link(HERE));
    net.open_host(net.off).await;
    seconds(540).await;
    net.connect(2, &[net.off]);
    seconds(10).await;
    assert_eq!(shown(), is(2, "进行中 · 9 分 10 秒"), "the way back joined");
    seconds(52).await;
    assert_eq!(shown(), is(0, "已停止 · 10 分钟"));

    net.connect(3, &[]);
    net.places(host(net.off), RoutePlace::Local).await;
    seconds(700).await;
    assert_eq!(shown(), is(0, ""), "it waits for its start");
    net.connect(4, &[net.off]);
    seconds(10).await;
    assert_eq!(shown().0, 2);
    seconds(580).await;
    assert_eq!(shown().0, 2, "the time began with the first run");
    seconds(20).await;
    assert_eq!(shown(), is(0, "已停止 · 10 分钟"));
}

#[tokio::test(start_paused = true)]
async fn the_end_of_the_time_is_told_when_nothing_runs() {
    use crate::app::ModelId;
    use RouteSide::Out;
    let net = net().await;
    let told = || net.rec.changed().into_iter().filter(|model| *model == ModelId::Route).count();
    net.open_host(net.web).await;
    for stopped in [false, true] {
        net.places(RoutePlace::Local, address("db.example.com")).await;
        net.route.restart();
        turn().await;
        net.run(Out).send(RouteUpdate::Failed(RouteFault::Resolve));
        net.run(Out).end(Ok(()));
        turn().await;
        if stopped {
            net.route.stop();
        }
        seconds(5).await;
        let before = told();
        seconds(590).await;
        assert_eq!((told(), net.card(Out).action), (before, Some(RouteAction::Retry)));
        seconds(10).await;
        assert_eq!((told(), net.card(Out).action), (before + 1, None), "stopped: {stopped}");
        seconds(10).await;
        assert_eq!(told(), before + 1);
    }
}

#[tokio::test(start_paused = true)]
async fn only_the_side_whose_update_failed_says_so() {
    use crate::app::ModelId;
    use RouteSide::{Back, Out};
    let net = net().await;
    let update = Some(RouteAction::UpdateAgent);
    let upgrade = |id, failure| {
        let upgrade = Err(AgentFault::Failed(failure));
        net.mock.set_agent(
            id,
            MockAgent {
                upgrade,
                ..agent(Installed::Outdated)
            },
        );
        net.mock.gate(method::AGENT_UPGRADE, net.agent_calls("agent_upgrade") as u32 + 1)
    };
    let told = || net.rec.changed().into_iter().filter(|model| *model == ModelId::Route).count();
    let sentence = |id: &'static str| Some(Text::new(id).render("zh-Hans"));
    let shown = |side| {
        let card = net.card(side);
        (card.action, card.installing, card.failure)
    };
    net.mock.set_route_scene(MockRouteScene::Refused);
    net.open_host(net.web).await;
    net.places(host(net.web), host(net.gate)).await;
    seconds(3).await;
    assert_eq!([shown(Out), shown(Back)], [(update, false, None), (update, false, None)]);

    let gate = upgrade(net.gate, AgentFailure::Upload);
    net.route.install_agent(Back).await;
    assert!(shown(Back).1 && !shown(Out).1);
    gate.entered().await;
    seconds(2).await;
    assert!(shown(Back).1 && !shown(Out).1);
    gate.release();
    seconds(2).await;
    assert_eq!(shown(Back), (update, false, sentence("monitor-agent-failed-upload")));
    assert_eq!(shown(Out), (update, false, None), "another host");

    let page = || {
        let page = net.view().missing.unwrap();
        (page.action, page.installing, page.failure)
    };
    for (failure, text) in [
        (AgentFailure::Checksum, "monitor-agent-failed-checksum"),
        (AgentFailure::Execute, "monitor-agent-failed-execute"),
        (AgentFailure::Execute, "monitor-agent-failed-execute"),
    ] {
        upgrade(net.web, failure).release();
        net.route.install_agent(Out).await;
        let before = told();
        turn().await;
        seconds(2).await;
        assert_eq!(page(), (update, false, sentence(text)));
        assert!(told() > before, "{text}");
    }
    let gate = upgrade(net.web, AgentFailure::Upload);
    net.app.monitor().install_agent(net.web.to_string()).await.unwrap();
    gate.entered().await;
    assert_eq!(page(), (None, true, None), "started elsewhere");
    gate.release();
}

#[tokio::test(start_paused = true)]
async fn a_refused_installation_is_told_only_in_its_own_dialog() {
    use RouteSide::{Back, Out};
    let (app, mock, _) = make(MockScenario::Management).await;
    app.hosts().reload().await.unwrap();
    mock.set_route_scene(MockRouteScene::Refused);
    let (web, other) = (SHOWCASE_HOSTS[0], SHOWCASE_HOSTS[4]);
    let watched = |line| Watched { token: 1, line: Line(line) };
    app.monitor().sessions(1, [(web, watched(1)), (other, watched(2))].into());
    seconds(8).await;
    assert!(mock.set_plugin_scene(web, PluginScene::Running));
    let manage = app.manage();
    manage.watch(web.to_string());
    until("agent", || manage.state().status == ManageStatus::Available).await;
    manage.select_section(ManageSection::Plugins);
    manage.refresh(false).wait().await;
    let route = app.route();
    let open = async || {
        route.open(RouteEntry::Host { connection: web.to_string() });
        route.set_start(host(other));
        seconds(3).await;
    };
    let cards = || [Out, Back].map(|side| route.snapshot().unwrap().cards.remove(side as usize));
    let failures = || cards().map(|card| card.failure);
    let refused = [None, Some("A plugin task of PostgreSQL is running".to_owned())];
    for _ in 0..2 {
        open().await;
        assert_eq!(cards().map(|card| card.action), [Some(RouteAction::UpdateAgent); 2]);
        assert_eq!(failures(), [None, None], "a new dialog");
        route.install_agent(Back).await;
        assert_eq!(failures(), refused);
        seconds(3).await;
        assert_eq!(failures(), refused, "it stays");
        route.close();
    }
    open().await;
    route.install_agent(Back).await;
    assert_eq!(failures(), refused);
    manage.unwatch();
    assert!(mock.set_plugin_scene(web, PluginScene::None));
    let failing = MockAgent {
        upgrade: Err(AgentFault::Failed(AgentFailure::Upload)),
        ..agent(Installed::Outdated)
    };
    mock.set_agent(web, failing);
    app.monitor().install_agent(web.to_string()).await.unwrap();
    seconds(3).await;
    let upload = Text::new("monitor-agent-failed-upload").render("en");
    assert_eq!(failures(), [None, Some(upload)], "an attempt from another page");
    route.install_agent(Back).await;
    assert_eq!(
        cards().map(|card| (card.installing, card.failure)),
        [(false, None), (true, None)],
        "the next attempt"
    );
}

#[tokio::test(start_paused = true)]
async fn what_can_be_done_now() {
    use RouteSide::Out;
    let net = net().await;
    let report = |report| net.run(Out).send(RouteUpdate::Report(report));
    let go = |start, end| {
        net.route.set_start(start);
        net.route.set_end(end);
    };
    let (local, web, there) = (RoutePlace::Local, host(net.web), address("198.51.100.9"));
    net.open_host(net.web).await;
    for (what, change, restart, copy) in [
        ("nothing answered yet", &(|| ()) as &dyn Fn(), false, false),
        ("no hop was asked yet", &|| report(path(RouteEnd::Searching, &[("", 0, 0)])), false, false),
        ("a row", &|| report(one_hop("203.0.113.24")), false, true),
        ("stopped", &|| net.route.stop(), true, true),
        ("started again", &|| net.route.restart(), false, false),
        (
            "only the side that is not selected",
            &|| net.run(RouteSide::Back).send(RouteUpdate::Report(one_hop(HERE))),
            false,
            true,
        ),
        ("no answer from any hop", &|| go(local.clone(), there.clone()), false, false),
        ("thirty silent hops", &|| report(path(RouteEnd::Silent, &[("", 0, 3)])), false, true),
        ("from a server", &|| go(web.clone(), there.clone()), false, false),
        ("failed", &|| net.run(Out).end(Err(ManageFault::Busy)), true, false),
        ("an invalid port that is not used", &|| net.route.set_port("0".into()), false, false),
        ("the same, stopped", &|| net.route.stop(), true, false),
        ("an invalid port", &|| net.route.set_tcp(true), false, false),
        ("a valid port", &|| net.route.set_port("443".into()), false, false),
        ("equal ends", &|| go(web.clone(), web.clone()), false, false),
        ("no address", &|| go(web.clone(), address("")), false, false),
        ("no agent at the start", &|| go(host(net.db), there.clone()), false, false),
        (
            "no agent at the end",
            &|| {
                go(local.clone(), host(net.db));
                net.route.stop()
            },
            true,
            false,
        ),
        ("from a server again", &|| go(web.clone(), there.clone()), false, false),
        ("a result", &|| report(one_hop("198.51.100.9")), false, true),
        (
            "a result of a host that is gone",
            &|| {
                net.run(Out).end(Err(ManageFault::Unavailable));
                net.connect(2, &[])
            },
            false,
            true,
        ),
    ] {
        change();
        turn().await;
        seconds(1).await;
        let shown = net.view();
        assert_eq!((shown.can_restart, shown.can_copy), (restart, copy), "{what}");
        assert_eq!(net.copied().lines().count() > 4, copy, "{what}: {}", net.copied());
    }
}
