//! In `Net` the hosts `web`, `api` and `db` have a running agent, `nas` has none and `old` an outdated one, `off` is
//! not connected. The clock starts 30 seconds into a minute.

use super::LatencyFormChange::*;
use super::alerts::Alerts;
use super::poll::Link;
use super::view::{Series, delay_text, loss_text};
use super::*;
use crate::app::App;
use crate::backend::Installed;
use crate::backend::mock::{MockBackend, MockLatency, MockLatencyScene, MockScenario, method};
use crate::layout::LayoutEdit;
use crate::monitor::Watched;
use crate::testing::{add_with_route, agent, make, seconds, set_clock, turn};
use rokan_core::collect::latency::{LatencyLayer, LatencyPoint, LatencyRow, LatencyState, LatencyTarget};
use rokan_core::collect::manage::ManageRequest;
use rokan_core::collect::route::{RouteFault, RouteMethod};
use rokan_core::connections::AuthRef;
use rokan_core::ssh::{Line, ManageFault};
use std::collections::HashSet;
use std::time::Duration;

const T: u64 = 1_796_000_400;
const NOW: u64 = T + 30;

const SPELLINGS: [(&str, &str); 3] = [("WWW.Example.org", "www.example.org"), ("::ffff:192.0.2.1", "192.0.2.1"), ("0:0::1", "::1")];

struct Net {
    app: Arc<App>,
    mock: Arc<MockBackend>,
    latency: Arc<Latency>,
    web: Uuid,
    api: Uuid,
    db: Uuid,
    nas: Uuid,
    old: Uuid,
    off: Uuid,
}

fn target(address: &str) -> LatencyTarget {
    LatencyTarget {
        id: 0,
        address: address.into(),
        host: None,
        label: None,
        method: RouteMethod::Icmp,
        alert_loss: Some(10),
        alert_delay: None,
    }
}

fn point(at: u64, received: u16, lost: u16, average: u32) -> LatencyPoint {
    let reply = |value| if received == 0 { 0 } else { value };
    LatencyPoint {
        at,
        received,
        lost,
        min: reply(average - average / 10),
        average: reply(average),
        max: reply(average + average / 5),
        jitter: reply(average / 20),
    }
}

fn minutes(from: u64, count: u64, average: u32) -> Vec<LatencyPoint> {
    (0..count).map(|i| point(from + i * 60, 12, 0, average)).collect()
}

async fn net() -> Net {
    let (app, mock, _) = make(MockScenario::FirstRun).await;
    set_clock(NOW * 1000);
    let save = async |name, address| add_with_route(&mock, name, address, vec![AuthRef::Agent], vec![]).await.id;
    let net = Net {
        web: save("prod-web-01", "203.0.113.24").await,
        api: save("test-api-01", "192.0.2.17").await,
        db: save("prod-db-01", "203.0.113.31").await,
        nas: save("nas-home", "198.51.100.8").await,
        old: save("pi-lab", "198.51.100.9").await,
        off: save("test-worker-01", "192.0.2.18").await,
        latency: app.latency(),
        app,
        mock,
    };
    net.app.hosts().reload().await.unwrap();
    for (id, installed) in [
        (net.web, Installed::Running),
        (net.api, Installed::Running),
        (net.db, Installed::Running),
        (net.nas, Installed::Absent),
        (net.old, Installed::Outdated),
    ] {
        net.agent(id, installed);
    }
    net
}

impl Net {
    fn agent(&self, id: Uuid, installed: Installed) {
        self.mock.set_agent(id, agent(installed));
    }

    async fn connect(&self, seq: u64, hosts: &[Uuid]) {
        let line = |i: usize| Line(seq * 100 + i as u64);
        let hosts = hosts.iter().enumerate().map(|(i, &id)| (id, Watched { token: seq, line: line(i) }));
        self.app.monitor().sessions(seq, hosts.collect());
        seconds(8).await;
    }

    fn add(&self, host: Uuid, target: LatencyTarget, fine: Vec<LatencyPoint>) -> u32 {
        self.mock.edit_latency(host, |agent| {
            let added = agent.add(target);
            added.row.last = fine.last().filter(|last| last.received > 0).map(|last| last.average);
            added.fine = fine;
            added.row.target.id
        })
    }

    fn requests(&self, host: Uuid) -> Vec<ManageRequest> {
        self.mock.edit_latency(host, |agent| std::mem::take(&mut agent.requests))
    }

    fn panel(&self, host: Uuid) -> LatencyPanel {
        self.latency.panel(host.to_string())
    }

    fn agent_calls(&self, host: Uuid) -> usize {
        let call = format!("{} {host}", method::LATENCY_CALL);
        self.mock.calls().iter().filter(|made| made.starts_with(&call)).count()
    }

    fn link<T>(&self, host: Uuid, read: impl FnOnce(&Link) -> T) -> T {
        read(&self.latency.inner.lock().links[&host])
    }

    async fn start(&self, form: LatencyFormTarget) {
        self.latency.open_form(self.web.to_string(), form);
        turn().await;
    }

    fn form(&self) -> LatencyForm {
        self.latency.form().unwrap()
    }

    fn edit(&self, changes: impl IntoIterator<Item = LatencyFormChange>) {
        changes.into_iter().for_each(|change| self.latency.edit_form(change));
    }

    async fn save(&self) {
        self.latency.save_form();
        turn().await;
    }

    fn targets(&self, host: Uuid) -> Vec<LatencyTarget> {
        let rows = |agent: &mut MockLatency| agent.targets.iter().map(|target| target.row.target.clone()).collect();
        self.mock.edit_latency(host, rows)
    }

    fn averages(&self, host: Uuid) -> Vec<Option<f32>> {
        let points = self.panel(host).expanded.unwrap().chart.points;
        points.into_iter().map(|point| point.average).collect()
    }
}

fn list(after: u64) -> ManageRequest {
    ManageRequest::LatencyList { after }
}

fn history(requests: Vec<ManageRequest>) -> Vec<(LatencyLayer, u64)> {
    let asked = |request| {
        if let ManageRequest::LatencyHistory { layer, after, .. } = request {
            Some((layer, after))
        } else {
            None
        }
    };
    requests.into_iter().filter_map(asked).collect()
}

#[tokio::test(start_paused = true)]
async fn a_host_is_asked_as_often_as_it_needs() {
    let net = net().await;
    net.add(net.web, target("192.0.2.1"), minutes(T - 300, 5, 40_000));
    net.connect(1, &[net.web, net.api, net.nas, net.old]).await;
    let count = |host| net.requests(host).len();
    assert_eq!([net.web, net.api, net.nas, net.old].map(count), [1, 1, 0, 0]);
    seconds(120).await;
    assert_eq!([net.web, net.api, net.nas, net.old].map(count), [2, 0, 0, 0], "with targets");
    seconds(300).await;
    assert_eq!([net.web, net.api].map(count), [5, 1], "without");
    net.latency.claim(net.api.to_string());
    assert_eq!(net.latency.mock_claims(), [net.api.to_string()]);
    turn().await;
    assert_eq!(count(net.api), 1, "a claim asks at once");
    seconds(60).await;
    assert_eq!([net.web, net.api].map(count), [1, 6], "shown");
    net.latency.release(net.api.to_string());
    assert!(net.latency.mock_claims().is_empty());
    seconds(60).await;
    assert_eq!(count(net.api), 0);
}

#[tokio::test(start_paused = true)]
async fn an_installation_asks_at_once_and_a_refusal_only_when_the_agent_changes() {
    let net = net().await;
    net.mock.edit_latency(net.web, |agent| agent.fault = Some(ManageFault::Invalid));
    net.latency.claim(net.web.to_string());
    net.latency.claim(net.nas.to_string());
    net.connect(1, &[net.web, net.nas, net.old]).await;
    let missing = |host| net.panel(host).missing.map(|missing| (missing.text, missing.action));
    let probes = || {
        net.mock
            .calls()
            .iter()
            .filter(|call| **call == format!("{} {}", method::AGENT_PROBE, net.web))
            .count()
    };
    let looked = probes();
    assert_eq!(looked, 2, "once more after the refusal");
    seconds(120).await;
    assert_eq!(net.requests(net.web).len(), 1);
    assert_eq!(probes(), looked, "looked at again once");
    let old = Some((
        "This version of the agent is too old for latency monitoring.".into(),
        Some(RouteAction::UpdateAgent),
    ));
    assert_eq!((missing(net.web), missing(net.old)), (old.clone(), old));
    assert_eq!(
        missing(net.nas),
        Some(("Latency is monitored by the agent.".into(), Some(RouteAction::InstallAgent)))
    );
    assert_eq!(missing(net.off).unwrap().0, "test-worker-01 is not connected");
    net.agent(net.nas, Installed::Running);
    net.latency.install_agent(net.nas.to_string()).await;
    seconds(2).await;
    assert_eq!(net.requests(net.nas).len(), 1);
    assert_eq!(missing(net.nas), None);
}

#[tokio::test(start_paused = true)]
async fn one_request_at_a_time_and_none_after_the_lock() {
    let net = net().await;
    let id = net.add(net.web, target("192.0.2.1"), minutes(T - 300, 5, 40_000));
    net.latency.claim(net.web.to_string());
    let gate = net.mock.gate(method::LATENCY_CALL, 1);
    net.connect(1, &[net.web]).await;
    net.latency.expand(net.web.to_string(), Some(id));
    net.latency.set_range(net.web.to_string(), LatencyRange::Day);
    seconds(30).await;
    assert_eq!(net.agent_calls(net.web), 1);
    assert!(net.panel(net.web).loading);
    gate.release();
    turn().await;
    assert!(net.agent_calls(net.web) > 1);
    assert_eq!(net.panel(net.web).count, 1);

    net.app.set_password(None, "pw".into()).await.unwrap();
    net.app.lock().await;
    turn().await;
    let calls = net.agent_calls(net.web);
    seconds(120).await;
    assert_eq!(net.agent_calls(net.web), calls);
    assert_eq!(net.panel(net.web), LatencyPanel::default());
    assert!(net.latency.inner.lock().links.is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_cell_waits_for_the_model_without_the_lock_slot() {
    let net = net().await;
    let (latency, from, to) = (net.latency.clone(), net.web.to_string(), net.api.to_string());
    let core = net.latency.inner.core.clone();
    let (tell, told) = std::sync::mpsc::channel();
    let held = net.latency.inner.lock();
    let cell = std::thread::spawn(move || latency.cell(from, to));
    std::thread::sleep(Duration::from_millis(100));
    std::thread::spawn(move || tell.send(core.unlocked().is_some()));
    let free = told.recv_timeout(Duration::from_secs(5));
    drop(held);
    assert!(cell.join().unwrap().is_some());
    assert_eq!(free, Ok(true));
}

#[tokio::test(start_paused = true)]
async fn only_new_minutes_are_asked_for() {
    for skew in [0, 3600] {
        let net = net().await;
        let there = |at: u64| at.saturating_add_signed(skew);
        net.mock.edit_latency(net.web, |agent| agent.skew = skew);
        let id = net.add(net.web, target("192.0.2.1"), minutes(there(T - 4200), 70, 40_000));
        net.latency.claim(net.web.to_string());
        net.connect(1, &[net.web]).await;
        net.latency.expand(net.web.to_string(), Some(id));
        assert_eq!(net.requests(net.web)[0], list(0));
        let chart = net.panel(net.web).expanded.unwrap().chart;
        assert_eq!(
            (chart.start, chart.end, chart.step),
            ((T - 3600) as i64, T as i64, 60),
            "local times, skew {skew}"
        );
        net.mock
            .edit_latency(net.web, |agent| agent.targets[0].fine.push(point(there(T), 12, 0, 80_000)));
        seconds(60).await;
        assert!(net.requests(net.web).contains(&list(there(T - 60))));
        let averages = net.averages(net.web);
        assert_eq!((averages.len(), averages[58], averages[59]), (60, Some(40.0), Some(80.0)));
        assert_eq!(net.link(net.web, |link| link.rows()[0].recent.len()), 60);

        net.mock.edit_latency(net.web, |agent| {
            agent.revision += 1;
            agent.targets[0].fine = vec![point(there(T), 12, 0, 20_000)];
        });
        seconds(12).await;
        let requests = net.requests(net.web);
        assert_eq!(requests[requests.len() - 2..], [list(there(T)), list(0)], "another revision");
        assert_eq!(net.averages(net.web).into_iter().flatten().collect::<Vec<_>>(), [20.0]);
        net.connect(2, &[net.web]).await;
        assert_eq!(net.requests(net.web)[0], list(0), "another connection");
    }
}

#[tokio::test(start_paused = true)]
async fn history_is_kept_only_for_what_is_shown() {
    let net = net().await;
    let id = net.add(net.web, target("192.0.2.1"), minutes(T - 7200, 120, 40_000));
    let web = || net.web.to_string();
    net.latency.claim(web());
    net.connect(1, &[net.web]).await;
    net.latency.expand(web(), Some(id));
    net.latency.set_range(web(), LatencyRange::Day);
    turn().await;
    assert_eq!(history(net.requests(net.web)), [(LatencyLayer::Fine, 0)]);
    assert!(!net.panel(net.web).expanded.unwrap().loading);
    net.latency.set_range(web(), LatencyRange::Week);
    seconds(61).await;
    assert_eq!(history(net.requests(net.web)), [(LatencyLayer::Fine, T - 60)], "the same layer");
    net.mock.edit_latency(net.web, |agent| agent.epoch = 9);
    seconds(61).await;
    assert_eq!(
        history(net.requests(net.web)),
        [(LatencyLayer::Fine, T - 60), (LatencyLayer::Fine, 0)],
        "another epoch"
    );
    net.latency.set_range(web(), LatencyRange::Quarter);
    turn().await;
    assert_eq!(history(net.requests(net.web)), [(LatencyLayer::Coarse, 0)]);
    let held = || net.latency.inner.lock().histories.len();
    assert_eq!(held(), 1);
    net.latency.release(web());
    turn().await;
    assert_eq!(held(), 0);
}

#[tokio::test(start_paused = true)]
async fn a_history_that_cannot_be_read_says_so_and_is_tried_again() {
    let net = net().await;
    let id = net.add(net.web, target("192.0.2.1"), minutes(T - 7200, 30, 40_000));
    let web = || net.web.to_string();
    let fail = |fault| net.mock.edit_latency(net.web, |agent| agent.history_fault = fault);
    let shown = || {
        let detail = net.panel(net.web).expanded.unwrap();
        let points = detail.chart.points.iter().filter(|point| !point.gap).count();
        (detail.loading, detail.note, points)
    };
    let failed = || (false, Some("Operation timed out".into()), 0);
    net.latency.claim(web());
    net.connect(1, &[net.web]).await;
    net.latency.expand(web(), Some(id));
    fail(Some(ManageFault::Timeout));
    net.latency.set_range(web(), LatencyRange::Quarter);
    turn().await;
    assert_eq!(shown(), failed());
    fail(None);
    seconds(30).await;
    assert_eq!(history(net.requests(net.web)), [(LatencyLayer::Coarse, 0)]);
    seconds(31).await;
    assert_eq!((history(net.requests(net.web)), shown()), (vec![(LatencyLayer::Coarse, 0)], (false, None, 0)));

    net.latency.set_range(web(), LatencyRange::Day);
    turn().await;
    fail(Some(ManageFault::Timeout));
    seconds(61).await;
    assert_eq!(shown(), (false, None, 6), "what is there stays");
    net.mock.edit_latency(net.web, |agent| agent.revision += 1);
    seconds(11).await;
    assert_eq!(shown(), failed(), "it may be of another target");
    fail(None);
    seconds(61).await;
    assert_eq!(shown(), (false, None, 6));
    net.requests(net.web);
    net.mock.edit_latency(net.web, |agent| agent.skew = -600);
    seconds(11).await;
    assert_eq!(history(net.requests(net.web)), [(LatencyLayer::Fine, 0)], "the clock was set back");
}

#[tokio::test(start_paused = true)]
async fn old_values_go_when_the_agent_no_longer_answers() {
    let net = net().await;
    let api = LatencyTarget {
        host: Some(net.api.to_string()),
        ..target("192.0.2.17")
    };
    let id = net.add(net.web, api, minutes(T - 300, 30, 40_000));
    net.connect(1, &[net.web, net.api]).await;
    net.latency.set_source(net.web.to_string(), Some(id));
    let missing = |host| net.panel(host).missing.map(|missing| (missing.text, missing.action));
    let widget = || net.latency.source(net.web.to_string()).delay.unwrap().text;
    let row = || {
        let hosts = [net.web, net.api].map(|id| id.to_string()).to_vec();
        net.latency.matrix(hosts).rows.remove(0)
    };
    let fail = |fault| [net.web, net.api].map(|host| net.mock.edit_latency(host, |agent| agent.fault = fault));
    let failed = Some(("Operation timed out".to_owned(), Some(RouteAction::Retry)));
    fail(Some(ManageFault::Timeout));
    seconds(70).await;
    assert_eq!((missing(net.web), widget().as_str()), (None, "40 ms"));
    seconds(120).await;
    assert_eq!((missing(net.web), widget().as_str()), (failed.clone(), "—"));
    assert_eq!((row().missing.unwrap().action, row().cells), (Some(RouteAction::Retry), vec![]));
    seconds(115).await;
    assert!(!net.requests(net.api).is_empty());
    assert_eq!(missing(net.api), None, "a single failure");
    seconds(60).await;
    assert_eq!(missing(net.api), failed);
    fail(None);
    seconds(61).await;
    assert_eq!((missing(net.web), widget().as_str(), missing(net.api)), (None, "40 ms", None));
}

#[tokio::test(start_paused = true)]
async fn a_deleted_host_is_not_asked_although_it_is_connected() {
    let net = net().await;
    let lossy = (0..60).map(|i| point(T - 300 + i * 60, 10, 2, 40_000)).collect();
    net.add(net.web, target("192.0.2.1"), lossy);
    net.connect(1, &[net.web]).await;
    assert!(net.app.monitor().has_alerts());
    net.app.hosts().delete(vec![net.web.to_string()], vec![]).await.unwrap();
    seconds(1).await;
    net.requests(net.web);
    seconds(120).await;
    assert_eq!(net.requests(net.web), []);
    assert!(!net.app.monitor().has_alerts());
}

#[test]
fn points_are_gathered_in_equal_parts() {
    let hole = |from: u64, to: u64| minutes(from, (to - from) / 60, 10_000);
    let series = Series::new(&minutes(T - 3600, 60, 10_000), NOW, LatencyRange::Hour);
    let total = series.total();
    assert_eq!((total.average(), total.received, total.lost), (Some(10_000), 720, 0));
    let points = series.chart(0, "en").points;
    assert!(points.len() == 60 && points.iter().all(|dot| !dot.gap));

    let mut day = hole(T - 86_400, T - 7200);
    day.extend(hole(T - 4800, T));
    let chart = Series::new(&day, NOW, LatencyRange::Day).chart(0, "en");
    let gaps: Vec<_> = chart.points.iter().filter(|dot| dot.gap).map(|dot| dot.at as u64).collect();
    assert_eq!(chart.points.len(), 288);
    assert_eq!(gaps, (0..8).map(|i| T - 7200 + i * 300).collect::<Vec<_>>());

    let mixed = [point(T - 300, 10, 0, 10_000), point(T - 240, 5, 5, 40_000), point(T - 180, 0, 10, 0)];
    let chart = Series::new(&mixed, NOW, LatencyRange::Day).chart(0, "en");
    let dot = &chart.points[287];
    assert_eq!((dot.average, dot.min, dot.max, dot.loss), (Some(20.0), 9.0, 48.0, 0.5));
    assert_eq!(
        Series::new(&mixed, NOW, LatencyRange::Day).total().facts(true, false, "en")[3].value.text,
        "1.0 ms"
    );

    let chart = Series::new(&hole(T - 7 * 86_400, T), NOW, LatencyRange::Week).chart(0, "en");
    assert_eq!((chart.points.len(), chart.step), (336, 1800));
    assert!(chart.points.iter().all(|dot| dot.average == Some(10.0)));

    let quarter: Vec<_> = (0..90 * 48).map(|i| point(T / 21_600 * 21_600 - i * 1800, 360, 0, 10_000)).collect();
    let chart = Series::new(&quarter, NOW, LatencyRange::Quarter).chart(0, "en");
    assert_eq!((chart.points.len(), chart.step), (360, 21_600));
    assert!(chart.points[1..].iter().all(|dot| dot.average == Some(10.0)));
}

#[test]
fn the_unit_of_a_limit_is_that_of_the_delays() {
    for (lang, unit) in [("en", "ms"), ("ru", "мс"), ("zh-Hans", "ms")] {
        assert_eq!(super::view::unit(lang), unit);
        assert!(delay_text(5000, lang).ends_with(&format!(" {unit}")));
    }
}

#[test]
fn the_delay_from_this_computer_has_the_same_steps() {
    for (peak, top, ticks) in [
        (0, 1, ["1 ms", "0.5 ms"]),
        (36, 50, ["50 ms", "25 ms"]),
        (50, 50, ["50 ms", "25 ms"]),
        (u32::MAX, 2000, ["2000 ms", "1000 ms"]),
    ] {
        let axis = super::view::axis(peak, "en");
        assert_eq!((axis.top, axis.ticks), (top, ticks.map(String::from).to_vec()));
    }
}

#[test]
fn the_axis_holds_the_highest_delay_unless_it_stands_alone() {
    let flat = |average| minutes(T - 3600, 60, average);
    let spike = |max| {
        let mut points = flat(100_000);
        points[30].max = max;
        points
    };
    for (points, top, half) in [
        (vec![], "1 ms", "0.5 ms"),
        (flat(400), "1 ms", "0.5 ms"),
        (flat(4000), "5 ms", "2.5 ms"),
        (flat(42_000), "100 ms", "50 ms"),
        (flat(100_000), "150 ms", "75 ms"),
        (spike(153_000), "200 ms", "100 ms"),
        (spike(500_000), "500 ms", "250 ms"),
        (spike(500_001), "100 ms", "50 ms"),
        (flat(1_900_000), "2000 ms", "1000 ms"),
    ] {
        let series = Series::new(&points, NOW, LatencyRange::Hour);
        let chart = series.chart(0, "en");
        assert_eq!((chart.top_text.as_str(), chart.half_text.as_str()), (top, half));
        assert!(chart.points.iter().all(|dot| dot.max <= chart.top));
        let highest = points.iter().map(|point| point.max).max().unwrap_or(0);
        if highest > 0 {
            let facts = series.total().facts(false, false, "en");
            assert_eq!(facts[1].value.text, delay_text(highest, "en"), "the texts keep it");
        }
    }
}

#[test]
fn numbers_never_say_none_or_all_when_it_is_not_so() {
    for (micros, text) in [
        (20, "<0.1 ms"),
        (430, "0.4 ms"),
        (9940, "9.9 ms"),
        (9960, "10 ms"),
        (10_200, "10 ms"),
        (118_400, "118 ms"),
    ] {
        assert_eq!(delay_text(micros, "en"), text);
    }
    assert_eq!(delay_text(430, "ru"), "0,4 мс");
    for (received, lost, text) in [
        (720, 0, "0%"),
        (719, 1, "0.1%"),
        (100_000, 1, "0.1%"),
        (710, 10, "1.4%"),
        (8, 1, "11%"),
        (1, 719, "99%"),
        (0, 720, "100%"),
    ] {
        assert_eq!(loss_text(received, lost, "en"), text);
    }
}

#[tokio::test(start_paused = true)]
async fn a_row_tells_what_the_target_does_now() {
    let net = net().await;
    let web = || net.web.to_string();
    let host = |id: Uuid, address: &str| LatencyTarget {
        host: Some(id.to_string()),
        ..target(address)
    };
    let mut lossy = minutes(T - 3600, 60, 118_000);
    lossy[10].lost = 10;
    lossy[20].max = 900_000;
    net.add(net.web, host(net.api, "192.0.2.17"), lossy);
    net.add(
        net.web,
        LatencyTarget {
            label: Some("Office".into()),
            ..target("192.0.2.140")
        },
        vec![point(T - 120, 12, 0, 42_000), point(T - 60, 0, 12, 0)],
    );
    let tcp = LatencyTarget {
        method: RouteMethod::Tcp { port: 443 },
        ..target("vpn.example.com")
    };
    let unresolved = net.add(net.web, tcp, vec![]);
    let moved = net.add(net.web, host(net.db, "203.0.113.99"), minutes(T - 60, 1, 400));
    net.add(net.web, host(Uuid::from_u128(77), "192.0.2.77"), vec![]);
    let https = LatencyTarget {
        method: RouteMethod::Tcp { port: 443 },
        ..host(net.api, "192.0.2.17")
    };
    net.add(net.web, https, vec![]);
    net.mock.edit_latency(net.web, |agent| agent.targets[2].row.fault = Some(RouteFault::Resolve));
    net.latency.claim(web());
    net.connect(1, &[net.web]).await;
    let panel = net.panel(net.web);
    let row = |line: &LatencyLine| {
        let loss = line.loss.as_ref().map(|loss| (loss.text.clone(), loss.tone));
        (line.name.clone(), loss, line.delay.text.clone(), line.delay.tone)
    };
    use LatencyTone::*;
    assert_eq!(
        panel.rows.iter().map(row).collect::<Vec<_>>(),
        [
            ("test-api-01".into(), Some(("1.4%".into(), Warning)), "118 ms".into(), Plain),
            ("Office".into(), Some(("50%".into(), Warning)), "No reply".into(), Alert),
            ("vpn.example.com:443".into(), None, "—".into(), Muted),
            ("prod-db-01".into(), None, "0.4 ms".into(), Plain),
            ("192.0.2.77".into(), None, "—".into(), Muted),
            ("test-api-01:443".into(), None, "—".into(), Muted),
        ]
    );
    let note = |id| {
        net.latency.expand(web(), Some(id));
        let detail = net.panel(net.web).expanded.unwrap();
        (detail.note.unwrap_or_default(), detail.note_alert)
    };
    assert_eq!(note(unresolved), ("Could not resolve vpn.example.com".into(), true));
    let text = "The address of prod-db-01 is now 203.0.113.31. 203.0.113.99 is still monitored. Edit and save the target to update it.";
    let route_host = || {
        let RouteEntry::Target { host, .. } = net.panel(net.web).expanded.unwrap().route else {
            panic!()
        };
        host
    };
    assert_eq!(note(moved), (text.into(), false));
    assert_eq!(route_host(), None, "the route to what is measured");
    assert_eq!(note(1), (String::new(), false));
    assert_eq!(route_host(), Some(net.api.to_string()));
    let reading = net.latency.hover(web(), 11).unwrap();
    let facts: Vec<_> = reading.facts.iter().map(|fact| fact.value.text.as_str()).collect();
    assert_eq!(facts, ["118 ms", "106 ms", "142 ms", "5.9 ms", "0%"]);
    let chart = net.panel(net.web).expanded.unwrap().chart;
    assert_eq!((chart.points[20].max, chart.top), (150.0, 150.0));
    assert_eq!(net.latency.hover(web(), 20).unwrap().facts[2].value.text, "900 ms", "not what is drawn");
    assert_eq!(net.latency.hover(web(), 60), None);
    net.latency.expand(web(), None);
    assert_eq!(net.panel(net.web).expanded, None);
}

#[tokio::test(start_paused = true)]
async fn two_spellings_of_an_address_are_one() {
    for (saved, kept) in SPELLINGS {
        assert_eq!(canonical(saved), kept);
        assert!(same_address(saved, kept) && !same_address(saved, "192.0.2.9"));
        let net = net().await;
        let spelled = add_with_route(&net.mock, "spelled", saved, vec![AuthRef::Agent], vec![]).await.id;
        net.app.hosts().reload().await.unwrap();
        let own = LatencyTarget {
            host: Some(spelled.to_string()),
            ..target(saved)
        };
        let id = net.add(net.web, own, vec![]);
        net.latency.claim(net.web.to_string());
        net.connect(1, &[net.web]).await;
        net.latency.expand(net.web.to_string(), Some(id));
        assert_eq!(net.panel(net.web).expanded.unwrap().note, None, "{saved}");
        net.start(LatencyFormTarget::Edit { id }).await;
        net.edit([Loss { text: "20".into() }]);
        assert_eq!((net.form().changed, net.form().can_save), (None, true), "{saved}");
        net.save().await;
        assert_eq!((net.latency.form(), net.targets(net.web)[0].alert_loss), (None, Some(20)));
        net.start(LatencyFormTarget::New).await;
        net.edit([Type, Address { text: saved.into() }]);
        assert_eq!(net.form().problems[0].text, "This target is already monitored", "{saved}");
        net.mock.edit_latency(net.web, |agent| agent.targets[0].row.target.host = None);
        net.latency.open_mutual(vec![net.web.to_string(), spelled.to_string()]);
        seconds(1).await;
        assert_eq!(net.latency.mutual().unwrap().rows[0].state, LatencyDirectionState::Present, "{saved}");
    }
}

#[tokio::test(start_paused = true)]
async fn an_empty_and_a_full_list_say_so() {
    let net = net().await;
    for i in 0..32 {
        net.add(net.web, target(&format!("192.0.2.{i}")), vec![]);
    }
    net.connect(1, &[net.web, net.api]).await;
    let (full, empty) = (net.panel(net.web), net.panel(net.api));
    assert_eq!(
        (full.count, full.can_add, full.add_hint.as_deref()),
        (32, false, Some("The limit of 32 targets has been reached"))
    );
    assert_eq!((empty.count, empty.can_add, empty.add_hint), (0, true, None));
    assert!(empty.empty.is_some() && full.empty.is_none());
}

#[test]
fn an_alert_needs_most_of_five_minutes() {
    let host = Uuid::from_u128(1);
    let limits = LatencyTarget {
        id: 3,
        alert_delay: Some(100),
        ..target("192.0.2.1")
    };
    let fine = (60, 0, 40);
    let lossy = (51, 9, 40);
    let slow = (60, 0, 130);
    let judge = |alerts: &mut Alerts, target: &LatencyTarget, minutes: &[(u64, (u16, u16, u32))], now| {
        let point = |&(minute, (received, lost, ms)): &(u64, (u16, u16, u32))| point(T + minute * 60, received, lost, ms * 1000);
        let row = LatencyRow {
            target: target.clone(),
            address: None,
            fault: None,
            last: None,
            recent: minutes.iter().map(point).collect(),
        };
        let state = LatencyState {
            revision: 1,
            now,
            rows: vec![row],
        };
        let crossed = alerts.judge(host, &state);
        alerts.keep(|_| Some(now));
        crossed.into_iter().map(|c| (c.delay, c.raised)).collect::<Vec<_>>()
    };
    let row = |from: u64, minutes: &[(u16, u16, u32)]| (from..).zip(minutes.iter().copied()).collect::<Vec<_>>();
    let now = |minutes: &[(u64, (u16, u16, u32))]| T + (minutes.last().unwrap().0 + 1) * 60 + 5;
    let raised = |target: &LatencyTarget, minutes: &[(u64, (u16, u16, u32))]| {
        let mut alerts = Alerts::default();
        let crossed = judge(&mut alerts, target, minutes, now(minutes));
        (alerts, crossed)
    };
    let raise = row(0, &[lossy; 5]);
    for (what, minutes, expected) in [
        ("fine", row(0, &[fine; 5]), vec![]),
        ("an outage of 40 seconds", row(0, &[fine, fine, (20, 40, 40), fine, fine]), vec![]),
        ("the same across two minutes", row(0, &[fine, (40, 20, 40), (40, 20, 40), fine, fine]), vec![]),
        ("15 % for five minutes", raise.clone(), vec![(false, true)]),
        ("three of five", row(0, &[fine, lossy, fine, (45, 15, 40), lossy]), vec![(false, true)]),
        ("exactly the limit", row(0, &[(54, 6, 40); 5]), vec![]),
        ("one spike", row(0, &[fine, fine, (60, 0, 900), fine, fine]), vec![]),
        ("slow", row(0, &[slow; 5]), vec![(true, true)]),
        ("silent", row(0, &[(0, 60, 0); 5]), vec![(false, true)]),
        ("four minutes", row(0, &[lossy; 4]), vec![]),
        ("a gap", vec![(0, lossy), (1, lossy), (3, lossy), (4, lossy), (5, lossy)], vec![]),
    ] {
        assert_eq!(raised(&limits, &minutes).1, expected, "{what}");
    }
    let edited = |change: fn(&mut LatencyTarget)| {
        let mut target = limits.clone();
        change(&mut target);
        target
    };
    let later = |minutes: &[(u16, u16, u32)]| row(5, minutes);
    for (what, target, minutes, late, crossed, kept) in [
        ("goes on", limits.clone(), later(&[lossy; 5]), 0, vec![], true),
        (
            "still above in all",
            limits.clone(),
            later(&[(20, 40, 40), fine, fine, fine, fine]),
            0,
            vec![],
            true,
        ),
        ("is over", limits.clone(), later(&[fine; 5]), 0, vec![(false, false)], false),
        (
            "gap",
            limits.clone(),
            vec![(5, fine), (7, fine), (8, fine), (9, fine), (10, fine)],
            0,
            vec![],
            true,
        ),
        ("old", limits.clone(), raise.clone(), 660, vec![], false),
        ("other limit", edited(|t| t.alert_loss = Some(20)), raise.clone(), 0, vec![], false),
        (
            "other limit of the delay",
            edited(|t| t.alert_delay = Some(200)),
            raise.clone(),
            0,
            vec![],
            true,
        ),
        ("other address", edited(|t| t.address = "192.0.2.2".into()), vec![(5, fine)], 0, vec![], false),
        ("other name", edited(|t| t.label = Some("Office".into())), raise.clone(), 0, vec![], true),
        ("no limit", edited(|t| t.alert_loss = None), raise.clone(), 0, vec![], false),
    ] {
        let mut alerts = raised(&limits, &raise).0;
        assert_eq!(judge(&mut alerts, &target, &minutes, now(&minutes) + late), crossed, "{what}");
        assert_eq!(alerts.on(host, 3, false), kept, "{what}");
    }
}

#[tokio::test(start_paused = true)]
async fn alerts_reach_every_place_that_knows_the_alerts_of_a_host() {
    let net = net().await;
    let office = LatencyTarget {
        label: Some("Office".into()),
        alert_delay: Some(100),
        ..target("192.0.2.140")
    };
    let lossy = |from| (0..5).map(|i| point(from + i * 60, 10, 2, 40_000)).collect::<Vec<_>>();
    let id = net.add(net.web, office, lossy(T - 300));
    let entries = || {
        net.app
            .activity()
            .state()
            .entries
            .into_iter()
            .map(|entry| (entry.text, entry.alert))
            .collect::<Vec<_>>()
    };
    let ids = || net.app.monitor().summary().alerts.into_iter().map(|alert| alert.id).collect::<Vec<_>>();
    let alert = format!("latency-{}-{id}-loss", net.web);
    let raised = ("Loss from prod-web-01 to Office exceeded the limit".to_owned(), true);
    net.connect(1, &[net.web]).await;
    assert_eq!((ids(), entries()), (vec![alert.clone()], vec![raised.clone()]));
    let shown = &net.app.monitor().summary().alerts[0];
    assert_eq!((shown.title.as_str(), shown.connection.clone()), ("prod-web-01", net.web.to_string()));
    assert_eq!(shown.body, "Loss from prod-web-01 to Office has been above 10% for 5 minutes");
    assert!(net.app.monitor().has_alerts());
    net.app.hosts().set_status_filter(crate::hosts::HostStatusFilter::Alerting);
    assert_eq!(
        net.app.hosts().rows(0, 10).rows.into_iter().map(|row| row.name).collect::<Vec<_>>(),
        ["prod-web-01"]
    );
    let posted = net.app.notice_diff(crate::app::NoticeSource::Monitor, false).post;
    assert_eq!(posted.into_iter().map(|notice| notice.id).collect::<Vec<_>>(), std::slice::from_ref(&alert));
    let row = &net.panel(net.web).rows[0];
    assert_eq!(row.loss.as_ref().unwrap().tone, LatencyTone::Alert);

    let trailing = |id: &str| crate::layout::PanelSlot {
        id: id.into(),
        dock: crate::layout::Dock::Trailing,
    };
    for edit in [
        LayoutEdit::Activate { panel: "processes".into() },
        LayoutEdit::Toggle {
            dock: crate::layout::Dock::Trailing,
        },
    ] {
        let panels = ["monitor", "processes"].map(trailing).to_vec();
        net.app.settings().edit_layout("terminal".into(), panels, edit);
    }
    net.app.open_monitor_notice(alert.clone());
    turn().await;
    let layout = net.app.settings().layout("terminal".into()).unwrap();
    assert_eq!((layout.trailing.active.as_deref(), layout.trailing.collapsed), (Some("monitor"), false));
    assert!(layout.sections.iter().any(|section| section.id == "targets" && !section.collapsed));
    assert_eq!(net.panel(net.web).expanded.unwrap().id, id);

    net.connect(2, &[]).await;
    assert_eq!((ids(), entries().len()), (vec![], 1), "nothing is said about a lost connection");
    net.connect(3, &[net.web]).await;
    assert_eq!((ids(), entries().len()), (vec![alert], 2), "once for each connection");
    net.mock.edit_latency(net.web, |agent| agent.targets[0].fine = minutes(T - 240, 5, 40_000));
    net.connect(4, &[net.web]).await;
    assert_eq!((ids(), entries().len()), (vec![], 2));

    net.mock.edit_latency(net.web, |agent| agent.targets[0].fine.extend(lossy(T + 60)));
    seconds(390).await;
    assert_eq!(entries()[0], raised);
    net.mock
        .edit_latency(net.web, |agent| agent.targets[0].fine.extend(minutes(T + 360, 5, 40_000)));
    seconds(300).await;
    let cleared = ("Loss from prod-web-01 to Office returned to normal".to_owned(), false);
    assert_eq!((ids(), entries()[0].clone()), (vec![], cleared));
    assert!(!net.app.monitor().has_alerts());
}

#[tokio::test(start_paused = true)]
async fn an_alert_outlasts_the_lock() {
    let net = net().await;
    let lossy = (0..60).map(|i| point(T - 300 + i * 60, 10, 2, 40_000)).collect();
    net.add(net.web, target("192.0.2.1"), lossy);
    net.connect(1, &[net.web]).await;
    let alerts = || {
        net.app
            .monitor()
            .summary()
            .alerts
            .into_iter()
            .map(|alert| (alert.id, alert.serial))
            .collect::<Vec<_>>()
    };
    let news = || net.app.notice_diff(crate::app::NoticeSource::Monitor, false);
    let raised = alerts();
    assert_eq!((raised.len(), news().post.len()), (1, 1));
    net.app.set_password(None, "pw".into()).await.unwrap();
    for locked in [60, 900] {
        net.app.lock().await;
        seconds(locked).await;
        let gate = net.mock.gate(method::LATENCY_CALL, 1);
        net.app.unlock("pw".into()).await;
        seconds(2).await;
        assert_eq!(alerts(), raised, "before the first answer");
        gate.release();
        seconds(2).await;
        assert_eq!((alerts(), news()), (raised.clone(), Default::default()), "after {locked} seconds");
        assert_eq!(net.app.activity().state().entries.len(), 1);
    }
}

#[tokio::test(start_paused = true)]
async fn the_form_tells_what_is_wrong_once_a_field_was_left() {
    let net = net().await;
    let web = net.web;
    net.add(web, target("192.0.2.1"), vec![]);
    net.connect(1, &[web]).await;
    let typed = |address: &str| vec![Type, Address { text: address.into() }];
    let with = |mut changes: Vec<LatencyFormChange>, more: Vec<LatencyFormChange>| {
        changes.extend(more);
        changes
    };
    let text = |text: &str| text.to_owned();
    let ok = || typed("192.0.2.2");
    let problem = |field, text: &str| vec![(field, text.to_owned())];
    let bad_address = || problem(LatencyField::Address, "Enter a valid IP address or host name");
    let bad_port = || problem(LatencyField::Port, "Port must be 1–65535");
    let bad_loss = || problem(LatencyField::Loss, "Loss must be 1–100");
    let bad_delay = || problem(LatencyField::Delay, "Enter a latency");
    for (changes, expected) in [
        (ok(), vec![]),
        (typed(" 2001:db8::1 "), vec![]),
        (typed("vpn-1.example_x.com"), vec![]),
        (typed("db"), vec![]),
        (typed(""), bad_address()),
        (typed("203.0.113.999"), bad_address()),
        (typed("1234"), bad_address()),
        (typed("a..b"), bad_address()),
        (typed("a b"), bad_address()),
        (typed("https://example.com"), bad_address()),
        (typed(&"a.".repeat(127)), bad_address()),
        (typed("192.0.2.1"), problem(LatencyField::Address, "This target is already monitored")),
        (with(typed("192.0.2.1"), vec![Tcp { on: true }, Port { text: text("443") }]), vec![]),
        (with(ok(), vec![Tcp { on: true }]), bad_port()),
        (with(ok(), vec![Tcp { on: true }, Port { text: text("70000") }]), bad_port()),
        (with(ok(), vec![Loss { text: text("0") }]), bad_loss()),
        (with(ok(), vec![Loss { text: text("101") }]), bad_loss()),
        (with(ok(), vec![Loss { text: text("0") }, AlertLoss { on: false }]), vec![]),
        (with(ok(), vec![AlertDelay { on: true }]), bad_delay()),
        (with(ok(), vec![AlertDelay { on: true }, Delay { text: text("80") }]), vec![]),
    ] {
        net.start(LatencyFormTarget::New).await;
        net.edit(changes.clone());
        assert_eq!(net.form().can_save, expected.is_empty(), "{changes:?}");
        let left = [LatencyField::Address, LatencyField::Port, LatencyField::Loss, LatencyField::Delay];
        net.edit(left.map(|field| Left { field }));
        let shown: Vec<_> = net.form().problems.into_iter().map(|problem| (problem.field, problem.text)).collect();
        assert_eq!(shown, expected, "{changes:?}");
    }
    net.start(LatencyFormTarget::New).await;
    assert!(!net.form().can_save && net.form().problems.is_empty(), "nothing is chosen");
    net.edit(typed("203.0.113.999"));
    assert_eq!(net.form().problems, []);
    net.save().await;
    assert_eq!(net.form().problems.len(), 1, "saving was tried");
    assert_eq!(net.targets(web).len(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_target_is_sent_without_the_name_of_a_host() {
    let net = net().await;
    let web = net.web;
    net.connect(1, &[web, net.api]).await;
    net.start(LatencyFormTarget::Host {
        connection: net.api.to_string(),
    })
    .await;
    net.edit([Name { text: "ignored".into() }, Tcp { on: true }]);
    let form = net.form();
    assert_eq!(
        (form.title.as_str(), form.start.as_str(), form.port.as_str()),
        ("Add target", "From prod-web-01", "22")
    );
    let hosts: Vec<_> = form.hosts.iter().map(|host| (host.name.as_str(), host.connected)).collect();
    assert_eq!(hosts[0], ("nas-home", false));
    assert!(hosts.iter().all(|host| host.0 != "prod-web-01"));
    let note = "Port 22 is the SSH port of test-api-01. Every probe (one each 15 seconds) leaves a record in its SSH log.";
    assert_eq!(form.ssh_note.as_deref(), Some(note));
    net.save().await;
    assert_eq!(net.latency.form(), None);
    net.start(LatencyFormTarget::New).await;
    let named = [Type, Address { text: "192.0.2.140".into() }, Name { text: "Office".into() }];
    net.edit(named);
    net.save().await;
    let expected = [
        LatencyTarget {
            id: 1,
            host: Some(net.api.to_string()),
            method: RouteMethod::Tcp { port: 22 },
            ..target("192.0.2.17")
        },
        LatencyTarget {
            id: 2,
            label: Some("Office".into()),
            ..target("192.0.2.140")
        },
    ];
    assert_eq!(net.targets(web), expected);
    assert_eq!(
        net.panel(web).rows.iter().map(|row| row.name.as_str()).collect::<Vec<_>>(),
        ["test-api-01:22", "Office"]
    );
    for request in net.requests(web) {
        let body = String::from_utf8(request.encode().unwrap().body()).unwrap();
        assert!(!["test-api-01", "prod-web-01", "ignored"].iter().any(|name| body.contains(name)), "{body}");
    }
}

#[tokio::test(start_paused = true)]
async fn an_edit_warns_when_the_history_starts_again() {
    let net = net().await;
    let tcp = LatencyTarget {
        method: RouteMethod::Tcp { port: 443 },
        ..target("192.0.2.2")
    };
    let icmp = net.add(net.web, target("192.0.2.1"), minutes(T - 300, 5, 40_000));
    let tcp = net.add(net.web, tcp, vec![]);
    let foreign = LatencyTarget {
        host: Some(Uuid::from_u128(77).to_string()),
        ..target("192.0.2.77")
    };
    let foreign = net.add(net.web, foreign, vec![]);
    net.connect(1, &[net.web]).await;
    let port = |text: &str| Port { text: text.into() };
    for (id, changes, expected) in [
        (icmp, vec![], None),
        (icmp, vec![Name { text: "Office".into() }, Loss { text: "5".into() }], None),
        (icmp, vec![Address { text: "192.0.2.9".into() }], Some((LatencyField::Address, "address"))),
        (
            icmp,
            vec![Choose {
                connection: net.api.to_string(),
            }],
            Some((LatencyField::Target, "address")),
        ),
        (icmp, vec![Tcp { on: true }, port("80")], Some((LatencyField::Method, "method"))),
        (tcp, vec![port("80")], Some((LatencyField::Port, "port"))),
        (tcp, vec![port("80"), port("443")], None),
        (foreign, vec![], None),
    ] {
        net.start(LatencyFormTarget::Edit { id }).await;
        net.edit(changes);
        let changed = net.form().changed;
        assert_eq!(changed.as_ref().map(|changed| changed.field), expected.map(|e| e.0));
        if let Some((_, what)) = expected {
            assert!(changed.unwrap().text.starts_with(&format!("The {what} was changed.")));
        }
    }
    net.save().await;
    assert_eq!(
        net.targets(net.web)[2].host,
        Some(Uuid::from_u128(77).to_string()),
        "a host saved elsewhere stays"
    );
}

#[tokio::test(start_paused = true)]
async fn changes_from_elsewhere_are_kept() {
    let net = net().await;
    let web = || net.web.to_string();
    let one = net.add(net.web, target("192.0.2.1"), vec![]);
    let two = net.add(net.web, target("192.0.2.2"), vec![]);
    net.connect(1, &[net.web]).await;
    let addresses = || net.targets(net.web).into_iter().map(|target| target.address).collect::<Vec<_>>();

    net.add(net.web, target("192.0.2.3"), vec![]);
    net.start(LatencyFormTarget::New).await;
    net.edit([Type, Address { text: "192.0.2.4".into() }]);
    net.save().await;
    assert_eq!(
        (net.latency.form(), addresses()),
        (None, ["1", "2", "3", "4"].map(|n| format!("192.0.2.{n}")).into())
    );

    net.add(net.web, target("192.0.2.5"), vec![]);
    assert_eq!(net.latency.delete(web(), two).unwrap().title, "Delete the target 192.0.2.2?");
    net.latency.confirm_delete(web(), two);
    turn().await;
    assert_eq!(addresses(), ["1", "3", "4", "5"].map(|n| format!("192.0.2.{n}")));

    assert!(net.latency.delete(web(), 3).is_some());
    net.mock.edit_latency(net.web, |agent| {
        agent.revision += 1;
        agent.targets[1].row.target.address = "192.0.2.33".into();
    });
    let conflict = "The targets were changed elsewhere. This change was not saved.";
    for what in ["replaced", "not asked for again"] {
        net.latency.confirm_delete(web(), 3);
        turn().await;
        assert_eq!(addresses(), ["1", "33", "4", "5"].map(|n| format!("192.0.2.{n}")), "{what}");
        assert_eq!(net.panel(net.web).error.as_deref(), Some(conflict), "{what}");
    }
    assert!(net.latency.delete(web(), 4).is_some());
    net.mock.edit_latency(net.web, |agent| {
        agent.revision += 1;
        agent.targets.remove(2);
    });
    net.latency.confirm_delete(web(), 4);
    turn().await;
    assert_eq!((net.panel(net.web).error, addresses().len()), (None, 3), "gone already");

    net.start(LatencyFormTarget::Edit { id: one }).await;
    net.add(net.web, target("192.0.2.6"), vec![]);
    net.edit([Loss { text: "20".into() }]);
    net.save().await;
    assert_eq!((net.latency.form(), net.targets(net.web)[0].alert_loss, addresses().len()), (None, Some(20), 4));

    net.start(LatencyFormTarget::Edit { id: one }).await;
    net.edit([Name { text: "Office".into() }]);
    net.mock.edit_latency(net.web, |agent| {
        agent.revision += 1;
        agent.targets[0].row.target.alert_loss = Some(30);
    });
    net.save().await;
    let form = net.form();
    assert_eq!(form.error.as_deref(), Some(conflict));
    assert!(form.can_reload && !form.saving);
    net.latency.reload_form();
    assert_eq!((net.form().error, net.form().name, net.form().loss), (None, "Office".into(), "20".into()));
    net.save().await;
    let saved = net.targets(net.web)[0].clone();
    assert_eq!((net.latency.form(), saved.label.as_deref(), saved.alert_loss), (None, Some("Office"), Some(20)));

    net.start(LatencyFormTarget::Edit { id: one }).await;
    net.mock.edit_latency(net.web, |agent| {
        agent.revision += 1;
        agent.targets.remove(0);
    });
    net.edit([Loss { text: "7".into() }]);
    net.save().await;
    net.latency.reload_form();
    assert_eq!(net.form().title, "Add target", "it is gone");
    net.save().await;
    assert_eq!(addresses().last().unwrap(), "192.0.2.1");

    net.mock.edit_latency(net.web, |agent| agent.set_fault = Some(ManageFault::Timeout));
    net.latency.delete(web(), 3);
    net.latency.confirm_delete(web(), 3);
    net.start(LatencyFormTarget::New).await;
    net.edit([Type, Address { text: "192.0.2.8".into() }]);
    net.save().await;
    assert_eq!(net.panel(net.web).error.as_deref(), Some("Operation timed out"));
    assert_eq!((net.form().error.as_deref(), net.form().can_save), (Some("Operation timed out"), true));
}

#[tokio::test(start_paused = true)]
async fn the_matrix_shows_every_way_between_the_hosts() {
    let net = net().await;
    let to = |host: Uuid, address: &str| LatencyTarget {
        host: Some(host.to_string()),
        ..target(address)
    };
    let tcp = LatencyTarget {
        method: RouteMethod::Tcp { port: 22 },
        ..to(net.db, "203.0.113.31")
    };
    net.add(net.web, tcp, minutes(T - 300, 5, 9_000));
    let db = net.add(net.web, to(net.db, "203.0.113.31"), minutes(T - 300, 5, 400));
    let lossy = (0..5).map(|i| point(T - 300 + i * 60, 9, 1, 118_000)).collect();
    let api = net.add(net.web, target("192.0.2.17"), lossy);
    let silent = (0..5).map(|i| point(T - 300 + i * 60, 0, 12, 0)).collect();
    net.add(net.db, to(net.off, "192.0.2.18"), silent);
    let hosts = [net.web, net.db, net.api, net.nas, net.off].map(|id| id.to_string()).to_vec();
    let matrix = || net.latency.matrix([hosts.clone(), vec![net.old.to_string()]].concat());
    net.latency.claim_matrix(true);
    net.connect(1, &[net.web, net.db, net.api, net.nas]).await;
    let shown = matrix();
    assert_eq!(
        shown.columns.iter().map(|host| &host.connection).collect::<Vec<_>>(),
        hosts.iter().collect::<Vec<_>>()
    );
    assert_eq!(shown.hidden.as_deref(), Some("Not shown: 1 · not connected and without monitoring"));
    let cells = |row: usize| {
        let text = |cell: &LatencyCell| {
            let loss = cell.loss.as_ref().map_or(String::new(), |loss| format!(" / {}", loss.text));
            format!("{}{loss}", cell.delay.text)
        };
        shown.rows[row].cells.iter().map(text).collect::<Vec<_>>()
    };
    assert_eq!(
        cells(0),
        ["", "0.4 ms", "118 ms / Loss 10%", "—", "—"],
        "ICMP comes first, an address is enough"
    );
    assert_eq!(cells(1), ["—", "", "—", "—", "No reply"]);
    assert_eq!((shown.rows[0].cells[1].id, shown.rows[0].cells[2].id), (Some(db), Some(api)));
    let missing = |row: usize| shown.rows[row].missing.as_ref().map(|missing| (missing.text.as_str(), missing.action));
    assert_eq!([0, 1, 2].map(missing), [None; 3]);
    let agent = ("Without the agent this host cannot be a start", Some(RouteAction::InstallAgent));
    let offline = ("Not connected. The data measured from this host cannot be read.", None);
    assert_eq!([missing(3), missing(4)], [Some(agent), Some(offline)]);
    assert_eq!((shown.rows[3].connected, shown.rows[4].connected, shown.empty), (true, false, None));

    net.requests(net.api);
    seconds(120).await;
    assert_eq!(net.requests(net.api).len(), 2, "also without targets");
    net.latency.claim_matrix(false);
    seconds(120).await;
    assert_eq!(net.requests(net.api).len(), 0);

    let none = net.latency.matrix(vec![net.api.to_string()]);
    assert_eq!(none.empty.as_deref(), Some("Nothing is monitored."));
    assert_eq!(net.latency.matrix(vec![net.nas.to_string()]).empty, None, "no start can be read");
}

#[tokio::test(start_paused = true)]
async fn a_cell_shows_both_ways_and_loads_one() {
    let net = net().await;
    let there = net.add(net.web, target("192.0.2.17"), minutes(T - 300, 5, 118_000));
    net.add(net.api, target("203.0.113.24"), minutes(T - 300, 5, 121_000));
    net.latency.claim_matrix(true);
    net.connect(1, &[net.web, net.api]).await;
    net.requests(net.web);
    let cell = |from: Uuid, to: Uuid| net.latency.cell(from.to_string(), to.to_string()).unwrap();
    let ways = |detail: &LatencyCellDetail| {
        let way = |way: &LatencyWay| (way.text.clone(), way.cell.delay.text.clone(), way.chosen);
        detail.ways.iter().map(way).collect::<Vec<_>>()
    };
    let expected = |chosen: usize| {
        let ways = [("prod-web-01 → test-api-01", "118 ms"), ("test-api-01 → prod-web-01", "121 ms")];
        let way = |(i, (text, delay)): (usize, (&str, &str))| (text.to_owned(), delay.to_owned(), i == chosen);
        ways.into_iter().enumerate().map(way).collect::<Vec<_>>()
    };
    assert_eq!(ways(&cell(net.web, net.api)), expected(0));
    turn().await;
    let shown = cell(net.web, net.api).detail.unwrap();
    assert_eq!((shown.id, shown.range, shown.loading), (there, LatencyRange::Day, false));
    let last = shown.chart.points.iter().rposition(|point| point.average.is_some()).unwrap();
    assert!(net.latency.hover_cell(last as u32).is_some());
    assert_eq!(ways(&cell(net.api, net.web)), expected(1), "the ways keep their places");
    assert_eq!(ways(&cell(net.web, net.api)), expected(0));
    let history = |host| {
        let is_history = |request: &ManageRequest| matches!(request, ManageRequest::LatencyHistory { .. });
        net.requests(host).iter().filter(|request| is_history(request)).count()
    };
    seconds(120).await;
    assert!(history(net.web) > 0);
    net.latency.close_cell();
    seconds(1).await;
    history(net.web);
    seconds(120).await;
    assert_eq!(history(net.web), 0);
}

#[tokio::test(start_paused = true)]
async fn mutual_monitoring_adds_what_is_missing() {
    use LatencyDirectionState::*;
    let net = net().await;
    net.add(net.web, target("203.0.113.31"), vec![]);
    net.connect(1, &[net.web, net.db, net.nas]).await;
    let open = async |hosts: &[Uuid]| {
        net.latency.open_mutual(hosts.iter().map(Uuid::to_string).collect());
        assert!(net.latency.mutual().unwrap().reading.is_some());
        seconds(1).await;
        net.latency.mutual().unwrap()
    };
    let states = |mutual: &LatencyMutual| mutual.rows.iter().map(|row| row.state).collect::<Vec<_>>();
    let shown = open(&[net.web, net.db, net.nas, net.off]).await;
    let skipped = [Skipped; 3];
    assert_eq!(states(&shown), [&[Present, New, New, New, New, New][..], &skipped, &skipped].concat());
    assert_eq!(shown.summary, "Directions 12: new 5 · present 1 · skipped 6.");
    assert_eq!(
        shown.reasons,
        [
            "The agent is not installed on nas-home, so it cannot be a start.",
            "test-worker-01 is not connected, so it cannot be a start.",
        ]
    );
    assert_eq!((shown.rows[0].text.as_str(), shown.can_start), ("prod-web-01 → prod-db-01", true));

    net.requests(net.db);
    net.mock.edit_latency(net.db, |agent| agent.set_fault = Some(ManageFault::Timeout));
    net.add(net.web, target("192.0.2.200"), vec![]);
    net.add(net.db, target("203.0.113.24"), vec![]);
    net.latency.start_mutual();
    assert!(net.latency.mutual().unwrap().busy);
    turn().await;
    let sets = |host| {
        let is_set = |request: &ManageRequest| matches!(request, ManageRequest::LatencySet { .. });
        net.requests(host).iter().filter(|request| is_set(request)).count()
    };
    assert_eq!([net.web, net.db].map(sets), [2, 1], "one write for each start, once more after a conflict");
    let ends: Vec<_> = net.targets(net.web).into_iter().map(|target| (target.address, target.alert_loss)).collect();
    let expected = ["203.0.113.31", "192.0.2.200", "198.51.100.8", "192.0.2.18"].map(|address| (address.to_owned(), Some(10)));
    assert_eq!(ends, expected, "what was added elsewhere stays");
    let shown = net.latency.mutual().unwrap();
    assert_eq!(states(&shown)[..6], [Present, Present, Present, Present, Failed, Failed], "as the list is now");
    assert_eq!(shown.rows[4].reason.as_deref(), Some("Operation timed out"));
    assert_eq!((shown.start.as_str(), shown.can_start, shown.done), ("Retry", true, None));

    net.mock.edit_latency(net.db, |agent| agent.fault = Some(ManageFault::Timeout));
    net.latency.start_mutual();
    turn().await;
    assert!(net.latency.mutual().unwrap().can_start, "also when the list cannot be read");
    net.mock.edit_latency(net.db, |agent| (agent.fault, agent.set_fault) = (None, None));
    net.latency.start_mutual();
    turn().await;
    let shown = net.latency.mutual().unwrap();
    assert_eq!((shown.done.as_deref(), shown.can_start), (Some("Targets added: 4"), false));
    assert_eq!(net.targets(net.db).len(), 3);
    assert_eq!(sets(net.web), 0, "only what failed is written again");

    for i in 0..31 {
        net.add(net.api, target(&format!("192.0.2.{}", 100 + i)), vec![]);
    }
    net.connect(2, &[net.web, net.db, net.api]).await;
    let shown = open(&[net.api, net.web, net.db]).await;
    assert_eq!(states(&shown)[..2], [New, Skipped]);
    assert_eq!(shown.reasons, ["test-api-01 has reached the limit of 32 targets."]);
}

#[tokio::test(start_paused = true)]
async fn the_widget_shows_a_target_until_it_is_gone() {
    let net = net().await;
    let web = || net.web.to_string();
    let lossy = (0..5).map(|i| point(T - 300 + i * 60, 9, 1, 118_000)).collect();
    let id = net.add(net.web, target("192.0.2.1"), lossy);
    net.connect(1, &[net.web]).await;
    let source = || net.latency.source(web());
    let shown = source();
    assert_eq!((shown.id, shown.name.as_str(), shown.chart), (None, "Local", None));
    assert_eq!(shown.targets, [LatencySourceTarget { id, name: "192.0.2.1".into() }]);
    net.latency.set_source(web(), Some(id));
    let shown = source();
    assert_eq!((shown.id, shown.name.as_str()), (Some(id), "192.0.2.1"));
    assert_eq!((shown.delay.unwrap().text.as_str(), shown.loss.unwrap().text.as_str()), ("118 ms", "Loss 10%"));
    let last = shown.chart.unwrap().points.len() as u32 - 1;
    assert_eq!(net.latency.hover_source(web(), last).unwrap().facts[0].value.text, "118 ms");
    turn().await;
    let saved = || serde_json::from_slice::<serde_json::Value>(&net.mock.settings().unwrap()).unwrap()["latency_sources"].clone();
    assert_eq!(saved(), serde_json::json!({ net.web.to_string(): id }));
    net.latency.delete(web(), id);
    net.latency.confirm_delete(web(), id);
    turn().await;
    assert_eq!(source().id, None);
    net.latency.set_source(web(), None);
    turn().await;
    assert_eq!(saved(), serde_json::json!({}));
}

#[tokio::test(start_paused = true)]
async fn the_scenes_show_the_values_of_the_boards() {
    use MockLatencyScene::*;
    let (app, mock, _) = make(MockScenario::Overview).await;
    set_clock(NOW * 1000);
    let latency = app.latency();
    let mut seq = 0;
    let mut show = async |scene, names: &[&str]| {
        mock.set_latency_scene(scene);
        app.hosts().reload().await.unwrap();
        seq += 1;
        let ids: Vec<Uuid> = names.iter().map(|name| Uuid::parse_str(&id(&app, name)).unwrap()).collect();
        let line = |i: usize| Line(seq * 100 + i as u64);
        let hosts = ids.iter().enumerate().map(|(i, &id)| (id, Watched { token: seq, line: line(i) }));
        app.monitor().sessions(seq, hosts.collect());
        seconds(8).await;
    };
    let rows = || {
        let row = |row: LatencyLine| format!("{} {} {}", row.name, row.loss.map_or(String::new(), |loss| loss.text), row.delay.text);
        latency.panel(id(&app, "prod-web-01")).rows.into_iter().map(row).collect::<Vec<_>>()
    };
    let detail = async |index: usize, range| {
        let web = id(&app, "prod-web-01");
        let target = latency.panel(web.clone()).rows[index].id;
        latency.claim(web.clone());
        latency.expand(web.clone(), Some(target));
        latency.set_range(web.clone(), range);
        seconds(3).await;
        let shown = latency.panel(web.clone()).expanded.unwrap();
        latency.release(web);
        let facts = shown.summary.iter().map(|fact| fact.value.text.as_str()).collect::<Vec<_>>().join(" ");
        let gaps = shown.chart.points.iter().skip_while(|point| point.gap).filter(|point| point.gap).count();
        (facts, shown.chart.top_text, gaps > 0, shown.note)
    };
    let shown = |facts: &str, top: &str, gap| (facts.to_owned(), top.to_owned(), gap, None);

    show(Many, &["prod-web-04"]).await;
    assert_eq!(app.hosts().rows(0, 100).rows.len(), 12);

    show(Boards, &["prod-web-01"]).await;
    assert_eq!(
        rows(),
        ["prod-db-01  0.4 ms", "test-api-01 1.4% 118 ms", "办公室出口  42 ms", "192.0.2.53:443  9.1 ms"]
    );
    assert_eq!(detail(1, LatencyRange::Hour).await, shown("118 ms 153 ms 1.3 ms 1.4%", "200 ms", false));
    assert_eq!(detail(0, LatencyRange::Day).await, shown("0.4 ms 0.6 ms 0.1 ms 0%", "1 ms", true));
    assert_eq!(detail(1, LatencyRange::Day).await, shown("118 ms 153 ms 1.2 ms 0.2%", "200 ms", false));
    assert_eq!(detail(1, LatencyRange::Quarter).await, shown("118 ms 184 ms 1.6 ms 0.1%", "200 ms", true));

    let starts = ["prod-web-01", "prod-web-02", "prod-db-01", "test-api-01", "nas-home"];
    show(Boards, &starts).await;
    seconds(120).await;
    let all: Vec<_> = app.hosts().rows(0, 100).rows.into_iter().map(|row| row.id).collect();
    assert_eq!(all.len(), 8);
    let matrix = latency.matrix(all);
    assert_eq!(matrix.hidden.as_deref(), Some("Not shown: 2 · not connected and without monitoring"));
    let cell = |from: &str, to: &str| {
        let row = matrix.rows.iter().find(|row| row.name == from).unwrap();
        let cell = &row.cells[matrix.columns.iter().position(|column| column.name == to).unwrap()];
        format!("{} {}", cell.delay.text, cell.loss.as_ref().map_or("", |loss| &loss.text))
    };
    for (from, to, expected) in [
        ("prod-web-01", "test-api-01", "118 ms Loss 1.4%"),
        ("prod-web-01", "prod-web-02", "— "),
        ("prod-web-02", "prod-web-01", "0.3 ms "),
        ("prod-web-02", "test-worker-01", "No reply "),
        ("prod-db-01", "nas-home", "39 ms Loss 2.1%"),
        ("test-api-01", "prod-db-01", "122 ms "),
        ("test-api-01", "nas-home", "164 ms "),
    ] {
        assert_eq!(cell(from, to), expected, "{from} {to}");
    }
    let mutual = async |names: [&str; 3]| {
        latency.open_mutual(names.map(|name| id(&app, name)).to_vec());
        seconds(1).await;
        latency.mutual().unwrap().summary
    };
    assert!(app.monitor().summary().alerts.iter().all(|alert| !alert.id.starts_with("latency-")));
    assert_eq!(mutual(["prod-web-01", "prod-web-02", "test-api-01"]).await, "Directions 6: new 2 · present 4.");
    assert_eq!(
        mutual(["prod-web-01", "prod-db-01", "nas-home"]).await,
        "Directions 6: new 1 · present 3 · skipped 2."
    );

    show(Silent, &["prod-web-01"]).await;
    assert_eq!(rows()[2], "办公室出口 100% No reply");
    assert_eq!(detail(2, LatencyRange::Day).await, shown("41 ms 61 ms 1.7 ms 20%", "100 ms", false));

    show(Unresolved, &["prod-web-01"]).await;
    assert_eq!(rows()[2], "vpn.example.com  —");
    let (facts, top, _, note) = detail(2, LatencyRange::Hour).await;
    assert_eq!((facts.as_str(), top.as_str()), ("23 ms 26 ms 0.8 ms 0%", "50 ms"));
    assert_eq!(note.as_deref(), Some("Could not resolve vpn.example.com"));

    show(Alerts, &["prod-web-01"]).await;
    assert_eq!(rows()[1..3], ["test-api-01  184 ms", "办公室出口 11% 45 ms"]);
    assert_eq!(detail(2, LatencyRange::Hour).await, shown("44 ms 70 ms 2.3 ms 11%", "100 ms", false));
    let entries = app.activity().state().entries.into_iter().filter(|entry| entry.alert).map(|entry| entry.text);
    let expected = [
        "Latency from prod-web-01 to test-api-01 exceeded the limit",
        "Loss from prod-web-01 to 办公室出口 exceeded the limit",
    ];
    assert_eq!(entries.take(2).collect::<HashSet<_>>(), expected.map(String::from).into());

    show(Full, &["prod-web-01"]).await;
    let panel = latency.panel(id(&app, "prod-web-01"));
    assert_eq!(
        (panel.count, panel.can_add, panel.add_hint.as_deref()),
        (32, false, Some("The limit of 32 targets has been reached"))
    );
    assert_eq!(rows()[7..10], ["香港出口 0.1% 35 ms", "git.example.com:443  73 ms", "备用线路  88 ms"]);

    show(Empty, &["prod-web-01"]).await;
    assert!(latency.panel(id(&app, "prod-web-01")).empty.is_some());

    show(Outdated, &["prod-web-01"]).await;
    let missing = latency.panel(id(&app, "prod-web-01")).missing.unwrap();
    assert_eq!(missing.action, Some(RouteAction::UpdateAgent));
}

fn id(app: &App, name: &str) -> String {
    app.hosts().rows(0, 100).rows.into_iter().find(|row| row.name == name).unwrap().id
}

#[tokio::test(start_paused = true)]
async fn windows_has_latency_and_route_but_no_bench_and_no_tunnels() {
    let net = net().await;
    for host in [net.db, net.old] {
        net.mock.set_windows(host, true);
        net.latency.claim(host.to_string());
    }
    net.connect(1, &[net.web, net.db, net.old]).await;
    let monitor = net.app.monitor();
    assert_eq!(monitor.management(net.db).unwrap().1, Some(crate::manage::ManageStatus::Available));
    assert!(crate::route::ready(&monitor, net.db).is_ok());
    assert!(crate::tunnels::ready(&monitor, net.web).is_ok());
    assert_eq!(crate::tunnels::ready(&monitor, net.db).err(), Some(crate::route::Reason::Unsupported));
    assert_eq!(net.app.bench().availability(net.db.to_string()), crate::bench::BenchAvailability::Unsupported);
    assert_eq!((net.requests(net.db).len(), net.panel(net.db).missing.is_none()), (1, true));
    assert_eq!(net.panel(net.old).missing.unwrap().action, Some(RouteAction::UpdateAgent));
}
