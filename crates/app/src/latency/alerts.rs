//! Judges the last five complete minutes. An alert begins when their total is above the limit and at least three
//! of them are, so that neither a short outage nor a single spike raises it, and ends when the total is not above.
//! With a gap among them nothing changes. Only the newest minutes count: what went by while Rokan was closed is not
//! told afterwards, and an alert whose newest minute is older than ten ends without a word, like one whose connection
//! is gone, whose target was deleted or measures something else, whose own limit was edited, or that is no longer
//! wanted because monitoring is off.

use super::view::Sum;
use crate::i18n::{Arg, Text};
use rokan_core::collect::latency::{LatencyPoint, LatencyState, LatencyTarget};
use std::collections::BTreeMap;
use uuid::Uuid;

const WINDOW: usize = 5;
const MOST: usize = 3;
const OLD: u64 = 600;
const PREFIX: &str = "latency-";

#[derive(Default)]
pub(super) struct Alerts {
    serial: u64,
    raised: BTreeMap<(Uuid, u32, bool), Alert>,
}

struct Alert {
    serial: u64,
    target: LatencyTarget,
    at: u64,
}

pub(super) struct Crossing {
    pub(super) target: LatencyTarget,
    pub(super) delay: bool,
    pub(super) raised: bool,
}

fn limit(target: &LatencyTarget, delay: bool) -> Option<u32> {
    if delay { target.alert_delay } else { target.alert_loss.map(u32::from) }
}

fn same(a: &LatencyTarget, b: &LatencyTarget, delay: bool) -> bool {
    (a.id, a.method, limit(a, delay)) == (b.id, b.method, limit(b, delay)) && a.address == b.address
}

fn above(points: &[LatencyPoint], delay: bool, limit: u32) -> Option<bool> {
    let sum = Sum::of(points);
    if delay {
        Some(u64::from(sum.average()?) > u64::from(limit) * 1000)
    } else {
        Some(sum.lost * 100 > u64::from(limit) * (sum.received + sum.lost))
    }
}

impl Alerts {
    pub(super) fn judge(&mut self, host: Uuid, state: &LatencyState) -> Vec<Crossing> {
        self.raised.retain(|(at, _, delay), alert| {
            let row = state.rows.iter().find(|row| same(&row.target, &alert.target, *delay));
            if let Some(row) = row.filter(|_| *at == host) {
                alert.target = row.target.clone();
                alert.at = row.recent.last().map_or(alert.at, |point| point.at);
            }
            *at != host || row.is_some()
        });
        let mut crossed = Vec::new();
        for row in &state.rows {
            let Some(minutes) = row.recent.last_chunk::<WINDOW>() else { continue };
            let at = minutes[WINDOW - 1].at;
            if at + OLD < state.now || minutes.windows(2).any(|pair| pair[1].at != pair[0].at + 60) {
                continue;
            }
            let target = &row.target;
            for delay in [false, true] {
                let Some((limit, total)) = limit(target, delay).and_then(|limit| Some((limit, above(minutes, delay, limit)?))) else {
                    continue;
                };
                let key = (host, target.id, delay);
                let most = minutes.chunks(1).filter(|minute| above(minute, delay, limit) == Some(true)).count() >= MOST;
                let raised = total && most && !self.raised.contains_key(&key);
                if raised {
                    self.serial += 1;
                    let alert = Alert {
                        serial: self.serial,
                        target: target.clone(),
                        at,
                    };
                    self.raised.insert(key, alert);
                } else if total || self.raised.remove(&key).is_none() {
                    continue;
                }
                crossed.push(Crossing {
                    target: target.clone(),
                    delay,
                    raised,
                });
            }
        }
        crossed
    }

    pub(super) fn forget(&mut self, host: Uuid) {
        self.raised.retain(|(at, ..), _| *at != host);
    }

    pub(super) fn keep(&mut self, now: impl Fn(Uuid) -> Option<u64>) {
        self.raised.retain(|(host, ..), alert| now(*host).is_some_and(|now| alert.at + OLD >= now));
    }

    pub(super) fn on(&self, host: Uuid, id: u32, delay: bool) -> bool {
        self.raised.contains_key(&(host, id, delay))
    }

    pub(super) fn list(&self, host: impl Fn(Uuid) -> String, name: impl Fn(&LatencyTarget) -> String) -> Vec<(String, u64, Uuid, Text)> {
        let tell = |(&(start, id, delay), alert): (&(Uuid, u32, bool), &Alert)| {
            let (kind, text) = if delay {
                ("delay", "latency-alert-delay")
            } else {
                ("loss", "latency-alert-loss")
            };
            let body = Text::new(text)
                .arg("name", Arg::Str(host(start)))
                .arg("target", Arg::Str(name(&alert.target)))
                .arg("limit", Arg::Num(limit(&alert.target, delay).unwrap_or_default().into()));
            (format!("{PREFIX}{start}-{id}-{kind}"), alert.serial, start, body)
        };
        self.raised.iter().map(tell).collect()
    }
}

pub(super) fn target(alert: &str) -> Option<(Uuid, u32)> {
    let (host, rest) = alert.strip_prefix(PREFIX)?.split_at_checked(36)?;
    let id = rest.strip_prefix('-')?.split('-').next()?;
    Some((host.parse().ok()?, id.parse().ok()?))
}
