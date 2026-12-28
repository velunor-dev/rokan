//! The notice that costs are about to be due.
//!
//! Every minute it is looked up which records reached a stage that was not sent yet, from NINE o'clock on. Those of one
//! round share one notice, which takes the place of the one before: it has a fixed id and a new serial.
//!
//! What was sent is written down before the notice appears, so a crash does not repeat it. When the app is locked in
//! between, nothing appears and the marks are taken back. A failed write only means that it may come again after a
//! restart. `Mark` belongs to a due date, so another date starts over.
//!
//! The date of a domain whose lookup is due may be old, for example in the morning after it was renewed. Its reminder
//! waits for the answer. A failed lookup counts as one and is not repeated at once, so it never waits for long.
//!
//! A notice goes away once none of its records still has the date and the kind of renewal it was sent for.
//! `show_notice` shows on the page what needs action, and the record itself when it is only one. No section hides it.

use super::due::{self, Stage};
use super::local::Mark;
use super::view::amount;
use super::{CostScope, Costs, Inner, State, now};
use crate::app::SystemNotice;
use crate::i18n::{self, Arg, Text};
use jiff::Timestamp;
use jiff::civil::Date;
use rokan_core::costs::Price;
use uuid::Uuid;

pub(crate) const NOTICE: &str = "cost-due";
const NINE: i8 = 9;
const NAMED: usize = 3;

pub(super) struct Notice {
    serial: u64,
    items: Vec<Item>,
}

struct Item {
    id: Uuid,
    name: String,
    due: Option<Date>,
    days: Option<i64>,
    auto_renew: bool,
    price: Option<Price>,
}

impl Item {
    fn text(&self, lang: &str) -> String {
        let count = |id, count| Text::new(id).arg("count", Arg::Num(count));
        let Some((due, days)) = self.due.zip(self.days) else {
            return Text::new("costs-redemption").render(lang);
        };
        let date = |text: Text| text.arg("date", Arg::Str(due.to_string()));
        let (text, priced) = match days {
            ..0 => return count("costs-notice-overdue", -days).render(lang),
            _ if self.auto_renew => (date(count("costs-notice-auto", days)), "costs-notice-auto-price"),
            0 => return Text::new("costs-notice-today").render(lang),
            1 => (date(Text::new("costs-notice-tomorrow")), "costs-notice-price"),
            _ => (date(count("costs-notice-ahead", days)), "costs-notice-price"),
        };
        let text = text.render(lang);
        match &self.price {
            None => text,
            Some(price) => Text::new(priced)
                .arg("text", Arg::Str(text))
                .arg("price", Arg::Str(amount(price.minor, &price.currency, lang)))
                .render(lang),
        }
    }
}

impl Notice {
    fn words(&self, lang: &str) -> (String, String) {
        if let [only] = &self.items[..] {
            return (only.name.clone(), only.text(lang));
        }
        let count = Arg::Num(self.items.len() as i64);
        let names: Vec<&str> = self.items.iter().take(NAMED).map(|item| item.name.as_str()).collect();
        let names = i18n::list(&names, lang);
        let title = Text::new("costs-notice-many").arg("count", count.clone()).render(lang);
        let body = match self.items.len() > NAMED {
            true => Text::new("costs-notice-names").arg("names", Arg::Str(names)).arg("count", count).render(lang),
            false => names,
        };
        (title, body)
    }
}

impl State {
    fn reached(&self, now: i64) -> Vec<(Item, Stage)> {
        let hour = Timestamp::from_second(now)
            .unwrap_or_default()
            .to_zoned_datetime(self.context.zone.clone())
            .hour();
        if hour < NINE {
            return Vec::new();
        }
        let reached = self.costs.iter().filter_map(|cost| {
            let entry = &cost.entry;
            let standing = self.standing(entry);
            let first = due::first_stage(self.context.reminder, &entry.cycle)?;
            let same = |mark: &&Mark| mark.due == standing.date || mark.due.is_none() && standing.lost;
            let sent = self.local.marks.get(&cost.id).filter(same).map(|mark| mark.stage);
            let stage = standing.stage(first, entry.auto_renew, sent)?;
            let old = self.context.lookup && standing.from_registry && self.is_stale(cost, now);
            let item = Item {
                id: cost.id,
                name: entry.name.clone(),
                due: standing.date,
                days: standing.days,
                auto_renew: entry.auto_renew,
                price: entry.price.clone(),
            };
            (!old).then_some((item, stage))
        });
        let mut reached: Vec<_> = reached.collect();
        reached.sort_by_key(|(item, _)| item.due);
        reached
    }

    pub(super) fn withdraw_handled(&mut self) {
        let open = |item: &Item| {
            let cost = self.find(item.id).map(|cost| &cost.entry);
            cost.is_some_and(|entry| {
                let standing = self.standing(entry);
                let same = if item.due.is_none() { standing.lost } else { standing.date == item.due };
                entry.auto_renew == item.auto_renew && same
            })
        };
        if self.notice.as_ref().is_some_and(|notice| !notice.items.iter().any(open)) {
            self.notice = None;
        }
    }
}

impl Inner {
    pub(super) async fn remind(&self) {
        let _turn = self.turn.lock().await;
        let Some(at) = self.core.unlocked() else { return };
        let (items, before) = {
            let mut state = self.lock();
            let reached = state.reached(now());
            if reached.is_empty() {
                return;
            }
            let before = state.local.marks.clone();
            let marks = reached.iter().map(|(item, stage)| (item.id, Mark { due: item.due, stage: *stage }));
            state.local.marks.extend(marks);
            (reached.into_iter().map(|(item, _)| item).collect(), before)
        };
        self.store().await;
        self.edit(|state| {
            let shown = self.core.unlocked() == Some(at);
            if shown {
                state.serial += 1;
                state.notice = Some(Notice { serial: state.serial, items });
            } else {
                state.local.marks = before;
            }
            shown
        });
        self.store().await;
    }
}

impl Costs {
    pub(crate) fn notice(&self, lang: &str) -> Option<SystemNotice> {
        let read = || {
            let state = self.inner.lock();
            let notice = state.notice.as_ref()?;
            let (title, body) = notice.words(lang);
            Some(SystemNotice {
                id: NOTICE.into(),
                serial: notice.serial,
                title,
                subtitle: String::new(),
                body,
            })
        };
        self.inner.core.snapshot(read, |notice| *notice = None)
    }

    pub(crate) fn show_notice(&self) {
        self.inner.edit(|state| {
            let Some(notice) = &state.notice else { return false };
            state.todo_only = notice.items.iter().any(|item| !item.auto_renew);
            if let [only] = &notice.items[..] {
                state.selected = Some(only.id);
            }
            state.scope = CostScope::All;
            state.filter.clear();
            state.collapsed.clear();
            true
        });
    }
}

#[cfg(test)]
#[path = "remind_tests.rs"]
mod tests;
