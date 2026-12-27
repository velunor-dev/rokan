//! Amounts, currencies and the reference rates of the European Central Bank.
//!
//! Amounts are whole numbers of the minor unit. `Fine` holds billionths of it, so that sums are
//! rounded once, when they are shown. The largest amount, multiplied by the days of a year and a
//! rate, stays far below the limit of i128.
//!
//! CURRENCIES is also the order in which currencies are listed. The symbols of the yuan and the yen
//! change places in Chinese; the table has those of the other languages. A currency without a
//! common symbol has its code and a space.
//!
//! The commas and spaces of an amount must separate thousands. Otherwise 10,44 would be read as 1044.
//! `typed` writes an amount so that `parse_amount` reads it back.
//!
//! Rates are millionths per euro. A list that was cut off is refused whole, since the totals would
//! leave out the missing currencies. The home currency always has a rate: regions whose currency
//! the bank does not publish get the dollar. For the same reason totals are never converted to one of
//! UNPUBLISHED: every other currency would be left out.
//!
//! The totals name everything they leave out: entries without a price, one-time payments and
//! currencies without a rate, those by what they cost in a year.

use crate::format::{count_in, decimal};
use jiff::civil::Date;
use rokan_core::costs::{Cycle, CycleUnit, Price};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use unic_langid::LanguageIdentifier;

#[derive(Debug, PartialEq)]
pub(crate) struct Currency {
    pub code: &'static str,
    pub digits: u8,
    pub symbol: &'static str,
    pub name: &'static str,
}

const fn entry(code: &'static str, digits: u8, symbol: &'static str, name: &'static str) -> Currency {
    Currency { code, digits, symbol, name }
}

pub(crate) const CURRENCIES: &[Currency] = &[
    entry("CNY", 2, "CN¥", "currency-cny"),
    entry("USD", 2, "$", "currency-usd"),
    entry("EUR", 2, "€", "currency-eur"),
    entry("GBP", 2, "£", "currency-gbp"),
    entry("JPY", 0, "¥", "currency-jpy"),
    entry("HKD", 2, "HK$", "currency-hkd"),
    entry("TWD", 2, "NT$", "currency-twd"),
    entry("KRW", 0, "₩", "currency-krw"),
    entry("SGD", 2, "S$", "currency-sgd"),
    entry("RUB", 2, "₽", "currency-rub"),
    entry("AUD", 2, "A$", "currency-aud"),
    entry("CAD", 2, "C$", "currency-cad"),
    entry("NZD", 2, "NZ$", "currency-nzd"),
    entry("CHF", 2, "CHF ", "currency-chf"),
    entry("SEK", 2, "SEK ", "currency-sek"),
    entry("NOK", 2, "NOK ", "currency-nok"),
    entry("DKK", 2, "DKK ", "currency-dkk"),
    entry("ISK", 0, "ISK ", "currency-isk"),
    entry("PLN", 2, "PLN ", "currency-pln"),
    entry("CZK", 2, "CZK ", "currency-czk"),
    entry("HUF", 2, "HUF ", "currency-huf"),
    entry("RON", 2, "RON ", "currency-ron"),
    entry("UAH", 2, "₴", "currency-uah"),
    entry("KZT", 2, "₸", "currency-kzt"),
    entry("TRY", 2, "₺", "currency-try"),
    entry("ILS", 2, "₪", "currency-ils"),
    entry("AED", 2, "AED ", "currency-aed"),
    entry("INR", 2, "₹", "currency-inr"),
    entry("IDR", 2, "IDR ", "currency-idr"),
    entry("MYR", 2, "MYR ", "currency-myr"),
    entry("PHP", 2, "₱", "currency-php"),
    entry("THB", 2, "฿", "currency-thb"),
    entry("VND", 0, "₫", "currency-vnd"),
    entry("BRL", 2, "R$", "currency-brl"),
    entry("MXN", 2, "MX$", "currency-mxn"),
    entry("ZAR", 2, "ZAR ", "currency-zar"),
];

const UNPUBLISHED: [&str; 6] = ["TWD", "RUB", "UAH", "KZT", "VND", "AED"];

pub(crate) fn currency(code: &str) -> Option<&'static Currency> {
    CURRENCIES.iter().find(|currency| currency.code == code)
}

pub(crate) fn listing(code: &str) -> usize {
    CURRENCIES.iter().position(|currency| currency.code == code).unwrap_or(CURRENCIES.len())
}

pub(crate) fn targets() -> impl Iterator<Item = &'static Currency> {
    CURRENCIES.iter().filter(|currency| !UNPUBLISHED.contains(&currency.code))
}

pub(crate) fn home_currency(locale: &str) -> &'static str {
    let Ok(mut id) = locale.parse::<LanguageIdentifier>() else {
        return "USD";
    };
    id.maximize();
    match id.region.as_ref().map_or("", |region| region.as_str()) {
        "CN" => "CNY",
        "AD" | "AT" | "BE" | "BG" | "CY" | "DE" | "EE" | "ES" | "FI" | "FR" | "GR" | "HR" | "IE" | "IT" | "LT" | "LU" | "LV" | "MC" | "ME" | "MT" | "NL"
        | "PT" | "SI" | "SK" | "SM" | "VA" | "XK" => "EUR",
        "GB" => "GBP",
        "JP" => "JPY",
        "HK" => "HKD",
        "KR" => "KRW",
        "SG" => "SGD",
        "AU" => "AUD",
        "CA" => "CAD",
        "NZ" => "NZD",
        "CH" | "LI" => "CHF",
        "SE" => "SEK",
        "NO" => "NOK",
        "DK" => "DKK",
        "IS" => "ISK",
        "PL" => "PLN",
        "CZ" => "CZK",
        "HU" => "HUF",
        "RO" => "RON",
        "TR" => "TRY",
        "IL" => "ILS",
        "IN" => "INR",
        "ID" => "IDR",
        "MY" => "MYR",
        "PH" => "PHP",
        "TH" => "THB",
        "BR" => "BRL",
        "MX" => "MXN",
        "ZA" => "ZAR",
        _ => "USD",
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AmountProblem {
    Empty,
    Invalid,
    TooPrecise,
    TooLarge,
}

const LARGEST: i64 = 999_999_999;

pub(crate) fn parse_amount(text: &str, currency: &Currency) -> Result<i64, AmountProblem> {
    let text = text.trim();
    if text.is_empty() {
        return Err(AmountProblem::Empty);
    }
    let (whole, fraction) = text.split_once('.').unwrap_or((text, ""));
    let groups: Vec<&str> = whole.split(|c: char| c == ',' || c.is_whitespace()).collect();
    let grouped = groups.len() == 1 || (1..=3).contains(&groups[0].len()) && groups[1..].iter().all(|group| group.len() == 3);
    let whole = groups.concat();
    let digits = usize::from(currency.digits);
    if !grouped || whole.is_empty() || !whole.bytes().chain(fraction.bytes()).all(|b| b.is_ascii_digit()) {
        return Err(AmountProblem::Invalid);
    }
    if fraction.len() > digits {
        return Err(AmountProblem::TooPrecise);
    }
    format!("{whole}{fraction:0<digits$}")
        .parse()
        .ok()
        .filter(|minor| *minor <= LARGEST * unit(currency))
        .ok_or(AmountProblem::TooLarge)
}

pub(crate) fn typed(minor: i64, currency: &Currency) -> String {
    let (unit, digits) = (unit(currency), usize::from(currency.digits));
    match digits {
        0 => minor.to_string(),
        _ => format!("{}.{:0digits$}", minor / unit, minor % unit),
    }
}

pub(crate) fn show(minor: i64, currency: &Currency, lang: &str) -> String {
    let symbol = match currency.code {
        "CNY" if lang == "zh-Hans" => "¥",
        "JPY" if lang == "zh-Hans" => "JP¥",
        _ => currency.symbol,
    };
    let (minor, unit, digits) = (minor.unsigned_abs(), unit(currency) as u64, usize::from(currency.digits));
    let whole = count_in(minor / unit, lang);
    if digits == 0 {
        return format!("{symbol}{whole}");
    }
    format!("{symbol}{whole}{}", decimal(format!(".{:0digits$}", minor % unit), lang))
}

fn unit(currency: &Currency) -> i64 {
    10i64.pow(currency.digits.into())
}

const BILLION: i128 = 1_000_000_000;

#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Fine(i128);

impl Fine {
    pub(crate) fn of(price: &Price) -> Fine {
        Fine(i128::from(price.minor) * BILLION)
    }

    pub(crate) fn monthly(self) -> Fine {
        Fine(divided(self.0, 12))
    }

    pub(crate) fn rounded(self) -> i64 {
        divided(self.0, BILLION) as i64
    }
}

fn divided(amount: i128, by: i128) -> i128 {
    (amount + by / 2) / by
}

pub(crate) fn yearly(price: &Price, cycle: &Cycle) -> Option<Fine> {
    let (times, per) = match *cycle {
        Cycle::Every { count, unit } => {
            let count = i128::from(count);
            match unit {
                CycleUnit::Day => (3_652_425, 10_000 * count),
                CycleUnit::Month => (12, count),
                CycleUnit::Year => (1, count),
            }
        }
        Cycle::Usage => (12, 1),
        Cycle::Once => return None,
    };
    Some(Fine(divided(Fine::of(price).0 * times, per)))
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Rates {
    pub day: Date,
    pub per_euro: BTreeMap<String, i64>,
}

const MILLION: i64 = 1_000_000;

impl Rates {
    pub(crate) fn parse(xml: &[u8]) -> Option<Rates> {
        let text = std::str::from_utf8(xml).ok()?.trim_end().strip_suffix("Envelope>")?;
        let (day, mut rest) = attribute(text, " time=")?;
        let mut per_euro = BTreeMap::from([("EUR".to_owned(), MILLION)]);
        while let Some((code, after)) = attribute(rest, " currency=") {
            let (tag, after) = after.split_once('>')?;
            let (rate, _) = attribute(tag, " rate=")?;
            let rate = (rate.parse::<f64>().ok()? * MILLION as f64).round() as i64;
            if !(1..=MILLION * MILLION).contains(&rate) {
                return None;
            }
            per_euro.insert(code.to_owned(), rate);
            rest = after;
        }
        (per_euro.len() >= 10).then_some(Rates {
            day: day.parse().ok()?,
            per_euro,
        })
    }

    pub(crate) fn convert(&self, amount: Fine, from: &str, to: &str) -> Option<Fine> {
        if from == to {
            return Some(amount);
        }
        let side = |code| Some((i128::from(*self.per_euro.get(code)?), i128::from(unit(currency(code)?))));
        let ((from_rate, from_unit), (to_rate, to_unit)) = (side(from)?, side(to)?);
        Some(Fine(divided(amount.0 * to_rate * to_unit, from_rate * from_unit)))
    }
}

fn attribute<'a>(text: &'a str, name: &str) -> Option<(&'a str, &'a str)> {
    let value = &text[text.find(name)? + name.len()..];
    let quote = value.chars().next().filter(|c| matches!(c, '\'' | '"'))?;
    value[1..].split_once(quote)
}

pub(crate) struct Counted<'a> {
    pub price: Option<&'a Price>,
    pub cycle: &'a Cycle,
    pub days: Option<i64>,
}

#[derive(Default)]
pub(crate) struct Totals<'a> {
    pub yearly: Vec<(&'a str, i64)>,
    pub monthly: Vec<(&'a str, i64)>,
    pub soon: Vec<(&'a str, i64)>,
    pub expired: u32,
    pub unrated: Vec<(&'a str, i64)>,
    pub unpriced: u32,
    pub once: u32,
}

pub(super) const SOON_DAYS: i64 = 30;

pub(crate) fn totals<'a>(items: &[Counted<'a>], rates: Option<&Rates>, to: Option<&'a str>) -> Totals<'a> {
    let target = rates.zip(to);
    let start: BTreeMap<&str, Fine> = target.iter().map(|(_, to)| (*to, Fine::default())).collect();
    let (mut yearly_sums, mut soon, mut unrated) = (start.clone(), start, BTreeMap::new());
    let mut totals = Totals::default();
    for item in items {
        totals.expired += u32::from(item.days.is_some_and(|days| days < 0));
        let price = match item.price {
            _ if *item.cycle == Cycle::Once => {
                totals.once += 1;
                continue;
            }
            None => {
                totals.unpriced += 1;
                continue;
            }
            Some(price) => price,
        };
        let from = price.currency.as_str();
        let converted = |amount| match target {
            Some((rates, to)) => rates.convert(amount, from, to).map(|amount| (to, amount)),
            None => Some((from, amount)),
        };
        if let Some(amount) = yearly(price, item.cycle) {
            match converted(amount) {
                Some((code, amount)) => add(&mut yearly_sums, code, amount),
                None => add(&mut unrated, from, amount),
            }
        }
        if item.days.is_some_and(|days| days <= SOON_DAYS)
            && let Some((code, amount)) = converted(Fine::of(price))
        {
            add(&mut soon, code, amount);
        }
    }
    totals.monthly = listed(&yearly_sums, Fine::monthly);
    totals.yearly = listed(&yearly_sums, |sum| sum);
    totals.soon = listed(&soon, |sum| sum);
    totals.unrated = listed(&unrated, |sum| sum);
    totals
}

fn add<'a>(sums: &mut BTreeMap<&'a str, Fine>, code: &'a str, amount: Fine) {
    sums.entry(code).or_default().0 += amount.0;
}

fn listed<'a>(sums: &BTreeMap<&'a str, Fine>, part: impl Fn(Fine) -> Fine) -> Vec<(&'a str, i64)> {
    let mut listed: Vec<_> = sums.iter().map(|(code, sum)| (*code, part(*sum).rounded())).collect();
    listed.sort_by_key(|(code, _)| listing(code));
    listed
}

#[cfg(test)]
#[path = "money_tests.rs"]
mod tests;
