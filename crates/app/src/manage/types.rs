//! Mirror wire types used at the Swift boundary. Secret is a string on input only.
//! Site rows carry localized display fields alongside the raw values used for edits.
pub use rokan_core::collect::manage::{
    AutoRenew, CertProblem, Certbot, CronSource, Direction, FirewallChange, FirewallEntry, FirewallKind, FirewallNote, FirewallState, Forward, GuardedChange,
    JournalEntry, JournalFilter, JournalPage, LastKind, LastOutcome, LogFile, LogRange, NginxProblem, NginxRead, Package, PackageAction, PendingChange,
    PolicyAction, PortRange, Reload, RenewChunk, RenewMode, RenewOutcome, RootLogin, Rule, RuleAction, RuleProtocol, ScheduleState, Scope as ManageScope,
    Service, ServiceAction, Site, SshChange, SshSettings, TimerAction,
};

#[cfg(feature = "uniffi")]
#[uniffi::remote(Enum)]
pub enum ManageScope {
    System,
    User,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Enum)]
pub enum ServiceAction {
    Start,
    Stop,
    Restart,
    Reload,
    Enable,
    Disable,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Enum)]
pub enum TimerAction {
    Enable,
    Disable,
    Run,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Enum)]
pub enum CronSource {
    User,
    Root,
    File(String),
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Record)]
pub struct JournalFilter {
    pub scope: ManageScope,
    pub unit: Option<String>,
    pub priority: Option<u8>,
    pub since: Option<u64>,
    pub until: Option<u64>,
    pub keyword: Option<String>,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Enum)]
pub enum ScheduleState {
    Enabled,
    Paused,
    Disabled,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct Timer {
    pub command: String,
    pub unit: String,
    pub service: String,
    pub expression: String,
    pub summary: String,
    pub next: Option<u64>,
    pub last_result: String,
    pub state: ScheduleState,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Record)]
pub struct Service {
    pub scope: ManageScope,
    pub unit: String,
    pub active: String,
    pub sub: String,
    pub unit_file_state: String,
    pub description: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ServiceDetail {
    pub service: Service,
    pub main_pid: Option<u32>,
    pub command: String,
    pub started: Option<u64>,
    pub memory: Option<u64>,
    pub fragment_path: String,
    pub recent: Vec<JournalEntry>,
    pub recent_error: Option<JournalFailure>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct JournalFailure {
    pub message: String,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Record)]
pub struct JournalPage {
    pub entries: Vec<JournalEntry>,
    pub cursor: Option<String>,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Record)]
pub struct JournalEntry {
    pub timestamp: Option<u64>,
    pub priority: Option<u8>,
    pub identifier: String,
    pub pid: Option<u32>,
    pub message: String,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Record)]
pub struct LogFile {
    pub path: String,
    pub size: u64,
    pub modified: u64,
    pub readable: bool,
    pub compressed: bool,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Record)]
pub struct LogRange {
    pub identity: String,
    pub offset: u64,
    pub bytes: Vec<u8>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum ManageStatus {
    #[default]
    Disconnected,
    Checking,
    ProbeFailed,
    NotInstalled,
    NeedsUpdate,
    Unsupported,
    Available,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum ManageSystem {
    #[default]
    Linux,
    Mac,
    Windows,
}

#[derive(Clone, Debug, Default)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ManageSnapshot {
    pub system: ManageSystem,
    pub connection: String,
    pub name: String,
    pub status: ManageStatus,
    pub agent_version: Option<String>,
    pub agent_error: Option<String>,
    pub empty: Option<ManageEmpty>,
    pub sections: Vec<super::ManageSection>,
    pub section: super::ManageSection,
    pub files_mode: bool,
    pub counts: Vec<super::SectionCount>,
    pub detail_shown: bool,
    pub issue: Option<super::ManageIssue>,
    pub user_issue: Option<super::ManageIssue>,
    pub following: bool,
    pub truncated: bool,
    pub work_version: u64,
    pub order_version: u64,
    pub stats_version: u64,
    pub package_version: u64,
    pub renewal_version: u64,
    pub guard_version: u64,
    pub firewall_version: u64,
    pub security_version: u64,
    pub login_version: u64,
    pub sites_version: u64,
    pub certs_version: u64,
    pub site_version: u64,
    pub cert_version: u64,
    pub log_version: u64,
    pub connection_version: u64,
    pub service_version: u64,
    pub cron_version: u64,
    pub job_version: u64,
    pub plugins_nav: Vec<super::PluginNav>,
    pub plugins_version: u64,
    pub plugin_page_version: u64,
    pub plugin_dialog_version: u64,
    pub plugin_output_version: u64,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ManageEmpty {
    pub title: String,
    pub detail: String,
    pub action: String,
    pub locked: bool,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ServiceList {
    pub services: Vec<Service>,
    pub truncated: bool,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct JournalResult {
    pub page: JournalPage,
    pub truncated: bool,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct LogList {
    pub files: Vec<LogFile>,
    pub default_paths: Vec<String>,
    pub truncated: bool,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct LogResult {
    pub range: LogRange,
    pub truncated: bool,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct LogMatches {
    pub lines: Vec<String>,
    pub truncated: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CronEntry {
    pub line: u32,
    pub schedule: super::CronSchedule,
    pub summary: String,
    pub expression: String,
    pub user: Option<String>,
    pub command: String,
    pub comment: String,
    pub next_runs: Vec<u64>,
    pub state: ScheduleState,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CronTable {
    pub watch_id: u64,
    pub source: CronSource,
    pub content: String,
    pub digest: String,
    pub entries: Vec<CronEntry>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CronBackup {
    pub id: String,
    pub time: u64,
    pub added: u32,
    pub removed: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CronList {
    pub groups: Vec<CronGroup>,
    pub timers: Vec<TimerGroup>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CronGroup {
    pub source_title: String,
    pub source: CronSource,
    pub entries: Vec<CronEntry>,
    pub error: Option<super::ManageFailure>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct TimerGroup {
    pub scope: ManageScope,
    pub timers: Vec<Timer>,
    pub error: Option<super::ManageFailure>,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Enum)]
pub enum FirewallKind {
    Ufw,
    Firewalld,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Enum)]
pub enum RuleAction {
    Allow,
    Deny,
    Reject,
    Limit,
    Drop,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Enum)]
pub enum RuleProtocol {
    Tcp,
    Udp,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Record)]
pub struct PortRange {
    pub from: u16,
    pub to: u16,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Record)]
pub struct Rule {
    pub direction: Direction,
    pub action: RuleAction,
    pub ports: Vec<PortRange>,
    pub protocol: Option<RuleProtocol>,
    pub source: Option<String>,
    pub label: Option<String>,
    pub comment: Option<String>,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Enum)]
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

#[cfg(feature = "uniffi")]
#[uniffi::remote(Enum)]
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

#[cfg(feature = "uniffi")]
#[uniffi::remote(Enum)]
pub enum FirewallNote {
    IcmpBlockInversion,
    Masquerade,
    Sources,
    Interfaces,
    RuntimeDiffers,
    ManageBuiltins,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Record)]
pub struct PendingChange {
    pub id: String,
    pub seconds: u32,
    pub change: GuardedChange,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Enum)]
pub enum LastKind {
    Unconfirmed { other_changes: bool },
    AutoReverted { other_changes: bool },
    RevertFailed { message: String },
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Record)]
pub struct LastOutcome {
    pub id: String,
    pub at: u64,
    pub change: GuardedChange,
    pub kind: LastKind,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Record)]
pub struct FirewallState {
    pub installer: Option<Installer>,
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

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum FirewallOutcome {
    Applied,
    Reverted { other_changes: bool },
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct FirewallView {
    pub can_switch: bool,
    pub can_edit_rules: bool,
    pub allow_port: Option<u16>,
    pub install_package: Option<Package>,
    pub install_title: Option<String>,
    pub installation_text: Option<String>,
    pub installer: Option<Installer>,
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
    pub ssh_port: Option<u16>,
    pub can_allow_ssh: bool,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Enum)]
pub enum RenewMode {
    Normal,
    Test,
    Force,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Enum)]
pub enum AutoRenew {
    Enabled { by: String },
    NotFound,
    Impossible,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Record)]
pub struct Certbot {
    pub name: String,
    pub authenticator: String,
    pub hooks: bool,
    pub auto: AutoRenew,
    pub test_available: bool,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Record)]
pub struct Site {
    pub names: Vec<String>,
    pub listen: Vec<String>,
    pub global: bool,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Enum)]
pub enum CertProblem {
    NotRegular,
    TooLarge,
    NotCertificate,
    Unreadable,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Enum)]
pub enum NginxProblem {
    Syntax,
    TooManyFiles,
    TooLarge,
    TooDeep,
    Unreadable,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Enum)]
pub enum NginxRead {
    Absent,
    Read,
    Failed { file: String, line: u32, problem: NginxProblem },
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Enum)]
pub enum RenewOutcome {
    Renewed,
    NotDue,
    Passed,
    Failed,
    TimedOut,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Enum)]
pub enum Reload {
    Done,
    NotRunning,
    Failed { message: String },
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Enum)]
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum CertStatus {
    Ok,
    Soon,
    Urgent,
    Expired,
    NotYet,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CertView {
    pub pending: Vec<PendingCert>,
    pub unsaved: Vec<String>,
    pub certs: Vec<CertItem>,
    pub unreadable: Vec<CertTrouble>,
    pub certbot: Option<String>,
    pub nginx: NginxRead,
    pub attention: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CertSite {
    pub name: String,
    pub ports: String,
    pub target: Option<super::SiteTarget>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CertTrouble {
    pub path: String,
    pub problem: CertProblem,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CertItem {
    pub source: String,
    pub issued: Option<IssuedMeta>,
    pub dns: Option<DnsMode>,
    pub dns_names: Option<Vec<String>>,
    pub usage_incomplete: bool,
    pub names: Vec<String>,
    pub issuer: String,
    pub not_before: u64,
    pub not_after: u64,
    pub serial: String,
    pub fingerprint: String,
    pub key: String,
    pub paths: Vec<String>,
    pub certbot: Option<Certbot>,
    pub sites: Vec<Site>,
    pub status: CertStatus,
    pub days: i64,
    pub hooks_note: bool,
    pub binding: Option<CertRef>,
    pub origin: Option<CertOrigin>,
    pub public: Option<bool>,
    pub used_by: Vec<String>,
    pub can_bind: bool,
}

pub use rokan_core::collect::sites::{
    Attempt, BindOutcome, CertOrigin, CertRef, DeployFault, DnsRecord, FileBackup, FileChange, IncludeManual, IncludeState, InstallChunk, InstallFailure,
    InstallNote, Installer, IssueFault, IssueSite, IssueState, IssueStep, IssuedMeta, PackageSource, PackageVersion, PendingCert, Secret, SiteAction, SiteBan,
    SiteChange, SiteCondition, SiteDetail, SiteField, SiteFile, SiteLimit, SiteOrigin, SiteProxy, SiteRedirect, SiteRule, SiteSettings, SiteTls, SiteTlsInfo,
    SiteType, SiteUser, SiteVersion, Validation,
};

#[cfg(feature = "uniffi")]
uniffi::custom_type!(Secret,String,{remote,lower: |_secret| String::new(),try_lift: |s|Ok(Secret::from(s))});

#[cfg(feature = "uniffi")]
#[uniffi::remote(Enum)]
pub enum SiteType {
    Proxy,
    Static,
    Redirect,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Enum)]
pub enum CertRef {
    Rokan { id: String },
    Certbot { name: String },
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Record)]
pub struct SiteTls {
    pub port: u16,
    pub cert: CertRef,
    pub redirect: bool,
    pub hsts: bool,
    pub http2: bool,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Record)]
pub struct SiteProxy {
    pub path: String,
    pub target: String,
    pub websocket: bool,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Record)]
pub struct SiteRedirect {
    pub target: String,
    pub permanent: bool,
    pub keep_path: bool,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Record)]
pub struct SiteRule {
    pub path: String,
    pub target: String,
    pub permanent: bool,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Record)]
pub struct SiteUser {
    pub name: String,
    pub password: Option<Secret>,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Record)]
pub struct SiteLimit {
    pub rate: u32,
    pub burst: u32,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Record)]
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
    pub stats: bool,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Enum)]
pub enum Installer {
    Apt,
    Dnf,
    Pacman,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Enum)]
pub enum IncludeManual {
    NoHttpBlock,
    OtherMainConfig,
}
#[cfg(feature = "uniffi")]
#[uniffi::remote(Enum)]
pub enum IncludeState {
    Present,
    Needed { path: String, line: String },
    Manual { line: String, reason: IncludeManual },
}
#[cfg(feature = "uniffi")]
#[uniffi::remote(Enum)]
pub enum PackageSource {
    Official,
    System,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PackageCheck {
    pub package: Package,
    pub version: PackageVersion,
    pub at: std::time::SystemTime,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Enum)]
pub enum InstallFailure {
    StaleMirror,
    UpgradeRequired,
    Locked,
    Signature,
    UntrustedKey,
    Other,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Enum)]
pub enum InstallNote {
    RepoUnsupported,
    RepoUnreachable,
    IncludeAdded { backup: String },
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Record)]
pub struct PackageVersion {
    pub installed: Option<String>,
    pub available: Option<String>,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Enum)]
pub enum SiteCondition {
    Enabled,
    Disabled,
    Edited,
    Missing,
    Unloaded,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Record)]
pub struct SiteTlsInfo {
    pub cert: Option<CertRef>,
    pub path: String,
    pub not_before: Option<u64>,
    pub not_after: Option<u64>,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Enum)]
pub enum SiteAction {
    Created,
    Saved,
    Enabled,
    Disabled,
    Restored,
    Overwritten,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Record)]
pub struct SiteVersion {
    pub id: String,
    pub at: u64,
    pub action: SiteAction,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Record)]
pub struct SiteDetail {
    pub settings: SiteSettings,
    pub revision: u64,
    pub enabled: bool,
    pub owns_root: bool,
    pub config: String,
    pub history: Vec<SiteVersion>,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Enum)]
pub enum SiteChange {
    Enable,
    Disable,
    Delete { root: bool },
    Restore { version: String },
    Overwrite,
    Detach,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Record)]
pub struct FileBackup {
    pub id: String,
    pub at: u64,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Record)]
pub struct SiteFile {
    pub path: String,
    pub content: String,
    pub digest: String,
    pub sites: Vec<String>,
    pub backups: Vec<FileBackup>,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Enum)]
pub enum FileChange {
    Save { content: String },
    Restore { backup: String },
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Enum)]
pub enum CertOrigin {
    Uploaded,
    Issued,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Enum)]
pub enum InstallChunk {
    Idle,
    Started {
        package: Package,
        installer: Installer,
        action: PackageAction,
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

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum SitesState {
    Absent { installable: bool },
    Unmanaged { reason: String },
    Ready,
}

#[derive(Clone, Debug, PartialEq, Eq, Copy)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum SiteNoticeKind {
    NoDirectory,
    ReadIncomplete,
    Broken,
    Restored,
    RestoreFailed,
    Selinux,
    Stopped,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct SiteNotice {
    pub kind: SiteNoticeKind,
    pub text: String,
    pub detail: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct SiteItem {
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
    pub type_text: String,
    pub condition_text: String,
    pub ports: String,
    pub days: Option<i64>,
    pub cert_status: Option<CertStatus>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct SitePermissions {
    pub files: bool,
    pub form: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct SitesView {
    pub include: IncludeState,
    pub nginx_source: Option<PackageSource>,
    pub state: SitesState,
    pub version: Option<String>,
    pub running: bool,
    pub permissions: SitePermissions,
    pub include_text: Option<String>,
    pub unloaded: Option<String>,
    pub notices: Vec<SiteNotice>,
    pub sites: Vec<SiteItem>,
    pub truncated: bool,
    pub directory: Option<String>,
    pub installer: Option<Installer>,
    pub worker_group: bool,
    pub realip: bool,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Enum)]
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

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct SiteIssue {
    pub field: SiteField,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CertUploadResult {
    pub id: String,
    pub applied: bool,
    pub message: String,
}

#[derive(Clone, Debug)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct SiteResult {
    pub ban_pending: bool,
    pub applied: bool,
    pub message: String,
    pub output: Option<String>,
    pub revision: Option<u64>,
    pub closed_ports: Vec<u16>,
}
#[cfg(feature = "uniffi")]
#[uniffi::remote(Enum)]
pub enum Validation {
    Http,
    Dns,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Record)]
pub struct IssueSite {
    pub name: String,
    pub revision: u64,
    pub port: u16,
    pub redirect: bool,
    pub hsts: bool,
    pub http2: bool,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Record)]
pub struct DnsRecord {
    pub name: String,
    pub value: String,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Enum)]
pub enum IssueStep {
    Probe,
    Account,
    Order,
    Validate,
    Finalize,
    Download,
    Deploy,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Enum)]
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

#[cfg(feature = "uniffi")]
#[uniffi::remote(Enum)]
pub enum DeployFault {
    Download,
    Busy,
    Config,
    Reload,
    Storage,
    Restarted,
    Bind,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Enum)]
pub enum BindOutcome {
    Bound,
    Conflict,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Enum)]
pub enum IssueState {
    Idle,
    Running { step: IssueStep },
    WaitingDns { records: Vec<DnsRecord>, deadline: u64 },
    Issued { cert: String, deploy: DeployFault },
    Done { cert: String, staging: bool, bound: Option<BindOutcome> },
    Failed { reason: IssueFault },
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Record)]
pub struct Attempt {
    pub at: u64,
    pub ok: bool,
    pub reason: Option<IssueFault>,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Record)]
pub struct IssuedMeta {
    pub validation: Validation,
    pub staging_account: bool,
    pub auto_renew: bool,
    pub last_attempt: Option<Attempt>,
    pub next_attempt: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum DnsMode {
    Manual,
    Cloudflare { secret: String, variable: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct IssueRequest {
    pub domains: Vec<String>,
    pub dns: Option<DnsMode>,
    pub email: Option<String>,
    pub staging: bool,
    pub renew: Option<String>,
    pub site: Option<IssueSite>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum DnsCheck {
    Ready,
    Pending,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct DnsRenewal {
    pub host: String,
    pub cert: String,
    pub domains: Vec<String>,
    pub mode: DnsMode,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Record)]
pub struct PendingCert {
    pub cert: String,
    pub domains: Vec<String>,
    pub deploy: DeployFault,
    pub validation: Validation,
}
#[cfg(feature = "uniffi")]
#[uniffi::remote(Enum)]
pub enum RootLogin {
    Yes,
    ProhibitPassword,
    No,
}
#[cfg(feature = "uniffi")]
#[uniffi::remote(Record)]
pub struct SshSettings {
    pub ports: Vec<u16>,
    pub password: bool,
    pub pubkey: bool,
    pub root: RootLogin,
}
#[cfg(feature = "uniffi")]
#[uniffi::remote(Record)]
pub struct SshChange {
    pub settings: SshSettings,
    pub open: Vec<u16>,
    pub close: Vec<Rule>,
}
#[cfg(feature = "uniffi")]
#[uniffi::remote(Enum)]
pub enum GuardedChange {
    Firewall { change: FirewallChange },
    Ssh { change: SshChange },
}
#[cfg(feature = "uniffi")]
#[uniffi::remote(Enum)]
pub enum Package {
    Nginx,
    Fail2ban { epel: bool },
    Ufw,
    Firewalld,
    WireGuard,
}

#[cfg(feature = "uniffi")]
#[uniffi::remote(Enum)]
pub enum PackageAction {
    Install,
    InstallWithUpgrade,
    Check,
    Update,
}
#[cfg(feature = "uniffi")]
#[uniffi::remote(Enum)]
pub enum SiteOrigin {
    Cloudflare,
    Custom { ranges: Vec<String> },
}
#[cfg(feature = "uniffi")]
#[uniffi::remote(Record)]
pub struct SiteBan {
    pub maxretry: u32,
    pub findtime: u32,
    pub bantime: u32,
}
#[cfg(feature = "uniffi")]
#[uniffi::remote(Enum)]
pub enum Direction {
    In,
    Out,
}
#[cfg(feature = "uniffi")]
#[uniffi::remote(Enum)]
pub enum PolicyAction {
    Allow,
    Deny,
    Reject,
    Default,
}
#[cfg(feature = "uniffi")]
#[uniffi::remote(Record)]
pub struct Forward {
    pub protocol: RuleProtocol,
    pub port: u16,
    pub source: Option<String>,
    pub to_address: Option<String>,
    pub to_port: u16,
}

pub use rokan_core::collect::manage::{
    Attacker, Ban, BanList, DayCount, EpelNeed, Fail2banState, JailInfo, JailKind, Login, LoginMethod, Logins, SecurityApplied, SecurityState, SocketMode,
    SshLink, SshState,
};
#[cfg(feature = "uniffi")]
#[uniffi::remote(Enum)]
pub enum LoginMethod {
    Password,
    KeyboardInteractive,
    Publickey,
}
#[cfg(feature = "uniffi")]
#[uniffi::remote(Enum)]
pub enum EpelNeed {
    None,
    Available,
    Unsupported,
}
#[cfg(feature = "uniffi")]
#[uniffi::remote(Enum)]
pub enum JailKind {
    Sshd,
    Recidive,
    Manual,
    Site { name: String },
    Other,
}
#[cfg(feature = "uniffi")]
#[uniffi::remote(Record)]
pub struct JailInfo {
    pub name: String,
    pub kind: JailKind,
    pub managed: bool,
    pub enabled: bool,
    pub settings: Option<SiteBan>,
    pub banned: u32,
}
#[cfg(feature = "uniffi")]
#[uniffi::remote(Record)]
pub struct Ban {
    pub address: String,
    pub rules: Vec<String>,
    pub at: u64,
    pub until: Option<u64>,
    pub in_nginx: bool,
}
#[cfg(feature = "uniffi")]
#[uniffi::remote(Record)]
pub struct BanList {
    pub bans: Vec<Ban>,
    pub total: u32,
    pub truncated: bool,
}
#[cfg(feature = "uniffi")]
#[uniffi::remote(Enum)]
pub enum Fail2banState {
    Missing {
        epel: EpelNeed,
    },
    TooOld {
        version: String,
    },
    Ready {
        version: String,
        running: bool,
        rules: Vec<JailInfo>,
        allow: Vec<String>,
        banned: u32,
    },
}
#[cfg(feature = "uniffi")]
#[uniffi::remote(Enum)]
pub enum SocketMode {
    None,
    Generator,
    Override,
}
#[cfg(feature = "uniffi")]
#[uniffi::remote(Record)]
pub struct SshState {
    pub effective: SshSettings,
    pub kbd_interactive: bool,
    pub matches: bool,
    pub socket: SocketMode,
    pub selinux: bool,
    pub semanage: bool,
}
#[cfg(feature = "uniffi")]
#[uniffi::remote(Record)]
pub struct SecurityState {
    pub installer: Option<Installer>,
    pub fail2ban: Fail2banState,
    pub ssh: Option<SshState>,
}
#[cfg(feature = "uniffi")]
#[uniffi::remote(Record)]
pub struct SecurityApplied {
    pub added_self: Option<String>,
}
#[cfg(feature = "uniffi")]
#[uniffi::remote(Record)]
pub struct DayCount {
    pub day: String,
    pub ok: u32,
    pub failed: u32,
}
#[cfg(feature = "uniffi")]
#[uniffi::remote(Record)]
pub struct Attacker {
    pub address: String,
    pub failed: u32,
    pub last: u64,
    pub banned: bool,
}
#[cfg(feature = "uniffi")]
#[uniffi::remote(Record)]
pub struct Login {
    pub at: u64,
    pub user: String,
    pub address: String,
    pub method: LoginMethod,
}
#[cfg(feature = "uniffi")]
#[uniffi::remote(Record)]
pub struct Logins {
    pub days: Vec<DayCount>,
    pub attackers: Vec<Attacker>,
    pub recent: Vec<Login>,
    pub scanned: u32,
    pub truncated: bool,
}
#[cfg(feature = "uniffi")]
#[uniffi::remote(Record)]
pub struct SshLink {
    pub port: u16,
    pub client: String,
    pub user: String,
    pub method: LoginMethod,
}
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum SshOutcome {
    Applied { old_port: u16, new_port: Option<u16> },
    Reverted { other_changes: bool },
}
