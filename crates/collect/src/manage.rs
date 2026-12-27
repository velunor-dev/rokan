//! Management wire types. The request name selects the operation. Send only its fields as JSON
//! and no body for fieldless requests. Reject unknown arguments, but not unknown fields in a
//! reply, because the agent may be newer than the app. Application errors use JSON in an ok
//! frame. An error during a follow still precedes the final ok 0.
//!
//! Journal cursors page backwards from the oldest included entry. Entries run oldest first with
//! microsecond timestamps. File metadata uses seconds and offsets count bytes even across UTF-8
//! boundaries. Empty follow ranges signal discontinuities. Cron line numbers are zero-based in
//! the original table and saves require the read digest. Confirm or revert a pending guarded
//! change by its ID. `Listen` is about the port that a tunnel itself arrives at, not that of a
//! forward.

#[cfg(test)]
mod replies;

use std::net::{IpAddr, Ipv4Addr};

use serde::{Deserialize, Serialize};

use crate::latency::{LatencyLayer, LatencyTarget};
use crate::plugins::{PluginArgs, PluginFault, PluginSource};
use crate::route::RouteRequest;
pub use crate::security::*;
use crate::sites::{CertFault, CertRef, FileChange, IssueSite, RokanCert, Secret, SiteChange, SiteFault, SiteSettings, Validation};
use crate::stats::{SiteStatsQuery, StatsSettings};
use crate::tunnel::{ListenFault, PublicKey, TunnelPeer};
use crate::{BODY_LIMIT, REPLY_LIMIT, Request, Unknown};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    System,
    User,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServiceAction {
    Start,
    Stop,
    Restart,
    Reload,
    Enable,
    Disable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TimerAction {
    Enable,
    Disable,
    Run,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CronSource {
    User,
    Root,
    File(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JournalFilter {
    pub scope: Scope,
    pub unit: Option<String>,
    pub priority: Option<u8>,
    pub since: Option<u64>,
    pub until: Option<u64>,
    pub keyword: Option<String>,
}

macro_rules! management_requests {
    ($($name:literal => $variant:ident $( { $($(#[$attr:meta])* $field:ident: $ty:ty),+ } )?,)*) => {
        #[derive(Debug, Clone, PartialEq, Eq, Serialize)]
        #[serde(untagged)]
        pub enum ManageRequest {
            $( $variant $( { $($(#[$attr])* $field: $ty),+ } )?, )*
        }

        #[cfg(test)]
        const REQUESTS: &[&str] = &[$($name),*];

        impl ManageRequest {
            pub(crate) fn parse(name: &str, body: Vec<u8>) -> Result<Request, Unknown> {
                match name {
                    $( $name => Ok(Request::Manage($name, body)), )*
                    _ => Err(Unknown),
                }
            }

            pub fn encode(&self) -> Result<Request, ManageError> {
                let name = match self {
                    $( Self::$variant { .. } => $name, )*
                };
                let body = match self {
                    Self::CronList | Self::LogList | Self::CertList | Self::CertRenewView
                    | Self::SiteStatsSettings | Self::SiteList | Self::NginxInclude | Self::SiteRestore | Self::SecurityState | Self::SecurityLogins | Self::PackageView | Self::SelinuxAllow
                    | Self::PluginList | Self::PluginView | Self::TunnelList | Self::ListenList
                    | Self::Heartbeat => Vec::new(),
                    _ => serde_json::to_vec(self).map_err(|_| ManageError::Invalid)?,
                };
                (body.len() <= BODY_LIMIT).then_some(Request::Manage(name, body)).ok_or(ManageError::Invalid)
            }

            pub fn decode(name: &str, body: &[u8]) -> Result<Self, ManageError> {
                if body.len() > BODY_LIMIT {
                    return Err(ManageError::Invalid);
                }
                match name {
                    $( $name => management_requests!(@decode body, $variant $( { $($field: $ty),+ } )?), )*
                    _ => Err(ManageError::Invalid),
                }
            }
        }
    };
    (@decode $body:ident, $variant:ident) => {
        $body.is_empty().then_some(Self::$variant).ok_or(ManageError::Invalid)
    };
    (@decode $body:ident, $variant:ident { $($field:ident: $ty:ty),+ }) => {{
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Args { $($field: $ty),+ }
        let Args { $($field),+ } = crate::agent::object($body).ok_or(ManageError::Invalid)?;
        Ok(Self::$variant { $($field),+ })
    }};
}

management_requests! {
    "manage.service_list" => ServiceList { scope: Scope },
    "manage.service_detail" => ServiceDetail { scope: Scope, unit: String },
    "manage.service_action" => ServiceAction { scope: Scope, unit: String, action: ServiceAction },
    "manage.cron_list" => CronList,
    "manage.cron_preview" => CronPreview { expression: String },
    "manage.cron_read" => CronRead { source: CronSource },
    "manage.cron_save" => CronSave { source: CronSource, content: String, digest: String },
    "manage.cron_backups" => CronBackups { source: CronSource },
    "manage.cron_rollback" => CronRollback { source: CronSource, backup: String },
    "manage.timer_action" => TimerAction { scope: Scope, unit: String, action: TimerAction },
    "manage.journal_query" => JournalQuery { filter: JournalFilter, cursor: Option<String> },
    "manage.journal_follow" => JournalFollow { filter: JournalFilter },
    "manage.log_list" => LogList,
    "manage.log_read" => LogRead { path: String, offset: Option<u64>, length: u32 },
    "manage.log_follow" => LogFollow { path: String, offset: Option<u64>, identity: Option<String> },
    "manage.log_search" => LogSearch { path: String, keyword: String },
    "manage.firewall_state" => FirewallState { link: Option<SshLink> },
    "manage.guarded_apply" => GuardedApply { change: GuardedChange, link: Option<SshLink>, force: bool },
    "manage.guarded_confirm" => GuardedConfirm { id: String },
    "manage.guarded_revert" => GuardedRevert { id: String },
    "manage.cert_issue" => CertIssue { domains: Vec<String>, validation: Validation, email: Option<String>, staging: bool, renew: Option<String>, site: Option<IssueSite> },
    "manage.cert_issue_view" => CertIssueView { id: Option<String> },
    "manage.cert_issue_continue" => CertIssueContinue { id: String, abort: bool },
    "manage.cert_issue_deploy" => CertIssueDeploy { cert: String },
    "manage.cert_list" => CertList,
    "manage.cert_renew" => CertRenew { name: String, mode: RenewMode },
    "manage.cert_renew_view" => CertRenewView,
    "manage.nginx_include" => NginxInclude,
    "manage.site_stats"           => SiteStats { query: SiteStatsQuery },
    "manage.site_stats_errors"    => SiteStatsErrors { site: Option<String>, limit: u32 },
    "manage.site_stats_settings"  => SiteStatsSettings,
    "manage.site_stats_settings_save" => SiteStatsSettingsSave { settings: StatsSettings },
    "manage.site_list"            => SiteList,
    "manage.site_get"             => SiteGet { name: String },
    "manage.site_save"            => SiteSave { site: SiteSettings, revision: Option<u64>, link: Option<SshLink> },
    "manage.site_ban_cleanup"     => SiteBanCleanup { name: String },
    "manage.site_state"           => SiteState { name: String, revision: u64, change: SiteChange, link: Option<SshLink> },
    "manage.site_restore"         => SiteRestore,
    "manage.site_file_read"       => SiteFileRead { path: String },
    "manage.site_file_write"      => SiteFileWrite { path: String, digest: String, change: FileChange },
    "manage.cert_upload"          => CertUpload { id: Option<String>, chain: String, key: Secret, confirm: bool },
    "manage.cert_delete"          => CertDelete { id: String },
    "manage.package"      => Package { package: Package, action: PackageAction, link: Option<SshLink> },
    "manage.security_logins" => SecurityLogins,
    "manage.security_state" => SecurityState,
    "manage.security_bans" => SecurityBans { rule: Option<String> },
    "manage.security_ban" => SecurityBan { address: String, hours: u8, link: SshLink },
    "manage.security_unban" => SecurityUnban { address: String },
    "manage.security_jail" => SecurityJail { jail: JailKind, settings: JailSettings, enabled: bool, link: SshLink },
    "manage.security_allow" => SecurityAllow { addresses: Vec<String> },
    "manage.package_view" => PackageView,
    "manage.selinux_allow"        => SelinuxAllow,
    "manage.plugin_list" => PluginList,
    "manage.plugin_check" => PluginCheck { manifest: String, keys: std::collections::BTreeMap<String, String> },
    "manage.plugin_install" => PluginInstall { path: String, sha256: String, source: PluginSource, scripts_ok: bool, expected_sha256: Option<String>, #[serde(skip_serializing_if = "Option::is_none")] source_version: Option<String> },
    "manage.plugin_retry" => PluginRetry { id: String },
    "manage.plugin_uninstall" => PluginUninstall { id: String, stop_services: bool, remove_packages: bool, remove_data: bool, force: bool },
    "manage.plugin_query" => PluginQuery { id: String, query: String },
    "manage.plugin_action" => PluginAction { id: String, action: String, args: PluginArgs },
    "manage.plugin_view" => PluginView,
    "manage.plugin_cancel" => PluginCancel { run: u64 },
    "manage.tunnel_list" => TunnelList,
    "manage.tunnel_prepare" => TunnelPrepare { peer: Option<String> },
    "manage.tunnel_apply" => TunnelApply { revision: u64, peer: TunnelPeer, address: Option<Ipv4Addr> },
    "manage.tunnel_remove" => TunnelRemove { revision: u64, key: PublicKey, rule: Option<u32> },
    "manage.listen_list" => ListenList,
    "manage.route_test" => RouteTest { route: RouteRequest },
    "manage.latency_list" => LatencyList { after: u64 },
    "manage.latency_history" => LatencyHistory { id: u32, layer: LatencyLayer, after: u64 },
    "manage.latency_set" => LatencySet { revision: u64, targets: Vec<LatencyTarget> },
    "manage.heartbeat" => Heartbeat,
}

impl ManageRequest {
    pub fn follows(&self) -> bool {
        matches!(
            self,
            Self::JournalFollow { .. }
                | Self::LogFollow { .. }
                | Self::CertIssueView { .. }
                | Self::CertRenewView
                | Self::PackageView
                | Self::PluginView
                | Self::RouteTest { .. }
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScheduleState {
    Enabled,
    Paused,
    Disabled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CronEntry {
    pub line: usize,
    pub expression: String,
    pub user: Option<String>,
    pub command: String,
    pub comment: String,
    pub next_runs: Vec<u64>,
    pub state: ScheduleState,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CronTable {
    pub source: CronSource,
    pub content: String,
    pub digest: String,
    pub entries: Vec<CronEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CronBackup {
    pub id: String,
    pub time: u64,
    pub added: usize,
    pub removed: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CronList {
    pub groups: Vec<CronGroup>,
    pub timers: Vec<TimerGroup>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CronGroup {
    pub source: CronSource,
    pub entries: Vec<CronEntry>,
    pub error: Option<ManageError>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimerGroup {
    pub scope: Scope,
    pub timers: Vec<Timer>,
    pub error: Option<ManageError>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Timer {
    pub unit: String,
    pub service: String,
    pub expression: String,
    pub next: Option<String>,
    pub last_result: String,
    pub state: ScheduleState,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Service {
    pub scope: Scope,
    pub unit: String,
    pub active: String,
    pub sub: String,
    pub unit_file_state: String,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceDetail {
    pub service: Service,
    pub main_pid: Option<u32>,
    pub command: String,
    pub started: String,
    pub memory: Option<u64>,
    pub fragment_path: String,
    pub recent: Vec<JournalEntry>,
    pub recent_error: Option<ManageError>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JournalPage {
    pub entries: Vec<JournalEntry>,
    pub cursor: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JournalEntry {
    pub timestamp: Option<u64>,
    pub priority: Option<u8>,
    pub identifier: String,
    pub pid: Option<u32>,
    pub message: String,
}

// journalctl writes text that is not UTF-8 as an array of bytes, and a field given twice as an array of its values
fn message(value: &serde_json::Value) -> String {
    let serde_json::Value::Array(values) = value else {
        return value.as_str().unwrap_or_default().to_owned();
    };
    match values.iter().map(|v| u8::try_from(v.as_u64()?).ok()).collect::<Option<Vec<_>>>() {
        Some(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        None => values.iter().map(message).collect::<Vec<_>>().join("\n"),
    }
}

impl JournalEntry {
    pub fn encoded_len(&self) -> usize {
        serde_json::to_vec(self).map_or(REPLY_LIMIT, |bytes| bytes.len())
    }

    pub fn parse(line: &[u8]) -> Option<(String, Self)> {
        let row: serde_json::Value = serde_json::from_slice(line).ok()?;
        let text = |field: &str| row[field].as_str().unwrap_or_default();
        let cursor = row["__CURSOR"].as_str()?.to_owned();
        Some((
            cursor,
            Self {
                timestamp: text("__REALTIME_TIMESTAMP").parse().ok(),
                priority: text("PRIORITY").parse().ok(),
                identifier: row["SYSLOG_IDENTIFIER"].as_str().unwrap_or_else(|| text("_COMM")).to_owned(),
                pid: text("_PID").parse().ok(),
                message: message(&row["MESSAGE"]),
            },
        ))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogFile {
    pub path: String,
    pub size: u64,
    pub modified: u64,
    pub readable: bool,
    pub compressed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogRange {
    #[serde(default)]
    pub identity: String,
    pub offset: u64,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct SshLink {
    pub port: u16,
    pub client: String,
    pub user: String,
    pub method: LoginMethod,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FirewallKind {
    Ufw,
    Firewalld,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleAction {
    Allow,
    Deny,
    Reject,
    Limit,
    Drop,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleProtocol {
    Tcp,
    Udp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct PortRange {
    pub from: u16,
    pub to: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct Rule {
    pub direction: Direction,
    pub action: RuleAction,
    pub ports: Vec<PortRange>,
    pub protocol: Option<RuleProtocol>,
    pub source: Option<String>,
    pub label: Option<String>,
    pub comment: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FirewallEntry {
    Rule {
        rule: Rule,
        listener: Option<String>,
        current: bool,
        sole: bool,
    },
    Raw {
        text: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum FirewallChange {
    Policy { direction: Direction, action: PolicyAction },
    AddForward { forward: Forward },
    DeleteForward { forward: Forward },
    Ping { block: bool },
    Add { rule: Rule, first: bool },
    Replace { old: Rule, new: Rule, first: bool },
    Delete { rule: Rule },
    Enable { allow_ssh: bool },
    Disable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FirewallNote {
    IcmpBlockInversion,
    Masquerade,
    Sources,
    Interfaces,
    RuntimeDiffers,
    ManageBuiltins,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct PendingChange {
    pub id: String,
    pub seconds: u32,
    pub change: GuardedChange,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct Reverted {
    pub other_changes: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LastKind {
    Unconfirmed { other_changes: bool },
    AutoReverted { other_changes: bool },
    RevertFailed { message: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct LastOutcome {
    pub id: String,
    pub at: u64,
    pub change: GuardedChange,
    pub kind: LastKind,
}

#[derive(Default, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct FirewallState {
    pub installer: Option<crate::sites::Installer>,
    pub kind: Option<FirewallKind>,
    pub version: String,
    pub enabled: bool,
    pub incoming: Option<RuleAction>,
    pub outgoing: Option<RuleAction>,
    pub zone: Option<String>,
    pub other_zones: Vec<String>,
    pub forwards: Vec<Forward>,
    pub ping_blocked: Option<bool>,
    pub outbound: bool,
    pub entries: Vec<FirewallEntry>,
    pub notes: Vec<FirewallNote>,
    pub docker: bool,
    pub pending: Option<PendingChange>,
    pub last: Option<LastOutcome>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RenewMode {
    Normal,
    Test,
    Force,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoRenew {
    Enabled { by: String },
    NotFound,
    Impossible,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct Certbot {
    pub name: String,
    pub authenticator: String,
    pub hooks: bool,
    pub auto: AutoRenew,
    pub test_available: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct Site {
    pub names: Vec<String>,
    pub listen: Vec<String>,
    pub global: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct Cert {
    #[serde(default)]
    pub dns_names: Option<Vec<String>>,
    pub names: Vec<String>,
    pub issuer: String,
    pub not_before: u64,
    pub not_after: u64,
    pub serial: String,
    pub fingerprint: String,
    pub key: String,
    pub paths: Vec<String>,
    pub binding: Option<CertRef>,
    pub rokan: Option<RokanCert>,
    pub certbot: Option<Certbot>,
    pub sites: Vec<Site>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CertProblem {
    NotRegular,
    TooLarge,
    NotCertificate,
    Unreadable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NginxProblem {
    Syntax,
    TooManyFiles,
    TooLarge,
    TooDeep,
    Unreadable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NginxRead {
    Absent,
    Read,
    Failed { file: String, line: u32, problem: NginxProblem },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct CertList {
    #[serde(default)]
    pub pending: Vec<crate::sites::PendingCert>,
    pub certs: Vec<Cert>,
    pub unreadable: Vec<(String, CertProblem)>,
    pub certbot: Option<String>,
    pub nginx: NginxRead,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RenewOutcome {
    Renewed,
    NotDue,
    Passed,
    Failed,
    TimedOut,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reload {
    Done,
    NotRunning,
    Failed { message: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RenewChunk {
    Idle,
    Started {
        name: String,
        mode: RenewMode,
    },
    Output {
        text: String,
    },
    Done {
        name: String,
        mode: RenewMode,
        outcome: RenewOutcome,
        code: Option<i32>,
        reload: Option<Reload>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ManageReply<T> {
    Data { data: T, truncated: bool },
    Error(ManageError),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "error", rename_all = "snake_case")]
pub enum ManageError {
    Invalid,
    NotFound,
    Conflict,
    Timeout,
    Unavailable {
        #[serde(skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
    },
    UserUnavailable,
    Busy,
    SshLockout,
    SshOverridden {
        setting: String,
        files: Vec<String>,
    },
    RuntimeDiffers,
    SecurityRestoreFailed {
        message: String,
    },
    BanRefused {
        reason: BanReason,
    },
    SshSettingLockout {
        reason: SettingLockout,
    },
    Rejected {
        output: String,
    },
    SiteCommand {
        output: String,
    },
    Broken {
        output: String,
    },
    ReloadFailed {
        message: String,
    },
    Site {
        fault: SiteFault,
    },
    Cert {
        fault: CertFault,
    },
    InUse {
        sites: Vec<String>,
    },
    RevertFailed {
        message: String,
    },
    Listen {
        port: u16,
        fault: ListenFault,
    },
    Failed {
        message: String,
    },
    Plugin {
        #[serde(flatten)]
        fault: PluginFault,
    },
}

impl ManageError {
    pub const UNAVAILABLE: Self = Self::Unavailable { reason: None };

    pub fn word(&self) -> &'static str {
        match self {
            Self::Invalid => "invalid",
            Self::NotFound => "not_found",
            Self::Conflict => "conflict",
            Self::Timeout => "timeout",
            Self::UserUnavailable => "user_unavailable",
            Self::Unavailable { .. } => "unavailable",
            Self::Busy => "busy",
            Self::SshSettingLockout { .. } => "ssh_setting_lockout",
            Self::BanRefused { .. } => "ban_refused",
            Self::RuntimeDiffers => "runtime_differs",
            Self::SecurityRestoreFailed { .. } => "security_restore_failed",
            Self::SshOverridden { .. } => "ssh_overridden",
            Self::SshLockout => "ssh_lockout",
            Self::Rejected { .. } => "rejected",
            Self::SiteCommand { .. } => "site_command",
            Self::Broken { .. } => "broken",
            Self::ReloadFailed { .. } => "reload_failed",
            Self::Site { .. } => "site",
            Self::Cert { .. } => "cert",
            Self::InUse { .. } => "in_use",
            Self::RevertFailed { .. } => "revert_failed",
            Self::Listen { .. } => "listen",
            Self::Failed { .. } => "failed",
            Self::Plugin { .. } => "plugin",
        }
    }
}

impl<T> ManageReply<T> {
    pub fn encode(&self) -> Result<Vec<u8>, ManageError>
    where
        T: Serialize,
    {
        let body = serde_json::to_vec(self).map_err(|_| ManageError::Invalid)?;
        (body.len() <= REPLY_LIMIT).then_some(body).ok_or(ManageError::Invalid)
    }

    pub fn decode<'a>(body: &'a [u8]) -> Result<Self, ManageError>
    where
        T: Deserialize<'a>,
    {
        if body.len() > REPLY_LIMIT {
            return Err(ManageError::Invalid);
        }
        serde_json::from_slice(body).map_err(|_| ManageError::Invalid)
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Direction {
    In,
    Out,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum PolicyAction {
    Allow,
    Deny,
    Reject,
    Default,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct Forward {
    pub protocol: RuleProtocol,
    pub port: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    pub to_address: Option<String>,
    pub to_port: u16,
}

/// A socket that takes connections or packets from outside its process. No `address` means all of them. `unit` is the
/// system service that the process belongs to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct Listener {
    pub protocol: RuleProtocol,
    pub address: Option<IpAddr>,
    pub port: u16,
    pub process: Option<String>,
    pub unit: Option<String>,
}

#[test]
fn follows() {
    for (name, body, expected) in [
        ("manage.log_follow", r#"{"path":"messages"}"#, true),
        ("manage.journal_follow", r#"{"filter":{"scope":"user"}}"#, true),
        ("manage.cert_issue_view", r#"{"id":null}"#, true),
        ("manage.cert_renew_view", "", true),
        ("manage.package_view", "", true),
        ("manage.plugin_view", "", true),
        ("manage.route_test", r#"{"route":{"target":"localhost","method":"icmp"}}"#, true),
        ("manage.log_list", "", false),
        ("manage.heartbeat", "", false),
    ] {
        let request = ManageRequest::decode(name, body.as_bytes()).unwrap();
        assert_eq!(request.follows(), expected, "{name}");
    }
}
