//! The SSH key list already exports KeyRow to Swift. AI keys export as AccessKeyRow.
//! Call displays are requested for visible rows only, so the list never retains decrypted
//! parameters. A generic denial does not identify which check failed.
//! Of a call that used a desktop only the program, what was done and how much of it are shown, never any content, even
//! if a record held some.
//! Older hosts records have only the serialized byte count.
//! Only CreatedKey carries a bearer token or copyable configuration, never a saved row.
//! A key expires without any event, so the catalog version rises then and views ask for the validity again.
//! `KeyValidity::expired` says that the text reads «expired», the only one shown in the alert colour: a key that is
//! paused or revoked was stopped on purpose.

use crate::app::{AppError, Core, ModelId, app_error, failed, locked};
use crate::backend::{BResult, Backend, BackendError, BoxFuture, ServerError};
use crate::hosts::Hosts;
use crate::i18n::{self, Arg, Text};
use crate::settings;
use jiff::tz::TimeZone;
use rokan_core::zone;
use rokan_core::{access, audit, ssh::FileError};
#[cfg(target_os = "macos")]
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};
use uuid::Uuid;

mod approval;
pub use approval::MoveApproval;
pub(crate) use approval::approved;
mod presentation;
pub use presentation::*;
mod secrets;
pub use secrets::{EnvPreview, EnvSource, PlatformSecretRow, SecretCheck, SecretDraftInput, SecretPlatform, SecretVar, platform_label, secret_check};

#[cfg(test)]
mod tests;

#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
#[derive(Clone)]
pub struct AiModel {
    view: Arc<std::sync::Mutex<presentation::View>>,
    pub(crate) core: Arc<Core>,
    hosts: Arc<Hosts>,
}

#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ServersSnapshot {
    pub mcp_enabled: bool,
    pub mcp_port: u16,
    pub mcp_address: String,
    pub mcp_listening: bool,
    pub cli_enabled: bool,
    pub socket_listening: bool,
    pub last_error: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum Tier {
    ReadOnly,
    Full,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum DesktopTier {
    None,
    View,
    Control,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn desktop_tier_for(tier: Tier, desktop: DesktopTier) -> DesktopTier {
    match (tier, desktop) {
        (Tier::ReadOnly, DesktopTier::Control) => DesktopTier::View,
        _ => desktop,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum AccessScope {
    Groups { ids: Vec<String> },
    Connections { ids: Vec<String> },
}
pub type Scope = AccessScope;

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct AccessKeyRow {
    pub id: String,
    pub name: String,
    pub prefix: String,
    pub tier: Tier,
    pub desktop: DesktopTier,
    pub scope: Scope,
    pub secret_ids: Vec<String>,
    pub expires_at: Option<i64>,
    pub created_at: i64,
    pub revoked_at: Option<i64>,
    pub paused: bool,
    pub last_used_at: Option<i64>,
    pub max_concurrent: u32,
}
pub type KeyRow = AccessKeyRow;

#[derive(Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct KeyValidity {
    pub active: bool,
    pub expired: bool,
    pub text: String,
}

impl AccessKeyRow {
    fn expired(&self, now: i64) -> bool {
        self.expires_at.is_some_and(|at| at <= now)
    }

    pub fn active(&self, now: i64) -> bool {
        self.revoked_at.is_none() && !self.paused && !self.expired(now)
    }

    pub fn validity(&self, now: i64, tz: Option<&TimeZone>, lang: &str) -> KeyValidity {
        let expired = self.revoked_at.is_none() && !self.paused && self.expired(now);
        let text = if self.revoked_at.is_some() {
            Text::new("ui-ai-revoked")
        } else if self.paused {
            Text::new("ui-cloud-key-paused")
        } else if expired {
            Text::new("ui-ai-expired")
        } else if let Some(at) = self.expires_at {
            let date = tz.map_or_else(|| "—".into(), |tz| crate::format::calendar_date(at, now, tz));
            Text::new("ui-ai-expires-on").arg("date", Arg::Str(date))
        } else {
            Text::new("ui-ai-never")
        };
        KeyValidity {
            active: self.active(now),
            expired,
            text: text.render(lang),
        }
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn key_validity(key: AccessKeyRow) -> KeyValidity {
    key.validity(jiff::Timestamp::now().as_second(), zone::local().as_ref(), i18n::current_tag())
}

#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CreatedKey {
    pub row: KeyRow,
    pub secret: String,
    pub mcp_config: Option<String>,
    pub env_line: String,
}

#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PauseRow {
    pub key_id: String,
    pub connection_id: String,
    pub since: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum CallResult {
    Completed,
    Denied,
    TimedOut,
    Cancelled,
    RemoteStateUnknown,
    Failed,
}

#[derive(Default, Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CallFilter {
    pub key_id: Option<String>,
    pub connection_id: Option<String>,
    pub result: Option<CallResult>,
}

#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CallRow {
    pub id: String,
    pub at: i64,
    pub key_id: Option<String>,
    pub connection_id: Option<String>,
    pub tool: String,
    pub result: CallResult,
    pub error: Option<String>,
    pub exit_code: Option<i32>,
    pub duration_ms: u64,
    pub out_bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum InstallResult {
    Installed,
    NeedsAdmin { command: String },
}

fn parse(id: String) -> Result<Uuid, AppError> {
    Uuid::parse_str(&id).map_err(|_| app_error(&Text::new("ai-invalid-id")))
}

fn access_params(tier: Tier, desktop: DesktopTier, scope: Scope) -> Result<(access::Tier, access::DesktopTier, access::Scope), AppError> {
    let desktop = match desktop_tier_for(tier, desktop) {
        DesktopTier::None => access::DesktopTier::None,
        DesktopTier::View => access::DesktopTier::View,
        DesktopTier::Control => access::DesktopTier::Control,
    };
    let tier = match tier {
        Tier::Full => access::Tier::Full,
        Tier::ReadOnly => access::Tier::ReadOnly,
    };
    let scope = match scope {
        Scope::Groups { ids } => access::Scope::Groups(ids.into_iter().map(parse).collect::<Result<_, _>>()?),
        Scope::Connections { ids } => access::Scope::Connections(ids.into_iter().map(parse).collect::<Result<_, _>>()?),
    };
    Ok((tier, desktop, scope))
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct SecretGrant {
    pub name: String,
    pub tier: Tier,
}

impl SecretGrant {
    pub(crate) fn new(name: String, tier: access::Tier) -> Self {
        Self { name, tier: tier_info(tier).0 }
    }
}

fn tier_info(tier: access::Tier) -> (Tier, &'static str) {
    match tier {
        access::Tier::Full => (Tier::Full, "ai-tier-full"),
        access::Tier::ReadOnly => (Tier::ReadOnly, "ai-tier-read-only"),
    }
}

fn key_row(k: access::AccessKey, secret_ids: &[Uuid]) -> KeyRow {
    let scope = match k.scope {
        access::Scope::Groups(ids) => Scope::Groups {
            ids: ids.iter().map(ToString::to_string).collect(),
        },
        access::Scope::Connections(ids) => Scope::Connections {
            ids: ids.iter().map(ToString::to_string).collect(),
        },
    };
    KeyRow {
        id: k.id.to_string(),
        name: k.name,
        prefix: format!("rk_{}", k.prefix),
        tier: tier_info(k.tier).0,
        desktop: match k.desktop {
            access::DesktopTier::None => DesktopTier::None,
            access::DesktopTier::View => DesktopTier::View,
            access::DesktopTier::Control => DesktopTier::Control,
        },
        scope,
        secret_ids: secret_ids.iter().map(ToString::to_string).collect(),
        expires_at: k.expires_at,
        created_at: k.created_at,
        revoked_at: k.revoked_at,
        paused: k.paused,
        last_used_at: k.last_used_at,
        max_concurrent: k.max_concurrent,
    }
}

impl AiModel {
    pub(crate) async fn resume_keys(&self, ids: Option<Vec<String>>) -> Result<(), AppError> {
        let ids = ids.map(|ids| ids.into_iter().map(parse).collect::<Result<Vec<_>, _>>()).transpose()?;
        self.run(move |b| b.resume_access_keys(ids)).await
    }

    async fn configure(&self, edit: impl FnOnce(&mut settings::Servers) + Send + 'static) -> Result<(), AppError> {
        let core = self.core.clone();
        self.core
            .exec(async move {
                let written = core.settings.edit_servers(edit)?;
                let applied = core.settings.apply_servers().await;
                core.notify_many(&[ModelId::Settings, ModelId::Ai]);
                settings::wait(written).await?;
                applied
            })
            .await
    }

    async fn run<T: Send + 'static>(&self, work: impl FnOnce(&dyn Backend) -> BoxFuture<'_, BResult<T>> + Send + 'static) -> Result<T, AppError> {
        let core = self.core.clone();
        let generation = core.unlocked().ok_or_else(locked)?;
        self.core
            .exec(async move {
                if core.unlocked() != Some(generation) {
                    return Err(locked());
                }
                let result = work(core.backend.as_ref()).await;
                if core.unlocked() != Some(generation) {
                    return Err(locked());
                }
                result.map_err(|e| match e {
                    #[cfg(windows)]
                    BackendError::Recycle { stage, hresult } => AppError::Failed {
                        message: format!("{} ({stage} HRESULT=0x{hresult:08X})", i18n::t("error-file-local")),
                    },
                    BackendError::File(FileError::Exists) => AppError::Exists {
                        message: i18n::t("error-file-exists"),
                    },
                    e => failed(&e),
                })
            })
            .await
    }
}

#[cfg(windows)]
pub use rokan_tools_proto::{Reply, Request, ToolName, endpoint};
#[cfg(windows)]
pub use rokan_winsec::user_path::{UserPath, add as add_to_user_path, remove as remove_from_user_path};
pub use rokan_winsec::user_path::{path_with, path_without};
#[cfg(target_os = "macos")]
use std::os::unix::fs::symlink;

#[cfg(windows)]
pub(crate) fn install_cli_at(exe: &Path, _: &Path) -> std::io::Result<InstallResult> {
    let dir = exe.parent().ok_or(std::io::ErrorKind::InvalidInput)?;
    if !dir.join("rokan.exe").is_file() {
        return Err(std::io::ErrorKind::NotFound.into());
    }
    add_to_user_path(dir)?;
    Ok(InstallResult::Installed)
}

#[cfg(not(any(target_os = "macos", windows)))]
pub(crate) fn install_cli_at(_: &Path, _: &Path) -> std::io::Result<InstallResult> {
    Err(std::io::ErrorKind::Unsupported.into())
}

/// Every Linux package puts the command-line tool beside the app and links to it from the `PATH`, so there is nothing to
/// install.
pub fn packaged_cli() -> Option<&'static Path> {
    static PATH: LazyLock<Option<PathBuf>> = LazyLock::new(|| {
        let user = std::env::home_dir().unwrap_or_default().join(".local/bin/rokan");
        Some(linked_cli(cli_beside(&std::env::current_exe().ok()?)?, ["/usr/bin/rokan".into(), user]))
    });
    PATH.as_deref()
}

fn linked_cli(cli: PathBuf, links: [PathBuf; 2]) -> PathBuf {
    let same = |link: &PathBuf| link.canonicalize().is_ok_and(|to| cli.canonicalize().is_ok_and(|cli| cli == to));
    links.into_iter().find(same).unwrap_or(cli)
}

fn cli_beside(exe: &Path) -> Option<PathBuf> {
    Some(exe.with_file_name("rokan")).filter(|path| path.is_file())
}

#[cfg(target_os = "macos")]
pub(crate) fn install_cli_at(exe: &Path, dir: &Path) -> std::io::Result<InstallResult> {
    let contents = exe.parent().and_then(Path::parent).ok_or(std::io::ErrorKind::InvalidInput)?;
    let target = contents.join("Helpers/rokan");
    let link = dir.join("rokan");
    match fs::create_dir_all(dir).and_then(|()| symlink(&target, &link)) {
        Ok(()) => Ok(InstallResult::Installed),
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::AlreadyExists | std::io::ErrorKind::ReadOnlyFilesystem
            ) =>
        {
            match fs::symlink_metadata(&link) {
                Ok(meta) if !meta.is_symlink() => return Err(std::io::ErrorKind::AlreadyExists.into()),
                Ok(_) if fs::read_link(&link)? == target => return Ok(InstallResult::Installed),
                Ok(_) => {}
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(err) => return Err(err),
            }
            let quote = |path: &Path| rokan_core::collect::quote(&path.to_string_lossy());
            let mut command = format!("sudo ln -sfh {} {}", quote(&target), quote(&link));
            if !dir.exists() {
                command = format!("sudo mkdir -p {} && {command}", quote(dir));
            }
            Ok(InstallResult::NeedsAdmin { command })
        }
        Err(e) => Err(e),
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl AiModel {
    pub fn servers(&self) -> ServersSnapshot {
        let prefs = self.core.settings.servers();
        let live = self.core.backend.server_status();
        let port = live.mcp_port.unwrap_or(prefs.mcp_port);
        ServersSnapshot {
            mcp_enabled: prefs.mcp_enabled,
            cli_enabled: prefs.cli_enabled,
            mcp_port: prefs.mcp_port,
            mcp_address: format!("http://127.0.0.1:{port}/mcp"),
            mcp_listening: live.mcp_port.is_some(),
            socket_listening: live.socket_listening,
            last_error: live.error.map(|error| match error {
                ServerError::PortInUse => i18n::tf("ai-port-in-use", &[("port", Arg::Str(port.to_string()))]),
                ServerError::Mcp => i18n::t("ai-mcp-failed"),
                ServerError::Socket => i18n::t("ai-socket-failed"),
            }),
        }
    }

    pub async fn set_mcp(&self, enabled: bool, port: u16) -> Result<(), AppError> {
        self.configure(move |s| {
            s.mcp_enabled = enabled;
            s.mcp_port = port;
        })
        .await
    }

    pub async fn set_cli(&self, enabled: bool) -> Result<(), AppError> {
        self.configure(move |s| s.cli_enabled = enabled).await
    }

    pub async fn keys(&self) -> Result<Vec<KeyRow>, AppError> {
        Ok(self.run(|b| b.access_keys()).await?.into_iter().map(|(key, ids)| key_row(key, &ids)).collect())
    }

    pub async fn create_key(
        &self,
        name: String,
        tier: Tier,
        desktop: DesktopTier,
        scope: Scope,
        expires_at: Option<i64>,
        secret_ids: Vec<String>,
    ) -> Result<CreatedKey, AppError> {
        let (tier, desktop, scope) = access_params(tier, desktop, scope)?;
        let ids: Vec<_> = secret_ids.into_iter().map(parse).collect::<Result<_, _>>()?;
        let grants = ids.clone();
        let (key, secret) = self.run(move |b| b.create_access_key(name, tier, desktop, scope, expires_at, grants)).await?;
        let servers = self.servers();
        let url = servers.mcp_address;
        let secret = secret.as_str();
        Ok(CreatedKey {
            row: key_row(key, &ids),
            mcp_config: servers.mcp_listening.then(|| format!(
                "claude mcp add --transport http rokan {url} --header \"Authorization: Bearer {secret}\"\n\n[mcp_servers.rokan]\nurl = \"{url}\"\nhttp_headers = {{ Authorization = \"Bearer {secret}\" }}"
            )),
            env_line: format!("ROKAN_KEY={secret}"),
            secret: secret.to_owned(),
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn update_key(
        &self,
        id: String,
        name: String,
        tier: Tier,
        desktop: DesktopTier,
        scope: Scope,
        expires_at: Option<i64>,
        secret_ids: Vec<String>,
    ) -> Result<(), AppError> {
        let id = parse(id)?;
        let (tier, desktop, scope) = access_params(tier, desktop, scope)?;
        let ids = secret_ids.into_iter().map(parse).collect::<Result<_, _>>()?;
        self.run(move |b| b.update_access_key(id, name, tier, desktop, scope, expires_at, ids)).await
    }

    pub async fn revoke_key(&self, id: String) -> Result<(), AppError> {
        let id = parse(id)?;
        self.run(move |b| b.revoke_access_key(id)).await
    }

    pub async fn pauses(&self) -> Result<Vec<PauseRow>, AppError> {
        Ok(self
            .run(|b| b.pauses())
            .await?
            .into_iter()
            .map(|p| PauseRow {
                key_id: p.key_id.to_string(),
                connection_id: p.connection_id.to_string(),
                since: p.since,
            })
            .collect())
    }

    pub async fn confirm_pause(&self, key: String, connection: String) -> Result<(), AppError> {
        let (key, connection) = (parse(key)?, parse(connection)?);
        self.run(move |b| b.confirm_pause(key, connection)).await
    }

    pub async fn calls(&self, filter: CallFilter) -> Result<Vec<CallRow>, AppError> {
        let filter = audit::CallFilter {
            key_id: filter.key_id.map(parse).transpose()?,
            connection_id: filter.connection_id.map(parse).transpose()?,
            result: filter.result.map(|r| match r {
                CallResult::Completed => audit::CallResult::Completed,
                CallResult::Denied => audit::CallResult::Denied,
                CallResult::TimedOut => audit::CallResult::TimedOut,
                CallResult::Cancelled => audit::CallResult::Cancelled,
                CallResult::RemoteStateUnknown => audit::CallResult::RemoteStateUnknown,
                CallResult::Failed => audit::CallResult::Failed,
            }),
        };
        Ok(self
            .run(move |b| b.list_calls(filter))
            .await?
            .into_iter()
            .map(|row| CallRow {
                id: row.id.to_string(),
                at: row.at,
                key_id: row.key_id.map(|id| id.to_string()),
                connection_id: row.connection_id.map(|id| id.to_string()),
                result: match row.result {
                    audit::CallResult::Completed => CallResult::Completed,
                    audit::CallResult::Denied => CallResult::Denied,
                    audit::CallResult::TimedOut => CallResult::TimedOut,
                    audit::CallResult::Cancelled => CallResult::Cancelled,
                    audit::CallResult::RemoteStateUnknown => CallResult::RemoteStateUnknown,
                    audit::CallResult::Failed => CallResult::Failed,
                },
                tool: row.tool,
                error: row.error,
                exit_code: row.exit_code,
                duration_ms: row.duration_ms,
                out_bytes: row.out_bytes,
            })
            .collect())
    }

    pub async fn call_display(&self, row: CallRow) -> Result<CallDisplay, AppError> {
        let args = self.call_args(row.id.clone()).await?;
        Ok(call_display(&row, &args, &i18n::current()))
    }

    pub async fn call_args(&self, id: String) -> Result<String, AppError> {
        let id = parse(id)?;
        self.run(move |b| b.call_args(id)).await
    }

    pub async fn clear_calls(&self) -> Result<(), AppError> {
        self.run(|b| b.clear_calls()).await
    }
}

impl AiModel {
    pub async fn install_skill(&self, dir: Option<String>, overwrite: bool) -> Result<String, AppError> {
        self.run(move |b| b.install_skill(dir, overwrite)).await
    }

    pub async fn install_cli(&self) -> Result<InstallResult, AppError> {
        self.run(|b| b.install_cli()).await
    }
}

#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CallDisplay {
    pub tool: String,
    pub arguments: String,
    pub summary: String,
    pub duration: String,
    pub alert: bool,
}

fn call_display(row: &CallRow, raw: &str, lang: &str) -> CallDisplay {
    let args = serde_json::from_str::<serde_json::Value>(raw).unwrap_or_default();
    let tool = match row.tool.as_str() {
        "hosts" => "ai-tool-hosts",
        "secrets" => "ai-tool-secrets",
        "secret_env" => "ai-tool-secret-env",
        "stats" => "ai-tool-stats",
        "ls" => "ai-tool-ls",
        "cat" | "download" => "ai-tool-cat",
        "services" => "ai-tool-services",
        "service_logs" => "ai-tool-service-logs",
        "containers" => "ai-tool-containers",
        "container_logs" => "ai-tool-container-logs",
        "exec" => "ai-tier-full",
        "put" | "upload" => "ai-tool-put",
        "windows" => "ai-tool-windows",
        "screenshot" => "ai-tool-screenshot",
        "elements" => "ai-tool-elements",
        "wait" => "ai-tool-wait",
        "click" => "ai-tool-click",
        "type" => "ai-tool-type",
        "key" => "ai-tool-key",
        "scroll" => "ai-tool-scroll",
        "drag" => "ai-tool-drag",
        "hover" => "ai-tool-hover",
        "window" => "ai-tool-window",
        "clipboard" => "ai-tool-clipboard",
        "notify" => "ai-tool-notify",
        "desktop" => "ai-tool-desktop",
        "job" => "ai-tool-job",
        _ => "ai-unknown-tool",
    };
    let (field, flag) = match row.tool.as_str() {
        "exec" | "secret_env" => ("command", ""),
        "ls" | "cat" | "put" | "upload" | "download" => ("path", ""),
        "job" => ("job", ""),
        "service_logs" => ("unit", "-n"),
        "container_logs" => ("container", "--tail"),
        _ => ("", ""),
    };
    let mut arguments = match args[field].as_str().filter(|s| !s.is_empty()) {
        Some(value) if !field.is_empty() => crate::prompts::plain(&value.replace(['\r', '\n', '\t'], " "), 512),
        _ => "—".into(),
    };
    if let Some(described) = desktop_arguments(&row.tool, &args, lang) {
        arguments = described;
    }
    if !flag.is_empty()
        && let Some(n) = args["lines"].as_u64()
    {
        arguments.push_str(&format!(" {flag} {n}"));
    }
    let job = match args["state"].as_str() {
        Some("running") => Some("ai-job-running"),
        Some("stopped") => Some("ai-job-stopped"),
        Some("lost") => Some("ai-job-lost"),
        _ => None,
    };
    let uncertain = args["state"] == "stopped" && args["may_run"] == true;
    let ended = row.tool == "exec" && args["background"] != true || args["state"] == "exited";
    let summary = match row.result {
        CallResult::Completed if row.tool == "hosts" && args["host_count"].is_u64() => {
            Text::new("ai-host-count").arg("n", Arg::Str(args["host_count"].to_string())).render(lang)
        }
        CallResult::Completed if row.tool == "elements" && args["elements"].is_u64() => elements(&args["elements"], lang),
        CallResult::Completed if uncertain => ["ai-job-stopped", "ai-job-may-run"].map(|id| Text::new(id).render(lang)).join(" · "),
        CallResult::Completed if let Some(state) = job => Text::new(state).render(lang),
        CallResult::Completed if ended => match row.exit_code {
            Some(code) => Text::new("ai-exit-code").arg("code", Arg::Str(code.to_string())).render(lang),
            None => Text::new("ai-exit-unknown").render(lang),
        },
        CallResult::Completed if row.out_bytes > 0 && !(row.tool != "screenshot" && on_desktop(&row.tool)) => crate::format::bytes(row.out_bytes),
        CallResult::Completed => Text::new("ui-ai-completed").render(lang),
        CallResult::Denied | CallResult::Failed => {
            let result = if row.result == CallResult::Denied { "ui-ai-denied" } else { "ui-ai-failed" };
            let reason = match row.error.as_deref().unwrap_or_default() {
                "unknown_connection" => Some("ai-reason-scope"),
                "locked" => Some("ai-reason-locked"),
                "ambiguous_connection" => Some("ai-reason-ambiguous"),
                "busy" => Some("ai-reason-busy"),
                "needs_interactive_login" => Some("ai-reason-login"),
                "host_key_untrusted" => Some("ai-reason-untrusted"),
                "too_large" => Some("ai-reason-size"),
                "invalid_arguments" => Some("ai-reason-arguments"),
                "remote_error" => Some("ai-reason-remote"),
                "internal" => Some("ai-reason-internal"),
                "desktop_denied" => Some("ai-reason-no-desktop"),
                "desktop_off" => Some("ai-reason-host-denied"),
                "desktop_stopped" => Some("ai-reason-stopped"),
                "desktop_busy" => Some("ai-reason-desktop-busy"),
                "no_user" => Some("desktop-no-user"),
                "other_user" => Some("desktop-other-user"),
                "screen_locked" => Some("ai-reason-screen-locked"),
                "admin_prompt" => Some("ai-reason-admin-prompt"),
                "desktop_unreachable" => Some("ai-reason-unreachable"),
                "admin_window" => Some("ai-reason-admin-window"),
                "stale_element" => Some("ai-reason-element-gone"),
                "window_gone" => Some("ai-reason-window-gone"),
                "window_moved" => Some("ai-reason-window-moved"),
                "window_minimized" => Some("ai-reason-window-minimized"),
                "not_in_front" => Some("ai-reason-covered"),
                "input_ignored" => Some("ai-reason-input-ignored"),
                "not_responding" => Some("ai-reason-not-responding"),
                "not_found" if row.tool == "clipboard" => Some("ai-reason-file-missing"),
                "not_found" => Some("ai-reason-program-missing"),
                "clipboard_private" => Some("ai-reason-clipboard"),
                "helper_failed" => Some("ai-reason-helper"),
                _ => None,
            };
            let texts = [Some(result), reason].into_iter().flatten().map(|id| Text::new(id).render(lang));
            texts.collect::<Vec<_>>().join(" · ")
        }
        CallResult::TimedOut => Text::new("ui-ai-timeout").render(lang),
        CallResult::Cancelled if row.error.as_deref() == Some("person_active") => {
            ["ai-desktop-halted", "ai-reason-person"].map(|id| Text::new(id).render(lang)).join(" · ")
        }
        CallResult::Cancelled => Text::new("ui-ai-cancelled").render(lang),
        CallResult::RemoteStateUnknown => Text::new("ui-ai-unknown").render(lang),
    };
    let duration = if row.result == CallResult::Denied || row.duration_ms == 0 {
        "—".into()
    } else {
        let seconds = if row.duration_ms < 100 {
            "<0.1".into()
        } else {
            format!("{:.1}", row.duration_ms as f64 / 1000.0)
        };
        Text::new("ai-duration")
            .arg("seconds", Arg::Str(crate::format::decimal(seconds, lang)))
            .render(lang)
    };
    CallDisplay {
        tool: Text::new(tool).render(lang),
        arguments,
        summary,
        duration,
        alert: row.result != CallResult::Completed || uncertain || args["state"] == "lost" || ended && row.exit_code.is_some_and(|code| code != 0),
    }
}

fn on_desktop(tool: &str) -> bool {
    rokan_tools_proto::tools()
        .iter()
        .any(|info| info.desktop.is_some() && serde_json::json!(info.name) == tool)
}

fn elements(n: &serde_json::Value, lang: &str) -> String {
    Text::new("ai-desktop-elements").arg("n", Arg::Str(n.to_string())).render(lang)
}

fn desktop_arguments(tool: &str, args: &serde_json::Value, lang: &str) -> Option<String> {
    if !on_desktop(tool) {
        return None;
    }
    let text = |id| Text::new(id).render(lang);
    let place = match args["area"].as_str() {
        Some("screen") => Some("ai-desktop-screen"),
        Some("region") => Some("ai-desktop-region"),
        _ => None,
    };
    let mut parts = Vec::new();
    if let Some(app) = args["app"].as_str() {
        parts.push(crate::prompts::plain(app, 512));
    } else if place.is_none() && !matches!(tool, "clipboard" | "notify" | "desktop") {
        parts.push("—".into());
    }
    parts.extend(place.map(text));
    let action = match args["action"].as_str() {
        Some("open") => Some("ai-action-open"),
        Some("front") => Some("ai-action-front"),
        Some("move") => Some("ai-action-move"),
        Some("minimize") => Some("ai-action-minimize"),
        Some("maximize") => Some("ai-action-maximize"),
        Some("restore") => Some("ai-action-restore"),
        Some("close") => Some("ai-action-close"),
        Some("read") => Some("ai-action-read"),
        Some("write") => Some("ai-action-write"),
        Some("status") => Some("ai-action-status"),
        Some("reserve") => Some("ai-action-reserve"),
        Some("release") => Some("ai-action-release"),
        _ => None,
    };
    parts.extend(action.map(text));
    if args["targets"].is_u64() {
        parts.push(elements(&args["targets"], lang));
    } else if args["role"] == "button" {
        parts.push(text("ai-desktop-element"));
    }
    if let Some(n) = args["chars"].as_i64() {
        parts.push(Text::new("ai-desktop-characters").arg("n", Arg::Num(n)).render(lang));
    }
    if parts.is_empty() {
        parts.push("—".into());
    }
    Some(parts.join(" · "))
}
