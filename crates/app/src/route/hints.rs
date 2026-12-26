//! One explanation of the numbers, the most important one that holds. The order is the priority.
//!
//! A proxy in the local network answers for a public address within a few hops and no public router before
//! it. A device in the same network has a private address, so it never looks like that.
//! shortcut: a computer that has a public address itself sees a neighbour with one the same way, and gets the
//! hint about the proxy; compare the networks of both when that is reported.
//!
//! Loss starts at a hop only if every hop behind it that answers loses too. Loss at a router alone is its
//! limit on answers. Both wait for enough shots at the end.

use super::{Inner, Open, RouteAction, RouteHint, RoutePlace, RouteSide};
use crate::i18n::{Arg, Text};
use crate::monitor::LOCAL;
use rokan_core::collect::route::{FARTHEST, RouteEnd, RouteHop, RouteMethod, RouteReport};
use std::net::IpAddr;

const ENOUGH: u32 = 10;
const ROUNDS: u32 = 3;
const NEAR: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reach {
    Lan,
    Carrier,
    Placeholder,
    Special,
    Public,
}

pub(crate) fn reach(ip: IpAddr) -> Reach {
    match ip {
        IpAddr::V4(v4) => match v4.octets() {
            [100, 64..=127, ..] => Reach::Carrier,
            [198, 18 | 19, ..] => Reach::Placeholder,
            _ if v4.is_private() => Reach::Lan,
            _ if v4.is_loopback() || v4.is_link_local() || v4.is_multicast() || v4.is_unspecified() => Reach::Special,
            _ => Reach::Public,
        },
        IpAddr::V6(v6) if v6.is_unique_local() => Reach::Lan,
        IpAddr::V6(v6) if v6.is_loopback() || v6.is_unicast_link_local() || v6.is_multicast() || v6.is_unspecified() => Reach::Special,
        IpAddr::V6(_) => Reach::Public,
    }
}

fn shots(hop: &RouteHop) -> u32 {
    hop.received + hop.lost
}

fn intercepted(report: &RouteReport) -> bool {
    let public = |hop: &RouteHop| hop.addresses.iter().any(|(ip, _)| reach(*ip) == Reach::Public);
    let (count, before) = (report.hops.len(), report.hops.split_last().map_or(&[][..], |(_, before)| before));
    report.end.arrived() && reach(report.target) == Reach::Public && count <= NEAR && !before.iter().any(public)
}

fn loss_begins(report: &RouteReport) -> Option<u8> {
    let answering = report.hops.iter().rev().filter(|hop| hop.received > 0);
    answering.take_while(|hop| hop.lost > 0).last().map(|hop| hop.ttl)
}

fn limited(report: &RouteReport) -> Option<u8> {
    let losing = report.hops.iter().filter(|hop| hop.received > 0 && hop.lost > 0);
    let share = |hop: &&RouteHop| u64::from(hop.lost) * 1_000_000 / u64::from(shots(hop));
    losing.max_by_key(share).map(|hop| hop.ttl)
}

impl Inner {
    pub(super) fn hint(&self, open: &Open, side: RouteSide, lang: &str) -> Option<RouteHint> {
        let (from, to) = open.ends(side);
        let run = open.runs[side as usize].as_ref();
        let report = run.and_then(|run| run.report.as_ref());
        let text = |id| Text::new(id);
        let named = |id: &'static str, host| Text::new(id).arg("host", Arg::Str(self.name(open, host)));
        let at = |id: &'static str, hop: u8| Text::new(id).arg("hop", Arg::Num(hop.into()));
        let show = |text: Text, warning| {
            let text = text.render(lang);
            Some(RouteHint { text, warning, action: None })
        };
        if *from == RoutePlace::Local
            && let (Some(run), Some(report)) = (run, report)
        {
            if reach(report.target) == Reach::Placeholder && run.target.parse::<IpAddr>().is_err() {
                return show(text("route-hint-placeholder").arg("address", Arg::Str(report.target.to_string())), true);
            }
            if intercepted(report) {
                return show(text("route-hint-intercepted"), true);
            }
        }
        if let Some(jump) = open.start.host().filter(|_| open.moved) {
            return show(named("route-hint-jump-start", jump), false);
        }
        let far = if *from == RoutePlace::Local { to.host() } else { from.host() };
        let jump = far.and_then(|id| self.last_jump(id));
        let detour = far.is_some_and(|id| !self.direct(id));
        if let Some(jump) = jump.filter(|_| *from == RoutePlace::Local) {
            return show(named("route-hint-jump-direct", jump), false);
        }
        for place in [&open.start, &open.end] {
            match place {
                RoutePlace::Local if self.core.bench.running(LOCAL) => return show(text("route-hint-bench-local"), true),
                RoutePlace::Host { .. } if place.host().is_some_and(|id| self.core.bench.running(id)) => {
                    return show(named("route-hint-bench", place.host()?), true);
                }
                _ => {}
            }
        }
        if detour && *from == RoutePlace::Local {
            return show(text("route-hint-proxy"), false);
        }
        let run = run?;
        if detour && *to == RoutePlace::Local && !run.target.is_empty() {
            let text = match jump {
                Some(jump) => named("route-hint-end-jump", jump),
                None => text("route-hint-end-proxy"),
            };
            let side = if side == RouteSide::Back { "back" } else { "out" };
            return show(text.arg("side", Arg::Str(side.into())), false);
        }
        let report = report?;
        let end = report.hops.last()?;
        let last = report.hops.iter().rfind(|hop| hop.received > 0).map(|hop| hop.ttl);
        match report.end {
            RouteEnd::Silent if last == Some(FARTHEST) => show(at("route-hint-far", FARTHEST), false),
            RouteEnd::Silent if run.method == RouteMethod::Icmp => {
                let tcp = (*to != RoutePlace::Local).then_some(RouteAction::UseTcp);
                let waited = report.hops.iter().map(shots).max() >= Some(ROUNDS);
                let hint = show(text("route-hint-silent"), false).filter(|_| waited)?;
                Some(RouteHint { action: tcp, ..hint })
            }
            RouteEnd::Silent => match last {
                Some(last) => show(at("route-hint-cut", last), false),
                None => show(text("route-hint-cut-all"), false),
            },
            RouteEnd::Blocked => show(at("route-hint-blocked", end.ttl), false),
            RouteEnd::Reached | RouteEnd::Refused if shots(end) >= ENOUGH => {
                if end.lost > 0 {
                    show(at("route-hint-loss", loss_begins(report)?), true)
                } else {
                    show(at("route-hint-limited", limited(report)?), false)
                }
            }
            _ => None,
        }
    }
}
