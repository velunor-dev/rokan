//! Read newest first. Stop both sources at the same deadline. Neither journal
//! messages nor account and address fields are sent to diagnostics.
use super::*;
use crate::manage::{Operation, logs};
use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom};
use std::time::{Duration, Instant};

fn local(at: u64) -> libc::tm {
    unsafe {
        let mut tm = std::mem::zeroed();
        libc::localtime_r(&(at as _), &mut tm);
        tm
    }
}
fn day(tm: &libc::tm) -> String {
    format!("{:04}-{:02}-{:02}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday)
}
fn timestamp(prefix: &str, now: u64) -> Option<u64> {
    let first = prefix.split_ascii_whitespace().next()?;
    if let Some((date, time)) = first.split_once('T') {
        let clock = time.get(..8)?;
        let zone = &time[8..];
        let date = std::ffi::CString::new(format!("{date} {clock}")).ok()?;
        let mut tm = unsafe { std::mem::zeroed() };
        let utc = unsafe {
            if libc::strptime(date.as_ptr(), c"%Y-%m-%d %H:%M:%S".as_ptr(), &mut tm).is_null() {
                return None;
            }
            libc::timegm(&mut tm)
        };
        let offset = if let Some(i) = zone.find(['+', '-']) {
            let (hours, minutes) = zone[i + 1..].split_once(':')?;
            let seconds = hours
                .parse::<i32>()
                .ok()?
                .checked_mul(3600)?
                .checked_add(minutes.parse::<i32>().ok()?.checked_mul(60)?)?;
            if zone.as_bytes()[i] == b'+' { seconds } else { seconds.checked_neg()? }
        } else {
            0
        };
        return utc.checked_sub(offset.into())?.try_into().ok();
    }
    if let Ok(at) = first.split('.').next()?.parse() {
        return Some(at);
    }
    let stamp = prefix.get(..15)?;
    let year = local(now).tm_year + 1900;
    let parse = |year| local_time(&format!("{year} {stamp}"), c"%Y %b %e %H:%M:%S");
    let at = parse(year)?;
    if at > now + 86400 { parse(year - 1) } else { Some(at) }
}
struct Scan {
    now: u64,
    since: u64,
    deadline: Instant,
    failed: HashSet<u32>,
    attackers: HashMap<String, Attacker>,
    result: Logins,
}
impl Scan {
    fn new(deadline: Instant) -> Self {
        let now = crate::now();
        let mut tm = local(now);
        tm.tm_hour = 0;
        tm.tm_min = 0;
        tm.tm_sec = 0;
        tm.tm_mday -= 6;
        let mut days = Vec::new();
        let mut since = 0;
        for i in 0..7 {
            tm.tm_isdst = -1;
            let at = unsafe { libc::mktime(&mut tm) } as u64;
            if i == 0 {
                since = at;
            }
            days.push(DayCount {
                day: day(&tm),
                ok: 0,
                failed: 0,
            });
            tm.tm_mday += 1;
        }
        Self {
            now,
            since,
            deadline,
            failed: HashSet::new(),
            attackers: HashMap::new(),
            result: Logins {
                days,
                attackers: vec![],
                recent: vec![],
                scanned: 0,
                truncated: false,
            },
        }
    }
    fn check(&mut self) -> Result<(), ManageError> {
        if self.result.scanned >= 200000 || Instant::now() >= self.deadline {
            self.result.truncated = true;
            Err(ManageError::Timeout)
        } else {
            Ok(())
        }
    }
    fn line(&mut self, bytes: &[u8]) -> Result<(), ManageError> {
        self.check()?;
        self.result.scanned += 1;
        if let Ok(line) = std::str::from_utf8(bytes) {
            self.parse(line);
        }
        Ok(())
    }
    fn parse(&mut self, line: &str) -> Option<()> {
        let (prefix, rest) = line.split_once(" sshd[").or_else(|| line.split_once(" sshd-session["))?;
        let (pid, message) = rest.split_once("]: ")?;
        let pid = pid.parse::<u32>().ok()?;
        let (event, remote) = message.rsplit_once(" from ")?;
        let address = firewall::source(remote.split_ascii_whitespace().next()?)?;
        let at = timestamp(prefix, self.now)?;
        if at < self.since || at > self.now + 1 {
            return None;
        }
        let date = day(&local(at));
        let count = self.result.days.iter_mut().find(|d| d.day == date)?;
        if let Some(ok) = event.strip_prefix("Accepted ") {
            let (method, user) = ok.split_once(" for ")?;
            let method = match method.split('/').next()? {
                "password" => LoginMethod::Password,
                "keyboard-interactive" => LoginMethod::KeyboardInteractive,
                "publickey" => LoginMethod::Publickey,
                _ => return None,
            };
            count.ok += 1;
            if user.len() <= 1024 {
                self.result.recent.push(Login {
                    at,
                    user: user.into(),
                    address,
                    method,
                });
                self.result.recent.sort_by_key(|l| std::cmp::Reverse(l.at));
                self.result.recent.truncate(50);
            }
        } else if (event.starts_with("Failed ") || event.starts_with("Invalid user ")) && self.failed.insert(pid) {
            count.failed += 1;
            let entry = self.attackers.entry(address.clone()).or_insert(Attacker {
                address,
                failed: 0,
                last: at,
                banned: false,
            });
            entry.failed += 1;
            entry.last = entry.last.max(at);
        }
        Some(())
    }
    fn journal(&mut self, op: &Operation<'_>) -> Result<(), ManageError> {
        let since = format!("@{}", self.since);
        let args = [
            "-q",
            "--no-pager",
            "-o",
            "short-unix",
            "--since",
            &since,
            "-u",
            "ssh",
            "-u",
            "sshd",
            "--reverse",
        ]
        .map(OsStr::new);
        let mut line = vec![];
        let out = exec::stream(Program::Journalctl, &args, op.command_limits()?, &mut |chunk| {
            self.check()?;
            for bytes in chunk.split_inclusive(|&b| b == b'\n') {
                if line.len() < 16384 {
                    line.extend_from_slice(bytes);
                }
                if bytes.ends_with(b"\n") {
                    self.line(&line)?;
                    line.clear();
                }
            }
            Ok(())
        })?;
        exec::checked(out)?;
        if !line.is_empty() {
            self.line(&line)?;
        }
        Ok(())
    }
    fn file(&mut self, mut file: fs::File) -> Result<(), ManageError> {
        let mut pos = file.metadata().map_err(file_error)?.len();
        let mut buf = [0; 16384];
        let mut tail = vec![];
        while pos > 0 {
            self.check()?;
            let n = pos.min(buf.len() as u64) as usize;
            pos -= n as u64;
            file.seek(SeekFrom::Start(pos)).map_err(file_error)?;
            file.read_exact(&mut buf[..n]).map_err(file_error)?;
            for &b in buf[..n].iter().rev() {
                if b == b'\n' {
                    if !tail.is_empty() {
                        tail.reverse();
                        self.line(&tail)?;
                        tail.clear();
                    }
                } else if tail.len() < buf.len() {
                    tail.push(b);
                }
            }
        }
        if !tail.is_empty() {
            tail.reverse();
            self.line(&tail)?;
        }
        Ok(())
    }
    fn files(&mut self, op: &Operation<'_>) -> Result<(), ManageError> {
        for name in ["auth.log", "secure"] {
            let mut found = false;
            for path in [name.to_owned(), format!("{name}.1")] {
                match logs::verified_file(op, &path) {
                    Ok(file) => {
                        found = true;
                        self.file(file)?
                    }
                    Err(ManageError::NotFound) => {}
                    Err(e) => return Err(e),
                }
            }
            if found {
                return Ok(());
            }
        }
        Err(ManageError::UNAVAILABLE)
    }
}
pub(in crate::manage) fn query(op: &Operation<'_>) -> Reply {
    let mut scan = Scan::new(op.deadline.min(Instant::now() + Duration::from_secs(10)));
    let result = match scan.journal(op) {
        Err(ManageError::Failed { .. } | ManageError::Unavailable { .. }) if scan.result.scanned == 0 => scan.files(op),
        r => r,
    };
    match result {
        Err(ManageError::Timeout) => scan.result.truncated = true,
        other => other?,
    }
    let mut data = scan.result;
    data.attackers = scan.attackers.into_values().collect();
    data.attackers
        .sort_by(|a, b| b.failed.cmp(&a.failed).then(b.last.cmp(&a.last)).then(a.address.cmp(&b.address)));
    data.attackers.truncate(20);
    if !data.attackers.is_empty() && Program::Fail2banClient.installed(&op.manager.limits) {
        data.truncated |= fail2ban::mark_banned(op.manager, &mut data.attackers, scan.deadline).is_err();
    }
    ManageReply::Data {
        truncated: data.truncated,
        data,
    }
    .encode()
}

#[test]
fn deadline_stops_without_reading_another_line() {
    let mut scan = Scan::new(Instant::now());
    assert_eq!(scan.line(b"ignored"), Err(ManageError::Timeout));
    assert!(scan.result.truncated);
    assert_eq!(scan.result.scanned, 0);
}
