//! Every route run stays open until its receiver is gone or `end` is called. The runs are kept in the
//! order they began. With a scene every run gets its report at once.
//!
//! A scene is a dialog of the boards: `Home` measures between this computer and a server, `Servers` between
//! two servers. A row has the first address, how many more there are, the lost shots of a hundred, and the
//! average, smallest and largest time and the jitter in tenths of a millisecond.

use super::MockBackend;
use rokan_core::collect::route::{RouteEnd, RouteHop, RouteMethod, RouteReport, RouteRequest, RouteUpdate};
use rokan_core::ssh::ManageFault;
use rokan_mmdb::Network;
use std::net::{IpAddr, Ipv4Addr};
use std::path::Path;
use tokio::sync::mpsc::{Sender, UnboundedReceiver, UnboundedSender, unbounded_channel};
use uuid::Uuid;

pub(super) enum Step {
    Update(Result<RouteUpdate, Vec<u8>>),
    End(Result<(), ManageFault>),
}

#[derive(Clone)]
pub struct MockRoute {
    pub host: Option<Uuid>,
    pub request: RouteRequest,
    steps: UnboundedSender<Step>,
}

impl MockRoute {
    pub fn running(&self) -> bool {
        !self.steps.is_closed()
    }

    pub fn send(&self, update: RouteUpdate) {
        let _ = self.steps.send(Step::Update(Ok(update)));
    }

    pub fn send_bytes(&self, frame: &[u8]) {
        let _ = self.steps.send(Step::Update(Err(frame.into())));
    }

    pub fn end(&self, result: Result<(), ManageFault>) {
        let _ = self.steps.send(Step::End(result));
    }
}

impl MockBackend {
    pub fn routes(&self) -> Vec<MockRoute> {
        self.lock().routes.clone()
    }

    pub fn set_route_scene(&self, scene: MockRouteScene) {
        self.lock().route_scene = Some(scene);
    }

    pub fn set_data_dir(&self, dir: &Path) {
        self.lock().data_dir = Some(dir.into());
    }

    pub(super) fn add_route(&self, host: Option<Uuid>, request: RouteRequest) -> UnboundedReceiver<Step> {
        let (steps, inbox) = unbounded_channel();
        let mut state = self.lock();
        if let Some(scene) = state.route_scene {
            let _ = steps.send(match scene {
                MockRouteScene::Refused if host.is_some() => Step::End(Err(ManageFault::Invalid)),
                _ => Step::Update(Ok(RouteUpdate::Report(scene.report(host.is_some(), request.method)))),
            });
        }
        state.routes.push(MockRoute { host, request, steps });
        inbox
    }
}

pub(super) async fn play<T>(
    mut steps: UnboundedReceiver<Step>,
    updates: Sender<T>,
    wrap: fn(Result<RouteUpdate, Vec<u8>>) -> T,
) -> Result<Vec<u8>, ManageFault> {
    loop {
        tokio::select! {
            () = updates.closed() => return Ok(Vec::new()),
            Some(step) = steps.recv() => match step {
                Step::Update(update) => {
                    let _ = updates.send(wrap(update)).await;
                }
                Step::End(result) => return result.map(|()| Vec::new()),
            },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(all(feature = "uniffi", feature = "mock"), derive(uniffi::Enum))]
pub enum MockRouteScene {
    Home,
    Servers,
    Proxy,
    Silent,
    Cut,
    Refused,
}

type Row = (&'static str, u8, u32, [u32; 4]);

const QUIET: Row = ("", 0, 0, [0; 4]);
const OUT: [Row; 12] = [
    ("192.168.1.1", 0, 0, [6, 5, 11, 1]),
    ("100.64.0.1", 0, 0, [31, 28, 40, 3]),
    QUIET,
    ("202.97.12.9", 1, 0, [82, 79, 96, 4]),
    ("202.97.94.21", 0, 0, [90, 88, 102, 3]),
    ("59.43.187.61", 0, 42, [114, 109, 148, 9]),
    ("59.43.246.5", 0, 0, [121, 118, 130, 3]),
    QUIET,
    ("59.43.182.98", 2, 0, [302, 298, 321, 5]),
    ("198.51.100.129", 0, 0, [316, 310, 344, 6]),
    ("203.0.113.1", 0, 0, [318, 312, 339, 5]),
    ("203.0.113.24", 0, 0, [320, 314, 341, 4]),
];
const BACK: [Row; 11] = [
    ("203.0.113.1", 0, 0, [4, 3, 9, 1]),
    ("198.51.100.130", 0, 0, [9, 7, 18, 2]),
    QUIET,
    ("202.97.90.33", 0, 0, [22, 19, 41, 4]),
    ("202.97.61.102", 1, 3, [418, 382, 770, 61]),
    ("202.97.33.153", 0, 3, [425, 388, 794, 64]),
    ("202.97.12.10", 0, 2, [430, 391, 802, 62]),
    QUIET,
    ("61.152.24.14", 0, 3, [446, 403, 817, 66]),
    QUIET,
    ("192.0.2.77", 0, 3, [471, 420, 849, 68]),
];
const SERVERS: [Row; 7] = [
    ("203.0.113.1", 0, 0, [4, 3, 9, 1]),
    ("198.51.100.130", 0, 0, [8, 7, 16, 2]),
    ("129.250.6.1", 1, 0, [14, 12, 30, 3]),
    ("129.250.2.41", 0, 0, [1084, 1079, 1112, 6]),
    QUIET,
    ("192.0.2.1", 0, 0, [1176, 1170, 1198, 5]),
    ("192.0.2.17", 0, 0, [1180, 1173, 1204, 5]),
];
const SERVERS_BACK: [Row; 9] = [
    ("192.0.2.1", 0, 0, [5, 4, 9, 1]),
    ("129.250.2.42", 0, 0, [12, 10, 21, 2]),
    QUIET,
    QUIET,
    ("129.250.6.2", 0, 0, [1192, 1185, 1230, 6]),
    QUIET,
    ("198.51.100.129", 0, 0, [1203, 1197, 1226, 5]),
    ("203.0.113.1", 0, 0, [1206, 1199, 1231, 5]),
    ("203.0.113.24", 0, 0, [1210, 1202, 1238, 5]),
];
const PROXY: [Row; 2] = [("192.168.1.1", 0, 0, [6, 5, 11, 1]), ("8.8.8.8", 0, 0, [46, 41, 63, 4])];

impl MockRouteScene {
    pub(crate) fn report(self, server: bool, method: RouteMethod) -> RouteReport {
        let (rows, end): (&[Row], _) = match self {
            Self::Servers if method == (RouteMethod::Tcp { port: 22 }) => (&SERVERS_BACK, None),
            Self::Servers => (&SERVERS, None),
            _ if server => (&BACK, None),
            Self::Home | Self::Refused => (&OUT, None),
            Self::Proxy => (&PROXY, None),
            Self::Silent => (&OUT[..10], Some("203.0.113.24")),
            Self::Cut => (&OUT[..5], Some("192.0.2.18")),
        };
        let hops = (1..).zip(rows).map(|(ttl, row)| hop(ttl, row)).collect();
        RouteReport {
            target: end.unwrap_or(rows[rows.len() - 1].0).parse().unwrap(),
            end: if end.is_some() { RouteEnd::Silent } else { RouteEnd::Reached },
            hops,
        }
    }
}

fn hop(ttl: u8, &(address, others, lost, times): &Row) -> RouteHop {
    let first = address.parse::<Ipv4Addr>().ok();
    let received = if first.is_some() { 100 - lost } else { 0 };
    let [average, min, max, jitter] = times.map(|tenths| first.map(|_| tenths * 100));
    let more = |n: u8| (Ipv4Addr::from_bits(first.unwrap().to_bits() + 4 * u32::from(n)).into(), 2);
    let own = first.map(|ip| (ip.into(), received - 2 * u32::from(others)));
    RouteHop {
        ttl,
        addresses: own.into_iter().chain((1..=others).map(more)).collect(),
        received,
        lost: 100 - received,
        last: average,
        average,
        min,
        max,
        jitter,
    }
}

pub(super) fn network(ip: IpAddr) -> Option<Network> {
    let IpAddr::V4(v4) = ip else { return None };
    let (number, name) = match v4.octets() {
        [202, 97, ..] | [61, 152, ..] => (4134, "CHINANET-BACKBONE"),
        [198, 51, 100, _] | [203, 0, 113, _] => (64500, "示例机房"),
        [129, 250, ..] => (2914, "NTT"),
        [192, 0, 2, 77] => (64501, "示例宽带"),
        [192, 0, 2, _] => (64502, "示例云"),
        [8, 8, 8, 8] => (15169, "Google"),
        _ => return None,
    };
    let name = name.into();
    Some(Network { number, name })
}
