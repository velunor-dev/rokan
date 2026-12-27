//! The topology: which servers forward to each other and how that is going, put together from what `poll` has read of all
//! connected ones.
//!
//! Between two servers there is one line for their tunnel and one for the forwards of the firewalls without one. A forward
//! through a tunnel is known to both servers. It is judged as on the firewall page of its entry, or of the target if the
//! last reading of the entry failed, and the worst one speaks for the line. If neither could be read, its state is unknown.
//! What a server still has of a forward that the other one deleted is a warning, not a forward. A tunnel without any is not
//! drawn.
//!
//! Two saved hosts are the same server if their agents have the same key. As long as one of the keys is not known, they
//! are if they have the same address and port and are reached in the same way. A server has one card, that of its first
//! saved host, connected ones before others, and its lines stand there whichever of them told them. A server has one
//! firewall however often it is saved, so the last reading of it counts. A server that is not saved here is known by
//! its key. In the tray, where there are no lines, each saved host has its own.
//!
//! A forward of a firewall is one between servers if it leads to the address of a saved host, or to one that its name
//! has on this computer. An address that several servers have says nothing.
//!
//! The interface passes the hosts that its filter lets through, in the order of the list. A line is drawn if a saved host
//! of one of its ends is among them, and then the other end is there too. The key of a line does not depend on that order.
//!
//! Only one of a line and a host is selected. The host is the one of the list, so the line is remembered with the number
//! of the last choice of a host and is let go of when that changes. It outlasts a break in which the topology is not shown,
//! but not the choice of another mode of the overview.
//!
//! In `Saved`, `address` is a name in small letters or an address as `canonical` writes it, and `way` the jump hosts
//! and the proxy before it.

use super::flow::port_text;
use super::form::Draft;
use super::list::{Far, Kind, Pair, Verdict, button, delete, end, plain, plain_forwards, text, toned};
use super::poll::{FRESH, Reading, Seen};
use super::{
    HostForwardAction, HostForwardBanner, HostForwardButton, HostForwardKey, HostForwardSection, Inner, Purpose, Stage, State, TopologyEnds, TunnelDot,
    TunnelTarget, Tunnels, ready,
};
use crate::i18n::{self, Arg, Text};
use crate::latency::{LatencyTone, LatencyValue, canonical};
use crate::route::{Reason, RouteEntry};
use crate::settings::OverviewMode;
use rokan_core::collect::manage::{Forward, RuleProtocol};
use rokan_core::collect::tunnel::{Protocol, PublicKey, Side, Transport, TunnelRule};
use rokan_core::connections::{ConnectionProfile, ProxyConfig};
use rokan_core::ssh::AgentSystem;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::net::IpAddr;
use uuid::Uuid;

const NONE: &str = "—";

/// Names a line across reads. `direct`: the forwards of the firewalls, without a tunnel.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct TopologyKey {
    pub a: String,
    pub b: String,
    pub direct: bool,
}

/// `id` is what a `TopologyKey` names the server by. `connection` is missing for one that is not saved here, which can
/// neither be selected nor get a forward. `os` is what the logo is found by.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct TopologyHost {
    pub id: String,
    pub connection: Option<String>,
    pub name: String,
    pub os: Option<String>,
    pub connected: bool,
    pub note: String,
    pub can_forward: bool,
    pub selected: bool,
}

/// `way`, `transport` and `state` are the label. `state` is the delay while all is well. `dot` is missing for `direct`.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct TopologyLink {
    pub key: TopologyKey,
    pub ends: TopologyEnds,
    pub way: String,
    pub transport: Option<String>,
    pub direct: bool,
    pub state: Option<LatencyValue>,
    pub dot: Option<TunnelDot>,
    pub selected: bool,
    pub spoken: String,
}

/// `tunnel`, `plain` and `direction` explain the lines, `idle` is the title of the hosts without one, `empty` and
/// `empty_hint` stand there without any line, `drag` is the tooltip of the dot of a host.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct TopologyLabels {
    pub tunnel: String,
    pub plain: String,
    pub direction: String,
    pub idle: String,
    pub empty: String,
    pub empty_hint: String,
    pub drag: String,
}

/// `idle` are the hosts of the filter without a line. `loading`: a connected host has not been heard yet.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct Topology {
    pub hosts: Vec<TopologyHost>,
    pub links: Vec<TopologyLink>,
    pub idle: Vec<TopologyHost>,
    pub note: Option<String>,
    pub loading: bool,
    pub labels: TopologyLabels,
}

/// `connection` is the host that `Tunnels::act` gets with the buttons.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct TopologyForward {
    pub connection: String,
    pub key: HostForwardKey,
    pub port: String,
    pub target: String,
    pub source: String,
    pub dot: Option<TunnelDot>,
    pub state: Option<LatencyValue>,
    pub show: HostForwardButton,
    pub delete: Option<HostForwardButton>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct TopologyGroup {
    pub title: String,
    pub rows: Vec<TopologyForward>,
}

/// What `Tunnels::open_between` gets.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct TopologyPair {
    pub entry: String,
    pub target: Option<String>,
}

/// The inspector of the selected line. `connection` is the host that `Tunnels::act` gets with the button of the banner.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct TopologyDetail {
    pub connection: String,
    pub title: String,
    pub dot: Option<TunnelDot>,
    pub add: TopologyPair,
    pub route: Option<RouteEntry>,
    pub banner: Option<HostForwardBanner>,
    pub groups: Vec<TopologyGroup>,
    pub sections: Vec<HostForwardSection>,
}

pub(super) struct Saved {
    id: Uuid,
    name: String,
    pub(super) address: String,
    port: u16,
    way: (Vec<Uuid>, Option<ProxyConfig>),
    connected: bool,
}

impl Saved {
    pub(super) fn named(&self) -> bool {
        self.way == Default::default() && self.address.parse::<IpAddr>().is_err()
    }
}

struct Servers<'a> {
    cards: HashMap<Uuid, Uuid>,
    keys: HashMap<Uuid, &'a PublicKey>,
    firewalls: BTreeMap<Uuid, (Uuid, &'a Reading)>,
}

impl<'a> Servers<'a> {
    fn new(state: &'a State, saved: &[Saved]) -> Self {
        let key = |i: usize| state.seen.get(&saved[i].id).and_then(Seen::key);
        let place = |i: usize| (&saved[i].address, saved[i].port, &saved[i].way);
        let (keyed, others): (Vec<_>, Vec<_>) = (0..saved.len()).partition(|i| key(*i).is_some());
        let mut servers: Vec<Vec<usize>> = Vec::new();
        for i in keyed.into_iter().chain(others) {
            let same = |other: &usize| if key(i).is_some() { key(i) == key(*other) } else { place(i) == place(*other) };
            match servers.iter_mut().find(|hosts| hosts.iter().any(same)) {
                Some(hosts) => hosts.push(i),
                None => servers.push(vec![i]),
            }
        }
        let (mut cards, mut keys, mut firewalls) = (HashMap::new(), HashMap::new(), BTreeMap::new());
        for hosts in servers {
            let card = saved[*hosts.iter().min_by_key(|i| (!saved[**i].connected, **i)).unwrap()].id;
            cards.extend(hosts.iter().map(|i| (saved[*i].id, card)));
            keys.extend(hosts.iter().find_map(|i| key(*i)).map(|key| (card, key)));
            let read = hosts.iter().filter_map(|i| Some((saved[*i].id, state.seen.get(&saved[*i].id)?.reading()?)));
            firewalls.extend(read.max_by_key(|(_, (at, _))| *at).map(|newest| (card, newest)));
        }
        Self { cards, keys, firewalls }
    }

    fn node(&self, host: Uuid) -> Option<Node> {
        self.cards.get(&host).copied().map(Node::Saved)
    }

    fn peer(&self, pair: &Pair) -> Node {
        let key = &pair.tunnel.peer.key;
        let card = pair.other.and_then(|other| self.cards.get(&other));
        let card = card.filter(|card| self.keys.get(card).is_none_or(|known| *known == key));
        card.map_or_else(|| Node::Stranger(key.clone().into()), |card| Node::Saved(*card))
    }

    fn firewall(&self, host: Uuid) -> Option<&'a Reading> {
        self.firewalls.get(self.cards.get(&host)?).map(|(_, reading)| *reading)
    }
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Node {
    Saved(Uuid),
    Stranger(String),
}

impl Node {
    fn id(&self) -> String {
        match self {
            Self::Saved(id) => id.to_string(),
            Self::Stranger(key) => key.clone(),
        }
    }

    fn connection(&self) -> Option<String> {
        matches!(self, Self::Saved(_)).then(|| self.id())
    }
}

enum Way<'a> {
    Tunnel(&'a Pair<'a>, &'a TunnelRule, Box<Verdict>),
    Firewall { forward: &'a Forward, address: IpAddr, editable: bool },
}

struct Found<'a> {
    host: Uuid,
    entry: Node,
    target: Node,
    way: Way<'a>,
}

impl Found<'_> {
    fn orphan(&self) -> bool {
        matches!(&self.way, Way::Tunnel(_, _, verdict) if verdict.dot == TunnelDot::Off)
    }

    fn dot(&self) -> Option<TunnelDot> {
        match &self.way {
            Way::Tunnel(..) if self.orphan() => Some(TunnelDot::Warning),
            Way::Tunnel(_, _, verdict) => Some(verdict.dot),
            Way::Firewall { .. } => None,
        }
    }

    fn state(&self, lang: &str) -> Option<LatencyValue> {
        match &self.way {
            Way::Tunnel(..) if self.orphan() => Some(toned("topology-gone", LatencyTone::Warning, lang)),
            Way::Tunnel(_, _, verdict) => verdict.row.clone(),
            Way::Firewall { .. } => None,
        }
    }

    fn weight(&self) -> u8 {
        let Way::Tunnel(_, _, verdict) = &self.way else { return 0 };
        let warns = verdict.row.as_ref().is_some_and(|row| row.tone == LatencyTone::Warning);
        match verdict.dot {
            TunnelDot::Alert => 3,
            TunnelDot::Warning | TunnelDot::Off => 2,
            _ if warns => 2,
            TunnelDot::Connecting => 1,
            TunnelDot::Good => 0,
        }
    }

    fn row(&self, lang: &str) -> TopologyForward {
        let any = || text("ui-fw-any", lang);
        let show = |connection: String, key| button("plugin-view-file", HostForwardAction::Show { connection, key }, lang);
        let connection = self.host.to_string();
        let (key, port, target, source, show, delete) = match &self.way {
            Way::Tunnel(pair, rule, _) => {
                let key = pair.key(Some(rule.id));
                let service = rule.service.as_ref();
                let (port, target, source) = match &rule.side {
                    Side::Entry { port, source } => (
                        port_text(*port, rule.protocol == Protocol::Udp),
                        service.map_or_else(|| NONE.into(), |service| end(service.address, service.port, rule.protocol)),
                        source.map_or_else(any, String::from),
                    ),
                    Side::Exit { address, port } => (NONE.into(), end(*address, *port, rule.protocol), NONE.into()),
                };
                let own = pair.own.key.clone().map(String::from);
                let entry = self.entry.connection().zip(own);
                let near = matches!(rule.side, Side::Entry { .. });
                let far = entry
                    .filter(|_| !near)
                    .map(|(entry, peer)| show(entry, HostForwardKey::Tunnel { peer, rule: Some(rule.id) }));
                let whole = near || matches!(pair.far, Far::Unaware);
                let gone = self.orphan().then(|| pair.key((!whole).then_some(rule.id)));
                let delete = gone.or_else(|| near.then(|| key.clone())).map(|key| delete(key, lang));
                (key.clone(), port, target, source, far.unwrap_or_else(|| show(connection.clone(), key)), delete)
            }
            Way::Firewall { forward, address, editable } => {
                let key = HostForwardKey::Firewall {
                    forward: Forward::clone(forward),
                };
                (
                    key.clone(),
                    port_text(forward.port, forward.protocol != RuleProtocol::Tcp),
                    end(Some(*address), forward.to_port, Protocol::Tcp),
                    forward.source.clone().unwrap_or_else(any),
                    show(connection.clone(), key.clone()),
                    editable.then(|| delete(key, lang)),
                )
            }
        };
        TopologyForward {
            connection,
            key,
            port,
            target,
            source,
            dot: self.dot(),
            state: self.state(lang),
            show,
            delete,
        }
    }
}

struct Line<'a> {
    ends: [&'a Node; 2],
    direct: bool,
    forwards: Vec<&'a Found<'a>>,
}

impl<'a> Line<'a> {
    fn key(&self) -> TopologyKey {
        let [a, b] = self.ends.map(Node::id);
        TopologyKey { a, b, direct: self.direct }
    }

    fn touches(&self, node: &Node) -> bool {
        self.ends.contains(&node)
    }

    fn worst(&self) -> &'a Found<'a> {
        self.forwards.iter().min_by_key(|found| Reverse(found.weight())).unwrap()
    }

    fn course(&self, first: &Node) -> (&'a Node, &'a Node, bool) {
        let [a, b] = self.ends;
        let from = |node: &Node, orphans: bool| self.forwards.iter().any(|found| found.entry == *node && found.orphan() == orphans);
        let ways = [a, b].map(|node| from(node, false));
        let [ahead, back] = if ways == [false; 2] { [a, b].map(|node| from(node, true)) } else { ways };
        let turned = if ahead && back { b == first } else { back };
        if turned { (b, a, ahead) } else { (a, b, back) }
    }
}

struct Net<'a> {
    saved: &'a [Saved],
    servers: &'a Servers<'a>,
    found: Vec<Found<'a>>,
}

impl<'a> Net<'a> {
    fn host(&self, node: &Node) -> Option<&'a Saved> {
        self.saved.iter().find(|host| *node == Node::Saved(host.id))
    }

    fn name(&self, node: &Node) -> &str {
        if let Some(host) = self.host(node) {
            return &host.name;
        }
        let told = self.found.iter().find_map(|found| match &found.way {
            Way::Tunnel(pair, ..) if [&found.entry, &found.target].contains(&node) => Some(pair.name.as_str()),
            _ => None,
        });
        told.unwrap_or_default()
    }

    fn lines(&self) -> Vec<Line<'_>> {
        let mut lines: Vec<Line> = Vec::new();
        for found in &self.found {
            let direct = matches!(found.way, Way::Firewall { .. });
            let mut ends = [&found.entry, &found.target];
            ends.sort_unstable();
            match lines.iter_mut().find(|line| line.ends == ends && line.direct == direct) {
                Some(line) => line.forwards.push(found),
                None => lines.push(Line {
                    ends,
                    direct,
                    forwards: vec![found],
                }),
            }
        }
        lines
    }
}

fn barred(os: Option<&str>) -> bool {
    matches!(os, Some("macos" | "windows"))
}

fn label(found: &Found, lang: &str) -> (String, Option<String>) {
    match &found.way {
        Way::Tunnel(pair, ..) => {
            let kind = pair.kind();
            let quic = kind == Kind::Direct(Transport::Quic);
            (kind.way(lang), quic.then(|| kind.name().into()))
        }
        Way::Firewall { .. } => (text("tunnel-via-plain", lang), None),
    }
}

fn say(id: &'static str, args: [(&'static str, &str); 2], lang: &str) -> String {
    let text = args.into_iter().fold(Text::new(id), |text, (key, value)| text.arg(key, Arg::Str(value.into())));
    text.render(lang)
}

fn count(id: &'static str, count: usize, lang: &str) -> Option<String> {
    (count > 0).then(|| Text::new(id).arg("count", Arg::Num(count as i64)).render(lang))
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Tunnels {
    /// While it is claimed, the tunnels of all connected hosts are read. A firewall that was read in the last minute is
    /// not read again for a new claim.
    pub fn claim_topology(&self, on: bool) {
        let left = !on && self.inner.core.settings.overview_mode() != OverviewMode::Topology;
        self.inner.edit(|state| {
            if on && !state.topology {
                state.renew(false);
            }
            state.topology = on;
            state.link.take_if(|_| left);
        });
        self.inner.core.tunnel_wake.notify_one();
    }

    /// Reads all connected hosts again, their firewalls too.
    pub fn refresh_topology(&self) {
        self.inner.edit(|state| {
            if state.topology {
                state.renew(true);
            }
        });
        self.inner.core.tunnel_wake.notify_one();
    }

    pub fn topology(&self, hosts: Vec<String>) -> Topology {
        let inner = &self.inner;
        inner.core.snapshot(
            || inner.topology(&inner.lock(), &hosts, i18n::current_tag()),
            |shown| *shown = Topology::default(),
        )
    }

    pub fn select_link(&self, key: Option<TopologyKey>) {
        if key.is_some() {
            self.inner.hosts.select_host(None);
        }
        let (_, choice) = self.inner.hosts.selection();
        self.inner.edit(|state| state.link = key.map(|key| (key, choice)));
    }

    pub fn topology_detail(&self) -> Option<TopologyDetail> {
        let inner = &self.inner;
        inner
            .core
            .snapshot(|| inner.topology_detail(&inner.lock(), i18n::current_tag()), |shown| *shown = None)
    }

    /// Opens the dialog for a forward to another host, which may still have to be chosen.
    pub fn open_between(&self, entry: String, target: Option<String>) {
        let Ok(entry) = Uuid::parse_str(&entry) else { return };
        let draft = Draft {
            target: TunnelTarget::Host,
            host: target.and_then(|target| Uuid::parse_str(&target).ok()).filter(|target| *target != entry),
            ..Draft::default()
        };
        self.inner.edit(|state| self.inner.open(state, entry, Purpose::Add, Stage::Form, draft));
    }

    /// What stands beside the pointer while a forward is drawn from one host to another.
    pub fn drop_label(&self, entry: String, target: String) -> String {
        let name = |id: &str| Uuid::parse_str(id).map(|id| self.inner.hosts.name(id)).unwrap_or_default();
        say("topology-add", [("entry", &name(&entry)), ("target", &name(&target))], i18n::current_tag())
    }
}

#[cfg(any(test, feature = "mock"))]
impl Tunnels {
    pub fn mock_topology_claimed(&self) -> bool {
        self.inner.lock().topology
    }
}

impl State {
    fn renew(&mut self, all: bool) {
        self.seen.values_mut().for_each(|seen| if all { seen.renew() } else { seen.reopen() });
        for (asked, _) in self.names.values_mut() {
            asked.take_if(|at| all || at.elapsed() > FRESH);
        }
    }
}

impl Inner {
    pub(super) fn saved(&self) -> Vec<Saved> {
        let lines = self.monitor.connected();
        let host = |(id, name, _)| {
            let way = |profile: &ConnectionProfile| (profile.jump.clone(), profile.proxy.clone());
            let read = |profile: &ConnectionProfile| (canonical(&profile.host), profile.port, way(profile));
            let (address, port, way) = self.hosts.profile(id, read)?;
            let connected = lines.iter().any(|(line, _)| *line == id);
            Some(Saved {
                id,
                name,
                address,
                port,
                way,
                connected,
            })
        };
        self.hosts.names().into_iter().filter_map(host).collect()
    }

    fn all_pairs<'a>(&self, state: &'a State, saved: &[Saved], servers: &Servers<'a>, lang: &'a str) -> Vec<Pair<'a>> {
        let pairs = |host: &Saved| {
            let forwards = state.seen.get(&host.id).and_then(|seen| seen.forwards(servers.firewall(host.id)?));
            let mut pairs = self.pairs(state, host.id, lang);
            pairs.iter_mut().for_each(|pair| pair.forwards = forwards);
            pairs
        };
        saved.iter().flat_map(pairs).collect()
    }

    fn net<'a>(&self, state: &'a State, saved: &'a [Saved], servers: &'a Servers<'a>, pairs: &'a [Pair<'a>]) -> Net<'a> {
        let node = |host: Uuid| servers.node(host);
        let current = |host: Uuid| state.seen.get(&host).is_some_and(Seen::current);
        let read: BTreeSet<_> = saved.iter().filter(|host| current(host.id)).filter_map(|host| node(host.id)).collect();
        let mut found: Vec<Found> = Vec::new();
        for (stale, exits) in [(false, false), (false, true), (true, false), (true, true)] {
            let rules = pairs.iter().filter(|pair| current(pair.host) != stale);
            let rules = rules.flat_map(|pair| pair.tunnel.peer.rules.iter().map(move |rule| (pair, rule)));
            for (pair, rule) in rules.filter(|(_, rule)| matches!(rule.side, Side::Exit { .. }) == exits) {
                let Some(own) = node(pair.host) else { continue };
                let other = servers.peer(pair);
                let (entry, target) = if exits { (other, own) } else { (own, other) };
                let same = |known: &Found| {
                    let told = matches!(known.way, Way::Tunnel(by, other, _) if other.id == rule.id && by.same(pair));
                    told && (&known.entry, &known.target) == (&entry, &target)
                };
                let judged = stale && [&entry, &target].into_iter().any(|end| read.contains(end));
                if entry == target || judged || found.iter().any(same) {
                    continue;
                }
                let verdict = if stale { Verdict::unknown(i18n::current_tag()) } else { pair.verdict(rule) };
                let one = Found {
                    host: pair.host,
                    entry,
                    target,
                    way: Way::Tunnel(pair, rule, Box::new(verdict)),
                };
                if !(one.orphan() && self.under_way(state, pair)) {
                    found.push(one);
                }
            }
        }
        for (&card, &(host, (_, view))) in &servers.firewalls {
            let entry = Node::Saved(card);
            for forward in plain_forwards(state.seen.get(&host), &view.forwards) {
                let Some(address) = forward.to_address.as_ref().and_then(|address| address.parse::<IpAddr>().ok()) else {
                    continue;
                };
                let is = |own: &IpAddr| own.to_canonical() == address.to_canonical();
                let leads = |other: &&Saved| match other.address.parse::<IpAddr>() {
                    Ok(own) => is(&own),
                    Err(_) => other.named() && state.names.get(&other.address).is_some_and(|(_, known)| known.iter().any(is)),
                };
                let mut targets: BTreeSet<_> = saved.iter().filter(leads).filter_map(|other| node(other.id)).collect();
                let (Some(target), None) = (targets.pop_first(), targets.pop_first()) else {
                    continue;
                };
                if entry == target {
                    continue;
                }
                found.push(Found {
                    host,
                    entry: entry.clone(),
                    target,
                    way: Way::Firewall {
                        forward,
                        address,
                        editable: view.can_edit_rules,
                    },
                });
            }
        }
        Net { saved, servers, found }
    }

    fn chosen<'a>(&self, state: &'a State) -> Option<&'a TopologyKey> {
        let (_, choice) = self.hosts.selection();
        state.link.as_ref().filter(|(_, at)| *at == choice).map(|(key, _)| key)
    }

    fn loading(&self, state: &State) -> bool {
        let waits = |(host, _)| {
            let ready = ready(&self.monitor, host);
            match state.seen.get(&host) {
                Some(seen) if seen.heard() => ready.is_ok() && seen.firewall_coming(),
                _ => matches!(ready, Ok(_) | Err(Reason::Pending)),
            }
        };
        let known = |(host, _): &(Uuid, _)| self.hosts.known(*host).is_some();
        state.topology && self.monitor.connected().into_iter().filter(known).any(waits)
    }

    pub(super) fn settle_link(&self, state: &mut State) -> bool {
        let Some((key, _)) = &state.link else { return false };
        if self.loading(state) {
            return false;
        }
        let saved = self.saved();
        let servers = Servers::new(state, &saved);
        let pairs = self.all_pairs(state, &saved, &servers, i18n::current_tag());
        let gone = !self.net(state, &saved, &servers, &pairs).lines().iter().any(|line| line.key() == *key);
        drop(pairs);
        state.link.take_if(|_| gone).is_some()
    }

    fn topology(&self, state: &State, hosts: &[String], lang: &str) -> Topology {
        let saved = self.saved();
        let servers = Servers::new(state, &saved);
        let pairs = self.all_pairs(state, &saved, &servers, lang);
        let net = self.net(state, &saved, &servers, &pairs);
        let known = |id: &String| Uuid::parse_str(id).ok().filter(|id| servers.cards.contains_key(id));
        let shown: Vec<_> = hosts.iter().filter_map(known).collect();
        let mut listed: Vec<Node> = Vec::new();
        for node in shown.iter().filter_map(|id| net.servers.node(*id)) {
            if !listed.contains(&node) {
                listed.push(node);
            }
        }
        let mut lines = net.lines();
        lines.retain(|line| listed.iter().any(|node| line.touches(node)));
        let drawn = |node: &Node| lines.iter().any(|line| line.touches(node));
        let mut order: Vec<_> = listed.iter().filter(|node| drawn(node)).cloned().collect();
        let idle = shown.iter().filter(|id| !net.servers.node(**id).is_some_and(|node| drawn(&node)));
        let idle: Vec<_> = idle.map(|id| Node::Saved(*id)).collect();
        let strangers: BTreeSet<_> = lines.iter().flat_map(|line| line.ends).filter(|node| node.connection().is_none()).collect();
        let others = saved.iter().map(|host| Node::Saved(host.id)).chain(strangers.into_iter().cloned());
        order.extend(others.filter(|node| !listed.contains(node) && drawn(node)));

        let place = |node: &Node| order.iter().position(|other| other == node).unwrap();
        lines.sort_by_cached_key(|line| {
            let mut ends = line.ends.map(place);
            ends.sort_unstable();
            (ends, line.direct)
        });
        let (selected, _) = self.hosts.selection();
        let selected = selected.and_then(|id| Uuid::parse_str(&id).ok());
        let chooses = |node: &Node, id: Uuid| {
            if order.contains(node) {
                net.servers.node(id).as_ref() == Some(node)
            } else {
                *node == Node::Saved(id)
            }
        };
        let card = |node: &Node| {
            let host = net.host(node);
            let os = host.and_then(|host| self.monitor.distribution(host.id));
            let forwards = || lines.iter().flat_map(|line| &line.forwards).filter(|found| !found.orphan());
            let entries = forwards().filter(|found| found.entry == *node).count();
            let targets = forwards().filter(|found| found.target == *node).count();
            let counts = [count("topology-entries", entries, lang), count("topology-targets", targets, lang)];
            TopologyHost {
                id: node.id(),
                connection: node.connection(),
                name: net.name(node).into(),
                connected: host.is_some_and(|host| host.connected),
                note: match host {
                    None => text("topology-unsaved", lang),
                    Some(host) if !host.connected => text("ui-host-status-idle", lang),
                    Some(_) => counts.into_iter().flatten().collect::<Vec<_>>().join(" · "),
                },
                can_forward: host.is_some() && !barred(os.as_deref()),
                selected: selected.is_some_and(|id| chooses(node, id)),
                os,
            }
        };
        let chosen = self.chosen(state);
        let link = |line: &Line| {
            let [a, b] = line.ends;
            let (from, to, both) = line.course(if place(a) < place(b) { a } else { b });
            let worst = line.worst();
            let (way, transport) = label(worst, lang);
            let delay = || match &worst.way {
                Way::Tunnel(pair, ..) => pair.delay().map(plain),
                Way::Firewall { .. } => None,
            };
            let state = worst.state(lang).or_else(delay);
            let course = if both { "topology-spoken-both" } else { "topology-spoken" };
            let names = [("entry", net.name(from)), ("target", net.name(to))];
            let told = [
                Some(say(course, names, lang)),
                Some(way.clone()),
                transport.clone(),
                state.as_ref().map(|state| state.text.clone()),
            ];
            let key = line.key();
            TopologyLink {
                ends: TopologyEnds {
                    from: place(from) as u32,
                    to: place(to) as u32,
                    both,
                },
                way,
                transport,
                direct: line.direct,
                state,
                dot: worst.dot(),
                selected: chosen == Some(&key),
                spoken: told.into_iter().flatten().collect::<Vec<_>>().join(" · "),
                key,
            }
        };
        Topology {
            hosts: order.iter().map(card).collect(),
            links: lines.iter().map(link).collect(),
            idle: idle.iter().map(card).collect(),
            note: self.unshown(state, &net, &shown, lang),
            loading: self.loading(state),
            labels: TopologyLabels {
                tunnel: text("tunnel-label-tunnel", lang),
                plain: text("tunnel-via-plain", lang),
                direction: text("topology-direction", lang),
                idle: text("topology-idle", lang),
                empty: text("topology-empty", lang),
                empty_hint: text("topology-empty-hint", lang),
                drag: text("topology-drag", lang),
            },
        }
    }

    fn unshown(&self, state: &State, net: &Net, shown: &[Uuid], lang: &str) -> Option<String> {
        let linux = |host: Uuid| {
            let (_, agent, _) = self.monitor.agent_details(host);
            agent.is_some_and(|agent| agent.target.system == AgentSystem::Linux)
        };
        let unread = |host: Uuid| {
            let os = self.monitor.distribution(host);
            let failed = match ready(&self.monitor, host) {
                Ok(_) => state.seen.get(&host).is_some_and(Seen::unread),
                Err(Reason::Unsupported) => os.is_some() || linux(host),
                Err(reason) => matches!(reason, Reason::NeedsAgent | Reason::NeedsUpdate | Reason::ProbeFailed),
            };
            failed && !barred(os.as_deref())
        };
        let told = |host: &&Saved| state.seen.get(&host.id).is_some_and(Seen::current) && !unread(host.id);
        let told: BTreeSet<_> = net.saved.iter().filter(told).filter_map(|host| net.servers.node(host.id)).collect();
        let missing = |host: &&Saved| shown.contains(&host.id) && net.servers.node(host.id).is_some_and(|node| !told.contains(&node));
        let (there, away): (Vec<_>, Vec<_>) = net.saved.iter().filter(missing).partition(|host| host.connected);
        let unread = there.into_iter().filter(|host| unread(host.id)).count();
        let counts = [count("topology-offline", away.len(), lang), count("topology-unread", unread, lang)];
        let mut parts: Vec<_> = counts.into_iter().flatten().collect();
        if parts.is_empty() {
            return None;
        }
        parts.push(text("topology-hidden", lang));
        Some(parts.join(" · "))
    }

    fn topology_detail(&self, state: &State, lang: &str) -> Option<TopologyDetail> {
        let chosen = self.chosen(state)?;
        let saved = self.saved();
        let servers = Servers::new(state, &saved);
        let pairs = self.all_pairs(state, &saved, &servers, lang);
        let net = self.net(state, &saved, &servers, &pairs);
        let line = net.lines().into_iter().find(|line| line.key() == *chosen)?;
        let (from, to, both) = line.course(line.ends[0]);
        let title = |from, to, arrow| format!("{} {arrow} {}", net.name(from), net.name(to));
        let worst = line.worst();
        let (route, banner, sections) = match &worst.way {
            Way::Tunnel(pair, rule, verdict) => {
                let mut banner = verdict.banner.clone();
                if worst.orphan() && !matches!(pair.far, Far::Unaware) {
                    banner = Some(pair.rest(rule));
                } else if let Some(banner) = banner.as_mut().filter(|_| worst.orphan()) {
                    banner.button = worst.row(lang).delete;
                }
                (pair.route(&self.hosts), banner, vec![pair.tunnel_section(rule, verdict.status.clone())])
            }
            Way::Firewall { forward, address, .. } => {
                let route = RouteEntry::Firewall {
                    connection: worst.host.to_string(),
                    address: address.to_string(),
                    port: forward.to_port,
                    tcp: forward.protocol == RuleProtocol::Tcp,
                };
                (Some(route), None, Vec::new())
            }
        };
        let courses = [(from, to), (to, from)].map(|(from, to)| {
            let rows: Vec<_> = line.forwards.iter().filter(|found| found.entry == *from).map(|found| found.row(lang)).collect();
            (title(from, to, "→"), rows)
        });
        let mut groups: Vec<_> = courses
            .into_iter()
            .filter(|(_, rows)| !rows.is_empty())
            .map(|(title, rows)| TopologyGroup { title, rows })
            .collect();
        if let [group] = &mut groups[..] {
            group.title = text("ui-host-action-forward", lang);
        }
        let (entry, target) = match from.connection() {
            Some(entry) => (entry, to.connection()),
            None => (to.id(), None),
        };
        Some(TopologyDetail {
            connection: worst.host.to_string(),
            title: title(from, to, if both { "↔" } else { "→" }),
            dot: worst.dot(),
            add: TopologyPair { entry, target },
            route,
            banner,
            groups,
            sections,
        })
    }
}
