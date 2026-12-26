//! The tunnels of each server as its agent keeps them, with the requests for them and for what listens there. All
//! servers share one network: a link is up when both sides know each other, one of them calls, both use the same
//! transport and the called one is not `closed`. A name resolves to what `names` says, an address to itself.
//! A wrong revision, a missing rule and a number used twice are refused as the agent does it, and no other mistake but
//! those that only WireGuard knows: another address than the one a server has, an exit at a foreign address, no tools.
//!
//! WireGuard needs its interface to be `up` on both servers, which every change to such a tunnel makes it. A server has
//! no tools at first; `Package` installs them, or ends as `failure` says, or never if it is `endless`. The WireGuard
//! key of a server is made of the same bytes as its other one, whose text begins with 16 characters that all keys
//! share. A `Lead` without a `transport` is WireGuard, and its `dial` is where `caller` finds the other server.
//!
//! `break_agents` spoils one of the next requests to the agents, counted over all servers. `agent_writes` returns
//! the requests that changed something, or tried to, in their order.
//!
//! `MockTunnelScene` is what the boards of the form show, on the hosts of the latency boards. `prod-db-01` has a
//! database for itself only, `prod-web-02` a service for everyone and `test-api-01` stands behind address translation.
//! `nas-home` has an agent and no public address, `test-worker-01` has no agent and `pi-lab` an old one. In `Standing`
//! a tunnel leads from `prod-web-01` to `prod-db-01`. In `Slow` no link comes up. In `Failing` the service does not
//! start on `prod-web-01`.
//!
//! The scenes from `List` on are those of the list and its states: forwards of the firewall, one through a tunnel to
//! `prod-db-01` and one to `nas-home`, which calls. In `Connecting` the first is down for a moment, in `Unreachable`
//! the second for long. In `Differs` there is a third to `prod-web-02`, which allows another port. In `NoService` the
//! database does not answer, in `Limit` it has as many connections as it can get. In `Orphaned` only `prod-db-01` still
//! knows the tunnel. That a host is not connected is up to whoever takes the picture.
//!
//! WireGuard has scenes of its own, those of the form first. In `Fresh` it can be chosen for `prod-web-02`, and the tools
//! are missing on every host. In `Installing` their installation does not end, in `Locked` it fails on `prod-web-02`.
//! In `NoKernel` the kernel of `prod-web-02` has no WireGuard, in `NoFirewall` the entry has no firewall. In
//! `WireGuardStanding` there is such a tunnel already. The others are lists as above with a third forward, to
//! `prod-web-02` over WireGuard: `WireGuard` is in order, `WireGuardUnreachable` has lost the other host,
//! `WireGuardDiffers` leads to another port than is allowed there, in `WireGuardDown` the interface of the entry is
//! down and in `WireGuardForwardless` its firewall has lost the forward.
//!
//! The scenes from `Topology` on are in `topology`.

use super::manage::{answer, data};
use super::{MockAgent, MockBackend, MockLatencyScene, State};
use crate::backend::{AgentInfo, Installed};
use crate::route::{Reach, reach};
use rokan_core::collect::manage::{
    Direction, FirewallEntry, FirewallKind, FirewallState, Forward, Listener, ManageError, ManageRequest, Package, PackageAction, PortRange, Rule, RuleAction,
    RuleProtocol,
};
use rokan_core::collect::network::Network;
use rokan_core::collect::sites::{InstallChunk, InstallFailure, Installer};
use rokan_core::collect::tunnel::{
    LinkState, ListenFaults, Opening, PeerStatus, Protocol, PublicKey, RULE_CONNECTIONS, RuleFault, RuleStatus, Side, Traffic, Transport, Tunnel, TunnelKind,
    TunnelOffer, TunnelPeer, TunnelRule, TunnelService, TunnelState, WireGuardKey, WireGuardOffer, WireGuardOwn, WireGuardSupport, is_host,
};
use rokan_core::ssh::ManageFault;
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr};
use std::time::Duration;
use tokio::time::Instant;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(all(feature = "uniffi", feature = "mock"), derive(uniffi::Enum))]
pub enum MockTunnelScene {
    Fresh,
    Standing,
    Slow,
    Failing,
    List,
    Connecting,
    Unreachable,
    Differs,
    NoService,
    Limit,
    Orphaned,
    Installing,
    Locked,
    NoKernel,
    NoFirewall,
    WireGuardStanding,
    WireGuard,
    WireGuardUnreachable,
    WireGuardDiffers,
    WireGuardDown,
    WireGuardForwardless,
    Topology,
    TopologyFaults,
    TopologyEmpty,
    TopologyMany,
}

/// `Up` for how long there and back, in microseconds, or `Down` for how many seconds.
#[derive(Clone, Copy)]
pub enum MockLink {
    Up(u32),
    Down(u64),
}

/// `unlisted` is what every request for the tunnels ends with. `down`: for how many seconds a link has been down that is
/// not up. `link` is its state then. `links` are those of single tunnels, by the key of the other server. `traffic` is
/// by rule.
#[derive(Default)]
pub struct MockTunnels {
    pub key: Option<PublicKey>,
    pub port: u16,
    pub revision: u64,
    pub peers: Vec<TunnelPeer>,
    pub listeners: Vec<Listener>,
    pub names: HashMap<String, IpAddr>,
    pub egress: Option<IpAddr>,
    pub closed: bool,
    pub refusal: Option<ManageError>,
    pub unlisted: Option<ManageError>,
    pub busy: u32,
    pub silent: bool,
    pub listen: ListenFaults,
    pub link: Option<LinkState>,
    pub down: Option<u64>,
    pub links: HashMap<PublicKey, MockLink>,
    pub traffic: HashMap<u32, RuleStatus>,
    pub wireguard: MockWireGuard,
}

/// The address stays once a tunnel had it. `bare`: the interface has lost its peers, until the next change.
/// `unmeasured`: a ping gets no answer. `failure` is how the installation ends, with what it prints.
pub struct MockWireGuard {
    pub support: WireGuardSupport,
    pub port: u16,
    pub address: Option<Ipv4Addr>,
    pub networks: Vec<Network>,
    pub up: bool,
    pub bare: bool,
    pub unmeasured: bool,
    pub failure: Option<(InstallFailure, String)>,
    pub endless: bool,
    job: Vec<InstallChunk>,
}

impl Default for MockWireGuard {
    fn default() -> Self {
        Self {
            support: WireGuardSupport::Tools,
            port: 41873,
            address: None,
            networks: Vec::new(),
            up: false,
            bare: false,
            unmeasured: false,
            failure: None,
            endless: false,
            job: Vec::new(),
        }
    }
}

impl MockWireGuard {
    fn install(&mut self, action: PackageAction) {
        let (installer, package) = (Installer::Apt, Package::WireGuard);
        self.job = vec![InstallChunk::Started { package, installer, action }];
        let (failure, output) = self.failure.clone().unzip();
        self.job.extend(output.map(|text| InstallChunk::Output { text }));
        if failure.is_none() && !self.endless {
            self.support = WireGuardSupport::Ready;
        }
        self.job.push(InstallChunk::Done {
            installed: failure.is_none(),
            enabled: false,
            started: false,
            code: Some(if failure.is_some() { 100 } else { 0 }),
            failure,
            notes: vec![],
            version: None,
        });
    }

    fn apply(&mut self, peer: &TunnelPeer, address: Option<Ipv4Addr>) -> Result<(), ManageError> {
        let address = match (&peer.kind, address) {
            (TunnelKind::Direct { .. }, None) => return Ok(()),
            (TunnelKind::WireGuard { .. }, Some(address)) => address,
            _ => return Err(ManageError::Invalid),
        };
        if self.support != WireGuardSupport::Ready {
            return Err(ManageError::UNAVAILABLE);
        }
        let foreign = |rule: &TunnelRule| matches!(rule.side, Side::Exit { address: Some(at), .. } if at != IpAddr::from(address));
        if self.address.is_some_and(|own| own != address) || peer.rules.iter().any(foreign) {
            return Err(ManageError::Invalid);
        }
        (self.address, self.up, self.bare) = (Some(address), true, false);
        Ok(())
    }
}

/// `Refused` changes nothing, `Unanswered` neither, and `Lost` does but its answer does not arrive.
#[derive(Clone)]
pub enum MockBreak {
    Refused(ManageError),
    Unanswered(ManageFault),
    Lost(ManageFault),
}

impl MockTunnels {
    fn offer(&mut self, host: Uuid) -> (PublicKey, u16) {
        let raw = [host.as_bytes().as_slice(), host.as_bytes().as_slice()].concat();
        if self.port == 0 {
            self.port = 28417;
        }
        let key = self.key.get_or_insert_with(|| PublicKey::from_raw(&raw).unwrap());
        (key.clone(), self.port)
    }

    fn wire_key(&self) -> Option<WireGuardKey> {
        let key = String::from(self.key.clone()?);
        WireGuardKey::try_from(key[16..].to_owned()).ok()
    }

    fn wire_peers(&self) -> bool {
        self.peers.iter().any(|peer| matches!(peer.kind, TunnelKind::WireGuard { .. }))
    }

    fn change(&mut self, revision: u64) -> Result<(), ManageError> {
        if revision != self.revision {
            return Err(ManageError::Conflict);
        }
        self.revision += 1;
        Ok(())
    }
}

fn writes(request: &ManageRequest) -> bool {
    use ManageRequest::*;
    matches!(
        request,
        TunnelPrepare { .. } | TunnelApply { .. } | TunnelRemove { .. } | GuardedApply { .. } | GuardedConfirm { .. } | GuardedRevert { .. } | Package { .. }
    )
}

impl State {
    pub(super) fn reply(&mut self, host: Uuid, request: ManageRequest) -> Result<Vec<u8>, ManageFault> {
        if writes(&request) {
            self.agent_writes.push((host, request.clone()));
        }
        match self.broken() {
            Some(MockBreak::Refused(error)) => answer(Err(error)),
            Some(MockBreak::Unanswered(fault)) => Err(fault),
            Some(MockBreak::Lost(fault)) => self.carry_out(host, request).and(Err(fault)),
            None => self.carry_out(host, request),
        }
    }

    fn broken(&mut self) -> Option<MockBreak> {
        match &mut self.agent_break {
            Some((0, _)) => self.agent_break.take().map(|(_, broken)| broken),
            Some((left, _)) => {
                *left -= 1;
                None
            }
            None => None,
        }
    }

    pub(super) fn installation(&mut self, host: Uuid) -> Result<Vec<(Instant, Vec<u8>)>, ManageFault> {
        let broken = self.broken();
        let own = self.tunnels.get(&host).filter(|own| !own.wireguard.job.is_empty());
        let chunks = match own {
            Some(own) => {
                let time = |chunk: &InstallChunk| {
                    let late = own.wireguard.endless && matches!(chunk, InstallChunk::Done { .. });
                    Instant::now() + if late { Duration::from_secs(3600) } else { Duration::ZERO }
                };
                let chunk = |chunk| data(chunk).map(|body| (time(chunk), body)).map_err(|_| ManageFault::Invalid);
                own.wireguard.job.iter().map(chunk).collect::<Result<_, _>>()?
            }
            None => self.management.entry(host).or_default().install_view()?,
        };
        match broken {
            Some(MockBreak::Refused(error)) => Ok(vec![(Instant::now(), answer(Err(error))?)]),
            Some(MockBreak::Unanswered(fault) | MockBreak::Lost(fault)) => Err(fault),
            None => Ok(chunks),
        }
    }

    fn carry_out(&mut self, host: Uuid, request: ManageRequest) -> Result<Vec<u8>, ManageFault> {
        use ManageRequest::*;
        match request {
            TunnelList
            | TunnelPrepare { .. }
            | TunnelApply { .. }
            | TunnelRemove { .. }
            | ListenList
            | Package {
                package: self::Package::WireGuard,
                ..
            } => answer(self.tunnel_call(host, request)),
            request => self.management.entry(host).or_default().reply(request),
        }
    }

    fn tunnel_call(&mut self, host: Uuid, request: ManageRequest) -> Result<Vec<u8>, ManageError> {
        let own = self.tunnels.entry(host).or_default();
        if own.busy > 0 && writes(&request) {
            own.busy -= 1;
            return Err(ManageError::Busy);
        }
        match request {
            ManageRequest::TunnelList if let Some(error) = own.unlisted.clone() => return Err(error),
            ManageRequest::ListenList => return data(&own.listeners),
            ManageRequest::TunnelPrepare { peer: Some(peer) } if !is_host(&peer) => return Err(ManageError::Invalid),
            ManageRequest::TunnelPrepare { peer } => {
                let (key, port) = own.offer(host);
                let resolved = peer.and_then(|peer| peer.parse().ok().or_else(|| own.names.get(&peer).copied()));
                let egress = own.egress.filter(|_| resolved.is_some());
                let ready = own.wireguard.support == WireGuardSupport::Ready;
                let possible = ready || own.wireguard.support == WireGuardSupport::Tools;
                let wireguard = WireGuardOffer {
                    support: own.wireguard.support,
                    port: possible.then_some(own.wireguard.port),
                    key: own.wire_key().filter(|_| ready),
                    address: own.wireguard.address,
                    networks: own.wireguard.networks.clone(),
                };
                return data(TunnelOffer {
                    key,
                    port,
                    resolved,
                    egress,
                    wireguard,
                });
            }
            ManageRequest::Package { action, .. } => {
                own.wireguard.install(action);
                return data(());
            }
            ManageRequest::TunnelApply { revision, peer, address } => {
                if let Some(error) = own.refusal.clone() {
                    return Err(error);
                }
                let twice = |(i, rule): (usize, &TunnelRule)| peer.rules[..i].iter().any(|other| other.id == rule.id);
                if peer.rules.iter().enumerate().any(twice) {
                    return Err(ManageError::Invalid);
                }
                own.offer(host);
                if revision == own.revision {
                    own.wireguard.apply(&peer, address)?;
                }
                own.change(revision)?;
                match own.peers.iter_mut().find(|old| old.key == peer.key) {
                    Some(old) => *old = peer,
                    None => own.peers.push(peer),
                }
            }
            ManageRequest::TunnelRemove { revision, key, rule } => {
                let at = own.peers.iter().position(|peer| peer.key == key).ok_or(ManageError::NotFound)?;
                if rule.is_some_and(|id| !own.peers[at].rules.iter().any(|rule| rule.id == id)) {
                    return Err(ManageError::NotFound);
                }
                own.change(revision)?;
                match rule {
                    Some(id) => own.peers[at].rules.retain(|rule| rule.id != id),
                    None => drop(own.peers.remove(at)),
                }
                own.wireguard.up &= own.wire_peers();
            }
            _ => {}
        }
        data(self.tunnel_state(host))
    }

    fn tunnel_state(&self, host: Uuid) -> TunnelState {
        let own = &self.tunnels[&host];
        let now = crate::monitor::now() / 1000;
        let traffic = |id: u32| {
            own.traffic.get(&id).cloned().unwrap_or(RuleStatus {
                id,
                active: 0,
                refused: 0,
                received: 0,
                sent: 0,
                fault: None,
            })
        };
        let wire = |own: &MockTunnels, up| {
            Some(WireGuardOwn {
                key: own.wire_key()?,
                address: own.wireguard.address?,
                port: own.wireguard.port,
                up,
            })
        };
        let knows = |peer: &TunnelPeer, other: &MockTunnels| match &peer.kind {
            TunnelKind::WireGuard { key, address } => {
                wire(other, true).is_some_and(|other| (&other.key, &other.address) == (key, address)) && other.wireguard.up && !other.wireguard.bare
            }
            TunnelKind::Direct { .. } => true,
        };
        let status = |peer: &TunnelPeer| {
            let other = self.tunnels.values().find(|other| other.key.as_ref() == Some(&peer.key));
            let back = other.and_then(|other| Some((other, other.peers.iter().find(|back| Some(&back.key) == own.key.as_ref())?)));
            let up = back.is_some_and(|(other, back)| {
                let called = if peer.dial.is_some() { other } else { own };
                let same = std::mem::discriminant(&back.kind) == std::mem::discriminant(&peer.kind) && back.transport() == peer.transport();
                same && knows(peer, other) && knows(back, own) && back.dial.is_some() != peer.dial.is_some() && !called.closed
            });
            let set = own.links.get(&peer.key);
            let (rtt, down) = match set {
                Some(MockLink::Up(rtt)) => (Some(*rtt), own.down),
                Some(MockLink::Down(down)) => (None, Some(*down)),
                None => (None, own.down),
            };
            let up = up && !matches!(set, Some(MockLink::Down(_)));
            if let TunnelKind::WireGuard { .. } = peer.kind {
                let link = if down.is_some() { LinkState::Unreachable } else { LinkState::Connecting };
                return PeerStatus {
                    key: peer.key.clone(),
                    link: if up { LinkState::Up } else { link },
                    down: None,
                    handshake: if up { Some(now) } else { down.map(|down| now - down) },
                    rtt: (up && !own.wireguard.unmeasured).then_some(rtt.unwrap_or(600)),
                    rules: vec![],
                    traffic: Some(Traffic {
                        received: 12 << 20,
                        sent: 340 << 20,
                    }),
                };
            }
            PeerStatus {
                key: peer.key.clone(),
                link: if up { LinkState::Up } else { own.link.unwrap_or(LinkState::Connecting) },
                down: (!up).then(|| now - down.unwrap_or_default()),
                handshake: if up { Some(now) } else { down.map(|down| now - down) },
                rtt: up.then_some(rtt.unwrap_or(800)),
                rules: peer.rules.iter().map(|rule| traffic(rule.id)).collect(),
                traffic: None,
            }
        };
        let tunnel = |peer: &TunnelPeer| Tunnel {
            peer: peer.clone(),
            status: match peer.kind {
                TunnelKind::Direct { .. } => !own.silent,
                TunnelKind::WireGuard { .. } => own.wireguard.up && !own.wireguard.bare,
            }
            .then(|| status(peer)),
        };
        TunnelState {
            revision: own.revision,
            now,
            key: own.key.clone(),
            port: (own.port != 0).then_some(own.port),
            listen: own.listen,
            wireguard: wire(own, own.wireguard.up),
            tunnels: own.peers.iter().map(tunnel).collect(),
        }
    }

    pub(super) fn tunnel_place(&self, name: &str) -> (Uuid, String) {
        let profile = self.connections.iter().find(|profile| profile.name == name).unwrap();
        (profile.id, profile.host.clone())
    }
}

pub fn mock_listener(udp: bool, address: &str, port: u16, process: &str) -> Listener {
    Listener {
        protocol: if udp { RuleProtocol::Udp } else { RuleProtocol::Tcp },
        address: address.parse().ok(),
        port,
        process: Some(process.into()),
        unit: None,
    }
}

/// ufw that lets in SSH and refuses the rest.
pub fn mock_ufw() -> FirewallState {
    FirewallState {
        installer: Some(Installer::Apt),
        kind: Some(FirewallKind::Ufw),
        version: "0.36.2".into(),
        enabled: true,
        incoming: Some(RuleAction::Deny),
        outgoing: Some(RuleAction::Allow),
        outbound: true,
        entries: vec![FirewallEntry::Rule {
            rule: Rule {
                direction: Direction::In,
                action: RuleAction::Allow,
                ports: vec![PortRange { from: 22, to: 22 }],
                protocol: Some(RuleProtocol::Tcp),
                source: None,
                label: None,
                comment: None,
            },
            listener: Some("sshd".into()),
            current: false,
            sole: true,
        }],
        ..Default::default()
    }
}

impl MockBackend {
    pub fn edit_tunnels<T>(&self, host: Uuid, edit: impl FnOnce(&mut MockTunnels) -> T) -> T {
        edit(self.lock().tunnels.entry(host).or_default())
    }

    /// What this computer finds for the name of a host.
    pub fn set_address(&self, name: &str, address: &str) {
        self.lock().names.insert(name.into(), address.parse().unwrap());
    }

    pub fn set_firewall(&self, host: Uuid, firewall: Option<FirewallState>) {
        self.lock().management.entry(host).or_default().firewall = firewall;
    }

    pub fn firewall(&self, host: Uuid) -> Option<FirewallState> {
        self.lock().management.get(&host)?.firewall.clone()
    }

    pub fn break_agents(&self, after: u32, broken: MockBreak) {
        self.lock().agent_break = Some((after, broken));
    }

    pub fn agent_writes(&self) -> Vec<(Uuid, ManageRequest)> {
        self.lock().agent_writes.clone()
    }

    pub fn set_tunnel_scene(&self, scene: MockTunnelScene) {
        if scene == MockTunnelScene::TopologyMany {
            return self.lock().topology_many();
        }
        self.set_latency_scene(MockLatencyScene::Empty);
        let mut state = self.lock();
        for (name, installed) in [
            ("nas-home", Installed::Running),
            ("test-worker-01", Installed::Absent),
            ("pi-lab", Installed::Outdated),
        ] {
            let (id, _) = state.tunnel_place(name);
            state.monitors.entry(id).or_default().agent = Some(MockAgent {
                probe: Ok(Some(AgentInfo::linux(installed))),
                install: Ok(()),
                upgrade: Err(crate::backend::AgentFault::Other),
                root_check: Ok(()),
                uninstall: Ok(()),
                past: None,
            });
        }
        let (nas, _) = state.tunnel_place("nas-home");
        for profile in state.connections.iter_mut().filter(|profile| profile.id == nas) {
            profile.host = "192.168.1.20".into();
        }
        state.tunnels.clear();
        let sshd = || mock_listener(false, "", 22, "sshd");
        let hosts = [
            (
                "prod-web-01",
                31764,
                None,
                vec![mock_listener(false, "", 80, "nginx"), mock_listener(false, "", 443, "nginx")],
            ),
            ("prod-db-01", 28417, None, vec![mock_listener(false, "127.0.0.1", 5432, "postgres")]),
            (
                "prod-web-02",
                30219,
                None,
                vec![mock_listener(false, "", 8080, "node"), mock_listener(true, "127.0.0.53", 53, "systemd-resolve")],
            ),
            (
                "test-api-01",
                29853,
                Some("10.0.0.5"),
                vec![mock_listener(false, "127.0.0.1", 6379, "redis-server")],
            ),
            ("nas-home", 27106, Some("192.168.1.20"), vec![mock_listener(false, "", 5000, "synology")]),
        ];
        for (name, port, egress, mut listeners) in hosts {
            let (id, address) = state.tunnel_place(name);
            listeners.push(sshd());
            state.management.entry(id).or_default().firewall = Some(mock_ufw());
            let tunnels = MockTunnels {
                port,
                listeners,
                egress: egress.unwrap_or(&address).parse().ok(),
                closed: scene == MockTunnelScene::Slow,
                wireguard: MockWireGuard {
                    port: if name == "prod-web-02" { 41873 } else { port + 1000 },
                    endless: scene == MockTunnelScene::Installing,
                    ..MockWireGuard::default()
                },
                ..MockTunnels::default()
            };
            state.tunnels.insert(id, tunnels);
        }
        let ((web, _), (db, address)) = (state.tunnel_place("prod-web-01"), state.tunnel_place("prod-db-01"));
        if scene == MockTunnelScene::Failing {
            state.tunnels.get_mut(&web).unwrap().refusal = Some(ManageError::Failed {
                message: "Job for rokan-tunnel.service failed because the control process exited with error code.".into(),
            });
        }
        let (other, second) = state.tunnel_place("prod-web-02");
        let wireguard = &mut state.tunnels.get_mut(&other).unwrap().wireguard;
        match scene {
            MockTunnelScene::Locked => {
                let output = "E: Could not get lock /var/lib/dpkg/lock-frontend. It is held by process 2231 (unattended-upgr)";
                wireguard.failure = Some((InstallFailure::Locked, output.into()));
            }
            MockTunnelScene::NoKernel => wireguard.support = WireGuardSupport::Kernel,
            MockTunnelScene::NoFirewall => state.management.entry(web).or_default().firewall = Some(FirewallState::default()),
            MockTunnelScene::Standing => state.join((web, "prod-web-01"), (db, "prod-db-01"), &format!("{address}:28417")),
            MockTunnelScene::WireGuardStanding => state.join_wireguard((web, "prod-web-01"), (other, "prod-web-02"), &format!("{second}:41873")),
            MockTunnelScene::Topology | MockTunnelScene::TopologyFaults => state.topology_scene(scene),
            MockTunnelScene::Fresh | MockTunnelScene::Slow | MockTunnelScene::Failing | MockTunnelScene::Installing | MockTunnelScene::TopologyEmpty => {}
            _ => state.list_scene(scene),
        }
    }

    /// A tunnel that is there already: `entry` calls `target` and leads port 15432 to its database.
    pub fn join_tunnels(&self, entry: (Uuid, &str), target: (Uuid, &str), dial: &str) {
        self.lock().join(entry, target, dial);
    }

    /// The same over WireGuard: port 18080 leads to a service of `target` on port 8080. The forward and the rule for the
    /// service are in the firewalls, that for the tunnel is not.
    pub fn join_wireguard(&self, entry: (Uuid, &str), target: (Uuid, &str), dial: &str) {
        self.lock().join_wireguard(entry, target, dial);
    }
}

pub(super) struct Lead<'a> {
    pub(super) entry: (Uuid, &'a str),
    pub(super) target: (Uuid, &'a str),
    pub(super) caller: usize,
    pub(super) dial: &'a str,
    pub(super) transport: Option<Transport>,
    pub(super) rule: TunnelRule,
}

pub(super) fn led(id: u32, protocol: Protocol, port: u16, source: Option<&str>, address: Option<&str>, to: u16, name: &str) -> TunnelRule {
    TunnelRule {
        id,
        protocol,
        side: Side::Entry {
            port,
            source: source.and_then(|source| source.parse().ok()),
        },
        opened: true,
        service: Some(TunnelService {
            address: address.and_then(|address| address.parse().ok()),
            port: to,
            name: Some(name.into()),
            unit: Some(format!("{name}.service")),
        }),
    }
}

impl State {
    fn join(&mut self, entry: (Uuid, &str), target: (Uuid, &str), dial: &str) {
        self.lead(Lead {
            entry,
            target,
            caller: 0,
            dial,
            transport: Some(Transport::Tcp),
            rule: led(1, Protocol::Tcp, 15432, None, Some("127.0.0.1"), 5432, "postgres"),
        });
    }

    fn join_wireguard(&mut self, entry: (Uuid, &str), target: (Uuid, &str), dial: &str) {
        self.lead(Lead {
            entry,
            target,
            caller: 0,
            dial,
            transport: None,
            rule: led(1, Protocol::Tcp, 18080, None, None, 8080, "node"),
        });
    }

    fn wire(&mut self, hosts: [Uuid; 2], rule: &TunnelRule) -> Option<[TunnelKind; 2]> {
        let mut last = 0;
        let own = hosts.map(|host| {
            let own = self.tunnels.get_mut(&host).unwrap();
            last += 1;
            let address = *own.wireguard.address.get_or_insert(Ipv4Addr::new(10, 86, 0, last));
            (own.wireguard.support, own.wireguard.up) = (WireGuardSupport::Ready, true);
            (own.wire_key(), address)
        });
        let Side::Entry { port, source } = rule.side else { return None };
        let service = rule.service.as_ref()?;
        let protocol = match rule.protocol {
            Protocol::Tcp => RuleProtocol::Tcp,
            Protocol::Udp => RuleProtocol::Udp,
        };
        if let Some(entry) = &mut self.management.entry(hosts[0]).or_default().firewall {
            entry.forwards.push(Forward {
                protocol,
                port,
                source: source.map(String::from),
                to_address: Some(own[1].1.to_string()),
                to_port: service.port,
            });
        }
        if let Some(target) = &mut self.management.entry(hosts[1]).or_default().firewall {
            target.entries.push(FirewallEntry::Rule {
                rule: Rule {
                    direction: Direction::In,
                    action: RuleAction::Allow,
                    ports: vec![PortRange {
                        from: service.port,
                        to: service.port,
                    }],
                    protocol: Some(protocol),
                    source: Some(own[0].1.to_string()),
                    label: None,
                    comment: None,
                },
                listener: None,
                current: false,
                sole: false,
            });
        }
        let [entry, target] = own.map(|(key, address)| Some(TunnelKind::WireGuard { key: key?, address }));
        Some([entry?, target?])
    }

    pub(super) fn lead(&mut self, lead: Lead<'_>) {
        let service = lead.rule.service.clone().unwrap();
        let exit = Side::Exit {
            address: service.address,
            port: service.port,
        };
        let keys = [lead.entry, lead.target].map(|(host, _)| self.tunnels.entry(host).or_default().offer(host).0);
        let hosts = [lead.entry.0, lead.target.0];
        let kinds = match lead.transport {
            Some(transport) => [(); 2].map(|()| TunnelKind::Direct { transport }),
            None => self.wire(hosts, &lead.rule).unwrap(),
        };
        let caller = hosts[lead.caller];
        let source = self.tunnels[&caller].egress.filter(|address| reach(*address) == Reach::Public);
        for (i, (host, other)) in [(lead.entry.0, lead.target), (lead.target.0, lead.entry)].into_iter().enumerate() {
            let own = self.tunnels.entry(host).or_default();
            own.revision += 1;
            own.peers.push(TunnelPeer {
                key: keys[1 - i].clone(),
                host: Some(other.0.to_string()),
                name: other.1.into(),
                dial: (i == lead.caller).then(|| lead.dial.into()),
                kind: kinds[1 - i].clone(),
                opened: (i != lead.caller).then_some(Opening { source }),
                rules: vec![TunnelRule {
                    side: if i == 0 { lead.rule.side } else { exit },
                    opened: (i == 0) == lead.transport.is_some(),
                    ..lead.rule.clone()
                }],
            });
        }
    }

    fn list_scene(&mut self, scene: MockTunnelScene) {
        use MockTunnelScene as S;
        let place = |state: &Self, name| state.tunnel_place(name);
        let ((web, own), (db, address), (other, second), (nas, _)) = (
            place(self, "prod-web-01"),
            place(self, "prod-db-01"),
            place(self, "prod-web-02"),
            place(self, "nas-home"),
        );
        let forward = |protocol, port, to: Option<&str>, to_port| Forward {
            protocol,
            port,
            source: None,
            to_address: to.map(str::to_owned),
            to_port,
        };
        let forwards = [
            (
                web,
                vec![
                    forward(RuleProtocol::Tcp, 8443, None, 443),
                    forward(RuleProtocol::Tcp, 2201, Some("10.0.3.8"), 22),
                    forward(RuleProtocol::Udp, 51820, Some("10.0.3.9"), 51820),
                ],
            ),
            (
                db,
                vec![
                    forward(RuleProtocol::Tcp, 9101, Some("10.0.3.7"), 9101),
                    forward(RuleProtocol::Udp, 8053, Some("10.0.3.9"), 53),
                ],
            ),
        ];
        for (host, forwards) in forwards {
            self.management.entry(host).or_default().firewall.as_mut().unwrap().forwards = forwards;
        }
        let web_name = (web, "prod-web-01");
        self.lead(Lead {
            entry: web_name,
            target: (db, "prod-db-01"),
            caller: 0,
            dial: &format!("{address}:28417"),
            transport: Some(Transport::Tcp),
            rule: led(1, Protocol::Tcp, 5432, Some("10.0.0.0/8"), Some("127.0.0.1"), 5432, "postgres"),
        });
        self.lead(Lead {
            entry: web_name,
            target: (nas, "nas-home"),
            caller: 1,
            dial: &format!("{own}:31764"),
            transport: Some(Transport::Quic),
            rule: led(2, Protocol::Udp, 22000, None, None, 22000, "syncthing"),
        });
        if scene == S::Differs {
            self.lead(Lead {
                entry: web_name,
                target: (other, "prod-web-02"),
                caller: 0,
                dial: &format!("{second}:30219"),
                transport: Some(Transport::Tcp),
                rule: led(3, Protocol::Tcp, 8081, None, None, 8080, "node"),
            });
        }
        if matches!(
            scene,
            S::WireGuard | S::WireGuardUnreachable | S::WireGuardDiffers | S::WireGuardDown | S::WireGuardForwardless
        ) {
            self.lead(Lead {
                entry: web_name,
                target: (other, "prod-web-02"),
                caller: 0,
                dial: &format!("{second}:41873"),
                transport: None,
                rule: led(3, Protocol::Tcp, 8081, None, None, 8080, "node"),
            });
        }
        if matches!(scene, S::Differs | S::WireGuardDiffers) {
            let rules = &mut self.tunnels.get_mut(&other).unwrap().peers[0].rules;
            rules[0].side = Side::Exit { address: None, port: 8000 };
        }
        if scene == S::WireGuardForwardless {
            self.management.entry(web).or_default().firewall.as_mut().unwrap().forwards.pop();
        }
        let quiet = RuleStatus {
            id: 1,
            active: if scene == S::Limit { RULE_CONNECTIONS } else { 3 },
            refused: 0,
            received: 84 << 20,
            sent: 1229 << 20,
            fault: (scene == S::NoService).then_some(RuleFault::Target),
        };
        let own = self.tunnels.get_mut(&web).unwrap();
        own.traffic.insert(1, quiet);
        match scene {
            S::Connecting => {
                own.down = Some(20);
                self.tunnels.get_mut(&db).unwrap().closed = true;
            }
            S::Unreachable => (own.down, own.closed) = (Some(1260), true),
            S::WireGuardUnreachable => {
                own.down = Some(1260);
                self.tunnels.get_mut(&other).unwrap().closed = true;
            }
            S::WireGuardDown => own.wireguard.up = false,
            S::Orphaned => own.peers.retain(|peer| peer.name != "prod-db-01"),
            _ => {}
        }
    }
}
