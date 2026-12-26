//! Keep the source spelling for unchanged schedules, including aliases, weekday ranges and Sunday 7.
//! These are cron fields in the host's wall clock. The agent validates jobs and computes runs. Explain field errors only after rejection.

use crate::i18n::{self, Arg, Text};
use CronFrequency::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum CronFrequency {
    Minutes,
    Hours,
    Daily,
    Weekly,
    Monthly,
    Yearly,
    Reboot,
    Custom,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CronSchedule {
    pub frequency: CronFrequency,
    pub every: u8,
    pub hour: u8,
    pub minute: u8,
    pub day: u8,
    pub weekdays: Vec<u32>,
    pub original: String,
}

fn number(value: &str, min: u8, max: u8) -> Option<u8> {
    let n = value.parse().ok()?;
    (value.bytes().all(|b| b.is_ascii_digit()) && (min..=max).contains(&n)).then_some(n)
}

pub(super) fn range_error(expression: &str, lang: &str) -> Option<String> {
    let fields = [
        ("manage-cron-minute", 0, 59),
        ("manage-cron-hour", 0, 23),
        ("manage-cron-day", 1, 31),
        ("manage-cron-month", 1, 12),
        ("manage-cron-weekday", 0, 7),
    ];
    let parts = expression.split_ascii_whitespace();
    if parts.clone().count() != fields.len() {
        return None;
    }
    for (index, (part, (name, min, max))) in parts.zip(fields).enumerate() {
        for item in part.split(',') {
            let (range, step) = item.split_once('/').unwrap_or((item, "1"));
            let value = |s: &str| {
                let names = match index {
                    3 => "JAN FEB MAR APR MAY JUN JUL AUG SEP OCT NOV DEC",
                    4 => "SUN MON TUE WED THU FRI SAT",
                    _ => "",
                };
                number(s, min, max).or_else(|| names.split_whitespace().position(|name| name.eq_ignore_ascii_case(s)).map(|n| min + n as u8))
            };
            let error = if step.parse::<usize>() == Ok(0) {
                Some("manage-cron-zero-step")
            } else if let Some((lo, hi)) = range.split_once('-')
                && value(lo).zip(value(hi)).is_some_and(|(lo, hi)| lo > hi)
            {
                Some("manage-cron-reversed")
            } else {
                None
            };
            if let Some(key) = error {
                return Some(
                    Text::new(key)
                        .arg("index", Arg::Num((index + 1) as i64))
                        .arg("name", Arg::Str(Text::new(name).render(lang)))
                        .arg("value", Arg::Str(item.into()))
                        .render(lang),
                );
            }
            let values = range.split('-');
            for value in values {
                if !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit()) && number(value, min, max).is_none() {
                    return Some(
                        Text::new("manage-cron-range")
                            .arg("index", Arg::Num((index + 1) as i64))
                            .arg("name", Arg::Str(Text::new(name).render(lang)))
                            .arg("range", Arg::Str(format!("{min}–{max}")))
                            .arg("value", Arg::Str(value.into()))
                            .render(lang),
                    );
                }
            }
        }
    }
    None
}

fn weekdays(field: &str) -> Option<Vec<u32>> {
    let mut days = Vec::new();
    for part in field.split(',') {
        let (start, end) = part.split_once('-').unwrap_or((part, part));
        let start = number(start, 0, 7)?;
        for day in start..=number(end, start, 7)? {
            let day = u32::from(day % 7);
            if !days.contains(&day) {
                days.push(day);
            }
        }
    }
    Some(days)
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn parse_cron(expression: String) -> CronSchedule {
    let mut schedule = CronSchedule {
        frequency: Custom,
        every: 1,
        hour: 0,
        minute: 0,
        day: 1,
        weekdays: vec![1],
        original: expression,
    };
    schedule.frequency = schedule.parse().unwrap_or(Custom);
    schedule
}

impl CronSchedule {
    fn parse(&mut self) -> Option<CronFrequency> {
        let expression = match self.original.as_str() {
            "@reboot" => return Some(Reboot),
            "@yearly" => return Some(Yearly),
            "@monthly" => "0 0 1 * *",
            "@weekly" => "0 0 * * 0",
            "@daily" => "0 0 * * *",
            "@hourly" => "0 * * * *",
            other => other,
        };
        let fields: Vec<_> = expression.split_ascii_whitespace().collect();
        match fields.as_slice() {
            [step, "*", "*", "*", "*"] if step.starts_with("*/") => {
                self.every = number(&step[2..], 1, 59)?;
                Some(Minutes)
            }
            [minute, step, "*", "*", "*"] if *step == "*" || step.starts_with("*/") => {
                self.every = if *step == "*" { 1 } else { number(&step[2..], 1, 23)? };
                self.minute = number(minute, 0, 59)?;
                Some(Hours)
            }
            [minute, hour, day, "*", dow] => {
                self.minute = number(minute, 0, 59)?;
                self.hour = number(hour, 0, 23)?;
                match (*day, *dow) {
                    ("*", "*") => Some(Daily),
                    ("*", days) => {
                        self.weekdays = weekdays(days)?;
                        Some(Weekly)
                    }
                    (day, "*") => {
                        self.day = number(day, 1, 31)?;
                        Some(Monthly)
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }

    fn days(&self, lang: &str) -> String {
        let names = ["manage-sun", "manage-mon", "manage-tue", "manage-wed", "manage-thu", "manage-fri", "manage-sat"];
        let day = |index: u32| Text::new(names[index as usize]).render(lang);
        if self.weekdays.len() >= 3 && self.weekdays.windows(2).all(|pair| (pair[0] + 1) % 7 == pair[1]) {
            Text::new("manage-day-range")
                .arg("start", Arg::Str(day(self.weekdays[0])))
                .arg("end", Arg::Str(day(self.weekdays[self.weekdays.len() - 1])))
                .render(lang)
        } else {
            i18n::list(&self.weekdays.iter().copied().map(day).collect::<Vec<_>>(), lang)
        }
    }

    pub(super) fn summary(&self, lang: &str) -> String {
        let time = || Arg::Str(format!("{:02}:{:02}", self.hour, self.minute));
        match self.frequency {
            Minutes => Text::new("manage-every-minutes").arg("n", Arg::Num(self.every.into())),
            Hours => Text::new("manage-every-hours")
                .arg("n", Arg::Num(self.every.into()))
                .arg("minute", Arg::Num(self.minute.into())),
            Daily => Text::new("manage-daily").arg("time", time()),
            Weekly => Text::new("manage-weekly").arg("days", Arg::Str(self.days(lang))).arg("time", time()),
            Monthly => Text::new("manage-monthly").arg("day", Arg::Num(self.day.into())).arg("time", time()),
            Yearly => Text::new("manage-yearly"),
            Reboot => Text::new("manage-reboot"),
            Custom => return String::new(),
        }
        .render(lang)
    }
}

pub(super) fn calendar_summary(expression: &str, lang: &str) -> String {
    let named = match expression.trim() {
        "hourly" => "@hourly",
        "daily" | "midnight" => "@daily",
        "weekly" => "0 0 * * 1",
        "monthly" => "@monthly",
        "yearly" | "annually" => "@yearly",
        other => {
            let Some((hours, rest)) = other.strip_prefix("*-*-* ").and_then(|time| time.split_once(':')) else {
                return String::new();
            };
            let minute = rest.strip_suffix(":00").unwrap_or(rest);
            let (Some(minute), Some(hours)) = (
                number(minute, 0, 59),
                hours.split(',').map(|hour| number(hour, 0, 23)).collect::<Option<Vec<_>>>(),
            ) else {
                return String::new();
            };
            let times = hours.iter().map(|hour| format!("{hour:02}:{minute:02}"));
            let times = i18n::list(&times.collect::<Vec<_>>(), lang);
            return Text::new("manage-daily").arg("time", Arg::Str(times)).render(lang);
        }
    };
    parse_cron(named.into()).summary(lang)
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn switch_frequency(mut schedule: CronSchedule, frequency: CronFrequency) -> CronSchedule {
    if frequency == Custom {
        schedule.original = cron_expression(schedule.clone())
    } else if schedule.frequency == Custom {
        schedule = parse_cron(schedule.original)
    }
    if frequency == Hours && schedule.every > 23 {
        schedule.every = 1
    }
    schedule.frequency = frequency;
    schedule
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn cron_expression(schedule: CronSchedule) -> String {
    if schedule.frequency == Custom || parse_cron(schedule.original.clone()) == schedule {
        return schedule.original;
    }
    let CronSchedule {
        every,
        minute,
        hour,
        day,
        weekdays,
        frequency,
        ..
    } = schedule;
    match frequency {
        Minutes => format!("*/{every} * * * *"),
        Hours => format!("{minute} */{every} * * *"),
        Daily => format!("{minute} {hour} * * *"),
        Weekly if !weekdays.is_empty() => {
            let days = weekdays.iter().map(u32::to_string).collect::<Vec<_>>().join(",");
            format!("{minute} {hour} * * {days}")
        }
        Monthly => format!("{minute} {hour} {day} * *"),
        Yearly => "@yearly".into(),
        Reboot => "@reboot".into(),
        Weekly | Custom => String::new(),
    }
}
