//! Load OpenSSH config and includes for alias discovery. Follow OpenSSH readconf.c
//! tokenization. Preserve escaped trailing spaces and recognize comments only at unquoted
//! argument boundaries.
//!
//! Resolve relative includes under home/.ssh and sort matches bytewise. Globs support only *
//! and ?, with explicit leading dots for hidden names. Reject unsupported expansions and bound
//! depth, file count and bytes. Collect aliases even from inactive blocks and successful parts
//! of failed includes. See eval.rs for application rules.
//!
//! Index literal Host blocks to avoid quadratic scans. Never skip over a wildcard, Match or
//! malformed header that could change applicability.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use crate::{ImportError, Origin, file};

use super::SshEnv;
use super::eval::wildcard;

const MAX_FILE: u64 = 4 << 20;
const MAX_TOTAL: u64 = 16 << 20;
const MAX_FILES: usize = 1024;
const MAX_DEPTH: usize = 16;

pub(crate) struct Config {
    pub(super) path: PathBuf,
    pub(super) lines: Vec<Line>,
    literal: HashMap<String, Vec<usize>>,
    breaks: Vec<usize>,
}

pub(super) struct Line {
    pub(super) number: u32,
    pub(super) entry: Entry,
}

pub(super) enum Entry {
    Host(Vec<String>),
    Match(Vec<String>),
    Include { files: Vec<Config>, failed: bool },
    Option { keyword: String, args: Vec<String> },
    Bad { header: bool },
}

struct Reader<'a> {
    home: &'a Path,
    bytes: u64,
    files: usize,
}

impl Config {
    fn new(path: PathBuf, lines: Vec<Line>) -> Config {
        let mut literal: HashMap<String, Vec<usize>> = HashMap::new();
        let mut breaks = Vec::new();
        for (index, line) in lines.iter().enumerate() {
            match &line.entry {
                Entry::Host(patterns) => {
                    let positive: Vec<&String> = patterns.iter().filter(|pattern| !pattern.starts_with('!')).collect();
                    if positive.iter().any(|pattern| pattern.contains(['*', '?'])) {
                        breaks.push(index);
                    } else {
                        for pattern in positive {
                            let lines = literal.entry(pattern.clone()).or_default();
                            if lines.last() != Some(&index) {
                                lines.push(index);
                            }
                        }
                    }
                }
                Entry::Match(_) | Entry::Bad { header: true } => breaks.push(index),
                _ => {}
            }
        }
        breaks.push(lines.len());
        Config { path, lines, literal, breaks }
    }

    pub(super) fn next_candidate(&self, at: usize, alias: &str) -> usize {
        if self.breaks.binary_search(&at).is_ok() {
            return at;
        }
        let end = self.breaks[self.breaks.partition_point(|&index| index < at)];
        self.literal
            .get(alias)
            .and_then(|lines| lines.get(lines.partition_point(|&index| index < at)))
            .map_or(end, |&index| index.min(end))
    }

    pub(crate) fn aliases(&self) -> Vec<(String, Origin)> {
        let mut found = Vec::new();
        self.collect(&mut HashSet::new(), &mut found);
        found
    }

    fn collect<'a>(&'a self, seen: &mut HashSet<&'a str>, found: &mut Vec<(String, Origin)>) {
        for line in &self.lines {
            match &line.entry {
                Entry::Host(patterns) => {
                    for pattern in patterns {
                        if !pattern.contains(['*', '?', '!']) && seen.insert(pattern) {
                            let origin = Origin {
                                file: self.path.clone(),
                                line: Some(line.number),
                            };
                            found.push((pattern.clone(), origin));
                        }
                    }
                }
                Entry::Include { files, .. } => files.iter().for_each(|file| file.collect(seen, found)),
                _ => {}
            }
        }
    }
}

pub(crate) fn load(env: &SshEnv) -> Result<Config, ImportError> {
    let mut reader = Reader {
        home: &env.home,
        bytes: MAX_TOTAL,
        files: MAX_FILES,
    };
    reader.file(&env.config, 0)
}

pub(super) fn separator(os: &str, c: char) -> bool {
    c == '/' || (os == "windows" && c == '\\')
}

pub(super) fn absolute_in(os: &str, path: &str) -> bool {
    if os == "windows" {
        path.starts_with(r"\\") || matches!(path.as_bytes(), [drive, b':', b'/' | b'\\', ..] if drive.is_ascii_alphabetic())
    } else {
        path.starts_with('/')
    }
}

impl Reader<'_> {
    fn file(&mut self, path: &Path, depth: usize) -> Result<Config, ImportError> {
        if self.files == 0 {
            return Err(ImportError::TooLarge(path.to_owned()));
        }
        let bytes = file::read(path, MAX_FILE.min(self.bytes), true)?;
        self.files -= 1;
        self.bytes -= bytes.len() as u64;
        let text = std::str::from_utf8(&bytes).map_err(|_| ImportError::NotUtf8(path.to_owned()))?;
        let mut lines = Vec::new();
        for (number, raw) in (1..).zip(text.split('\n')) {
            if let Some(entry) = self.line(raw, depth) {
                lines.push(Line { number, entry });
            }
        }
        Ok(Config::new(path.to_owned(), lines))
    }

    fn line(&mut self, raw: &str, depth: usize) -> Option<Entry> {
        let line = raw.strip_suffix('\r').unwrap_or(raw).trim_start_matches([' ', '\t']);
        if line.is_empty() || line.starts_with('#') {
            return None;
        }
        let (keyword, rest) = line.split_at(line.find([' ', '\t', '=']).unwrap_or(line.len()));
        let rest = match rest.strip_prefix('=') {
            Some(rest) => rest,
            None => {
                let rest = rest.trim_start_matches([' ', '\t']);
                rest.strip_prefix('=').unwrap_or(rest)
            }
        };
        let header = keyword.eq_ignore_ascii_case("host") || keyword.eq_ignore_ascii_case("match");
        let Some(args) = split(rest).filter(|args| !args.is_empty()) else {
            return Some(Entry::Bad { header });
        };
        Some(if keyword.eq_ignore_ascii_case("host") {
            if args.iter().any(String::is_empty) {
                return Some(Entry::Bad { header });
            }
            Entry::Host(args)
        } else if keyword.eq_ignore_ascii_case("match") {
            Entry::Match(args)
        } else if keyword.eq_ignore_ascii_case("include") {
            let mut files = Vec::new();
            let mut failed = false;
            for arg in &args {
                failed |= self.include(arg, depth, &mut files).is_err();
            }
            Entry::Include { files, failed }
        } else if keyword.is_empty() {
            Entry::Bad { header }
        } else {
            Entry::Option {
                keyword: keyword.to_owned(),
                args,
            }
        })
    }

    fn include(&mut self, arg: &str, depth: usize, files: &mut Vec<Config>) -> Result<(), ()> {
        if arg.contains(['[', '%']) || arg.contains("${") {
            return Err(());
        }
        let os = std::env::consts::OS;
        let sep = |c| separator(os, c);
        let path = match arg.strip_prefix('~') {
            Some(rest) if rest.is_empty() || rest.starts_with(sep) => self.home.join(rest.trim_start_matches(sep)),
            Some(_) => return Err(()),
            None if absolute_in(os, arg) => PathBuf::from(arg),
            None => self.home.join(".ssh").join(arg),
        };
        let mut result = Ok(());
        for candidate in expand(&path)? {
            if depth == MAX_DEPTH {
                return Err(());
            }
            match self.file(&candidate, depth + 1) {
                Ok(config) => files.push(config),
                Err(ImportError::NotFound(_)) => {}
                Err(_) => result = Err(()),
            }
        }
        result
    }
}

fn split(text: &str) -> Option<Vec<String>> {
    let mut args = Vec::new();
    let mut chars = text.chars().peekable();
    loop {
        while chars.next_if(|c| matches!(c, ' ' | '\t')).is_some() {}
        if chars.peek().is_none_or(|&c| c == '#') {
            return Some(args);
        }
        let mut arg = String::new();
        let mut quote = None;
        while let Some(c) = chars.next() {
            match c {
                '\\' => match chars.next_if(|&next| matches!(next, '\\' | '"' | '\'') || (next == ' ' && quote.is_none())) {
                    Some(escaped) => arg.push(escaped),
                    None => arg.push('\\'),
                },
                ' ' | '\t' if quote.is_none() => break,
                '"' | '\'' if quote.is_none() => quote = Some(c),
                _ if quote == Some(c) => quote = None,
                _ => arg.push(c),
            }
        }
        if quote.is_some() {
            return None;
        }
        args.push(arg);
    }
}

fn expand(path: &Path) -> Result<Vec<PathBuf>, ()> {
    let mut found = vec![PathBuf::new()];
    for component in path.components() {
        let pattern = component.as_os_str().to_string_lossy();
        if !pattern.contains(['*', '?']) {
            found.iter_mut().for_each(|path| path.push(component));
            continue;
        }
        let mut next = Vec::new();
        for dir in &found {
            let entries = match fs::read_dir(dir) {
                Ok(entries) => entries,
                Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => continue,
                Err(_) => return Err(()),
            };
            for entry in entries {
                let name = entry.map_err(|_| ())?.file_name();
                let text = name.to_string_lossy();
                if (pattern.starts_with('.') || !text.starts_with('.')) && wildcard(&pattern, &text, false) {
                    next.push(dir.join(&name));
                }
            }
        }
        found = next;
    }
    found.sort_by(|a, b| a.as_os_str().cmp(b.as_os_str()));
    Ok(found)
}
