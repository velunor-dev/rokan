//! The steps of a tunnel. Each one reads what is there right before it writes.
//!
//! The side that is called comes first: it learns of the caller, and once it listens its port is opened. The rule of the
//! target goes in with that, the one of the entry last, so no visitor is let in before the link is up. Of a tunnel that
//! is there already only the two rules and the port of the entry are left to do.
//!
//! Another change in between makes the agent refuse the revision. The same change is then made once more to what is
//! there now, unless that is no longer what the plan was made for.
//!
//! A port is opened only if `judge` found that it has to be, and the confirmation said so. What a server answers to a
//! change also says whether the tunnel or the entry got its port. A port that another program has is not opened. ufw
//! takes changes while it is off, but they come into force only when it is switched on. A label and a comment make no
//! difference to who gets in, so a rule that differs only in those is there already.
//!
//! What the plan opens is recorded with the tunnel or the entry it is for. A new tunnel that comes in by a rule which
//! was added for another one records that too, so the last of them takes it away. A port that turns out to be open
//! although the plan opens it was opened by someone else meanwhile, and the run stops. Where new settings replace the
//! ones of before, the rule that only those had goes last, so a run that fails before restores a
//! tunnel that can still be reached.
//!
//! Over WireGuard the tools come first, on both servers, because a server has no key to give to the other one without
//! them. They stay when a run is undone. A new plan is not needed when they are there by then. Both servers are set up
//! even if the tunnel is there: its interface may be down, and the same settings bring it up again. Last comes the
//! forward into the tunnel, after the entry that it is recorded by.
//!
//! What a step does enters the undo list before its request is sent. It leaves the list only if the agent refused it,
//! never because no answer came. `Attempt::kept` marks one that has to stay there, because one of its requests may have
//! been carried out, and `doubt` is the answer to that request. What was there before never enters it. `Run::known` is
//! what each server knew of the other one before, `opened` what it had recorded of its firewall for that. An entry
//! never gets other settings, so only the target can have an old port to close for a forward.
//!
//! While a confirmation meets another change on the server it is repeated for as long as it can still arrive in time.
//!
//! The wait looks at both servers, and has no end of its own. The kernel says nothing of a rule, so over WireGuard it
//! is the interface that has to be up. After a minute it names the port that a provider's firewall may keep closed, and
//! once more a minute after the user went on waiting.

use super::form::{ENTRY, Outcome, Plan, TARGET};
use super::list::{Kind, idle};
use super::state::{Halt, Talk, deaf};
use super::undo::{Fate, Keep, Owner, Pass, Servers, Undo, opening, passage};
use super::{Failure, Inner, Open, Stage};
use crate::activity::Event;
use crate::i18n::{self, Arg, Text};
use crate::manage::{Cause, FirewallOutcome, FirewallView, Refused, StepMark, rule_summary};
use crate::monitor;
use crate::plugins::ports::{PortState, port_name, port_state};
use crate::route::Tasks;
use crate::talk::{self, BUSY, PAUSE, Patience, busy, unsure};
use rokan_core::collect::manage::{FirewallEntry, ManageError, ManageRequest, Rule, RuleProtocol};
use rokan_core::collect::sites::InstallFailure;
use rokan_core::collect::tunnel::{
    LinkState, ListenFault, Opening, PeerStatus, Protocol, RuleFault, Side, Transport, TunnelKind, TunnelPeer, TunnelRule, TunnelState, WireGuardKey,
};
use rokan_core::ssh::Line;
use rokan_plugin_core::manifest::Protocol as PortProtocol;
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;
use uuid::Uuid;

const POLL: Duration = Duration::from_secs(2);
const HINT: Duration = Duration::from_secs(60);
const NAME: usize = 128;

pub(super) struct Step {
    pub(super) title: Text,
    pub(super) mark: StepMark,
    pub(super) detail: Option<Text>,
    pub(super) deadline: Option<u64>,
}

pub(super) struct Progress {
    pub(super) steps: Vec<Step>,
    pub(super) slow: Option<u64>,
    pub(super) undoing: bool,
    waits: Instant,
    since: Instant,
}

pub(super) struct Run {
    pub(super) talk: Talk,
    pub(super) plan: Plan,
    pub(super) undo: Vec<Undo>,
    known: [Option<TunnelPeer>; 2],
    opened: [Vec<Pass>; 2],
    keys: [Option<WireGuardKey>; 2],
    id: u32,
}

#[derive(Default)]
struct Attempt {
    patience: Option<Patience>,
    entered: bool,
    kept: bool,
    doubt: Option<Refused>,
}

impl Attempt {
    fn patience(&mut self) -> &mut Patience {
        self.patience.get_or_insert_with(Patience::new)
    }
}

pub(super) fn port_text(port: u16, udp: bool) -> String {
    port_name(port, if udp { PortProtocol::Udp } else { PortProtocol::Tcp })
}

fn found(view: &FirewallView, rule: &Rule) -> (PortState, Option<FirewallEntry>) {
    let udp = rule.protocol == Some(RuleProtocol::Udp);
    port_state(view, rule.ports[0].from, if udp { PortProtocol::Udp } else { PortProtocol::Tcp })
}

pub(super) fn rule_port(rule: &Rule) -> String {
    port_text(rule.ports[0].from, rule.protocol == Some(RuleProtocol::Udp))
}

pub(super) fn inactive(view: &FirewallView) -> Option<Text> {
    let none = view.kind.is_none();
    let id = if none { "plugin-confirm-ports-none" } else { "plugin-confirm-ports-off" };
    (none || !view.enabled).then(|| Text::new(id))
}

pub(super) fn settled(view: &FirewallView, rule: &Rule) -> Option<Text> {
    match found(view, rule).0 {
        PortState::NoFirewall => inactive(view),
        state => (state == PortState::Open || listed(view, rule)).then(|| Text::new("tunnel-port-open").arg("port", Arg::Str(rule_port(rule)))),
    }
}

pub(super) fn refused(view: &FirewallView, rule: &Rule) -> Option<Text> {
    let (PortState::Closed, Some(FirewallEntry::Rule { rule: refusal, .. })) = found(view, rule) else {
        return None;
    };
    let text = Text::new("tunnel-port-refused").arg("port", Arg::Str(rule_port(rule)));
    Some(text.arg("rule", Arg::Str(rule_summary(&refusal, i18n::current_tag()))))
}

fn listed(view: &FirewallView, wanted: &Rule) -> bool {
    let plain = |rule: &Rule| Rule {
        label: None,
        comment: None,
        ..rule.clone()
    };
    view.entries
        .iter()
        .any(|entry| matches!(entry, FirewallEntry::Rule { rule, .. } if plain(rule) == *wanted))
}

fn occupied(view: &FirewallView, pass: &Pass) -> bool {
    match pass {
        Pass::Rule(rule) => settled(view, rule).is_some(),
        Pass::Forward(forward) => view
            .forwards
            .iter()
            .any(|other| (other.port, other.protocol) == (forward.port, forward.protocol)),
    }
}

fn holds(peer: Option<&TunnelPeer>, rule: &TunnelRule) -> bool {
    peer.is_some_and(|peer| peer.rules.contains(rule))
}

pub(super) fn blocked() -> Refused {
    Refused::new(Cause::Agent(ManageError::Busy))
}

impl Progress {
    pub(super) fn new(titles: Vec<Text>) -> Self {
        let step = |title: Text| Step {
            title,
            mark: StepMark::Next,
            detail: None,
            deadline: None,
        };
        let mut steps: Vec<_> = titles.into_iter().map(step).collect();
        steps[0].mark = StepMark::Running;
        let now = Instant::now();
        Self {
            steps,
            slow: None,
            undoing: false,
            waits: now,
            since: now,
        }
    }

    pub(super) fn turn(&mut self, index: usize) {
        if self.steps[index].mark == StepMark::Next {
            self.advance();
        }
    }

    pub(super) fn fail(&mut self, reason: Text) {
        if let Some(step) = self.running() {
            (step.mark, step.detail, step.deadline) = (StepMark::Failed, Some(reason), None);
        }
        self.slow = None;
    }

    fn running(&mut self) -> Option<&mut Step> {
        self.steps.iter_mut().find(|step| step.mark == StepMark::Running)
    }

    pub(super) fn advance(&mut self) {
        if let Some(step) = self.running() {
            (step.mark, step.deadline) = (StepMark::Complete, None);
        }
        if let Some(step) = self.steps.iter_mut().find(|step| step.mark == StepMark::Next) {
            step.mark = StepMark::Running;
        }
    }

    fn waiting(&mut self) {
        if self.slow.is_none() && self.since.elapsed() >= HINT {
            self.slow = Some(self.waits.elapsed().as_secs());
        }
    }

    pub(super) fn keep_waiting(&mut self) {
        if self.slow.take().is_some() {
            self.since = Instant::now();
        }
    }
}

impl Inner {
    fn titles(&self, plan: &Plan) -> Vec<Text> {
        let setup = |side: usize| Text::new("tunnel-step-setup").arg("name", Arg::Str(self.hosts.name(plan.hosts[side])));
        let mut titles = vec![Text::new("tunnel-step-check")];
        if plan.both() {
            titles.extend([setup(plan.called), setup(1 - plan.called)]);
        } else {
            titles.push(setup(TARGET));
        }
        titles.push(Text::new("tunnel-step-wait"));
        if plan.again.is_none() || plan.forward.is_some() {
            titles.push(Text::new("ui-sec-add-forward"));
        }
        titles
    }

    pub(super) fn launch(self: &Arc<Self>, open: &mut Open, plan: Plan) {
        open.stop.send_replace(false);
        open.stage = Stage::Running(Progress::new(self.titles(&plan)));
        open.plan = Some(plan.clone());
        let run = Run {
            talk: self.talk(open),
            plan,
            undo: Vec::new(),
            known: [None, None],
            opened: Default::default(),
            keys: [None, None],
            id: 0,
        };
        open.run = Tasks::one(&self.core.runtime, run.go());
    }
}

impl Talk {
    pub(super) fn update<T>(&self, update: impl FnOnce(&mut Open) -> T) -> Option<T> {
        let inner = &self.inner;
        let updated = {
            let mut state = inner.lock();
            let open = state.open.as_mut().filter(|open| open.serial == self.dialog)?;
            (inner.core.unlocked() == self.hosts.generation).then(|| update(open))
        };
        inner.changed();
        updated
    }

    pub(super) fn progress(&self, update: impl FnOnce(&mut Progress)) {
        self.update(|open| {
            if let Stage::Running(progress) = &mut open.stage {
                update(progress);
            }
        });
    }

    pub(super) fn tell(&self, detail: Text, deadline: Option<u64>) {
        self.progress(|progress| {
            if let Some(step) = progress.running() {
                (step.detail, step.deadline) = (Some(detail), deadline);
            }
        });
    }

    pub(super) fn end(&self) {
        self.inner
            .edit(|state| state.open = state.open.take().filter(|open| open.serial != self.dialog));
    }
}

impl Run {
    pub(super) fn name(&self, side: usize) -> String {
        self.talk.inner.hosts.name(self.plan.hosts[side])
    }

    fn servers(&self) -> Servers {
        Servers {
            hosts: self.plan.hosts,
            keys: self.plan.keys.clone(),
            names: [self.name(ENTRY), self.name(TARGET)],
        }
    }

    async fn go(mut self) {
        let result = self.steps().await;
        let hosts = self.plan.hosts;
        self.finish(result).await;
        self.talk.inner.touched(&hosts);
    }

    async fn finish(&mut self, result: Result<Option<u32>, Halt>) {
        let talk = &self.talk;
        let inner = talk.inner.clone();
        let action = if self.plan.again.is_some() {
            "tunnel-reapply"
        } else {
            "manage-firewall-forward-add"
        };
        let target = inner.preview(&self.plan);
        let entry = self.plan.hosts[ENTRY];
        let halt = match result {
            Ok(delay) => {
                if talk.update(|open| open.stage = Stage::Done(delay)).is_some() {
                    inner.record(entry, Event::Management { action, target, failed: false }, None);
                }
                return;
            }
            Err(halt) => halt,
        };
        let cancelled = talk.hosts.stopped();
        let (reason, detail) = if cancelled { talk::Halt::Stopped.into() } else { halt }.explain(&inner);
        talk.progress(|progress| {
            progress.fail(reason.clone());
            progress.undoing = true;
            progress.steps.push(Step {
                title: Text::new("tunnel-step-undo"),
                mark: StepMark::Running,
                detail: None,
                deadline: None,
            });
        });
        self.talk.hosts.stop = None;
        let undo = std::mem::take(&mut self.undo);
        let left = self.talk.take_back(&self.servers(), undo, true, |_, _| {}).await.sentences;
        let before = self.talk.update(|open| std::mem::take(&mut open.left)).unwrap_or_default();
        let new: Vec<_> = left.into_iter().filter(|sentence| !before.contains(sentence)).collect();
        let left = [before, new].concat();
        if cancelled && left.is_empty() {
            return self.talk.end();
        }
        let shown = self.talk.update(|open| {
            open.left = left.clone();
            if let Stage::Running(mut progress) = std::mem::replace(&mut open.stage, Stage::Form) {
                progress.steps.pop();
                open.stage = Stage::Failed(progress, Failure { detail, left });
            }
        });
        if shown.is_some() {
            inner.record(entry, Event::Management { action, target, failed: true }, Some(reason));
        }
    }

    async fn steps(&mut self) -> Result<Option<u32>, Halt> {
        self.check().await?;
        let (called, caller) = (self.plan.called, 1 - self.plan.called);
        self.talk.progress(Progress::advance);
        self.equip().await?;
        let first = if self.plan.both() { called } else { TARGET };
        let state = self.place(first, self.ruled(first)).await?;
        if let Some(rule) = self.plan.tunnel_rule() {
            let state = self.speaking(called, state).await?;
            let owner = Owner::Tunnel {
                peer: Box::new(self.peer(called, &state).ok_or(Halt::Changed)?.clone()),
                whole: self.known[called].is_none(),
            };
            self.open(called, Pass::Rule(rule), owner).await?;
        }
        self.admit(first).await?;
        if self.plan.both() {
            self.talk.progress(Progress::advance);
            self.place(caller, self.ruled(caller)).await?;
            self.admit(caller).await?;
            if self.plan.wire.is_none() {
                self.talk.tell(Text::new("tunnel-service-started"), None);
            }
        }
        self.talk.progress(|progress| {
            progress.advance();
            (progress.waits, progress.since) = (Instant::now(), Instant::now());
        });
        let delay = self.wait(caller).await?;
        if self.plan.again.is_none() || self.plan.forward.is_some() {
            self.forward().await?;
        }
        self.tidy().await?;
        Ok(delay)
    }

    fn ruled(&self, side: usize) -> bool {
        side == TARGET || self.plan.again.is_some()
    }

    async fn equip(&mut self) -> Result<(), Halt> {
        let Some(wire) = self.plan.wire.clone() else { return Ok(()) };
        let called = self.plan.called;
        for side in [called, 1 - called] {
            if wire.installs[side].is_none() {
                continue;
            }
            let name = Arg::Str(self.name(side));
            let host = self.plan.hosts[side];
            self.talk.tell(Text::new("tunnel-installing").arg("name", name.clone()), None);
            let (failure, output) = self.talk.install(host).await?;
            let offer = self.talk.prepare(host, self.plan.hosts[1 - side]).await?;
            self.keys[side] = offer.wireguard.key.filter(|_| failure.is_none());
            if self.keys[side].is_none() {
                let reason = match failure {
                    Some(InstallFailure::StaleMirror) => "manage-install-failed-stale",
                    Some(InstallFailure::UpgradeRequired) => "manage-install-failed-upgrade-required",
                    Some(InstallFailure::Locked) => "manage-install-failed-locked",
                    Some(InstallFailure::Signature) => "manage-install-failed-signature",
                    Some(InstallFailure::UntrustedKey | InstallFailure::Other) | None => "tunnel-install-other",
                };
                let id = if side == called {
                    "tunnel-install-failed"
                } else {
                    "tunnel-install-failed-on"
                };
                let reason = Arg::Str(Text::new(reason).render(i18n::current_tag()));
                return Err(Halt::Printed(Text::new(id).arg("name", name).arg("reason", reason), output));
            }
        }
        Ok(())
    }

    async fn admit(&mut self, side: usize) -> Result<(), Halt> {
        match self.plan.service_rule().filter(|_| side == TARGET) {
            Some(rule) => self.open(TARGET, Pass::Rule(rule), self.owner(TARGET)).await,
            None => Ok(()),
        }
    }

    fn owner(&self, side: usize) -> Owner {
        Owner::Rule {
            rule: self.rule(side),
            along: Vec::new(),
        }
    }

    async fn forward(&mut self) -> Result<(), Halt> {
        self.talk.progress(|progress| {
            progress.advance();
            progress.slow = None;
        });
        let state = self.place(ENTRY, true).await?;
        self.speaking(ENTRY, state).await?;
        let forward = self.plan.forward.clone().map(Pass::Forward);
        match self.plan.entry_rule().map(Pass::Rule).or(forward) {
            Some(pass) => self.open(ENTRY, pass, self.owner(ENTRY)).await,
            None => Ok(()),
        }
    }

    async fn speaking(&self, side: usize, mut state: TunnelState) -> Result<TunnelState, Halt> {
        let until = Instant::now() + BUSY;
        loop {
            let peer = self.peer(side, &state).ok_or(Halt::Changed)?;
            let status = self.status(side, &state);
            let answers = || status.is_some_and(|status| peer.rules.iter().all(|rule| status.rules.iter().any(|known| known.id == rule.id)));
            let silent = match self.plan.wire {
                Some(_) => self.idle(side, &state),
                None => (!answers()).then_some("tunnel-silent"),
            };
            let Some(silent) = silent else { return Ok(state) };
            if Instant::now() >= until {
                return Err(Halt::Told(Text::new(silent).arg("name", Arg::Str(self.name(side)))));
            }
            self.talk.hosts.pause(PAUSE).await?;
            state = self.look(side).await?;
        }
    }

    async fn tidy(&self) -> Result<(), Halt> {
        for side in [ENTRY, TARGET] {
            if self.opened[side].is_empty() {
                continue;
            }
            let state = self.look(side).await?;
            let now = self.peer(side, &state).ok_or(Halt::Changed)?;
            let kept = self.openings(side, now, &state);
            let owner = Owner::Replaced(Box::new(now.clone()));
            for pass in self.opened[side].iter().filter(|pass| !kept.contains(pass)) {
                if self.talk.close_port(&self.servers(), side, pass, &owner, true).await? == Fate::Others {
                    return Err(Halt::Reverted(self.plan.hosts[side], true));
                }
            }
        }
        Ok(())
    }

    fn openings(&self, side: usize, peer: &TunnelPeer, state: &TunnelState) -> Vec<Pass> {
        let rule = peer.rules.iter().find(|rule| side == TARGET && rule.id == self.id);
        let service = rule.and_then(|rule| passage(peer, rule));
        opening(peer, state).map(Pass::Rule).into_iter().chain(service).collect()
    }

    async fn check(&mut self) -> Result<(), Halt> {
        let inner = self.talk.inner.clone();
        let mut states = [None, None];
        for side in [ENTRY, TARGET] {
            let facts = self.talk.facts(self.plan.hosts[side], Some(self.plan.hosts[1 - side])).await?;
            self.known[side] = facts.peer(&self.plan.keys[1 - side]).cloned();
            self.keys[side] = facts.offer.as_ref().and_then(|offer| offer.wireguard.key.clone());
            states[side] = Some(facts.tunnels.clone());
            self.talk.update(|open| open.slots[side].facts = Some(facts));
        }
        let ids = self.known.iter().flatten().flat_map(|peer| &peer.rules).map(|rule| rule.id);
        self.id = self.plan.again.unwrap_or(ids.max().unwrap_or(0) + 1);
        for side in [ENTRY, TARGET] {
            if let (Some(peer), Some(state)) = (&self.known[side], &states[side]) {
                self.opened[side] = self.openings(side, peer, state);
            }
        }
        let outcome = self.talk.update(|open| inner.judge(open).outcome).flatten();
        match outcome {
            Some(Outcome::Tunnel(plan)) if self.plan.allows(&plan) => self.plan = plan,
            _ => return Err(Halt::Changed),
        }
        let refusal = self.talk.update(|open| {
            let sides = open.slots.iter().zip(&self.plan.opens);
            let mut rules = sides.flat_map(|(slot, rules)| slot.facts.iter().flat_map(move |facts| rules.iter().map(move |rule| (facts, rule))));
            rules.find_map(|(facts, rule)| refused(&facts.firewall, rule))
        });
        refusal.flatten().map_or(Ok(()), |reason| Err(Halt::Told(reason)))
    }

    fn rule(&self, side: usize) -> TunnelRule {
        let plan = &self.plan;
        TunnelRule {
            id: self.id,
            protocol: if plan.udp { Protocol::Udp } else { Protocol::Tcp },
            side: if side == ENTRY {
                Side::Entry {
                    port: plan.port,
                    source: plan.source,
                }
            } else {
                Side::Exit {
                    address: plan.service.address,
                    port: plan.service.port,
                }
            },
            opened: self.recorded(side),
            service: Some(plan.service.clone()),
        }
    }

    fn recorded(&self, side: usize) -> bool {
        let rule = if side == ENTRY { self.plan.entry_rule() } else { self.plan.service_rule() };
        let earlier = |pass: &Pass| {
            let known = self.known[side].iter();
            known
                .flat_map(|peer| peer.rules.iter().filter_map(|rule| passage(peer, rule)))
                .any(|known| known == *pass)
        };
        rule.is_some_and(|rule| self.plan.opens[side].contains(&rule) || earlier(&Pass::Rule(rule)))
    }

    fn idle(&self, side: usize, state: &TunnelState) -> Option<&'static str> {
        self.plan.wire.as_ref()?;
        idle(state, &self.plan.keys[1 - side])
    }

    fn peer<'a>(&self, side: usize, state: &'a TunnelState) -> Option<&'a TunnelPeer> {
        let mut peers = state.tunnels.iter().map(|tunnel| &tunnel.peer);
        peers.find(|peer| peer.key == self.plan.keys[1 - side])
    }

    fn opened(&self, side: usize, state: &TunnelState) -> Option<Opening> {
        let plan = &self.plan;
        let rule = plan.tunnel_rule().filter(|_| side == plan.called)?;
        if plan.opens[side].contains(&rule) {
            return Some(Opening { source: plan.tunnel_source });
        }
        let peers = state.tunnels.iter().map(|tunnel| &tunnel.peer).filter(|peer| Kind::of(peer) == plan.kind());
        peers
            .filter_map(|peer| peer.opened)
            .find(|opened| opened.source.is_none() || opened.source == plan.tunnel_source)
    }

    fn wanted(&self, side: usize, state: &TunnelState, rule: Option<TunnelRule>, fresh: bool) -> Result<TunnelPeer, Halt> {
        let (plan, other) = (&self.plan, 1 - side);
        let before = self.peer(side, state);
        let dial = (side != plan.called).then(|| plan.dial.clone());
        let kind = match &plan.wire {
            None => TunnelKind::Direct { transport: plan.transport },
            Some(wire) => TunnelKind::WireGuard {
                key: self.keys[other].clone().ok_or(Halt::Changed)?,
                address: wire.addresses[other],
            },
        };
        let expected = |peer: TunnelPeer| {
            let known = before == self.known[side].as_ref() || before == Some(&peer);
            known.then_some(peer).ok_or(Halt::Changed)
        };
        if plan.again.is_some() {
            let mut peer = before.cloned().ok_or(Halt::Changed)?;
            (peer.dial, peer.kind, peer.opened) = (dial, kind, self.opened(side, state));
            if let Some(rule) = rule.filter(|rule| !peer.rules.contains(rule)) {
                peer.rules.retain(|present| present.id != self.id);
                peer.rules.push(rule);
            }
            return expected(peer);
        }
        if !fresh {
            let mut peer = before.cloned().ok_or(Halt::Changed)?;
            if (peer.dial.is_some(), &peer.kind) != (dial.is_some(), &kind) {
                return Err(Halt::Changed);
            }
            if let Some(rule) = rule.filter(|rule| !peer.rules.contains(rule)) {
                if peer.rules.iter().any(|present| present.id == rule.id) {
                    return Err(Halt::Changed);
                }
                peer.rules.push(rule);
            }
            return Ok(peer);
        }
        let kept = self.known[side].iter().flat_map(|peer| peer.rules.iter().cloned());
        let peer = TunnelPeer {
            key: plan.keys[other].clone(),
            host: Some(plan.hosts[other].to_string()),
            name: self.name(other).chars().take(NAME).collect(),
            dial,
            kind,
            opened: self.opened(side, state),
            rules: kept.chain(rule).collect(),
        };
        expected(peer)
    }

    fn status<'a>(&self, side: usize, state: &'a TunnelState) -> Option<&'a PeerStatus> {
        let tunnel = state.tunnels.iter().find(|tunnel| tunnel.peer.key == self.plan.keys[1 - side])?;
        tunnel.status.as_ref()
    }

    fn sound(&self, side: usize, state: TunnelState) -> Result<TunnelState, Halt> {
        let plan = &self.plan;
        let status = self.status(ENTRY, &state).filter(|_| side == ENTRY);
        let entry = status.and_then(|status| status.rules.iter().find(|rule| rule.id == self.id));
        let taken = entry.is_some_and(|entry| entry.fault == Some(RuleFault::PortInUse));
        let (fault, port) = match state.listen.over(plan.transport).filter(|_| side == plan.called && plan.wire.is_none()) {
            Some(fault) => (fault, port_text(plan.tunnel_port, plan.transport == Transport::Quic)),
            None if taken => (ListenFault::PortInUse, port_text(plan.port, plan.udp)),
            None => return Ok(state),
        };
        Err(Halt::Told(deaf(fault, self.name(side), port)))
    }

    async fn look(&self, side: usize) -> Result<TunnelState, Halt> {
        let state = self.talk.tunnels(self.plan.hosts[side], &self.plan.keys[side]).await?;
        self.sound(side, state)
    }

    async fn place(&mut self, side: usize, with_rule: bool) -> Result<TunnelState, Halt> {
        let host = self.plan.hosts[side];
        let rule = with_rule.then(|| self.rule(side));
        let placed = |undo: &Undo| matches!(undo, Undo::Peer { side: at, .. } if *at == side);
        let fresh = !self.plan.standing && !self.undo.iter().any(placed);
        let mut attempt = Attempt::default();
        loop {
            if attempt.kept {
                self.talk.settle(host).await?;
            }
            let state = self.talk.tunnels(host, &self.plan.keys[side]).await?;
            let before = self.peer(side, &state).cloned();
            let peer = self.wanted(side, &state, rule.clone(), fresh)?;
            let present = before.as_ref() == Some(&peer);
            let foreign = self.plan.again.is_none() || present && self.plan.wire.is_none();
            if !attempt.entered && foreign && rule.as_ref().is_some_and(|rule| holds(before.as_ref(), rule)) {
                return Err(Halt::Changed);
            }
            if present && self.idle(side, &state).is_none() {
                return self.sound(side, state);
            }
            if let Some(refused) = attempt.doubt.take() {
                return Err(talk::Halt::Refused(host, refused).into());
            }
            let line = self.talk.hosts.line(host).await?;
            if !attempt.entered {
                attempt.entered = true;
                let rules = rule.iter().filter(|rule| !holds(before.as_ref(), rule)).cloned().collect();
                let (written, before) = (Box::new(peer.clone()), before.map(Box::new));
                self.undo.push(Undo::Peer {
                    side,
                    keep: Keep::Before { written, before },
                    rules,
                });
            }
            let request = ManageRequest::TunnelApply {
                revision: state.revision,
                peer,
                address: self.plan.wire.as_ref().map(|wire| wire.addresses[side]),
            };
            let answer = self
                .talk
                .hosts
                .guarded(host, line, async |guarded| guarded.write::<TunnelState>(request).await)
                .await;
            match answer {
                Ok(state) => return self.sound(side, state),
                Err(refused) => self.again(&mut attempt, host, line, refused).await?,
            }
        }
    }

    async fn open(&mut self, side: usize, pass: Pass, owner: Owner) -> Result<(), Halt> {
        let host = self.plan.hosts[side];
        let port_arg = || Arg::Str(pass.port());
        if let Pass::Rule(rule) = &pass
            && !self.plan.opens[side].contains(rule)
        {
            let reason = self.talk.update(|open| settled(&open.slots[side].facts.as_ref()?.firewall, rule));
            if let Some(reason) = reason.flatten() {
                self.talk.tell(reason, None);
            }
            return Ok(());
        }
        let change = pass.addition();
        let mut attempt = Attempt::default();
        loop {
            let view = self.talk.hosts.firewall(host).await?;
            let present = match &pass {
                Pass::Rule(rule) => listed(&view, rule),
                Pass::Forward(forward) => view.forwards.contains(forward),
            };
            if view.pending.is_none() {
                if present && attempt.entered {
                    break;
                }
                if !attempt.entered {
                    if let Pass::Rule(rule) = &pass
                        && let Some(reason) = refused(&view, rule)
                    {
                        return Err(Halt::Told(reason));
                    }
                    if matches!(pass, Pass::Forward(_))
                        && let Some(reason) = inactive(&view)
                    {
                        return Err(Halt::Told(reason));
                    }
                    if occupied(&view, &pass) {
                        return Err(Halt::Changed);
                    }
                }
                if let Some(refused) = attempt.doubt.take() {
                    return Err(talk::Halt::Refused(host, refused).into());
                }
            }
            let line = self.talk.hosts.line(host).await?;
            let begun = match view.pending {
                Some(pending) if attempt.entered && pending.change == change => Ok(pending),
                Some(_) => Err(blocked()),
                None => {
                    let link = self.talk.hosts.link(host).await?;
                    if !attempt.entered {
                        attempt.entered = true;
                        self.undo.push(Undo::Port {
                            side,
                            pass: pass.clone(),
                            owner: owner.clone(),
                        });
                    }
                    let change = change.clone();
                    self.talk
                        .hosts
                        .guarded(host, line, async |guarded| guarded.begin(change, link, false).await)
                        .await
                }
            };
            let pending = match begun {
                Ok(pending) => pending,
                Err(refused) => {
                    self.again(&mut attempt, host, line, refused).await?;
                    continue;
                }
            };
            let end = monitor::now() / 1000 + u64::from(pending.seconds);
            self.talk.tell(Text::new("tunnel-port-proving").arg("port", port_arg()), Some(end));
            attempt.kept = true;
            let until = Instant::now() + Duration::from_secs(pending.seconds.into());
            let proved = loop {
                let pending = pending.clone();
                match self.talk.hosts.guarded(host, line, async |guarded| guarded.prove(pending, None).await).await {
                    Err(refused) if busy(&refused) && Instant::now() < until => self.talk.hosts.pause(PAUSE).await?,
                    proved => break proved,
                }
            };
            match proved {
                Ok(FirewallOutcome::Applied) => break,
                Ok(FirewallOutcome::Reverted { other_changes }) => {
                    self.undo.pop();
                    return Err(Halt::Reverted(host, other_changes));
                }
                Err(refused) if matches!(refused.cause, Cause::Agent(_)) => return Err(talk::Halt::Refused(host, refused).into()),
                Err(refused) => self.again(&mut attempt, host, line, refused).await?,
            }
        }
        self.talk.tell(Text::new("tunnel-port-proved").arg("port", port_arg()), None);
        Ok(())
    }

    async fn again(&mut self, attempt: &mut Attempt, host: Uuid, line: Line, refused: Refused) -> Result<(), Halt> {
        if unsure(&refused) {
            attempt.kept = true;
            if !self.talk.hosts.cut(host, line, &refused).await {
                attempt.doubt = Some(refused);
                return Ok(());
            }
        } else if attempt.entered && !attempt.kept {
            self.undo.pop();
            attempt.entered = false;
        }
        let refusal = matches!(refused.cause, Cause::Agent(ManageError::Conflict)) || unsure(&refused);
        if busy(&refused) && attempt.patience().busy(&refused).await || refusal && attempt.patience().turn() {
            return Ok(());
        }
        Err(talk::Halt::Refused(host, refused).into())
    }

    async fn wait(&self, caller: usize) -> Result<Option<u32>, Halt> {
        let names = [caller, 1 - caller].map(|side| Arg::Str(self.name(side)));
        let [from, to] = names;
        let known = |side: usize| self.known[side].as_ref()?.rules.iter().find(|rule| rule.id == self.id).cloned();
        let expected = [known(ENTRY), Some(self.rule(TARGET))];
        self.talk.tell(Text::new("tunnel-way").arg("from", from).arg("to", to), None);
        loop {
            let mut up = None;
            for side in [ENTRY, TARGET] {
                let state = self.look(side).await?;
                let peer = self.peer(side, &state).ok_or(Halt::Changed)?;
                if expected[side].as_ref().is_some_and(|rule| !peer.rules.contains(rule)) {
                    return Err(Halt::Changed);
                }
                if side == caller {
                    up = self.status(side, &state).filter(|status| status.link == LinkState::Up).cloned();
                }
            }
            if let Some(status) = up {
                return Ok(status.rtt);
            }
            self.talk.progress(Progress::waiting);
            self.talk.hosts.pause(POLL).await?;
        }
    }
}
