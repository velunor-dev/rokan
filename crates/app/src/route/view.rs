//! What the dialog shows, in one language, built from the state on every read. The address that was tested
//! takes the place of the name that was typed once a report names it.
//!
//! In the copied text the address of this computer is replaced where an address is written, not by a search
//! through the text. A host can be named by an address, so names go the same way. It is known only as the client
//! that a server sees on a direct connection, and only a public address is replaced.

use super::networks::Names;
use super::run::{LIMIT, Phase};
use super::{Inner, Open, Reason, RouteAction, RouteCard, RouteChoice, RouteHint, RouteMissing, RoutePlace, RouteRow, RouteSide, RouteSnapshot, SIDES};
use crate::format::{date_time, decimal, duration_in, lost_share, remaining_in};
use crate::i18n::{Arg, Text, tf_in};
use crate::monitor;
use rokan_core::collect::route::{FARTHEST, RouteEnd, RouteFault, RouteHop, RouteMethod, RouteReport};
use rokan_core::zone;
use std::net::IpAddr;
use unicode_width::UnicodeWidthStr;
use uuid::Uuid;

const NO_VALUE: &str = "—";

fn text(id: &'static str, lang: &str) -> String {
    Text::new(id).render(lang)
}

fn about(id: &'static str, name: &'static str, value: String, lang: &str) -> String {
    Text::new(id).arg(name, Arg::Str(value)).render(lang)
}

fn method(method: RouteMethod) -> String {
    match method {
        RouteMethod::Icmp => "ICMP".into(),
        RouteMethod::Tcp { port } => format!("TCP {port}"),
    }
}

fn loss(hop: &RouteHop) -> u64 {
    lost_share(hop.received.into(), hop.lost.into(), 100)
}

fn tenths(micros: Option<u32>, lang: &str) -> String {
    micros.map_or_else(String::new, |us| decimal(format!("{:.1}", f64::from(us) / 1000.0), lang))
}

fn whole(micros: u32, lang: &str) -> String {
    let ms = |n| Text::new("monitor-latency").arg("ms", Arg::Num(n)).render(lang);
    match (i64::from(micros) + 500) / 1000 {
        0 => format!("<{}", ms(1)),
        n => ms(n),
    }
}

pub(super) fn rows(report: &RouteReport, write: &dyn Fn(IpAddr) -> String, names: &Names, lang: &str) -> Vec<RouteRow> {
    let waiting = |hop: &&RouteHop| hop.received + hop.lost == 0;
    let count = report.hops.len() - report.hops.iter().rev().take_while(waiting).count();
    let mut rows = Vec::with_capacity(count + 1);
    let silent = |from: u8, to: u8| RouteRow {
        hop: if from == to { from.to_string() } else { format!("{from}–{to}") },
        address: text("route-no-answer", lang),
        silent: true,
        ..RouteRow::default()
    };
    let mut quiet = None;
    for hop in &report.hops[..count] {
        if hop.received == 0 {
            quiet.get_or_insert(hop.ttl);
            continue;
        }
        if let Some(from) = quiet.take() {
            rows.push(silent(from, hop.ttl - 1));
        }
        let end = report.end.arrived() && usize::from(hop.ttl) == count;
        let answers = |(ip, n): &(IpAddr, u32)| {
            Text::new("route-answers")
                .arg("address", Arg::Str(write(*ip)))
                .arg("n", Arg::Num((*n).into()))
                .render(lang)
        };
        let others = hop.addresses.len().saturating_sub(1);
        rows.push(RouteRow {
            hop: hop.ttl.to_string(),
            address: hop.addresses.first().map(|(ip, _)| write(*ip)).unwrap_or_default(),
            others: others as u8,
            addresses: if others > 0 {
                hop.addresses.iter().map(answers).collect::<Vec<_>>().join("\n")
            } else {
                String::new()
            },
            network: hop.addresses.first().map(|(ip, _)| names.of(*ip, lang)).unwrap_or_default(),
            end,
            silent: false,
            loss: format!("{}%", loss(hop)),
            loss_warning: end && hop.lost > 0,
            lossless: hop.lost == 0,
            average: tenths(hop.average, lang),
            min: tenths(hop.min, lang),
            max: tenths(hop.max, lang),
            jitter: tenths(hop.jitter, lang),
        });
    }
    let last = if report.end == RouteEnd::Silent { FARTHEST } else { count as u8 };
    let from = quiet.unwrap_or(count as u8 + 1);
    if from <= last {
        rows.push(silent(from, last));
    }
    rows
}

impl Open {
    pub(super) fn ends(&self, side: RouteSide) -> (&RoutePlace, &RoutePlace) {
        match side {
            RouteSide::Out => (&self.start, &self.end),
            RouteSide::Back => (&self.end, &self.start),
        }
    }

    fn again(&self) -> Option<RouteAction> {
        self.round.left().then_some(RouteAction::Retry)
    }

    fn status(&self, lang: &str) -> String {
        let running = self.running();
        let time = if running { Some(self.round.elapsed()) } else { self.round.ended };
        let Some(time) = time else { return String::new() };
        let spelled = if time == LIMIT { remaining_in } else { duration_in };
        let id = if running { "route-running" } else { "route-stopped" };
        about(id, "time", spelled(time.as_secs(), lang), lang)
    }
}

impl Inner {
    pub(super) fn view(&self, open: &Open, lang: &str) -> RouteSnapshot {
        let (starts, ends) = self.choices(open, lang);
        let missing = self.missing(open, lang);
        let plain = |ip: IpAddr| ip.to_string();
        let mut tables = open.runs.each_ref().map(|run| {
            let report = run.as_ref().and_then(|run| run.report.as_ref());
            report.map(|report| rows(report, &plain, &open.names, lang)).unwrap_or_default()
        });
        let can_copy = tables.iter().any(|rows| !rows.is_empty());
        let hint = if open.invalid_port() {
            Some(RouteHint {
                text: text("editor-port-invalid", lang),
                warning: true,
                action: None,
            })
        } else {
            self.hint(open, open.selected, lang).filter(|_| missing.is_none())
        };
        RouteSnapshot {
            starts,
            ends,
            start: open.start.clone(),
            end: open.end.clone(),
            can_swap: !matches!(open.end, RoutePlace::Address { .. }),
            tcp: open.tcp,
            port: open.port.clone(),
            port_valid: open.port().is_some(),
            running: open.running(),
            can_restart: !open.running() && self.plan(open, RouteSide::Out).is_ok(),
            can_copy,
            status_text: open.status(lang),
            cards: if missing.is_some() {
                Vec::new()
            } else {
                let card = |side| {
                    let card = self.card(open, side, &plain, lang);
                    let (installing, failure) = self.installation(open, side, card.action, lang);
                    RouteCard { installing, failure, ..card }
                };
                SIDES.map(card).into()
            },
            hint,
            missing,
            selected: open.selected,
            rows: std::mem::take(&mut tables[open.selected as usize]),
            networks: self.networks(open, lang),
            copy_note: (can_copy && !open.round.told).then(|| text("route-copy-note", lang)),
        }
    }

    fn choices(&self, open: &Open, lang: &str) -> (Vec<RouteChoice>, Vec<RouteChoice>) {
        let (mut starts, mut ends) = (Vec::new(), Vec::new());
        for (id, name, connected) in self.hosts.names() {
            let choice = RouteChoice {
                place: RoutePlace::Host { connection: id.to_string() },
                name,
                connected: Some(connected),
            };
            if open.start == choice.place || matches!(self.ready(id), Ok(_) | Err(Reason::Pending | Reason::ProbeFailed)) {
                starts.push(choice.clone());
            }
            ends.push(choice);
        }
        for (list, current) in [(&mut starts, &open.start), (&mut ends, &open.end)] {
            if current.host().is_some() && list.iter().all(|choice| choice.place != *current) {
                list.insert(
                    0,
                    RouteChoice {
                        place: current.clone(),
                        name: self.label(open, current, lang),
                        connected: Some(false),
                    },
                );
            }
            list.insert(
                0,
                RouteChoice {
                    place: RoutePlace::Local,
                    name: self.label(open, &RoutePlace::Local, lang),
                    connected: None,
                },
            );
        }
        (starts, ends)
    }

    pub(super) fn name(&self, open: &Open, id: Uuid) -> String {
        self.hosts.known(id).or_else(|| open.hosts.get(&id).cloned()).unwrap_or_default()
    }

    fn label(&self, open: &Open, place: &RoutePlace, lang: &str) -> String {
        match place {
            RoutePlace::Local => text("session-local", lang),
            RoutePlace::Host { .. } => place.host().map(|id| self.name(open, id)).unwrap_or_default(),
            RoutePlace::Address { text } => text.clone(),
        }
    }

    fn written(&self, open: &Open, place: &RoutePlace, write: &dyn Fn(IpAddr) -> String, lang: &str) -> String {
        let label = self.label(open, place, lang);
        label.parse().map_or(label, write)
    }

    fn missing(&self, open: &Open, lang: &str) -> Option<RouteMissing> {
        if open.runs.iter().any(Option::is_some) {
            return None;
        }
        let host = open.start.host()?;
        let reason = self.ready(host).err()?;
        let (id, action) = match reason {
            Reason::Offline => ("route-offline", None),
            _ => without_agent(reason, open.again())?,
        };
        let (installing, failure) = self.installation(open, RouteSide::Out, action, lang);
        Some(RouteMissing {
            title: about(id, "host", self.name(open, host), lang),
            text: text("route-missing", lang),
            action,
            installing,
            failure,
        })
    }

    fn installation(&self, open: &Open, side: RouteSide, action: Option<RouteAction>, lang: &str) -> (bool, Option<String>) {
        let Some(id) = open.ends(side).0.host() else { return (false, None) };
        open.installs.state(&self.monitor, id, action, lang)
    }

    fn card(&self, open: &Open, side: RouteSide, write: &dyn Fn(IpAddr) -> String, lang: &str) -> RouteCard {
        let (from, to) = open.ends(side);
        let host = |place| self.written(open, place, write, lang);
        let mut card = RouteCard {
            side,
            method: String::new(),
            text: String::new(),
            loss: None,
            error: false,
            value: String::new(),
            busy: false,
            action: None,
            installing: false,
            failure: None,
        };
        let Some(run) = &open.runs[side as usize] else {
            (card.text, card.action) = match self.plan(open, side).err() {
                Some(Reason::Offline) => (about("route-back-offline", "host", host(from), lang), None),
                Some(Reason::NotHost) => (text("route-not-host", lang), None),
                Some(Reason::Same) if side == RouteSide::Out => (text("route-same", lang), None),
                Some(reason) => without_agent(reason, open.again()).map_or_else(Default::default, |(id, action)| (about(id, "host", host(from), lang), action)),
                None => (format!("{} → {}", host(from), host(to)), None),
            };
            return card;
        };
        let target = match &run.report {
            Some(report) => write(report.target),
            None if run.target.is_empty() => host(to),
            None => run.target.parse().map_or_else(|_| run.target.clone(), write),
        };
        card.method = method(run.method);
        card.busy = run.phase == Phase::Running;
        let mut parts = vec![format!("{} → {target}", host(from))];
        if let Some((report, end)) = run.report.as_ref().and_then(|report| Some((report, report.hops.last()?)))
            && report.end != RouteEnd::Searching
        {
            card.busy = false;
            if report.end.arrived() {
                parts.push(Text::new("route-hops").arg("n", Arg::Num(end.ttl.into())).render(lang));
                let lost = Text::new("route-loss").arg("loss", Arg::Num(loss(end) as i64)).render(lang);
                if report.end == RouteEnd::Refused {
                    parts.push(text("route-port-closed", lang));
                } else if end.lost == 0 {
                    parts.push(lost.clone());
                }
                card.loss = (end.lost > 0).then_some(lost);
                card.value = end.average.map_or_else(|| NO_VALUE.into(), |us| whole(us, lang));
            } else {
                let silent = report.end == RouteEnd::Silent && run.method == RouteMethod::Icmp;
                parts.push(text(if silent { "route-end-silent" } else { "route-end-missed" }, lang));
                card.value = NO_VALUE.into();
            }
        }
        card.text = parts.join(" · ");
        let again = open.again();
        let (problem, action) = match run.phase {
            Phase::Running | Phase::Stopped | Phase::Over => return card,
            Phase::Lost => {
                let kept = !card.value.is_empty();
                card.loss = None;
                card.text = about(if kept { "route-lost-kept" } else { "route-lost" }, "host", host(from), lang);
                card.action = again.filter(|_| from.host().is_some_and(|id| matches!(self.ready(id), Ok(_) | Err(Reason::ProbeFailed))));
                return card;
            }
            Phase::NoAddress => {
                card.text = text("route-no-address", lang);
                return card;
            }
            Phase::Outdated => {
                card.text = about("route-needs-update", "host", host(from), lang);
                card.action = Some(RouteAction::UpdateAgent);
                return card;
            }
            Phase::Busy => (text("route-busy", lang), again),
            Phase::Failed(fault) => {
                let icmp = run.method == RouteMethod::Icmp;
                let other = icmp && *to != RoutePlace::Local;
                let id = if fault == RouteFault::Denied && icmp && !other {
                    "route-fault-denied"
                } else {
                    fault_id(fault, run.method)
                };
                let action = if other && fault == RouteFault::Denied {
                    Some(RouteAction::UseTcp)
                } else {
                    again
                };
                (about(id, "target", target, lang), action)
            }
        };
        RouteCard {
            text: problem,
            loss: None,
            error: true,
            value: String::new(),
            action,
            ..card
        }
    }

    pub(super) fn copy(&self, open: &Open, lang: &str) -> String {
        let here = text("session-local", lang);
        let write = |ip: IpAddr| {
            if open.round.own.contains(&ip.to_canonical()) {
                here.clone()
            } else {
                ip.to_string()
            }
        };
        let place = |place| self.written(open, place, &write, lang);
        let way = if open.tcp { "TCP" } else { "ICMP" };
        let time = date_time((monitor::now() / 1000) as i64, &zone::system());
        let mut out = format!("{} → {} · {way} · {time}\n", place(&open.start), place(&open.end));
        for side in SIDES {
            let Some(report) = open.runs[side as usize].as_ref().and_then(|run| run.report.as_ref()) else {
                continue;
            };
            let card = self.card(open, side, &write, lang);
            let name = text(if side == RouteSide::Out { "route-out" } else { "route-back" }, lang);
            let parts = [Some(name), Some(card.method), Some(card.text), card.loss, Some(card.value)];
            let head: Vec<_> = parts.into_iter().flatten().filter(|part| !part.is_empty()).collect();
            out.push_str(&format!("\n{}\n{}", head.join(" · "), table(rows(report, &write, &open.names, lang), lang)));
        }
        out
    }
}

pub(crate) fn fault_id(fault: RouteFault, method: RouteMethod) -> &'static str {
    match (fault, method) {
        (RouteFault::Resolve, _) => "route-fault-resolve",
        (RouteFault::Address, _) => "route-fault-address",
        (RouteFault::Network, _) => "route-fault-network",
        (RouteFault::Denied, RouteMethod::Icmp) => "route-fault-denied-icmp",
        (RouteFault::Denied, RouteMethod::Tcp { .. }) => "route-fault-denied-tcp",
    }
}

pub(crate) fn without_agent(reason: Reason, again: Option<RouteAction>) -> Option<(&'static str, Option<RouteAction>)> {
    match reason {
        Reason::NeedsAgent => Some(("route-needs-agent", Some(RouteAction::InstallAgent))),
        Reason::NeedsUpdate => Some(("route-needs-update", Some(RouteAction::UpdateAgent))),
        Reason::Unsupported => Some(("route-unsupported", None)),
        Reason::Pending => Some(("route-agent-pending", None)),
        Reason::ProbeFailed => Some(("route-agent-pending", again)),
        Reason::Offline | Reason::NotHost | Reason::Same | Reason::Incomplete | Reason::Start => None,
    }
}

fn table(rows: Vec<RouteRow>, lang: &str) -> String {
    let head = [
        "route-column-hop",
        "route-column-address",
        "route-column-loss",
        "route-column-average",
        "route-column-min",
        "route-column-max",
        "route-column-jitter",
        "route-column-network",
    ]
    .map(|id| tf_in(lang, id, &[]));
    let mut lines = vec![head];
    for row in rows {
        let address = if row.others > 0 {
            format!("{} +{}", row.address, row.others)
        } else {
            row.address
        };
        lines.push([row.hop, address, row.loss, row.average, row.min, row.max, row.jitter, row.network]);
    }
    let width = |column: usize| lines.iter().map(|line| line[column].width()).max().unwrap_or_default();
    let widths: [usize; 8] = std::array::from_fn(width);
    let mut out = String::new();
    for line in &lines {
        let mut text = String::new();
        for (i, cell) in line.iter().enumerate() {
            let pad = " ".repeat(widths[i] - cell.width());
            if matches!(i, 0 | 1 | 7) {
                text.push_str(&format!("{cell}{pad}  "));
            } else {
                text.push_str(&format!("{pad}{cell}  "));
            }
        }
        out.push_str(text.trim_end());
        out.push('\n');
    }
    out
}
