//! Draws the dialog. What a field cannot offer yet stays empty: the ways to a service appear once one is chosen, and
//! a tunnel that is there already leaves neither its kind nor the transport nor the direction to choose.
//!
//! The entry of a tunnel over WireGuard gets no rule for its port, because the forward lets the visitors in. The
//! confirmation names the port all the same: it can be reached from outside afterwards.
//!
//! The port of the tunnel is opened for everyone where the address of the caller is of no use: one with a public
//! address of its own sends from another one, behind address translation, and one without has none that lasts.

use super::flow::{Progress, inactive, port_text, rule_port};
use super::form::{Draft, ENTRY, Failing, INTERFACE, Judged, Outcome, PROCESS, Plan, Slot, TARGET, public, services};
use super::list::{Kind, end_of, full_end};
use super::state::Facts;
use super::{
    Inner, Open, Purpose, Stage, TunnelAction, TunnelChange, TunnelChoice, TunnelFact, TunnelForm, TunnelLabels, TunnelMissing, TunnelServiceRow, TunnelSide,
    TunnelStage, TunnelTarget, TunnelTerm, TunnelVia, TunnelWait, TunnelWay,
};
use crate::i18n::{Arg, Text};
use crate::latency::delay_text;
use crate::manage::{OrderFailure, OrderStep, StepMark};
use crate::plugins::manager_name;
use crate::route::{Reason, RouteAction, without_agent};
use rokan_core::collect::manage::{FirewallChange, Listener};
use rokan_core::collect::tunnel::{Protocol, Transport, Tunnel};
use std::net::{IpAddr, SocketAddr};
use uuid::Uuid;

const NONE: &str = "—";

fn text(id: &'static str, lang: &str) -> String {
    Text::new(id).render(lang)
}

fn about(id: &'static str, key: &'static str, value: String, lang: &str) -> String {
    Text::new(id).arg(key, Arg::Str(value)).render(lang)
}

pub(super) fn remark(reason: Reason, name: &str, lang: &str) -> String {
    match reason {
        Reason::Offline => text("ui-host-status-idle", lang),
        Reason::NeedsAgent => text("tunnel-no-agent", lang),
        Reason::NeedsUpdate => text("manage-needs-update", lang),
        reason => without_agent(reason, None)
            .map(|(id, _)| about(id, "host", name.into(), lang))
            .unwrap_or_default(),
    }
}

fn way_of(kind: Kind, lang: &str) -> String {
    match kind {
        Kind::Direct(_) => format!("{} · {}", kind.way(lang), kind.name()),
        Kind::WireGuard => kind.way(lang),
    }
}

fn place(address: Option<IpAddr>, port: u16, name: &str) -> String {
    address.map_or_else(|| format!("{name}:{port}"), |address| SocketAddr::new(address, port).to_string())
}

fn choice(change: TunnelChange, text: String, selected: bool) -> TunnelChoice {
    TunnelChoice {
        change,
        text,
        note: None,
        enabled: true,
        selected,
    }
}

impl Inner {
    pub(super) fn preview(&self, plan: &Plan) -> String {
        let [entry, target] = plan.hosts.map(|host| self.hosts.name(host));
        let end = match plan.service.address {
            Some(address) => format!("{target} {}", place(Some(address), plan.service.port, &target)),
            None => place(None, plan.service.port, &target),
        };
        format!("{entry}:{} → {end}", plan.port)
    }

    pub(super) fn view(&self, open: &Open, lang: &str) -> TunnelForm {
        let draft = &open.draft;
        let judged = self.judge(open);
        let target = self.target(open);
        let entry = self.hosts.name(open.entry);
        let far = target == TunnelTarget::Host;
        let host = draft.host.filter(|_| far);
        let missing = self.missing(open, ENTRY, open.entry, lang).or_else(|| self.missing(open, TARGET, host?, lang));
        let facts = &open.slots[TARGET].facts;
        let chosen = facts.as_ref().filter(|_| far).and_then(|facts| draft.chosen(facts));
        let waiting = |side: usize| {
            let Slot { facts, failure, .. } = &open.slots[side];
            failure.is_none() && facts.as_ref().is_none_or(|facts| host.is_some() && facts.offer.is_none())
        };
        let form = matches!(open.stage, Stage::Form) && missing.is_none() && (waiting(ENTRY) || host.is_some() && waiting(TARGET));
        let reading = form || matches!(open.purpose, Purpose::Ask { .. }) && open.error.is_none();
        let named = |failing: Failing| failing == Failing::Outdated || failing == Failing::Passing && matches!(open.purpose, Purpose::Add);
        let failure = open.slots.iter().find_map(|slot| slot.failure.as_ref().filter(|(_, failing)| !named(*failing)));
        let error = open.error.as_ref().or(failure.map(|(reason, _)| reason)).map(|reason| reason.render(lang));
        let busy = open
            .busy
            .clone()
            .filter(|_| matches!((&open.stage, &judged.outcome), (Stage::Form, Some(Outcome::Forward(_)))));
        let plain = judged.via == TunnelVia::Plain;
        let (stage, back, next) = self.stage(open, lang);
        TunnelForm {
            title: match &open.purpose {
                Purpose::Add => text("manage-firewall-forward-add", lang),
                Purpose::Again { .. } => text("tunnel-reapply", lang),
                Purpose::Ask { title, .. } => title.render(lang),
                Purpose::Remove(removal) => removal.title(lang),
            },
            stage,
            labels: self.labels(&entry, host, lang),
            target,
            targets: targets(open, target, lang),
            hosts: self
                .candidates(open.entry)
                .into_iter()
                .map(|(id, name, connected)| TunnelChoice {
                    note: (!connected).then(|| text("ui-host-status-idle", lang)),
                    ..choice(TunnelChange::Host { connection: id.to_string() }, name, draft.host == Some(id))
                })
                .collect(),
            missing,
            reading: reading.then(|| text("tunnel-reading", lang)),
            protocols: [("TCP", false), ("UDP", true)]
                .map(|(name, udp)| choice(TunnelChange::Protocol { udp }, name.into(), draft.udp == udp))
                .into(),
            port: draft.port.clone(),
            source: draft.source.clone(),
            address: draft.address.clone(),
            to_port: draft.to_port.clone(),
            service: chosen.map_or_else(|| NONE.into(), |service| service_text(service, lang)),
            services: match facts {
                Some(facts) if far => rows(facts, draft, lang),
                _ => Vec::new(),
            },
            vias: if chosen.is_some() { self.vias(open, &judged, lang) } else { Vec::new() },
            transports: if chosen.is_some() && judged.standing.is_none() && judged.via == TunnelVia::Direct {
                transports(draft, lang)
            } else {
                Vec::new()
            },
            ways: if chosen.is_some() && judged.standing.is_none() && !plain {
                self.ways(open, &judged, lang)
            } else {
                Vec::new()
            },
            way_note: self
                .way_note(open, &judged)
                .filter(|_| chosen.is_some() && !plain)
                .map(|note| note.render(lang)),
            preview: match (&open.stage, &judged.outcome) {
                (Stage::Confirm(plan), _) => Some(self.preview(plan)),
                (Stage::Question, _) => None,
                (Stage::Running(_) | Stage::Failed(..) | Stage::Done(_), _) => match &open.purpose {
                    Purpose::Remove(removal) => Some(removal.label.clone()),
                    _ => open.plan.as_ref().map(|plan| self.preview(plan)),
                },
                (Stage::Form, Some(Outcome::Tunnel(plan))) => Some(self.preview(plan)),
                (Stage::Form, Some(Outcome::Forward(FirewallChange::AddForward { forward }))) => {
                    let to = forward.to_address.as_ref().and_then(|address| address.parse().ok());
                    Some(format!("{entry}:{} → {}", forward.port, place(to, forward.to_port, &entry)))
                }
                (Stage::Form, _) => None,
            },
            note: self.note(open, &judged, chosen, target, lang),
            problems: judged.problems,
            can_continue: judged.outcome.is_some() && busy.is_none(),
            error: busy.or(error),
            back,
            next,
        }
    }

    fn labels(&self, entry: &str, host: Option<Uuid>, lang: &str) -> TunnelLabels {
        TunnelLabels {
            target: text("ui-sec-target", lang),
            host: text("ui-forward-target-host", lang),
            protocol: text("ui-transfers-protocol", lang),
            port: about("tunnel-label-port", "name", entry.into(), lang),
            source: text("ui-fw-source", lang),
            any_source: text("ui-fw-any-source", lang),
            address: text("ui-sec-dest", lang),
            to_port: text("ui-sec-port", lang),
            service: match host {
                Some(host) => about("tunnel-label-service", "name", self.hosts.name(host), lang),
                None => text("tunnel-label-service-unknown", lang),
            },
            via: text("tunnel-label-via", lang),
            transport: text("tunnel-label-transport", lang),
            way: text("tunnel-label-way", lang),
        }
    }

    fn missing(&self, open: &Open, side: usize, host: Uuid, lang: &str) -> Option<TunnelMissing> {
        let slot = &open.slots[side];
        let (name, far) = (self.hosts.name(host), side == TARGET);
        let failure = slot.failure.as_ref();
        let passing = failure.filter(|(_, failing)| *failing == Failing::Passing && matches!(open.purpose, Purpose::Add));
        let outdated = matches!(failure, Some((_, Failing::Outdated)));
        let (text_id, action) = match slot.state {
            _ if slot.mac => ("tunnel-not-linux", None),
            Some(Reason::Pending) if !self.monitor.installation(host).1 => {
                if !slot.late {
                    return None;
                }
                ("route-agent-pending", Some(TunnelAction::Retry))
            }
            Some(Reason::Offline) => ("route-offline", Some(TunnelAction::Connect)),
            None if outdated => ("route-needs-update", Some(TunnelAction::UpdateAgent)),
            None if passing.is_some() => ("", Some(TunnelAction::Retry)),
            None => return None,
            Some(reason) => {
                let (id, action) = without_agent(reason, Some(RouteAction::Retry))?;
                let action = action.map(|action| match action {
                    RouteAction::InstallAgent => TunnelAction::InstallAgent,
                    RouteAction::UpdateAgent => TunnelAction::UpdateAgent,
                    RouteAction::Retry | RouteAction::UseTcp => TunnelAction::Retry,
                });
                (id, action)
            }
        };
        let install = action.and_then(|action| match action {
            TunnelAction::InstallAgent => Some(RouteAction::InstallAgent),
            TunnelAction::UpdateAgent => Some(RouteAction::UpdateAgent),
            TunnelAction::Connect | TunnelAction::Retry => None,
        });
        let (installing, failure) = self.installs.state(&self.monitor, host, install, lang);
        Some(TunnelMissing {
            connection: host.to_string(),
            text: match text_id {
                _ if let Some((reason, _)) = passing.filter(|_| slot.state.is_none()) => reason.render(lang),
                _ if far && !slot.mac => remark(slot.state.unwrap_or(Reason::NeedsUpdate), &name, lang),
                id => about(id, "host", name, lang),
            },
            hint: (action == Some(TunnelAction::Connect) && far).then(|| text("tunnel-connect-hint", lang)),
            action,
            action_text: action.map(|action| {
                let id = match action {
                    TunnelAction::Connect => "manage-connect",
                    TunnelAction::InstallAgent => "ui-manage-install",
                    TunnelAction::UpdateAgent => "ui-route-update-agent",
                    TunnelAction::Retry => "monitor-agent-retry",
                };
                text(id, lang)
            }),
            installing,
            failure: failure.filter(|_| open.installed.contains(&host)),
        })
    }

    fn vias(&self, open: &Open, judged: &Judged, lang: &str) -> Vec<TunnelChoice> {
        let pair = || {
            let names = [Some(open.entry), open.draft.host].map(|host| Arg::Str(host.map(|host| self.hosts.name(host)).unwrap_or_default()));
            let [entry, target] = names;
            Text::new("tunnel-standing").arg("entry", entry).arg("target", target).render(lang)
        };
        let option = |via, name, note, refusal: &Option<Text>| TunnelChoice {
            note: Some(match refusal {
                Some(reason) => about("tunnel-plain-refused", "reason", reason.render(lang), lang),
                None => note,
            }),
            enabled: refusal.is_none(),
            ..choice(TunnelChange::Via { via }, name, judged.via == via)
        };
        let direct = || option(TunnelVia::Direct, text("tunnel-via-tls", lang), text("tunnel-via-tls-note", lang), &None);
        let wireguard = |note| option(TunnelVia::WireGuard, Kind::WireGuard.name().into(), note, &judged.unwired);
        let mut vias = match (judged.standing, judged.kind) {
            (Some(kind @ Kind::Direct(_)), _) => vec![option(TunnelVia::Direct, way_of(kind, lang), pair(), &None)],
            (Some(Kind::WireGuard), _) => vec![wireguard(pair())],
            (None, Some(Kind::Direct(_))) => vec![direct()],
            (None, Some(Kind::WireGuard)) => vec![wireguard(text("tunnel-via-wireguard-note", lang))],
            (None, None) => vec![direct(), wireguard(text("tunnel-via-wireguard-note", lang))],
        };
        let plain = text("tunnel-via-plain", lang);
        vias.push(option(TunnelVia::Plain, plain, text("tunnel-via-plain-note", lang), &judged.refusal));
        vias
    }

    fn ways(&self, open: &Open, judged: &Judged, lang: &str) -> Vec<TunnelChoice> {
        let (Some(host), Some(auto)) = (open.draft.host, judged.auto) else {
            return Vec::new();
        };
        let names = [open.entry, host].map(|host| self.hosts.name(host));
        let line = |called: usize| {
            Text::new("tunnel-way")
                .arg("from", Arg::Str(names[1 - called].clone()))
                .arg("to", Arg::Str(names[called].clone()))
                .render(lang)
        };
        [
            (TunnelWay::Auto, about("tunnel-way-auto", "way", line(auto), lang)),
            (TunnelWay::Entry, line(TARGET)),
            (TunnelWay::Target, line(ENTRY)),
        ]
        .map(|(way, text)| choice(TunnelChange::Way { way }, text, open.draft.way == way))
        .into()
    }

    fn way_note(&self, open: &Open, judged: &Judged) -> Option<Text> {
        let entry = open.slots[ENTRY].facts.as_ref()?.offer.as_ref()?;
        let reversed = judged.standing.is_none() && open.draft.way == TunnelWay::Auto && judged.auto == Some(ENTRY);
        self.hidden(open.draft.host?, open.entry, entry.resolved).filter(|_| reversed)
    }

    fn note(&self, open: &Open, judged: &Judged, chosen: Option<&Listener>, to: TunnelTarget, lang: &str) -> Option<String> {
        let docker = open.slots[ENTRY].facts.as_ref().is_some_and(|facts| facts.firewall.docker);
        let docker = docker.then(|| text("ui-sec-docker", lang));
        let note = match judged.via {
            TunnelVia::Plain => chosen.map(|service| self.plain_note(open, service, lang)),
            TunnelVia::WireGuard => self.install_note(open, judged, lang),
            TunnelVia::Direct => None,
        };
        match note {
            Some(note) => Some(match docker {
                Some(docker) => Text::new("tunnel-notes")
                    .arg("first", Arg::Str(note))
                    .arg("then", Arg::Str(docker))
                    .render(lang),
                None => note,
            }),
            None => docker.filter(|_| to != TunnelTarget::Host || judged.via == TunnelVia::WireGuard),
        }
    }

    fn install_note(&self, open: &Open, judged: &Judged, lang: &str) -> Option<String> {
        let name = |host: Uuid| Some(about("tunnel-installs-one", "name", self.hosts.name(host), lang));
        match judged.wire.as_ref()?.installs {
            [Some(_), Some(_)] => Some(text("tunnel-installs-both", lang)),
            [Some(_), None] => name(open.entry),
            [None, Some(_)] => name(open.draft.host?),
            [None, None] => None,
        }
    }

    fn plain_note(&self, open: &Open, service: &Listener, lang: &str) -> String {
        let source = public(open.slots[ENTRY].facts.as_ref().and_then(|facts| facts.offer.as_ref()?.egress));
        let note = Text::new(if source.is_some() { "tunnel-plain-note" } else { "tunnel-plain-note-any" })
            .arg("name", Arg::Str(open.draft.host.map(|host| self.hosts.name(host)).unwrap_or_default()))
            .arg("port", Arg::Str(port_text(service.port, open.draft.udp)));
        match source {
            Some(source) => note.arg("source", Arg::Str(source.to_string())),
            None => note,
        }
        .render(lang)
    }

    fn stage(&self, open: &Open, lang: &str) -> (TunnelStage, Option<String>, Option<String>) {
        let button = |id| Some(text(id, lang));
        match &open.stage {
            Stage::Form if matches!(open.purpose, Purpose::Again { .. }) => {
                let failed = open
                    .slots
                    .iter()
                    .any(|slot| matches!(slot.failure, Some((_, Failing::Passing | Failing::Refused))));
                (TunnelStage::Reading, button("ui-cancel"), button("ui-retry").filter(|_| failed))
            }
            Stage::Form => (TunnelStage::Form, button("ui-cancel"), button("ui-continue")),
            Stage::Question => {
                let Purpose::Remove(removal) = &open.purpose else {
                    return (TunnelStage::Reading, button("ui-cancel"), None);
                };
                (removal.question(lang), button("ui-cancel"), button(removal.button()))
            }
            Stage::Confirm(plan) => {
                let sides = [ENTRY, TARGET].map(|side| self.side(open, plan, side, lang)).into();
                let opens = plan.opens.iter().any(|rules| !rules.is_empty()) || plan.forward.is_some();
                let footer = opens.then(|| text("tunnel-confirm-footer", lang));
                let (back, next) = match open.purpose {
                    Purpose::Again { .. } => (button("ui-cancel"), button("tunnel-reapply-now")),
                    _ => (button("ui-lock-back"), button("ui-fw-add")),
                };
                (TunnelStage::Confirm { sides, footer }, back, next)
            }
            Stage::Running(progress) => {
                let steps = steps(progress, lang);
                let slow = progress.slow.zip(open.plan.as_ref()).map(|(seconds, plan)| self.slow(plan, seconds, lang));
                let cancel = button("tunnel-cancel").filter(|_| !progress.undoing && !matches!(open.purpose, Purpose::Remove(_)));
                (TunnelStage::Running { steps, slow }, cancel, None)
            }
            Stage::Failed(progress, failure) => {
                let ended = progress.steps.iter().all(|step| step.mark == StepMark::Complete);
                let title = match (&open.purpose, failure.left.is_empty()) {
                    (Purpose::Remove(_), _) if ended => "tunnel-deleted",
                    (Purpose::Remove(_), _) => "tunnel-delete-failed",
                    (Purpose::Again { .. }, true) => "tunnel-reapply-restored",
                    (Purpose::Again { .. }, false) => "tunnel-reapply-failed",
                    (_, true) => "tunnel-failed-restored",
                    (_, false) => "tunnel-failed",
                };
                let failed = TunnelStage::Failed {
                    steps: steps(progress, lang),
                    failure: OrderFailure {
                        title: text(title, lang),
                        detail: failure.detail.clone(),
                    },
                    left: failure.left.clone(),
                };
                (failed, button("ui-close"), button("ui-retry").filter(|_| !ended))
            }
            Stage::Done(delay) => {
                let fact = |id, text, good| TunnelFact {
                    label: Text::new(id).render(lang),
                    text,
                    good,
                };
                let via = |plan: &Plan| fact("tunnel-label-via", way_of(plan.kind(), lang), false);
                let mut facts: Vec<_> = open.plan.as_ref().map(via).into_iter().collect();
                facts.push(fact("ui-manage-status", text("ui-state-ok", lang), true));
                facts.extend(delay.map(|micros| fact("latency-delay", delay_text(micros, lang), false)));
                let title = if matches!(open.purpose, Purpose::Again { .. }) {
                    "tunnel-reapplied"
                } else {
                    "tunnel-done"
                };
                let title = text(title, lang);
                (TunnelStage::Done { title, facts }, None, button("ui-done"))
            }
        }
    }

    fn slow(&self, plan: &Plan, seconds: u64, lang: &str) -> TunnelWait {
        let called = self.hosts.name(plan.hosts[plan.called]);
        let caller = self.hosts.name(plan.hosts[1 - plan.called]);
        let fact = |id, text| TunnelFact {
            label: Text::new(id).render(lang),
            text,
            good: false,
        };
        let source = plan.tunnel_source.map_or_else(|| text("ui-fw-any-source", lang), |source| source.to_string());
        TunnelWait {
            title: Text::new("tunnel-slow")
                .arg("seconds", Arg::Num(seconds as i64))
                .arg("from", Arg::Str(caller))
                .arg("to", Arg::Str(called.clone()))
                .render(lang),
            hint: about("tunnel-slow-hint", "name", called, lang),
            facts: vec![
                fact("ui-editor-port", port_text(plan.tunnel_port, plan.transport == Transport::Quic)),
                fact("ui-fw-source", source),
            ],
            keep_waiting: text("tunnel-keep-waiting", lang),
        }
    }

    fn side(&self, open: &Open, plan: &Plan, side: usize, lang: &str) -> TunnelSide {
        let [name, other] = [side, 1 - side].map(|side| self.hosts.name(plan.hosts[side]));
        let term = |id: &'static str, text: String, note: Option<String>| TunnelTerm {
            label: Text::new(id).render(lang),
            text,
            note,
        };
        let facts = open.slots[side].facts.as_ref();
        let tunnel = plan.tunnel_rule().filter(|_| side == plan.called);
        let mut rows = Vec::new();
        if let Some(wire) = &plan.wire {
            if let Some(installer) = wire.installs[side] {
                let package = format!("wireguard-tools · {}", manager_name(installer));
                rows.push(term("manage-package-install", package, None));
            }
            if facts.is_some_and(|facts| facts.tunnels.wireguard.as_ref().is_none_or(|own| !own.up)) {
                rows.push(term("tunnel-term-interface", format!("{INTERFACE} · {}", wire.addresses[side]), None));
                rows.push(term("plugin-confirm-new-services", format!("wg-quick@{INTERFACE}.service"), None));
            }
        }
        let port = |port: String, source: Option<&String>, note| {
            let from = match source {
                Some(source) => about("manage-firewall-source", "source", source.clone(), lang),
                None => text("ui-fw-any-source", lang),
            };
            term("tunnel-term-open", format!("{port} · {from}"), note)
        };
        let mut ports: Vec<_> = plan.opens[side]
            .iter()
            .map(|rule| {
                let unlimited = rule.source.is_none() && tunnel.as_ref() == Some(rule);
                let note = unlimited.then(|| self.unlimited(open, plan, &other, lang));
                port(rule_port(rule), rule.source.as_ref(), note)
            })
            .collect();
        if let Some(forward) = plan.forward.as_ref().filter(|_| side == ENTRY) {
            ports.push(port(port_text(forward.port, plan.udp), forward.source.as_ref(), None));
        }
        let none = ports.is_empty() && plan.again.is_none();
        rows.extend(ports);
        if none {
            let closed = facts.and_then(|facts| inactive(&facts.firewall));
            rows.push(term(
                "tunnel-term-open",
                text("ui-shortcut-none", lang),
                closed.map(|reason| reason.render(lang)),
            ));
        }
        let direct = |tunnel: &Tunnel| Kind::of(&tunnel.peer) != Kind::WireGuard;
        if plan.wire.is_none() && facts.is_some_and(|facts| !facts.tunnels.tunnels.iter().any(direct)) {
            let note = Some(text("tunnel-service-note", lang));
            rows.push(term("plugin-confirm-new-services", format!("{PROCESS}.service"), note));
        }
        let service = &plan.service;
        let known = facts.and_then(|facts| facts.peer(&plan.keys[1 - side])).filter(|_| plan.again.is_some());
        if side == ENTRY {
            let note = known.filter(|_| plan.forward.is_none()).map(|_| text("tunnel-unchanged", lang));
            let to = match &plan.wire {
                Some(wire) => format!("{}:{}", wire.addresses[TARGET], service.port),
                None => format!("{other} {}", service.port),
            };
            rows.push(term("ui-sec-add-forward", format!("{} → {to}", plan.port), note));
        }
        let was = |value: String| about("tunnel-was", "value", value, lang);
        if let Some(old) = known.map(Kind::of).filter(|old| *old != plan.kind()) {
            let note = was(old.name().into());
            rows.push(term("tunnel-label-transport", plan.kind().name().into(), Some(note)));
        }
        let calls = !plan.standing || known.is_some_and(|known| known.dial.is_none());
        if side == TARGET && plan.called == ENTRY && calls {
            let to = format!("{other} {}", port_text(plan.tunnel_port, plan.transport == Transport::Quic));
            rows.push(term("tunnel-term-dial", to, None));
        }
        if side == TARGET {
            let address = service
                .address
                .map_or_else(|| port_text(service.port, plan.udp), |address| place(Some(address), service.port, ""));
            let only = about("tunnel-only", "name", other, lang);
            let old = known.and_then(|known| known.rules.iter().find(|rule| Some(rule.id) == plan.again));
            let protocol = if plan.udp { Protocol::Udp } else { Protocol::Tcp };
            let new = full_end(service.address, service.port, protocol);
            let old = old.and_then(end_of).filter(|old| *old != new);
            if plan.wire.is_none() || old.is_some() {
                rows.push(term("tunnel-term-allow", format!("{address} · {only}"), old.map(was)));
            }
        }
        let title = if side == ENTRY { "tunnel-side-entry" } else { "tunnel-side-target" };
        TunnelSide {
            title: about(title, "name", name, lang),
            rows,
        }
    }

    fn unlimited(&self, open: &Open, plan: &Plan, caller: &str, lang: &str) -> String {
        let offer = open.slots[plan.called].facts.as_ref().and_then(|facts| facts.offer.as_ref());
        let known = public(offer.and_then(|offer| offer.resolved)).is_some();
        let id = if known { "tunnel-source-translated" } else { "tunnel-source-moving" };
        about(id, "name", caller.into(), lang)
    }
}

fn targets(open: &Open, selected: TunnelTarget, lang: &str) -> Vec<TunnelChoice> {
    let refused = open.slots[ENTRY].facts.as_ref().and_then(Facts::untranslated);
    [
        (TunnelTarget::ThisHost, "tunnel-target-self"),
        (TunnelTarget::Address, "tunnel-target-address"),
        (TunnelTarget::Host, "tunnel-target-host"),
    ]
    .map(|(target, id)| {
        let reason = refused.as_ref().filter(|_| target != TunnelTarget::Host);
        TunnelChoice {
            note: reason.map(|reason| reason.render(lang)),
            enabled: reason.is_none(),
            ..choice(TunnelChange::Target { target }, text(id, lang), target == selected)
        }
    })
    .into()
}

fn bound(address: Option<IpAddr>, lang: &str) -> String {
    address.map_or_else(|| text("tunnel-all-addresses", lang), |address| address.to_string())
}

fn service_text(service: &Listener, lang: &str) -> String {
    let parts = [Some(service.port.to_string()), service.process.clone(), Some(bound(service.address, lang))];
    parts.into_iter().flatten().collect::<Vec<_>>().join(" ")
}

fn rows(facts: &Facts, draft: &Draft, lang: &str) -> Vec<TunnelServiceRow> {
    let row = |service: &Listener| TunnelServiceRow {
        change: TunnelChange::Service {
            address: service.address.map(|address| address.to_string()),
            port: service.port,
        },
        port: service.port.to_string(),
        name: service.process.clone().unwrap_or_default(),
        address: bound(service.address, lang),
        selected: draft.service == Some((service.address, service.port)),
    };
    services(facts, draft.protocol()).into_iter().map(row).collect()
}

fn transports(draft: &Draft, lang: &str) -> Vec<TunnelChoice> {
    let quic = draft.udp || draft.quic;
    vec![
        TunnelChoice {
            note: draft.udp.then(|| text("tunnel-udp-quic", lang)),
            enabled: !draft.udp,
            ..choice(TunnelChange::Transport { quic: false }, "TCP".into(), !quic)
        },
        choice(TunnelChange::Transport { quic: true }, "QUIC".into(), quic),
    ]
}

fn steps(progress: &Progress, lang: &str) -> Vec<OrderStep> {
    let step = |step: &super::flow::Step| OrderStep {
        title: step.title.render(lang),
        mark: step.mark,
        detail: step.detail.as_ref().map(|detail| detail.render(lang)),
        deadline: step.deadline,
    };
    progress.steps.iter().map(step).collect()
}
