//! Connection import records. Jumps reference other records in the same batch in hop order.
//! Validate hosts before using them as fallback names so a URI containing credentials cannot
//! become a display name. Flag populated unknown routing or trust fields, including false and
//! zero.
//!
//! `Incomplete` and `KeyProblem` are stored in the vault as JSON: variant and field names are the
//! storage format and must not change. `file` and `path` fields hold `Path::display()` text.
//!
//! Errors carry only paths, line numbers, field names and fixed text, never file content. Secrets
//! stay inside `Secret` (see `secret.rs`).
//!
//! shortcut: the routing-word list is a heuristic, replace it with the measured field table once a
//! real FinalShell 4.6 config is available.

pub mod file;
pub mod finalshell;
mod secret;
pub mod ssh_config;
pub mod tabular;

use std::fmt;
use std::net::Ipv6Addr;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use crate::secret::{Secret, Undecryptable};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    SshConfig,
    FinalShell,
    Csv,
    Json,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Batch {
    pub source: Source,
    pub records: Vec<Record>,
    pub skipped: Vec<Skipped>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    pub name: String,
    pub host: String,
    pub port: u16,
    pub user: String,
    pub group: Vec<String>,
    pub notes: String,
    pub auth: Vec<AuthSpec>,
    pub jump: Vec<usize>,
    pub proxy: Option<ProxySpec>,
    pub known_hosts: Option<Vec<PathBuf>>,
    pub password: Option<Secret>,
    pub proxy_password: Option<Secret>,
    pub incomplete: Vec<Incomplete>,
    pub ignored: Vec<String>,
    pub origin: Origin,
}

impl Record {
    pub fn same_connection(&self, b: &Record) -> bool {
        let Record {
            name: _,
            origin: _,
            ignored: _,
            host,
            port,
            user,
            group,
            notes,
            auth,
            jump,
            proxy,
            known_hosts,
            password,
            proxy_password,
            incomplete,
        } = self;
        (
            host,
            port,
            user,
            group,
            notes,
            auth,
            jump,
            proxy,
            known_hosts,
            password,
            proxy_password,
            incomplete,
        ) == (
            &b.host,
            &b.port,
            &b.user,
            &b.group,
            &b.notes,
            &b.auth,
            &b.jump,
            &b.proxy,
            &b.known_hosts,
            &b.password,
            &b.proxy_password,
            &b.incomplete,
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthSpec {
    Password,
    Agent,
    AgentPath(PathBuf),
    KeyboardInteractive,
    KeyFile { path: PathBuf, explicit: bool },
    KeyFingerprint(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProxyType {
    Socks5,
    Http,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProxySpec {
    pub kind: ProxyType,
    pub host: String,
    pub port: u16,
    pub user: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Origin {
    pub file: PathBuf,
    pub line: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skipped {
    pub name: String,
    pub origin: Origin,
    pub reason: SkipReason,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkipReason {
    NoHost,
    Trashed,
    NotSsh,
    InvalidHost,
    InvalidRow,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Incomplete {
    UnsupportedOption { option: String, file: String, line: u32 },
    UnknownOption { option: String, file: String, line: u32 },
    UnsupportedMatch { criterion: String, file: String, line: u32 },
    BadLine { file: String, line: u32 },
    IncludeFailed { file: String, line: u32 },
    UnresolvedToken { option: String, token: String },
    InvalidValue { field: String },
    UnknownField { field: String },
    NestedJump { hop: String },
    JumpNotImported { hop: String },
    MissingUser,
    NoAuthMethod,
    KeyUnusable { path: String, problem: KeyProblem },
    KeyNotFound { fingerprint: String },
    KeyAuthUnsupported,
    ProxyUnsupported,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeyProblem {
    Missing,
    Unreadable,
    TooLarge,
    Format,
    Unsupported,
    Certificate,
    NeedsPassphrase,
    BadPassphrase,
    TooManyRounds,
    Skipped,
    Changed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportError {
    NotFound(PathBuf),
    Unreadable(PathBuf),
    TooLarge(PathBuf),
    NotUtf8(PathBuf),
    Malformed { file: PathBuf, line: Option<u64>, message: &'static str },
    UnsupportedVersion(u64),
}

impl fmt::Display for ImportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ImportError::NotFound(path) => write!(f, "{} not found", path.display()),
            ImportError::Unreadable(path) => write!(f, "cannot read {}", path.display()),
            ImportError::TooLarge(path) => write!(f, "{} is too large", path.display()),
            ImportError::NotUtf8(path) => write!(f, "{} is not UTF-8 text", path.display()),
            ImportError::Malformed {
                file,
                line: Some(line),
                message,
            } => write!(f, "{}:{line}: {message}", file.display()),
            ImportError::Malformed { file, line: None, message } => write!(f, "{}: {message}", file.display()),
            ImportError::UnsupportedVersion(version) => write!(f, "unsupported format version {version}"),
        }
    }
}

impl std::error::Error for ImportError {}

const ROUTING_WORDS: [&str; 16] = [
    "proxy",
    "jump",
    "bastion",
    "gateway",
    "tunnel",
    "key",
    "identity",
    "auth",
    "agent",
    "cert",
    "known",
    "fingerprint",
    "hop",
    "verify",
    "strict",
    "trust",
];

pub(crate) fn clean_name(name: &str) -> String {
    name.chars().map(|c| if c.is_control() { ' ' } else { c }).collect()
}

pub(crate) fn valid_host(host: &str) -> bool {
    let host = match host.strip_prefix('[').and_then(|host| host.strip_suffix(']')) {
        Some(inner) if inner.parse::<Ipv6Addr>().is_ok() => inner,
        _ => host,
    };
    host.len() <= 253 && !host.contains(|c: char| c.is_whitespace() || c.is_control() || "/@?#\\\",[]".contains(c))
}

pub(crate) fn record_name(name: &str, host: &str) -> String {
    clean_name(if name.is_empty() && valid_host(host) { host } else { name })
}

pub(crate) fn clean_user(user: &str, incomplete: &mut Vec<Incomplete>) -> String {
    if user.chars().any(char::is_control) {
        incomplete.push(Incomplete::InvalidValue { field: "user".to_owned() });
    } else if !user.is_empty() {
        return user.to_owned();
    }
    incomplete.push(Incomplete::MissingUser);
    String::new()
}

pub(crate) fn unknown_field(field: &str, value: &Value, incomplete: &mut Vec<Incomplete>, ignored: &mut Vec<String>) {
    let lower = field.to_lowercase();
    let has_value = !value.is_null() && value.as_str() != Some("");
    if has_value && ROUTING_WORDS.iter().any(|word| lower.contains(word)) {
        incomplete.push(Incomplete::UnknownField { field: field.to_owned() });
    } else {
        ignore(field, ignored);
    }
}

pub(crate) fn ignore(field: &str, ignored: &mut Vec<String>) {
    push_new(ignored, field.to_owned());
}

pub(crate) fn push_new<T: PartialEq>(items: &mut Vec<T>, item: T) {
    if !items.contains(&item) {
        items.push(item);
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn unknown_field_needs_routing_word_and_value() {
        let mut incomplete = Vec::new();
        let mut ignored = Vec::new();
        for (field, value) in [
            ("Verify_Host", json!(false)),
            ("hop_count", json!(0)),
            ("ProxyName", json!("p")),
            ("jump_list", json!(null)),
            ("auth_note", json!("")),
            ("tab_color", json!("red")),
            ("tab_color", json!("blue")),
        ] {
            unknown_field(field, &value, &mut incomplete, &mut ignored);
        }
        let flagged: Vec<_> = ["Verify_Host", "hop_count", "ProxyName"]
            .map(|field| Incomplete::UnknownField { field: field.to_owned() })
            .into();
        assert_eq!(incomplete, flagged);
        assert_eq!(ignored, ["jump_list", "auth_note", "tab_color"]);
    }
}
