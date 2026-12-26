//! journalctl runs newest first so the byte limit keeps the most recent complete entries.
//! --cursor includes its anchor. Exclude that row and return the page in display order.
//! File requests name one or two relative components. Resolve internal links, then open
//! the canonical path from the log root down without following new links.
//! Services and groups may write below the root, and to the root itself (Debian's postgresql, Ubuntu's syslog). They
//! can swap what a name leads to at any time, so only what was opened counts: a regular file, and the one that was
//! resolved. Nonblocking, so a FIFO cannot hold the agent. A file may have more names, since Apache's rotatelogs links
//! the current log.
//! Keep the verified descriptor for all reads. A follow reports discontinuity
//! with an empty range so the client reloads even if no new bytes arrive after rotation.

use std::ffi::{CString, OsStr};
use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{Read, Seek, SeekFrom};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use rokan_collect::manage::{JournalEntry, JournalFilter, JournalPage, LogFile, LogRange, ManageError, ManageReply, Scope};

use super::files::open_at;
use super::{Operation, Program, Reply, checked, exec, file_error, services};

const JOURNAL_BYTES: usize = 1 << 20;
const RANGE: usize = 256 << 10;

fn journal_args(filter: &JournalFilter, history: bool, cursor: bool) -> Result<Vec<String>, ManageError> {
    let mut args = vec![
        "--no-pager".into(),
        "--output=json".into(),
        "--all".into(),
        "--output-fields=MESSAGE,PRIORITY,SYSLOG_IDENTIFIER,_COMM,_PID".into(),
    ];
    let user = filter.scope == Scope::User;
    args.push(if user { "--user" } else { "--system" }.into());
    if let Some(unit) = &filter.unit {
        services::validate(unit)?;
        let key = if user { "--user-unit" } else { "--unit" };
        args.push(format!("{key}={unit}"));
    }
    if let Some(priority) = filter.priority {
        if priority > 7 {
            return Err(ManageError::Invalid);
        }
        args.push(format!("--priority={priority}"));
    }
    if history
        && let (Some(start), Some(end)) = (filter.since, filter.until)
        && start > end
    {
        return Err(ManageError::Invalid);
    }
    if history
        && !cursor
        && let Some(since) = filter.since
    {
        args.push(format!("--since=@{since}"));
    }
    if history && let Some(until) = filter.until {
        args.push(format!("--until=@{until}"));
    }
    if let Some(keyword) = &filter.keyword {
        if keyword.contains(char::is_control) || keyword.len() > 4096 {
            return Err(ManageError::Invalid);
        }
        let mut grep = String::from("--grep=");
        for c in keyword.chars() {
            if r"\.^$|?*+()[]{}".contains(c) {
                grep.push('\\');
            }
            grep.push(c);
        }
        args.push(grep);
    }
    Ok(args)
}

pub(super) fn page(op: &Operation<'_>, filter: &JournalFilter, cursor: Option<&str>, limit: usize) -> Result<(JournalPage, bool), ManageError> {
    let mut args = journal_args(filter, true, cursor.is_some())?;
    args.push("--reverse".into());
    args.push(format!("--lines={}", limit + 1 + usize::from(cursor.is_some())));
    if let Some(cursor) = cursor {
        if cursor.is_empty() || cursor.contains(char::is_control) || cursor.len() > 4096 {
            return Err(ManageError::Invalid);
        }
        args.push(format!("--cursor={cursor}"));
    }
    let args = args.iter().map(OsStr::new).collect::<Vec<_>>();
    let output = op.command(filter.scope, Program::Journalctl, &args, JOURNAL_BYTES)?;
    let mut truncated = output.truncated;
    let mut entries = Vec::new();
    let mut oldest = None;
    let mut size = 64;
    for line in output.stdout.split_inclusive(|b| *b == b'\n') {
        if output.truncated && !line.ends_with(b"\n") {
            break;
        }
        let Some((id, entry)) = JournalEntry::parse(line) else {
            truncated = true;
            continue;
        };
        if cursor.is_some()
            && let Some(since) = filter.since
            && entry.timestamp.is_none_or(|us| us / 1_000_000 < since)
        {
            oldest = None;
            break;
        }
        if cursor == Some(&id) {
            continue;
        }
        size += entry.encoded_len() + 1;
        if entries.len() == limit || size + id.len() * 2 > JOURNAL_BYTES {
            truncated = true;
            break;
        }
        oldest = Some(id);
        entries.push(entry);
    }
    entries.reverse();
    Ok((
        JournalPage {
            entries,
            cursor: if truncated { oldest } else { None },
        },
        truncated,
    ))
}

pub(super) fn query(op: &Operation<'_>, filter: &JournalFilter, cursor: Option<&str>) -> Reply {
    let (data, truncated) = page(op, filter, cursor, 1000)?;
    ManageReply::Data { data, truncated }.encode()
}

pub(super) fn follow_journal(op: &mut Operation<'_>, filter: &JournalFilter) -> Reply {
    op.check_scope(filter.scope)?;
    let mut args = journal_args(filter, false, false)?;
    args.extend(["--follow".into(), "--lines=0".into()]);
    let args = args.iter().map(OsStr::new).collect::<Vec<_>>();
    let mut line = Vec::new();
    let limits = exec::Limits {
        user: (filter.scope == Scope::User).then_some(op.caller),
        ..op.manager.limits.clone()
    };
    let output = exec::stream(Program::Journalctl, &args, limits, &mut |bytes| {
        op.check()?;
        for part in bytes.split_inclusive(|b| *b == b'\n') {
            if line.len() + part.len() > JOURNAL_BYTES {
                return Err(ManageError::Invalid);
            }
            line.extend_from_slice(part);
            if part.ends_with(b"\n") {
                let (_, entry) = JournalEntry::parse(&line).ok_or(ManageError::Invalid)?;
                let data = JournalPage {
                    entries: vec![entry],
                    cursor: None,
                };
                op.chunk(&ManageReply::Data { data, truncated: false }.encode()?)?;
                line.clear();
            }
        }
        Ok(())
    })?;
    checked(output)?;
    Ok(Vec::new())
}

fn valid_path(path: &str) -> bool {
    path.split('/').count() <= 2
        && path
            .split('/')
            .all(|name| !matches!(name, "" | "." | "..") && !name.starts_with('-') && !name.contains(char::is_control))
}

fn resolve(root: &Path, path: &str) -> Result<(PathBuf, Metadata), ManageError> {
    if !valid_path(path) || path.ends_with(".gz") {
        return Err(ManageError::Invalid);
    }
    let root = root.canonicalize().map_err(file_error)?;
    let file = root.join(path).canonicalize().map_err(file_error)?;
    let relative = file.strip_prefix(&root).ok().and_then(Path::to_str).ok_or(ManageError::Invalid)?;
    if !valid_path(relative) || relative.ends_with(".gz") {
        return Err(ManageError::Invalid);
    }
    let meta = file.symlink_metadata().map_err(file_error)?;
    if !meta.is_file() {
        return Err(ManageError::Invalid);
    }
    Ok((file, meta))
}

fn open(root: &Path, path: &Path, meta: &Metadata) -> Result<File, ManageError> {
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(root)
        .map_err(file_error)?;
    for name in path.strip_prefix(root).map_err(|_| ManageError::Invalid)? {
        let name = CString::new(name.as_encoded_bytes()).map_err(|_| ManageError::Invalid)?;
        file = open_at(&file, &name, libc::O_NONBLOCK | libc::O_NOCTTY).map_err(file_error)?;
    }
    let actual = file.metadata().map_err(file_error)?;
    if !actual.is_file() || actual.dev() != meta.dev() || actual.ino() != meta.ino() {
        return Err(ManageError::Invalid);
    }
    Ok(file)
}

pub(super) fn list(root: &Path) -> Reply {
    let root = root.canonicalize().map_err(file_error)?;
    let mut dirs = vec![root.clone()];
    let mut files = Vec::new();
    let mut truncated = false;
    let mut size = 0;
    'dirs: while let Some(dir) = dirs.pop() {
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(_) if dir != root => continue,
            Err(e) => return Err(file_error(e)),
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = path.symlink_metadata() else { continue };
            if dir == root && meta.is_dir() {
                dirs.push(path);
                continue;
            }
            if !meta.is_file() {
                continue;
            }
            let Some(name) = path.strip_prefix(&root).ok().and_then(Path::to_str).filter(|name| valid_path(name)) else {
                continue;
            };
            size += 128 + name.len() * 2;
            if size > rokan_collect::REPLY_LIMIT {
                truncated = true;
                break 'dirs;
            }
            let Ok(name_c) = CString::new(path.as_os_str().as_encoded_bytes()) else {
                continue;
            };
            let readable = unsafe { libc::access(name_c.as_ptr(), libc::R_OK) == 0 };
            files.push(LogFile {
                path: name.into(),
                size: meta.len(),
                modified: meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .unwrap_or_default()
                    .as_secs(),
                readable,
                compressed: name.ends_with(".gz"),
            });
        }
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    ManageReply::Data { data: files, truncated }.encode()
}

pub(super) fn verified_file(op: &Operation<'_>, path: &str) -> Result<File, ManageError> {
    Ok(Log::new(op, path)?.file)
}
struct Log {
    path: PathBuf,
    meta: Metadata,
    file: File,
}

impl Log {
    fn new(op: &Operation<'_>, path: &str) -> Result<Self, ManageError> {
        let root = op.manager.logs.canonicalize().map_err(file_error)?;
        let (path, meta) = resolve(&root, path)?;
        let file = open(&root, &path, &meta)?;
        let log = Self { path, meta, file };
        log.verify()?;
        Ok(log)
    }

    fn identity(&self) -> String {
        format!("{}:{}", self.meta.dev(), self.meta.ino())
    }

    fn verify(&self) -> Result<(), ManageError> {
        let current = self.path.canonicalize().map_err(file_error)?;
        let meta = current.symlink_metadata().map_err(file_error)?;
        if current != self.path || !meta.is_file() || meta.dev() != self.meta.dev() || meta.ino() != self.meta.ino() {
            return Err(ManageError::Invalid);
        }
        Ok(())
    }

    fn range(&mut self, offset: Option<u64>, length: usize) -> Result<LogRange, ManageError> {
        let start = offset.unwrap_or_else(|| self.meta.len().saturating_sub(length as u64));
        self.file.seek(SeekFrom::Start(start)).map_err(file_error)?;
        let mut bytes = Vec::new();
        (&mut self.file).take(length as u64).read_to_end(&mut bytes).map_err(file_error)?;
        Ok(LogRange {
            identity: self.identity(),
            offset: start,
            bytes,
        })
    }
}

pub(super) fn read(op: &Operation<'_>, path: &str, offset: Option<u64>, length: u32) -> Reply {
    if length == 0 || offset.is_some_and(|offset| offset > i64::MAX as u64) {
        return Err(ManageError::Invalid);
    }
    let mut log = Log::new(op, path)?;
    let data = log.range(offset, RANGE.min(length as usize))?;
    ManageReply::Data {
        data,
        truncated: length as usize > RANGE,
    }
    .encode()
}

pub(super) fn search(op: &mut Operation<'_>, path: &str, keyword: &str) -> Reply {
    if keyword.is_empty() || keyword.contains(char::is_control) {
        return Err(ManageError::Invalid);
    }
    let mut log = Log::new(op, path)?;
    let mut offset = 0;
    let mut line = Vec::new();
    let mut matches = Vec::new();
    let mut used = 0;
    let mut truncated = false;
    'scan: while offset < log.meta.len() {
        op.check()?;
        let block = log.range(Some(offset), RANGE)?;
        if block.bytes.is_empty() {
            break;
        }
        offset += block.bytes.len() as u64;
        for part in block.bytes.split_inclusive(|b| *b == b'\n') {
            if line.len() + part.len() > RANGE {
                truncated = true;
                break 'scan;
            }
            line.extend_from_slice(part);
            if !part.ends_with(b"\n") {
                continue;
            }
            let text = String::from_utf8_lossy(&line);
            if text.contains(keyword) {
                used += text.len() + 3;
                if used > RANGE {
                    truncated = true;
                    break 'scan;
                }
                matches.push(text.trim_end_matches(['\r', '\n']).into());
            }
            line.clear();
        }
    }
    let last = String::from_utf8_lossy(&line);
    if !truncated && last.contains(keyword) {
        if used + last.len() + 3 <= RANGE {
            matches.push(last.into_owned());
        } else {
            truncated = true;
        }
    }
    ManageReply::Data { data: matches, truncated }.encode()
}

fn gap(op: &mut Operation<'_>, log: &Log) -> Reply {
    let data = LogRange {
        identity: log.identity(),
        offset: log.meta.len(),
        bytes: Vec::new(),
    };
    op.chunk(&ManageReply::Data { data, truncated: false }.encode()?)?;
    Ok(Vec::new())
}

pub(super) fn follow_file(op: &mut Operation<'_>, path: &str, expected: Option<u64>, identity: Option<&str>) -> Reply {
    let mut log = Log::new(op, path)?;
    let mut offset = log.meta.len();
    if expected.is_some_and(|n| n != offset) || identity.is_some_and(|id| id != log.identity()) {
        return gap(op, &log);
    }
    loop {
        op.check()?;
        let (current, meta) = match resolve(&op.manager.logs, path) {
            Err(ManageError::NotFound) => {
                std::thread::sleep(Duration::from_millis(100));
                continue;
            }
            result => result?,
        };
        if current != log.path || meta.dev() != log.meta.dev() || meta.ino() != log.meta.ino() {
            return gap(op, &Log::new(op, path)?);
        }
        if meta.len() < offset {
            log.meta = meta;
            return gap(op, &log);
        }
        if meta.len() == offset {
            std::thread::sleep(Duration::from_millis(100));
            continue;
        }
        let data = log.range(Some(offset), RANGE)?;
        offset += data.bytes.len() as u64;
        op.chunk(&ManageReply::Data { data, truncated: false }.encode()?)?;
    }
}
