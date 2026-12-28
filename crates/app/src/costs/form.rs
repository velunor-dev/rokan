//! The windows that add, edit and renew costs.
//!
//! The windows send what is typed as it is; what it means and what is wrong with it is decided here. A problem is shown
//! once its field was left or saving was tried. While a form is saved it does not change, close or give way to another.
//! A field may send its text again when it gets the focus. The same text does not count as typed.
//! There may be a date for each domain to add, so a wrong one is named in its row. A list that was cut off always says so.
//!
//! A save holds `turn` and changes the record as it is then, because a registry may have answered since the window was
//! opened. The date a window shows is not stored again unless it, the cycle or its source was changed: it may have been
//! counted on from an earlier start. For the same reason an untouched vendor is left alone, and so is an untouched price,
//! which may have a currency that only a newer version knows. A host that was deleted meanwhile is not linked again.
//!
//! The lines of domains are read READ_AFTER the last change of the text, and at once when the field is left or the
//! form is saved. `lookup` asks for the rows before everything else and gives the answers to them. A new record takes
//! over the answer of its row, so nothing is asked twice. A row without one is saved too: its record is asked for like
//! any other. Removing a row takes its lines out of the text, or the next reading would bring it back.
//!
//! In the grace period of a registry there is nothing to enter for a renewal, so it is confirmed without a window. One
//! appears only when that fails.
//!
//! A record that was just entered, or got another date, counts as reminded of up to now.

use super::due::{self, Standing};
use super::local::{FaultKind, Looked, Mark};
use super::lookup::spelled;
use super::money::{self, AmountProblem, CURRENCIES, currency, parse_amount, typed};
use super::settings::price_currencies;
use super::view::{Line, alert, amount, muted, ranked_vendors, text};
use super::{CostAction, CostText, Currency, CurrencyChoice, Inner, State};
use crate::app::ModelId;
use crate::calendar::parse_date;
use crate::errors::error_text;
use crate::hosts::Catalogue;
use crate::i18n::{Arg, Text};
use jiff::civil::Date;
use rokan_core::costs::{self as core, Cost, CostEntry, Cycle, CycleUnit, Due, Price, Registry};
use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;
use uuid::Uuid;

const NAME: usize = 128;
const NOTES: usize = 2000;
const DOMAINS: usize = 100;
const READ_AFTER: Duration = Duration::from_millis(600);

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum CostFormStart {
    Host { connection: Option<String> },
    Domains,
    Edit { id: String },
    Renew { id: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum CostFormKind {
    Host,
    Domains,
    Domain,
    Renew,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CostForm {
    pub kind: CostFormKind,
    pub title: String,
    pub save: String,
    pub hosts: Vec<CostHostChoice>,
    pub domains: String,
    pub results: Vec<CostResult>,
    pub lookup_note: Option<String>,
    pub name: String,
    pub vendor: String,
    pub vendors: Vec<String>,
    pub vendor_hint: Option<String>,
    pub amount: String,
    pub amount_label: String,
    pub currency: String,
    pub currencies: Vec<CurrencyChoice>,
    pub cycle: CostCycle,
    pub every: String,
    pub unit: CostUnit,
    pub yearly: Option<String>,
    pub due: Option<String>,
    pub due_note: Option<String>,
    pub source: Option<CostDueSource>,
    pub auto_renew: Option<bool>,
    pub notes: String,
    pub problems: Vec<CostProblem>,
    pub error: Option<String>,
    pub can_save: bool,
    pub saving: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CostHostChoice {
    pub connection: String,
    pub name: String,
    pub chosen: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum CostCycle {
    Month,
    Quarter,
    HalfYear,
    Year,
    TwoYears,
    ThreeYears,
    Custom,
    Once,
    Usage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum CostUnit {
    Day,
    Month,
    Year,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum CostDueSource {
    Registry,
    Manual,
}

/// One domain to add. `due` is the date of the registry and `date` the text of a field to enter one.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CostResult {
    pub name: String,
    pub text: CostText,
    pub due: Option<String>,
    pub date: Option<String>,
    pub busy: bool,
    pub removable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CostProblem {
    pub field: CostField,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum CostField {
    Domains,
    Name,
    Vendor,
    Amount,
    Every,
    Due,
    Notes,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum CostFormChange {
    Host { connection: String, on: bool },
    Domains { text: String },
    ResultDate { name: String, text: String },
    Remove { name: String },
    Name { text: String },
    Vendor { text: String },
    Amount { text: String },
    Currency { code: String },
    Cycle { cycle: CostCycle },
    Every { text: String },
    Unit { unit: CostUnit },
    Due { text: String },
    Source { source: CostDueSource },
    AutoRenew { on: bool },
    Notes { text: String },
    Left { field: CostField },
}

const PRESETS: [(CostCycle, u16, CostUnit); 6] = [
    (CostCycle::Month, 1, CostUnit::Month),
    (CostCycle::Quarter, 3, CostUnit::Month),
    (CostCycle::HalfYear, 6, CostUnit::Month),
    (CostCycle::Year, 1, CostUnit::Year),
    (CostCycle::TwoYears, 2, CostUnit::Year),
    (CostCycle::ThreeYears, 3, CostUnit::Year),
];

pub(super) struct Form {
    serial: u64,
    kind: CostFormKind,
    record: Option<Uuid>,
    hosts: Vec<Uuid>,
    name: String,
    name_typed: bool,
    vendor: String,
    vendor_before: String,
    amount: String,
    currency: &'static Currency,
    price_typed: bool,
    cycle: CostCycle,
    every: String,
    unit: CostUnit,
    due: String,
    due_before: Option<Date>,
    source: Option<CostDueSource>,
    confirms: bool,
    auto_renew: bool,
    notes: String,
    domains: String,
    changes: u64,
    read: u64,
    rows: Vec<Row>,
    cut: bool,
    left: Vec<CostField>,
    hidden: bool,
    saving: bool,
    error: Option<Text>,
}

struct Row {
    name: String,
    ascii: Option<String>,
    date: String,
    answer: Option<(Looked, Option<Registry>)>,
}

#[derive(PartialEq)]
enum Fate {
    Invalid,
    Recorded,
    Missing,
    Added,
}

struct Draft {
    price: Option<Price>,
    cycle: Option<Cycle>,
    due: Option<Date>,
    problems: Vec<(CostField, Text)>,
}

type Change = (Option<Uuid>, CostEntry, Option<Looked>);

fn split(cycle: Cycle) -> (CostCycle, u16, CostUnit) {
    let (count, unit) = match cycle {
        Cycle::Once => return (CostCycle::Once, 1, CostUnit::Month),
        Cycle::Usage => return (CostCycle::Usage, 1, CostUnit::Month),
        Cycle::Every { count, unit } => (count, unit),
    };
    let unit = match unit {
        CycleUnit::Day => CostUnit::Day,
        CycleUnit::Month => CostUnit::Month,
        CycleUnit::Year => CostUnit::Year,
    };
    let preset = PRESETS.into_iter().find(|preset| (preset.1, preset.2) == (count, unit));
    preset.unwrap_or((CostCycle::Custom, count, unit))
}

fn tidy_date(text: &mut String) {
    if let Some(date) = parse_date(text) {
        *text = date.to_string();
    }
}

fn single_line(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).collect()
}

fn filled(text: &str) -> Option<&str> {
    Some(text.trim()).filter(|text| !text.is_empty())
}

fn amount_problem(problem: AmountProblem, currency: &Currency) -> Option<Text> {
    Some(match problem {
        AmountProblem::Empty => return None,
        AmountProblem::Invalid => Text::new("costs-form-invalid-amount"),
        AmountProblem::TooLarge => Text::new("costs-form-large-amount"),
        AmountProblem::TooPrecise => Text::new("costs-form-precise-amount")
            .arg("currency", Arg::Str(currency.code.into()))
            .arg("count", Arg::Num(currency.digits.into())),
    })
}

impl Row {
    fn expires(&self) -> bool {
        self.registry().is_some_and(|registry| registry.expires.is_some())
    }

    fn registry(&self) -> Option<&Registry> {
        self.answer.as_ref()?.1.as_ref()
    }

    fn fate(&self, recorded: &HashSet<String>) -> Fate {
        match (&self.ascii, &self.answer) {
            (None, _) => Fate::Invalid,
            (Some(ascii), _) if recorded.contains(ascii) => Fate::Recorded,
            (_, Some((looked, _))) if looked.fault == Some(FaultKind::NotFound) => Fate::Missing,
            _ => Fate::Added,
        }
    }
}

impl Form {
    fn new(serial: u64, kind: CostFormKind, home: &str) -> Form {
        let cycle = if kind == CostFormKind::Host { CostCycle::Month } else { CostCycle::Year };
        let mut form = Form {
            serial,
            kind,
            record: None,
            hosts: Vec::new(),
            name: String::new(),
            name_typed: false,
            vendor: String::new(),
            vendor_before: String::new(),
            amount: String::new(),
            currency: currency(home).unwrap_or(&CURRENCIES[0]),
            price_typed: false,
            cycle,
            every: String::new(),
            unit: CostUnit::Month,
            due: String::new(),
            due_before: None,
            source: None,
            confirms: false,
            auto_renew: false,
            notes: String::new(),
            domains: String::new(),
            changes: 0,
            read: 0,
            rows: Vec::new(),
            cut: false,
            left: Vec::new(),
            hidden: false,
            saving: false,
            error: None,
        };
        form.choose(cycle);
        form
    }

    fn of(cost: &Cost, state: &State, serial: u64, renews: bool) -> Form {
        let entry = &cost.entry;
        let kind = match entry.kind {
            _ if renews => CostFormKind::Renew,
            core::CostKind::Host => CostFormKind::Host,
            core::CostKind::Domain => CostFormKind::Domain,
        };
        let standing = state.standing(entry);
        let published = published(entry, state);
        let source = published.filter(|_| kind == CostFormKind::Domain).map(|_| match entry.pinned {
            true => CostDueSource::Manual,
            false => CostDueSource::Registry,
        });
        let due = match source {
            _ if renews => Some(due::renewed(entry, state.context.today)),
            Some(CostDueSource::Registry) => published,
            _ => due::entered(entry, state.context.today),
        };
        let (cycle, every, unit) = split(entry.cycle);
        let mut form = Form {
            record: Some(cost.id),
            hosts: entry.hosts.clone(),
            name: entry.name.clone(),
            name_typed: true,
            vendor: entry.vendor.clone(),
            vendor_before: entry.vendor.clone(),
            cycle,
            every: every.to_string(),
            unit,
            due: due.map_or_else(String::new, |due| due.to_string()),
            due_before: due,
            source,
            confirms: renews && standing.unconfirmed,
            auto_renew: entry.auto_renew,
            notes: entry.notes.clone(),
            ..Form::new(serial, kind, state.context.home)
        };
        if let Some(price) = &entry.price
            && let Some(currency) = currency(&price.currency)
        {
            (form.amount, form.currency) = (typed(price.minor, currency), currency);
        }
        form
    }

    pub(super) fn record(&self) -> Option<Uuid> {
        self.record
    }

    pub(super) fn saving(&self) -> bool {
        self.saving
    }

    fn choose(&mut self, cycle: CostCycle) {
        self.cycle = cycle;
        if let Some((_, every, unit)) = PRESETS.into_iter().find(|preset| preset.0 == cycle) {
            (self.every, self.unit) = (every.to_string(), unit);
        }
    }

    fn change(&mut self, change: CostFormChange, hosts: &Catalogue) {
        use CostFormChange::*;
        match change {
            Host { connection, on } => {
                let known = Uuid::parse_str(&connection).ok().filter(|id| hosts.host(*id).is_some());
                let Some(id) = known else { return };
                self.hosts.retain(|host| *host != id);
                if on {
                    self.hosts.push(id);
                }
                if !self.name_typed {
                    let first = self.hosts.first().and_then(|id| hosts.host(*id));
                    self.name = first.map_or_else(String::new, |host| host.name);
                }
            }
            Domains { text } => {
                self.domains = text;
                self.changes += 1;
            }
            ResultDate { name, text } => {
                if let Some(row) = self.rows.iter_mut().find(|row| row.name == name) {
                    row.date = text;
                }
            }
            Remove { name } => {
                let kept = self.domains.lines().filter(|line| self::named(line).0 != name);
                self.domains = kept.collect::<Vec<_>>().join("\n");
                self.read_rows();
            }
            Name { text } => {
                let name = single_line(&text);
                self.name_typed |= name != self.name;
                self.name = name;
            }
            Vendor { text } => self.vendor = single_line(&text).chars().take(NAME).collect(),
            Amount { text } => {
                self.price_typed |= text != self.amount;
                self.amount = text;
            }
            Currency { code } => (self.currency, self.price_typed) = (currency(&code).unwrap_or(self.currency), true),
            Cycle { cycle } => self.choose(cycle),
            Every { text } => self.every = text,
            Unit { unit } => self.unit = unit,
            Due { text } => self.due = text,
            Source { source } => self.source = self.source.map(|_| source),
            AutoRenew { on } => self.auto_renew = on,
            Notes { text } => self.notes = text,
            Left { field } => self.leave(field),
        }
    }

    fn leave(&mut self, field: CostField) {
        self.left.push(field);
        match field {
            CostField::Domains => self.read_rows(),
            CostField::Due => {
                tidy_date(&mut self.due);
                self.rows.iter_mut().for_each(|row| tidy_date(&mut row.date));
            }
            _ => {}
        }
    }

    fn read_rows(&mut self) {
        let mut old = std::mem::take(&mut self.rows);
        (self.read, self.cut) = (self.changes, false);
        for line in self.domains.lines().filter_map(filled) {
            let (name, ascii) = named(line);
            if self.rows.iter().any(|row| row.name == name) {
                continue;
            }
            if self.rows.len() == DOMAINS {
                self.cut = true;
                break;
            }
            let kept = old.iter().position(|row| row.name == name).map(|at| old.swap_remove(at));
            self.rows.push(kept.unwrap_or(Row {
                name,
                ascii,
                date: String::new(),
                answer: None,
            }));
        }
    }

    fn recurring(&self) -> bool {
        !matches!(self.cycle, CostCycle::Once | CostCycle::Usage)
    }

    fn dated(&self) -> bool {
        self.kind != CostFormKind::Domains && self.recurring() && self.source != Some(CostDueSource::Registry) && !self.confirms
    }

    fn period(&self) -> Result<Cycle, u16> {
        let (unit, max) = match self.unit {
            CostUnit::Day => (CycleUnit::Day, 3650),
            CostUnit::Month => (CycleUnit::Month, 120),
            CostUnit::Year => (CycleUnit::Year, 10),
        };
        match self.cycle {
            CostCycle::Once => Ok(Cycle::Once),
            CostCycle::Usage => Ok(Cycle::Usage),
            _ => {
                let count = self.every.trim().parse().ok().filter(|count| (1..=max).contains(count));
                count.map(|count| Cycle::Every { count, unit }).ok_or(max)
            }
        }
    }

    fn draft(&self) -> Draft {
        use CostField::*;
        let mut problems = Vec::new();
        if self.kind == CostFormKind::Domains && self.domains.trim().is_empty() {
            problems.push((Domains, Text::new("costs-form-no-domains")));
        }
        if self.kind == CostFormKind::Host {
            match self.name.trim().chars().count() {
                0 => problems.push((Name, Text::new("costs-form-no-name"))),
                1..=NAME => {}
                _ => problems.push((Name, Text::new("costs-form-long-name"))),
            }
        }
        let price = match parse_amount(&self.amount, self.currency) {
            Ok(minor) => Some(Price {
                minor,
                currency: self.currency.code.into(),
            }),
            Err(problem) => {
                problems.extend(amount_problem(problem, self.currency).map(|text| (Amount, text)));
                None
            }
        };
        let cycle = self
            .period()
            .map_err(|max| problems.push((Every, Text::new("costs-form-invalid-every").arg("max", Arg::Num(max.into())))));
        let typed = filled(&self.due).filter(|_| self.dated());
        let due = typed.and_then(parse_date);
        let needed = self.dated() && (self.kind == CostFormKind::Renew || self.source.is_some());
        if due.is_none() && (typed.is_some() || needed) {
            problems.push((Due, Text::new("costs-form-invalid-date")));
        }
        if self.notes.chars().count() > NOTES {
            problems.push((Notes, Text::new("costs-form-long-notes")));
        }
        Draft {
            price,
            cycle: cycle.ok(),
            due,
            problems,
        }
    }

    fn dates_are_valid(&self, recorded: &HashSet<String>, lookup: bool) -> bool {
        let wrong = |row: &Row| self.has_date(row, recorded, lookup) && bad_date(row);
        !self.rows.iter().any(wrong)
    }

    fn has_date(&self, row: &Row, recorded: &HashSet<String>, lookup: bool) -> bool {
        let open = !row.expires() && (row.answer.is_some() || !lookup);
        self.recurring() && open && row.fate(recorded) == Fate::Added
    }

    fn apply(&self, draft: &Draft, old: &CostEntry, today: Date) -> Option<CostEntry> {
        let mut entry = old.clone();
        let cycle = draft.cycle?;
        if self.price_typed {
            entry.price.clone_from(&draft.price);
        }
        if self.kind == CostFormKind::Renew {
            match (&mut entry.registry, &mut entry.due) {
                (Some(registry), _) if self.confirms => registry.confirmed = registry.expires,
                (_, Some(due)) if draft.due == self.due_before => due.renewed += 1,
                (_, due) => *due = draft.due.map(|start| Due { start, renewed: 0 }),
            }
            return Some(entry);
        }
        if self.kind == CostFormKind::Host {
            entry.name = self.name.trim().into();
            entry.hosts.clone_from(&self.hosts);
        }
        if self.vendor != self.vendor_before {
            entry.vendor = self.vendor.trim().into();
        }
        entry.notes = self.notes.trim().into();
        entry.auto_renew = self.auto_renew && self.recurring();
        entry.cycle = cycle;
        if self.source.is_some() {
            entry.pinned = self.source == Some(CostDueSource::Manual);
        }
        if !self.recurring() {
            (entry.due, entry.pinned) = (None, false);
        } else if self.dated() {
            if (draft.due, entry.pinned, cycle) != (self.due_before, old.pinned, old.cycle) {
                entry.due = draft.due.map(|start| Due { start, renewed: 0 });
            } else if old.auto_renew && !entry.auto_renew {
                due::settle_auto(&mut entry, today);
            }
        }
        Some(entry)
    }

    fn blank(&self) -> CostEntry {
        CostEntry {
            kind: match self.kind {
                CostFormKind::Domains => core::CostKind::Domain,
                _ => core::CostKind::Host,
            },
            name: String::new(),
            hosts: Vec::new(),
            vendor: String::new(),
            price: None,
            cycle: Cycle::Once,
            due: None,
            pinned: false,
            auto_renew: false,
            notes: String::new(),
            registry: None,
        }
    }

    fn domain(&self, row: &Row, blank: &CostEntry) -> CostEntry {
        let registry = row.registry().cloned();
        let registrar = registry.as_ref().and_then(|registry| registry.registrar.clone());
        let vendor = filled(&self.vendor).map(str::to_owned).or(registrar);
        let start = parse_date(&row.date).filter(|_| self.recurring() && !row.expires());
        CostEntry {
            name: row.name.clone(),
            vendor: vendor.unwrap_or_default(),
            due: start.map(|start| Due { start, renewed: 0 }),
            registry,
            ..blank.clone()
        }
    }
}

fn named(line: &str) -> (String, Option<String>) {
    match spelled(line) {
        Some((ascii, unicode)) => (unicode, Some(ascii)),
        None => (line.trim().to_owned(), None),
    }
}

fn bad_date(row: &Row) -> bool {
    filled(&row.date).is_some_and(|date| parse_date(date).is_none())
}

pub(super) fn published(entry: &CostEntry, state: &State) -> Option<Date> {
    Some(due::day(entry.registry.as_ref()?.expires?, &state.context.zone))
}

impl State {
    pub(super) fn standing(&self, entry: &CostEntry) -> Standing {
        due::standing(entry, self.context.today, &self.context.zone)
    }

    pub(super) fn find(&self, id: Uuid) -> Option<&Cost> {
        self.costs.iter().find(|cost| cost.id == id)
    }

    fn recorded(&self) -> HashSet<String> {
        let domains = self.costs.iter().filter(|cost| cost.entry.kind == core::CostKind::Domain);
        domains.filter_map(|cost| Some(spelled(&cost.entry.name)?.0)).collect()
    }

    pub(super) fn open_form(&mut self, start: CostFormStart) {
        if !self.loaded || self.form.as_ref().is_some_and(Form::saving) {
            return;
        }
        let serial = self.serial + 1;
        let home = self.context.home;
        let known = |id: &str| self.find(Uuid::parse_str(id).ok()?);
        let form = match start {
            CostFormStart::Host { connection } => {
                let mut form = Form::new(serial, CostFormKind::Host, home);
                if let Some(connection) = connection {
                    form.change(CostFormChange::Host { connection, on: true }, &self.context.hosts);
                }
                form
            }
            CostFormStart::Domains => Form::new(serial, CostFormKind::Domains, home),
            CostFormStart::Edit { id } => {
                let Some(cost) = known(&id) else { return };
                Form::of(cost, self, serial, false)
            }
            CostFormStart::Renew { id } => {
                let renewable = |cost: &&Cost| Line::new(cost, self).actions().contains(&CostAction::Renew);
                let Some(cost) = known(&id).filter(renewable) else { return };
                Form::of(cost, self, serial, true)
            }
        };
        self.serial = serial;
        self.form = Some(Form { hidden: form.confirms, ..form });
    }

    pub(super) fn unanswered(&self) -> impl Iterator<Item = (&str, &str)> {
        let read = self.form.iter().filter(|form| form.read == form.changes);
        let rows = read.flat_map(|form| &form.rows).filter(|row| row.answer.is_none());
        let recorded = self.form.as_ref().map(|_| self.recorded()).unwrap_or_default();
        rows.filter_map(move |row| Some((row.name.as_str(), row.ascii.as_deref().filter(|ascii| !recorded.contains(*ascii))?)))
    }

    pub(super) fn answer_row(&mut self, ascii: &str, answer: (Looked, Option<Registry>)) -> bool {
        let mut rows = self.form.iter_mut().flat_map(|form| &mut form.rows);
        let row = rows.find(|row| row.answer.is_none() && row.ascii.as_deref() == Some(ascii));
        row.map(|row| row.answer = Some(answer)).is_some()
    }

    fn ready(&self, form: &Form, draft: &Draft, recorded: &HashSet<String>) -> bool {
        let added = || form.rows.iter().any(|row| row.fate(recorded) == Fate::Added);
        let rows = form.kind != CostFormKind::Domains || added() && form.dates_are_valid(recorded, self.context.lookup);
        draft.problems.is_empty() && rows && !form.saving
    }

    fn begin_save(&mut self) -> Option<u64> {
        let form = self.form.as_mut().filter(|form| !form.saving)?;
        for field in [CostField::Domains, CostField::Due] {
            form.leave(field);
        }
        let form = self.form.as_ref()?;
        let draft = form.draft();
        let ready = self.ready(form, &draft, &self.recorded());
        let form = self.form.as_mut()?;
        if !ready {
            form.left.extend(draft.problems.iter().map(|(field, _)| *field));
            return None;
        }
        (form.saving, form.error) = (true, None);
        Some(form.serial)
    }

    fn changes(&self, serial: u64) -> Option<Vec<Change>> {
        let form = self.form.as_ref().filter(|form| form.serial == serial)?;
        let old = form.record.and_then(|id| self.find(id)).map(|cost| cost.entry.clone());
        let old = old.unwrap_or_else(|| form.blank());
        let mut entry = form.apply(&form.draft(), &old, self.context.today)?;
        entry.hosts.retain(|id| old.hosts.contains(id) || self.context.hosts.host(*id).is_some());
        if form.kind != CostFormKind::Domains {
            return Some(vec![(form.record, entry, None)]);
        }
        let recorded = self.recorded();
        let rows = form.rows.iter().filter(|row| row.fate(&recorded) == Fate::Added);
        Some(
            rows.map(|row| (None, form.domain(row, &entry), row.answer.as_ref().map(|answer| answer.0)))
                .collect(),
        )
    }

    fn take(&mut self, cost: Cost, looked: Option<Looked>) {
        let id = cost.id;
        let date = self.standing(&cost.entry).date;
        let known = self.costs.iter().position(|cost| cost.id == id);
        let moved = known.is_none_or(|at| self.standing(&self.costs[at].entry).date != date);
        match known {
            Some(at) => self.costs[at] = cost,
            None => self.costs.push(cost),
        }
        if let Some(looked) = looked {
            self.local.looked.insert(id, looked);
        }
        if moved {
            self.pass_over(id);
        }
    }

    fn pass_over(&mut self, id: Uuid) {
        let Some(entry) = self.find(id).map(|cost| &cost.entry) else { return };
        let standing = self.standing(entry);
        let first = due::first_stage(Some(self.context.window()), &entry.cycle);
        let stage = first.and_then(|first| standing.stage(first, entry.auto_renew, None));
        let stage = stage.map(|stage| Mark { due: standing.date, stage });
        match stage {
            Some(mark) => self.local.marks.insert(id, mark),
            None => self.local.marks.remove(&id),
        };
    }

    pub(super) fn form(&self, lang: &str) -> Option<CostForm> {
        let form = self.form.as_ref().filter(|form| !form.hidden)?;
        let draft = form.draft();
        let recorded = self.recorded();
        let name = || {
            Arg::Str(
                form.record
                    .and_then(|id| self.find(id))
                    .map_or_else(String::new, |cost| cost.entry.name.clone()),
            )
        };
        let title = match form.kind {
            CostFormKind::Renew => Text::new("costs-form-renew").arg("name", name()),
            CostFormKind::Domains => Text::new("costs-form-domains"),
            _ if form.record.is_some() => Text::new("costs-form-edit").arg("name", name()),
            _ => Text::new("costs-form-host"),
        };
        let added = form.rows.iter().filter(|row| row.fate(&recorded) == Fate::Added).count();
        let save = match form.record {
            Some(_) => Text::new("ui-save"),
            None if added > 0 => Text::new("costs-form-add-count").arg("count", Arg::Num(added as i64)),
            None => Text::new("ui-fw-add"),
        };
        let mut problems: Vec<CostProblem> = draft
            .problems
            .iter()
            .filter(|(field, _)| form.left.contains(field))
            .map(|(field, problem)| CostProblem {
                field: *field,
                text: problem.render(lang),
            })
            .collect();
        if form.cut {
            problems.push(CostProblem {
                field: CostField::Domains,
                text: Text::new("costs-form-many-domains").arg("max", Arg::Num(DOMAINS as i64)).render(lang),
            });
        }
        let adds_domains = form.kind == CostFormKind::Domains;
        let yearly = draft.price.as_ref().zip(draft.cycle).filter(|_| form.cycle == CostCycle::Custom);
        let lines: Vec<Line> = self.costs.iter().map(|cost| Line::new(cost, self)).collect();
        Some(CostForm {
            kind: form.kind,
            title: title.render(lang),
            save: save.render(lang),
            hosts: self.host_choices(form),
            domains: form.domains.clone(),
            results: form.rows.iter().map(|row| self.result(form, row, &recorded, lang)).collect(),
            lookup_note: (adds_domains && self.context.lookup).then(|| text("costs-form-lookup-note", lang)),
            name: form.name.clone(),
            vendor: form.vendor.clone(),
            vendors: ranked_vendors(&lines).into_iter().map(|(vendor, _)| vendor.to_owned()).collect(),
            vendor_hint: adds_domains.then(|| text("costs-form-vendor-hint", lang)),
            amount: form.amount.clone(),
            amount_label: match form.cycle {
                _ if form.kind == CostFormKind::Renew => Text::new("costs-form-renew-price")
                    .arg("currency", Arg::Str(form.currency.code.into()))
                    .render(lang),
                CostCycle::Usage => text("costs-form-estimate", lang),
                _ => text("costs-column-price", lang),
            },
            currency: form.currency.code.into(),
            currencies: price_currencies(form.currency, lang),
            cycle: form.cycle,
            every: form.every.clone(),
            unit: form.unit,
            yearly: yearly.and_then(|(price, cycle)| {
                let yearly = money::yearly(price, &cycle)?.rounded();
                let price = Arg::Str(amount(yearly, form.currency.code, lang));
                Some(Text::new("costs-form-yearly").arg("price", price).render(lang))
            }),
            due: match form.source {
                Some(CostDueSource::Registry) if form.recurring() => self.published(form).map(|date| date.to_string()),
                _ => form.dated().then(|| form.due.clone()),
            },
            due_note: self.due_note(form, lang),
            source: form.source.filter(|_| form.recurring()),
            auto_renew: (form.recurring() && form.kind != CostFormKind::Renew).then_some(form.auto_renew),
            notes: form.notes.clone(),
            problems,
            error: form.error.as_ref().map(|error| error.render(lang)),
            can_save: self.ready(form, &draft, &recorded),
            saving: form.saving,
        })
    }

    fn host_choices(&self, form: &Form) -> Vec<CostHostChoice> {
        if form.kind != CostFormKind::Host {
            return Vec::new();
        }
        let chosen: HashSet<String> = form.hosts.iter().map(Uuid::to_string).collect();
        let hosts = self.context.hosts.without(&HashSet::new()).into_iter();
        hosts
            .map(|host| CostHostChoice {
                chosen: chosen.contains(&host.connection),
                connection: host.connection,
                name: host.name,
            })
            .collect()
    }

    fn published(&self, form: &Form) -> Option<Date> {
        published(&self.find(form.record?)?.entry, self)
    }

    fn due_note(&self, form: &Form, lang: &str) -> Option<String> {
        let entry = &self.find(form.record?)?.entry;
        let text = match (form.kind, form.source) {
            (CostFormKind::Renew, _) if form.dated() => {
                let count = |count: u16| Arg::Num(count.into());
                let cycle = match entry.cycle {
                    Cycle::Every { count: n, unit } => match unit {
                        CycleUnit::Day => Text::new("ui-container-duration-day").arg("n", count(n)),
                        CycleUnit::Month => Text::new("ui-container-duration-month").arg("n", count(n)),
                        CycleUnit::Year => Text::new("ui-container-duration-year").arg("n", count(n)),
                    },
                    Cycle::Once | Cycle::Usage => return None,
                };
                Text::new("costs-form-renew-note")
                    .arg("date", Arg::Str(self.standing(entry).date?.to_string()))
                    .arg("cycle", Arg::Str(cycle.render(lang)))
            }
            (_, Some(CostDueSource::Manual)) if form.recurring() => {
                Text::new("costs-form-manual-note").arg("date", Arg::Str(self.published(form)?.to_string()))
            }
            _ => return None,
        };
        Some(text.render(lang))
    }

    fn result(&self, form: &Form, row: &Row, recorded: &HashSet<String>, lang: &str) -> CostResult {
        let lookup = self.context.lookup;
        let fate = row.fate(recorded);
        let has_date = form.has_date(row, recorded, lookup);
        let busy =
            lookup && fate == Fate::Added && row.answer.is_none() && self.asking_for.as_ref().is_some_and(|asking| row.ascii.as_ref() == Some(&asking.ascii));
        let say = |id| muted(text(id, lang));
        let words = match (&fate, &row.answer) {
            (Fate::Invalid, _) => alert(text("costs-result-invalid", lang)),
            (Fate::Recorded, _) => say("costs-result-recorded"),
            (Fate::Missing, _) => alert(text("costs-result-not-found", lang)),
            _ if has_date && bad_date(row) && form.left.contains(&CostField::Due) => alert(text("costs-form-invalid-date", lang)),
            (Fate::Added, None) if !lookup => say("costs-result-not-asked"),
            (Fate::Added, None) if busy => say("costs-result-asking"),
            (Fate::Added, None) => say("costs-result-waiting"),
            (Fate::Added, Some((looked, registry))) => match looked.fault {
                None if row.expires() => muted(registry.as_ref().and_then(|registry| registry.registrar.clone()).unwrap_or_default()),
                None => say("costs-result-unpublished"),
                Some(FaultKind::Refused) => say("costs-result-refused"),
                Some(FaultKind::Unsupported) => say("costs-result-unsupported"),
                Some(FaultKind::Unreadable) => say("costs-result-unreadable"),
                Some(FaultKind::Offline | FaultKind::Limited | FaultKind::NotFound) => say("costs-result-failed"),
            },
        };
        let expires = row.registry().filter(|_| fate == Fate::Added).and_then(|registry| registry.expires);
        CostResult {
            name: row.name.clone(),
            text: words,
            due: expires.map(|expires| due::day(expires, &self.context.zone).to_string()),
            date: has_date.then(|| row.date.clone()),
            busy,
            removable: fate != Fate::Added,
        }
    }
}

impl Inner {
    pub(super) fn open_form(self: &Arc<Self>, start: CostFormStart) {
        let mut confirms = false;
        self.edit(|state| {
            let before = state.serial;
            state.open_form(start);
            let opened = state.serial != before;
            confirms = opened && state.form.as_ref().is_some_and(|form| form.hidden);
            opened
        });
        if confirms {
            self.save_form();
        }
    }

    pub(super) fn edit_form(self: &Arc<Self>, change: CostFormChange) {
        let typing = matches!(change, CostFormChange::Domains { .. });
        let typed = {
            let mut state = self.lock();
            let state = &mut *state;
            let Some(form) = state.form.as_mut().filter(|form| !form.saving) else {
                return;
            };
            form.change(change, &state.context.hosts);
            typing.then_some((form.serial, form.changes))
        };
        self.core.notify_many(&[ModelId::Costs]);
        let Some(typed) = typed else {
            self.asking.notify_one();
            return;
        };
        let inner = Arc::downgrade(self);
        self.core.runtime.spawn(async move {
            tokio::time::sleep(READ_AFTER).await;
            let Some(inner) = inner.upgrade() else { return };
            inner.edit(|state| {
                let form = state
                    .form
                    .as_mut()
                    .filter(|form| (form.serial, form.changes) == typed && form.read != form.changes);
                form.map(Form::read_rows).is_some()
            });
            inner.asking.notify_one();
        });
    }

    pub(super) fn save_form(self: &Arc<Self>) {
        let mut begun = None;
        self.edit(|state| {
            begun = state.begin_save();
            state.form.is_some()
        });
        if let Some(serial) = begun {
            let (inner, working) = (self.clone(), self.core.busy.start());
            self.core.spawn(async move {
                let _working = working;
                inner.write_form(serial).await;
            });
        }
    }

    async fn write_form(&self, serial: u64) {
        let _turn = self.turn.lock().await;
        let Some(at) = self.core.unlocked() else { return };
        let Some(changes) = self.lock().changes(serial) else { return };
        let (costs, looked): (Vec<_>, Vec<_>) = changes.into_iter().map(|(id, entry, looked)| ((id, entry), looked)).unzip();
        let fresh = costs.iter().all(|(id, _)| id.is_none());
        let saved = match costs.is_empty() {
            true => Ok(Vec::new()),
            false => self.core.backend.save_costs(costs).await,
        };
        self.edit(|state| {
            if self.core.unlocked() != Some(at) {
                return false;
            }
            let form = state.form.as_mut().filter(|form| form.serial == serial);
            match saved {
                Err(error) => {
                    let error = error_text(&error);
                    log::error!(target: "ui.error", "key={}", error.id);
                    if let Some(form) = form {
                        (form.saving, form.hidden, form.error) = (false, false, Some(error));
                    }
                }
                Ok(saved) => {
                    match form {
                        Some(form) if saved.is_empty() => form.saving = false,
                        Some(_) => {
                            state.form = None;
                            if fresh {
                                state.selected = saved.first().map(|cost| cost.id);
                            }
                        }
                        None => {}
                    }
                    for (cost, looked) in saved.into_iter().zip(looked) {
                        state.take(cost, looked);
                    }
                    state.settle();
                }
            }
            true
        });
        self.store().await;
        self.wake.notify_one();
    }
}

#[cfg(test)]
#[path = "form_tests.rs"]
mod tests;
