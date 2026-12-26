use crate::manage::{FirewallChange, Rule};
use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum RootLogin {
    Yes,
    ProhibitPassword,
    No,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct SshSettings {
    pub ports: Vec<u16>,
    pub password: bool,
    pub pubkey: bool,
    pub root: RootLogin,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct SshChange {
    pub settings: SshSettings,
    pub open: Vec<u16>,
    pub close: Vec<Rule>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum GuardedChange {
    Firewall { change: FirewallChange },
    Ssh { change: SshChange },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum LoginMethod {
    Password,
    KeyboardInteractive,
    Publickey,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SettingLockout {
    Password,
    Pubkey,
    Root,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Package {
    Nginx,
    Fail2ban { epel: bool },
    Ufw,
    Firewalld,
    WireGuard,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PackageAction {
    Install,
    InstallWithUpgrade,
    Check,
    Update,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EpelNeed {
    None,
    Available,
    Unsupported,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BanReason {
    Current,
    Allowed,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum JailKind {
    Sshd,
    Recidive,
    Manual,
    Site { name: String },
    Other,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct JailSettings {
    pub maxretry: u32,
    pub findtime: u32,
    pub bantime: u32,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct JailInfo {
    pub name: String,
    pub kind: JailKind,
    pub managed: bool,
    pub enabled: bool,
    pub settings: Option<JailSettings>,
    pub banned: u32,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct Ban {
    pub address: String,
    pub rules: Vec<String>,
    pub at: u64,
    pub until: Option<u64>,
    pub in_nginx: bool,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct BanList {
    pub bans: Vec<Ban>,
    pub total: u32,
    pub truncated: bool,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SocketMode {
    None,
    Generator,
    Override,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct SshState {
    pub effective: SshSettings,
    pub kbd_interactive: bool,
    pub matches: bool,
    pub socket: SocketMode,
    pub selinux: bool,
    pub semanage: bool,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct SecurityState {
    pub installer: Option<crate::sites::Installer>,
    pub fail2ban: Fail2banState,
    pub ssh: Option<SshState>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct SecurityApplied {
    pub added_self: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct SecuritySettings {
    #[serde(default)]
    pub exceptions: std::collections::BTreeMap<String, Vec<String>>,
    pub allow: Vec<String>,
    pub initialized: bool,
    #[serde(default)]
    pub ssh_initialized: bool,
    pub sshd: JailSettings,
    pub sshd_enabled: bool,
    pub recidive: JailSettings,
    pub recidive_enabled: bool,
    pub manual_hours: u8,
}
impl Default for SecuritySettings {
    fn default() -> Self {
        Self {
            allow: vec![],
            initialized: false,
            ssh_initialized: false,
            exceptions: Default::default(),
            sshd: JailSettings {
                maxretry: 5,
                findtime: 600,
                bantime: 3600,
            },
            sshd_enabled: true,
            recidive: JailSettings {
                maxretry: 5,
                findtime: 86400,
                bantime: 604800,
            },
            recidive_enabled: true,
            manual_hours: 1,
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct DayCount {
    pub day: String,
    pub ok: u32,
    pub failed: u32,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct Attacker {
    pub address: String,
    pub failed: u32,
    pub last: u64,
    pub banned: bool,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct Login {
    pub at: u64,
    pub user: String,
    pub address: String,
    pub method: LoginMethod,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct Logins {
    pub days: Vec<DayCount>,
    pub attackers: Vec<Attacker>,
    pub recent: Vec<Login>,
    pub scanned: u32,
    pub truncated: bool,
}
