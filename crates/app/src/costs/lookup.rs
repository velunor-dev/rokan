//! Asks the registries when domains expire and the European Central Bank for its rates.
//!
//! `Found` and `Fault` are what the app knows of `domain-expiry`; only this file and the backend use that crate.
//!
//! One task looks around every minute, and at once when records were loaded or the settings changed. It follows the
//! day, wakes the other task, sends the reminders and fetches the rates. The other task asks for the domains, one after
//! another and at least PAUSE apart, because registries limit how often they are asked. It may wait long for one, so
//! the first does not depend on it. `State::question` decides anew before each one, so what was asked for by hand goes
//! before what is due.
//!
//! `spelled` gives the form of a name that registries are asked for, and the one that is shown and stored.
//!
//! The domains of the window that adds them come first of all. Their `Question` has no id. The answer goes to the
//! window. When the domain was saved meanwhile, it goes to its record, and when the window was closed, nowhere.
//!
//! A lock drops the lookup that is on its way, and so does turning lookups off unless it was asked for by hand. The
//! backend sends nothing more for it then.
//!
//! No lock is held while an answer is awaited. It counts only if the vault was not locked since and the record still
//! has that name. Without a change nothing is written to the vault, as each write uploads a backup.
//!
//! The registrar becomes the vendor with the first answer only, or a vendor that was cleared would return.
//!
//! The rates are fetched once a day of the calendar, and an hour after a failure. That failure is not stored.

use super::local::Looked;
use super::money::Rates;
use super::{Inner, State, day_of, due, now};
use domain_expiry as registry;
use rokan_core::costs::{Cost, CostEntry, CostKind, Expires, Phase};
use std::sync::Arc;
use std::time::Duration;
use tokio::time::{Instant, MissedTickBehavior};
use uuid::Uuid;

const MINUTE: Duration = Duration::from_secs(60);
const PAUSE: Duration = Duration::from_secs(1);
const RATES_RETRY: i64 = 3600;

#[derive(Clone)]
pub enum Found {
    Registered {
        expires: Option<Expires>,
        registrar: Option<String>,
        phase: Phase,
    },
    NotFound,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fault {
    Offline,
    Limited { after: Option<Duration> },
    Refused,
    Unreadable,
    Unsupported,
}

impl From<registry::Reply> for Found {
    fn from(reply: registry::Reply) -> Found {
        let registry::Reply::Registered(record) = reply else {
            return Found::NotFound;
        };
        Found::Registered {
            expires: record.expires.map(|expires| match expires {
                registry::Expires::At(at) => Expires::At(at),
                registry::Expires::On(date) => Expires::On(date),
            }),
            registrar: record.registrar,
            phase: match record.phase {
                registry::Phase::AutoRenewed => Phase::AutoRenewed,
                registry::Phase::Redemption => Phase::Redemption,
                registry::Phase::PendingDelete => Phase::PendingDelete,
                _ => Phase::Active,
            },
        }
    }
}

impl From<registry::Error> for Fault {
    fn from(error: registry::Error) -> Fault {
        match error {
            registry::Error::Unreachable | registry::Error::Timeout => Fault::Offline,
            registry::Error::Limited { retry_after } => Fault::Limited { after: retry_after },
            registry::Error::Refused => Fault::Refused,
            registry::Error::NoServer => Fault::Unsupported,
            _ => Fault::Unreadable,
        }
    }
}

pub(super) fn spelled(name: &str) -> Option<(String, String)> {
    let name = registry::Name::parse(name).ok()?;
    Some((name.ascii().to_owned(), name.unicode().to_owned()))
}

#[derive(Clone)]
pub(super) struct Question {
    id: Option<Uuid>,
    name: String,
    pub(super) ascii: String,
    pub(super) by_hand: bool,
}

impl State {
    fn question(&self, now: i64) -> Option<Question> {
        let automatic = self.context.lookup;
        let added = self.unanswered().filter(|_| automatic).map(|(name, ascii)| Question {
            id: None,
            name: name.to_owned(),
            ascii: ascii.to_owned(),
            by_hand: false,
        });
        let asked = self.asked.iter().filter_map(|id| self.costs.iter().find(|cost| cost.id == *id));
        let scheduled = self.costs.iter().filter(|cost| automatic && self.is_stale(cost, now));
        let recorded = asked.chain(scheduled).filter_map(|cost| {
            Some(Question {
                id: Some(cost.id),
                name: cost.entry.name.clone(),
                ascii: spelled(&cost.entry.name)?.0,
                by_hand: self.asked.contains(&cost.id),
            })
        });
        added.chain(recorded).next()
    }

    pub(super) fn is_stale(&self, cost: &Cost, now: i64) -> bool {
        cost.entry.kind == CostKind::Domain && {
            let standing = due::standing(&cost.entry, self.context.today, &self.context.zone);
            let urgent = standing.unconfirmed || standing.lost || standing.days.is_some_and(|days| days < 30);
            self.local.looked.get(&cost.id).is_none_or(|looked| looked.is_due(now, urgent))
        }
    }
}

fn with_answer(old: &CostEntry, found: &Found) -> CostEntry {
    let mut entry = old.clone();
    entry.registry = due::absorb(old.registry.as_ref(), found);
    if old.registry.is_none()
        && old.vendor.is_empty()
        && let Some(registrar) = entry.registry.as_ref().and_then(|registry| registry.registrar.clone())
    {
        entry.vendor = registrar;
    }
    entry
}

impl Inner {
    pub(super) fn start(self: &Arc<Self>) {
        let (inner, wake) = (Arc::downgrade(self), self.wake.clone());
        self.core.runtime.spawn(async move {
            let mut minute = tokio::time::interval_at(Instant::now() + MINUTE, MINUTE);
            minute.set_missed_tick_behavior(MissedTickBehavior::Skip);
            loop {
                tokio::select! {
                    _ = minute.tick() => {}
                    () = wake.notified() => {}
                }
                let Some(inner) = inner.upgrade() else { return };
                if inner.core.admit().is_err() {
                    return;
                }
                inner.edit(|_| false);
                inner.asking.notify_one();
                inner.remind().await;
                inner.fetch_rates().await;
            }
        });
        let (inner, asking) = (Arc::downgrade(self), self.asking.clone());
        self.core.runtime.spawn(async move {
            loop {
                asking.notified().await;
                loop {
                    let pause = tokio::time::sleep(PAUSE);
                    let Some(inner) = inner.upgrade() else { return };
                    if inner.core.admit().is_err() {
                        return;
                    }
                    if !inner.ask_next().await {
                        break;
                    }
                    drop(inner);
                    pause.await;
                }
            }
        });
    }

    pub(super) fn ask(&self, wanted: impl Fn(Uuid) -> bool) {
        self.edit(|state| {
            let before = state.asked.len();
            for cost in &state.costs {
                if cost.entry.kind == CostKind::Domain && wanted(cost.id) && !state.asked.contains(&cost.id) {
                    state.asked.push(cost.id);
                }
            }
            state.asked.len() > before
        });
        self.asking.notify_one();
    }

    async fn ask_next(&self) -> bool {
        let Some(at) = self.core.unlocked() else { return false };
        let dropped = self.dropped.notified();
        let mut question = None;
        self.edit(|state| {
            question = state.question(now());
            state.asking_for = question.clone();
            question.as_ref().is_some_and(|question| question.id.is_none())
        });
        let Some(question) = question else { return false };
        let limited = self.lock().local.limited(&question.ascii, now());
        let answer = match limited {
            Some(wait) => Err(Fault::Limited { after: Some(wait) }),
            None => tokio::select! {
                answer = self.core.backend.look_up_domain(question.ascii.clone()) => answer,
                () = dropped => return true,
            },
        };
        if let Err(Fault::Limited { after }) = answer
            && limited.is_none()
        {
            let _turn = self.turn.lock().await;
            self.edit(|state| {
                if self.core.unlocked() == Some(at) {
                    state.local.limit(&question.ascii, now(), after)
                }
                false
            });
            self.store().await;
        }
        self.answer(at, question, answer).await;
        true
    }

    async fn answer(&self, at: u64, Question { id, name, ascii, .. }: Question, answer: Result<Found, Fault>) {
        let _turn = self.turn.lock().await;
        if id.is_none() && self.answer_window(at, &ascii, &answer) {
            return;
        }
        let same = |cost: &&Cost| id.is_none_or(|id| cost.id == id) && cost.entry.kind == CostKind::Domain && cost.entry.name == name;
        let known = self.lock().costs.iter().find(same).cloned();
        let Some(old) = known.filter(|_| self.core.unlocked() == Some(at)) else {
            return;
        };
        let id = old.id;
        let entry = answer.as_ref().map_or_else(|_| old.entry.clone(), |found| with_answer(&old.entry, found));
        let saved = entry == old.entry || self.core.backend.save_costs(vec![(Some(id), entry.clone())]).await.is_ok();
        self.edit(|state| {
            let cost = state.costs.iter_mut().find(|cost| cost.id == id);
            let Some(cost) = cost.filter(|_| self.core.unlocked() == Some(at)) else {
                return false;
            };
            let looked = state.local.looked.entry(id).or_default();
            *looked = match saved {
                true => looked.answered(now(), &answer),
                false => looked.unsaved(now()),
            };
            if saved {
                cost.entry = entry;
            }
            state.asked.retain(|asked| *asked != id);
            state.settle();
            true
        });
        self.store().await;
    }

    fn answer_window(&self, at: u64, ascii: &str, answer: &Result<Found, Fault>) -> bool {
        let looked = Looked::default().answered(now(), answer);
        let registry = answer.as_ref().ok().and_then(|found| due::absorb(None, found));
        let mut taken = false;
        self.edit(|state| {
            taken = self.core.unlocked() == Some(at) && state.answer_row(ascii, (looked, registry));
            taken
        });
        taken
    }

    async fn fetch_rates(&self) {
        let Some(at) = self.core.unlocked() else { return };
        let wanted = {
            let state = self.lock();
            let (context, now) = (&state.context, now());
            let fetched = state.local.rates.as_ref().is_some_and(|(at, _)| day_of(*at, &context.zone) == context.today);
            let failed = state.rates_failed.is_some_and(|at| now - at < RATES_RETRY);
            context.target.is_some() && !state.costs.is_empty() && !fetched && !failed
        };
        if !wanted {
            return;
        }
        let fetched = self.core.backend.exchange_rates().await;
        let rates = fetched.ok().and_then(|xml| Rates::parse(&xml));
        let _turn = self.turn.lock().await;
        self.edit(|state| {
            if self.core.unlocked() != Some(at) {
                return false;
            }
            let shown = state.rates_failed.is_some() != rates.is_none();
            state.rates_failed = rates.is_none().then(now);
            let Some(rates) = rates else { return shown };
            let changed = state.local.rates.as_ref().is_none_or(|(_, old)| *old != rates);
            state.local.rates = Some((now(), rates));
            shown || changed
        });
        self.store().await;
    }
}
