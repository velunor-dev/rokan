//! What the page of the costs, its details and the section of a host show, from one `State`.
//!
//! A cost is under the heading its date gives it, whatever its renewal is. The numbers of the sidebar, of all costs and
//! of those that need action count every record; the rows and the sums only those that the scope, the switch and the
//! filter leave.
//!
//! A sum in several currencies is `compact`, because it is long. Amounts whose currency has no rate stay in their own.
//! Without rates everything does, even when a currency is chosen, and the button says so.
//!
//! Costs without a value in the column of the order come last in both directions, and equal ones go by name. Amounts
//! are compared after conversion. Those that cannot be converted follow, each currency by itself.
//!
//! The banner of a domain is the most pressing of what applies: it is about to be lost, its renewal is not confirmed, it
//! does not exist, the date entered by hand differs, no date is published, the last lookup failed.
//!
//! A row is marked when lookups have failed for long, unless its date was entered by hand and does not depend on them.
//!
//! The details are those of the selected cost as long as its row shows. The selection itself stays, so they return with
//! the row.
//!
//! In `HostCosts` an entry has a name only when there are several; otherwise the heading has what is needed.

use super::due::{self, Standing};
use super::local::{FaultKind, Looked};
use super::money::{self, Counted, Fine, SOON_DAYS, Totals, currency, show};
use super::settings::{CurrencyChoice, currency_choices};
use super::{Currency, State, day_of, now};
use crate::format::{DateStyle, display_date_in, relative_time_in};
use crate::hosts::{ColumnDef, natural};
use crate::i18n::{Arg, Text};
use crate::settings::SortState;
use crate::sort::Columns;
use crate::text::TextQuery;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use rokan_core::costs::{self as core, Cost, CostEntry, Cycle, CycleUnit, Phase, Price, Registry};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum CostKind {
    Host,
    Domain,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum CostScope {
    All,
    Hosts,
    Domains,
    Vendor { name: String },
    Unrecorded,
    Undated,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum CostSection {
    Expired,
    Soon,
    Later,
    None,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CostsSnapshot {
    pub version: u64,
    pub loaded: bool,
    pub error: Option<String>,
    pub todo: u32,
    pub scopes: Vec<CostScopeRow>,
    pub scope: CostScope,
    pub title: String,
    pub todo_only: bool,
    pub total: u32,
    pub filter: String,
    pub summary: Vec<CostSum>,
    pub note: CostNote,
    pub sections: Vec<CostGroup>,
    pub empty: Option<CostEmpty>,
    pub columns: Vec<ColumnDef>,
    pub sort: Option<SortState>,
    pub detail: Option<CostDetail>,
    pub unrecorded: Vec<CostHost>,
    pub refreshing: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CostText {
    pub text: String,
    pub tone: CostTone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum CostTone {
    Plain,
    Muted,
    Warning,
    Alert,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CostScopeRow {
    pub scope: CostScope,
    pub heading: Option<String>,
    pub title: String,
    pub count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CostSum {
    pub title: String,
    pub value: String,
    pub note: Option<String>,
    pub compact: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CostNote {
    pub rates: CostText,
    pub skipped: Option<String>,
    pub currency: String,
    pub choices: Vec<CurrencyChoice>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum CostEmpty {
    First { title: String, text: String },
    NoMatch { title: String },
    Recorded { title: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CostGroup {
    pub section: CostSection,
    pub title: String,
    pub collapsed: bool,
    pub rows: Vec<CostRow>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CostRow {
    pub id: String,
    pub kind: CostKind,
    pub name: String,
    pub hosts: Option<String>,
    pub vendor: String,
    pub price: CostText,
    pub monthly: String,
    pub due: CostText,
    pub left: CostText,
    pub renewal: String,
    pub action: Option<CostAction>,
    pub actions: Vec<CostAction>,
    pub mark: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum CostAction {
    Renew,
    LookUp,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CostDetail {
    pub id: String,
    pub kind: CostKind,
    pub name: String,
    pub actions: Vec<CostAction>,
    pub banner: Option<CostBanner>,
    pub renewal: Vec<CostFact>,
    pub registry: Vec<CostFact>,
    pub hosts: Vec<CostHost>,
    pub notes: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CostBanner {
    pub title: String,
    pub text: Option<String>,
    pub tone: CostTone,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CostFact {
    pub title: String,
    pub value: String,
    pub tone: CostTone,
    pub tail: Option<CostText>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CostHost {
    pub connection: String,
    pub name: String,
    pub address: String,
    pub group: String,
    pub connected: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct HostCosts {
    pub meta: String,
    pub entries: Vec<HostCost>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct HostCost {
    pub id: String,
    pub name: String,
    pub facts: Vec<CostFact>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CostDeletion {
    pub title: String,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SortKey {
    Name,
    Vendor,
    Price,
    Monthly,
    Due,
}

type Column = (&'static str, Option<&'static str>, u32, u32, u32, Option<SortKey>);

pub(super) const SORT: Columns<Column, SortKey> = Columns(&COLUMNS, |column| (column.0, column.5));
const COLUMNS: [Column; 8] = [
    ("name", Some("costs-column-name"), 216, 140, 0, Some(SortKey::Name)),
    ("vendor", Some("costs-column-vendor"), 104, 72, 1, Some(SortKey::Vendor)),
    ("price", Some("costs-column-price"), 128, 96, 0, Some(SortKey::Price)),
    ("monthly", Some("costs-column-monthly"), 96, 80, 1, Some(SortKey::Monthly)),
    ("due", Some("costs-column-due"), 104, 96, 0, Some(SortKey::Due)),
    ("left", Some("costs-column-left"), 96, 72, 0, Some(SortKey::Due)),
    ("renewal", Some("costs-column-renewal"), 88, 48, 0, None),
    ("actions", None, 96, 96, 0, None),
];

const URGENT_DAYS: i64 = 7;
const NOTHING: &str = "—";

pub(super) fn default_sort() -> (SortState, SortKey) {
    let sort = SortState {
        column: "due".into(),
        ascending: true,
    };
    (sort, SortKey::Due)
}

impl From<core::CostKind> for CostKind {
    fn from(kind: core::CostKind) -> CostKind {
        match kind {
            core::CostKind::Host => CostKind::Host,
            core::CostKind::Domain => CostKind::Domain,
        }
    }
}

pub(super) struct Line<'a> {
    cost: &'a Cost,
    entry: &'a CostEntry,
    standing: Standing,
    todo: bool,
}

impl<'a> Line<'a> {
    pub(super) fn new(cost: &'a Cost, state: &State) -> Line<'a> {
        let (entry, context) = (&cost.entry, &state.context);
        let standing = due::standing(entry, context.today, &context.zone);
        let window = due::first_stage(Some(context.window()), &entry.cycle).unwrap_or_default();
        Line {
            cost,
            entry,
            standing,
            todo: due::needs_action(&standing, window, entry.auto_renew),
        }
    }

    fn undated(&self) -> bool {
        matches!(self.entry.cycle, Cycle::Every { .. }) && self.standing.date.is_none() && !self.standing.lost
    }

    fn within(&self, scope: &CostScope) -> bool {
        match scope {
            CostScope::All => true,
            CostScope::Hosts => self.entry.kind == core::CostKind::Host,
            CostScope::Domains => self.entry.kind == core::CostKind::Domain,
            CostScope::Vendor { name } => self.entry.vendor == *name,
            CostScope::Undated => self.undated(),
            CostScope::Unrecorded => false,
        }
    }

    fn section(&self) -> CostSection {
        match self.standing.days {
            _ if self.standing.lost => CostSection::Expired,
            None => CostSection::None,
            Some(days) if days < 0 => CostSection::Expired,
            Some(days) if days <= SOON_DAYS => CostSection::Soon,
            Some(_) => CostSection::Later,
        }
    }

    fn due(&self, lang: &str) -> CostText {
        match (self.standing.date, self.entry.cycle) {
            (Some(date), _) => plain(date.to_string()),
            (None, Cycle::Every { .. }) => muted(text("costs-unset", lang)),
            (None, Cycle::Once) => muted(text("costs-once", lang)),
            (None, Cycle::Usage) => muted(text("costs-usage", lang)),
        }
    }

    fn left(&self, lang: &str) -> Option<CostText> {
        let Some(days) = self.standing.days else {
            return self.standing.lost.then(|| alert(text("costs-section-expired", lang)));
        };
        Some(match days {
            ..0 => alert(counted("costs-overdue", -days, lang)),
            _ => CostText {
                text: if days == 0 {
                    text("costs-today", lang)
                } else {
                    counted("costs-days", days, lang)
                },
                tone: match days <= URGENT_DAYS && !self.entry.auto_renew {
                    true => CostTone::Warning,
                    false => CostTone::Plain,
                },
            },
        })
    }

    fn price(&self, lang: &str) -> Option<String> {
        let price = self.entry.price.as_ref()?;
        Some(per_cycle(&self.entry.cycle, amount(price.minor, &price.currency, lang), lang))
    }

    fn yearly(&self) -> Option<(&'a Price, Fine)> {
        let price = self.entry.price.as_ref()?;
        Some((price, money::yearly(price, &self.entry.cycle)?))
    }

    fn row(&self, state: &State, lang: &str) -> CostRow {
        let monthly = self.yearly().map(|(price, yearly)| {
            let (code, amount) = exchanged(state, price, yearly.monthly());
            self::amount(amount.rounded(), code, lang)
        });
        CostRow {
            id: self.cost.id.to_string(),
            kind: self.entry.kind.into(),
            name: self.entry.name.clone(),
            hosts: (self.entry.hosts.len() > 1).then(|| counted("costs-hosts-count", self.entry.hosts.len() as i64, lang)),
            vendor: self.entry.vendor.clone(),
            price: self.price(lang).map_or_else(|| muted(text("costs-unset", lang)), plain),
            monthly: monthly.unwrap_or_else(|| NOTHING.into()),
            due: self.due(lang),
            left: self.left(lang).unwrap_or_else(|| muted(NOTHING.into())),
            renewal: match self.entry.cycle {
                Cycle::Every { .. } if self.entry.auto_renew => text("costs-auto", lang),
                Cycle::Every { .. } => text("costs-manual", lang),
                Cycle::Once | Cycle::Usage => NOTHING.into(),
            },
            action: self.todo.then_some(match self.standing.from_registry {
                true => CostAction::LookUp,
                false => CostAction::Renew,
            }),
            actions: self.actions(),
            mark: state.local.looked.get(&self.cost.id).and_then(|looked| {
                let relied_on = self.standing.from_registry || self.standing.date.is_none();
                let (title, _) = failure(looked, state, lang).filter(|_| relied_on && looked.failing_long(now()))?;
                Some(title)
            }),
        }
    }

    pub(super) fn actions(&self) -> Vec<CostAction> {
        let by_hand = self.standing.date.is_some() && !self.standing.from_registry && !self.entry.auto_renew;
        let unpublished = self.entry.registry.as_ref().is_some_and(|registry| registry.expires.is_none());
        [
            (by_hand || self.standing.unconfirmed, CostAction::Renew),
            (
                self.entry.kind == core::CostKind::Domain && (!unpublished || self.standing.lost),
                CostAction::LookUp,
            ),
        ]
        .into_iter()
        .filter_map(|(offered, action)| offered.then_some(action))
        .collect()
    }

    fn banner(&self, state: &State, lang: &str) -> Option<CostBanner> {
        let registry = self.entry.registry.as_ref();
        let looked = state.local.looked.get(&self.cost.id);
        let date = registry
            .and_then(|registry| registry.expires)
            .map(|expires| due::day(expires, &state.context.zone));
        let dated = |id| {
            Text::new(id)
                .arg("date", Arg::Str(date.map_or_else(String::new, |date| date.to_string())))
                .render(lang)
        };
        let banner = |title, text, tone| Some(CostBanner { title, text, tone });
        if self.standing.lost {
            let note = text("costs-redemption-note", lang);
            banner(text("costs-redemption", lang), Some(note), CostTone::Alert)
        } else if self.standing.unconfirmed {
            banner(text("costs-unconfirmed", lang), Some(dated("costs-unconfirmed-note")), CostTone::Warning)
        } else if looked.is_some_and(|looked| looked.fault == Some(FaultKind::NotFound)) {
            let note = text("costs-not-found-note", lang);
            banner(text("costs-not-found", lang), Some(note), CostTone::Warning)
        } else if self.entry.pinned && date.is_some() && date != self.standing.date {
            banner(dated("costs-pinned-note"), None, CostTone::Muted)
        } else if registry.is_some() && date.is_none() {
            banner(text("costs-unpublished-note", lang), None, CostTone::Muted)
        } else {
            let (title, note) = failure(looked?, state, lang)?;
            banner(title, note, CostTone::Muted)
        }
    }

    fn renewal_facts(&self, state: &State, lang: &str) -> Vec<CostFact> {
        let mut facts = vec![self.due_fact(lang)];
        if matches!(self.entry.cycle, Cycle::Every { .. }) {
            let id = if self.entry.auto_renew {
                "costs-renewal-auto"
            } else {
                "costs-renewal-manual"
            };
            facts.push(fact("costs-renewal", text(id, lang), lang));
        }
        facts.extend(self.price_fact(lang));
        if let Some((price, yearly)) = self.yearly()
            && let Some((code, yearly)) = converted(state, price, yearly).filter(|(code, _)| *code != price.currency)
        {
            let [month, year] = [yearly.monthly(), yearly].map(|sum| Arg::Str(amount(sum.rounded(), code, lang)));
            let both = Text::new("costs-converted").arg("month", month).arg("year", year);
            facts.push(fact("costs-converted-title", both.render(lang), lang));
        }
        facts.extend(self.vendor_fact(lang));
        facts
    }

    fn due_fact(&self, lang: &str) -> CostFact {
        let due = self.due(lang);
        CostFact {
            tone: due.tone,
            tail: self.left(lang),
            ..fact("costs-column-due", due.text, lang)
        }
    }

    fn price_fact(&self, lang: &str) -> Option<CostFact> {
        self.price(lang).map(|price| fact("costs-column-price", price, lang))
    }

    fn vendor_fact(&self, lang: &str) -> Option<CostFact> {
        let vendor = &self.entry.vendor;
        (!vendor.is_empty()).then(|| fact("costs-column-vendor", vendor.clone(), lang))
    }
}

fn failure(looked: &Looked, state: &State, lang: &str) -> Option<(String, Option<String>)> {
    let id = match looked.fault? {
        FaultKind::NotFound => return None,
        FaultKind::Offline if state.context.lookup => "costs-offline",
        FaultKind::Offline => "costs-offline-once",
        FaultKind::Limited if state.context.lookup => "costs-limited",
        FaultKind::Limited => "costs-limited-once",
        FaultKind::Refused => "costs-refused",
        FaultKind::Unreadable => "costs-unreadable",
        FaultKind::Unsupported => "costs-unsupported",
    };
    let retry = display_date_in(looked.retry(), now(), &state.context.zone, lang, DateStyle::Scheduled);
    let good = looked.good.filter(|_| looked.fault == Some(FaultKind::Offline));
    let note = |at| Text::new("costs-offline-note").arg("time", Arg::Str(moment(at, state, lang))).render(lang);
    Some((Text::new(id).arg("time", Arg::Str(retry)).render(lang), good.map(note)))
}

fn moment(at: i64, state: &State, lang: &str) -> String {
    let (now, zone) = (now(), &state.context.zone);
    match day_of(at, zone) == day_of(now, zone) {
        true => display_date_in(at, now, zone, lang, DateStyle::Modified),
        false => relative_time_in(at, now, zone, lang),
    }
}

fn registry_facts(cost: &Cost, state: &State, lang: &str) -> Vec<CostFact> {
    let looked = state.local.looked.get(&cost.id);
    let missing = looked.filter(|looked| looked.fault == Some(FaultKind::NotFound));
    let registry = cost.entry.registry.as_ref();
    if registry.is_none() && missing.is_none() {
        return Vec::new();
    }
    let published = |read: fn(&Registry, &TimeZone) -> Option<String>| match registry {
        Some(registry) => read(registry, &state.context.zone).unwrap_or_else(|| text("costs-unpublished", lang)),
        None => NOTHING.into(),
    };
    let (status, tone) = match registry.map(|registry| registry.phase) {
        _ if missing.is_some() => ("costs-unregistered", CostTone::Plain),
        Some(Phase::AutoRenewed) => ("costs-phase-auto-renewed", CostTone::Plain),
        Some(Phase::Redemption) => ("costs-phase-redemption", CostTone::Alert),
        Some(Phase::PendingDelete) => ("costs-phase-pending-delete", CostTone::Alert),
        Some(Phase::Active) | None => ("costs-phase-active", CostTone::Plain),
    };
    let expires = published(|registry, zone| Some(due::day(registry.expires?, zone).to_string()));
    let mut facts = vec![
        fact("costs-registry-expires", expires, lang),
        fact("costs-registrar", published(|registry, _| registry.registrar.clone()), lang),
        CostFact {
            tone,
            ..fact("costs-status", text(status, lang), lang)
        },
    ];
    if let Some(at) = missing.map(|looked| looked.at).or(looked.and_then(|looked| looked.good)) {
        facts.push(fact("costs-looked", moment(at, state, lang), lang));
    }
    facts
}

fn detail(cost: &Cost, state: &State, lang: &str) -> CostDetail {
    let line = Line::new(cost, state);
    let entry = line.entry;
    CostDetail {
        id: cost.id.to_string(),
        kind: entry.kind.into(),
        name: entry.name.clone(),
        actions: line.actions(),
        banner: line.banner(state, lang),
        renewal: line.renewal_facts(state, lang),
        registry: registry_facts(cost, state, lang),
        hosts: entry.hosts.iter().filter_map(|id| state.context.hosts.host(*id)).collect(),
        notes: entry.notes.clone(),
    }
}

pub(super) fn snapshot(state: &State, lang: &str) -> CostsSnapshot {
    let lines: Vec<Line> = state.costs.iter().map(|cost| Line::new(cost, state)).collect();
    let linked = state.costs.iter().flat_map(|cost| &cost.entry.hosts).copied().collect();
    let mut unrecorded = state.context.hosts.without(&linked);
    let scopes = scopes(&lines, unrecorded.len(), lang);
    let all_recorded = unrecorded.is_empty();
    let query = TextQuery::new(state.filter.trim());
    unrecorded.retain(|host| query.matches(&host.name) || query.matches(&host.group));
    let mut shown: Vec<&Line> = lines
        .iter()
        .filter(|line| line.within(&state.scope) && (!state.todo_only || line.todo))
        .filter(|line| query.matches(&line.entry.name) || query.matches(&line.entry.vendor))
        .collect();
    shown.sort_by(|a, b| order(state, a, b));
    let records = state.scope != CostScope::Unrecorded;
    let empty = match records {
        _ if !state.loaded => None,
        true if lines.is_empty() => Some(CostEmpty::First {
            title: text("costs-empty", lang),
            text: text("costs-empty-note", lang),
        }),
        false if all_recorded => Some(CostEmpty::Recorded {
            title: text("costs-all-recorded", lang),
        }),
        _ => (shown.is_empty() && (records || unrecorded.is_empty())).then(|| CostEmpty::NoMatch {
            title: text("costs-no-match", lang),
        }),
    };
    let (summary, note) = summary(&shown, state, lang);
    CostsSnapshot {
        version: state.version,
        loaded: state.loaded,
        error: state.failed.then(|| text("costs-read-failed", lang)),
        todo: lines.iter().filter(|line| line.todo).count() as u32,
        scopes,
        scope: state.scope.clone(),
        title: match &state.scope {
            CostScope::All => text("costs-all", lang),
            CostScope::Hosts => text("costs-of-hosts", lang),
            CostScope::Domains => text("costs-of-domains", lang),
            CostScope::Vendor { name } => name.clone(),
            CostScope::Unrecorded => text("costs-unrecorded", lang),
            CostScope::Undated => text("costs-undated", lang),
        },
        todo_only: state.todo_only,
        total: lines.len() as u32,
        filter: state.filter.clone(),
        summary: if records { summary } else { Vec::new() },
        note,
        sections: sections(&shown, state, lang),
        empty,
        columns: columns(lang),
        sort: Some(state.context.sort.clone()),
        detail: shown
            .iter()
            .find(|line| Some(line.cost.id) == state.selected && !state.collapsed.contains(&line.section()))
            .map(|line| detail(line.cost, state, lang)),
        unrecorded: if records { Vec::new() } else { unrecorded },
        refreshing: !state.asked.is_empty(),
    }
}

fn columns(lang: &str) -> Vec<ColumnDef> {
    COLUMNS
        .iter()
        .map(|&(id, title, width, min, priority, sort)| ColumnDef {
            id: id.into(),
            title: title.map_or_else(String::new, |title| text(title, lang)),
            default_width: width,
            min_width: min,
            priority,
            default_visible: true,
            sortable: sort.is_some(),
        })
        .collect()
}

pub(super) fn ranked_vendors<'a>(lines: &[Line<'a>]) -> Vec<(&'a str, usize)> {
    let mut vendors: Vec<(&str, usize)> = Vec::new();
    for line in lines.iter().filter(|line| !line.entry.vendor.is_empty()) {
        match vendors.iter_mut().find(|(vendor, _)| *vendor == line.entry.vendor) {
            Some((_, count)) => *count += 1,
            None => vendors.push((&line.entry.vendor, 1)),
        }
    }
    vendors.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
    vendors
}

fn scopes(lines: &[Line], unrecorded: usize, lang: &str) -> Vec<CostScopeRow> {
    let row = |scope, title, count: usize| CostScopeRow {
        scope,
        heading: None,
        title,
        count: count as u32,
    };
    let within = |scope: &CostScope| lines.iter().filter(|line| line.within(scope)).count();
    let headed = |id, mut rows: Vec<CostScopeRow>| {
        if let Some(first) = rows.first_mut() {
            first.heading = Some(text(id, lang));
        }
        rows
    };
    let vendors = ranked_vendors(lines)
        .into_iter()
        .map(|(name, count)| row(CostScope::Vendor { name: name.into() }, name.into(), count));
    let missing = [
        row(CostScope::Unrecorded, text("costs-unrecorded", lang), unrecorded),
        row(CostScope::Undated, text("costs-undated", lang), within(&CostScope::Undated)),
    ];
    let mut rows = vec![
        row(CostScope::All, text("costs-scope-all", lang), lines.len()),
        row(CostScope::Hosts, text("costs-scope-hosts", lang), within(&CostScope::Hosts)),
        row(CostScope::Domains, text("costs-scope-domains", lang), within(&CostScope::Domains)),
    ];
    rows.extend(headed("costs-scope-vendors", vendors.collect()));
    rows.extend(headed("costs-scope-missing", missing.into_iter().filter(|row| row.count > 0).collect()));
    rows
}

fn sections(shown: &[&Line], state: &State, lang: &str) -> Vec<CostGroup> {
    [
        (CostSection::Expired, "costs-section-expired"),
        (CostSection::Soon, "costs-section-soon"),
        (CostSection::Later, "costs-section-later"),
        (CostSection::None, "costs-section-none"),
    ]
    .into_iter()
    .map(|(section, title)| CostGroup {
        section,
        title: text(title, lang),
        collapsed: state.collapsed.contains(&section),
        rows: shown
            .iter()
            .filter(|line| line.section() == section)
            .map(|line| line.row(state, lang))
            .collect(),
    })
    .filter(|group| !group.rows.is_empty())
    .collect()
}

fn order<'a>(state: &'a State, a: &Line<'a>, b: &Line<'a>) -> Ordering {
    let ascending = state.context.sort.ascending;
    let named = |a: &str, b: &str| natural(&a.to_lowercase(), &b.to_lowercase());
    let vendor = |line: &Line| Some(line.entry.vendor.clone()).filter(|vendor| !vendor.is_empty());
    let price = |line: &Line<'a>| line.entry.price.as_ref().map(|price| exchanged(state, price, Fine::of(price)));
    let yearly = |line: &Line<'a>| line.yearly().map(|(price, yearly)| exchanged(state, price, yearly));
    let amounts = |a: Option<(&'a str, Fine)>, b: Option<(&'a str, Fine)>| {
        let group = |(code, _)| (state.context.target.is_none_or(|target| target.code != code), money::listing(code), code);
        let by_currency = a.zip(b).map_or(Ordering::Equal, |(a, b)| group(a).cmp(&group(b)));
        by_currency.then_with(|| ranked(a, b, ascending, |a, b| a.1.cmp(&b.1)))
    };
    let primary = match state.context.key {
        SortKey::Name => ranked(Some(&a.entry.name), Some(&b.entry.name), ascending, |a, b| named(a, b)),
        SortKey::Vendor => ranked(vendor(a), vendor(b), ascending, |a, b| named(a, b)),
        SortKey::Price => amounts(price(a), price(b)),
        SortKey::Monthly => amounts(yearly(a), yearly(b)),
        SortKey::Due => ranked(a.standing.date, b.standing.date, ascending, Date::cmp),
    };
    primary.then_with(|| named(&a.entry.name, &b.entry.name)).then(a.cost.id.cmp(&b.cost.id))
}

fn ranked<T>(a: Option<T>, b: Option<T>, ascending: bool, compare: impl Fn(&T, &T) -> Ordering) -> Ordering {
    match (a, b) {
        (Some(a), Some(b)) if ascending => compare(&a, &b),
        (Some(a), Some(b)) => compare(&b, &a),
        (a, b) => b.is_some().cmp(&a.is_some()),
    }
}

fn summary(shown: &[&Line], state: &State, lang: &str) -> (Vec<CostSum>, CostNote) {
    let context = &state.context;
    let counted_lines: Vec<Counted> = shown
        .iter()
        .map(|line| Counted {
            price: line.entry.price.as_ref(),
            cycle: &line.entry.cycle,
            days: line.standing.days.or(line.standing.lost.then_some(-1)),
        })
        .collect();
    let totals = money::totals(&counted_lines, state.rates(), context.target.map(|target| target.code));
    let sum = |title, amounts: &[(&str, i64)], note| CostSum {
        title: text(title, lang),
        value: match amounts {
            [] => amount(0, context.home, lang),
            amounts => amounts.iter().map(|(code, minor)| amount(*minor, code, lang)).collect::<Vec<_>>().join(" + "),
        },
        note,
        compact: amounts.len() > 1,
    };
    let expired = (totals.expired > 0).then(|| counted("costs-expired-included", totals.expired.into(), lang));
    let sums = vec![
        sum("costs-yearly", &totals.yearly, None),
        sum("costs-monthly", &totals.monthly, None),
        sum("costs-soon", &totals.soon, expired),
    ];
    let folding = state.rates().zip(context.target);
    let used: HashSet<&str> = state
        .costs
        .iter()
        .filter_map(|cost| Some(cost.entry.price.as_ref()?.currency.as_str()))
        .collect();
    let listed = |code: &str| code == context.home || used.contains(code) || context.target.is_some_and(|target| target.code == code);
    let note = CostNote {
        rates: match folding {
            None => muted(text("costs-own-currencies", lang)),
            Some((rates, _)) => {
                let (id, tone) = match state.rates_failed {
                    None => ("costs-rates", CostTone::Muted),
                    Some(_) => ("costs-rates-stale", CostTone::Warning),
                };
                let text = Text::new(id).arg("date", Arg::Str(rates.day.to_string())).render(lang);
                CostText { text, tone }
            }
        },
        skipped: skipped(&totals, lang),
        currency: folding.map_or_else(
            || text("costs-currency-none", lang),
            |(_, target)| Text::new("costs-currency").arg("currency", Arg::Str(text(target.name, lang))).render(lang),
        ),
        choices: currency_choices(context.target, listed, lang),
    };
    (sums, note)
}

fn skipped(totals: &Totals, lang: &str) -> Option<String> {
    let mut items: Vec<String> = totals
        .unrated
        .iter()
        .map(|(code, minor)| {
            let yearly = Text::new("costs-price-year").arg("price", Arg::Str(amount(*minor, code, lang))).render(lang);
            Text::new("costs-unrated").arg("amount", Arg::Str(yearly)).render(lang)
        })
        .collect();
    for (id, count) in [("costs-unpriced", totals.unpriced), ("costs-once-count", totals.once)] {
        if count > 0 {
            items.push(counted(id, count.into(), lang));
        }
    }
    let list = joined(items, lang)?;
    Some(Text::new("costs-skipped").arg("items", Arg::Str(list)).render(lang))
}

pub(super) fn joined(items: impl IntoIterator<Item = String>, lang: &str) -> Option<String> {
    items.into_iter().reduce(|left, right| {
        Text::new("tray-counts-list")
            .arg("left", Arg::Str(left))
            .arg("right", Arg::Str(right))
            .render(lang)
    })
}

fn converted<'a>(state: &'a State, price: &Price, sum: Fine) -> Option<(&'a str, Fine)> {
    let (rates, target): (_, &Currency) = state.rates().zip(state.context.target)?;
    Some((target.code, rates.convert(sum, &price.currency, target.code)?))
}

fn exchanged<'a>(state: &'a State, price: &'a Price, sum: Fine) -> (&'a str, Fine) {
    converted(state, price, sum).unwrap_or((&price.currency, sum))
}

pub(super) fn host_texts(state: &State) -> HashMap<Uuid, CostText> {
    let mut lines: Vec<Line> = state.costs.iter().map(|cost| Line::new(cost, state)).collect();
    lines.sort_by_key(|line| line.standing.days);
    let mut texts = HashMap::new();
    for line in &lines {
        let Some(left) = line.left(state.context.lang) else { continue };
        for host in &line.entry.hosts {
            texts.entry(*host).or_insert_with(|| left.clone());
        }
    }
    texts
}

pub(super) fn host_costs(state: &State, connection: &str, lang: &str) -> Option<HostCosts> {
    if !state.loaded {
        return None;
    }
    let id = Uuid::parse_str(connection).ok();
    let mut lines: Vec<Line> = state
        .costs
        .iter()
        .filter(|cost| id.is_some_and(|id| cost.entry.hosts.contains(&id)))
        .map(|cost| Line::new(cost, state))
        .collect();
    lines.sort_by_key(|line| (line.standing.date.is_none() && !line.standing.lost, line.standing.date));
    let shared = |line: &Line| match line.entry.hosts.len() {
        1 => String::new(),
        hosts => Text::new("costs-host-shared")
            .arg("name", Arg::Str(line.entry.name.clone()))
            .arg("count", Arg::Num(hosts as i64))
            .render(lang),
    };
    let named = |line: &Line| if lines.len() > 1 { line.entry.name.clone() } else { String::new() };
    Some(HostCosts {
        meta: match lines.as_slice() {
            [] => text("costs-host-none", lang),
            [line] => shared(line),
            lines => lines.len().to_string(),
        },
        entries: lines
            .iter()
            .map(|line| HostCost {
                id: line.cost.id.to_string(),
                name: named(line),
                facts: [Some(line.due_fact(lang)), line.price_fact(lang), line.vendor_fact(lang)]
                    .into_iter()
                    .flatten()
                    .collect(),
            })
            .collect(),
    })
}

pub(super) fn deletion(state: &State, id: &str, lang: &str) -> Option<CostDeletion> {
    let id = Uuid::parse_str(id).ok()?;
    let entry = &state.costs.iter().find(|cost| cost.id == id)?.entry;
    Some(CostDeletion {
        title: Text::new("costs-delete").arg("name", Arg::Str(entry.name.clone())).render(lang),
        text: match entry.kind {
            core::CostKind::Host => text("costs-delete-host", lang),
            core::CostKind::Domain => text("costs-delete-domain", lang),
        },
    })
}

pub(super) fn per_cycle(cycle: &Cycle, price: String, lang: &str) -> String {
    let (id, count) = match *cycle {
        Cycle::Once => return price,
        Cycle::Usage => ("costs-price-usage", 1),
        Cycle::Every { count, unit } => match (count, unit) {
            (1, CycleUnit::Month) => ("costs-price-month", 1),
            (3, CycleUnit::Month) => ("costs-price-quarter", 1),
            (6, CycleUnit::Month) => ("costs-price-half-year", 1),
            (1, CycleUnit::Year) => ("costs-price-year", 1),
            (count, CycleUnit::Day) => ("costs-price-days", count),
            (count, CycleUnit::Month) => ("costs-price-months", count),
            (count, CycleUnit::Year) => ("costs-price-years", count),
        },
    };
    Text::new(id).arg("price", Arg::Str(price)).arg("count", Arg::Num(count.into())).render(lang)
}

pub(super) fn amount(minor: i64, code: &str, lang: &str) -> String {
    currency(code).map_or_else(|| code.to_owned(), |currency| show(minor, currency, lang))
}

fn fact(title: &'static str, value: String, lang: &str) -> CostFact {
    CostFact {
        title: text(title, lang),
        value,
        tone: CostTone::Plain,
        tail: None,
    }
}

pub(super) fn text(id: &'static str, lang: &str) -> String {
    Text::new(id).render(lang)
}

fn counted(id: &'static str, count: i64, lang: &str) -> String {
    Text::new(id).arg("count", Arg::Num(count)).render(lang)
}

fn plain(text: String) -> CostText {
    CostText { text, tone: CostTone::Plain }
}

pub(super) fn muted(text: String) -> CostText {
    CostText { text, tone: CostTone::Muted }
}

pub(super) fn alert(text: String) -> CostText {
    CostText { text, tone: CostTone::Alert }
}
