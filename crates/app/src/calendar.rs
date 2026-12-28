//! One month for the calendar of a date field: six weeks with the days around it, so its height never changes.
//!
//! A calendar opens at the day its field names, however that is written, or at the current one, and shows the month of
//! the day it is at. A month without that day is entered at its last one.

use crate::costs::today;
use crate::i18n::{self, Arg, Text};
use jiff::Span;
use jiff::civil::Date;
use rokan_core::zone;

const DAYS: i64 = 42;

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CalendarMonth {
    pub title: String,
    pub weekdays: Vec<String>,
    pub days: Vec<CalendarDay>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CalendarDay {
    pub date: String,
    pub text: String,
    pub inside: bool,
    pub today: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CalendarPlace {
    pub year: i16,
    pub month: i8,
    pub date: String,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn calendar_place(text: String) -> CalendarPlace {
    place(&text, today(&zone::system()))
}

fn place(text: &str, today: Date) -> CalendarPlace {
    at(parse_date(text).unwrap_or(today))
}

/// `date` is one of a `CalendarDay` or a `CalendarPlace`.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn calendar_move(date: String, months: i32, days: i32) -> CalendarPlace {
    let date = date.parse().unwrap_or_else(|_| today(&zone::system()));
    at(date.saturating_add(Span::new().months(months).days(days)))
}

fn at(date: Date) -> CalendarPlace {
    CalendarPlace {
        year: date.year(),
        month: date.month(),
        date: date.to_string(),
    }
}

pub(crate) fn parse_date(text: &str) -> Option<Date> {
    let parts: Vec<&str> = text.trim().split(['-', '/', '.']).collect();
    let [year, month, day] = parts[..] else { return None };
    let date = Date::new(year.parse().ok()?, month.parse().ok()?, day.parse().ok()?).ok()?;
    (2000..=2100).contains(&date.year()).then_some(date)
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn calendar_month(year: i16, month: i8) -> CalendarMonth {
    month_in(year, month, today(&zone::system()), i18n::current_tag())
}

fn month_in(year: i16, month: i8, today: Date, lang: &str) -> CalendarMonth {
    let first = Date::new(year, month, 1).unwrap_or(today.first_of_month());
    let sunday_first = matches!(lang, "en" | "ja" | "ko");
    let before = match sunday_first {
        true => first.weekday().to_sunday_zero_offset(),
        false => first.weekday().to_monday_zero_offset(),
    };
    let start = first.saturating_sub(Span::new().days(i64::from(before)));
    let days: Vec<Date> = (0..DAYS).map(|n| start.saturating_add(Span::new().days(n))).collect();
    let weekday = |day: &Date| {
        let day = Arg::Num(day.weekday().to_monday_one_offset().into());
        Text::new("calendar-weekday").arg("day", day).render(lang)
    };
    CalendarMonth {
        title: Text::new("calendar-title")
            .arg("year", Arg::Str(first.year().to_string()))
            .arg("month", Arg::Num(first.month().into()))
            .render(lang),
        weekdays: days[..7].iter().map(weekday).collect(),
        days: days
            .iter()
            .map(|day| CalendarDay {
                date: day.to_string(),
                text: day.day().to_string(),
                inside: day.first_of_month() == first,
                today: *day == today,
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::civil::date;

    #[test]
    fn a_calendar_opens_at_the_day_of_its_field() {
        let today = date(2026, 12, 25);
        for (text, year, month, day) in [
            ("2028-2-3", 2028, 2, "2028-02-03"),
            (" 2028/02/29 ", 2028, 2, "2028-02-29"),
            ("2028.02.03", 2028, 2, "2028-02-03"),
            ("2028-02-30", 2026, 12, "2026-12-25"),
            ("", 2026, 12, "2026-12-25"),
        ] {
            let expected = CalendarPlace { year, month, date: day.into() };
            assert_eq!(place(text, today), expected, "{text}");
        }
    }

    #[test]
    fn a_calendar_moves_by_days_and_months() {
        for (from, months, days, to) in [
            ("2027-02-10", 0, 1, "2027-02-11"),
            ("2027-01-01", 0, -1, "2026-12-31"),
            ("2026-12-31", 0, 1, "2027-01-01"),
            ("2027-02-01", 0, -7, "2027-01-25"),
            ("2027-05-31", 0, 7, "2027-06-07"),
            ("2027-01-31", 1, 0, "2027-02-28"),
            ("2027-02-28", 1, 0, "2027-03-28"),
            ("2028-01-03", -1, 0, "2027-12-03"),
            ("2100-12-31", 0, 1, "2101-01-01"),
        ] {
            assert_eq!(calendar_move(from.into(), months, days), at(to.parse().unwrap()), "{from}");
        }
    }

    #[test]
    fn calendar_months() {
        let today = date(2027, 2, 14);
        for (year, month, lang, title, first, last, inside) in [
            (2027, 2, "zh-Hans", "2027 年 2 月", "一 2027-02-01", "2027-03-14", 28),
            (2027, 2, "ru", "Февраль 2027", "Пн 2027-02-01", "2027-03-14", 28),
            (2027, 2, "en", "February 2027", "Sun 2027-01-31", "2027-03-13", 28),
            (2028, 2, "ja", "2028年2月", "日 2028-01-30", "2028-03-11", 29),
            (2028, 2, "ko", "2028년 2월", "일 2028-01-30", "2028-03-11", 29),
            (2026, 12, "zh-Hans", "2026 年 12 月", "一 2026-11-30", "2027-01-10", 31),
        ] {
            let shown = month_in(year, month, today, lang);
            let start = format!("{} {}", shown.weekdays[0], shown.days[0].date);
            assert_eq!((shown.title.as_str(), start.as_str(), shown.days[41].date.as_str()), (title, first, last));
            assert_eq!((shown.days.len(), shown.weekdays.len()), (42, 7));
            assert_eq!(shown.days.iter().filter(|day| day.inside).count(), inside, "{title}");
        }
        let days = month_in(2027, 2, today, "zh-Hans").days;
        let marked: Vec<_> = days.iter().filter(|day| day.today).map(|day| (day.text.as_str(), day.inside)).collect();
        assert_eq!(marked, [("14", true)]);
    }
}
