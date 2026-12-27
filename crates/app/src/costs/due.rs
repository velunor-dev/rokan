//! When a cost is due, and how far its reminders are.
//!
//! A date entered by the user is a start and the number of periods paid since. Dates are counted
//! from the start in one step, so a monthly payment of January 31 falls on February 28 and then on
//! March 31. Automatic renewal goes on counting without writing; `settle_auto` keeps the count when it
//! is turned off, or the date would jump back.
//!
//! The date of a registry is not counted on. Many registries add a year on the day a domain expires
//! and take it back if the registrar does not pay (RFC 3915). Until the user or the registry
//! confirms the renewal, the date before it holds: `held`, or a year less when Rokan has not seen it.
//! In the redemption period and after it the domain is `lost` whatever the registry's date says, also when the user
//! entered another and when the cost does not recur. It counts as expired even when no date in the past is known; an
//! answer without a date keeps the last.
//!
//! Registry times are compared by their UTC day, because one answer may have a time and the next
//! only a day.
//!
//! Reminders come at the first stage and 7, 1 and 0 days before. Missed stages become one, the
//! closest. With automatic renewal only the first is sent. Without reminders the costs that need
//! action are counted as with 30 days, so their window is `first_stage` with 30.

use super::lookup as domain;
use jiff::Span;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use rokan_core::costs::{CostEntry, CostKind, Cycle, CycleUnit, Due, Expires, Phase, Registry};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Standing {
    pub date: Option<Date>,
    pub days: Option<i64>,
    pub from_registry: bool,
    pub unconfirmed: bool,
    pub lost: bool,
}

impl Standing {
    pub(crate) fn stage(&self, first: u16, auto_renew: bool, sent: Option<Stage>) -> Option<Stage> {
        match self.lost {
            true => (sent != Some(Stage::Overdue)).then_some(Stage::Overdue),
            false => due_stage(self.days?, first, auto_renew, sent),
        }
    }
}

fn is_lost(phase: Phase) -> bool {
    matches!(phase, Phase::Redemption | Phase::PendingDelete)
}

pub(crate) fn standing(entry: &CostEntry, today: Date, zone: &TimeZone) -> Standing {
    let registry = entry.registry.as_ref().filter(|_| entry.kind == CostKind::Domain);
    let lost = registry.is_some_and(|registry| is_lost(registry.phase));
    if !lost && !matches!(entry.cycle, Cycle::Every { .. }) {
        return Standing::default();
    }
    let registry = registry.filter(|_| !entry.pinned || lost);
    let (date, from_registry, unconfirmed) = match registry.and_then(|registry| Some((registry, registry.expires?))) {
        Some((registry, expires)) => {
            let date = day(expires, zone);
            let confirmed = registry.confirmed.is_some_and(|confirmed| utc_day(confirmed) == utc_day(expires));
            let unconfirmed = registry.phase == Phase::AutoRenewed && !entry.auto_renew && !confirmed;
            let date = if unconfirmed || lost && date >= today {
                registry.held.map_or_else(|| date.saturating_sub(Span::new().years(1)), |held| day(held, zone))
            } else {
                date
            };
            (Some(date), true, unconfirmed)
        }
        None => (entered(entry, today), lost, false),
    };
    let date = date.filter(|date| !lost || *date < today);
    Standing {
        date,
        days: date.map(|date| date.duration_since(today).as_hours() / 24),
        from_registry,
        unconfirmed,
        lost,
    }
}

pub(crate) fn entered(entry: &CostEntry, today: Date) -> Option<Date> {
    let due = entry.due?;
    let periods = if entry.auto_renew { rolled(due, entry.cycle, today) } else { due.renewed };
    after(due.start, entry.cycle, periods)
}

pub(crate) fn renewed(entry: &CostEntry, today: Date) -> Date {
    let (start, periods) = entry.due.map_or((today, 1), |due| (due.start, due.renewed + 1));
    after(start, entry.cycle, periods).unwrap_or(start)
}

pub(crate) fn settle_auto(entry: &mut CostEntry, today: Date) {
    if let Some(due) = &mut entry.due {
        due.renewed = rolled(*due, entry.cycle, today);
    }
}

fn after(start: Date, cycle: Cycle, periods: u32) -> Option<Date> {
    let Cycle::Every { count, unit } = cycle else { return None };
    let units = i64::from(count) * i64::from(periods);
    Some(start.saturating_add(match unit {
        CycleUnit::Day => Span::new().days(units),
        CycleUnit::Month => Span::new().months(units),
        CycleUnit::Year => Span::new().years(units),
    }))
}

fn rolled(due: Due, cycle: Cycle, today: Date) -> u32 {
    let mut periods = due.renewed;
    while after(due.start, cycle, periods).is_some_and(|date| date < today) {
        periods += 1;
    }
    periods
}

pub(crate) fn day(expires: Expires, zone: &TimeZone) -> Date {
    match expires {
        Expires::At(at) => at.to_zoned_datetime(zone.clone()).date(),
        Expires::On(date) => date,
    }
}

fn utc_day(expires: Expires) -> Date {
    day(expires, &TimeZone::UTC)
}

pub(crate) fn absorb(old: Option<&Registry>, found: &domain::Found) -> Option<Registry> {
    let domain::Found::Registered { expires, registrar, phase } = found else {
        return old.cloned();
    };
    let old = old.filter(|_| *phase != Phase::Active);
    let before = || {
        old?.expires
            .filter(|before| *phase == Phase::AutoRenewed && expires.is_some_and(|new| utc_day(*before) < utc_day(new)))
    };
    Some(Registry {
        expires: expires.or_else(|| old?.expires.filter(|_| is_lost(*phase))),
        registrar: registrar.clone(),
        phase: *phase,
        held: old.and_then(|old| old.held).or_else(before),
        confirmed: old.and_then(|old| old.confirmed),
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Stage {
    Ahead(u16),
    Overdue,
}

pub(crate) fn first_stage(setting: Option<u16>, cycle: &Cycle) -> Option<u16> {
    let short = match *cycle {
        Cycle::Every { count, unit } => match unit {
            CycleUnit::Day => count < 90,
            CycleUnit::Month => count < 3,
            CycleUnit::Year => false,
        },
        Cycle::Once | Cycle::Usage => false,
    };
    setting.map(|days| if short { days.min(7) } else { days })
}

pub(crate) fn due_stage(days: i64, first: u16, auto_renew: bool, sent: Option<Stage>) -> Option<Stage> {
    let (stage, ahead) = if days < 0 {
        (Stage::Overdue, 0)
    } else {
        let later: &[u16] = if auto_renew { &[] } else { &[0, 1, 7] };
        let ahead = *later
            .iter()
            .filter(|stage| **stage < first)
            .chain([&first])
            .find(|stage| i64::from(**stage) >= days)?;
        (Stage::Ahead(ahead), ahead)
    };
    let closer = sent.is_none_or(|sent| !auto_renew && matches!(sent, Stage::Ahead(sent) if sent > ahead));
    (closer && !(auto_renew && stage == Stage::Overdue)).then_some(stage)
}

pub(crate) fn needs_action(standing: &Standing, window: u16, auto_renew: bool) -> bool {
    standing.lost || standing.days.is_some_and(|days| days < 0 || !auto_renew && days <= i64::from(window))
}

#[cfg(test)]
#[path = "due_tests.rs"]
mod tests;
