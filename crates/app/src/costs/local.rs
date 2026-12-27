//! What the costs keep on this computer, outside the vault and its backups: when the registries were asked, how far the
//! reminders are and the exchange rates. The file `costs.json` has ids, times, rates and suffixes, but no names.
//!
//! A `Mark` is the reminder that was last sent for a due date.
//!
//! Ids mean nothing in another vault, so a file of another one counts as empty, and so does one that cannot be read.
//! Then domains are asked for again and a reminder may come twice.
//!
//! A domain is asked for a week after the last answer, or after a day when it expires soon, has not confirmed its
//! renewal or gave no answer. A registry that names a time to wait is asked after that, but not within an hour: it may
//! say zero, and the domain would be asked for again and again before all others. An answer that the vault did not
//! take is not `good`, so it is fetched again the next day. After a backup was restored the times before that are
//! dropped, as they belong to newer dates.
//!
//! A registry that is asked too often is left alone for all domains of the suffix, for the time it names or a day.
//!
//! `waits` ignores a time that is more than a week ahead. `domain-expiry` names no longer one, so the clock was wrong.
//!
//! `failing_since` counts only what may pass or needs attention: a registry that knows no such domain has answered, and
//! a suffix without a server never will.

use super::due::Stage;
use super::lookup::{Fault, Found};
use super::money::Rates;
use jiff::civil::Date;
use rokan_core::costs::Cost;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::time::Duration;
use uuid::Uuid;

pub(super) const FILE: &str = "costs.json";
pub(super) const DAY: i64 = 86_400;
const HOUR: i64 = 3600;
const WEEK: i64 = 7 * DAY;
const LONG: i64 = 14 * DAY;

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Local {
    pub vault: Uuid,
    pub looked: BTreeMap<Uuid, Looked>,
    pub limited: BTreeMap<String, i64>,
    pub marks: BTreeMap<Uuid, Mark>,
    pub rates: Option<(i64, Rates)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Mark {
    pub due: Option<Date>,
    pub stage: Stage,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Looked {
    pub at: i64,
    pub good: Option<i64>,
    pub fault: Option<FaultKind>,
    pub failing_since: Option<i64>,
    pub not_before: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum FaultKind {
    Offline,
    Limited,
    Refused,
    Unreadable,
    Unsupported,
    NotFound,
}

impl Local {
    pub(super) fn read(path: &Path, vault: Uuid) -> Local {
        let stored = fs::read(path).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok());
        stored
            .filter(|local: &Local| local.vault == vault)
            .unwrap_or(Local { vault, ..Local::default() })
    }

    pub(super) fn limit(&mut self, ascii: &str, now: i64, wait: Option<Duration>) {
        self.limited.retain(|_, until| waits(*until, now));
        let until = wait.map_or(now + DAY, |wait| pause(now, wait));
        self.limited.insert(suffix(ascii).to_owned(), until);
    }

    pub(super) fn limited(&self, ascii: &str, now: i64) -> Option<Duration> {
        let until = self.limited.get(suffix(ascii)).filter(|until| waits(**until, now))?;
        Some(Duration::from_secs(until.abs_diff(now)))
    }

    pub(super) fn retain(&mut self, costs: &[Cost]) {
        let known = |id: &Uuid| costs.iter().any(|cost| cost.id == *id);
        self.looked.retain(|id, _| known(id));
        self.marks.retain(|id, _| known(id));
    }
}

fn suffix(ascii: &str) -> &str {
    ascii.rsplit('.').next().unwrap_or_default()
}

fn pause(now: i64, wait: Duration) -> i64 {
    now.saturating_add_unsigned(wait.as_secs()).max(now + HOUR)
}

fn waits(until: i64, now: i64) -> bool {
    until > now && until.saturating_sub(now) <= WEEK
}

impl Looked {
    pub(super) fn answered(self, now: i64, answer: &Result<Found, Fault>) -> Looked {
        let (fault, wait) = match answer {
            Ok(Found::Registered { .. }) => (None, None),
            Ok(Found::NotFound) => (Some(FaultKind::NotFound), None),
            Err(Fault::Offline) => (Some(FaultKind::Offline), None),
            Err(Fault::Limited { after }) => (Some(FaultKind::Limited), *after),
            Err(Fault::Refused) => (Some(FaultKind::Refused), None),
            Err(Fault::Unreadable) => (Some(FaultKind::Unreadable), None),
            Err(Fault::Unsupported) => (Some(FaultKind::Unsupported), None),
        };
        let failed = fault.is_some_and(|fault| !matches!(fault, FaultKind::NotFound | FaultKind::Unsupported));
        Looked {
            at: now,
            good: if fault.is_none() { Some(now) } else { self.good },
            fault,
            failing_since: failed.then(|| self.failing_since.unwrap_or(now)),
            not_before: wait.map(|wait| pause(now, wait)),
        }
    }

    pub(super) fn unsaved(self, now: i64) -> Looked {
        Looked {
            at: now,
            not_before: None,
            ..self
        }
    }

    pub(super) fn is_due(&self, now: i64, urgent: bool) -> bool {
        let often = urgent || self.fault.is_some() || self.good.is_none_or(|good| !waits(good + WEEK, now));
        often && !waits(self.retry(), now)
    }

    pub(super) fn retry(&self) -> i64 {
        self.not_before.unwrap_or(self.at + DAY)
    }

    pub(super) fn failing_long(&self, now: i64) -> bool {
        self.failing_since.is_some_and(|since| now - since >= LONG)
    }
}
