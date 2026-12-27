//! The deletion of a forward that goes through a tunnel, and of a tunnel without a use.
//!
//! One server after the other is cleared, that of the entry first: its port is closed before the rule behind it goes,
//! and the port of the tunnel before the tunnel. Over WireGuard the forward goes before its rule. Each server is asked
//! by its own record what was opened there (`undo`), so both come out right where the two differ. Two rules with the
//! same number are one forward only if one is its entry and the other its exit.
//!
//! While the agent of the other server is looked for or its answer is on the way, the question waits for it, for twenty
//! seconds at most (`WAIT`). Then only the part of this server can be deleted. A tunnel goes as a whole only while
//! nothing uses it. Where the answer shows that something does, or this server has other rules by then, the question
//! ends without having been put. Without an answer it stands for the rules that this server had.
//!
//! What cannot be reached now stays and is asked for again when that server is open (`list`). The deletion does not end
//! at the first failure: it takes away what it can and names the rest.
//!
//! In a `Removal`, `parts` are those that can be changed now, each as it was shown, and `opening` in one lets the other
//! server in. `whole` is missing where other forwards use the tunnel, `asked` says that it is the tunnel itself that is
//! to go, and `shared` that one of the two servers has other tunnels of this kind.

use super::flow::{Progress, rule_port};
use super::form::{Draft, ENTRY, TARGET, WAIT};
use super::list::{Far, Kind, Pair, end};
use super::state::Talk;
use super::undo::{Keep, Left, Owner, Pass, Servers, Undo, both, opening, passage};
use super::{Failure, Inner, Open, Purpose, Stage, State, TunnelBox, TunnelStage};
use crate::activity::Event;
use crate::i18n::{Arg, Text};
use crate::route::{Reason, Tasks, without_agent};
use rokan_core::collect::manage::Rule;
use rokan_core::collect::tunnel::{Side, TunnelPeer, TunnelRule, TunnelState};
use std::sync::Arc;
use tokio::time::Instant;
use uuid::Uuid;

#[derive(Clone)]
struct Part {
    peer: TunnelPeer,
    rules: Vec<TunnelRule>,
    opening: Option<Rule>,
}

#[derive(Clone)]
pub(super) struct Removal {
    pub(super) label: String,
    servers: Servers,
    parts: [Option<Part>; 2],
    kind: Kind,
    whole: Option<bool>,
    asked: bool,
    shared: bool,
    offline: bool,
    message: Option<Text>,
}

impl Removal {
    pub(super) fn with_tunnel(&mut self, on: bool) {
        self.whole = self.whole.map(|_| on);
    }

    fn part(&self) -> Option<&String> {
        let side = self.parts.iter().position(Option::is_some)?;
        self.parts.iter().any(Option::is_none).then(|| &self.servers.names[side])
    }

    fn extent(&self, lang: &str) -> String {
        let mut ports: Vec<_> = self.parts.iter().flatten().filter_map(|part| part.opening.as_ref().map(rule_port)).collect();
        ports.dedup();
        let port = ports.into_iter().reduce(|left, right| both(left, right, lang));
        let id = match (self.part(), &port) {
            _ if self.kind == Kind::WireGuard => match (self.part(), &port) {
                _ if self.shared => "tunnel-removes-shared-interface",
                (None, Some(_)) => "tunnel-removes-both-interfaces",
                (None, None) => "tunnel-removes-interfaces",
                (Some(_), Some(_)) => "tunnel-removes-interface-here",
                (Some(_), None) => "tunnel-removes-interface",
            },
            _ if self.shared => "tunnel-removes-shared",
            (None, Some(_)) => "tunnel-removes-both",
            (None, None) => "tunnel-removes-services",
            (Some(_), Some(_)) => "tunnel-removes-here",
            (Some(_), None) => "tunnel-removes-service",
        };
        let args = [("name", self.part().cloned()), ("port", port)];
        let args = args.into_iter().filter_map(|(key, value)| Some((key, value?)));
        args.fold(Text::new(id), |text, (key, value)| text.arg(key, Arg::Str(value))).render(lang)
    }

    pub(super) fn title(&self, lang: &str) -> String {
        match self.part() {
            _ if self.asked => {
                let other = &self.servers.names[self.parts.iter().position(Option::is_none).unwrap_or(TARGET)];
                Text::new("tunnel-delete-tunnel").arg("name", Arg::Str(other.clone()))
            }
            Some(name) => Text::new("tunnel-delete-part").arg("name", Arg::Str(name.clone())),
            None => Text::new("tunnel-delete"),
        }
        .render(lang)
    }

    pub(super) fn question(&self, lang: &str) -> TunnelStage {
        TunnelStage::Question {
            message: self.message.as_ref().map_or_else(|| self.extent(lang), |message| message.render(lang)),
            tunnel: self.whole.filter(|_| !self.asked).map(|on| {
                let gone = &self.servers.names[if self.parts[ENTRY].is_some() { TARGET } else { ENTRY }];
                TunnelBox {
                    title: Text::new("tunnel-delete-too").arg("name", Arg::Str(gone.clone())).render(lang),
                    text: Text::new("tunnel-unused").arg("then", Arg::Str(self.extent(lang))).render(lang),
                    on,
                }
            }),
        }
    }

    pub(super) fn button(&self) -> &'static str {
        if self.part().is_some() && !self.asked {
            "tunnel-delete-here"
        } else {
            "ui-delete"
        }
    }

    pub(super) fn hosts(&self) -> Vec<Uuid> {
        let hosts = self.servers.hosts.into_iter().zip(&self.parts);
        hosts.filter_map(|(host, part)| part.is_some().then_some(host)).collect()
    }

    fn steps(&self) -> Vec<Undo> {
        let whole = self.whole == Some(true);
        let mut steps = Vec::new();
        for (side, part) in self.parts.iter().enumerate() {
            let Some(Part { peer, rules, opening }) = part else { continue };
            let mut passes = Vec::new();
            for rule in rules {
                let Some(pass) = passage(peer, rule).filter(|pass| !passes.contains(pass)) else {
                    continue;
                };
                passes.push(pass.clone());
                let (rule, along) = (rule.clone(), rules.clone());
                let owner = Owner::Rule { rule, along };
                steps.push(Undo::Port { side, pass, owner });
            }
            steps.extend(opening.iter().filter(|_| whole).map(|rule| Undo::Port {
                side,
                pass: Pass::Rule(rule.clone()),
                owner: Owner::Tunnel {
                    peer: Box::new(peer.clone()),
                    whole,
                },
            }));
            steps.push(Undo::Peer {
                side,
                keep: if whole { Keep::Nothing } else { Keep::Tunnel },
                rules: rules.clone(),
            });
        }
        steps.reverse();
        steps
    }
}

impl Inner {
    pub(super) fn ask_removal(self: &Arc<Self>, state: &mut State, host: Uuid, peer: &str, rule: Option<u32>) {
        let Some(pair) = self.pair(state, host, peer) else { return };
        let ask = Purpose::Ask {
            title: match rule {
                Some(_) => Text::new("tunnel-delete"),
                None => Text::new("tunnel-delete-tunnel").arg("name", Arg::Str(pair.name.clone())),
            },
            peer: peer.to_owned(),
            rule,
            rules: pair.tunnel.peer.rules.clone(),
            since: Instant::now(),
        };
        self.open(state, host, ask, Stage::Question, Draft::default());
        self.follow(state);
    }

    fn coming(&self, state: &State, pair: &Pair) -> bool {
        let answer = || {
            pair.other
                .and_then(|other| state.seen.get(&other))
                .is_none_or(|seen| seen.failure.is_none() && seen.coming())
        };
        state.page.is_some() && matches!(pair.far, Far::Unread) && (pair.link == Err(Reason::Pending) || pair.link.is_ok() && answer())
    }

    pub(super) fn follow(self: &Arc<Self>, state: &mut State) -> bool {
        let Some(Open {
            purpose: Purpose::Ask { peer, rule, rules, since, .. },
            entry,
            error: None,
            ..
        }) = &state.open
        else {
            return false;
        };
        let host = *entry;
        let pair = self.pair(state, host, peer);
        if since.elapsed() < WAIT && pair.as_ref().is_some_and(|pair| self.coming(state, pair)) {
            return false;
        }
        let unused = |pair: &Pair| matches!(pair.far, Far::Unread) || pair.unused();
        let stands = |pair: &Pair| rule.is_some() || unused(pair) && pair.tunnel.peer.rules == *rules;
        let changed = pair.as_ref().is_some_and(|pair| !stands(pair));
        let removal = pair.and_then(|pair| self.removal(&pair, *rule));
        match removal {
            _ if changed => {
                if let Some(open) = &mut state.open {
                    open.error = Some(Text::new("tunnel-changed"));
                }
            }
            Some(removal) => self.open(state, host, Purpose::Remove(Box::new(removal)), Stage::Question, Draft::default()),
            None => state.open = None,
        }
        true
    }

    fn removal(&self, pair: &Pair, id: Option<u32>) -> Option<Removal> {
        let peer = &pair.tunnel.peer;
        let chosen = |peer: &TunnelPeer| -> Vec<TunnelRule> {
            let rules = peer.rules.iter().filter(|rule| id.is_none_or(|id| rule.id == id));
            rules.cloned().collect()
        };
        let own = chosen(peer);
        if id.is_some() && own.is_empty() {
            return None;
        }
        let first = own.first();
        let entry = first.is_none_or(|rule| matches!(rule.side, Side::Entry { .. }));
        let side = if entry { ENTRY } else { TARGET };
        let ready = pair.other.filter(|_| pair.link.is_ok());
        let opposite = |known: &TunnelPeer| -> Vec<TunnelRule> {
            let mut rules = chosen(known);
            rules.retain(|rule| id.is_none() || matches!(rule.side, Side::Entry { .. }) != entry);
            rules
        };
        let part = |state: &TunnelState, peer: &TunnelPeer, rules| Part {
            peer: peer.clone(),
            rules,
            opening: opening(peer, state),
        };
        let far = match &pair.far {
            Far::Read(state, known) if ready.is_some() => Some(part(state, known, opposite(known))),
            _ => None,
        };
        let alone = |peer: &TunnelPeer, rules: Vec<TunnelRule>| peer.rules.len() == rules.len();
        let last = alone(peer, own.clone()) && !matches!(&pair.far, Far::Read(_, known) if !alone(known, opposite(known)));
        let settled = matches!(pair.far, Far::Unaware);
        let kind = Kind::of(peer);
        let wire = |peer: &TunnelPeer| Kind::of(peer) == Kind::WireGuard;
        let several = |state: &TunnelState| state.tunnels.iter().filter(|tunnel| wire(&tunnel.peer) == wire(peer)).count() > 1;
        let shared = several(pair.own) || matches!(&pair.far, Far::Read(state, _) if far.is_some() && several(state));
        let mut servers = Servers {
            hosts: [pair.host, ready.unwrap_or_default()],
            keys: [pair.own.key.clone()?, peer.key.clone()],
            names: [self.hosts.name(pair.host), pair.name.clone()],
        };
        let mut parts = [Some(part(pair.own, peer, own.clone())), far];
        if side == TARGET {
            servers.hosts.reverse();
            servers.keys.reverse();
            servers.names.reverse();
            parts.reverse();
        }
        let mut removal = Removal {
            label: servers.names.join(" → "),
            kind,
            whole: last.then_some(true),
            asked: id.is_none(),
            shared,
            offline: parts.iter().any(Option::is_none) && !settled,
            message: None,
            servers,
            parts,
        };
        if let Some(rule) = first.filter(|_| id.is_some()) {
            removal.label = pair.label(rule);
            removal.message = Some(self.message(pair, &removal, rule));
        } else if removal.offline && pair.link != Err(Reason::Offline) {
            removal.message = Some(self.unread(pair));
        }
        Some(removal)
    }

    fn unread(&self, pair: &Pair) -> Text {
        let named = |id| Text::new(id).arg("name", Arg::Str(pair.name.clone()));
        match pair.link {
            Err(Reason::Offline) => named("tunnel-delete-offline"),
            Err(reason @ (Reason::NeedsAgent | Reason::NeedsUpdate | Reason::Unsupported)) if let Some((id, _)) = without_agent(reason, None) => {
                let reason = Text::new(id).arg("host", Arg::Str(pair.name.clone())).render(crate::i18n::current_tag());
                Text::new("tunnel-delete-reason")
                    .arg("reason", Arg::Str(reason))
                    .arg("name", Arg::Str(self.hosts.name(pair.host)))
            }
            _ => named("tunnel-delete-unread"),
        }
    }

    fn message(&self, pair: &Pair, removal: &Removal, rule: &TunnelRule) -> Text {
        let name = |side: usize| Arg::Str(removal.servers.names[side].clone());
        if removal.offline {
            return self.unread(pair);
        }
        match rule.side {
            Side::Entry { port, .. } => {
                let active = pair.traffic(rule.id).map_or(0, |status| status.active);
                let id = if active > 0 { "tunnel-delete-active" } else { "tunnel-delete-idle" };
                let text = Text::new(id)
                    .arg("entry", name(ENTRY))
                    .arg("port", Arg::Str(port.to_string()))
                    .arg("target", name(TARGET));
                if active > 0 { text.arg("count", Arg::Num(active.into())) } else { text }
            }
            Side::Exit { address, port } => Text::new("tunnel-delete-exit")
                .arg("entry", name(ENTRY))
                .arg("target", name(TARGET))
                .arg("service", Arg::Str(end(address, port, rule.protocol))),
        }
    }

    pub(super) fn begin_removal(self: &Arc<Self>, open: &mut Open, removal: Box<Removal>) {
        let step = |host: Uuid| Text::new("tunnel-step-delete").arg("name", Arg::Str(self.hosts.name(host)));
        open.stage = Stage::Running(Progress::new(removal.hosts().into_iter().map(step).collect()));
        let mut talk = self.talk(open);
        talk.hosts.stop = None;
        open.run = Tasks::one(&self.core.runtime, async move {
            let left = talk.clear(&removal).await;
            talk.cleared(&removal, left);
        });
    }
}

impl Talk {
    async fn clear(&self, removal: &Removal) -> Left {
        let turn = |side: usize, reason: Option<&Text>| {
            let index = removal.parts[..side].iter().flatten().count();
            self.progress(|progress| match reason {
                Some(reason) => progress.fail(reason.clone()),
                None => progress.turn(index),
            });
        };
        self.take_back(&removal.servers, removal.steps(), false, turn).await
    }

    fn cleared(&self, removal: &Removal, left: Left) {
        let (inner, hosts) = (&self.inner, removal.hosts());
        let (action, target) = ("manage-firewall-forward-delete", removal.label.clone());
        let failed = left.reason.is_some();
        let (reason, detail) = left.reason.unzip();
        let (sentences, stays) = (left.sentences.clone(), failed || !left.sentences.is_empty());
        let shown = self.update(|open| {
            if stays && let Stage::Running(mut progress) = std::mem::replace(&mut open.stage, Stage::Question) {
                progress.advance();
                let detail = detail.flatten();
                open.stage = Stage::Failed(progress, Failure { detail, left: sentences });
            }
        });
        if shown.is_none() {
            return;
        }
        inner.record(hosts[0], Event::Management { action, target, failed }, reason);
        if !stays {
            self.end();
        }
        inner.touched(&hosts);
    }
}
