//! What is shown of the points, in the language of the moment.
//!
//! A chart has at most 360 parts of equal length. The last one holds the last complete minute, which counts as
//! complete `LATE` seconds after its end, or a gap would stand there until the agent has written it. Delays and
//! jitter are weighted by the replies, a part without a point is a gap, and one without a reply has only a loss.
//!
//! Of a host that is lost no value is shown, it would be old.
//!
//! The axis ends at the lowest step that holds the highest delay. When that is above five times what 99 of 100
//! averages stay under, the axis follows those instead and the drawing is cut there; the texts name what was measured.
//!
//! The name of a target is that of the saved host, its label, or its address. By TCP a host and an address have the
//! port, as a host can be several targets.

use super::poll::Link;
use super::{
    Inner, LatencyAxis, LatencyChart, LatencyColumns, LatencyDetail, LatencyDot, LatencyFact, LatencyLine, LatencyMissing, LatencyPanel, LatencyRange,
    LatencyRangeChoice, LatencyReading, LatencySource, LatencySourceTarget, LatencyTone, LatencyValue, State, same_address,
};
use crate::format::{day_time_in, decimal, lost_share, short_date_time_in};
use crate::i18n::{Arg, Text};
use crate::monitor;
use crate::route::{Reason, RouteAction, RouteEntry, fault_id, without_agent};
use rokan_core::collect::latency::{LATENCY_TARGETS, LatencyPoint, LatencyRow, LatencyTarget};
use rokan_core::collect::route::RouteMethod;
use rokan_core::zone;
use uuid::Uuid;

const STEPS: [u32; 13] = [1, 2, 5, 10, 20, 50, 100, 150, 200, 300, 500, 1000, 2000];
const LATE: u64 = 5;
const NO_VALUE: &str = "—";
const RANGES: [(LatencyRange, &str); 4] = [
    (LatencyRange::Hour, "latency-range-hour"),
    (LatencyRange::Day, "latency-range-day"),
    (LatencyRange::Week, "latency-range-week"),
    (LatencyRange::Quarter, "latency-range-quarter"),
];

pub(super) type Shown = (Uuid, u32, LatencyRange);

pub(super) fn text(id: &'static str, lang: &str) -> String {
    Text::new(id).render(lang)
}

pub(super) fn about(id: &'static str, name: &'static str, value: String, lang: &str) -> String {
    Text::new(id).arg(name, Arg::Str(value)).render(lang)
}

pub(super) fn value(text: String, tone: LatencyTone) -> LatencyValue {
    LatencyValue { text, tone }
}

fn ms(number: String, lang: &str) -> String {
    about("monitor-latency", "ms", number, lang)
}

pub(super) fn unit(lang: &str) -> String {
    ms(String::new(), lang).trim().into()
}

pub(crate) fn delay_text(micros: u32, lang: &str) -> String {
    match (micros.saturating_add(50) / 100, micros.saturating_add(500) / 1000) {
        (0, _) => format!("<{}", ms(decimal("0.1".into(), lang), lang)),
        (tenths @ ..100, _) => ms(decimal(format!("{}.{}", tenths / 10, tenths % 10), lang), lang),
        (_, whole) => ms(whole.to_string(), lang),
    }
}

pub(super) fn loss_text(received: u64, lost: u64, lang: &str) -> String {
    match lost_share(received, lost, 1000) {
        0 => "0%".into(),
        tenths @ ..100 => decimal(format!("{}.{}%", tenths / 10, tenths % 10), lang),
        _ => format!("{}%", lost_share(received, lost, 100)),
    }
}

fn step(micros: u32) -> u32 {
    STEPS.into_iter().find(|step| micros <= step * 1000).unwrap_or(STEPS[STEPS.len() - 1])
}

fn ticks(top: u32, lang: &str) -> [String; 2] {
    let half = if top.is_multiple_of(2) {
        (top / 2).to_string()
    } else {
        decimal(format!("{}.5", top / 2), lang)
    };
    [top.to_string(), half].map(|number| ms(number, lang))
}

pub(super) fn axis(peak: u32, lang: &str) -> LatencyAxis {
    let top = step(peak.saturating_mul(1000));
    LatencyAxis {
        top,
        ticks: ticks(top, lang).into(),
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct Sum {
    points: u32,
    pub(super) received: u64,
    pub(super) lost: u64,
    min: u32,
    max: u32,
    delays: u64,
    jitter: u64,
}

impl Sum {
    fn add(&mut self, point: &LatencyPoint) {
        self.points += 1;
        self.lost += u64::from(point.lost);
        if point.received == 0 {
            return;
        }
        let replies = u64::from(point.received);
        self.min = if self.received == 0 { point.min } else { self.min.min(point.min) };
        self.max = self.max.max(point.max);
        self.received += replies;
        self.delays += u64::from(point.average) * replies;
        self.jitter += u64::from(point.jitter) * replies;
    }

    pub(super) fn of(points: &[LatencyPoint]) -> Self {
        let mut sum = Self::default();
        points.iter().for_each(|point| sum.add(point));
        sum
    }

    fn mean(&self, sum: u64) -> Option<u32> {
        (sum + self.received / 2).checked_div(self.received).map(|mean| mean as u32)
    }

    pub(super) fn average(&self) -> Option<u32> {
        self.mean(self.delays)
    }

    pub(super) fn loss(&self, alarm: bool, lang: &str) -> LatencyValue {
        let tone = match self.lost {
            0 => LatencyTone::Plain,
            _ if alarm => LatencyTone::Alert,
            _ => LatencyTone::Warning,
        };
        value(loss_text(self.received, self.lost, lang), tone)
    }

    pub(super) fn facts(&self, lowest: bool, alarm: bool, lang: &str) -> Vec<LatencyFact> {
        let reply = |micros: u32| (self.received > 0).then_some(micros);
        let delay = |micros: Option<u32>| value(micros.map_or_else(|| NO_VALUE.into(), |us| delay_text(us, lang)), LatencyTone::Plain);
        let mut facts = vec![
            ("latency-average", delay(self.average())),
            ("latency-min", delay(reply(self.min))),
            ("latency-max", delay(reply(self.max))),
            ("latency-jitter", delay(self.mean(self.jitter))),
        ];
        if !lowest {
            facts.remove(1);
        }
        let loss = if self.points == 0 {
            value(NO_VALUE.into(), LatencyTone::Plain)
        } else {
            self.loss(alarm, lang)
        };
        facts.push(("latency-loss", loss));
        facts.into_iter().map(|(id, value)| LatencyFact { label: text(id, lang), value }).collect()
    }
}

fn parts(range: LatencyRange) -> (u64, u64) {
    match range {
        LatencyRange::Hour => (60, 60),
        LatencyRange::Day => (300, 288),
        LatencyRange::Week => (1800, 336),
        LatencyRange::Quarter => (21_600, 360),
    }
}

pub(super) struct Series {
    start: u64,
    step: u64,
    sums: Vec<Sum>,
}

impl Series {
    pub(super) fn new(points: &[LatencyPoint], now: u64, range: LatencyRange) -> Self {
        let (step, count) = parts(range);
        let end = (now.saturating_sub(LATE) / 60 * 60).div_ceil(step) * step;
        let start = end.saturating_sub(step * count);
        let mut sums = vec![Sum::default(); count as usize];
        for point in points {
            if let Some(sum) = point.at.checked_sub(start).and_then(|at| sums.get_mut((at / step) as usize)) {
                sum.add(point);
            }
        }
        Self { start, step, sums }
    }

    pub(super) fn total(&self) -> Sum {
        self.sums.iter().filter(|sum| sum.points > 0).fold(Sum::default(), |mut total, sum| {
            total.points += sum.points;
            total.min = if total.received == 0 || (sum.received > 0 && sum.min < total.min) {
                sum.min
            } else {
                total.min
            };
            total.max = total.max.max(sum.max);
            total.received += sum.received;
            total.lost += sum.lost;
            total.delays += sum.delays;
            total.jitter += sum.jitter;
            total
        })
    }

    pub(super) fn top(&self) -> u32 {
        let mut averages: Vec<u32> = self.sums.iter().filter_map(Sum::average).collect();
        averages.sort_unstable();
        let usual = averages.get((averages.len() * 99).div_ceil(100).saturating_sub(1)).copied().unwrap_or(0);
        let highest = self.sums.iter().map(|sum| sum.max).max().unwrap_or(0);
        let shown = if u64::from(highest) > u64::from(usual) * 5 { usual } else { highest };
        step(shown)
    }

    pub(super) fn spark(&self) -> Vec<Option<f32>> {
        let top = self.top() as f32 * 1000.0;
        self.sums.iter().map(|sum| sum.average().map(|us| (us as f32 / top).min(1.0))).collect()
    }

    fn local(&self, part: usize, offset: i64) -> i64 {
        (self.start + self.step * part as u64) as i64 + offset
    }

    pub(super) fn chart(&self, offset: i64, lang: &str) -> LatencyChart {
        let top = self.top();
        let drawn = |micros: u32| (micros as f32 / 1000.0).min(top as f32);
        let [top_text, half_text] = ticks(top, lang);
        let dot = |(part, sum): (usize, &Sum)| LatencyDot {
            at: self.local(part, offset),
            gap: sum.points == 0,
            min: drawn(sum.min),
            average: sum.average().map(drawn),
            max: drawn(sum.max),
            loss: sum.lost as f32 / (sum.received + sum.lost).max(1) as f32,
        };
        LatencyChart {
            start: self.local(0, offset),
            end: self.local(self.sums.len(), offset),
            step: self.step as u32,
            points: self.sums.iter().enumerate().map(dot).collect(),
            top: top as f32,
            top_text,
            half_text,
        }
    }
}

impl Link {
    pub(super) fn rows(&self) -> &[LatencyRow] {
        self.state.as_ref().map_or(&[], |state| &state.rows)
    }

    pub(super) fn row(&self, id: u32) -> Option<&LatencyRow> {
        self.rows().iter().find(|row| row.target.id == id)
    }

    fn now(&self) -> u64 {
        self.state.as_ref().map_or(0, |state| state.now)
    }

    pub(super) fn hour(&self, row: &LatencyRow) -> Series {
        let points = if self.lost { &[] } else { &row.recent[..] };
        Series::new(points, self.now(), LatencyRange::Hour)
    }

    pub(super) fn silent(&self, row: &LatencyRow) -> bool {
        !self.lost && row.last.is_none() && row.fault.is_none() && row.recent.last().is_some_and(|point| point.received == 0)
    }
}

impl Inner {
    pub(super) fn target_name(&self, target: &LatencyTarget) -> String {
        let host = target.host.as_ref().and_then(|id| Uuid::parse_str(id).ok());
        let saved = host.and_then(|id| self.hosts.known(id));
        if let (None, Some(label)) = (&saved, &target.label) {
            return label.clone();
        }
        let name = saved.unwrap_or_else(|| target.address.clone());
        match target.method {
            RouteMethod::Icmp => name,
            RouteMethod::Tcp { port } if name.contains(':') => format!("[{name}]:{port}"),
            RouteMethod::Tcp { port } => format!("{name}:{port}"),
        }
    }

    pub(super) fn panel(&self, state: &State, host: Uuid, lang: &str) -> LatencyPanel {
        let link = state.links.get(&host);
        let missing = self.missing(link, host, lang);
        let rows = link.filter(|_| missing.is_none()).map_or(&[][..], Link::rows);
        let known = missing.is_none() && link.is_some_and(|link| link.state.is_some());
        let full = rows.len() >= LATENCY_TARGETS;
        LatencyPanel {
            count: rows.len() as u32,
            loading: missing.is_none() && !known,
            missing,
            empty: (known && rows.is_empty()).then(|| text("latency-empty", lang)),
            add: text("latency-add", lang),
            error: link.and_then(|link| link.error.clone()),
            can_add: known && !full,
            add_hint: full.then(|| Text::new("latency-full").arg("max", Arg::Num(LATENCY_TARGETS as i64)).render(lang)),
            columns: LatencyColumns {
                target: text("latency-target", lang),
                hour: text("latency-last-hour", lang),
                loss: text("latency-loss", lang),
                delay: text("latency-delay", lang),
            },
            expanded: state
                .open
                .get(&host)
                .filter(|_| !rows.is_empty())
                .and_then(|&(id, range)| self.detail(state, (host, id, range), lang)),
            rows: link.map_or_else(Vec::new, |link| rows.iter().map(|row| self.line(state, host, link, row, lang)).collect()),
        }
    }

    pub(super) fn missing(&self, link: Option<&Link>, host: Uuid, lang: &str) -> Option<LatencyMissing> {
        let reason = match link {
            None => Reason::Offline,
            Some(link) if link.refused.is_some() && link.agent.0.is_ok() => Reason::NeedsUpdate,
            Some(link) => match link.agent.0 {
                Err(Reason::Pending) => return None,
                Err(Reason::ProbeFailed) if link.state.is_some() && !link.lost => return None,
                Err(reason) => reason,
                Ok(_) => {
                    let failure = link.failure.filter(|_| link.state.is_none() || link.lost)?;
                    return Some(LatencyMissing {
                        text: text(failure, lang),
                        action: Some(RouteAction::Retry),
                        installing: false,
                        failure: None,
                    });
                }
            },
        };
        let (id, action) = without_agent(reason, Some(RouteAction::Retry)).unwrap_or(("route-offline", None));
        let (installing, failure) = self.installs.state(&self.monitor, host, action, lang);
        Some(LatencyMissing {
            text: match reason {
                Reason::NeedsAgent => text("latency-needs-agent", lang),
                Reason::NeedsUpdate => text("latency-needs-update", lang),
                _ => about(id, "host", self.hosts.name(host), lang),
            },
            action,
            installing,
            failure,
        })
    }

    fn line(&self, state: &State, host: Uuid, link: &Link, row: &LatencyRow, lang: &str) -> LatencyLine {
        let hour = link.hour(row);
        let total = hour.total();
        let alarm = |delay| state.alerts.on(host, row.target.id, delay);
        let tone = if alarm(true) { LatencyTone::Alert } else { LatencyTone::Plain };
        LatencyLine {
            id: row.target.id,
            name: self.target_name(&row.target),
            spark: hour.spark(),
            loss: (total.lost > 0).then(|| total.loss(alarm(false), lang)),
            delay: match row.last.filter(|_| row.fault.is_none() && !link.lost) {
                Some(last) => value(delay_text(last, lang), tone),
                None if link.silent(row) => value(text("route-no-answer", lang), LatencyTone::Alert),
                None => value(NO_VALUE.into(), LatencyTone::Muted),
            },
        }
    }

    pub(super) fn source(&self, state: &State, host: Uuid, lang: &str) -> LatencySource {
        let link = state.links.get(&host);
        let chosen = self
            .core
            .settings
            .latency_source(host)
            .and_then(|id| link.and_then(|link| Some((link, link.row(id)?))));
        let line = chosen.map(|(link, row)| self.line(state, host, link, row, lang));
        LatencySource {
            id: line.as_ref().map(|line| line.id),
            name: line.as_ref().map_or_else(|| text("session-local", lang), |line| line.name.clone()),
            loss: line.as_ref().and_then(|line| line.loss.clone()).map(|loss| LatencyValue {
                text: about("latency-matrix-loss", "value", loss.text, lang),
                ..loss
            }),
            delay: line.map(|line| line.delay),
            chart: chosen.map(|(link, row)| link.hour(row).chart(link.offset, lang)),
            local: text("latency-source-local", lang),
            heading: text("latency-source-targets", lang),
            targets: link
                .map_or(&[][..], Link::rows)
                .iter()
                .map(|row| LatencySourceTarget {
                    id: row.target.id,
                    name: self.target_name(&row.target),
                })
                .collect(),
        }
    }

    fn series(&self, state: &State, (host, id, range): Shown) -> Option<(Series, i64, bool)> {
        let link = state.links.get(&host)?;
        let row = link.row(id)?;
        if range == LatencyRange::Hour {
            return Some((link.hour(row), link.offset, true));
        }
        let history = state
            .histories
            .get(&(host, id, range == LatencyRange::Quarter))
            .filter(|history| history.loaded);
        let (points, now) = history.map_or((&[][..], link.now()), |history| (&history.points, history.now));
        Some((Series::new(points, now, range), link.offset, history.is_some()))
    }

    pub(super) fn detail(&self, state: &State, shown: Shown, lang: &str) -> Option<LatencyDetail> {
        let (host, id, range) = shown;
        let target = &state.links.get(&host)?.row(id)?.target;
        let own = |id: &String| {
            let id = Uuid::parse_str(id).ok()?;
            self.hosts.profile(id, |profile| same_address(&profile.host, &target.address))
        };
        let fault = state.links.get(&host)?.row(id)?.fault;
        let (series, offset, loaded) = self.series(state, shown)?;
        let history = state.histories.get(&(host, id, range == LatencyRange::Quarter));
        let failure = history.filter(|_| !loaded).and_then(|history| history.failure);
        Some(LatencyDetail {
            id,
            range,
            ranges: RANGES.map(|(range, id)| LatencyRangeChoice { range, text: text(id, lang) }).into(),
            chart: series.chart(offset, lang),
            note: fault
                .map(|fault| about(fault_id(fault, target.method), "target", target.address.clone(), lang))
                .or_else(|| failure.map(|key| text(key, lang)))
                .or_else(|| self.moved(target, lang)),
            note_alert: fault.is_some(),
            summary: series.total().facts(false, state.alerts.on(host, id, false), lang),
            loading: !loaded && failure.is_none(),
            route: RouteEntry::Target {
                connection: host.to_string(),
                host: target.host.clone().filter(|id| own(id) == Some(true)),
                address: target.address.clone(),
                port: match target.method {
                    RouteMethod::Icmp => None,
                    RouteMethod::Tcp { port } => Some(port),
                },
            },
        })
    }

    fn moved(&self, target: &LatencyTarget, lang: &str) -> Option<String> {
        let host = Uuid::parse_str(target.host.as_ref()?).ok()?;
        let (name, address) = self.hosts.profile(host, |profile| (profile.name.clone(), profile.host.clone()))?;
        (!same_address(&address, &target.address)).then(|| {
            Text::new("latency-moved")
                .arg("name", Arg::Str(name))
                .arg("new", Arg::Str(address))
                .arg("old", Arg::Str(target.address.clone()))
                .render(lang)
        })
    }

    pub(super) fn reading(&self, state: &State, shown: Shown, index: u32, lang: &str) -> Option<LatencyReading> {
        let (series, offset, _) = self.series(state, shown)?;
        let sum = series.sums.get(index as usize).filter(|sum| sum.points > 0)?;
        let (at, now, zone) = (series.local(index as usize, offset), (monitor::now() / 1000) as i64, zone::system());
        Some(LatencyReading {
            time: match shown.2 {
                LatencyRange::Hour | LatencyRange::Day => day_time_in(at, now, &zone, lang, false),
                LatencyRange::Week | LatencyRange::Quarter => short_date_time_in(at, now, &zone, lang),
            },
            facts: sum.facts(true, false, lang),
        })
    }
}
