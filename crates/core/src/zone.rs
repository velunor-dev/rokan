//! The local time zone for dates the user reads or sets. Without one, callers of `local` show "—" and refuse to compute
//! an expiry; jiff's Etc/Unknown zone (UTC offsets under another name) counts as none. `system` falls back to it, for
//! texts that need some zone.
//! Elsewhere jiff's system zone is the OS zone (TZ, /etc/localtime). On Windows jiff maps the zone's name to IANA,
//! which ignores "Adjust for daylight saving time automatically", so the zone comes from the Win32 rules instead:
//! each of the zone's dynamic-DST years (GetTimeZoneInformationForYear) becomes that year's transitions in a TZif zone,
//! years before the first use its rules back to 1970 and years after the last repeat its rule, as Windows does. A new
//! year's offset starts at local midnight on 1 January. With DST off every year keeps its standard offset, taken from the
//! current rules when the yearly ones can't be read, and never from IANA (which would turn DST back on). With DST on, a
//! rule given as a one-off date, or a zone whose yearly rules can't be read, falls back to jiff's IANA mapping. Windows
//! keeps the answer for 5 s, as jiff does.
#![expect(clippy::disallowed_methods)]

use jiff::tz::TimeZone;

pub fn system() -> TimeZone {
    local().unwrap_or(TimeZone::unknown())
}

#[cfg(not(windows))]
pub fn local() -> Option<TimeZone> {
    known(TimeZone::try_system())
}

fn known(zone: Result<TimeZone, jiff::Error>) -> Option<TimeZone> {
    zone.ok().filter(|zone| !zone.is_unknown())
}

#[cfg(windows)]
pub fn local() -> Option<TimeZone> {
    use std::{
        sync::Mutex,
        time::{Duration, Instant},
    };
    use windows_sys::Win32::{
        Foundation::SYSTEMTIME,
        System::Time::{GetDynamicTimeZoneInformation, GetDynamicTimeZoneInformationEffectiveYears, GetTimeZoneInformationForYear, TIME_ZONE_ID_INVALID},
    };
    static CACHE: Mutex<Option<(Instant, Option<TimeZone>)>> = Mutex::new(None);
    let mut cache = CACHE.lock().unwrap();
    if let Some((at, zone)) = cache.as_ref()
        && at.elapsed() < Duration::from_secs(5)
    {
        return zone.clone();
    }
    let mut info = unsafe { std::mem::zeroed() };
    let zone = if unsafe { GetDynamicTimeZoneInformation(&mut info) } == TIME_ZONE_ID_INVALID {
        None
    } else {
        let (mut first, mut last) = (0, 0);
        if unsafe { GetDynamicTimeZoneInformationEffectiveYears(&info, &mut first, &mut last) } != 0 {
            let year = jiff::Timestamp::now().to_zoned_datetime(TimeZone::UTC).year() as u32;
            (first, last) = (year, year);
        }
        let day = |t: SYSTEMTIME| [t.wYear, t.wMonth, t.wDayOfWeek, t.wDay, t.wHour, t.wMinute, t.wSecond];
        let years = (first..=last).map(|year| {
            let mut t = unsafe { std::mem::zeroed() };
            (unsafe { GetTimeZoneInformationForYear(year as u16, &info, &mut t) } != 0).then(|| Rules {
                bias: t.Bias,
                standard_bias: t.StandardBias,
                daylight_bias: t.DaylightBias,
                standard: day(t.StandardDate),
                daylight: day(t.DaylightDate),
            })
        });
        let current = Rules {
            bias: info.Bias,
            standard_bias: info.StandardBias,
            daylight_bias: info.DaylightBias,
            standard: day(info.StandardDate),
            daylight: day(info.DaylightDate),
        };
        let disabled = info.DynamicDaylightTimeDisabled != 0;
        let years = years.collect::<Option<Vec<_>>>();
        from_windows(first as i16, years.as_deref(), current, disabled).or_else(|| if disabled { None } else { known(TimeZone::try_system()) })
    };
    *cache = Some((Instant::now(), zone.clone()));
    zone
}

#[cfg(any(windows, test))]
#[derive(Clone, Copy)]
struct Rules {
    bias: i32,
    standard_bias: i32,
    daylight_bias: i32,
    standard: [u16; 7],
    daylight: [u16; 7],
}

#[cfg(any(windows, test))]
fn from_windows(first: i16, years: Option<&[Rules]>, current: Rules, disabled: bool) -> Option<TimeZone> {
    let years = match years {
        Some(years) => years,
        None if disabled => std::slice::from_ref(&current),
        None => return None,
    };
    use jiff::{
        civil::{Date, DateTime, Weekday},
        tz::Offset,
    };
    let last = *years.last()?;
    if !disabled && years.iter().any(|r| r.standard[0] != 0 || r.daylight[0] != 0) {
        return None;
    }
    let dst = |r: &Rules| !disabled && r.daylight[1] != 0;
    let offsets = |r: &Rules| ((-(r.bias + r.standard_bias) * 60, false), (-(r.bias + r.daylight_bias) * 60, true));
    let local = |year: i16, [_, month, weekday, week, hour, minute, second]: [u16; 7]| -> Option<DateTime> {
        let nth = if week == 5 { -1 } else { week as i8 };
        let day = Date::new(year, month as i8, 1)
            .ok()?
            .nth_weekday_of_month(nth, Weekday::from_sunday_zero_offset(weekday as i8).ok()?)
            .ok()?;
        Some(day.at(hour as i8, minute as i8, second as i8, 0))
    };
    let utc = |at: DateTime, (offset, _): (i32, bool)| Some(Offset::from_seconds(offset).ok()?.to_timestamp(at).ok()?.as_second());
    let (mut types, mut changes, mut now) = (Vec::<(i32, bool)>::new(), Vec::<(i64, u8)>::new(), None);
    for year in first.min(1970)..first + years.len() as i16 {
        let r = years[(year - first).clamp(0, years.len() as i16 - 1) as usize];
        let ((standard, daylight), jan1) = (offsets(&r), Date::new(year, 1, 1).ok()?.at(0, 0, 0, 0));
        let mut events = vec![];
        if dst(&r) {
            let (on, off) = (local(year, r.daylight)?, local(year, r.standard)?);
            events = vec![(on, daylight, standard), (off, standard, daylight)];
            events.sort_by_key(|e| e.0);
        }
        let start = if events.first().is_some_and(|e| e.0 == jan1) {
            events.remove(0).1
        } else {
            events.last().map_or(standard, |e| e.1)
        };
        for (at, state, offset) in [(jan1, start, now.unwrap_or(start))].into_iter().chain(events) {
            if now != Some(state) {
                let index = types.iter().position(|&t| t == state).unwrap_or(types.len());
                if index == types.len() {
                    types.push(state)
                }
                if now.is_some() {
                    changes.push((utc(at, offset)?, index as u8))
                }
                now = Some(state);
            }
        }
    }
    let posix = |(offset, _): (i32, bool)| {
        let minutes = -offset / 60;
        format!("{}{}:{:02}", if minutes < 0 { "-" } else { "" }, minutes.abs() / 60, minutes.abs() % 60)
    };
    let rule = |[_, month, weekday, week, hour, minute, second]: [u16; 7]| format!("M{month}.{week}.{weekday}/{hour}:{minute:02}:{second:02}");
    let (standard, daylight) = offsets(&last);
    let footer = if dst(&last) {
        format!("STD{}DST{},{},{}", posix(standard), posix(daylight), rule(last.daylight), rule(last.standard))
    } else {
        format!("STD{}", posix(standard))
    };
    let header = |times: usize, types: usize, chars: u32| {
        let counts = [0, 0, 0, times as u32, types as u32, chars].map(u32::to_be_bytes);
        [b"TZif2".as_slice(), &[0; 15], counts.as_flattened()].concat()
    };
    let mut tzif = [header(0, 1, 1), vec![0; 7], header(changes.len(), types.len(), 8)].concat();
    tzif.extend(changes.iter().flat_map(|c| c.0.to_be_bytes()));
    tzif.extend(changes.iter().map(|c| c.1));
    tzif.extend(
        types
            .iter()
            .flat_map(|&(offset, dst)| [offset.to_be_bytes().as_slice(), &[dst as u8, 4 * dst as u8]].concat()),
    );
    tzif.extend(format!("STD\0DST\0\n{footer}\n").bytes());
    TimeZone::tzif("", &tzif).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::civil::date;

    const EASTERN: Rules = Rules {
        bias: 300,
        standard_bias: 0,
        daylight_bias: -60,
        standard: [0, 11, 0, 1, 2, 0, 0],
        daylight: [0, 3, 0, 2, 2, 0, 0],
    };
    const NONE: [u16; 7] = [0; 7];

    fn zone(rules: Rules) -> Option<TimeZone> {
        from_windows(2026, Some(&[rules]), rules, false)
    }

    fn hours(tz: &TimeZone, utc: jiff::civil::DateTime) -> f64 {
        tz.to_offset(utc.to_zoned_datetime(TimeZone::UTC).unwrap().timestamp()).seconds() as f64 / 3600.
    }

    #[test]
    fn windows_rules_become_the_zone_the_system_clock_uses() {
        let eastern = zone(EASTERN).unwrap();
        let summer = date(2026, 7, 1).at(12, 0, 0, 0);
        let winter = date(2026, 1, 15).at(12, 0, 0, 0);
        assert_eq!([hours(&eastern, summer), hours(&eastern, winter)], [-4., -5.]);
        let fold = |hour| hours(&eastern, date(2026, 11, 1).at(hour, 30, 0, 0));
        assert_eq!([fold(5), fold(6)], [-4., -5.]);
        let fixed = from_windows(2026, Some(&[EASTERN]), EASTERN, true).unwrap();
        assert_eq!([hours(&fixed, summer), hours(&fixed, winter)], [-5., -5.]);
        let china = Rules {
            bias: -480,
            daylight_bias: 0,
            standard: NONE,
            daylight: NONE,
            ..EASTERN
        };
        assert_eq!(hours(&zone(china).unwrap(), summer), 8.);
        let sydney = Rules {
            bias: -600,
            standard: [0, 4, 0, 1, 3, 0, 0],
            daylight: [0, 10, 0, 1, 2, 0, 0],
            ..EASTERN
        };
        let sydney = zone(sydney).unwrap();
        assert_eq!([hours(&sydney, summer), hours(&sydney, winter)], [10., 11.]);
        let india = Rules {
            bias: -330,
            daylight_bias: 0,
            standard: NONE,
            daylight: NONE,
            ..EASTERN
        };
        assert_eq!(hours(&zone(india).unwrap(), summer), 5.5);
        let late = Rules {
            standard: [0, 10, 6, 5, 23, 59, 59],
            ..EASTERN
        };
        assert_eq!(hours(&zone(late).unwrap(), date(2026, 10, 31).at(12, 0, 0, 0)), -4.);
        let once = Rules {
            daylight: [2026, 3, 0, 8, 2, 0, 0],
            ..EASTERN
        };
        assert!(zone(once).is_none());
    }

    #[test]
    fn dst_off_keeps_the_standard_offset_when_the_rules_are_unusable() {
        let autumn = |tz: TimeZone| [10, 11].map(|month| hours(&tz, date(2026, month, 15).at(12, 0, 0, 0)));
        let once = Rules {
            daylight: [2026, 3, 0, 8, 2, 0, 0],
            ..EASTERN
        };
        for years in [Some(&[once][..]), None] {
            assert_eq!(from_windows(2026, years, once, true).map(autumn), Some([-5., -5.]));
            assert!(from_windows(2026, years, once, false).is_none());
        }
    }

    #[test]
    fn an_unknown_system_zone_is_no_zone() {
        assert!(known(Ok(TimeZone::unknown())).is_none());
        assert!(known(Ok(TimeZone::UTC)).is_some());
    }

    #[test]
    fn each_year_converts_with_that_years_rules() {
        let at = |tz: &TimeZone, y, m, d| hours(tz, date(y, m, d).at(12, 0, 0, 0));
        let before_2007 = Rules {
            standard: [0, 10, 0, 5, 2, 0, 0],
            daylight: [0, 4, 0, 1, 2, 0, 0],
            ..EASTERN
        };
        let us = from_windows(2006, Some(&[before_2007, EASTERN]), EASTERN, false).unwrap();
        assert_eq!([at(&us, 2006, 3, 20), at(&us, 2007, 3, 20)], [-5., -4.]);
        assert_eq!([at(&us, 2006, 10, 30), at(&us, 2007, 10, 30)], [-5., -4.]);
        assert_eq!([at(&us, 2005, 3, 20), at(&us, 2005, 4, 10), at(&us, 2040, 3, 20)], [-5., -4., -4.]);
        let moscow = Rules {
            bias: -180,
            daylight_bias: 0,
            standard: NONE,
            daylight: NONE,
            ..EASTERN
        };
        let until_october = Rules {
            standard: [0, 10, 0, 5, 2, 0, 0],
            daylight: [0, 1, 3, 1, 0, 0, 0],
            daylight_bias: -60,
            ..moscow
        };
        let russia = from_windows(2013, Some(&[Rules { bias: -240, ..moscow }, until_october, moscow]), moscow, false).unwrap();
        let new_year = hours(&russia, date(2013, 12, 31).at(20, 30, 0, 0));
        assert_eq!([at(&russia, 2012, 7, 1), new_year, at(&russia, 2014, 7, 1)], [4., 4., 4.]);
        assert_eq!([at(&russia, 2014, 10, 27), at(&russia, 2015, 7, 1), at(&russia, 2030, 1, 1)], [3., 3., 3.]);
        let disabled = from_windows(2006, Some(&[before_2007, EASTERN]), EASTERN, true).unwrap();
        assert_eq!([at(&disabled, 2006, 7, 1), at(&disabled, 2030, 7, 1)], [-5., -5.]);
    }
}
