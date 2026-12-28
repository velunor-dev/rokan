//! The settings of the costs: the first reminder, the lookups and the currency of the totals.
//!
//! They are read from the file of the settings, which may come from a backup, so a value that is not offered counts as
//! none. Without a currency of its own the totals use that of the region of the language;
//! `currencies` gives the one of the region and the one to convert to.

use super::money::{CURRENCIES, Currency, currency, home_currency, targets};
use crate::i18n::{LanguageChoice, Text};
use serde_json::{Map, Value, json};

const REMINDERS: [u16; 4] = [30, 14, 7, 3];
pub(super) const DEFAULT_REMINDER: u16 = 30;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum CostCurrency {
    #[default]
    Region,
    None,
    Code {
        code: String,
    },
}

/// A currency of a price, or one to convert the totals to. Without a code they stay in their own.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CurrencyChoice {
    pub code: Option<String>,
    pub title: String,
    pub chosen: bool,
}

#[derive(Clone)]
pub(crate) struct CostPrefs {
    pub reminder: Option<u16>,
    pub lookup: bool,
    pub currency: CostCurrency,
}

/// The days before the due date that a first reminder can be set to.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn cost_reminders() -> Vec<u16> {
    REMINDERS.to_vec()
}

pub(crate) fn offered_reminder(days: Option<u16>) -> Option<u16> {
    days.map(|days| if REMINDERS.contains(&days) { days } else { DEFAULT_REMINDER })
}

impl CostCurrency {
    pub(crate) fn offered(self) -> CostCurrency {
        match self {
            CostCurrency::Code { code } if targets().all(|currency| currency.code != code) => CostCurrency::Region,
            choice => choice,
        }
    }
}

impl CostPrefs {
    pub(crate) fn currencies(&self, language: &LanguageChoice, locale: &str) -> (&'static str, Option<&'static Currency>) {
        let home = home_currency(match language {
            LanguageChoice::System => locale,
            LanguageChoice::Tag { tag } => tag,
        });
        let target = match &self.currency {
            CostCurrency::Region => currency(home),
            CostCurrency::None => None,
            CostCurrency::Code { code } => currency(code),
        };
        (home, target)
    }

    pub(crate) fn read(doc: &Map<String, Value>) -> CostPrefs {
        let days = doc.get("cost_reminder").and_then(Value::as_u64).and_then(|days| u16::try_from(days).ok());
        let off = doc.get("cost_reminder").is_some_and(|value| value == "off");
        CostPrefs {
            reminder: offered_reminder((!off).then(|| days.unwrap_or(DEFAULT_REMINDER))),
            lookup: doc.get("cost_lookup").and_then(Value::as_bool).unwrap_or(true),
            currency: match doc.get("cost_currency").and_then(Value::as_str) {
                None => CostCurrency::Region,
                Some("none") => CostCurrency::None,
                Some(code) => CostCurrency::Code { code: code.to_owned() }.offered(),
            },
        }
    }

    pub(crate) fn write(&self, doc: &mut Value) {
        doc["cost_reminder"] = self.reminder.map_or_else(|| json!("off"), |days| json!(days));
        doc["cost_lookup"] = json!(self.lookup);
        match &self.currency {
            CostCurrency::Region => {}
            CostCurrency::None => doc["cost_currency"] = json!("none"),
            CostCurrency::Code { code } => doc["cost_currency"] = json!(code),
        }
    }
}

pub(crate) fn currency_choices(target: Option<&Currency>, listed: impl Fn(&str) -> bool, lang: &str) -> Vec<CurrencyChoice> {
    targets()
        .filter(|currency| listed(currency.code))
        .map(|currency| offer(currency, target, lang))
        .chain([CurrencyChoice {
            code: None,
            title: Text::new("costs-currency-none").render(lang),
            chosen: target.is_none(),
        }])
        .collect()
}

pub(super) fn price_currencies(chosen: &Currency, lang: &str) -> Vec<CurrencyChoice> {
    CURRENCIES.iter().map(|currency| offer(currency, Some(chosen), lang)).collect()
}

fn offer(currency: &Currency, chosen: Option<&Currency>, lang: &str) -> CurrencyChoice {
    CurrencyChoice {
        code: Some(currency.code.into()),
        title: format!("{} {}", Text::new(currency.name).render(lang), currency.code),
        chosen: chosen == Some(currency),
    }
}
