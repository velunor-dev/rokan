//! Wire types and host-independent checks shared by the site form and agent.
//! Passwords absent from an update keep their existing hashes. Only the host can
//! verify those users, certificate bindings, port availability and filesystem state.

use std::collections::HashSet;
use std::fmt;

use crate::manage::{ManageError, NginxRead};
use serde::{Deserialize, Serialize};

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Secret(zeroize::Zeroizing<String>);

impl From<String> for Secret {
    fn from(value: String) -> Self {
        Self(value.into())
    }
}

impl Secret {
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<redacted>")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SiteType {
    Proxy,
    Static,
    Redirect,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum CertRef {
    Rokan { id: String },
    Certbot { name: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct SiteTls {
    pub port: u16,
    pub cert: CertRef,
    pub redirect: bool,
    pub hsts: bool,
    pub http2: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct SiteProxy {
    pub path: String,
    pub target: String,
    pub websocket: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct SiteRedirect {
    pub target: String,
    pub permanent: bool,
    pub keep_path: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct SiteRule {
    pub path: String,
    pub target: String,
    pub permanent: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct SiteUser {
    pub name: String,
    pub password: Option<Secret>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct SiteLimit {
    pub rate: u32,
    pub burst: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct SiteSettings {
    pub name: String,
    pub kind: SiteType,
    pub domains: Vec<String>,
    pub http: Option<u16>,
    pub https: Option<SiteTls>,
    pub proxies: Vec<SiteProxy>,
    pub root: Option<String>,
    pub index: Vec<String>,
    pub redirect: Option<SiteRedirect>,
    pub rules: Vec<SiteRule>,
    pub users: Vec<SiteUser>,
    pub limit: Option<SiteLimit>,
    pub origin: Option<SiteOrigin>,
    pub ban: Option<SiteBan>,
    pub custom: String,
    #[serde(default = "stats_enabled")]
    pub stats: bool,
}

fn stats_enabled() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SiteFault {
    OriginUnsupported,
    BanNeedsLimit,
    OriginRange { value: String },
    Name,
    NameTaken,
    Domains,
    Domain { value: String },
    DomainTaken { domain: String, port: u16, site: String },
    Listen,
    Port { port: u16 },
    PortBusy { port: u16, process: String },
    Proxies,
    Path { value: String },
    PathRepeated { value: String },
    Target { value: String },
    Root,
    RootMissing,
    Index,
    Redirect,
    User { value: String },
    UserPassword { value: String },
    NoWorkerGroup,
    Limit,
    Custom,
    Cert,
    NoDirectory,
    TooMany,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Installer {
    Apt,
    Dnf,
    Pacman,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstallFailure {
    StaleMirror,
    UpgradeRequired,
    Locked,
    Signature,
    UntrustedKey,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstallNote {
    RepoUnsupported,
    RepoUnreachable,
    IncludeAdded { backup: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct PackageVersion {
    pub installed: Option<String>,
    pub available: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Unmanaged {
    NoBinary,
    OtherConfig { path: String },
    StatusUnknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NginxStatus {
    Absent { installer: Option<Installer> },
    Unmanaged { reason: Unmanaged },
    Stopped,
    Running,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SiteCondition {
    Enabled,
    Disabled,
    Edited,
    Missing,
    Unloaded,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct SiteTlsInfo {
    pub cert: Option<CertRef>,
    pub path: String,
    pub not_before: Option<u64>,
    pub not_after: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct SiteRow {
    pub name: Option<String>,
    pub kind: Option<SiteType>,
    pub condition: SiteCondition,
    pub revision: Option<u64>,
    pub domains: Vec<String>,
    pub listen: Vec<String>,
    pub tls: Option<SiteTlsInfo>,
    pub target: Option<String>,
    pub file: String,
    pub line: u32,
    pub siblings: Vec<String>,
    pub access_log: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Pending {
    None,
    Restored { at: u64 },
    RestoreFailed { message: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Selinux {
    Off,
    Allowed,
    Blocked,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IncludeState {
    Present,
    Needed { path: String, line: String },
    Manual { line: String, reason: IncludeManual },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IncludeManual {
    NoHttpBlock,
    OtherMainConfig,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct IncludeResult {
    pub backup: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PackageSource {
    Official,
    System,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct SiteOverview {
    pub installer: Option<crate::sites::Installer>,
    pub nginx_source: Option<PackageSource>,
    pub include: IncludeState,
    pub status: NginxStatus,
    pub version: Option<String>,
    pub directory: Option<String>,
    pub read: NginxRead,
    pub broken: Option<String>,
    pub pending: Pending,
    pub selinux: Selinux,
    pub worker_group: bool,
    pub realip: bool,
    pub sites: Vec<SiteRow>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SiteAction {
    Created,
    Saved,
    Enabled,
    Disabled,
    Restored,
    Overwritten,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct SiteVersion {
    pub id: String,
    pub at: u64,
    pub action: SiteAction,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct SiteDetail {
    pub settings: SiteSettings,
    pub revision: u64,
    pub enabled: bool,
    pub owns_root: bool,
    pub config: String,
    pub history: Vec<SiteVersion>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum SiteChange {
    Enable,
    Disable,
    Delete { root: bool },
    Restore { version: String },
    Overwrite,
    Detach,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApplyOutcome {
    Applied,
    RootMounted,
    RootReferenced,
    NotRunning,
    SavedInvalid { output: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct SiteApplied {
    pub added_self: Option<String>,
    pub ban_pending: bool,
    pub ban_error: Option<crate::manage::ManageError>,
    pub outcome: ApplyOutcome,
    pub revision: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct FileBackup {
    pub id: String,
    pub at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct SiteFile {
    pub path: String,
    pub content: String,
    pub digest: String,
    pub sites: Vec<String>,
    pub backups: Vec<FileBackup>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum FileChange {
    Save { content: String },
    Restore { backup: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CertOrigin {
    Uploaded,
    Issued,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct RokanCert {
    #[serde(default)]
    pub issued: Option<IssuedMeta>,
    #[serde(default)]
    pub incomplete: bool,
    pub id: String,
    pub origin: CertOrigin,
    pub public: bool,
    pub used_by: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CertFault {
    Chain,
    Order,
    NotYetValid,
    Expired,
    Key,
    KeyEncrypted,
    KeyKind,
    Mismatch,
    Uncovered { domains: Vec<String> },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct CertStored {
    pub id: String,
    pub outcome: ApplyOutcome,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstallChunk {
    Idle,
    Started {
        package: crate::security::Package,
        installer: Installer,
        action: crate::security::PackageAction,
    },
    Output {
        text: String,
    },
    Slow,
    Done {
        installed: bool,
        enabled: bool,
        started: bool,
        code: Option<i32>,
        failure: Option<InstallFailure>,
        notes: Vec<InstallNote>,
        version: Option<PackageVersion>,
    },
}

#[derive(Serialize, Deserialize)]
pub struct StoredSite {
    pub settings: SiteSettings,
    pub revision: u64,
    pub enabled: bool,
    pub directory: String,
    pub digest: String,
    pub owns_root: bool,
}

impl StoredSite {
    pub fn encode(&self) -> Result<Vec<u8>, ManageError> {
        serde_json::to_vec(self).map_err(|_| ManageError::Invalid)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, ManageError> {
        serde_json::from_slice(bytes).map_err(|_| ManageError::Invalid)
    }
}

impl SiteRow {
    pub fn encoded_len(&self) -> usize {
        serde_json::to_vec(self).map_or(crate::REPLY_LIMIT, |bytes| bytes.len())
    }
}

pub fn domain_key(domain: &str) -> String {
    domain.strip_suffix('.').unwrap_or(domain).to_ascii_lowercase()
}

fn hostname(value: &str) -> bool {
    value
        .strip_suffix('.')
        .unwrap_or(value)
        .split('.')
        .all(|label| !label.is_empty() && label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
}

fn safe(value: &str) -> bool {
    !value.is_empty() && !value.contains(['$', ';', '{', '}', '"', '\'', '\\']) && !value.chars().any(|c| c.is_control() || c.is_whitespace())
}

fn valid_root(path: &str) -> bool {
    if !path.starts_with('/') || !safe(path) {
        return false;
    }
    let mut parts = path.split('/').filter(|part| !matches!(*part, "" | "."));
    if parts.clone().any(|part| part == "..") {
        return false;
    }
    match parts.next() {
        None | Some("etc" | "root") => false,
        Some("opt") => parts.next() != Some("rokan-agent"),
        _ => true,
    }
}

fn target(value: &str) -> Result<(), SiteFault> {
    let invalid = || SiteFault::Target { value: value.into() };
    let url = value.strip_prefix("http://").or_else(|| value.strip_prefix("https://")).ok_or_else(invalid)?;
    let authority = url.split('/').next().unwrap();
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) if !authority.ends_with(']') => (host, Some(port)),
        _ => (authority, None),
    };
    let valid_host = match host.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        Some(ip) => ip.parse::<std::net::Ipv6Addr>().is_ok(),
        None => hostname(host),
    };
    if !safe(value) || !valid_host || port.is_some_and(|p| !p.bytes().all(|b| b.is_ascii_digit()) || !matches!(p.parse::<u16>(), Ok(1..))) {
        return Err(invalid());
    }
    Ok(())
}

pub fn valid_name(name: &str) -> bool {
    name.len() <= 63
        && name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'-'))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SiteField {
    Name,
    Domains,
    Http,
    Https,
    Cert,
    Proxies,
    Root,
    Index,
    Redirect,
    Rules,
    Users,
    Origin,
    Ban,
    Limit,
    Custom,
    ProxyPath { row: u32 },
    ProxyTarget { row: u32 },
    RulePath { row: u32 },
    RuleTarget { row: u32 },
    User { row: u32 },
    Password { row: u32 },
    Rate,
    Burst,
    DomainTaken,
    PortBusy,
    NoWorker,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SitePart {
    All,
    Name,
    Domains,
    Listen,
    Routes,
    Users,
    Limits,
    Custom,
}

impl SiteSettings {
    pub fn validate(&self) -> Result<(), SiteFault> {
        self.check(|_, fault| Err(fault))
    }

    pub fn check(&self, report: impl FnMut(SiteField, SiteFault) -> Result<(), SiteFault>) -> Result<(), SiteFault> {
        self.check_part(SitePart::All, report)
    }

    pub fn check_part(&self, part: SitePart, mut report: impl FnMut(SiteField, SiteFault) -> Result<(), SiteFault>) -> Result<(), SiteFault> {
        use SiteFault::*;
        use SiteField as F;
        if matches!(part, SitePart::All | SitePart::Name) && !valid_name(&self.name) {
            report(F::Name, Name)?;
        }
        for (group, field, count, max) in [
            (SitePart::Domains, F::Domains, self.domains.len(), 100),
            (SitePart::Routes, F::Proxies, self.proxies.len(), 50),
            (SitePart::Routes, F::Rules, self.rules.len(), 50),
            (SitePart::Users, F::Users, self.users.len(), 50),
        ] {
            if (part == SitePart::All || part == group) && count > max {
                report(field, TooMany)?;
            }
        }
        if matches!(part, SitePart::All | SitePart::Domains) {
            if self.domains.is_empty() {
                report(F::Domains, Domains)?;
            }
            for domain in &self.domains {
                if !hostname(domain.strip_prefix("*.").unwrap_or(domain)) {
                    report(F::Domains, Domain { value: domain.clone() })?;
                }
            }
        }
        if matches!(part, SitePart::All | SitePart::Listen) {
            let https = self.https.as_ref().map(|tls| tls.port);
            for (field, port) in [(F::Http, self.http), (F::Https, https)] {
                if port == Some(0) {
                    report(field, Port { port: 0 })?;
                }
            }
            if self.http == https && https != Some(0) {
                report(if https.is_some() { F::Https } else { F::Http }, Listen)?;
            }
        }
        if matches!(part, SitePart::All | SitePart::Routes) {
            if (self.kind == SiteType::Proxy) == self.proxies.is_empty() {
                report(F::Proxies, Proxies)?;
            }
            if self.kind == SiteType::Static {
                if !self.root.as_deref().is_some_and(valid_root) {
                    report(F::Root, Root)?;
                }
                if self.index.is_empty()
                    || self
                        .index
                        .iter()
                        .any(|s| !safe(s) || s.contains('/') || s.starts_with('#') || matches!(s.as_str(), "." | ".."))
                {
                    report(F::Index, Index)?;
                }
            } else if self.root.is_some() || !self.index.is_empty() {
                report(F::Root, Root)?;
            }
            if (self.kind == SiteType::Redirect) != self.redirect.is_some() {
                report(F::Redirect, Redirect)?;
            }
            if let Some(redirect) = &self.redirect {
                if !self.rules.is_empty() {
                    report(F::Redirect, Redirect)?;
                }
                if let Err(fault) = target(&redirect.target) {
                    report(F::Redirect, fault)?;
                }
            }
            let mut paths = HashSet::new();
            let proxies = self
                .proxies
                .iter()
                .zip(0..)
                .map(|(p, row)| (&p.path, &p.target, F::ProxyPath { row }, F::ProxyTarget { row }));
            let rules = self
                .rules
                .iter()
                .zip(0..)
                .map(|(r, row)| (&r.path, &r.target, F::RulePath { row }, F::RuleTarget { row }));
            for (path, url, path_field, target_field) in proxies.chain(rules) {
                if !safe(path) || !path.starts_with('/') {
                    report(path_field, Path { value: path.clone() })?;
                } else if !paths.insert(path) {
                    report(path_field, PathRepeated { value: path.clone() })?;
                }
                if let Err(fault) = target(url) {
                    report(target_field, fault)?;
                }
            }
        }
        if matches!(part, SitePart::All | SitePart::Users) {
            let mut users = HashSet::new();
            for (user, row) in self.users.iter().zip(0..) {
                if !safe(&user.name) || user.name.contains(':') || !users.insert(&user.name) {
                    report(F::User { row }, User { value: user.name.clone() })?;
                }
            }
        }
        if matches!(part, SitePart::All | SitePart::Limits) {
            if let Some(ban) = self.ban {
                if self.limit.is_none() {
                    report(F::Ban, BanNeedsLimit)?;
                }
                if [ban.maxretry, ban.findtime, ban.bantime].contains(&0) {
                    report(F::Ban, Limit)?;
                }
            }
            if let Some(SiteOrigin::Custom { ranges }) = &self.origin {
                if ranges.is_empty() {
                    report(F::Origin, OriginRange { value: String::new() })?;
                }
                for value in ranges {
                    let (ip, prefix) = value.split_once('/').map_or((value.as_str(), None), |(a, b)| (a, Some(b)));
                    let valid = ip.parse::<std::net::IpAddr>().is_ok_and(|a| {
                        prefix.is_none_or(|s| s.bytes().all(|b| b.is_ascii_digit()) && s.parse::<u8>().is_ok_and(|p| p <= if a.is_ipv4() { 32 } else { 128 }))
                    });
                    if !valid {
                        report(F::Origin, OriginRange { value: value.clone() })?;
                    }
                }
            }
            if let Some(limit) = self.limit {
                if !(1..=10000).contains(&limit.rate) {
                    report(F::Rate, Limit)?;
                }
                if limit.burst > 10000 {
                    report(F::Burst, Limit)?;
                }
            }
        }
        if matches!(part, SitePart::All | SitePart::Custom) && self.custom.len() > 16 * 1024 {
            report(F::Custom, Custom)?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Validation {
    Http,
    Dns,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IssueSite {
    pub name: String,
    pub revision: u64,
    pub port: u16,
    pub redirect: bool,
    pub hsts: bool,
    pub http2: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DnsRecord {
    pub name: String,
    pub value: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IssueStep {
    Probe,
    Account,
    Order,
    Validate,
    Finalize,
    Download,
    Deploy,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IssueFault {
    Probe { domain: String, status: Option<u16>, body: String },
    WildcardNeedsDns,
    RateLimited { next: u64 },
    Authorization { detail: String },
    DnsTimeout,
    CaUnreachable,
    CaResponse,
    OrderTimeout,
    Aborted,
    Busy,
    Restarted,
    Storage,
    Deployment,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeployFault {
    Download,
    Busy,
    Config,
    Reload,
    Storage,
    Restarted,
    Bind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BindOutcome {
    Bound,
    Conflict,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IssueState {
    Idle,
    Running { step: IssueStep },
    WaitingDns { records: Vec<DnsRecord>, deadline: u64 },
    Issued { cert: String, deploy: DeployFault },
    Done { cert: String, staging: bool, bound: Option<BindOutcome> },
    Failed { reason: IssueFault },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attempt {
    pub at: u64,
    pub ok: bool,
    pub reason: Option<IssueFault>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IssuedMeta {
    pub validation: Validation,
    pub staging_account: bool,
    pub auto_renew: bool,
    pub last_attempt: Option<Attempt>,
    pub next_attempt: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CertMeta {
    pub origin: CertOrigin,
    #[serde(default)]
    pub domains: Vec<String>,
    #[serde(default)]
    pub issued: Option<IssuedMeta>,
}

#[test]
fn old_upload_metadata() {
    let meta: CertMeta = serde_json::from_str(r#"{"origin":"uploaded","uploaded_at":1}"#).unwrap();
    assert!(meta.issued.is_none());
    let cert: RokanCert = serde_json::from_str(r#"{"origin":"uploaded","id":"a","public":false,"used_by":[]}"#).unwrap();
    assert!(cert.issued.is_none());
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::manage::ManageRequest;

    fn proxy() -> SiteSettings {
        SiteSettings {
            name: "web-1".into(),
            kind: SiteType::Proxy,
            domains: vec!["*.Example.org.".into(), "xn--abc.com".into()],
            http: Some(80),
            https: Some(SiteTls {
                port: 443,
                cert: CertRef::Certbot { name: "example.org".into() },
                redirect: true,
                hsts: false,
                http2: true,
            }),
            proxies: vec![SiteProxy {
                path: "/".into(),
                target: "http://[::1]:8080/api".into(),
                websocket: true,
            }],
            root: None,
            index: vec![],
            redirect: None,
            rules: vec![SiteRule {
                path: "/old".into(),
                target: "https://example.org".into(),
                permanent: false,
            }],
            users: vec![SiteUser {
                name: "user".into(),
                password: None,
            }],
            limit: Some(SiteLimit { rate: 1, burst: 0 }),
            origin: None,
            ban: None,
            custom: String::new(),
            stats: true,
        }
    }

    #[test]
    fn site_settings_stats_defaults_true() {
        let mut json = serde_json::to_value(proxy()).unwrap();
        json.as_object_mut().unwrap().remove("stats");
        let site: SiteSettings = serde_json::from_value(json).unwrap();
        assert_eq!(serde_json::to_value(site).unwrap()["stats"], true);
    }

    fn static_site() -> SiteSettings {
        SiteSettings {
            kind: SiteType::Static,
            proxies: vec![],
            root: Some("/var/www/example".into()),
            index: vec!["index.html".into()],
            ..proxy()
        }
    }

    #[test]
    fn valid_settings_and_normalized_names() {
        assert_eq!(domain_key("WWW.Example.com."), "www.example.com");
        assert_eq!(proxy().validate(), Ok(()));
        assert_eq!(static_site().validate(), Ok(()));
        let redirect = SiteSettings {
            kind: SiteType::Redirect,
            proxies: vec![],
            rules: vec![],
            http: None,
            redirect: Some(SiteRedirect {
                target: "https://localhost".into(),
                permanent: true,
                keep_path: true,
            }),
            ..proxy()
        };
        assert_eq!(redirect.validate(), Ok(()));
        let mut full = proxy();
        full.name = "a".repeat(63);
        full.domains = (0..100).map(|i| format!("host{i}")).collect();
        full.users = (0..50)
            .map(|i| SiteUser {
                name: format!("u{i}"),
                password: None,
            })
            .collect();
        full.proxies = (0..50)
            .map(|i| SiteProxy {
                path: format!("/p{i}"),
                ..proxy().proxies.remove(0)
            })
            .collect();
        full.rules = (0..50)
            .map(|i| SiteRule {
                path: format!("/r{i}"),
                ..proxy().rules.remove(0)
            })
            .collect();
        full.custom = "a".repeat(16384);
        full.limit = Some(SiteLimit { rate: 10000, burst: 10000 });
        assert_eq!(full.validate(), Ok(()));
    }

    #[test]
    fn invalid_names_and_listeners() {
        for name in ["", "-web", ".web", "Web", "../x", &"x".repeat(64)] {
            assert_eq!(SiteSettings { name: name.into(), ..proxy() }.validate(), Err(SiteFault::Name));
        }
        assert_eq!(SiteSettings { domains: vec![], ..proxy() }.validate(), Err(SiteFault::Domains));
        for domain in ["", "a..b", "a.*.b", "a*", "a..", "_test", "a/b"] {
            assert!(matches!(
                SiteSettings {
                    domains: vec![domain.into()],
                    ..proxy()
                }
                .validate(),
                Err(SiteFault::Domain { .. })
            ));
        }
        assert_eq!(
            SiteSettings {
                http: None,
                https: None,
                ..proxy()
            }
            .validate(),
            Err(SiteFault::Listen)
        );
        assert_eq!(SiteSettings { http: Some(443), ..proxy() }.validate(), Err(SiteFault::Listen));
        assert_eq!(SiteSettings { http: Some(0), ..proxy() }.validate(), Err(SiteFault::Port { port: 0 }));
        let mut site = proxy();
        site.https.as_mut().unwrap().port = 0;
        assert_eq!(site.validate(), Err(SiteFault::Port { port: 0 }));
    }

    #[test]
    fn reject_directive_injection() {
        for ch in [';', '{', '}', '"', '\'', '$', ' ', '\n', '\\', '\0'] {
            let mut site = proxy();
            site.domains[0] = format!("a{ch}b");
            assert!(matches!(site.validate(), Err(SiteFault::Domain { .. })));
            let mut site = proxy();
            site.proxies[0].path = format!("/a{ch}b");
            assert!(matches!(site.validate(), Err(SiteFault::Path { .. })));
            let mut site = proxy();
            site.rules[0].target = format!("http://localhost/a{ch}b");
            assert!(matches!(site.validate(), Err(SiteFault::Target { .. })));
            let mut site = proxy();
            site.users[0].name = format!("a{ch}b");
            assert!(matches!(site.validate(), Err(SiteFault::User { .. })));
        }
    }

    #[test]
    fn static_roots_use_posix_components() {
        let mut site = static_site();
        for root in ["/var/www/x", "/etc2", "/rooted", "/opt/rokan-agent2", "//var/./www//x"] {
            site.root = Some(root.into());
            assert_eq!(site.validate(), Ok(()), "{root}");
        }
        for root in [
            r"C:\x",
            "C:/x",
            "var/www",
            "/",
            "///",
            "/./",
            "/etc",
            "/etc/x",
            "/.//etc/x",
            "/root",
            "//root/.",
            "/opt/rokan-agent/x",
            "/opt/./rokan-agent",
            "/var/../etc",
            "/var/www/..",
            "/var/a;b",
            r"/var\www",
        ] {
            site.root = Some(root.into());
            assert_eq!(site.validate(), Err(SiteFault::Root), "{root}");
        }
    }

    #[test]
    fn targets_paths_users_and_limits() {
        for target in [
            "ftp://x",
            "http://",
            "http://u:p@host",
            "http://a:0",
            "https://host:70000",
            "http://a:b",
            "http://[x]",
            "http://host?x",
        ] {
            let mut site = proxy();
            site.proxies[0].target = target.into();
            assert_eq!(site.validate(), Err(SiteFault::Target { value: target.into() }));
        }
        let mut site = proxy();
        site.rules[0].path = "x".into();
        assert!(matches!(site.validate(), Err(SiteFault::Path { .. })));
        site.rules[0].path = "/".into();
        assert!(matches!(site.validate(), Err(SiteFault::PathRepeated { .. })));
        assert_eq!(SiteSettings { proxies: vec![], ..proxy() }.validate(), Err(SiteFault::Proxies));
        for file in ["", "../index", "a/b", "a;"] {
            assert_eq!(
                SiteSettings {
                    index: vec![file.into()],
                    ..static_site()
                }
                .validate(),
                Err(SiteFault::Index)
            );
        }
        let mut site = proxy();
        site.users[0].name = "a:b".into();
        assert!(matches!(site.validate(), Err(SiteFault::User { .. })));
        for (rate, burst) in [(0, 0), (10001, 0), (1, 10001)] {
            assert_eq!(
                SiteSettings {
                    limit: Some(SiteLimit { rate, burst }),
                    ..proxy()
                }
                .validate(),
                Err(SiteFault::Limit)
            );
        }
        assert_eq!(
            SiteSettings {
                custom: "a".repeat(16385),
                ..proxy()
            }
            .validate(),
            Err(SiteFault::Custom)
        );
        for invalid in [
            SiteSettings {
                domains: vec!["a".into(); 101],
                ..proxy()
            },
            SiteSettings {
                proxies: vec![proxy().proxies.remove(0); 51],
                ..proxy()
            },
            SiteSettings {
                rules: vec![proxy().rules.remove(0); 51],
                ..proxy()
            },
            SiteSettings {
                users: vec![proxy().users.remove(0); 51],
                ..proxy()
            },
        ] {
            assert_eq!(invalid.validate(), Err(SiteFault::TooMany));
        }
    }

    #[test]
    fn secret_storage_zeroizes_on_drop() {
        fn requires_zeroize_on_drop(_: &impl zeroize::ZeroizeOnDrop) {}
        let secret = Secret::from("test-sentinel".to_owned());
        requires_zeroize_on_drop(&secret.0);
    }

    #[test]
    fn secrets_are_transparent_only_on_the_wire() {
        let key = Secret::from("test-sentinel".to_owned());
        assert_eq!(format!("{key:?}"), "<redacted>");
        assert_eq!(key.expose(), "test-sentinel");
        let mut site = proxy();
        site.users[0].password = Some(key.clone());
        for request in [
            ManageRequest::CertUpload {
                id: None,
                chain: String::new(),
                key,
                confirm: false,
            },
            ManageRequest::SiteSave {
                link: None,
                site,
                revision: None,
            },
        ] {
            assert!(!format!("{request:?}").contains("test-sentinel"));
            let encoded = request.encode().unwrap();
            assert!(!format!("{encoded:?}").contains(&format!("{:?}", encoded.body())));
            assert!(serde_json::to_string(&request).unwrap().contains("\"test-sentinel\""));
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingCert {
    pub cert: String,
    pub domains: Vec<String>,
    pub deploy: DeployFault,
    pub validation: Validation,
}

pub type SiteBan = crate::security::JailSettings;
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum SiteOrigin {
    Cloudflare,
    Custom { ranges: Vec<String> },
}
