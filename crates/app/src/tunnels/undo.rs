//! Takes things away from the two servers: what one run did, or a forward that is to go. The last step entered is the
//! first one taken away. Every step is looked up before it is undone: what is not there counts as undone, and what
//! another computer added or changed meanwhile stays. So a rule of a tunnel is ours only with its number and its
//! content, and a tunnel goes back to what it was only while its settings are still those that were written here.
//!
//! A rule of the firewall goes only if a setup added it, which the tunnels of that server record (`opened`). So the
//! record is read before each change of a firewall, on the same line and with the server's key, and has to be the one
//! that was shown or written. It goes after the rule, so that what is left can be deleted once more. The rule for the
//! server's own port stays while another peer has the same one recorded. Each kind of tunnel has its own port, so only
//! a peer of the same kind can. A rule with a label or a comment is not as a setup adds it, so it is the user's and
//! stays.
//!
//! The forward that leads into a tunnel over WireGuard is not recorded by a mark: every entry of such a tunnel has one.
//! The rule that lets the other server reach the service is recorded with the exit. Two exits can lead to one service,
//! and then the rule stays as long as one of them does, also one that does not record it. Exits that go together do not
//! hold it for each other.
//!
//! An `Owner` is what a `Pass` was added for, as it was shown or written; with `whole` the tunnel goes too, so a
//! forward that came to it meanwhile needs the port. `Before` puts the old settings back while the `written` ones are
//! still there.
//!
//! With `run` a setup is undone: what someone else has changed since is theirs, and what others use by now is named
//! too. Without it a forward is deleted. In `Servers`, one that nothing is taken from may be nil.
//!
//! shortcut: the record goes with its exit and is not passed on, so if the last exit is one that does not record the
//! rule, the rule stays in the firewall; pass the record on if servers whose firewall is switched on later need it.
//!
//! firewalld lists nothing while it does not run, although its rules come back with it. Such a rule cannot be closed
//! then, so it is named and the rest goes on.
//!
//! A tunnel that is to go but carries another's rule by now stays, and so does the rule for its port. The tunnel is
//! named; a port that another tunnel uses is not.
//!
//! A server is left at its first failure, the other one is not. One that does not come back within thirty seconds is
//! not waited for again. What stays on a server is named.

use super::flow::{blocked, port_text, rule_port};
use super::state::{Halt, Talk};
use crate::i18n::{self, Arg, Text};
use crate::manage::{Cause, FirewallOutcome, FirewallView, Refused};
use crate::talk::{self, Patience, busy, unsure};
use rokan_core::collect::manage::{
    Direction, FirewallChange, FirewallEntry, FirewallKind, Forward, GuardedChange, ManageError, ManageRequest, PortRange, Rule, RuleAction, RuleProtocol,
};
use rokan_core::collect::tunnel::{Protocol, PublicKey, Side, Transport, TunnelKind, TunnelPeer, TunnelRule, TunnelState};
use rokan_core::ssh::Line;
use std::net::Ipv4Addr;
use uuid::Uuid;

#[derive(Clone)]
pub(super) struct Servers {
    pub(super) hosts: [Uuid; 2],
    pub(super) keys: [PublicKey; 2],
    pub(super) names: [String; 2],
}

#[derive(Clone, PartialEq)]
pub(super) enum Pass {
    Rule(Rule),
    Forward(Forward),
}

#[derive(Clone)]
pub(super) enum Owner {
    Rule { rule: TunnelRule, along: Vec<TunnelRule> },
    Tunnel { peer: Box<TunnelPeer>, whole: bool },
    Replaced(Box<TunnelPeer>),
}

#[derive(Clone)]
pub(super) enum Keep {
    Nothing,
    Tunnel,
    Before {
        written: Box<TunnelPeer>,
        before: Option<Box<TunnelPeer>>,
    },
}

#[derive(Clone)]
pub(super) enum Undo {
    Port { side: usize, pass: Pass, owner: Owner },
    Peer { side: usize, keep: Keep, rules: Vec<TunnelRule> },
}

#[derive(PartialEq)]
pub(super) enum Fate {
    Gone,
    Kept,
    Others,
    Asleep,
}

#[derive(Default)]
pub(super) struct Left {
    pub(super) sentences: Vec<String>,
    pub(super) reason: Option<(Text, Option<String>)>,
}

fn protocol(udp: bool) -> RuleProtocol {
    if udp { RuleProtocol::Udp } else { RuleProtocol::Tcp }
}

pub(super) fn allow(port: u16, udp: bool, source: Option<String>) -> Rule {
    Rule {
        direction: Direction::In,
        action: RuleAction::Allow,
        ports: vec![PortRange { from: port, to: port }],
        protocol: Some(protocol(udp)),
        source,
        label: None,
        comment: None,
    }
}

pub(super) fn both(left: String, right: String, lang: &str) -> String {
    let text = Text::new("tray-counts-list").arg("left", Arg::Str(left));
    text.arg("right", Arg::Str(right)).render(lang)
}

fn same(one: &TunnelPeer, other: &TunnelPeer) -> bool {
    let settings = |peer: &TunnelPeer| (peer.host.clone(), peer.name.clone(), peer.dial.clone(), peer.kind.clone(), peer.opened);
    settings(one) == settings(other)
}

pub(super) fn opening(peer: &TunnelPeer, state: &TunnelState) -> Option<Rule> {
    let source = peer.opened?.source.map(|source| source.to_string());
    let port = match peer.kind {
        TunnelKind::Direct { .. } => state.port,
        TunnelKind::WireGuard { .. } => state.wireguard.as_ref().map(|own| own.port),
    };
    Some(allow(port?, peer.transport() == Transport::Quic, source))
}

pub(super) fn passage(peer: &TunnelPeer, rule: &TunnelRule) -> Option<Pass> {
    let udp = rule.protocol == Protocol::Udp;
    Some(match (rule.side, &peer.kind) {
        (Side::Entry { port, source }, TunnelKind::WireGuard { address, .. }) => Pass::Forward(Forward {
            protocol: protocol(udp),
            port,
            source: source.map(String::from),
            to_address: Some(address.to_string()),
            to_port: rule.service.as_ref()?.port,
        }),
        _ if !rule.opened => return None,
        (Side::Entry { port, source }, TunnelKind::Direct { .. }) => Pass::Rule(allow(port, udp, source.map(String::from))),
        (Side::Exit { port, .. }, TunnelKind::WireGuard { address, .. }) => Pass::Rule(allow(port, udp, Some(address.to_string()))),
        (Side::Exit { .. }, TunnelKind::Direct { .. }) => return None,
    })
}

fn needs(state: &TunnelState) -> impl Iterator<Item = (&PublicKey, Option<&TunnelRule>, Pass)> {
    let peers = state.tunnels.iter().map(|tunnel| &tunnel.peer);
    peers.flat_map(move |peer| {
        let own = opening(peer, state).map(|rule| (&peer.key, None, Pass::Rule(rule)));
        let way = |rule: &TunnelRule| passage(peer, &TunnelRule { opened: true, ..rule.clone() });
        let rules = peer.rules.iter().filter_map(move |rule| Some((&peer.key, Some(rule), way(rule)?)));
        own.into_iter().chain(rules)
    })
}

fn own_address(peer: &TunnelPeer, wireguard: Option<Ipv4Addr>) -> Option<Ipv4Addr> {
    wireguard.filter(|_| matches!(peer.kind, TunnelKind::WireGuard { .. }))
}

impl Pass {
    pub(super) fn addition(&self) -> GuardedChange {
        let change = match self.clone() {
            Self::Rule(rule) => FirewallChange::Add { rule, first: false },
            Self::Forward(forward) => FirewallChange::AddForward { forward },
        };
        GuardedChange::Firewall { change }
    }

    fn deletion(&self) -> GuardedChange {
        let change = match self.clone() {
            Self::Rule(rule) => FirewallChange::Delete { rule },
            Self::Forward(forward) => FirewallChange::DeleteForward { forward },
        };
        GuardedChange::Firewall { change }
    }

    pub(super) fn port(&self) -> String {
        match self {
            Self::Rule(rule) => rule_port(rule),
            Self::Forward(forward) => port_text(forward.port, forward.protocol == RuleProtocol::Udp),
        }
    }

    fn within(&self, view: &FirewallView) -> bool {
        match self {
            Self::Rule(rule) => {
                let mut entries = view.entries.iter();
                entries.any(|entry| matches!(entry, FirewallEntry::Rule { rule: listed, .. } if listed == rule))
            }
            Self::Forward(forward) => view.forwards.contains(forward),
        }
    }
}

impl Owner {
    fn free(&self, state: &TunnelState, key: &PublicKey, pass: &Pass, run: bool) -> Result<bool, Halt> {
        let now = state
            .tunnels
            .iter()
            .map(|tunnel| &tunnel.peer)
            .find(|peer| peer.key == *key)
            .ok_or(Halt::Changed)?;
        let changed = if run { Ok(false) } else { Err(Halt::Changed) };
        let goes = |rule: Option<&TunnelRule>| match (self, rule) {
            (Self::Rule { rule: own, along }, Some(rule)) => rule.id == own.id || along.contains(rule),
            (Self::Tunnel { .. }, None) => true,
            _ => false,
        };
        let needed = || needs(state).any(|(peer, rule, other)| other == *pass && !(peer == key && goes(rule)));
        match self {
            Self::Rule { rule, .. } => match now.rules.iter().find(|present| present.id == rule.id) {
                Some(present) if present == rule => Ok(!needed()),
                Some(_) => changed,
                None => Err(Halt::Changed),
            },
            Self::Tunnel { peer, .. } if !same(peer, now) => changed,
            Self::Tunnel { peer, whole } => {
                let used = *whole && now.rules.iter().any(|rule| !peer.rules.contains(rule));
                Ok(!used && !needed())
            }
            Self::Replaced(peer) if !same(peer, now) => changed,
            Self::Replaced(_) => Ok(!needed()),
        }
    }
}

impl Undo {
    pub(super) fn side(&self) -> usize {
        match self {
            Self::Port { side, .. } | Self::Peer { side, .. } => *side,
        }
    }

    fn what(&self, names: &[String; 2]) -> Text {
        let forward = |rule: &TunnelRule| {
            let (Side::Entry { port, .. } | Side::Exit { port, .. }) = rule.side;
            Text::new("tunnel-left-forward").arg("port", Arg::Str(port_text(port, rule.protocol == Protocol::Udp)))
        };
        let tunnel = |side: usize| Text::new("tunnel-left-tunnel").arg("name", Arg::Str(names[1 - side].clone()));
        match self {
            Self::Port { pass, .. } => {
                let id = match pass {
                    Pass::Rule(_) => "tunnel-left-rule",
                    Pass::Forward(_) => "tunnel-left-forward",
                };
                Text::new(id).arg("port", Arg::Str(pass.port()))
            }
            Self::Peer { side, keep, rules } => match (keep, rules.first()) {
                (Keep::Tunnel | Keep::Before { before: Some(_), .. }, Some(rule)) => forward(rule),
                _ => tunnel(*side),
            },
        }
    }
}

#[derive(Clone, Copy)]
enum Doubt {
    Left,
    Unknown,
}

impl Talk {
    pub(super) async fn take_back(&self, servers: &Servers, mut undo: Vec<Undo>, run: bool, turn: impl Fn(usize, Option<&Text>)) -> Left {
        let lang = i18n::current_tag();
        let mut stopped: [Option<Doubt>; 2] = [None, None];
        let mut stuck: [Vec<String>; 2] = Default::default();
        let mut used: [Vec<String>; 2] = Default::default();
        let mut left = Left::default();
        while let Some(undo) = undo.pop() {
            let side = undo.side();
            let what = undo.what(&servers.names).render(lang);
            let add = |list: &mut Vec<String>| {
                if !list.contains(&what) {
                    list.push(what.clone());
                }
            };
            match stopped[side] {
                Some(Doubt::Left) => add(&mut stuck[side]),
                Some(Doubt::Unknown) => {}
                None => {
                    turn(side, None);
                    let undone = match &undo {
                        Undo::Port { pass, owner, .. } => self.close_port(servers, side, pass, owner, run).await,
                        Undo::Peer { keep, rules, .. } => self.remove(servers, side, keep, rules).await,
                    };
                    let say = |id| Text::new(id).arg("name", Arg::Str(servers.names[side].clone())).render(lang);
                    match undone {
                        Ok(Fate::Gone) => {}
                        Ok(Fate::Kept) if run => add(&mut used[side]),
                        Ok(Fate::Kept) if matches!(undo, Undo::Peer { .. }) => add(&mut stuck[side]),
                        Ok(Fate::Kept) => {}
                        Ok(Fate::Asleep) => {
                            if let Undo::Port { pass, .. } = &undo {
                                let id = match pass {
                                    Pass::Rule(_) => "tunnel-rule-asleep",
                                    Pass::Forward(_) => "tunnel-forward-asleep",
                                };
                                let text = Text::new(id).arg("name", Arg::Str(servers.names[side].clone()));
                                left.sentences.push(text.arg("port", Arg::Str(pass.port())).render(lang));
                            }
                        }
                        Ok(Fate::Others) => left.sentences.push(say("tunnel-others-reverted")),
                        Err(halt) => {
                            if halt.unread() {
                                stopped[side] = Some(Doubt::Unknown);
                                left.sentences.push(say(if run { "tunnel-left-unknown" } else { "tunnel-kept-unknown" }));
                            } else {
                                stopped[side] = Some(Doubt::Left);
                                add(&mut stuck[side]);
                            }
                            let reason = halt.explain(&self.inner);
                            turn(side, Some(&reason.0));
                            left.reason.get_or_insert(reason);
                        }
                    }
                }
            }
        }
        for (id, sides) in [(if run { "tunnel-left" } else { "tunnel-kept" }, stuck), ("tunnel-left-used", used)] {
            for (name, what) in servers.names.iter().zip(sides) {
                let Some(what) = what.into_iter().reduce(|left, right| both(left, right, lang)) else {
                    continue;
                };
                let text = Text::new(id).arg("name", Arg::Str(name.clone()));
                left.sentences.push(text.arg("what", Arg::Str(what)).render(lang));
            }
        }
        left
    }

    pub(super) async fn close_port(&self, servers: &Servers, side: usize, pass: &Pass, owner: &Owner, run: bool) -> Result<Fate, Halt> {
        let host = servers.hosts[side];
        let mut patience = Patience::new();
        let mut fate = Fate::Gone;
        loop {
            let line = self.hosts.line(host).await?;
            let state = self.tunnels(host, &servers.keys[side]).await?;
            let view = self.hosts.firewall(host).await?;
            let present = pass.within(&view);
            if view.pending.is_none() && !present {
                let asleep = view.kind == Some(FirewallKind::Firewalld) && !view.enabled;
                let ours = asleep && matches!(owner.free(&state, &servers.keys[1 - side], pass, run), Ok(true));
                return Ok(if ours { Fate::Asleep } else { fate });
            }
            if !owner.free(&state, &servers.keys[1 - side], pass, run)? {
                return Ok(Fate::Kept);
            }
            let (addition, deletion) = (pass.addition(), pass.deletion());
            let answer = match (view.pending, present) {
                (Some(pending), _) if pending.change == addition => {
                    let answer = self.hosts.guarded(host, line, async |guarded| guarded.revert(pending.id).await).await;
                    if matches!(answer, Ok(FirewallOutcome::Reverted { other_changes: true })) {
                        fate = Fate::Others;
                    }
                    answer.map(|_| FirewallOutcome::Applied)
                }
                (Some(pending), _) if pending.change == deletion => self.hosts.guarded(host, line, async |guarded| guarded.prove(pending, None).await).await,
                (None, true) => {
                    let link = self.hosts.link(host).await?;
                    self.hosts
                        .guarded(host, line, async |guarded| guarded.apply(deletion, link, false, None).await)
                        .await
                }
                _ => Err(blocked()),
            };
            match answer {
                Ok(FirewallOutcome::Applied) => {}
                Ok(FirewallOutcome::Reverted { other_changes }) => return Err(Halt::Reverted(host, other_changes)),
                Err(refused) => self.once_more(host, line, refused, &mut patience).await?,
            }
        }
    }

    async fn remove(&self, servers: &Servers, side: usize, keep: &Keep, rules: &[TunnelRule]) -> Result<Fate, Halt> {
        let (host, own, key) = (servers.hosts[side], &servers.keys[side], &servers.keys[1 - side]);
        let mut patience = Patience::new();
        if matches!(keep, Keep::Before { .. }) {
            self.settle(host).await?;
        }
        let mut state = self.tunnels(host, own).await?;
        loop {
            let (revision, wireguard) = (state.revision, state.wireguard.as_ref().map(|own| own.address));
            let Some(now) = state.tunnels.into_iter().map(|tunnel| tunnel.peer).find(|peer| peer.key == *key) else {
                return Ok(Fate::Gone);
            };
            let (ours, others): (Vec<_>, Vec<_>) = now.rules.iter().partition(|rule| rules.contains(rule));
            let whole = match keep {
                Keep::Nothing => true,
                Keep::Tunnel => false,
                Keep::Before { written, before } => before.is_none() && same(written, &now),
            };
            let restored = match keep {
                Keep::Before { written, before: Some(before) } if same(written, &now) => {
                    let replaced = before.rules.iter().filter(|rule| ours.iter().any(|own| own.id == rule.id));
                    let rules = others.iter().copied().chain(replaced).cloned().collect();
                    Some(TunnelPeer { rules, ..*before.clone() })
                }
                _ => None,
            };
            let remove = |rule| ManageRequest::TunnelRemove {
                revision,
                key: key.clone(),
                rule,
            };
            let request = match (restored, ours.first(), keep) {
                _ if whole && others.is_empty() => remove(None),
                (Some(peer), ..) if !same(&peer, &now) || peer.rules.len() > others.len() => {
                    let address = own_address(&peer, wireguard);
                    ManageRequest::TunnelApply { revision, peer, address }
                }
                (_, Some(rule), _) => remove(Some(rule.id)),
                (Some(_), ..) | (_, _, Keep::Tunnel) => return Ok(Fate::Gone),
                (_, _, Keep::Before { before: Some(before), .. }) if same(before, &now) => return Ok(Fate::Gone),
                _ => return Ok(Fate::Kept),
            };
            let line = self.hosts.line(host).await?;
            let answer = self
                .hosts
                .guarded(host, line, async |guarded| guarded.write::<TunnelState>(request).await)
                .await;
            state = match answer {
                Ok(new) => new,
                Err(refused) => {
                    let lost = unsure(&refused);
                    self.once_more(host, line, refused, &mut patience).await?;
                    if lost {
                        self.settle(host).await?;
                    }
                    self.tunnels(host, own).await?
                }
            };
        }
    }

    async fn once_more(&self, host: Uuid, line: Line, refused: Refused, patience: &mut Patience) -> Result<(), Halt> {
        let lost = unsure(&refused);
        if lost {
            self.hosts.cut(host, line, &refused).await;
        }
        let changed = matches!(refused.cause, Cause::Agent(ManageError::Conflict | ManageError::NotFound));
        if busy(&refused) && patience.busy(&refused).await || (lost || changed) && patience.turn() {
            return Ok(());
        }
        Err(talk::Halt::Refused(host, refused).into())
    }
}
