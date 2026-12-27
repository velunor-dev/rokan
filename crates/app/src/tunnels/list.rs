//! The forwards of a server: those of its firewall, then those through its tunnels, and below them the ones of other
//! servers that end here. It is put together from what `poll` has read.
//!
//! Two servers belong together by their keys. A server is called what it is called on this computer, or else what the
//! tunnel says. What the other one says counts only as long as neither has changed since the other was read, and not
//! after a reading that failed. Without it a row shows what its own server knows. A saved host that answers with another
//! key than the tunnel's is not the other one, whatever its mark says.
//!
//! `Pair::verdict` is the table of the states, the first that fits wins. The entry's settings are the right ones where
//! the two differ. A fault of the service leaves the tunnel in order. `status` is missing while the process of the
//! tunnel does not answer, which says nothing about the other server. `Verdict::row` is what stands beside the way of a
//! forward, `Verdict::status` what the inspector says of the tunnel.
//!
//! A tunnel that only one of the two has, or that has no rule, was left by a setup or a deletion that did not get to
//! its end, or by someone else's. It is named above the rows and goes only when the user says so, but not while this
//! computer is changing it: it is half there then, and will not stay so.
//!
//! The forward into a tunnel over WireGuard is one of the firewall. It has no row of its own but is part of the tunnel's,
//! if it leads exactly where the entry says, and goes only with that. Until the server has answered
//! for the first time, one that leads to an address of a tunnel is left out. An entry without it does nothing, and
//! neither does a tunnel whose interface is down on one side or lacks the other server. The interface can be up and
//! lack it when someone has taken the peer away by hand, and then there is no status of it. The kernel tells the
//! traffic of a tunnel but not of a forward, and never since when a link is down, only when it last was up.
//!
//! Times are those of the server, moved to the clock of this computer by when the answer came.
//!
//! The record of the ports that a setup opened for a direct tunnel goes with the agent, but their rules stay in the
//! firewall, so an uninstall names them. A tunnel over WireGuard goes on without the agent, and so does its record.

use super::flow::{port_text, rule_port};
use super::form::{Draft, ENTRY, TARGET, tunnel_address};
use super::poll::Seen;
use super::undo::{Pass, opening, passage};
use super::view::remark;
use super::{
    HostForwardAction, HostForwardBanner, HostForwardButton, HostForwardDetail, HostForwardFact, HostForwardKey, HostForwardLabels, HostForwardLine,
    HostForwardRow, HostForwardSection, HostForwardsView, IncomingForward, Inner, Purpose, Stage, State, TunnelDot, TunnelTarget, ready,
};
use crate::format;
use crate::hosts::Hosts;
use crate::i18n::{Arg, Text};
use crate::latency::{LatencyTone, LatencyValue, delay_text};
use crate::manage::ForwardPage;
use crate::monitor;
use crate::route::{Reason, RouteEntry};
use rokan_core::collect::manage::{Forward, RuleProtocol};
use rokan_core::collect::tunnel::{
    LinkState, ListenFault, PeerStatus, Protocol, PublicKey, RULE_CONNECTIONS, RuleFault, RuleStatus, Side, Traffic, Transport, Tunnel, TunnelKind, TunnelPeer,
    TunnelRule, TunnelState,
};
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use uuid::Uuid;

const NONE: &str = "—";
const PATIENCE: u64 = 60;
const SERVICE: &str = "rokan-tunnel";
const WIREGUARD: &str = "WireGuard";

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Kind {
    Direct(Transport),
    WireGuard,
}

impl Kind {
    pub(super) fn of(peer: &TunnelPeer) -> Self {
        match peer.kind {
            TunnelKind::Direct { transport } => Self::Direct(transport),
            TunnelKind::WireGuard { .. } => Self::WireGuard,
        }
    }

    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Direct(Transport::Tcp) => "TCP",
            Self::Direct(Transport::Quic) => "QUIC",
            Self::WireGuard => WIREGUARD,
        }
    }

    pub(super) fn way(self, lang: &str) -> String {
        match self {
            Self::Direct(_) => text("tunnel-via-tls", lang),
            Self::WireGuard => WIREGUARD.into(),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Difference {
    Transport,
    Way,
    Missing,
    Service,
}

pub(super) enum Far<'a> {
    Unread,
    Unaware,
    Read(&'a TunnelState, &'a TunnelPeer),
}

pub(super) struct Pair<'a> {
    pub(super) host: Uuid,
    pub(super) own: &'a TunnelState,
    pub(super) tunnel: &'a Tunnel,
    pub(super) other: Option<Uuid>,
    pub(super) name: String,
    pub(super) far: Far<'a>,
    pub(super) forwards: Option<&'a [Forward]>,
    here: String,
    at: u64,
    pub(super) link: Result<(), Reason>,
    lang: &'a str,
}

pub(super) struct Verdict {
    pub(super) dot: TunnelDot,
    pub(super) row: Option<LatencyValue>,
    pub(super) status: LatencyValue,
    pub(super) banner: Option<HostForwardBanner>,
}

impl Verdict {
    pub(super) fn unknown(lang: &str) -> Self {
        let state = toned("tunnel-state-unknown", LatencyTone::Warning, lang);
        Self {
            dot: TunnelDot::Warning,
            row: Some(state.clone()),
            status: state,
            banner: None,
        }
    }
}

pub(super) fn idle(state: &TunnelState, key: &PublicKey) -> Option<&'static str> {
    if state.wireguard.as_ref().is_none_or(|own| !own.up) {
        return Some("tunnel-down-note");
    }
    let tunnel = state.tunnels.iter().find(|tunnel| tunnel.peer.key == *key);
    tunnel.is_some_and(|tunnel| tunnel.status.is_none()).then_some("tunnel-absent-note")
}

pub(super) fn difference(entry: &TunnelPeer, target: &TunnelPeer, rule: &TunnelRule) -> Option<Difference> {
    if Kind::of(entry) != Kind::of(target) {
        return Some(Difference::Transport);
    }
    if entry.dial.is_some() == target.dial.is_some() {
        return Some(Difference::Way);
    }
    let Some(exit) = exit(target, rule.id) else {
        return Some(Difference::Missing);
    };
    let service = rule.service.as_ref()?;
    let wanted = Side::Exit {
        address: service.address,
        port: service.port,
    };
    (exit.side != wanted || exit.protocol != rule.protocol).then_some(Difference::Service)
}

fn exit(peer: &TunnelPeer, id: u32) -> Option<&TunnelRule> {
    peer.rules.iter().find(|rule| rule.id == id && matches!(rule.side, Side::Exit { .. }))
}

pub(super) fn text(id: &'static str, lang: &str) -> String {
    Text::new(id).render(lang)
}

pub(super) fn end(address: Option<IpAddr>, port: u16, protocol: Protocol) -> String {
    match address {
        Some(address) => SocketAddr::new(address, port).to_string(),
        None => port_text(port, protocol == Protocol::Udp),
    }
}

pub(super) fn full_end(address: Option<IpAddr>, port: u16, protocol: Protocol) -> String {
    match address {
        Some(_) => format!("{}/{}", end(address, port, protocol), protocol_name(protocol)),
        None => end(address, port, protocol),
    }
}

pub(super) fn end_of(rule: &TunnelRule) -> Option<String> {
    match (&rule.service, rule.side) {
        (_, Side::Exit { address, port }) => Some(full_end(address, port, rule.protocol)),
        (Some(service), Side::Entry { .. }) => Some(full_end(service.address, service.port, rule.protocol)),
        (None, Side::Entry { .. }) => None,
    }
}

fn protocol_name(protocol: Protocol) -> &'static str {
    match protocol {
        Protocol::Tcp => "TCP",
        Protocol::Udp => "UDP",
    }
}

fn way(peer: &TunnelPeer, lang: &str) -> String {
    let kind = Kind::of(peer);
    let way = kind.way(lang);
    match kind {
        Kind::Direct(Transport::Quic) => format!("{way} · {}", kind.name()),
        _ => way,
    }
}

pub(super) fn plain(text: String) -> LatencyValue {
    let tone = LatencyTone::Plain;
    LatencyValue { text, tone }
}

pub(super) fn toned(id: &'static str, tone: LatencyTone, lang: &str) -> LatencyValue {
    LatencyValue { text: text(id, lang), tone }
}

pub(super) fn button(id: &'static str, action: HostForwardAction, lang: &str) -> HostForwardButton {
    HostForwardButton { text: text(id, lang), action }
}

pub(super) fn delete(key: HostForwardKey, lang: &str) -> HostForwardButton {
    button("ui-fw-delete", HostForwardAction::Delete { key }, lang)
}

fn fact(id: &'static str, value: LatencyValue, code: bool, lang: &str) -> HostForwardFact {
    HostForwardFact {
        label: text(id, lang),
        value,
        note: None,
        code,
    }
}

impl Pair<'_> {
    pub(super) fn key(&self, rule: Option<u32>) -> HostForwardKey {
        HostForwardKey::Tunnel {
            peer: self.tunnel.peer.key.clone().into(),
            rule,
        }
    }

    pub(super) fn same(&self, other: &Pair) -> bool {
        let [own, far] = [self.own.key.as_ref(), Some(&self.tunnel.peer.key)];
        let theirs = [other.own.key.as_ref(), Some(&other.tunnel.peer.key)];
        theirs == [own, far] || theirs == [far, own]
    }

    fn status(&self) -> Option<&PeerStatus> {
        self.tunnel.status.as_ref()
    }

    pub(super) fn delay(&self) -> Option<String> {
        let status = self.status().filter(|status| status.link == LinkState::Up)?;
        Some(delay_text(status.rtt?, self.lang))
    }

    pub(super) fn traffic(&self, id: u32) -> Option<&RuleStatus> {
        self.status()?.rules.iter().find(|rule| rule.id == id)
    }

    pub(super) fn port(&self) -> Option<u16> {
        match &self.tunnel.peer.dial {
            Some(dial) => dial.rsplit_once(':')?.1.parse().ok(),
            None => match self.kind() {
                Kind::Direct(_) => self.own.port,
                Kind::WireGuard => self.own.wireguard.as_ref().map(|own| own.port),
            },
        }
    }

    pub(super) fn kind(&self) -> Kind {
        Kind::of(&self.tunnel.peer)
    }

    fn idle(&self) -> Option<Text> {
        let about = |id, name: &str| Text::new(id).arg("name", Arg::Str(name.into()));
        let far = || match &self.far {
            Far::Read(state, known) if Kind::of(known) == Kind::WireGuard => Some(about(idle(state, &known.key)?, &self.name)),
            _ => None,
        };
        let own = || Some(about(idle(self.own, &self.tunnel.peer.key)?, &self.here));
        (self.kind() == Kind::WireGuard).then(|| own().or_else(far)).flatten()
    }

    fn cut(&self, rule: &TunnelRule) -> bool {
        let forward = passage(&self.tunnel.peer, rule);
        self.forwards
            .is_some_and(|forwards| matches!(forward, Some(Pass::Forward(forward)) if !forwards.contains(&forward)))
    }

    fn port_text(&self) -> String {
        let quic = self.tunnel.peer.transport() == Transport::Quic;
        self.port().map_or_else(|| NONE.into(), |port| port_text(port, quic))
    }

    fn names(&self, rule: &TunnelRule) -> [&str; 2] {
        match rule.side {
            Side::Entry { .. } => [&self.here, &self.name],
            Side::Exit { .. } => [&self.name, &self.here],
        }
    }

    fn direction(&self) -> [&str; 2] {
        if self.tunnel.peer.dial.is_some() {
            [&self.here, &self.name]
        } else {
            [&self.name, &self.here]
        }
    }

    pub(super) fn label(&self, rule: &TunnelRule) -> String {
        let [entry, target] = self.names(rule);
        let service = end_of(rule).unwrap_or_default();
        match rule.side {
            Side::Entry { port, .. } => format!("{entry}:{port} → {target} {service}"),
            Side::Exit { .. } => format!("{entry} → {target} {service}"),
        }
    }

    fn time(&self, server: u64) -> String {
        let seconds = (self.at + server).saturating_sub(self.own.now);
        format::day_time(seconds as i64, false, Some((monitor::now() / 1000) as i64))
    }

    fn differs(&self, rule: &TunnelRule) -> Option<Difference> {
        let Far::Read(_, far) = &self.far else { return None };
        match rule.side {
            Side::Entry { .. } => difference(&self.tunnel.peer, far, rule),
            Side::Exit { .. } => {
                let entry = far.rules.iter().find(|entry| entry.id == rule.id)?;
                difference(far, &self.tunnel.peer, entry)
            }
        }
    }

    fn orphan(&self, rule: &TunnelRule) -> bool {
        match &self.far {
            Far::Unread => false,
            Far::Unaware => true,
            Far::Read(_, far) => {
                let entry = |other: &TunnelRule| other.id == rule.id && matches!(other.side, Side::Entry { .. });
                matches!(rule.side, Side::Exit { .. }) && !far.rules.iter().any(entry)
            }
        }
    }

    fn say(&self, id: &'static str, args: &[(&'static str, &str)]) -> String {
        let text = args.iter().fold(Text::new(id), |text, (key, value)| text.arg(key, Arg::Str((*value).into())));
        text.render(self.lang)
    }

    fn banner(&self, title: String, text: String, tone: LatencyTone) -> HostForwardBanner {
        HostForwardBanner {
            title,
            text,
            tone,
            button: None,
        }
    }

    pub(super) fn verdict(&self, rule: &TunnelRule) -> Verdict {
        use LatencyTone::{Alert, Muted, Plain, Warning};
        let lang = self.lang;
        let [entry, target] = self.names(rule);
        let bad = |dot, id, tone, banner| Verdict {
            dot,
            row: Some(toned(id, tone, lang)),
            status: toned(id, if tone == Muted { Plain } else { tone }, lang),
            banner: Some(banner),
        };
        let fine = |row, banner| Verdict {
            dot: TunnelDot::Good,
            row,
            status: toned("ui-state-ok", Plain, lang),
            banner,
        };
        if self.orphan(rule) {
            let title = self.say("tunnel-gone", &[("name", &self.name)]);
            return Verdict {
                dot: TunnelDot::Off,
                row: None,
                status: plain(NONE.into()),
                banner: Some(self.banner(title, self.remains(), Plain)),
            };
        }
        let near = matches!(rule.side, Side::Entry { .. }) && matches!(self.far, Far::Read(..)) && self.link.is_ok();
        let reapply = |mut banner: HostForwardBanner| {
            banner.button = near.then(|| button("tunnel-reapply-button", HostForwardAction::Reapply { key: self.key(Some(rule.id)) }, lang));
            banner
        };
        if let Some(reason) = self.idle() {
            let banner = self.banner(text("tunnel-down", lang), reason.render(lang), Alert);
            return bad(TunnelDot::Alert, "tunnel-state-down", Alert, reapply(banner));
        }
        let Some(status) = self.status() else {
            let title = self.say("tunnel-silent", &[("name", &self.here)]);
            let mut banner = self.banner(title, text("tunnel-silent-note", lang), Warning);
            let action = HostForwardAction::ShowService {
                connection: self.host.to_string(),
                name: SERVICE.into(),
            };
            banner.button = Some(button("tunnel-show-service", action, lang));
            return bad(TunnelDot::Warning, "tunnel-state-unknown", Warning, banner);
        };
        let fault = self.traffic(rule.id).and_then(|rule| rule.fault);
        let down = status.down.filter(|_| status.link != LinkState::Up);
        let waited = down.map_or(0, |down| self.own.now.saturating_sub(down));
        let difference = self.differs(rule).or_else(|| {
            let unknown = fault == Some(RuleFault::Unknown) && status.link == LinkState::Up;
            (unknown && matches!(self.far, Far::Unread)).then_some(Difference::Missing)
        });
        if fault == Some(RuleFault::PortInUse)
            && let Side::Entry { port, .. } = rule.side
        {
            let port = port_text(port, rule.protocol == Protocol::Udp);
            let title = self.say("tunnel-port-taken", &[("name", entry), ("port", &port)]);
            let banner = self.banner(title, text("tunnel-port-taken-note", lang), Alert);
            return bad(TunnelDot::Alert, "tunnel-state-port", Alert, banner);
        }
        if let Some(difference) = difference {
            let banner = self.banner(text("tunnel-differs", lang), self.compare(rule, difference), Plain);
            return bad(TunnelDot::Warning, "tunnel-state-differs", Warning, reapply(banner));
        }
        if self.cut(rule) {
            let note = self.say("tunnel-differs-forward", &[("name", entry), ("target", target)]);
            let banner = self.banner(text("tunnel-differs", lang), note, Plain);
            return bad(TunnelDot::Warning, "tunnel-state-differs", Warning, reapply(banner));
        }
        let wireguard = self.kind() == Kind::WireGuard;
        let [caller, called] = self.direction();
        match status.link {
            LinkState::Up if fault == Some(RuleFault::Target) => {
                let mut banner = self.banner(text("tunnel-no-service", lang), self.unanswered(rule, target), Plain);
                let unit = rule.service.as_ref().and_then(|service| service.unit.as_deref()?.strip_suffix(".service"));
                let host = if matches!(rule.side, Side::Entry { .. }) {
                    self.other
                } else {
                    Some(self.host)
                };
                banner.button = host.zip(unit).map(|(host, unit)| {
                    let (connection, name) = (host.to_string(), unit.to_owned());
                    button("tunnel-show-service", HostForwardAction::ShowService { connection, name }, lang)
                });
                fine(Some(toned("tunnel-state-service", Warning, lang)), Some(banner))
            }
            LinkState::Up => fine(None, None),
            _ if let Some(fault) = self
                .own
                .listen
                .over(self.tunnel.peer.transport())
                .filter(|_| self.tunnel.peer.dial.is_none() && !wireguard) =>
            {
                let (title, state) = match fault {
                    ListenFault::PortInUse => ("tunnel-port-taken", "tunnel-state-listen"),
                    ListenFault::Failed => ("tunnel-port-failed", "tunnel-state-deaf"),
                };
                let title = self.say(title, &[("name", &self.here), ("port", &self.port_text())]);
                let banner = self.banner(title, text("tunnel-listen-note", lang), Alert);
                bad(TunnelDot::Alert, state, Alert, banner)
            }
            LinkState::Refused => {
                let title = self.say("tunnel-refused", &[("from", caller), ("to", called)]);
                let banner = self.banner(title, text("tunnel-refused-note", lang), Alert);
                bad(TunnelDot::Alert, "tunnel-state-refused", Alert, banner)
            }
            link if waited >= PATIENCE || wireguard && link == LinkState::Unreachable => {
                let since = down.or(status.handshake).map(|down| self.time(down)).unwrap_or_default();
                let near = self.tunnel.peer.dial.is_some();
                let id = if near { "tunnel-unreachable-out" } else { "tunnel-unreachable-in" };
                let port = self.port_text();
                let note = self.say(id, &[("time", &since), ("name", &self.name), ("to", called), ("port", &port)]);
                let state = match rule.side {
                    Side::Entry { .. } => "tunnel-state-unreachable",
                    Side::Exit { .. } => "tunnel-state-unreachable-entry",
                };
                bad(TunnelDot::Alert, state, Alert, self.banner(text("tunnel-unreachable", lang), note, Alert))
            }
            _ => {
                let title = match down.filter(|_| status.handshake.is_some()) {
                    Some(down) => self.say("tunnel-dropped", &[("time", &self.time(down))]),
                    None => text("tunnel-connecting", lang),
                };
                let banner = self.banner(title, text("tunnel-dropped-note", lang), Plain);
                bad(TunnelDot::Connecting, "tunnel-state-connecting", Muted, banner)
            }
        }
    }

    fn unanswered(&self, rule: &TunnelRule, target: &str) -> String {
        let service = rule.service.as_ref();
        let place = service.map_or_else(String::new, |service| end(service.address, service.port, rule.protocol));
        match service.and_then(|service| service.name.as_deref()) {
            Some(name) => self.say("tunnel-no-service-note", &[("name", target), ("place", &place), ("service", name)]),
            None => self.say("tunnel-no-service-unnamed", &[("name", target), ("place", &place)]),
        }
    }

    fn compare(&self, rule: &TunnelRule, difference: Difference) -> String {
        let names = self.names(rule);
        let far = match &self.far {
            Far::Read(_, far) => Some(*far),
            _ => None,
        };
        let peers = match rule.side {
            Side::Entry { .. } => [Some(&self.tunnel.peer), far],
            Side::Exit { .. } => [far, Some(&self.tunnel.peer)],
        };
        let service = |side: usize| {
            let rules = &peers[side]?.rules;
            let found = rules.iter().find(|other| other.id == rule.id)?;
            end_of(found)
        };
        let transport = |side: usize| peers[side].map_or(NONE, |peer| Kind::of(peer).name());
        let (id, values) = match difference {
            Difference::Transport => ("tunnel-differs-transport", [transport(ENTRY).into(), transport(TARGET).into()]),
            Difference::Way if peers[ENTRY].is_some_and(|peer| peer.dial.is_some()) => ("tunnel-differs-both", Default::default()),
            Difference::Way => ("tunnel-differs-neither", Default::default()),
            Difference::Missing => ("tunnel-differs-missing", [service(ENTRY).unwrap_or_default(), String::new()]),
            Difference::Service => ("tunnel-differs-service", [service(ENTRY), service(TARGET)].map(Option::unwrap_or_default)),
        };
        let [here, there] = &values;
        self.say(id, &[("entry", names[ENTRY]), ("target", names[TARGET]), ("here", here), ("there", there)])
    }

    fn remains(&self) -> String {
        let port = self.port_text();
        let id = match (self.kind(), self.tunnel.peer.opened) {
            (Kind::Direct(_), Some(_)) => "tunnel-remains",
            (Kind::Direct(_), None) => "tunnel-remains-service",
            (Kind::WireGuard, Some(_)) => "tunnel-remains-interface-port",
            (Kind::WireGuard, None) => "tunnel-remains-interface",
        };
        self.say(id, &[("port", &port)])
    }

    pub(super) fn unused(&self) -> bool {
        let entry = |rule: &TunnelRule| matches!(rule.side, Side::Entry { .. });
        match &self.far {
            Far::Unaware => true,
            Far::Unread => self.tunnel.peer.rules.is_empty(),
            Far::Read(_, far) => self.tunnel.peer.rules.is_empty() && !far.rules.iter().any(entry),
        }
    }

    pub(super) fn rest(&self, rule: &TunnelRule) -> HostForwardBanner {
        let service = end_of(rule).unwrap_or_default();
        let title = self.say("tunnel-gone-forward", &[("name", &self.name), ("service", &service)]);
        HostForwardBanner {
            button: Some(delete(self.key(Some(rule.id)), self.lang)),
            ..self.banner(title, text("tunnel-remains-rule", self.lang), LatencyTone::Plain)
        }
    }

    fn leftover(&self) -> Option<HostForwardBanner> {
        let rules = &self.tunnel.peer.rules;
        let (title, key) = if matches!(self.far, Far::Unaware) {
            (self.say("tunnel-gone", &[("name", &self.name)]), self.key(None))
        } else if self.unused() {
            (self.say("tunnel-idle", &[("name", &self.name)]), self.key(None))
        } else {
            return rules.iter().find(|rule| self.orphan(rule)).map(|rule| self.rest(rule));
        };
        Some(HostForwardBanner {
            title,
            text: self.remains(),
            tone: LatencyTone::Plain,
            button: Some(delete(key, self.lang)),
        })
    }

    pub(super) fn route(&self, hosts: &Hosts) -> Option<RouteEntry> {
        let dial = self.tunnel.peer.dial.as_deref().and_then(|dial| dial.rsplit_once(':'));
        let known = self.other.and_then(|other| hosts.profile(other, |profile| profile.host.clone()));
        let dialed = dial.map(|(address, _)| address.trim_matches(['[', ']']).to_owned());
        Some(RouteEntry::Target {
            connection: self.host.to_string(),
            host: self.other.filter(|_| known.is_some()).map(|other| other.to_string()),
            address: known.or(dialed)?,
            port: self.port().filter(|_| dial.is_some() && self.tunnel.peer.transport() == Transport::Tcp),
        })
    }

    fn row(&self, rule: &TunnelRule, page: &ForwardPage, hosts: &Hosts) -> Option<HostForwardRow> {
        let Side::Entry { port, source } = rule.side else { return None };
        let verdict = self.verdict(rule);
        let orphan = verdict.dot == TunnelDot::Off;
        let key = self.key(Some(rule.id));
        Some(HostForwardRow {
            protocol: protocol_name(rule.protocol).into(),
            port: port.to_string(),
            source: source.map_or_else(|| text("ui-fw-any", self.lang), String::from),
            target: self.name.clone(),
            target_port: rule.service.as_ref().map_or_else(|| NONE.into(), |service| service.port.to_string()),
            via: way(&self.tunnel.peer, self.lang),
            dot: Some(verdict.dot),
            state: verdict.row,
            selected: page.selected.as_ref() == Some(&key),
            route: self.route(hosts),
            delete: Some(delete(if orphan { self.key(None) } else { key.clone() }, self.lang)),
            key,
        })
    }

    fn incoming(&self, rule: &TunnelRule) -> Option<IncomingForward> {
        let Side::Exit { address, port } = rule.side else { return None };
        let verdict = self.verdict(rule);
        let own = self.own.key.clone().map(String::from);
        let show = |(entry, peer): (Uuid, String)| {
            let action = HostForwardAction::Show {
                connection: entry.to_string(),
                key: HostForwardKey::Tunnel { peer, rule: Some(rule.id) },
            };
            button("plugin-view-file", action, self.lang)
        };
        let whole = matches!(self.far, Far::Unaware);
        Some(IncomingForward {
            key: self.key(Some(rule.id)),
            source: self.say("tunnel-from", &[("name", &self.name)]),
            service: end(address, port, rule.protocol),
            via: way(&self.tunnel.peer, self.lang),
            dot: verdict.dot,
            state: verdict.row,
            button: if verdict.dot == TunnelDot::Off {
                Some(delete(self.key((!whole).then_some(rule.id)), self.lang))
            } else {
                self.other.zip(own).map(show)
            },
        })
    }

    fn detail(&self, rule: &TunnelRule, row: &HostForwardRow) -> HostForwardDetail {
        let lang = self.lang;
        let verdict = self.verdict(rule);
        let traffic = self.traffic(rule.id);
        let count = |read: fn(&RuleStatus) -> u64| traffic.map_or_else(|| NONE.into(), |status| format::bytes(read(status)));
        let full = traffic.is_some_and(|status| status.active >= RULE_CONNECTIONS);
        let active = HostForwardFact {
            value: LatencyValue {
                text: traffic.map_or_else(|| NONE.into(), |status| format::count_in(status.active.into(), lang)),
                tone: if full { LatencyTone::Warning } else { LatencyTone::Plain },
            },
            note: full.then(|| text("tunnel-full", lang)),
            ..fact("tunnel-label-active", plain(String::new()), false, lang)
        };
        let service = rule.service.as_ref();
        let service = service.map_or_else(|| NONE.into(), |service| end(service.address, service.port, rule.protocol));
        let mut forward = vec![
            fact("ui-transfers-protocol", plain(row.protocol.clone()), false, lang),
            fact("ui-sec-external", plain(row.port.clone()), true, lang),
            fact("ui-fw-source", plain(row.source.clone()), true, lang),
            fact("tunnel-label-exit", plain(service), true, lang),
        ];
        if self.kind() != Kind::WireGuard {
            forward.push(active);
            forward.extend(flow(count(|status| status.received), count(|status| status.sent), lang));
        }
        HostForwardDetail {
            title: format!("{} → {}", row.port, self.name),
            dot: row.dot,
            route: row.route.clone(),
            delete: row.delete.clone(),
            banner: verdict.banner,
            sections: vec![
                section("ui-host-action-forward", None, forward, lang),
                self.tunnel_section(rule, verdict.status),
            ],
        }
    }

    pub(super) fn tunnel_section(&self, rule: &TunnelRule, state: LatencyValue) -> HostForwardSection {
        let lang = self.lang;
        let wireguard = self.kind() == Kind::WireGuard;
        let [caller, called] = self.direction();
        let status = self.status();
        let since = status.and_then(|status| status.handshake);
        let [entry, target] = self.names(rule);
        let mut tunnel = vec![
            fact("tunnel-label-entry", plain(entry.into()), false, lang),
            fact("ui-forward-target-host", plain(target.into()), false, lang),
            fact(
                "tunnel-label-way",
                plain(self.say("tunnel-way", &[("from", caller), ("to", called)])),
                false,
                lang,
            ),
            fact("tunnel-label-tunnel-port", plain(self.port_text()), true, lang),
            fact("ui-manage-status", state, false, lang),
            fact("latency-delay", plain(self.delay().unwrap_or_else(|| NONE.into())), false, lang),
            fact(
                "tunnel-label-last",
                plain(since.map_or_else(|| NONE.into(), |since| self.time(since))),
                false,
                lang,
            ),
        ];
        let other = usize::from(matches!(rule.side, Side::Entry { .. }));
        let reason = self.link.err().filter(|reason| *reason != Reason::Pending);
        tunnel[other].note = reason.map(|reason| remark(reason, &self.name, lang));
        if !wireguard {
            tunnel.insert(3, fact("tunnel-label-transport", plain(self.kind().name().into()), false, lang));
        } else {
            let bytes = |read: fn(&Traffic) -> u64| {
                let traffic = status.and_then(|status| status.traffic.as_ref());
                traffic.map_or_else(|| NONE.into(), |traffic| format::bytes(read(traffic)))
            };
            tunnel.extend(flow(bytes(|traffic| traffic.received), bytes(|traffic| traffic.sent), lang));
        }
        section("tunnel-label-tunnel", Some(self.kind().way(lang)), tunnel, lang)
    }
}

fn flow(received: String, sent: String, lang: &str) -> [HostForwardFact; 2] {
    [
        fact("tunnel-label-received", plain(received), false, lang),
        fact("tunnel-label-sent", plain(sent), false, lang),
    ]
}

fn section(id: &'static str, note: Option<String>, facts: Vec<HostForwardFact>, lang: &str) -> HostForwardSection {
    HostForwardSection {
        title: text(id, lang),
        note,
        facts,
    }
}

pub(super) fn carries(state: &TunnelState, forward: &Forward) -> bool {
    let rules = |tunnel: &Tunnel| {
        tunnel
            .peer
            .rules
            .iter()
            .any(|rule| passage(&tunnel.peer, rule) == Some(Pass::Forward(forward.clone())))
    };
    state.tunnels.iter().any(rules)
}

pub(super) fn plain_forwards<'a>(seen: Option<&'a Seen>, forwards: &'a [Forward]) -> impl Iterator<Item = &'a Forward> {
    let tunnelled = move |forward: &Forward| match seen {
        Some(Seen { state: Some(state), .. }) => carries(state, forward),
        Some(seen) if seen.heard() => false,
        _ => forward.to_address.as_ref().and_then(|address| address.parse().ok()).is_some_and(tunnel_address),
    };
    forwards.iter().filter(move |forward| !tunnelled(forward))
}

fn direct(forward: &Forward, page: &ForwardPage, lang: &str) -> HostForwardRow {
    let key = HostForwardKey::Firewall { forward: forward.clone() };
    let tcp = forward.protocol == RuleProtocol::Tcp;
    HostForwardRow {
        protocol: if tcp { "TCP" } else { "UDP" }.into(),
        port: forward.port.to_string(),
        source: forward.source.clone().unwrap_or_else(|| text("ui-fw-any", lang)),
        target: forward.to_address.clone().unwrap_or_else(|| text("ui-sec-local", lang)),
        target_port: forward.to_port.to_string(),
        via: NONE.into(),
        dot: None,
        state: None,
        selected: page.selected.as_ref() == Some(&key),
        route: forward.to_address.clone().map(|address| RouteEntry::Firewall {
            connection: page.host.to_string(),
            address,
            port: forward.to_port,
            tcp,
        }),
        delete: page.editable.then(|| delete(key.clone(), lang)),
        key,
    }
}

fn direct_detail(row: &HostForwardRow, lang: &str) -> HostForwardDetail {
    let facts = [
        ("ui-transfers-protocol", &row.protocol, false),
        ("ui-sec-external", &row.port, true),
        ("ui-fw-source", &row.source, true),
        ("ui-sec-dest", &row.target, true),
        ("ui-sec-port", &row.target_port, true),
    ];
    let facts = facts.map(|(id, value, code)| fact(id, plain(value.clone()), code, lang)).into();
    HostForwardDetail {
        title: format!("{} → {}", row.port, row.target),
        dot: None,
        route: row.route.clone(),
        delete: row.delete.clone(),
        banner: None,
        sections: vec![section("ui-host-action-forward", None, facts, lang)],
    }
}

pub(crate) fn forwards_without_agent(state: &TunnelState, hosts: &Hosts, lang: &str) -> (Vec<HostForwardLine>, Vec<HostForwardLine>) {
    let line = |tunnel: &Tunnel, rule: &TunnelRule| {
        let peer = &tunnel.peer;
        let marked = peer.host.as_deref().and_then(|id| Uuid::parse_str(id).ok());
        let name = marked.and_then(|id| hosts.known(id)).unwrap_or_else(|| peer.name.clone());
        let (port, target) = match rule.side {
            Side::Entry { port, .. } => (port_text(port, rule.protocol == Protocol::Udp), format!("→ {name}")),
            Side::Exit { address, port } => {
                let from = Text::new("tunnel-from").arg("name", Arg::Str(name)).render(lang);
                (end(address, port, rule.protocol), from)
            }
        };
        let via = way(peer, lang);
        HostForwardLine { port, target, via }
    };
    let rules = state.tunnels.iter().flat_map(|tunnel| tunnel.peer.rules.iter().map(move |rule| (tunnel, rule)));
    let (entries, exits): (Vec<_>, Vec<_>) = rules.partition(|(_, rule)| matches!(rule.side, Side::Entry { .. }));
    let (stop, stay): (Vec<_>, Vec<_>) = entries
        .into_iter()
        .chain(exits)
        .partition(|(tunnel, _)| Kind::of(&tunnel.peer) != Kind::WireGuard);
    let lines = |rules: Vec<_>| rules.into_iter().map(|(tunnel, rule)| line(tunnel, rule)).collect();
    (lines(stop), lines(stay))
}

pub(crate) fn opened(state: &TunnelState) -> Vec<String> {
    let direct = |peer: &&TunnelPeer| Kind::of(peer) != Kind::WireGuard;
    let peers = || state.tunnels.iter().map(|tunnel| &tunnel.peer).filter(direct);
    let entries = peers()
        .flat_map(|peer| &peer.rules)
        .filter(|rule| rule.opened)
        .filter_map(|rule| match rule.side {
            Side::Entry { port, .. } => Some(port_text(port, rule.protocol == Protocol::Udp)),
            Side::Exit { .. } => None,
        });
    let tunnels = peers().filter_map(|peer| opening(peer, state)).map(|rule| rule_port(&rule));
    let mut ports = Vec::new();
    for port in entries.chain(tunnels) {
        if !ports.contains(&port) {
            ports.push(port);
        }
    }
    ports
}

impl Inner {
    pub(super) fn pair<'a>(&self, state: &'a State, host: Uuid, peer: &str) -> Option<Pair<'a>> {
        self.pairs(state, host, crate::i18n::current_tag())
            .into_iter()
            .find(|pair| String::from(pair.tunnel.peer.key.clone()) == peer)
    }

    pub(super) fn pairs<'a>(&self, state: &'a State, host: Uuid, lang: &'a str) -> Vec<Pair<'a>> {
        let Some(seen) = state.seen.get(&host) else { return Vec::new() };
        let Some(own) = &seen.state else { return Vec::new() };
        let here = self.hosts.name(host);
        let pair = |tunnel: &'a Tunnel| {
            let (other, far) = self.other(state, host, seen, own, &tunnel.peer);
            Pair {
                host,
                own,
                tunnel,
                name: other.and_then(|other| self.hosts.known(other)).unwrap_or_else(|| tunnel.peer.name.clone()),
                other,
                far,
                forwards: None,
                here: here.clone(),
                at: seen.at,
                link: match other {
                    Some(other) => ready(&self.monitor, other).map(drop),
                    None if self.undecided(state, host) => Err(Reason::Pending),
                    None => Err(Reason::Offline),
                },
                lang,
            }
        };
        own.tunnels.iter().map(pair).collect()
    }

    fn undecided(&self, state: &State, host: Uuid) -> bool {
        let mut others = self.monitor.connected().into_iter().filter(|(id, _)| *id != host);
        others.any(|(id, _)| {
            let coming = state.seen.get(&id).is_none_or(|seen| seen.failure.is_none() && seen.coming());
            coming && matches!(ready(&self.monitor, id), Ok(_) | Err(Reason::Pending))
        })
    }

    fn other<'a>(&self, state: &'a State, host: Uuid, own: &Seen, tunnels: &TunnelState, peer: &TunnelPeer) -> (Option<Uuid>, Far<'a>) {
        let marked = peer.host.as_deref().and_then(|id| Uuid::parse_str(id).ok());
        let marked = marked.filter(|id| *id != host && self.hosts.known(*id).is_some());
        let holds = |id: &Uuid| state.seen.get(id).is_some_and(|seen| seen.key() == Some(&peer.key));
        let holders = state.seen.iter().filter(|(id, _)| **id != host && holds(id));
        let by_key = holders
            .min_by_key(|(id, seen)| (seen.failure.is_some(), marked != Some(**id), **id))
            .map(|(id, _)| *id);
        let unknown = |id: &Uuid| state.seen.get(id).is_none_or(|seen| seen.key().is_none());
        let other = by_key.or(marked.filter(unknown));
        let read = other.and_then(|other| state.seen.get(&other)).filter(|seen| seen.failure.is_none());
        let far = read.and_then(|seen| {
            let current = own.changed.max(own.appeared).is_none_or(|at| seen.answered >= at) && seen.changed.is_none_or(|at| own.answered >= at);
            let (known, key) = (seen.state.as_ref().filter(|_| current)?, tunnels.key.as_ref()?);
            let tunnel = known.tunnels.iter().find(|tunnel| tunnel.peer.key == *key);
            match tunnel {
                Some(tunnel) => Some(Far::Read(known, &tunnel.peer)),
                None => ready(&self.monitor, other?).is_ok().then_some(Far::Unaware),
            }
        });
        (other, far.unwrap_or(Far::Unread))
    }

    pub(super) fn list(&self, state: &State, page: &ForwardPage, lang: &str) -> HostForwardsView {
        let mut pairs = self.pairs(state, page.host, lang);
        pairs.iter_mut().for_each(|pair| pair.forwards = page.forwards.as_deref());
        let seen = state.seen.get(&page.host);
        let mut detail = None;
        let forwards = plain_forwards(seen, page.forwards.as_deref().unwrap_or_default());
        let mut rows: Vec<_> = forwards.map(|forward| direct(forward, page, lang)).collect();
        if let Some(row) = rows.iter().find(|row| row.selected) {
            detail = Some(direct_detail(row, lang));
        }
        let (mut incoming, mut banners) = (Vec::new(), Vec::new());
        for pair in &pairs {
            for rule in &pair.tunnel.peer.rules {
                if let Some(row) = pair.row(rule, page, &self.hosts) {
                    if row.selected {
                        detail = Some(pair.detail(rule, &row));
                    }
                    rows.push(row);
                }
                incoming.extend(pair.incoming(rule));
            }
            banners.extend(pair.leftover().filter(|_| !self.under_way(state, pair)));
        }
        let failure = state
            .seen
            .get(&page.host)
            .filter(|seen| seen.state.is_none())
            .and_then(|seen| seen.failure.as_ref());
        HostForwardsView {
            shown: page.shown,
            count: (rows.len() + incoming.len()) as u32,
            rows,
            incoming,
            banners,
            detail,
            labels: HostForwardLabels {
                via: text("tunnel-label-via", lang),
                incoming: text("tunnel-label-incoming", lang),
                read_only: text("ui-container-readonly", lang),
                source: text("ui-fw-source", lang),
                service: text("tunnel-label-exit", lang),
            },
            note: page
                .forwards
                .iter()
                .flatten()
                .any(|forward| forward.to_address.is_some())
                .then(|| text("ui-sec-masq", lang)),
            error: failure.map(|failure| failure.render(lang)),
        }
    }

    pub(super) fn under_way(&self, state: &State, pair: &Pair) -> bool {
        state.open.as_ref().is_some_and(|open| {
            let hosts = match &open.purpose {
                Purpose::Remove(removal) => removal.hosts(),
                _ => [Some(open.entry), open.draft.host].into_iter().flatten().collect(),
            };
            matches!(open.stage, Stage::Running(_)) && hosts.contains(&pair.host) && pair.other.is_none_or(|other| hosts.contains(&other))
        })
    }

    pub(super) fn ask_again(self: &Arc<Self>, state: &mut State, host: Uuid, peer: &str, rule: u32) {
        let pair = self.pair(state, host, peer);
        let Some((other, peer)) = pair.and_then(|pair| Some((pair.other?, pair.tunnel.peer.key.clone()))) else {
            return;
        };
        let draft = Draft {
            target: TunnelTarget::Host,
            host: Some(other),
            ..Draft::default()
        };
        self.open(state, host, Purpose::Again { peer, rule }, Stage::Form, draft);
    }
}
