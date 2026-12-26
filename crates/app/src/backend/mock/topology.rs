//! The scenes of the topology. `Topology` and `TopologyFaults` are the boards on the hosts of `MockTunnelScene`, of which
//! five are connected there: `prod-web-01`, `prod-web-02`, `prod-db-01`, `test-api-01` and `nas-home`. `TopologyEmpty` has no
//! forward. `TopologyMany` has fourteen hosts of its own, which all have an agent.
//!
//! A `Tunnel` is the entry, the target, the transport, or none for WireGuard, and how the link is.

use super::tunnels::{Lead, led, mock_ufw};
use super::{MockLink, MockTunnelScene, MockTunnels, State};
use rokan_core::collect::manage::{Forward, RuleProtocol};
use rokan_core::collect::tunnel::{Protocol, RuleFault, RuleStatus, Side, Transport, TunnelRule};

const MANY: [&str; 14] = [
    "edge-hk",
    "edge-sg",
    "edge-tyo",
    "edge-fra",
    "app-01",
    "app-02",
    "app-03",
    "app-04",
    "app-05",
    "app-06",
    "db-main",
    "db-replica",
    "cache-01",
    "backup-nas",
];
const TCP: Option<Transport> = Some(Transport::Tcp);
const QUIC: Option<Transport> = Some(Transport::Quic);

type Tunnel = (&'static str, &'static str, Option<Transport>, MockLink);

const LINKS: [Tunnel; 12] = [
    ("edge-hk", "app-01", TCP, MockLink::Up(2_100)),
    ("edge-hk", "app-02", TCP, MockLink::Up(2_300)),
    ("edge-hk", "app-03", TCP, MockLink::Up(2_200)),
    ("edge-sg", "app-03", QUIC, MockLink::Up(34_000)),
    ("edge-sg", "app-04", QUIC, MockLink::Up(35_000)),
    ("edge-tyo", "app-05", None, MockLink::Up(48_000)),
    ("edge-fra", "app-06", None, MockLink::Down(1260)),
    ("app-01", "db-main", TCP, MockLink::Up(400)),
    ("app-02", "db-main", TCP, MockLink::Up(500)),
    ("app-04", "db-main", TCP, MockLink::Up(700)),
    ("db-main", "db-replica", None, MockLink::Up(400)),
    ("db-main", "backup-nas", TCP, MockLink::Up(41_000)),
];

impl State {
    fn link(&mut self, (entry, target, transport, link): Tunnel, caller: usize, rule: TunnelRule) {
        let places = [entry, target].map(|name| self.tunnel_place(name));
        let called = &places[1 - caller];
        let own = &self.tunnels[&called.0];
        let port = if transport.is_some() { own.port } else { own.wireguard.port };
        let dial = format!("{}:{port}", called.1);
        let hosts = [(places[0].0, entry), (places[1].0, target)];
        self.lead(Lead {
            entry: hosts[0],
            target: hosts[1],
            caller,
            dial: &dial,
            transport,
            rule,
        });
        for (own, other) in [(0, 1), (1, 0)] {
            let key = self.tunnels[&hosts[other].0].key.clone().unwrap();
            self.tunnels.get_mut(&hosts[own].0).unwrap().links.insert(key, link);
        }
    }

    fn lead_plain(&mut self, entry: &str, target: &str, port: u16, to_port: u16) {
        let ((entry, _), (_, address)) = (self.tunnel_place(entry), self.tunnel_place(target));
        let firewall = &mut self.management.entry(entry).or_default().firewall;
        firewall.as_mut().unwrap().forwards.push(Forward {
            protocol: RuleProtocol::Tcp,
            port,
            source: None,
            to_address: Some(address),
            to_port,
        });
    }

    pub(super) fn topology_scene(&mut self, scene: MockTunnelScene) {
        let faults = scene == MockTunnelScene::TopologyFaults;
        let postgres = |id| led(id, Protocol::Tcp, 5432, Some("10.0.0.0/8"), Some("127.0.0.1"), 5432, "postgres");
        let node = led(2, Protocol::Tcp, 8081, None, None, 8080, "node");
        let nas = led(3, Protocol::Tcp, 5000, None, None, 5000, "synology");
        let away = if faults { MockLink::Down(1260) } else { MockLink::Up(6_200) };
        self.link(("prod-web-01", "prod-db-01", TCP, MockLink::Up(800)), 0, postgres(1));
        self.link(("prod-web-01", "prod-web-02", None, MockLink::Up(600)), 0, node);
        self.link(("prod-web-01", "nas-home", QUIC, away), 1, nas);
        if !faults {
            self.link(("prod-web-02", "prod-db-01", TCP, MockLink::Up(700)), 0, postgres(4));
            self.lead_plain("test-api-01", "prod-db-01", 15432, 5432);
            return;
        }
        let redis = led(5, Protocol::Tcp, 6379, None, Some("127.0.0.1"), 6379, "redis-server");
        self.link(("prod-web-01", "test-api-01", TCP, MockLink::Down(5)), 1, redis);
        let ((web, _), (other, _)) = (self.tunnel_place("prod-web-01"), self.tunnel_place("prod-web-02"));
        let silent = RuleStatus {
            id: 1,
            active: 0,
            refused: 0,
            received: 0,
            sent: 0,
            fault: Some(RuleFault::Target),
        };
        self.tunnels.get_mut(&web).unwrap().traffic.insert(1, silent);
        self.tunnels.get_mut(&other).unwrap().peers[0].rules[0].side = Side::Exit { address: None, port: 8000 };
    }

    pub(super) fn topology_many(&mut self) {
        self.keep_hosts(|place| Some((*MANY.get(place)?, "deploy", format!("203.0.113.{}", 24 + place), None)));
        self.tunnels.clear();
        for name in MANY {
            let (id, address) = self.tunnel_place(name);
            self.management.entry(id).or_default().firewall = Some(mock_ufw());
            let tunnels = MockTunnels {
                port: 28417,
                egress: address.parse().ok(),
                ..MockTunnels::default()
            };
            self.tunnels.insert(id, tunnels);
        }
        for (id, link) in (1..).zip(LINKS) {
            let local = link.2.map(|_| "127.0.0.1");
            self.link(link, 0, led(id, Protocol::Tcp, 8000 + id as u16, None, local, 8080, "app"));
        }
        self.lead_plain("app-05", "cache-01", 6379, 6379);
    }
}
