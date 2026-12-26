//! Snapshot the rotations under the writer lock, then redact and publish beside the destination.
//! Collect identifiers across all files first. Use the longest match in the original text so
//! aliases are never reinterpreted. Unknown domain names outside marked fields may remain.

use super::{LOCK_FILE, LOG_FILES, flush, lock, optional};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, ErrorKind, Read, Write};
use std::net::IpAddr;
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

#[derive(Default)]
pub struct Known {
    pub hosts: Vec<String>,
    pub addrs: Vec<String>,
    pub users: Vec<String>,
}

pub fn export(dir: &Path, out: &Path, redact: Option<&Known>) -> io::Result<()> {
    flush();
    let mut bytes = Vec::new();
    {
        let name = out.file_name().ok_or(ErrorKind::InvalidInput)?;
        let parent = out.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
        if (name.eq_ignore_ascii_case(LOCK_FILE) || LOG_FILES.iter().any(|file| name.eq_ignore_ascii_case(file)))
            && parent.canonicalize()? == dir.canonicalize()?
        {
            return Err(ErrorKind::InvalidInput.into());
        }
        let mut options = File::options();
        options.read(true);
        #[cfg(unix)]
        options.custom_flags(libc::O_NOFOLLOW);
        let _lock = lock(dir)?;
        for name in LOG_FILES.iter().rev() {
            if let Some(mut file) = optional(options.open(dir.join(name)))? {
                file.read_to_end(&mut bytes)?;
            }
        }
    }
    if let Some(known) = redact {
        let text = String::from_utf8_lossy(&bytes);
        bytes = known.redact(&text).into_bytes();
    }
    let id = getrandom::u64().map_err(|_| io::Error::other("cannot generate temporary file name"))?;
    let tmp = out.with_file_name(format!(".rokan-{id:x}.tmp"));
    let mut options = File::options();
    options.write(true).create_new(true);
    #[cfg(unix)]
    options.mode(0o600);
    let mut file = options.open(&tmp)?;
    let result = (|| {
        #[cfg(windows)]
        rokan_winsec::protect_path(&tmp)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        crate::local_fs::rename_durable(&tmp, out)
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

const FIELDS: [&str; 3] = ["host", "addr", "user"];

fn quoted(input: &str) -> Option<(&str, String)> {
    let mut chars = input.char_indices();
    let mut value = String::new();
    while let Some((i, c)) = chars.next() {
        value.push(match c {
            '"' => return Some((&input[..i], value)),
            '\\' => match chars.next()?.1 {
                'n' => '\n',
                'r' => '\r',
                't' => '\t',
                '0' => '\0',
                'u' => {
                    let (open, '{') = chars.next()? else { return None };
                    let (close, _) = chars.find(|(_, c)| *c == '}')?;
                    char::from_u32(u32::from_str_radix(&input[open + 1..close], 16).ok()?)?
                }
                c => c,
            },
            c => c,
        });
    }
    None
}

fn identifiers(text: &str, known: &Known) -> HashMap<String, (String, &'static str)> {
    let mut values = HashMap::new();
    let mut add = |raw: &str, value: &str, kind| {
        if !value.is_empty() {
            for key in [raw, value] {
                values.entry(key.to_owned()).or_insert_with(|| (value.to_owned(), kind));
            }
        }
    };
    for line in text.lines() {
        let mut rest = line.trim_start();
        while !rest.is_empty() {
            if let Some((kind, tail)) = FIELDS.iter().find_map(|&key| Some((key, rest.strip_prefix(key)?.strip_prefix('=')?))) {
                if let Some(body) = tail.strip_prefix('"')
                    && let Some((raw, value)) = quoted(body)
                {
                    add(raw, &value, kind);
                    rest = body[raw.len() + 1..].trim_start();
                    continue;
                }
                let raw = tail.split(char::is_whitespace).next().unwrap_or_default();
                add(raw, raw, kind);
            }
            rest = rest.split_once(char::is_whitespace).map_or("", |(_, next)| next.trim_start());
        }
    }
    for (kind, list) in FIELDS.into_iter().zip([&known.hosts, &known.addrs, &known.users]) {
        for value in list {
            let debug = format!("{value:?}");
            add(&debug[1..debug.len() - 1], value, kind);
        }
    }
    values
}

fn word(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '-' | '.' | '_')
}

fn ip_literal(text: &str) -> Option<&str> {
    let len = text.bytes().take(46).take_while(|b| b.is_ascii_hexdigit() || matches!(b, b'.' | b':')).count();
    let token = text[..len].trim_end_matches('.');
    if !token.contains([':', '.']) || text[len..].starts_with(char::is_alphanumeric) {
        return None;
    }
    if token.parse::<IpAddr>().is_ok() {
        return Some(token);
    }
    let (address, _) = token.rsplit_once(':')?;
    address.parse::<IpAddr>().ok().map(|_| address)
}

impl Known {
    fn redact(&self, text: &str) -> String {
        let values = identifiers(text, self);
        let mut candidates = HashMap::<u8, Vec<_>>::new();
        for (key, (value, kind)) in &values {
            candidates.entry(key.as_bytes()[0]).or_default().push((key.as_str(), value.as_str(), *kind));
        }
        for group in candidates.values_mut() {
            group.sort_unstable_by_key(|(key, ..)| std::cmp::Reverse(key.len()));
        }

        let mut aliases = HashMap::new();
        let mut counts = HashMap::new();
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(first) = rest.chars().next() {
            let previous = text[..text.len() - rest.len()].chars().next_back();
            let literal = candidates.get(&rest.as_bytes()[0]).and_then(|group| {
                group.iter().copied().find(|&(key, _, kind)| {
                    let Some(tail) = rest.strip_prefix(key) else { return false };
                    let end = !tail.starts_with(word) || tail.strip_prefix('.').is_some_and(|s| s.is_empty() || s.starts_with(char::is_whitespace));
                    kind == "addr" || (!previous.is_some_and(word) && end)
                })
            });
            let ip = if (first.is_ascii_hexdigit() || first == ':') && !previous.is_some_and(|c| c.is_alphanumeric() || matches!(c, '.' | '_')) {
                ip_literal(rest)
            } else {
                None
            };
            let matched = match (literal, ip) {
                (Some(m), Some(ip)) if m.0.len() >= ip.len() => Some(m),
                (_, Some(ip)) => Some((ip, ip, "ip")),
                (m, None) => m,
            };
            if let Some((key, value, kind)) = matched {
                let alias = aliases.entry(value).or_insert_with(|| {
                    let n = counts.entry(kind).or_insert(0);
                    *n += 1;
                    format!("{kind}-{n}")
                });
                out.push_str(alias);
                rest = &rest[key.len()..];
            } else {
                out.push(first);
                rest = &rest[first.len_utf8()..];
            }
        }
        out
    }
}
