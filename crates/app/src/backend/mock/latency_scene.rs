//! The hosts and values of the boards of the latency monitor. `MockBackend::set_latency_scene` keeps eight hosts of
//! the showcase, names them as the boards do and gives them their targets, with points up to an hour from now, so that
//! a picture taken a little later still shows the same. `Boards` holds the panel, the widget, the matrix, the popover
//! and mutual monitoring at once. The other scenes change the targets of `prod-web-01`, and `Many` keeps twelve hosts
//! for scrolling. In `Outdated` its agent does not know the requests. A scene cannot bring back a host that one before it dropped.
//!
//! `nas-home` has no agent, the others have one. The hosts have the places of those `overview` connects. An hour of
//! ICMP has 720 probes, one of TCP 240.

use super::showcase::{SHOWCASE_DATABASES, SHOWCASE_HOSTS, SHOWCASE_PRODUCTION, SHOWCASE_STAGING, showcase};
use super::{MockAgent, MockBackend, MockLatency, MockTarget, NOW, State};
use crate::backend::{AgentInfo, Installed};
use rokan_core::collect::latency::{LATENCY_TARGETS, LatencyPoint, LatencyTarget};
use rokan_core::collect::route::{RouteFault, RouteMethod};
use rokan_core::groups::Group;
use rokan_core::ssh::ManageFault;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(all(feature = "uniffi", feature = "mock"), derive(uniffi::Enum))]
pub enum MockLatencyScene {
    Boards,
    Empty,
    Silent,
    Unresolved,
    Alerts,
    Full,
    Many,
    Outdated,
}

type Host = (usize, &'static str, &'static str, &'static str, Option<Uuid>);

pub(super) const PERSONAL: Uuid = showcase(0x5c01, 3);
const WEB: &str = "prod-web-01";
const HOSTS: [Host; 8] = [
    (0, WEB, "deploy", "203.0.113.24", Some(SHOWCASE_PRODUCTION)),
    (8, "prod-web-02", "deploy", "203.0.113.25", Some(SHOWCASE_PRODUCTION)),
    (1, "prod-db-01", "root", "203.0.113.31", Some(SHOWCASE_DATABASES)),
    (10, "test-api-01", "root", "192.0.2.17", Some(SHOWCASE_STAGING)),
    (4, "test-worker-01", "deploy", "192.0.2.18", Some(SHOWCASE_STAGING)),
    (7, "nas-home", "admin", "198.51.100.8", Some(PERSONAL)),
    (5, "pi-lab", "pi", "198.51.100.9", Some(PERSONAL)),
    (6, "vps-tokyo", "root", "198.51.100.40", Some(PERSONAL)),
];
const MANY: [&str; 12] = [
    WEB,
    "prod-web-02",
    "prod-db-01",
    "prod-web-03",
    "prod-web-04",
    "prod-web-05",
    "prod-web-euw1-blue-01",
    "prod-web-07",
    "prod-web-08",
    "prod-web-09",
    "prod-web-10",
    "prod-web-11",
];
const WAYS: [(&str, &str, u32, u16); 12] = [
    ("prod-web-02", WEB, 300, 0),
    ("prod-web-02", "prod-db-01", 400, 0),
    ("prod-web-02", "test-api-01", 119_000, 0),
    ("prod-web-02", "test-worker-01", 20_000, 720),
    ("prod-db-01", WEB, 400, 0),
    ("prod-db-01", "prod-web-02", 400, 0),
    ("prod-db-01", "test-api-01", 118_000, 0),
    ("prod-db-01", "nas-home", 39_000, 15),
    ("test-api-01", WEB, 121_000, 0),
    ("test-api-01", "prod-db-01", 122_000, 0),
    ("test-api-01", "test-worker-01", 20_000, 720),
    ("test-api-01", "nas-home", 164_000, 0),
];
const FULL: [(&str, &str, Option<u16>, u32, u16); 6] = [
    ("东京出口", "192.0.2.141", None, 52_000, 0),
    ("香港出口", "192.0.2.142", None, 35_000, 1),
    ("", "git.example.com", Some(443), 73_000, 0),
    ("备用线路", "192.0.2.143", None, 88_000, 0),
    ("", "192.0.2.144", None, 12_000, 0),
    ("", "192.0.2.145", None, 27_000, 0),
];

const MINUTE: u64 = 60;
const HOUR: u64 = 3600;
const DAY: u64 = 24 * HOUR;
const HALF: u64 = 1800;

fn quiet(at: u64, step: u64, probes: u16, average: u32, jitter: u32) -> LatencyPoint {
    let turn = (at / step) as f64;
    let wave = (turn / 3.0).sin() * 0.6 + (turn / 7.3).sin() * 0.4;
    let average = average.saturating_add_signed((wave * f64::from(jitter) * 0.5) as i32);
    LatencyPoint {
        at,
        received: probes,
        lost: 0,
        min: average - jitter,
        average,
        max: average + jitter * 3 / 2,
        jitter,
    }
}

fn silent(point: &mut LatencyPoint) {
    *point = LatencyPoint {
        at: point.at,
        received: 0,
        lost: point.received + point.lost,
        min: 0,
        average: 0,
        max: 0,
        jitter: 0,
    };
}

fn lose(point: &mut LatencyPoint, lost: u16) {
    point.received -= lost;
    point.lost += lost;
}

fn spike(point: &mut LatencyPoint, lost: u16, [min, average, max, jitter]: [u32; 4]) {
    lose(point, lost);
    (point.min, point.average, point.max, point.jitter) = (min, average, max, jitter);
}

struct Clock {
    minute: u64,
    half: u64,
}

impl Clock {
    fn fill(&self, target: &mut MockTarget, average: u32, jitter: u32) {
        let probes = if target.row.target.method == RouteMethod::Icmp { 12 } else { 4 };
        let minutes = (self.minute - 7 * DAY..self.minute + HOUR).step_by(MINUTE as usize);
        target.fine = minutes.map(|at| quiet(at, MINUTE, probes, average, jitter)).collect();
        let halves = (self.half - 90 * DAY..self.half).step_by(HALF as usize);
        target.coarse = halves.map(|at| quiet(at, HALF, probes * 30, average, jitter)).collect();
        target.row.last = Some(average);
    }

    fn ago<'a>(&self, target: &'a mut MockTarget, minutes: u64) -> &'a mut LatencyPoint {
        let at = self.minute - minutes * MINUTE;
        target.fine.iter_mut().find(|point| point.at == at).unwrap()
    }

    fn spread(&self, target: &mut MockTarget, lost: u16) {
        if lost == 720 {
            target.fine.iter_mut().for_each(silent);
            (target.row.last, target.row.target.alert_loss) = (None, None);
            return;
        }
        for part in 0..lost {
            lose(self.ago(target, 1 + u64::from(part) * 47 % 40), 1);
        }
    }

    fn api(&self, target: &mut MockTarget) {
        self.fill(target, 118_000, 1_230);
        for (start, scale) in [(0, 1), (9 * 60, 2), (17 * 60, 2)] {
            let high = 153_000 - 8_000 * (scale - 1);
            spike(self.ago(target, start + 37), 4, [120_000, 125_000, high, 4_300]);
            spike(self.ago(target, start + 38), 2, [117_000, 121_000, high - 15_000, 2_600]);
            spike(self.ago(target, start + 36), 2, [117_000, 120_000, high - 18_000, 2_400]);
            spike(self.ago(target, start + 11), 2, [117_000, 119_000, 130_000, 2_000]);
        }
        for point in &mut target.coarse {
            (point.jitter, point.max) = (1_600, point.max + 2_000);
        }
        let len = target.coarse.len();
        for (part, high) in [(10, 140_000), (32, 184_000), (64, 156_000), (81, 143_000)] {
            for point in &mut target.coarse[len * part / 100..][..2] {
                spike(point, 200, [117_000, 124_000, high, 3_900]);
            }
        }
        target.coarse.drain(len * 52 / 100..len * 55 / 100);
    }

    fn silence(&self, target: &mut MockTarget) {
        self.fill(target, 41_000, 1_700);
        spike(self.ago(target, 15 * 60), 0, [40_000, 46_000, 61_000, 3_000]);
        let from = self.minute - DAY / 5;
        target.fine.iter_mut().filter(|point| point.at >= from).for_each(silent);
        target.row.last = None;
    }

    fn unresolved(&self, target: &mut MockTarget) {
        self.fill(target, 23_000, 800);
        spike(self.ago(target, 57), 0, [22_000, 23_500, 26_000, 900]);
        target.fine.retain(|point| point.at < self.minute - 53 * MINUTE);
        (target.row.last, target.row.address, target.row.fault) = (None, None, Some(RouteFault::Resolve));
    }

    fn slow(&self, target: &mut MockTarget) {
        self.fill(target, 118_000, 1_230);
        let from = self.minute - 14 * MINUTE;
        for point in target.fine.iter_mut().filter(|point| point.at >= from) {
            *point = quiet(point.at, MINUTE, 12, 184_000, 1_600);
        }
        (target.row.last, target.row.target.alert_delay) = (Some(184_000), Some(150));
    }

    fn lossy(&self, target: &mut MockTarget) {
        self.fill(target, 43_000, 1_900);
        let from = self.minute - 18 * MINUTE;
        for point in target.fine.iter_mut().filter(|point| point.at >= from) {
            let [lost, average, max] = if (point.at / MINUTE).is_multiple_of(2) {
                [5, 47_000, 70_000]
            } else {
                [4, 44_500, 58_000]
            };
            spike(point, lost as u16, [41_000, average, max, 3_600]);
        }
        target.row.last = Some(45_000);
    }
}

fn address(name: &str) -> (Uuid, &'static str) {
    let host = HOSTS.iter().find(|host| host.1 == name).unwrap();
    (SHOWCASE_HOSTS[host.0], host.3)
}

fn typed(label: &str, address: &str, port: Option<u16>) -> LatencyTarget {
    LatencyTarget {
        id: 0,
        address: address.into(),
        host: None,
        label: Some(label.to_owned()).filter(|label| !label.is_empty()),
        method: port.map_or(RouteMethod::Icmp, |port| RouteMethod::Tcp { port }),
        alert_loss: Some(10),
        alert_delay: None,
    }
}

fn saved(host: Uuid, address: &str) -> LatencyTarget {
    LatencyTarget {
        host: Some(host.to_string()),
        ..typed("", address, None)
    }
}

impl MockLatencyScene {
    fn web(self, agent: &mut MockLatency, clock: &Clock) {
        let host = |name| {
            let (id, address) = address(name);
            saved(id, address)
        };
        if self == Self::Full {
            clock.fill(agent.add(host("prod-web-02")), 300, 100);
        }
        let db = agent.add(host("prod-db-01"));
        clock.fill(db, 400, 100);
        let gap = clock.minute - DAY * 46 / 100..clock.minute - DAY * 34 / 100;
        db.fine.retain(|point| !gap.contains(&point.at));
        let api = agent.add(host("test-api-01"));
        if self == Self::Alerts {
            clock.slow(api)
        } else {
            clock.api(api)
        }
        if self == Self::Full {
            clock.fill(agent.add(host("nas-home")), 38_000, 900);
        }
        if self == Self::Unresolved {
            clock.unresolved(agent.add(typed("", "vpn.example.com", None)));
        } else {
            let office = agent.add(typed("办公室出口", "192.0.2.140", None));
            match self {
                Self::Silent => clock.silence(office),
                Self::Alerts => clock.lossy(office),
                _ => clock.fill(office, 42_000, 1_700),
            }
        }
        clock.fill(agent.add(typed("", "192.0.2.53", Some(443))), 9_100, 300);
        if self == Self::Full {
            for (label, address, port, average, lost) in FULL {
                let target = agent.add(typed(label, address, port));
                clock.fill(target, average, average / 40);
                clock.spread(target, lost);
            }
            for n in agent.targets.len()..LATENCY_TARGETS {
                clock.fill(agent.add(typed("", &format!("192.0.2.{}", 150 + n), None)), 20_000 + 1_000 * n as u32, 500);
            }
        }
    }
}

impl State {
    pub(super) fn keep_hosts(&mut self, scene: impl Fn(usize) -> Option<(&'static str, &'static str, String, Option<Uuid>)>) {
        let host = |id| scene(SHOWCASE_HOSTS.iter().position(|host| *host == id)?);
        self.connections.retain(|profile| host(profile.id).is_some());
        for profile in &mut self.connections {
            let Some((name, user, address, group)) = host(profile.id) else { continue };
            (profile.name, profile.user, profile.host, profile.group) = (name.into(), user.into(), address, group);
            profile.jump.clear();
        }
        for profile in &self.connections {
            let installed = if profile.name == "nas-home" { Installed::Absent } else { Installed::Running };
            self.monitors.entry(profile.id).or_default().agent = Some(MockAgent {
                probe: Ok(Some(AgentInfo::linux(installed))),
                install: Ok(()),
                upgrade: Ok(()),
                root_check: Ok(()),
                uninstall: Ok(()),
                past: None,
            });
        }
        let hosts: Vec<Uuid> = self.connections.iter().map(|profile| profile.id).collect();
        self.forwards.retain(|forward| hosts.contains(&forward.draft.connection));
        self.latencies.clear();
    }
}

impl MockBackend {
    pub fn set_latency_scene(&self, scene: MockLatencyScene) {
        let mut state = self.lock();
        if !state.groups.iter().any(|group| group.id == PERSONAL) {
            state.groups.push(Group {
                id: PERSONAL,
                parent: None,
                name: "Personal".into(),
                updated_at: NOW,
            });
        }
        let many = scene == MockLatencyScene::Many;
        state.keep_hosts(|place| {
            if many {
                let address = format!("203.0.113.{}", 24 + place);
                return Some((*MANY.get(place)?, "deploy", address, Some(SHOWCASE_PRODUCTION)));
            }
            let &(_, name, user, address, group) = HOSTS.iter().find(|host| host.0 == place)?;
            Some((name, user, address.to_owned(), group))
        });
        let hosts: Vec<Uuid> = state.connections.iter().map(|profile| profile.id).collect();
        let now = MockLatency::default().now();
        let clock = Clock {
            minute: now - now % MINUTE,
            half: now - now % HALF,
        };
        if many {
            for (a, &from) in hosts.iter().enumerate() {
                for (b, &to) in hosts.iter().enumerate().filter(|(b, _)| *b != a && (a * 5 + b * 3) % 4 != 0) {
                    let average = if a == 6 || b == 6 { 38_000 } else { 400 };
                    let target = state.latencies.entry(from).or_default().add(saved(to, &format!("203.0.113.{}", 24 + b)));
                    clock.fill(target, average, average / 10);
                    clock.spread(target, if (a, b) == (4, 6) { 9 } else { 0 });
                }
            }
            return;
        }
        if scene == MockLatencyScene::Empty {
            return;
        }
        let web = state.latencies.entry(address(WEB).0).or_default();
        web.fault = (scene == MockLatencyScene::Outdated).then_some(ManageFault::NeedsUpdate);
        scene.web(web, &clock);
        for (from, to, average, lost) in WAYS {
            let (end, place) = address(to);
            let target = state.latencies.entry(address(from).0).or_default().add(saved(end, place));
            clock.fill(target, average, if average < 1_000 { 100 } else { average / 90 });
            clock.spread(target, lost);
        }
    }
}
