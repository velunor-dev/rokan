//! Display formatting for Unix seconds, durations, counts, byte sizes, rates and permille.
//! Pass the snapshot language, reference time and zone for consistent calendar boundaries.
//! `file_bytes` (backup files, log files, site traffic) follows ByteCountFormatter.file; `bytes` uses powers of 1024.
//! parse_expiry is the inverse of date_time: a local minute that is invalid or falls in a daylight-saving gap
//! comes back as a different wall time and is rejected; a minute the fall-back hour repeats means its first instant.
//! days_later adds calendar days, keeping the wall clock.
//! lost_share rounds, but a loss is never none of `whole` and a reply never all of it.
//! relative_time reads a time up to CLOCK_SKEW (5 minutes) ahead of now as "just now": a server stamp right after an
//! upload can be slightly ahead of this machine's clock. Further ahead it shows the full date and time.

use crate::i18n::{self, Arg, Text};
use jiff::{Span, Timestamp, civil::DateTime, tz::TimeZone};
use rokan_core::zone;
use std::iter;

#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum ExportFile {
    Backup,
    Diagnostic,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn export_name(file: ExportFile) -> String {
    let at = zone::local().map(|tz| Timestamp::now().to_zoned_datetime(tz));
    export_name_in(file, at.as_ref())
}

pub fn export_name_in(file: ExportFile, local: Option<&jiff::ZonedDateTime>) -> String {
    match (file, local) {
        (ExportFile::Backup, Some(at)) => at.strftime("Rokan Backup %Y-%m-%d.rokanbackup").to_string(),
        (ExportFile::Diagnostic, Some(at)) => at.strftime("Rokan-diagnostic-%Y%m%d-%H%M.log").to_string(),
        (ExportFile::Backup, None) => "Rokan Backup.rokanbackup".into(),
        (ExportFile::Diagnostic, None) => "Rokan-diagnostic.log".into(),
    }
}

const INVALID: &str = "—";
const CLOCK_SKEW: i64 = 300;

#[cfg_attr(feature = "uniffi", uniffi::export(default(now = None)))]
pub fn relative_time(seconds: i64, now: Option<i64>) -> String {
    let now = now.unwrap_or_else(|| Timestamp::now().as_second());
    zone::local().map_or_else(|| INVALID.into(), |tz| relative_time_in(seconds, now, &tz, i18n::current_tag()))
}

pub fn relative_time_in(ts: i64, now: i64, tz: &TimeZone, lang: &str) -> String {
    let (Ok(then), Ok(now_ts)) = (Timestamp::from_second(ts), Timestamp::from_second(now)) else {
        return INVALID.to_owned();
    };
    if ts > now + CLOCK_SKEW {
        return date_time(ts, tz);
    }
    let ago = (now - ts).max(0);
    let then = then.to_zoned_datetime(tz.clone());
    let today = now_ts.to_zoned_datetime(tz.clone()).date();
    let text = if ago < 60 {
        Text::new("time-just-now")
    } else if ago < 3600 {
        Text::new("time-minutes-ago").arg("n", Arg::Num(ago / 60))
    } else if then.date() == today {
        Text::new("time-hours-ago").arg("n", Arg::Num(ago / 3600))
    } else if today.yesterday().is_ok_and(|yesterday| yesterday == then.date()) {
        Text::new("time-yesterday").arg("time", Arg::Str(then.strftime("%H:%M").to_string()))
    } else if then.year() == today.year() {
        Text::new("date-month-day")
            .arg("month", Arg::Num(then.month().into()))
            .arg("day", Arg::Num(then.day().into()))
    } else {
        return then.strftime("%Y-%m-%d").to_string();
    };
    text.render(lang)
}

#[derive(Clone, Copy, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum DateStyle {
    Modified,
    Collected,
    Scheduled,
    LogFile,
    Calendar,
}

#[cfg_attr(feature = "uniffi", uniffi::export(default(now = None)))]
pub fn display_date(seconds: i64, style: DateStyle, now: Option<i64>) -> String {
    let now = now.unwrap_or_else(|| Timestamp::now().as_second());
    zone::local().map_or_else(|| INVALID.into(), |tz| display_date_in(seconds, now, &tz, i18n::current_tag(), style))
}

pub fn short_date_time_in(ts: i64, now: i64, tz: &TimeZone, lang: &str) -> String {
    display_date_in(ts, now, tz, lang, DateStyle::Modified)
}

pub(crate) fn display_date_in(ts: i64, now: i64, tz: &TimeZone, lang: &str, style: DateStyle) -> String {
    let (Ok(then), Ok(now)) = (Timestamp::from_second(ts), Timestamp::from_second(now)) else {
        return INVALID.to_owned();
    };
    let then = then.to_zoned_datetime(tz.clone());
    let today = now.to_zoned_datetime(tz.clone()).date();
    let day = then.date();
    let time = || then.strftime("%H:%M").to_string();
    let relative = |id| Text::new(id).arg("time", Arg::Str(time())).render(lang);
    match style {
        DateStyle::Calendar => calendar_date(ts, now.as_second(), tz),
        DateStyle::LogFile if day == today => time(),
        DateStyle::Collected => then.strftime("%m-%d %H:%M").to_string(),
        _ if day == today => relative("time-today"),
        DateStyle::Scheduled if today.tomorrow().ok() == Some(day) => relative("time-tomorrow"),
        DateStyle::Modified | DateStyle::LogFile if today.yesterday().ok() == Some(day) => relative("time-yesterday"),
        DateStyle::LogFile => then.strftime("%m-%d").to_string(),
        DateStyle::Modified if then.year() != today.year() => then.strftime("%Y-%m-%d").to_string(),
        _ => then.strftime("%m-%d %H:%M").to_string(),
    }
}

pub fn calendar_date(ts: i64, now: i64, tz: &TimeZone) -> String {
    let (Ok(then), Ok(now)) = (Timestamp::from_second(ts), Timestamp::from_second(now)) else {
        return INVALID.to_owned();
    };
    let then = then.to_zoned_datetime(tz.clone());
    let same_year = then.year() == now.to_zoned_datetime(tz.clone()).year();
    then.strftime(if same_year { "%m-%d" } else { "%Y-%m-%d" }).to_string()
}

pub fn date_time(ts: i64, tz: &TimeZone) -> String {
    Timestamp::from_second(ts).map_or_else(
        |_| INVALID.to_owned(),
        |ts| ts.to_zoned_datetime(tz.clone()).strftime("%Y-%m-%d %H:%M").to_string(),
    )
}

#[cfg_attr(feature = "uniffi", uniffi::export(default(now = None)))]
pub fn day_time(seconds: i64, with_seconds: bool, now: Option<i64>) -> String {
    let now = now.unwrap_or_else(|| Timestamp::now().as_second());
    zone::local().map_or_else(|| INVALID.into(), |tz| day_time_in(seconds, now, &tz, i18n::current_tag(), with_seconds))
}

pub fn day_time_in(ts: i64, now: i64, tz: &TimeZone, lang: &str, seconds: bool) -> String {
    let (Ok(then), Ok(now_ts)) = (Timestamp::from_second(ts), Timestamp::from_second(now)) else {
        return INVALID.to_owned();
    };
    let then = then.to_zoned_datetime(tz.clone());
    let today = now_ts.to_zoned_datetime(tz.clone()).date();
    let clock = then.strftime("%H:%M").to_string();
    if then.date() == today {
        if seconds { then.strftime("%H:%M:%S").to_string() } else { clock }
    } else if today.yesterday().ok() == Some(then.date()) {
        Text::new("time-yesterday").arg("time", Arg::Str(clock)).render(lang)
    } else {
        format!("{} {clock}", calendar_date(ts, now, tz))
    }
}

pub fn iso_date(ts: i64, tz: &TimeZone) -> String {
    Timestamp::from_second(ts).map_or_else(|_| INVALID.to_owned(), |ts| ts.to_zoned_datetime(tz.clone()).strftime("%Y-%m-%d").to_string())
}

pub fn days_later(now: i64, days: i32, tz: &TimeZone) -> Option<i64> {
    let now = Timestamp::from_second(now).ok()?.to_zoned_datetime(tz.clone());
    Some(now.checked_add(Span::new().days(days)).ok()?.timestamp().as_second())
}

pub fn parse_expiry(value: &str, now: i64, tz: &TimeZone) -> Option<i64> {
    let value = value.trim();
    let ts = DateTime::strptime("%Y-%m-%d %H:%M", value)
        .ok()?
        .to_zoned_datetime(tz.clone())
        .ok()?
        .timestamp()
        .as_second();
    (ts > now && date_time(ts, tz) == value).then_some(ts)
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn duration(secs: u64) -> String {
    duration_in(secs, &i18n::current())
}

pub fn duration_in(secs: u64, lang: &str) -> String {
    let num = |n: u64| Arg::Num(n as i64);
    let text = if secs < 60 {
        Text::new("duration-seconds").arg("s", num(secs))
    } else if secs < 3600 {
        Text::new("duration-minutes").arg("m", num(secs / 60)).arg("s", num(secs % 60))
    } else {
        Text::new("duration-hours").arg("h", num(secs / 3600)).arg("m", num(secs / 60 % 60))
    };
    text.render(lang)
}

pub fn remaining_in(secs: u64, lang: &str) -> String {
    let num = |n: u64| Arg::Num(n as i64);
    let minutes = secs.div_ceil(60);
    let text = if secs < 60 {
        Text::new("duration-seconds").arg("s", num(secs))
    } else if minutes < 60 {
        Text::new("remaining-minutes").arg("m", num(minutes))
    } else {
        Text::new("remaining-hours").arg("h", num(secs.div_ceil(3600)))
    };
    text.render(lang)
}

pub fn uptime(secs: u64, lang: &str) -> String {
    if secs < 86_400 {
        return duration_in(secs, lang);
    }
    let num = |n: u64| Arg::Num(n as i64);
    Text::new("duration-days")
        .arg("d", num(secs / 86_400))
        .arg("h", num(secs / 3600 % 24))
        .render(lang)
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn percent(permille: u16) -> String {
    format!("{}%", rounded_percent(permille))
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn rounded_percent(permille: u16) -> u16 {
    ((u32::from(permille) + 5) / 10) as u16
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn rate(bytes_per_second: u64) -> String {
    format!("{}/s", bytes(bytes_per_second))
}

pub fn short_rate(bytes_per_second: u64) -> String {
    let text = bytes(bytes_per_second).replace(' ', "");
    match text.strip_suffix('B') {
        Some(head) if head.ends_with(char::is_alphabetic) => head.to_owned(),
        _ => text,
    }
}

const BYTE_UNITS: [&str; 6] = ["KB", "MB", "GB", "TB", "PB", "EB"];

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn file_bytes(n: u64) -> String {
    if n < 1000 {
        return format!("{n} B");
    }
    let mut unit = 0;
    let mut divisor = 1000;
    loop {
        let precision = match unit {
            0 => 1,
            1 => 10,
            _ => 100,
        };
        let step = divisor / precision;
        let rounded = n / step + u64::from(n % step >= step / 2);
        if rounded < 1000 * precision {
            let value = rounded as f64 / precision as f64;
            return decimal(format!("{value} {}", BYTE_UNITS[unit]), i18n::current_tag());
        }
        divisor *= 1000;
        unit += 1;
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn bytes(n: u64) -> String {
    if n < 1024 {
        return format!("{n} B");
    }
    let n = u128::from(n);
    let mut unit = 0;
    let mut divisor = 1024;
    loop {
        let tenths = (n * 10 + divisor / 2) / divisor;
        if tenths < 1000 {
            return decimal(format!("{}.{} {}", tenths / 10, tenths % 10, BYTE_UNITS[unit]), i18n::current_tag());
        }
        let whole = (n + divisor / 2) / divisor;
        if whole < 1024 {
            return format!("{whole} {}", BYTE_UNITS[unit]);
        }
        divisor *= 1024;
        unit += 1;
    }
}

pub fn short_size(n: u64, total: u64) -> String {
    let unit = unit_of(total);
    format!("{} {}", in_unit(n, unit), ["B", "K", "M", "G", "T", "P", "E"][unit])
}

pub fn share(used: u64, total: u64) -> String {
    let unit = unit_of(total);
    share_in(in_unit(used, unit), total, unit)
}

pub(crate) fn memory_share(used: u64, total: u64) -> String {
    let unit = unit_of(total);
    let used = if unit == 0 {
        used.to_string()
    } else {
        decimal(format!("{:.1}", used as f64 / 1024f64.powi(unit as i32)), &i18n::current())
    };
    share_in(used, total, unit)
}

fn share_in(used: String, total: u64, unit: usize) -> String {
    format!("{used} / {} {}", in_unit(total, unit), ["B", "KB", "MB", "GB", "TB", "PB", "EB"][unit])
}

fn unit_of(total: u64) -> usize {
    iter::successors(Some(total), |n| Some(n / 1024)).take_while(|&n| n >= 1024).count().min(6)
}

fn in_unit(n: u64, unit: usize) -> String {
    let value = n as f64 / 1024f64.powi(unit as i32);
    if unit == 0 || value >= 10.0 {
        format!("{value:.0}")
    } else {
        decimal(format!("{value:.1}"), &i18n::current())
    }
}

pub(crate) fn lost_share(received: u64, lost: u64, whole: u64) -> u64 {
    match (received, lost) {
        (_, 0) => 0,
        (0, _) => whole,
        _ => {
            let total = received + lost;
            ((lost * whole + total / 2) / total).clamp(1, whole - 1)
        }
    }
}

pub(crate) fn decimal(value: String, lang: &str) -> String {
    if lang == "ru" { value.replace('.', ",") } else { value }
}

pub fn count(n: u64) -> String {
    count_in(n, &i18n::current())
}

pub(crate) fn count_in(n: u64, lang: &str) -> String {
    let separator = if lang == "ru" { '\u{a0}' } else { ',' };
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(separator);
        }
        out.push(digit);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::{civil::date, tz::offset};

    fn tz() -> TimeZone {
        TimeZone::fixed(offset(8))
    }

    fn at(year: i16, month: i8, day: i8, hour: i8, minute: i8) -> i64 {
        date(year, month, day)
            .at(hour, minute, 0, 0)
            .to_zoned_datetime(tz())
            .unwrap()
            .timestamp()
            .as_second()
    }

    #[test]
    fn sizes_take_their_totals_unit() {
        const G: u64 = 1 << 30;
        assert_eq!(short_size(61 * G, 100 * G), "61 G");
        assert_eq!(short_size(205 << 20, G), "0.2 G");
        assert_eq!(short_size(819 << 20, G), "0.8 G");
        assert_eq!(short_size(512, 900), "512 B");
        assert_eq!(share(5_476_083_302, 8 * G), "5.1 / 8.0 GB");
        assert_eq!(memory_share(216 * G / 10, 36 * G), "21.6 / 36 GB");
        assert_eq!(share(318 * G, 500 * G), "318 / 500 GB");
        assert_eq!(share(1, u64::MAX), "0.0 / 16 EB");
    }

    #[test]
    fn relative_and_dates() {
        let now = at(2026, 11, 30, 10, 0);
        let rel = |ts| relative_time_in(ts, now, &tz(), "en");
        assert_eq!(rel(now), "just now");
        assert_eq!(rel(now - 59), "just now");
        assert_eq!(rel(now - 60), "1 minute ago");
        assert_eq!(rel(now - 59 * 60 - 59), "59 minutes ago");
        assert_eq!(rel(now - 3600), "1 hour ago");
        assert_eq!(rel(at(2026, 11, 30, 0, 0)), "10 hours ago");
        assert_eq!(rel(at(2026, 11, 29, 23, 59)), "yesterday 23:59");
        assert_eq!(rel(at(2026, 11, 29, 0, 0)), "yesterday 00:00");
        assert_eq!(rel(at(2026, 11, 28, 23, 59)), "Nov 28");
        assert_eq!(rel(at(2026, 1, 1, 0, 0)), "Jan 1");
        assert_eq!(rel(at(2025, 12, 31, 23, 59)), "2025-12-31");
        assert_eq!(rel(now + 1), "just now");
        assert_eq!(rel(now + 300), "just now");
        assert_eq!(rel(now + 301), "2026-11-30 10:05");
        assert_eq!(rel(i64::MAX), "—");
        assert_eq!(rel(i64::MIN), "—");
        assert_eq!(
            relative_time_in(at(2026, 11, 30, 23, 55), at(2026, 12, 1, 0, 10), &tz(), "en"),
            "15 minutes ago"
        );
        assert_eq!(relative_time_in(at(2026, 11, 30, 22, 0), at(2026, 12, 1, 8, 0), &tz(), "en"), "yesterday 22:00");
        assert_eq!(date_time(now, &tz()), "2026-11-30 10:00");
        assert_eq!(date_time(now, &TimeZone::UTC), "2026-11-30 02:00");
        assert_eq!(date_time(i64::MAX, &tz()), "—");
        assert_eq!(relative_time_in(now - 30, now, &tz(), "zh-Hans"), "刚刚");
        assert_eq!(relative_time_in(now - 30, now, &tz(), "en"), "just now");
        assert_eq!(relative_time_in(at(2026, 11, 29, 23, 59), now, &tz(), "zh-Hans"), "昨天 23:59");
        assert_eq!(relative_time_in(at(2025, 12, 31, 23, 59), now, &tz(), "zh-Hans"), "2025-12-31");
        let short = |ts, lang| short_date_time_in(ts, now, &tz(), lang);
        assert_eq!(short(at(2026, 11, 30, 0, 5), "zh-Hans"), "今天 00:05");
        assert_eq!(short(at(2026, 11, 30, 23, 59), "en"), "today 23:59");
        assert_eq!(short(at(2026, 11, 29, 14, 2), "zh-Hans"), "昨天 14:02");
        assert_eq!(short(at(2026, 11, 23, 9, 12), "en"), "11-23 09:12");
        assert_eq!(short(at(2026, 12, 1, 9, 12), "en"), "12-01 09:12");
        assert_eq!(short(at(2025, 12, 31, 23, 59), "en"), "2025-12-31");
        assert_eq!(short(i64::MAX, "en"), "—");
        let show = |ts, style| display_date_in(ts, now, &tz(), "zh-Hans", style);
        assert_eq!(show(now, DateStyle::Collected), "11-30 10:00");
        assert_eq!(show(now, DateStyle::Scheduled), "今天 10:00");
        assert_eq!(show(at(2026, 12, 1, 0, 5), DateStyle::Scheduled), "明天 00:05");
        assert_eq!(show(at(2026, 12, 2, 9, 5), DateStyle::Scheduled), "12-02 09:05");
        assert_eq!(show(now, DateStyle::LogFile), "10:00");
        assert_eq!(show(now - 86400, DateStyle::LogFile), "昨天 10:00");
        assert_eq!(show(now - 172800, DateStyle::LogFile), "11-28");
    }

    #[test]
    fn local_clock_dates_and_expiry() {
        let now = at(2026, 11, 30, 10, 0);
        let clock = |ts, seconds| day_time_in(ts, now, &tz(), "en", seconds);
        assert_eq!(clock(now + 5, true), "10:00:05");
        assert_eq!(clock(now + 5, false), "10:00");
        assert_eq!(clock(at(2026, 11, 29, 23, 59), true), "yesterday 23:59");
        assert_eq!(clock(at(2026, 11, 28, 8, 5), true), "11-28 08:05");
        assert_eq!(clock(at(2025, 12, 31, 23, 59), false), "2025-12-31 23:59");
        assert_eq!(clock(i64::MAX, false), "—");
        assert_eq!(iso_date(now, &tz()), "2026-11-30");
        let week = days_later(now, 7, &tz()).unwrap();
        assert_eq!(date_time(week, &tz()), "2026-12-07 10:00");
        let expiry = |value: &str| parse_expiry(value, now, &tz());
        assert_eq!(expiry(" 2026-12-07 10:00 "), Some(week));
        assert_eq!(expiry(&date_time(week + 59, &tz())), Some(week));
        for value in [
            "2026-11-30 10:00",
            "2027-02-29 00:00",
            "2027-04-31 01:30",
            "2027-01-01 12:60",
            "2027-1-1 01:00",
            "bad",
            "",
        ] {
            assert_eq!(expiry(value), None, "{value}");
        }
        let dst = TimeZone::posix("EST5EDT,M3.2.0,M11.1.0").unwrap();
        let before = date(2026, 3, 7).at(10, 0, 0, 0).to_zoned_datetime(dst.clone()).unwrap().timestamp().as_second();
        assert_eq!(days_later(before, 1, &dst), Some(before + 23 * 3600));
        assert_eq!(parse_expiry("2026-03-08 02:30", before, &dst), None);
        assert_eq!(parse_expiry("2026-03-08 03:30", before, &dst), Some(before + 16 * 3600 + 1800));
        let utc = |d: jiff::civil::DateTime| d.to_zoned_datetime(TimeZone::UTC).unwrap().timestamp().as_second();
        let autumn = utc(date(2026, 10, 31).at(14, 0, 0, 0));
        assert_eq!(days_later(autumn, 1, &dst), Some(autumn + 25 * 3600));
        let repeated = utc(date(2026, 11, 1).at(5, 30, 0, 0));
        assert_eq!(parse_expiry("2026-11-01 01:30", autumn, &dst), Some(repeated));
        assert_eq!([date_time(repeated, &dst), date_time(repeated + 3600, &dst)], ["2026-11-01 01:30"; 2]);
        let fixed = TimeZone::fixed(offset(-5));
        assert_eq!(days_later(before, 1, &fixed), Some(before + 24 * 3600));
        assert_eq!(parse_expiry("2026-03-08 02:30", before, &fixed), Some(utc(date(2026, 3, 8).at(7, 30, 0, 0))));
    }

    #[test]
    fn durations_and_counts() {
        assert_eq!(duration(0), "0s");
        assert_eq!(duration(59), "59s");
        assert_eq!(duration(60), "1m 0s");
        assert_eq!(duration(3599), "59m 59s");
        assert_eq!(duration(3600), "1h 0m");
        assert_eq!(duration(25 * 3600 + 61), "25h 1m");
        let remaining = |secs| remaining_in(secs, "en");
        let [zero, under, minute, over, most, hour, past] = [0, 59, 60, 61, 3540, 3541, 3601].map(remaining);
        assert_eq!([zero, under, minute, over, most, hour, past], ["0s", "59s", "1m", "2m", "59m", "1h", "2h"]);
        assert_eq!(remaining_in(90, "zh-Hans"), "2 分钟");
        assert_eq!(remaining_in(3601, "zh-Hans"), "2 小时");
        assert_eq!(count(0), "0");
        assert_eq!(count(999), "999");
        assert_eq!(count(1000), "1,000");
        assert_eq!(count(1_234_567), "1,234,567");
        assert_eq!(count(u64::MAX), "18,446,744,073,709,551,615");
        assert_eq!([0, 4, 5, 344, 345, 995, u16::MAX].map(rounded_percent), [0, 0, 1, 34, 35, 100, 6554]);
        let shown = [0, 4, 5, 234, 239, 345, 994, 995, 1000, u16::MAX].map(percent);
        assert_eq!(shown, ["0%", "0%", "1%", "23%", "24%", "35%", "99%", "100%", "100%", "6554%"]);
        assert_eq!(uptime(86_399, "en"), "23h 59m");
        assert_eq!(uptime(86_400, "en"), "1 d 0 h");
        assert_eq!(uptime(90_000, "en"), "1 d 1 h");
        assert_eq!(uptime(90_000, "zh-Hans"), "1 天 1 小时");
    }

    #[test]
    fn exported_entry_points_read_the_system_zone() {
        let local = |hour, minute| date(2026, 11, 30).at(hour, minute, 0, 0).to_zoned_datetime(zone::system()).unwrap();
        let now = local(0, 30).timestamp().as_second();
        let then = now - 3600;
        assert_eq!(relative_time(then, Some(now)), "yesterday 23:30");
        assert_eq!(day_time(then, false, Some(now)), "yesterday 23:30");
        assert_eq!(day_time(now + 5, true, Some(now)), "00:30:05");
        assert_eq!(relative_time(now - 120, Some(now)), "2 minutes ago");
        assert_eq!(day_time(i64::MAX, false, Some(now)), "—");
    }

    #[test]
    fn calendar_edges_in_relative_and_day_times() {
        let new_year = at(2027, 1, 1, 0, 10);
        let rel = |ts| relative_time_in(ts, new_year, &tz(), "en");
        let clock = |ts| day_time_in(ts, new_year, &tz(), "en", false);
        assert_eq!(rel(at(2026, 12, 31, 23, 55)), "15 minutes ago");
        assert_eq!(rel(at(2026, 12, 31, 22, 0)), "yesterday 22:00");
        assert_eq!(rel(at(2026, 12, 30, 22, 0)), "2026-12-30");
        assert_eq!(clock(at(2026, 12, 31, 23, 55)), "yesterday 23:55");
        assert_eq!(clock(at(2026, 12, 30, 8, 0)), "2026-12-30 08:00");
        let dst = TimeZone::posix("EST5EDT,M3.2.0,M11.1.0").unwrap();
        let utc = |d: jiff::civil::DateTime| d.to_zoned_datetime(TimeZone::UTC).unwrap().timestamp().as_second();
        let first = utc(date(2026, 11, 1).at(5, 30, 0, 0));
        let second = first + 3600;
        assert_eq!(relative_time_in(first, second, &dst, "en"), "1 hour ago");
        assert_eq!(day_time_in(first, second, &dst, "en", false), "01:30");
        assert_eq!(day_time_in(second, second, &dst, "en", false), "01:30");
        let before_gap = utc(date(2026, 3, 8).at(6, 30, 0, 0));
        let after_gap = before_gap + 3600;
        assert_eq!(relative_time_in(before_gap, after_gap, &dst, "en"), "1 hour ago");
        assert_eq!(day_time_in(before_gap, after_gap, &dst, "en", false), "01:30");
        assert_eq!(day_time_in(after_gap, after_gap, &dst, "en", false), "03:30");
    }

    #[test]
    fn cloud_file_sizes_use_decimal_units() {
        for (size, text) in [
            (0, "0 B"),
            (1, "1 B"),
            (999, "999 B"),
            (1_000, "1 KB"),
            (999_499, "999 KB"),
            (999_500, "1 MB"),
            (999_949_999, "999.9 MB"),
            (999_950_000, "1 GB"),
            (999_994_999_999, "999.99 GB"),
            (999_995_000_000, "1 TB"),
            (999_994_999_999_999, "999.99 TB"),
            (999_995_000_000_000, "1 PB"),
            (999_994_999_999_999_999, "999.99 PB"),
            (999_995_000_000_000_000, "1 EB"),
            (1_250_000, "1.3 MB"),
            (2_400_000, "2.4 MB"),
            (1_234_567_890, "1.23 GB"),
            (u64::MAX, "18.45 EB"),
        ] {
            assert_eq!(file_bytes(size), text);
        }
    }

    #[test]
    fn bytes_use_binary_units() {
        assert_eq!(bytes(0), "0 B");
        assert_eq!(bytes(184), "184 B");
        assert_eq!(bytes(1023), "1023 B");
        assert_eq!(bytes(1024), "1.0 KB");
        assert_eq!(bytes(612 * 1024), "612 KB");
        assert_eq!(bytes(19_293_798), "18.4 MB");
        assert_eq!(bytes(2_254_857_830), "2.1 GB");
        assert_eq!(bytes(1280), "1.3 KB");
        assert_eq!(bytes(102_912), "101 KB");
        assert_eq!(bytes(102_360), "100 KB");
        assert_eq!(bytes(1_048_575), "1.0 MB");
        assert_eq!(bytes(1_048_576), "1.0 MB");
        for (size, text) in [
            (102_348, "99.9 KB"),
            (102_349, "100 KB"),
            (1_048_063, "1023 KB"),
            (1_048_064, "1.0 MB"),
            (104_805_171, "99.9 MB"),
            (104_805_172, "100 MB"),
            (1_073_217_535, "1023 MB"),
            (1_073_217_536, "1.0 GB"),
            (107_320_495_308, "99.9 GB"),
            (107_320_495_309, "100 GB"),
            (1_098_974_756_863, "1023 GB"),
            (1_098_974_756_864, "1.0 TB"),
            (109_896_187_196_211, "99.9 TB"),
            (109_896_187_196_212, "100 TB"),
            (1_125_350_151_028_735, "1023 TB"),
            (1_125_350_151_028_736, "1.0 PB"),
            (112_533_695_688_920_268, "99.9 PB"),
            (112_533_695_688_920_269, "100 PB"),
            (1_152_358_554_653_425_663, "1023 PB"),
            (1_152_358_554_653_425_664, "1.0 EB"),
            (u64::MAX, "16.0 EB"),
        ] {
            assert_eq!(bytes(size), text, "{size}");
        }
        assert_eq!((rate(0), rate(1536)), ("0 B/s".into(), "1.5 KB/s".into()));
        assert_eq!([512, 1536, 340_000, 1_200_000].map(short_rate), ["512B", "1.5K", "332K", "1.1M"]);
    }
}

#[test]
fn exports_use_the_local_day_and_minute() {
    let local = Timestamp::from_second(0).unwrap().to_zoned_datetime(TimeZone::get("America/New_York").unwrap());
    assert_eq!(export_name_in(ExportFile::Backup, Some(&local)), "Rokan Backup 1969-12-31.rokanbackup");
    assert_eq!(export_name_in(ExportFile::Diagnostic, Some(&local)), "Rokan-diagnostic-19691231-1900.log");
}
