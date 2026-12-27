//! User tables are backed up by uid. The explicit root table shares uid 0's history.
//! Keep the original table for edits. Unknown directives may survive a save verbatim,
//! but a newly introduced malformed job must not silently become raw text.
//! Local calendar arithmetic skips nonexistent wall times and searches up to 28 years
//! for three occurrences (including leap days across a non-leap century).
//! An unlinked file supplies complete stdin without blocking the command output poller.
//! Serialize changes from digest check through backup rotation. External crontab writers
//! do not share our lock, and crontab provides no conditional install operation.
//! A failed or interrupted crontab can already have installed the new table. Keep the
//! backup unless a fresh read confirms that the original table is still in place.
//! Timer Result describes the timer itself. Query the triggered service for its result.
//! list-timers also resolves monotonic timers to local timestamps under LC_ALL=C.
//! One timer template, such as chrony-dnssrv@.timer, makes systemctl show fail for every timer named with it.

use super::files::{atomic_write, create, private_dir, timestamp};
use std::collections::{BTreeMap, HashMap};
use std::fs::{self, File, Metadata};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{self, Read, Seek, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use rokan_collect::manage::*;
use rokan_collect::{BODY_LIMIT, systemd};

use super::{Operation, Reply, exec, file_error, services};

const PAUSED: &str = "#rokan-paused# ";

pub(super) enum Line<'a> {
    Entry {
        expression: &'a str,
        user: Option<&'a str>,
        command: &'a str,
        paused: bool,
        schedule: Schedule,
    },
    Env,
    Raw,
}

fn word<'a>(rest: &mut &'a str) -> Option<&'a str> {
    let (field, tail) = rest.split_once([' ', '\t'])?;
    *rest = tail.trim_start_matches([' ', '\t']);
    Some(field)
}

pub(super) fn parse(line: &str, file: bool) -> Line<'_> {
    if line.contains(['\n', '\r', '\0']) {
        return Line::Raw;
    }
    let line = line.trim_start_matches([' ', '\t']);
    let original = line.strip_prefix(PAUSED);
    let mut rest = original.unwrap_or(line).trim_start_matches([' ', '\t']);
    if original.is_none()
        && let Some((key, _)) = rest.split_once('=')
    {
        let name = key.trim_ascii_end();
        if name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
            return Line::Env;
        }
    }
    if rest.is_empty() || rest.starts_with('#') {
        return Line::Raw;
    }
    let start = rest;
    for _ in 0..if rest.starts_with('@') { 1 } else { 5 } {
        if word(&mut rest).is_none() {
            return Line::Raw;
        }
    }
    let expression = start[..start.len() - rest.len()].trim_ascii_end();
    let Some(schedule) = Schedule::parse(expression) else {
        return Line::Raw;
    };
    let user = if file {
        let Some(user) = word(&mut rest) else {
            return Line::Raw;
        };
        Some(user)
    } else {
        None
    };
    if rest.is_empty() {
        return Line::Raw;
    }
    Line::Entry {
        expression,
        user,
        command: rest,
        paused: original.is_some(),
        schedule,
    }
}

fn field(text: &str, min: u32, max: u32, names: &[&str]) -> Option<u64> {
    let value = |s: &str| {
        if let Some(i) = names.iter().position(|name| name.eq_ignore_ascii_case(s)) {
            return Some(min + i as u32);
        }
        let n = s.parse::<u32>().ok()?;
        (s.bytes().all(|b| b.is_ascii_digit()) && (min..=max).contains(&n)).then_some(n)
    };
    let mut mask = 0;
    for part in text.split(',') {
        let (range, step) = part.split_once('/').unwrap_or((part, "1"));
        let stride = step.parse::<usize>().ok()?;
        if stride == 0 || !step.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let (lo, hi) = if range == "*" {
            (min, max)
        } else if let Some((lo, hi)) = range.split_once('-') {
            (value(lo)?, value(hi)?)
        } else if range == part {
            let v = value(part)?;
            (v, v)
        } else {
            return None;
        };
        if lo > hi {
            return None;
        }
        for n in (lo..=hi).step_by(stride) {
            mask |= 1 << n;
        }
    }
    Some(mask)
}

pub(super) enum Schedule {
    Reboot,
    Calendar {
        minute: u64,
        hour: u64,
        day: u64,
        month: u64,
        weekday: u64,
        either: bool,
    },
}

impl Schedule {
    pub(super) fn parse(expr: &str) -> Option<Self> {
        let expr = match expr {
            "@reboot" => return Some(Self::Reboot),
            "@yearly" | "@annually" => "0 0 1 1 *",
            "@monthly" => "0 0 1 * *",
            "@weekly" => "0 0 * * 0",
            "@daily" | "@midnight" => "0 0 * * *",
            "@hourly" => "0 * * * *",
            other => other,
        };
        let mut parts = expr.split_ascii_whitespace();
        let minute = field(parts.next()?, 0, 59, &[])?;
        let hour = field(parts.next()?, 0, 23, &[])?;
        let dom = parts.next()?;
        let day = field(dom, 1, 31, &[])?;
        let month = field(
            parts.next()?,
            1,
            12,
            &["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"],
        )?;
        let dow = parts.next()?;
        let weekday = field(dow, 0, 7, &["sun", "mon", "tue", "wed", "thu", "fri", "sat"])?;
        let either = !dom.starts_with('*') && !dow.starts_with('*');
        parts.next().is_none().then_some(Self::Calendar {
            minute,
            hour,
            day,
            month,
            weekday: weekday | (weekday >> 7),
            either,
        })
    }

    pub(super) fn next_runs(&self, after: u64) -> Vec<u64> {
        let mut runs = Vec::new();
        let Self::Calendar {
            minute,
            hour,
            day,
            month,
            weekday,
            either,
        } = *self
        else {
            return runs;
        };
        let time = after as _;
        let mut date: libc::tm = unsafe { std::mem::zeroed() };
        if unsafe { libc::localtime_r(&time, &mut date) }.is_null() {
            return runs;
        }
        let first_minute = date.tm_hour * 60 + date.tm_min;
        date.tm_hour = 12;
        date.tm_min = 0;
        date.tm_sec = 0;
        for offset in 0..(28 * 366) {
            let dom = day & (1 << date.tm_mday) != 0;
            let dow = weekday & (1 << date.tm_wday) != 0;
            if month & (1 << (date.tm_mon + 1)) != 0 && (if either { dom || dow } else { dom && dow }) {
                for h in 0..24 {
                    if hour & (1 << h) == 0 {
                        continue;
                    }
                    for m in 0..60 {
                        if minute & (1 << m) == 0 || (offset == 0 && h * 60 + m <= first_minute) {
                            continue;
                        }
                        let mut candidate = date;
                        candidate.tm_hour = h;
                        candidate.tm_min = m;
                        candidate.tm_isdst = -1;
                        let at = unsafe { libc::mktime(&mut candidate) };
                        if at > time && candidate.tm_hour == h && candidate.tm_min == m && candidate.tm_mday == date.tm_mday {
                            runs.push(at as u64);
                            if runs.len() == 3 {
                                return runs;
                            }
                        }
                    }
                }
            }
            date.tm_mday += 1;
            date.tm_isdst = -1;
            if unsafe { libc::mktime(&mut date) } == -1 {
                break;
            }
        }
        runs
    }
}

pub(super) fn preview(expression: &str) -> Reply {
    if expression.contains(['\r', '\n', '\0']) {
        return Err(ManageError::Invalid);
    }
    let schedule = Schedule::parse(expression.trim()).ok_or(ManageError::Invalid)?;
    ManageReply::Data {
        data: schedule.next_runs(crate::now()),
        truncated: false,
    }
    .encode()
}

fn entries(op: &mut Operation<'_>, content: &str, file: bool) -> Result<Vec<CronEntry>, ManageError> {
    let mut rows = Vec::new();
    let mut comment = "";
    let now = crate::now();
    for (line, text) in content.lines().enumerate() {
        match parse(text, file) {
            Line::Entry {
                expression,
                user,
                command,
                paused,
                schedule,
            } => {
                op.check()?;
                rows.push(CronEntry {
                    line,
                    expression: expression.into(),
                    user: user.map(str::to_owned),
                    command: command.into(),
                    comment: comment.into(),
                    next_runs: if paused { Vec::new() } else { schedule.next_runs(now) },
                    state: if paused { ScheduleState::Paused } else { ScheduleState::Enabled },
                });
                comment = "";
            }
            Line::Raw => comment = text.trim_start().strip_prefix('#').unwrap_or("").trim(),
            Line::Env => comment = "",
        }
    }
    Ok(rows)
}

fn validate(old: &str, new: &str, file: bool) -> Result<(), ManageError> {
    let unknown = |line: &&str| {
        let text = line.trim_ascii_start();
        !text.is_empty() && (!text.starts_with('#') || text.starts_with(PAUSED)) && matches!(parse(line, file), Line::Raw)
    };
    if new.contains(['\0', '\r']) || !old.lines().filter(unknown).eq(new.lines().filter(unknown)) {
        return Err(ManageError::Invalid);
    }
    Ok(())
}

fn valid_name(name: &str) -> bool {
    !name.is_empty() && !name.starts_with('-') && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

pub(super) fn file(path: &Path) -> Result<(String, Metadata), ManageError> {
    let f = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(|e| {
            if e.raw_os_error() == Some(libc::ELOOP) {
                ManageError::Invalid
            } else {
                file_error(e)
            }
        })?;
    let meta = f.metadata().map_err(file_error)?;
    if !meta.is_file() || meta.len() > BODY_LIMIT as u64 {
        return Err(ManageError::Invalid);
    }
    let mut content = String::new();
    f.take(BODY_LIMIT as u64 + 1).read_to_string(&mut content).map_err(file_error)?;
    if content.len() > BODY_LIMIT {
        return Err(ManageError::Invalid);
    }
    Ok((content, meta))
}

fn crontab(op: &Operation<'_>, source: &CronSource, input: Option<File>) -> Result<Vec<u8>, ManageError> {
    let limits = exec::Limits {
        user: (*source == CronSource::User).then_some(op.caller),
        bytes: BODY_LIMIT,
        ..op.command_limits()?
    };
    exec::crontab(input, limits)
}

fn load(op: &Operation<'_>, source: &CronSource) -> Result<(String, Option<Metadata>), ManageError> {
    match source {
        CronSource::File(name) => {
            if !valid_name(name) {
                return Err(ManageError::Invalid);
            }
            let (text, meta) = file(&op.manager.cron_dir.join(name))?;
            Ok((text, Some(meta)))
        }
        CronSource::User | CronSource::Root => {
            let content = crontab(op, source, None)?;
            Ok((String::from_utf8(content).map_err(|_| ManageError::Invalid)?, None))
        }
    }
}

fn digest(content: &str) -> String {
    let mut hasher = DefaultHasher::new();
    content.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

pub(super) fn read(op: &mut Operation<'_>, source: CronSource) -> Reply {
    let (content, meta) = load(op, &source)?;
    let entries = entries(op, &content, meta.is_some())?;
    let data = CronTable {
        source,
        digest: digest(&content),
        content,
        entries,
    };
    ManageReply::Data { data, truncated: false }.encode()
}

fn backup_dir(op: &Operation<'_>, source: &CronSource) -> Result<PathBuf, ManageError> {
    let name = match source {
        CronSource::User => op.caller.uid.to_string(),
        CronSource::Root => "0".into(),
        CronSource::File(name) if valid_name(name) => format!("file-{name}"),
        _ => return Err(ManageError::Invalid),
    };
    let root = op.manager.directory.join("cron");
    private_dir(&root)?;
    let dir = root.join(name);
    private_dir(&dir)?;
    Ok(dir)
}

fn history(dir: &Path) -> Result<Vec<CronBackup>, ManageError> {
    let mut rows = Vec::new();
    for entry in fs::read_dir(dir).map_err(file_error)? {
        let entry = entry.map_err(file_error)?;
        let Some(id) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let mut fields = id.split('-');
        let (Some(time), Some(added), Some(removed)) = (
            fields.next().and_then(|v| v.parse::<u128>().ok()),
            fields.next().and_then(|v| v.parse().ok()),
            fields.next().and_then(|v| v.parse().ok()),
        ) else {
            continue;
        };
        if fields.next().is_none() && entry.file_type().map_err(file_error)?.is_file() {
            rows.push(CronBackup {
                id,
                time: (time / 1_000_000_000) as u64,
                added,
                removed,
            });
        }
    }
    rows.sort_unstable_by(|a, b| b.id.cmp(&a.id));
    Ok(rows)
}

pub(super) fn backups(op: &Operation<'_>, source: CronSource) -> Reply {
    let dir = backup_dir(op, &source)?;
    ManageReply::Data {
        data: history(&dir)?,
        truncated: false,
    }
    .encode()
}

fn changes(old: &str, new: &str) -> (usize, usize) {
    let mut counts = HashMap::new();
    for line in old.lines() {
        *counts.entry(line).or_insert(0usize) += 1;
    }
    let mut added = 0;
    for line in new.lines() {
        match counts.get_mut(line) {
            Some(n) if *n > 0 => *n -= 1,
            _ => added += 1,
        }
    }
    (added, counts.values().sum())
}

fn stdin(dir: &Path, content: &str) -> io::Result<File> {
    let temp = dir.join(format!(".stdin-{}", timestamp()));
    let mut f = create(&temp)?;
    fs::remove_file(temp)?;
    f.write_all(content.as_bytes())?;
    f.rewind()?;
    Ok(f)
}

pub(super) enum Change {
    Save { content: String, digest: String },
    Restore(String),
}

pub(super) fn write(op: &mut Operation<'_>, source: CronSource, change: Change) -> Reply {
    let manager = op.manager;
    let _guard = manager.cron_write.try_lock().map_err(|_| ManageError::Busy)?;
    let (old, meta) = load(op, &source)?;
    let dir = backup_dir(op, &source)?;
    let previous = history(&dir)?;
    let new = match change {
        Change::Save { content, digest: expected } => {
            if digest(&old) != expected {
                return Err(ManageError::Conflict);
            }
            validate(&old, &content, meta.is_some())?;
            content
        }
        Change::Restore(id) => {
            if !previous.iter().any(|b| b.id == id) {
                return Err(ManageError::Invalid);
            }
            file(&dir.join(id))?.0
        }
    };
    op.check()?;
    let (added, removed) = changes(&old, &new);
    let id = format!("{:032}-{added}-{removed}", timestamp());
    let backup = dir.join(id);
    atomic_write(&backup, old.as_bytes(), None).map_err(file_error)?;
    let result = (|| {
        op.check()?;
        match &source {
            CronSource::File(name) => {
                let path = manager.cron_dir.join(name);
                let (current, metadata) = file(&path)?;
                if current != old {
                    return Err(ManageError::Conflict);
                }
                atomic_write(&path, new.as_bytes(), Some(&metadata)).map_err(file_error)?;
            }
            CronSource::User | CronSource::Root => {
                let input = stdin(&dir, &new).map_err(file_error)?;
                crontab(op, &source, Some(input))?;
            }
        }
        Ok(())
    })();
    if result.is_err() && load(op, &source).is_ok_and(|(current, _)| current == old) {
        fs::remove_file(backup).map_err(file_error)?;
    } else {
        for b in previous.iter().skip(4) {
            fs::remove_file(dir.join(&b.id)).map_err(file_error)?;
        }
    }
    result?;
    ManageReply::Data { data: (), truncated: false }.encode()
}

fn property<'a>(record: &'a str, name: &str) -> Option<&'a str> {
    record
        .lines()
        .filter_map(|line| line.split_once('='))
        .find_map(|(key, value)| (key == name && !value.is_empty()).then_some(value))
}

fn service(record: &str) -> Option<&str> {
    property(record, "Unit")
        .or_else(|| property(record, "Triggers"))?
        .split_ascii_whitespace()
        .find(|name| systemd::valid_unit(name, ".service"))
}

fn expression(record: &str) -> String {
    record
        .lines()
        .filter_map(|line| {
            let (key, value) = line.split_once('=')?;
            if !matches!(key, "TimersCalendar" | "TimersMonotonic") {
                return None;
            }
            let spec = value.trim_matches(['{', '}', ' ']).split(';').next()?.trim();
            Some(spec.strip_prefix("OnCalendar=").unwrap_or(spec))
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn systemctl_text(op: &Operation<'_>, scope: Scope, args: &[&str]) -> Result<String, ManageError> {
    let output = services::systemctl(op, scope, args)?;
    if output.truncated {
        return Err(ManageError::Invalid);
    }
    String::from_utf8(output.stdout).map_err(|_| ManageError::Invalid)
}

fn timers(op: &Operation<'_>, scope: Scope) -> Result<Vec<Timer>, ManageError> {
    let mut names = BTreeMap::new();
    let files = systemctl_text(op, scope, &["list-unit-files", "--type=timer", "--no-legend", "--full"])?;
    for row in files.lines() {
        let mut fields = row.split_ascii_whitespace();
        if let (Some(unit), Some(state)) = (fields.next(), fields.next())
            && systemd::valid_unit(unit, ".timer")
            && !systemd::template(unit)
            && state != "alias"
        {
            names.insert(unit, (state, None));
        }
    }
    let live = systemctl_text(op, scope, &["list-timers", "--all", "--no-legend", "--full"])?;
    for row in live.lines() {
        let mut fields = row.split_ascii_whitespace();
        let Some(unit) = fields.clone().find(|word| systemd::valid_unit(word, ".timer")) else {
            continue;
        };
        let next = match fields.next() {
            Some("-") | None => None,
            Some(_) => Some(row.split_ascii_whitespace().take(4).collect::<Vec<_>>().join(" ")),
        };
        names.entry(unit).or_default().1 = next;
    }
    let mut rows = Vec::new();
    let units = names.keys().copied().collect::<Vec<_>>();
    for chunk in units.chunks(128) {
        let mut args = vec![
            "show",
            "--all",
            "--property=Id,Unit,Triggers,LoadState,UnitFileState,ActiveState,TimersCalendar,TimersMonotonic,NextElapseUSecRealtime",
            "--",
        ];
        args.extend_from_slice(chunk);
        let output = systemctl_text(op, scope, &args)?;
        for record in output.split("\n\n") {
            let Some(unit) = property(record, "Id") else {
                continue;
            };
            let Some((state, next)) = names.get_mut(unit) else {
                continue;
            };
            if services::absent(
                property(record, "LoadState").unwrap_or_default(),
                property(record, "ActiveState").unwrap_or_default(),
            ) {
                continue;
            }
            let enabled = matches!(property(record, "UnitFileState").unwrap_or(state), "enabled" | "enabled-runtime")
                || property(record, "ActiveState") == Some("active");
            let next = next.take().or_else(|| {
                property(record, "NextElapseUSecRealtime")
                    .filter(|s| !matches!(*s, "0" | "n/a" | "[not set]"))
                    .map(str::to_owned)
            });
            rows.push(Timer {
                unit: unit.into(),
                service: service(record).unwrap_or_default().into(),
                expression: expression(record),
                next,
                last_result: String::new(),
                state: if enabled { ScheduleState::Enabled } else { ScheduleState::Disabled },
            });
        }
    }
    for chunk in rows.chunks_mut(128) {
        let mut args = vec!["show", "--property=Id,Result", "--"];
        args.extend(chunk.iter().map(|r| r.service.as_str()).filter(|s| !s.is_empty()));
        if args.len() == 3 {
            continue;
        }
        let output = systemctl_text(op, scope, &args)?;
        let results = output
            .split("\n\n")
            .filter_map(|record| Some((property(record, "Id")?, property(record, "Result")?)))
            .collect::<HashMap<_, _>>();
        for row in chunk {
            if let Some(result) = results.get(row.service.as_str()) {
                row.last_result = (*result).into();
            }
        }
    }
    Ok(rows)
}

pub(super) fn cron_files(manager: &super::Manager) -> Result<Vec<String>, ManageError> {
    let mut files = Vec::new();
    if manager.native_mac() {
        return Ok(files);
    }
    match fs::read_dir(&manager.cron_dir) {
        Ok(dir) => {
            for entry in dir {
                let entry = entry.map_err(file_error)?;
                if let Ok(name) = entry.file_name().into_string()
                    && valid_name(&name)
                    && entry.file_type().map_err(file_error)?.is_file()
                {
                    files.push(name);
                }
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(file_error(e)),
    }
    files.sort_unstable();
    Ok(files)
}

pub(super) fn list(op: &mut Operation<'_>) -> Reply {
    let files = cron_files(op.manager)?;
    let sources = std::iter::once(CronSource::User)
        .chain((op.caller.uid != 0).then_some(CronSource::Root))
        .chain(files.into_iter().map(CronSource::File));
    let mut groups = Vec::new();
    for source in sources {
        op.check()?;
        let jobs = load(op, &source).and_then(|(content, meta)| entries(op, &content, meta.is_some()));
        let (entries, error) = match jobs {
            Ok(entries) => (entries, None),
            Err(e) => (Vec::new(), Some(e)),
        };
        groups.push(CronGroup { source, entries, error });
    }
    let mut data = CronList { groups, timers: Vec::new() };
    if op.manager.native_mac() {
        return ManageReply::Data { data, truncated: false }.encode();
    }
    for scope in [Scope::System, Scope::User] {
        op.check()?;
        let (timers, error) = match timers(op, scope) {
            Ok(timers) => (timers, None),
            Err(e) => (Vec::new(), Some(e)),
        };
        data.timers.push(TimerGroup { scope, timers, error });
    }
    ManageReply::Data { data, truncated: false }.encode()
}

pub(super) fn timer_action(op: &Operation<'_>, scope: Scope, unit: &str, action: TimerAction) -> Reply {
    if !systemd::valid_unit(unit, ".timer") {
        return Err(ManageError::Invalid);
    }
    let output = match action {
        TimerAction::Enable => services::systemctl(op, scope, &["enable", "--now", "--", unit])?,
        TimerAction::Disable => services::systemctl(op, scope, &["disable", "--now", "--", unit])?,
        TimerAction::Run => {
            let text = systemctl_text(op, scope, &["show", "--property=Unit,Triggers", "--", unit])?;
            let target = service(&text).ok_or(ManageError::Invalid)?;
            services::systemctl(op, scope, &["start", "--", target])?
        }
    };
    ManageReply::Data {
        data: (),
        truncated: output.truncated,
    }
    .encode()
}
