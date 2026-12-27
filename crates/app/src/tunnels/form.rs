//! What is chosen, what both servers said, and what follows from the two.
//!
//! A server is read when it is chosen, when its line changed and when its agent did. An answer belongs to the slot it
//! was asked for, so one that a newer choice has overtaken finds no place. An agent that is still looked for after
//! twenty seconds is named with another try, which waits as long again.
//!
//! The dialog can only ask for what `judge` finds. The run judges again with fresh answers and goes on only if the same
//! plan comes out, so nothing is done that was not confirmed. In a `Plan`, `opens` are the rules each firewall lacks
//! and `forward` is the entry's missing one into the tunnel; only `opening` decides which ports are opened. `again` is
//! the rule that the target is to have as the entry has it. In `Judged`, `standing` needs the tunnel on both servers,
//! `kind` on either.
//!
//! Who connects: the entry, if the target is reached without a jump host or proxy and the entry resolves its saved
//! address to a public one. Otherwise the target, if that holds the other way round. Otherwise both are taken to be in
//! one network, and the entry connects unless only the target can resolve the other.
//!
//! The port of the tunnel is opened for the address the other side uses, if that is public. Behind address translation
//! the address that arrives is another one, which nobody here can know. The entry of a direct tunnel has that port open
//! already when its settings are only repeated on the target. The process of a direct tunnel reaches the service from
//! the target itself, so only WireGuard needs a rule for that.
//!
//! Over WireGuard each server has an address of its own from 10.86.0.0/16, or from the next range up to 10.95.0.0/16 if
//! one of the two has a route into that one. Its last two parts come from the server's key, so two computers choose the
//! same one without asking each other. It moves on by one where it is taken as far as these two servers know. An address
//! that a server has already stays, so there is no tunnel to a server with a network that contains it.
//!
//! What one of the two servers has of a tunnel fixes its kind, also when the other one has nothing, and where they differ
//! it is that of the entry. A rule never becomes one of the other kind: its record would no longer say what was added
//! to the firewall for it. So nothing is set up while the target has such rules.
//!
//! The entry forwards to that address, so the service has to listen on it, and the firewall of the entry has to be on, as
//! it translates the addresses. The plan names the servers whose tools are missing but no key, because a key may only
//! come with them.
//!
//! An entry that is a rule of the firewall takes only what comes from outside, so a program that cannot be reached from
//! there is not in its way.

use super::flow::{inactive, refused, settled};
use super::list::{Kind, difference, idle};
use super::state::{Facts, Halt, Talk};
use super::undo::allow;
use super::{Inner, ManageJump, Open, Purpose, Stage, State, TunnelChange, TunnelField, TunnelProblem, TunnelTarget, TunnelVia, TunnelWay, ready};
use crate::backend::AgentInfo;
use crate::forwards::parse_port;
use crate::i18n::{self, Arg, Text};
use crate::manage::{Goal, ManageSystem, check_forward};
use crate::route::{Reach, Reason, Tasks, reach};
use crate::talk;
use rokan_core::collect::manage::{FirewallChange, FirewallKind, Forward, Listener, Rule, RuleProtocol};
use rokan_core::collect::network::Network;
use rokan_core::collect::sites::Installer;
use rokan_core::collect::tunnel::{Protocol, PublicKey, Side, Transport, TunnelKind, TunnelOffer, TunnelPeer, TunnelService, WireGuardSupport};
use rokan_core::ssh::Line;
use sha2::{Digest, Sha256};
use std::net::{IpAddr, Ipv4Addr};
use std::ops::RangeInclusive;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::watch;
use tokio::time::{Instant, interval};
use uuid::Uuid;

const CLOCK: Duration = Duration::from_secs(1);
pub(super) const WAIT: Duration = Duration::from_secs(20);
pub(super) const ENTRY: usize = 0;
pub(super) const TARGET: usize = 1;
pub(super) const PROCESS: &str = "rokan-tunnel";
pub(super) const INTERFACE: &str = "rokan0";
const RANGES: RangeInclusive<u8> = 86..=95;

pub(super) struct Draft {
    pub(super) target: TunnelTarget,
    pub(super) host: Option<Uuid>,
    pub(super) udp: bool,
    pub(super) port: String,
    pub(super) source: String,
    pub(super) address: String,
    pub(super) to_port: String,
    pub(super) service: Option<(Option<IpAddr>, u16)>,
    pub(super) via: TunnelVia,
    pub(super) quic: bool,
    pub(super) way: TunnelWay,
}

#[derive(Clone, PartialEq)]
struct Asked {
    line: Line,
    peer: Option<Uuid>,
    address: Option<String>,
    agent: Option<AgentInfo>,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Failing {
    Outdated,
    Passing,
    Refused,
}

#[derive(Default)]
pub(super) struct Slot {
    pub(super) serial: u64,
    asked: Option<Asked>,
    pub(super) state: Option<Reason>,
    pub(super) mac: bool,
    pending: Option<(Uuid, Instant)>,
    pub(super) late: bool,
    pub(super) facts: Option<Facts>,
    pub(super) failure: Option<(Text, Failing)>,
    task: Tasks,
}

#[derive(Clone, PartialEq)]
pub(super) struct Wire {
    pub(super) addresses: [Ipv4Addr; 2],
    pub(super) installs: [Option<Installer>; 2],
}

#[derive(Clone, PartialEq)]
pub(super) struct Plan {
    pub(super) hosts: [Uuid; 2],
    pub(super) keys: [PublicKey; 2],
    pub(super) udp: bool,
    pub(super) port: u16,
    pub(super) source: Option<Network>,
    pub(super) service: TunnelService,
    pub(super) transport: Transport,
    pub(super) wire: Option<Wire>,
    pub(super) called: usize,
    pub(super) standing: bool,
    pub(super) again: Option<u32>,
    pub(super) shown: Option<Box<TunnelPeer>>,
    pub(super) dial: String,
    pub(super) tunnel_port: u16,
    pub(super) tunnel_source: Option<IpAddr>,
    pub(super) opens: [Vec<Rule>; 2],
    pub(super) forward: Option<Forward>,
}

impl Plan {
    pub(super) fn kind(&self) -> Kind {
        if self.wire.is_some() { Kind::WireGuard } else { Kind::Direct(self.transport) }
    }

    pub(super) fn both(&self) -> bool {
        !self.standing || self.wire.is_some()
    }

    pub(super) fn allows(&self, new: &Self) -> bool {
        let mut new = new.clone();
        if let (Some(old), Some(new)) = (&self.wire, &mut new.wire) {
            for (old, new) in old.installs.iter().zip(&mut new.installs) {
                *new = new.or(*old);
            }
        }
        *self == new
    }

    pub(super) fn tunnel_rule(&self) -> Option<Rule> {
        let source = self.tunnel_source.map(|source| source.to_string());
        let needed = !self.standing || self.again.is_some() && (self.called == TARGET || self.wire.is_some());
        needed.then(|| allow(self.tunnel_port, self.transport == Transport::Quic, source))
    }

    pub(super) fn entry_rule(&self) -> Option<Rule> {
        let needed = self.again.is_none() && self.wire.is_none();
        needed.then(|| allow(self.port, self.udp, self.source.map(String::from)))
    }

    pub(super) fn service_rule(&self) -> Option<Rule> {
        let [entry, _] = self.wire.as_ref()?.addresses;
        Some(allow(self.service.port, self.udp, Some(entry.to_string())))
    }

    fn opening(mut self, facts: [&Facts; 2]) -> Self {
        let tunnel = self.tunnel_rule();
        self.opens = [ENTRY, TARGET].map(|side| {
            let entry = self.entry_rule().filter(|_| side == ENTRY);
            let service = self.service_rule().filter(|_| side == TARGET);
            let rules = entry.into_iter().chain(tunnel.clone().filter(|_| side == self.called)).chain(service);
            let firewall = &facts[side].firewall;
            rules
                .filter(|rule| refused(firewall, rule).is_some() || settled(firewall, rule).is_none())
                .collect()
        });
        let forward = self.wire.as_ref().map(|wire| Forward {
            protocol: if self.udp { RuleProtocol::Udp } else { RuleProtocol::Tcp },
            port: self.port,
            source: self.source.map(String::from),
            to_address: Some(wire.addresses[TARGET].to_string()),
            to_port: self.service.port,
        });
        self.forward = forward.filter(|forward| !facts[ENTRY].firewall.forwards.contains(forward));
        self
    }
}

pub(super) enum Outcome {
    Forward(FirewallChange),
    Tunnel(Plan),
}

#[derive(Default)]
pub(super) struct Judged {
    pub(super) problems: Vec<TunnelProblem>,
    pub(super) outcome: Option<Outcome>,
    pub(super) standing: Option<Kind>,
    pub(super) kind: Option<Kind>,
    pub(super) via: TunnelVia,
    pub(super) plain: Option<IpAddr>,
    pub(super) refusal: Option<Text>,
    pub(super) wire: Option<Wire>,
    pub(super) unwired: Option<Text>,
    pub(super) auto: Option<usize>,
}

impl Default for Draft {
    fn default() -> Self {
        Self {
            target: TunnelTarget::ThisHost,
            host: None,
            udp: false,
            port: String::new(),
            source: String::new(),
            address: String::new(),
            to_port: String::new(),
            service: None,
            via: TunnelVia::Direct,
            quic: false,
            way: TunnelWay::Auto,
        }
    }
}

impl Draft {
    pub(super) fn change(&mut self, change: TunnelChange) {
        match change {
            TunnelChange::Target { target } => self.target = target,
            TunnelChange::Host { connection } => {
                let host = Uuid::parse_str(&connection).ok();
                if self.host != host {
                    (self.host, self.service, self.via, self.quic, self.way) = (host, None, TunnelVia::Direct, false, TunnelWay::Auto);
                }
            }
            TunnelChange::Protocol { udp } => {
                if self.udp != udp {
                    (self.udp, self.service) = (udp, None);
                }
            }
            TunnelChange::Port { text } => self.port = text,
            TunnelChange::Source { text } => self.source = text,
            TunnelChange::Address { text } => self.address = text,
            TunnelChange::ToPort { text } => self.to_port = text,
            TunnelChange::Service { address, port } => self.service = Some((address.and_then(|address| address.parse().ok()), port)),
            TunnelChange::Via { via } => self.via = via,
            TunnelChange::Transport { quic } => self.quic = quic,
            TunnelChange::Way { way } => self.way = way,
            TunnelChange::WithTunnel { .. } => {}
        }
    }

    pub(super) fn protocol(&self) -> RuleProtocol {
        if self.udp { RuleProtocol::Udp } else { RuleProtocol::Tcp }
    }

    pub(super) fn chosen<'a>(&self, target: &'a Facts) -> Option<&'a Listener> {
        let (address, port) = self.service?;
        services(target, self.protocol())
            .into_iter()
            .find(|service| (service.address, service.port) == (address, port))
    }
}

impl Facts {
    fn entries(&self) -> impl Iterator<Item = (u16, bool)> {
        let rules = self.tunnels.tunnels.iter().flat_map(|tunnel| &tunnel.peer.rules);
        rules.filter_map(|rule| match rule.side {
            Side::Entry { port, .. } => Some((port, rule.protocol == Protocol::Udp)),
            Side::Exit { .. } => None,
        })
    }

    fn own(&self, port: u16) -> Option<&'static str> {
        let offer = self.offer.as_ref();
        let direct = self.tunnels.port.or(offer.map(|offer| offer.port));
        let wireguard = self.tunnels.wireguard.as_ref().map(|own| own.port);
        let wireguard = wireguard.or(offer.and_then(|offer| offer.wireguard.port));
        let mut ports = [(direct, PROCESS), (wireguard, INTERFACE)].into_iter();
        ports.find_map(|(own, name)| (own == Some(port)).then_some(name))
    }

    pub(super) fn peer(&self, key: &PublicKey) -> Option<&TunnelPeer> {
        self.tunnels.tunnels.iter().map(|tunnel| &tunnel.peer).find(|peer| peer.key == *key)
    }

    pub(super) fn untranslated(&self) -> Option<Text> {
        match self.firewall.kind {
            None => Some(Text::new("plugin-confirm-ports-none")),
            Some(FirewallKind::Firewalld) if !self.firewall.enabled => Some(Text::new("plugin-confirm-ports-off")),
            _ => None,
        }
    }

    fn taken(&self, port: u16, udp: bool, translated: bool) -> Option<Text> {
        if let Some(name) = self.own(port) {
            return Some(Text::new("ui-forward-occupied").arg("name", Arg::Str(name.into())));
        }
        if self.entries().any(|entry| entry == (port, udp)) {
            return Some(Text::new("tunnel-port-forwarded"));
        }
        self.occupied(port, udp, translated)
    }

    fn occupied(&self, port: u16, udp: bool, translated: bool) -> Option<Text> {
        let by = |name: &str| Text::new("ui-forward-occupied").arg("name", Arg::Str(name.into()));
        let protocol = if udp { RuleProtocol::Udp } else { RuleProtocol::Tcp };
        let forwarded = |forward: &Forward| (forward.port, forward.protocol) == (port, protocol);
        if self.firewall.forwards.iter().any(forwarded) {
            return Some(Text::new("tunnel-port-forwarded"));
        }
        let inside = |listener: &&Listener| translated && listener.address.is_some_and(|address| address.is_loopback());
        let mut listeners = self.listeners.iter().filter(|listener| (listener.port, listener.protocol) == (port, protocol));
        let listener = listeners.find(|listener| !inside(listener))?;
        Some(listener.process.as_deref().map_or_else(|| Text::new("error-forward-port-in-use"), by))
    }
}

pub(super) fn services(target: &Facts, protocol: RuleProtocol) -> Vec<&Listener> {
    let entry = |port| target.entries().any(|entry| entry == (port, protocol == RuleProtocol::Udp));
    let own = |listener: &&Listener| target.own(listener.port).is_some() || entry(listener.port);
    let mut services: Vec<_> = target
        .listeners
        .iter()
        .filter(|listener| listener.protocol == protocol && !own(listener))
        .collect();
    services.sort_by_key(|listener| (listener.port, listener.address));
    services
}

fn bound(id: &'static str, name: Option<&str>, port: u16, address: IpAddr) -> Text {
    let service = name.map_or_else(|| port.to_string(), str::to_owned);
    Text::new(id).arg("service", Arg::Str(service)).arg("address", Arg::Str(address.to_string()))
}

pub(super) fn public(address: Option<IpAddr>) -> Option<IpAddr> {
    address.filter(|address| reach(*address) == Reach::Public)
}

fn usable(address: Option<IpAddr>) -> bool {
    address.is_some_and(|address| !matches!(reach(address), Reach::Special | Reach::Placeholder))
}

fn dialed(address: &str, port: u16) -> String {
    if address.contains(':') {
        format!("[{address}]:{port}")
    } else {
        format!("{address}:{port}")
    }
}

fn standing(entry: Option<&TunnelPeer>, target: Option<&TunnelPeer>) -> Option<(Kind, usize)> {
    let (entry, target) = (entry?, target?);
    let fit = Kind::of(entry) == Kind::of(target) && entry.dial.is_some() != target.dial.is_some();
    fit.then_some((Kind::of(entry), if entry.dial.is_some() { TARGET } else { ENTRY }))
}

fn mixed(entry: &TunnelPeer, target: &TunnelPeer) -> bool {
    (Kind::of(entry) == Kind::WireGuard) != (Kind::of(target) == Kind::WireGuard)
}

pub(super) fn tunnel_address(address: Ipv4Addr) -> bool {
    let [first, second, ..] = address.octets();
    first == 10 && RANGES.contains(&second)
}

fn addresses(facts: [&Facts; 2], offers: [&TunnelOffer; 2]) -> Option<[Ipv4Addr; 2]> {
    let others = |side: usize| {
        let peers = facts[side].tunnels.tunnels.iter().map(|tunnel| &tunnel.peer);
        peers.filter(move |peer| peer.key != offers[1 - side].key).filter_map(|peer| match peer.kind {
            TunnelKind::WireGuard { address, .. } => Some(address),
            TunnelKind::Direct { .. } => None,
        })
    };
    let others: Vec<_> = others(ENTRY).chain(others(TARGET)).collect();
    let own = offers.map(|offer| offer.wireguard.address);
    let routes = || offers.iter().flat_map(|offer| &offer.wireguard.networks);
    let range = RANGES.into_iter().find(|second| {
        let range: Option<Network> = format!("10.{second}.0.0/16").parse().ok();
        range.is_some_and(|range| !routes().any(|route| route.covers(&range) || range.covers(route)))
    });
    let place = |side: usize, other: Option<Ipv4Addr>| {
        own[side].or_else(|| {
            let hash = Sha256::digest(String::from(offers[side].key.clone()));
            let start = u16::from_be_bytes([hash[0], hash[1]]);
            let mut places = (0..=u16::MAX)
                .map(|step| start.wrapping_add(step))
                .filter(|place| !matches!(*place, 0 | u16::MAX));
            places.find_map(|place| {
                let [third, fourth] = place.to_be_bytes();
                let address = Ipv4Addr::new(10, range?, third, fourth);
                (other != Some(address) && !others.contains(&address)).then_some(address)
            })
        })
    };
    let entry = place(ENTRY, own[TARGET])?;
    let target = place(TARGET, Some(entry))?;
    (entry != target && ![entry, target].iter().any(|address| others.contains(address))).then_some([entry, target])
}

impl Inner {
    pub(super) fn open(self: &Arc<Self>, state: &mut State, entry: Uuid, purpose: Purpose, stage: Stage, draft: Draft) {
        if matches!(&state.open, Some(Open { stage: Stage::Running(_), .. })) || self.hosts.known(entry).is_none() {
            return;
        }
        state.serial += 1;
        let mut open = Open {
            serial: state.serial,
            entry,
            purpose,
            draft,
            slots: Default::default(),
            stage,
            plan: None,
            left: Vec::new(),
            looked: Vec::new(),
            installed: Vec::new(),
            error: None,
            busy: None,
            stop: watch::Sender::new(false),
            run: Tasks::default(),
            _watcher: Tasks::one(&self.core.runtime, self.clone().watch()),
        };
        if matches!(open.stage, Stage::Form) {
            self.look(&mut open);
        }
        state.open = Some(open);
    }

    async fn watch(self: Arc<Self>) {
        let mut clock = interval(CLOCK);
        loop {
            clock.tick().await;
            let page = self.manage.forward_page();
            let changed = {
                let mut state = self.lock();
                let open = state.open.as_mut().filter(|open| matches!(open.stage, Stage::Form));
                let looked = open.is_some_and(|open| {
                    let busy = page.filter(|page| page.host == open.entry).and_then(|page| page.refusal);
                    let changed = std::mem::replace(&mut open.busy, busy) != open.busy;
                    self.look(open) || changed
                });
                looked || self.follow(&mut state)
            };
            if changed {
                self.changed();
            }
        }
    }

    pub(super) fn talk(self: &Arc<Self>, open: &Open) -> Talk {
        Talk {
            inner: self.clone(),
            dialog: open.serial,
            hosts: talk::Talk {
                core: self.core.clone(),
                monitor: self.monitor.clone(),
                generation: self.core.unlocked(),
                stop: Some(open.stop.subscribe()),
            },
        }
    }

    pub(super) fn address(&self, host: Uuid) -> Option<String> {
        self.hosts.profile(host, |profile| profile.host.clone())
    }

    pub(super) fn look(self: &Arc<Self>, open: &mut Open) -> bool {
        let target = open.draft.host.filter(|_| self.target(open) == TunnelTarget::Host);
        let hosts = [Some(open.entry), target];
        let mut changed = false;
        for side in [ENTRY, TARGET] {
            let Some(host) = hosts[side] else {
                open.slots[side] = Slot::default();
                continue;
            };
            let now = ready(&self.monitor, host);
            if matches!(now, Err(Reason::Pending)) {
                self.monitor.probe_management(host);
            }
            let (system, agent, _) = self.monitor.agent_details(host);
            let mac = system != ManageSystem::Linux;
            let asked = now.ok().filter(|_| !mac).map(|line| Asked {
                line,
                peer: hosts[1 - side],
                address: hosts[1 - side].and_then(|other| self.address(other)),
                agent,
            });
            let slot = &mut open.slots[side];
            let pending = slot.pending.filter(|(id, _)| *id == host).unwrap_or_else(|| (host, Instant::now()));
            slot.pending = matches!(now, Err(Reason::Pending)).then_some(pending);
            let late = slot.pending.is_some_and(|(_, since)| since.elapsed() >= WAIT);
            changed |= (slot.state, slot.mac, slot.late) != (now.err(), mac, late);
            (slot.state, slot.mac, slot.late) = (now.err(), mac, late);
            if slot.asked == asked {
                continue;
            }
            changed = true;
            let kept = side == ENTRY && matches!((&slot.asked, &asked), (Some(old), Some(new)) if old.line == new.line);
            slot.facts = slot.facts.take().filter(|_| kept).map(|facts| Facts { offer: None, ..facts });
            slot.failure = None;
            slot.serial += 1;
            slot.asked = asked.clone();
            let Some(Asked { peer, .. }) = asked else {
                slot.task = Tasks::default();
                continue;
            };
            let (dialog, serial) = (open.serial, slot.serial);
            let talk = self.talk(open);
            open.slots[side].task = Tasks::one(&self.core.runtime, async move {
                let answer = talk.facts(host, peer).await;
                talk.inner.answered((dialog, side, serial), host, answer);
            });
        }
        changed
    }

    pub(super) fn answered(&self, (dialog, side, serial): (u64, usize, u64), host: Uuid, answer: Result<Facts, Halt>) {
        let answer = answer.map_err(|halt| (halt.failing(), halt.explain(self).0));
        {
            let mut state = self.lock();
            let Some(open) = state.open.as_mut().filter(|open| open.serial == dialog) else {
                return;
            };
            let slot = &mut open.slots[side];
            if slot.serial != serial {
                return;
            }
            match answer {
                Ok(facts) => slot.facts = Some(facts),
                Err((failing, reason)) => {
                    slot.failure = Some((reason, failing));
                    if let Some(line) = slot.asked.as_ref().map(|asked| asked.line)
                        && failing == Failing::Outdated
                        && !open.looked.contains(&line)
                        && self.monitor.look_again(host, line)
                    {
                        open.looked.push(line);
                    }
                }
            }
            if matches!(open.purpose, Purpose::Again { .. }) {
                self.repeat(open);
            }
        }
        self.changed();
    }

    pub(super) fn retry(self: &Arc<Self>, open: &mut Open) {
        match &open.stage {
            Stage::Form => {
                for slot in &mut open.slots {
                    slot.pending = None;
                    if slot.failure.is_some() {
                        slot.asked = None;
                    }
                }
                self.look(open);
            }
            Stage::Failed(..) => {
                if let Purpose::Remove(removal) = &open.purpose {
                    let removal = removal.clone();
                    return self.begin_removal(open, removal);
                }
                match self.judge(open).outcome {
                    Some(Outcome::Tunnel(new)) if open.plan.as_ref().is_some_and(|plan| plan.allows(&new)) => self.launch(open, new),
                    Some(Outcome::Tunnel(new)) => open.stage = Stage::Confirm(Box::new(new)),
                    _ => {
                        open.stage = Stage::Form;
                        if matches!(open.purpose, Purpose::Again { .. }) {
                            self.repeat(open);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    pub(super) fn next(&self) -> Option<ManageJump> {
        let mut forward = None;
        self.edit_open(|open| {
            if !matches!(open.stage, Stage::Form) {
                return;
            }
            match self.judge(open).outcome {
                Some(Outcome::Tunnel(plan)) => open.stage = Stage::Confirm(Box::new(plan)),
                Some(Outcome::Forward(change)) => forward = Some((open.serial, open.entry, change)),
                None => {}
            }
        });
        let (serial, entry, change) = forward?;
        let asked = self.ask_forward(entry, change);
        self.edit(|state| {
            if let Some(open) = state.open.as_mut().filter(|open| open.serial == serial) {
                if asked.is_ok() {
                    state.open = None;
                } else {
                    open.error = Some(Text::new("tunnel-page-gone"));
                }
            }
        });
        asked.ok().flatten()
    }

    pub(super) fn ask_forward(&self, entry: Uuid, change: FirewallChange) -> Result<Option<ManageJump>, ()> {
        if self.manage.request_forward(entry, change.clone()) {
            return Ok(None);
        }
        if self.manage.forward_page().is_some_and(|page| page.host == entry) {
            return Err(());
        }
        Ok(Some(self.jump(entry, Goal::Change(change))))
    }

    pub(super) fn jump(&self, host: Uuid, goal: Goal) -> ManageJump {
        let section = goal.section();
        self.manage.aim(host, goal);
        ManageJump {
            connection: host.to_string(),
            section,
        }
    }

    fn repeat(&self, open: &mut Open) {
        if !matches!(open.stage, Stage::Form) || open.slots.iter().any(|slot| slot.facts.as_ref().is_none_or(|facts| facts.offer.is_none())) {
            return;
        }
        let judged = self.judge(open);
        match judged.outcome {
            Some(Outcome::Tunnel(plan)) => open.stage = Stage::Confirm(Box::new(plan)),
            _ if judged.unwired.is_some() => open.error = judged.unwired,
            _ => {
                let offer = open.slots[TARGET].facts.as_ref().and_then(|facts| facts.offer.as_ref());
                let other = matches!((&open.purpose, offer), (Purpose::Again { peer, .. }, Some(offer)) if offer.key != *peer);
                open.error = Some(Text::new(if other { "tunnel-changed" } else { "tunnel-settled" }));
            }
        }
    }

    fn direct(&self, host: Uuid) -> bool {
        self.hosts.profile(host, |profile| profile.jump.is_empty() && profile.proxy.is_none()) == Some(true)
    }

    fn unresolved(&self, called: Uuid, caller: Uuid) -> Text {
        Text::new("tunnel-unresolved")
            .arg("name", Arg::Str(self.hosts.name(called)))
            .arg("from", Arg::Str(self.hosts.name(caller)))
    }

    pub(super) fn hidden(&self, called: Uuid, caller: Uuid, resolved: Option<IpAddr>) -> Option<Text> {
        let name = |id| Text::new(id).arg("name", Arg::Str(self.hosts.name(called)));
        if !self.direct(called) {
            Some(name("tunnel-behind-jump"))
        } else if !usable(resolved) {
            Some(self.unresolved(called, caller))
        } else {
            public(resolved).is_none().then(|| name("tunnel-no-public"))
        }
    }

    pub(super) fn target(&self, open: &Open) -> TunnelTarget {
        match &open.slots[ENTRY].facts {
            Some(entry) if entry.untranslated().is_some() => TunnelTarget::Host,
            _ => open.draft.target,
        }
    }

    pub(super) fn judge(&self, open: &Open) -> Judged {
        let draft = &open.draft;
        let [entry, target] = [&open.slots[ENTRY].facts, &open.slots[TARGET].facts];
        let to = self.target(open);
        let Some(entry) = entry.as_ref() else { return Judged::default() };
        if let Purpose::Again { peer, rule } = &open.purpose {
            let plan = draft
                .host
                .zip(target.as_ref())
                .map(|(host, target)| self.judge_again(open, entry, target, host, (peer, *rule)));
            let (plan, unwired) = match plan {
                Some(Err(refusal)) => (None, Some(refusal)),
                plan => (plan.and_then(Result::ok).flatten(), None),
            };
            return Judged {
                outcome: plan.map(Outcome::Tunnel),
                unwired,
                ..Judged::default()
            };
        }
        let pair = draft.host.filter(|_| to == TunnelTarget::Host).zip(target.as_ref());
        let mut judged = match pair {
            Some((host, target)) => self.judge_pair(open, entry, target, host),
            None => Judged::default(),
        };
        if to != TunnelTarget::Host {
            let address = if to == TunnelTarget::Address { draft.address.as_str() } else { "" };
            judged.forward(draft, entry, address, &draft.to_port);
            if to == TunnelTarget::Address && address.is_empty() {
                judged.outcome = None;
            }
        }
        let translated = to != TunnelTarget::Host || judged.via != TunnelVia::Direct;
        let port = parse_port(&draft.port);
        let invalid = |text: &str| (!text.is_empty() && parse_port(text).is_none()).then(|| Text::new("editor-port-invalid"));
        let refusal = || refused(&entry.firewall, &allow(port.filter(|_| !translated)?, draft.udp, None));
        let problem = invalid(&draft.port).or_else(|| entry.taken(port?, draft.udp, translated)).or_else(refusal);
        judged.object(TunnelField::Port, problem);
        if to != TunnelTarget::Host {
            judged.object(TunnelField::ToPort, invalid(&draft.to_port));
        }
        if !judged.problems.is_empty() {
            judged.outcome = None;
        }
        judged
    }

    fn judge_again(&self, open: &Open, entry: &Facts, target: &Facts, host: Uuid, forward: (&PublicKey, u32)) -> Result<Option<Plan>, Text> {
        let other = entry.offer.as_ref().and_then(|offer| target.peer(&offer.key));
        if let Some((here, there)) = entry.peer(forward.0).zip(other)
            && mixed(here, there)
            && there.rules.iter().any(|rule| rule.id != forward.1)
        {
            return Err(self.unlike([open.entry, host], here, there));
        }
        let service = entry.peer(forward.0).and_then(|peer| {
            let rule = peer.rules.iter().find(|rule| rule.id == forward.1);
            rule?.service.as_ref().filter(|_| Kind::of(peer) == Kind::WireGuard)
        });
        let offers = entry.offer.as_ref().zip(target.offer.as_ref());
        let wire = match service.zip(offers) {
            Some((service, (here, there))) => Some(self.wire([open.entry, host], [entry, target], [here, there], service)?),
            None => None,
        };
        let plan = self.repetition(open, [entry, target], host, forward, wire);
        let missing = plan.as_ref().filter(|plan| plan.forward.is_some());
        match missing.and_then(|plan| entry.occupied(plan.port, plan.udp, true)) {
            Some(reason) => Err(reason),
            None => Ok(plan),
        }
    }

    fn unlike(&self, hosts: [Uuid; 2], entry: &TunnelPeer, target: &TunnelPeer) -> Text {
        let [here, there] = [entry, target].map(|peer| Arg::Str(Kind::of(peer).name().into()));
        let [entry, target] = hosts.map(|host| Arg::Str(self.hosts.name(host)));
        Text::new("tunnel-differs-transport")
            .arg("entry", entry)
            .arg("here", here)
            .arg("target", target)
            .arg("there", there)
    }

    fn repetition(&self, open: &Open, [entry, target]: [&Facts; 2], host: Uuid, (key, id): (&PublicKey, u32), wire: Option<Wire>) -> Option<Plan> {
        let offers = [entry.offer.as_ref()?, target.offer.as_ref()?];
        let peer = entry.peer(key).filter(|peer| peer.key == offers[TARGET].key)?;
        let known = target.peer(&offers[ENTRY].key)?;
        let rule = peer.rules.iter().find(|rule| rule.id == id)?;
        let Side::Entry { port: entrance, source } = rule.side else { return None };
        if known.rules.iter().any(|rule| rule.id == id && matches!(rule.side, Side::Entry { .. })) {
            return None;
        }
        let called = if peer.dial.is_some() { TARGET } else { ENTRY };
        let port = |offer: &TunnelOffer| if wire.is_some() { offer.wireguard.port } else { Some(offer.port) };
        let tunnel_port = port(offers[called])?;
        let known_dial = known.dial.as_ref().filter(|_| !mixed(peer, known));
        let dial = match peer.dial.as_ref().or(known_dial) {
            Some(dial) => dial.clone(),
            None => dialed(&self.address(open.entry)?, port(offers[ENTRY])?),
        };
        let down = |facts: &Facts, side: usize| idle(&facts.tunnels, &offers[1 - side].key).is_some();
        let down = wire.is_some() && (down(entry, ENTRY) || down(target, TARGET));
        let plan = Plan {
            hosts: [open.entry, host],
            keys: offers.map(|offer| offer.key.clone()),
            udp: rule.protocol == Protocol::Udp,
            port: entrance,
            source,
            service: rule.service.clone()?,
            transport: peer.transport(),
            wire,
            called,
            standing: true,
            again: Some(id),
            shown: Some(Box::new(TunnelPeer {
                rules: known.rules.iter().filter(|rule| rule.id == id).cloned().collect(),
                ..known.clone()
            })),
            dial,
            tunnel_port,
            tunnel_source: public(offers[1 - called].egress),
            opens: Default::default(),
            forward: None,
        }
        .opening([entry, target]);
        (difference(peer, known, rule).is_some() || down || plan.forward.is_some()).then_some(plan)
    }

    fn wire(&self, hosts: [Uuid; 2], facts: [&Facts; 2], offers: [&TunnelOffer; 2], service: &TunnelService) -> Result<Wire, Text> {
        let addresses = addresses(facts, offers);
        let own = |address: &IpAddr| addresses.is_some_and(|[_, target]| IpAddr::from(target) == *address);
        if let Some(bound) = service.address.filter(|address| !own(address)) {
            return Err(self::bound("tunnel-wireguard-bound", service.name.as_deref(), service.port, bound));
        }
        if let Some(reason) = inactive(&facts[ENTRY].firewall) {
            return Err(reason);
        }
        let mut installs = [None; 2];
        for side in [ENTRY, TARGET] {
            let refusal = match offers[side].wireguard.support {
                WireGuardSupport::Ready => continue,
                WireGuardSupport::Tools => {
                    installs[side] = facts[side].firewall.installer;
                    if installs[side].is_some() {
                        continue;
                    }
                    "tunnel-wireguard-installer"
                }
                WireGuardSupport::Kernel => "tunnel-wireguard-kernel",
                WireGuardSupport::Foreign => "tunnel-wireguard-foreign",
                WireGuardSupport::Lost => "tunnel-wireguard-lost",
            };
            return Err(Text::new(refusal).arg("name", Arg::Str(self.hosts.name(hosts[side]))));
        }
        for side in [ENTRY, TARGET] {
            let mut routes = offers[1 - side].wireguard.networks.iter();
            if let Some(own) = offers[side].wireguard.address
                && let Some(route) = routes.find(|route| route.contains(own.into()))
            {
                return Err(Text::new("tunnel-wireguard-network")
                    .arg("name", Arg::Str(self.hosts.name(hosts[1 - side])))
                    .arg("network", Arg::Str(String::from(*route)))
                    .arg("address", Arg::Str(own.to_string())));
            }
        }
        let addresses = addresses.ok_or_else(|| Text::new("tunnel-wireguard-addresses"))?;
        Ok(Wire { addresses, installs })
    }

    fn judge_pair(&self, open: &Open, entry: &Facts, target: &Facts, host: Uuid) -> Judged {
        let draft = &open.draft;
        let mut judged = Judged::default();
        let (Some(here), Some(there)) = (&entry.offer, &target.offer) else {
            return judged;
        };
        if here.key == there.key {
            judged.object(TunnelField::Host, Some(Text::new("tunnel-same-host")));
            return judged;
        }
        let hosts = [open.entry, host];
        let offers = [here, there];
        let hidden = [
            self.hidden(hosts[ENTRY], hosts[TARGET], there.resolved),
            self.hidden(hosts[TARGET], hosts[ENTRY], here.resolved),
        ];
        let auto = match &hidden {
            [_, None] => TARGET,
            [None, _] => ENTRY,
            _ if !usable(here.resolved) && usable(there.resolved) => ENTRY,
            _ => TARGET,
        };
        let known = [entry.peer(&there.key), target.peer(&here.key)];
        let present = standing(known[ENTRY], known[TARGET]);
        let called = present.map_or_else(
            || match draft.way {
                TunnelWay::Auto => auto,
                TunnelWay::Entry => TARGET,
                TunnelWay::Target => ENTRY,
            },
            |(_, called)| called,
        );
        judged.auto = Some(auto);
        judged.standing = present.map(|(kind, _)| kind);
        judged.kind = known[ENTRY].or(known[TARGET]).map(Kind::of);
        let Some(service) = draft.chosen(target) else { return judged };
        match self.plain(entry, host, here, service) {
            Ok(address) => judged.plain = Some(address),
            Err(refusal) => judged.refusal = Some(refusal),
        }
        let service = TunnelService {
            address: service.address,
            port: service.port,
            name: service.process.clone(),
            unit: service.unit.clone(),
        };
        match self.wire(hosts, [entry, target], offers, &service) {
            Ok(wire) => judged.wire = Some(wire),
            Err(refusal) => judged.unwired = Some(refusal),
        }
        judged.via = match (judged.kind, draft.via) {
            (_, TunnelVia::Plain) if judged.plain.is_some() => TunnelVia::Plain,
            (Some(Kind::WireGuard), _) => TunnelVia::WireGuard,
            (None, TunnelVia::WireGuard) if judged.wire.is_some() => TunnelVia::WireGuard,
            _ => TunnelVia::Direct,
        };
        if let Some(address) = judged.plain.filter(|_| judged.via == TunnelVia::Plain) {
            judged.forward(draft, entry, &address.to_string(), &service.port.to_string());
            return judged;
        }
        if let [Some(entry), Some(target)] = known
            && mixed(entry, target)
            && !target.rules.is_empty()
        {
            judged.object(TunnelField::Via, Some(self.unlike(hosts, entry, target)));
        }
        let wireguard = judged.via == TunnelVia::WireGuard;
        if wireguard {
            judged.object(TunnelField::Via, judged.unwired.clone());
        }
        let transport = match present {
            Some((Kind::Direct(transport), _)) => transport,
            None if !wireguard && !draft.udp && !draft.quic => Transport::Tcp,
            _ => Transport::Quic,
        };
        if draft.udp && transport == Transport::Tcp {
            judged.object(TunnelField::Via, Some(Text::new("tunnel-udp-over-tcp")));
        }
        let caller = 1 - called;
        if present.is_none() && !usable(offers[caller].resolved) {
            judged.object(TunnelField::Way, Some(self.unresolved(hosts[called], hosts[caller])));
        }
        let source = (!draft.source.is_empty()).then(|| draft.source.parse::<Network>());
        let clashes = |wire: &Wire| {
            let address = wire.addresses[TARGET].to_string();
            let check = check_forward(entry.firewall.kind, draft.protocol(), &draft.port, &draft.source, &address, "");
            check.source_problem.is_some()
        };
        if matches!(source, Some(Err(_))) || wireguard && judged.wire.as_ref().is_some_and(clashes) {
            judged.object(TunnelField::Source, Some(Text::new("tunnel-source-invalid")));
        }
        let wire = judged.wire.clone().filter(|_| wireguard);
        let tunnel_port = if wireguard {
            offers[called].wireguard.port
        } else {
            Some(offers[called].port)
        };
        let (Some(port), Some(address), Some(tunnel_port)) = (parse_port(&draft.port), self.address(hosts[called]), tunnel_port) else {
            return judged;
        };
        judged.outcome = Some(Outcome::Tunnel(
            Plan {
                hosts,
                keys: [here.key.clone(), there.key.clone()],
                udp: draft.udp,
                port,
                source: source.and_then(Result::ok),
                service,
                transport,
                wire,
                called,
                standing: present.is_some(),
                again: None,
                shown: None,
                dial: dialed(&address, tunnel_port),
                tunnel_port,
                tunnel_source: public(offers[caller].egress),
                opens: Default::default(),
                forward: None,
            }
            .opening([entry, target]),
        ));
        judged
    }

    fn plain(&self, entry: &Facts, host: Uuid, here: &TunnelOffer, service: &Listener) -> Result<IpAddr, Text> {
        let name = || Arg::Str(self.hosts.name(host));
        let Some(address) = public(here.resolved) else {
            return Err(Text::new("tunnel-no-public").arg("name", name()));
        };
        if let Some(address) = service.address.filter(|bound| *bound != address) {
            return Err(bound("tunnel-plain-bound", service.process.as_deref(), service.port, address));
        }
        if let Some(reason) = entry.untranslated() {
            return Err(reason);
        }
        if address.is_ipv6() && entry.firewall.kind == Some(FirewallKind::Ufw) {
            return Err(Text::new("tunnel-plain-ipv6"));
        }
        Ok(address)
    }

    pub(super) fn candidates(&self, entry: Uuid) -> Vec<(Uuid, String, bool)> {
        self.hosts.names().into_iter().filter(|(id, ..)| *id != entry).collect()
    }
}

impl Judged {
    fn object(&mut self, field: TunnelField, problem: Option<Text>) {
        self.problems.extend(problem.map(|text| TunnelProblem {
            field,
            text: text.render(i18n::current_tag()),
        }));
    }

    fn forward(&mut self, draft: &Draft, entry: &Facts, address: &str, to_port: &str) {
        let check = check_forward(entry.firewall.kind, draft.protocol(), &draft.port, &draft.source, address, to_port);
        let problems = [(TunnelField::Source, check.source_problem), (TunnelField::Address, check.problem)];
        let problems = problems.into_iter().filter_map(|(field, text)| Some(TunnelProblem { field, text: text? }));
        self.problems.extend(problems);
        self.outcome = check.change.map(Outcome::Forward);
    }
}
