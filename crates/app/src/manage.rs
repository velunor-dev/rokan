//! Watch only a connected line. Monitor owns discovery when enabled; otherwise the watch
//! requests one probe per line. Watch and unlock generations fence late replies. Activity records
//! the target and a local reason. Include nginx reload errors, never table contents or renewal output.
//! Keep the full log list in server order. Send readable text candidates in that order so
//! the client can skip any whose initial range contains NUL without hiding manual choices.
//! The agent answers a fail2ban or SSH read with `Busy` while another one runs, so this client sends its own
//! one at a time. A `Busy` that still arrives is real.
//! systemctl runs in UTC. `CST` in showcase timestamps is read as China Standard Time.

mod actions;
pub use actions::*;
mod banner;
pub(crate) mod certs;
pub use banner::InstallBanner;
mod cron;
mod display;
pub use display::*;
mod dns;
mod draft;
pub use draft::*;
mod errors;
mod firewall;
pub(crate) use firewall::{Cause, Guarded, Refused, rule_summary, sync_pending};
mod guard;
pub use guard::*;
mod follow;
mod forwards;
pub(crate) use forwards::{ForwardPage, Goal};
mod issue;
mod jobs;
pub(crate) use jobs::Tail;
pub use jobs::*;
mod orders;
pub use orders::*;
mod progress;
pub use progress::*;
mod upload;
pub use upload::*;
mod logs;
mod page;
mod plugin_dialogs;
mod plugin_page;
pub use plugin_dialogs::*;
mod plugins;
pub use logs::*;
pub use page::*;
pub use plugins::*;
mod schedule;
mod security;
mod select;
pub use select::*;
mod sites;
mod stats;
pub use stats::*;
#[cfg(test)]
mod tests;
mod types;
mod work;
pub use work::*;

pub use cron::{CronDraftCheck, CronEdit, check_cron_draft};
pub use errors::{DiagnosticKind, ManageFailure};
use follow::{FollowUpdate, Stream};
pub use schedule::{CronFrequency, CronSchedule, cron_expression, parse_cron, switch_frequency};
pub use types::*;

use crate::activity::Event;
use crate::app::{Core, ModelId};
use crate::hosts::Hosts;
use crate::i18n::Text;
use crate::monitor::{AgentRefusal, Monitor};
use crate::plugins::library::Library;
use rokan_core::collect::manage::{self as wire, ManageReply, ManageRequest};
use rokan_core::ssh::{Line, ManageFault};
use rokan_plugin_core::manifest::Manifest;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::task::AbortHandle;
use uuid::Uuid;

#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct ManageModel {
    bound: Option<(Access, u64, Scope)>,
    inner: Arc<Inner>,
}

struct Inner {
    core: Arc<Core>,
    hosts: Arc<Hosts>,
    monitor: Arc<Monitor>,
    state: Mutex<State>,
    unsaved_dns: Mutex<std::collections::HashMap<(Uuid, String), DnsRenewal>>,
    issues: Mutex<std::collections::HashMap<Uuid, issue::Owned>>,
    recorded_renewals: Mutex<std::collections::HashMap<Uuid, RenewChunk>>,
}

struct PackageActivity {
    package: Package,
    action: PackageAction,
    label: &'static str,
    target: String,
}

#[derive(Default)]
struct State {
    page: Page,
    orders: std::collections::HashMap<Uuid, orders::Orders>,
    migrations: std::collections::HashMap<Uuid, PortMigration>,
    installer: Option<Installer>,
    packages: std::collections::HashMap<Uuid, PackageActivity>,
    checks: std::collections::HashMap<(Uuid, Package), PackageCheck>,
    epoch: u64,
    host: Option<Uuid>,
    line: Option<Line>,
    ssh_link: Arc<tokio::sync::OnceCell<Option<wire::SshLink>>>,
    security_turn: Arc<tokio::sync::Mutex<()>>,
    status: ManageStatus,
    watch: Option<AbortHandle>,
    streams: [follow::Follow; 5],
    jobs: jobs::Jobs,
    jobs_read: bool,
    plugins: std::collections::HashMap<Uuid, HostPlugins>,
    plugins_version: u64,
    plugin_output_version: u64,
    work: Vec<work::Work>,
    work_version: u64,
    certs: Option<CertView>,
    cert_pick: Pick<CertTarget, bool>,
    cert_request: u64,
    sites: Option<SitesView>,
    site_request: u64,
    site_pick: Pick<SiteTarget, Option<bool>>,
    saved_site: Option<SavedSite>,
    goal: Option<(Uuid, Goal)>,
    library: Option<Arc<Library>>,
    #[cfg(test)]
    observed: Vec<FollowUpdate>,
}

impl State {
    fn status(&self, target: Option<(Line, Option<ManageStatus>)>) -> ManageStatus {
        match target {
            None => ManageStatus::Disconnected,
            Some((line, _)) if Some(line) != self.line => ManageStatus::Checking,
            Some((_, Some(status))) if self.status != ManageStatus::NeedsUpdate => status,
            _ => self.status,
        }
    }

    fn reset_page(&mut self) {
        self.detach_order();
        self.streams.iter_mut().for_each(follow::Follow::stop);
        self.jobs_read = false;
        self.jobs = self.jobs.reconnect();
        self.work.clear();
        self.work_version += 1;
        if let Some(plugins) = self.host.and_then(|host| self.plugins.get_mut(&host)) {
            plugins.reconnect();
        }
        self.plugins_changed();
        if self.sites.take().is_some() {
            self.page.sites_version += 1;
        }
        if self.certs.take().is_some() {
            self.page.certs_version += 1;
        }
        self.site_pick = Pick::default();
        self.cert_pick = Pick::default();
        self.saved_site = None;
        self.page.site_version += 1;
        self.page.cert_version += 1;
        self.site_request += 1;
        self.cert_request += 1;
        self.page.reset();
    }

    fn leave(&mut self) {
        if let Some(task) = self.watch.take() {
            task.abort();
        }
        self.reset_page();
        (self.page.forwarding, self.page.forward) = (false, None);
        *self = Self {
            page: std::mem::take(&mut self.page),
            goal: self.goal.take(),
            library: self.library.take(),
            epoch: self.epoch + 1,
            work_version: self.work_version,
            orders: std::mem::take(&mut self.orders),
            migrations: std::mem::take(&mut self.migrations),
            packages: std::mem::take(&mut self.packages),
            checks: std::mem::take(&mut self.checks),
            plugins: std::mem::take(&mut self.plugins),
            plugins_version: self.plugins_version,
            plugin_output_version: self.plugin_output_version,
            ..Self::default()
        };
    }
}

#[derive(Clone, Copy)]
struct Access {
    generation: u64,
    epoch: u64,
    host: Uuid,
    line: Line,
}

fn default_logs(files: &[LogFile]) -> Vec<String> {
    files
        .iter()
        .filter(|file| {
            if !file.readable || file.compressed {
                return false;
            }
            let name = file.path.rsplit('/').next().unwrap_or_default();
            let (base, ext) = name.rsplit_once('.').unwrap_or((name, ""));
            if matches!(ext, "asl" | "gz" | "bz2" | "xz" | "zst" | "journal" | "db") {
                return false;
            }
            let rotated = !ext.is_empty() && ext.bytes().all(|b| b.is_ascii_digit());
            !matches!(if rotated { base } else { name }, "wtmp" | "btmp" | "lastlog" | "faillog")
        })
        .map(|file| file.path.clone())
        .collect()
}

impl ManageModel {
    pub(crate) fn new(core: Arc<Core>, hosts: Arc<Hosts>, monitor: Arc<Monitor>, library: Arc<Library>) -> Self {
        Self {
            bound: None,
            inner: Arc::new(Inner {
                core,
                hosts,
                monitor,
                state: Mutex::new(State {
                    library: Some(library),
                    ..State::default()
                }),
                issues: Mutex::default(),
                unsaved_dns: Mutex::default(),
                recorded_renewals: Mutex::default(),
            }),
        }
    }

    async fn request<T: serde::de::DeserializeOwned + Send + 'static>(&self, request: ManageRequest) -> Result<(T, bool), ManageFailure> {
        let valid = match &request {
            ManageRequest::ServiceAction { unit, .. } | ManageRequest::ServiceDetail { unit, .. } => rokan_core::collect::valid_unit(unit, ".service"),
            ManageRequest::TimerAction { unit, .. } => rokan_core::collect::valid_unit(unit, ".timer"),
            _ => true,
        };
        if !valid {
            return Err(ManageFailure::invalid());
        }
        self.request_on(self.access()?, request).await
    }

    async fn request_on<T: serde::de::DeserializeOwned + Send + 'static>(&self, access: Access, request: ManageRequest) -> Result<(T, bool), ManageFailure> {
        self.send_on(access, request, |_| None).await
    }

    async fn send_on<T: serde::de::DeserializeOwned + Send + 'static>(
        &self,
        access: Access,
        request: ManageRequest,
        success: fn(&T) -> Option<Text>,
    ) -> Result<(T, bool), ManageFailure> {
        let inner = self.inner.clone();
        let result = inner
            .core
            .spawn({
                let inner = inner.clone();
                async move {
                    if !inner.current(access) {
                        return Err(ManageFailure::unavailable());
                    }
                    let label = match &request {
                        ManageRequest::Package {
                            action: PackageAction::Update, ..
                        } if inner.state.lock().unwrap().installer == Some(Installer::Pacman) => Some("manage-package-upgrade"),
                        _ => write_label(&request),
                    };
                    let target = write_target(&request, inner.state.lock().unwrap().certs.as_ref());
                    let package = match &request {
                        ManageRequest::Package { package, action, .. } => Some((*package, *action)),
                        _ => None,
                    };
                    let result = inner.exchange::<T>(access, request).await;
                    if let (Some((package, action)), Some(label), Ok(_)) = (package, label, &result) {
                        let mut state = inner.state.lock().unwrap();
                        state.invalidate_checks(access.host, package, action);
                        state.packages.insert(
                            access.host,
                            PackageActivity {
                                package,
                                action,
                                label,
                                target: target.clone(),
                            },
                        );
                        drop(state);
                        inner.record_event(access, Event::ManagementStarted { action: label, target }, None);
                    } else if let Some(action) = label {
                        let detail = match &result {
                            Ok((data, _)) => success(data),
                            Err((_, key)) => Some(Text::new(key)),
                        };
                        inner.record_result(access, action, target, result.is_err(), detail);
                    }
                    result.map_err(|(error, _)| error)
                }
            })
            .await
            .map_err(|_| ManageFailure::unavailable())?;
        if !inner.current(access) {
            return Err(ManageFailure::unavailable());
        }
        result
    }
}

pub(crate) fn fault_key(fault: ManageFault) -> &'static str {
    match fault {
        ManageFault::Timeout => "manage-timeout",
        ManageFault::Busy => "manage-busy",
        ManageFault::NeedsUpdate => "manage-needs-update",
        ManageFault::AppOutdated => "monitor-agent-app-outdated",
        ManageFault::Denied => "monitor-agent-denied",
        ManageFault::Unavailable => "manage-unavailable",
        ManageFault::Invalid => "manage-invalid",
    }
}

pub(crate) fn decode<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Result<(T, bool), (ManageFailure, &'static str)> {
    decode_about(bytes, None)
}

fn decode_about<T: serde::de::DeserializeOwned>(bytes: &[u8], plugin: Option<&Manifest>) -> Result<(T, bool), (ManageFailure, &'static str)> {
    use wire::ManageError as E;
    match ManageReply::<T>::decode(bytes).map_err(|_| (ManageFailure::invalid(), "manage-invalid"))? {
        ManageReply::Data { data, truncated } => Ok((data, truncated)),
        ManageReply::Error(error) => {
            let key = match error {
                E::Invalid => "manage-invalid",
                E::Conflict => "manage-changed",
                E::NotFound => "manage-not-found",
                E::Timeout => "manage-timeout",
                E::Busy => "manage-busy",
                E::Rejected { .. } => "manage-site-rejected",
                E::Broken { .. } => "manage-site-broken",
                E::ReloadFailed { .. } => "manage-site-reload-failed",
                E::SiteCommand { .. } => "manage-site-command",
                E::RevertFailed { .. } => "manage-site-restore-failed",
                E::Site { .. } => "manage-site-invalid",
                E::Cert { .. } => "manage-cert-invalid",
                E::InUse { .. } => "manage-cert-delete-blocked",
                E::Unavailable { .. } | E::SshLockout | E::Listen { .. } => "manage-unavailable",
                E::BanRefused { reason } => errors::refused(reason),
                E::SshSettingLockout { reason } => errors::lockout(reason),
                E::RuntimeDiffers => "manage-fw-save-runtime",
                E::SecurityRestoreFailed { .. } => "manage-security-restore",
                E::SshOverridden { .. } => "manage-ssh-overridden",
                E::UserUnavailable => "manage-user-unavailable",
                E::Failed { .. } => "ui-manage-failed",
                E::Plugin { .. } => "plugin-refused",
            };
            let failure = match (error, plugin) {
                (E::Plugin { fault }, Some(m)) => ManageFailure::plugin(&fault, &m.id, plugin),
                (error, _) => ManageFailure::agent(error),
            };
            Err((failure, key))
        }
    }
}

fn conflict_key(request: &ManageRequest) -> &'static str {
    match request {
        ManageRequest::CronSave { .. } | ManageRequest::CronRollback { .. } => "manage-conflict",
        ManageRequest::SecurityJail { .. } | ManageRequest::SecurityAllow { .. } | ManageRequest::SecurityBan { .. } | ManageRequest::SecurityUnban { .. } => {
            "manage-security-conflict"
        }
        _ => "manage-changed",
    }
}

fn write_target(request: &ManageRequest, certs: Option<&CertView>) -> String {
    match request {
        ManageRequest::SiteSave { site, .. } => site.name.clone(),
        ManageRequest::SiteBanCleanup { name } | ManageRequest::SiteState { name, .. } => name.clone(),
        ManageRequest::SiteFileWrite { path, .. } => path.clone(),
        ManageRequest::CertDelete { id } | ManageRequest::CertUpload { id: Some(id), .. } => certs.and_then(|view| view.domain(id)).unwrap_or_default(),
        ManageRequest::SecurityBan { address, .. } | ManageRequest::SecurityUnban { address } => address.clone(),
        ManageRequest::SecurityJail { jail: JailKind::Sshd, .. } => "sshd".into(),
        ManageRequest::SecurityJail { jail: JailKind::Recidive, .. } => "recidive".into(),
        ManageRequest::SecurityAllow { .. }
        | ManageRequest::Package {
            package: Package::Fail2ban { .. },
            ..
        } => "fail2ban".into(),
        ManageRequest::Package { package: Package::Ufw, .. } => "ufw".into(),
        ManageRequest::Package {
            package: Package::Firewalld, ..
        } => "firewalld".into(),
        ManageRequest::Package {
            package: Package::WireGuard, ..
        } => "wireguard-tools".into(),
        ManageRequest::NginxInclude | ManageRequest::SiteRestore | ManageRequest::Package { .. } | ManageRequest::SelinuxAllow => "nginx".into(),
        ManageRequest::ServiceAction { unit, .. } | ManageRequest::TimerAction { unit, .. } => unit.clone(),
        ManageRequest::CronSave { source, .. } | ManageRequest::CronRollback { source, .. } => match source {
            CronSource::User => "crontab".into(),
            CronSource::Root => "root crontab".into(),
            CronSource::File(name) => format!("/etc/cron.d/{name}"),
        },
        _ => String::new(),
    }
}

fn site_change_key(change: &SiteChange) -> &'static str {
    match change {
        SiteChange::Enable => "manage-site-enable",
        SiteChange::Disable => "manage-site-disable",
        SiteChange::Delete { .. } => "manage-site-delete",
        SiteChange::Restore { .. } => "manage-site-version",
        SiteChange::Overwrite => "manage-site-overwrite",
        SiteChange::Detach => "manage-site-detach",
    }
}

fn write_label(request: &ManageRequest) -> Option<&'static str> {
    match request {
        ManageRequest::ServiceAction { action, .. } => Some(actions::service_key(*action)),
        ManageRequest::TimerAction { action, .. } => Some(actions::timer_key(*action)),
        ManageRequest::SiteStatsSettingsSave { .. } => Some("manage-stats-settings-save"),
        ManageRequest::SiteSave { revision, .. } => Some(if revision.is_none() { "manage-site-create" } else { "manage-site-save" }),
        ManageRequest::SiteBanCleanup { .. } => Some("manage-security-jail"),
        ManageRequest::SiteState { change, .. } => Some(site_change_key(change)),
        ManageRequest::SiteFileWrite { .. } => Some("manage-site-file-write"),
        ManageRequest::SiteRestore => Some("manage-site-restore"),
        ManageRequest::CertUpload { id, .. } => Some(if id.is_none() { "manage-cert-upload" } else { "manage-cert-replace" }),
        ManageRequest::CertDelete { .. } => Some("manage-cert-delete"),
        ManageRequest::NginxInclude => Some("manage-include"),
        ManageRequest::Package {
            action: PackageAction::InstallWithUpgrade,
            ..
        } => Some("manage-package-upgrade-install"),
        ManageRequest::Package {
            action: PackageAction::Check, ..
        } => Some("manage-package-check"),
        ManageRequest::Package {
            action: PackageAction::Update, ..
        } => Some("manage-package-update"),
        ManageRequest::Package {
            package: Package::Ufw | Package::Firewalld | Package::WireGuard,
            ..
        } => Some("manage-package-install"),
        ManageRequest::Package { package: Package::Nginx, .. } => Some("manage-nginx-install"),
        ManageRequest::Package { .. } => Some("manage-security-install"),
        ManageRequest::SecurityBan { .. } => Some("manage-security-ban"),
        ManageRequest::SecurityUnban { .. } => Some("manage-security-unban"),
        ManageRequest::SecurityJail { .. } => Some("manage-security-jail"),
        ManageRequest::SecurityAllow { .. } => Some("manage-security-allow"),
        ManageRequest::SelinuxAllow => Some("manage-selinux-allow"),
        ManageRequest::CronSave { .. } => Some("manage-save"),
        ManageRequest::CronRollback { .. } => Some("manage-rollback"),
        _ => None,
    }
}

fn systemd_time(text: &str) -> Option<u64> {
    let mut fields = text.split_ascii_whitespace();
    fields.next()?;
    let date = fields.next()?;
    let clock = fields.next()?;
    let zone = match fields.next()? {
        "UTC" | "GMT" => "Z",
        "CST" => "+08:00",
        _ => return None,
    };
    let instant = format!("{date}T{clock}{zone}").parse::<jiff::Timestamp>().ok()?;
    instant.as_second().try_into().ok()
}

fn disconnect_warning(scope: ManageScope, unit: &str, action: ServiceAction) -> bool {
    scope == ManageScope::System && matches!(unit, "ssh.service" | "sshd.service") && matches!(action, ServiceAction::Stop | ServiceAction::Restart)
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl ManageModel {
    pub fn watch(&self, connection: String) {
        let inner = &self.inner;
        let mut state = inner.state.lock().unwrap();
        let (Ok(host), Some(generation)) = (Uuid::parse_str(&connection), inner.core.unlocked()) else {
            drop(state);
            self.unwatch();
            return;
        };
        state.leave();
        state.goal.take_if(|(goal, _)| *goal != host);
        state.host = Some(host);
        state.status = ManageStatus::Checking;
        state.need_plugin();
        let epoch = state.epoch;
        let task = inner.clone();
        state.watch = Some(
            inner
                .core
                .runtime
                .spawn(async move { task.watch(host, generation, epoch).await })
                .abort_handle(),
        );
        drop(state);
        inner.core.notify(ModelId::Manage);
    }

    pub fn unwatch(&self) {
        let mut state = self.inner.state.lock().unwrap();
        let watched = state.host.is_some();
        state.leave();
        state.goal = None;
        drop(state);
        if watched {
            self.inner.core.notify(ModelId::Manage);
        }
    }

    pub fn state(&self) -> ManageSnapshot {
        let inner = &self.inner;
        inner.core.snapshot(
            || {
                let mut state = inner.state.lock().unwrap();
                if state.page.localize_schedule() {
                    if state.page.plugin_dialog.take_if(|d| d.action.is_none()).is_some() {
                        state.page.plugin_dialog_version += 1;
                    }
                    state.relabel_plugin_tables();
                    state.page.relabel_stats();
                    state.plugins_changed();
                    self.relabel();
                }
                let Some(host) = state.host else {
                    let mut view = ManageSnapshot::default();
                    state.header(&mut view);
                    return view;
                };
                let refusal = inner.monitor.agent_refusal(host);
                let status = match state.status(inner.monitor.management(host)) {
                    ManageStatus::NotInstalled | ManageStatus::NeedsUpdate if refusal.is_some() => ManageStatus::Unsupported,
                    status => status,
                };
                let (system, info, agent_error) = inner.monitor.agent_details(host);
                let name = inner.hosts.name(host);
                let empty = inner.empty(host, &name, system, status, info.as_ref(), refusal);
                let mut view = ManageSnapshot {
                    system,
                    connection: host.to_string(),
                    name,
                    empty,
                    agent_version: info.and_then(|agent| agent.version),
                    agent_error: agent_error.filter(|_| refusal.is_none()),
                    status,
                    ..Default::default()
                };
                state.header(&mut view);
                view
            },
            |s| *s = ManageSnapshot::default(),
        )
    }
}

impl ManageModel {
    async fn services(&self, scope: ManageScope) -> Result<ServiceList, ManageFailure> {
        let (services, truncated) = self.request(ManageRequest::ServiceList { scope }).await?;
        Ok(ServiceList { services, truncated })
    }

    async fn service_detail(&self, scope: ManageScope, unit: String) -> Result<ServiceDetail, ManageFailure> {
        let (d, _) = self.request::<wire::ServiceDetail>(ManageRequest::ServiceDetail { scope, unit }).await?;
        let recent_error = d.recent_error.map(|error| {
            let message = ManageFailure::agent(error).to_string();
            JournalFailure {
                message: if message.is_empty() { crate::i18n::t("manage-unavailable") } else { message },
            }
        });
        Ok(ServiceDetail {
            service: d.service,
            main_pid: d.main_pid,
            command: d.command,
            started: systemd_time(&d.started),
            memory: d.memory,
            fragment_path: d.fragment_path,
            recent: d.recent,
            recent_error,
        })
    }

    async fn service_action(&self, scope: ManageScope, unit: String, action: ServiceAction) -> Result<(), ManageFailure> {
        self.request(ManageRequest::ServiceAction { scope, unit, action }).await.map(|v| v.0)
    }

    async fn timer_action(&self, scope: ManageScope, unit: String, action: TimerAction) -> Result<(), ManageFailure> {
        self.request(ManageRequest::TimerAction { scope, unit, action }).await.map(|v| v.0)
    }

    async fn journal_query(&self, filter: JournalFilter, cursor: Option<String>) -> Result<JournalResult, ManageFailure> {
        let (page, truncated) = self.request(ManageRequest::JournalQuery { filter, cursor }).await?;
        Ok(JournalResult { page, truncated })
    }

    async fn log_list(&self) -> Result<LogList, ManageFailure> {
        let (files, truncated) = self.request::<Vec<LogFile>>(ManageRequest::LogList).await?;
        Ok(LogList {
            default_paths: default_logs(&files),
            files,
            truncated,
        })
    }

    async fn log_read(&self, path: String, offset: Option<u64>, length: u32) -> Result<LogResult, ManageFailure> {
        let (range, truncated) = self.request(ManageRequest::LogRead { path, offset, length }).await?;
        Ok(LogResult { range, truncated })
    }

    async fn log_search(&self, path: String, keyword: String) -> Result<LogMatches, ManageFailure> {
        let (lines, truncated) = self.request(ManageRequest::LogSearch { path, keyword }).await?;
        Ok(LogMatches { lines, truncated })
    }
}

impl Inner {
    fn empty(
        &self,
        host: Uuid,
        name: &str,
        system: ManageSystem,
        status: ManageStatus,
        info: Option<&crate::backend::AgentInfo>,
        refusal: Option<AgentRefusal>,
    ) -> Option<ManageEmpty> {
        use crate::backend::Installed;
        use crate::i18n::{Arg, t, tf};
        let named = |key| tf(key, &[("name", Arg::Str(name.into()))]);
        let installed = info.map(|i| i.installed);
        let root = match system {
            ManageSystem::Windows => "win-agent-root-note",
            _ => "monitor-agent-root-note",
        };
        let (title, detail, action) = match status {
            ManageStatus::Checking | ManageStatus::Available => return None,
            ManageStatus::ProbeFailed => (t("manage-unavailable"), String::new(), "ui-retry"),
            ManageStatus::Disconnected => {
                let detail = match self.hosts.row(host.to_string()).map(|row| row.last_used).filter(|s| !s.is_empty()) {
                    Some(when) => tf("manage-last-connected", &[("when", Arg::Str(when))]),
                    None => t("manage-connect-note"),
                };
                (named("manage-not-connected"), detail, "manage-connect")
            }
            ManageStatus::NotInstalled if installed == Some(Installed::Denied) => (t("manage-denied"), named("manage-denied-note"), "monitor-agent-authorize"),
            ManageStatus::NotInstalled => (
                named("manage-not-installed"),
                t(match system {
                    ManageSystem::Linux => "manage-install-note",
                    ManageSystem::Mac => "manage-mac-install-note",
                    ManageSystem::Windows => "win-manage-install-note",
                }),
                "ui-manage-install",
            ),
            ManageStatus::NeedsUpdate if installed == Some(Installed::Stopped) => (t("monitor-agent-stopped"), String::new(), "monitor-agent-reinstall"),
            ManageStatus::NeedsUpdate => (t("monitor-agent-running"), String::new(), "monitor-agent-retry"),
            ManageStatus::Unsupported if let Some(refusal) = refusal => {
                let user = self.hosts.profile(host, |profile| profile.user.clone()).unwrap_or_default();
                let (title, note) = refusal.texts(&user);
                (t(title), note.render(&crate::i18n::current()), "manage-terminal")
            }
            ManageStatus::Unsupported => {
                let detail = match info {
                    Some(i) if !i.init => named("manage-no-init"),
                    Some(i) if i.installed == Installed::AppOutdated => t("monitor-agent-app-outdated"),
                    _ => t("manage-unsupported-note"),
                };
                (t("manage-unsupported"), detail, "manage-terminal")
            }
        };
        let detail = match status {
            ManageStatus::NotInstalled => format!("{detail}\n{}", t(root)),
            _ => detail,
        };
        Some(ManageEmpty {
            title,
            detail,
            action: t(action),
            locked: status == ManageStatus::Unsupported || installed == Some(Installed::Denied),
        })
    }

    async fn watch(self: Arc<Self>, host: Uuid, generation: u64, epoch: u64) {
        loop {
            if self.core.unlocked() != Some(generation) {
                return;
            }
            let target = self.monitor.management(host);
            let (line, status) = match target {
                None => (None, ManageStatus::Disconnected),
                Some((line, Some(status))) => (Some(line), status),
                Some((line, None)) => {
                    self.monitor.probe_management(host);
                    (Some(line), ManageStatus::Checking)
                }
            };
            if self.core.unlocked() != Some(generation) {
                return;
            }
            if self.monitor.management(host) != target {
                continue;
            }
            let changed = {
                let mut state = self.state.lock().unwrap();
                if state.epoch != epoch {
                    return;
                }
                let changed = state.line != line || state.status != status;
                if changed {
                    let moved = state.line.is_some() && state.line != line;
                    if moved || !matches!(status, ManageStatus::Available | ManageStatus::Checking) {
                        state.drop_question();
                    }
                    if state.line != line || status != ManageStatus::Available {
                        state.reset_page();
                    }
                    if state.line != line {
                        state.ssh_link = Arc::default();
                        state.security_turn = Arc::default();
                    }
                    state.line = line;
                    state.status = status;
                    if status == ManageStatus::Available {
                        state.reach_goal();
                    }
                }
                changed
            };
            if changed {
                self.core.notify(ModelId::Manage);
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    }

    async fn exchange<T: serde::de::DeserializeOwned>(
        self: &Arc<Self>,
        access: Access,
        request: ManageRequest,
    ) -> Result<(T, bool), (ManageFailure, &'static str)> {
        self.exchange_about(access, request, None).await
    }

    async fn exchange_about<T: serde::de::DeserializeOwned>(
        self: &Arc<Self>,
        access: Access,
        request: ManageRequest,
        plugin: Option<&Manifest>,
    ) -> Result<(T, bool), (ManageFailure, &'static str)> {
        let security = matches!(
            request,
            ManageRequest::SecurityState
                | ManageRequest::SecurityJail { .. }
                | ManageRequest::SecurityAllow { .. }
                | ManageRequest::SecurityBan { .. }
                | ManageRequest::SecurityUnban { .. }
                | ManageRequest::SecurityBans { .. }
                | ManageRequest::SecurityLogins
                | ManageRequest::Package {
                    package: Package::Fail2ban { .. },
                    ..
                }
        );
        let turn = self.state.lock().unwrap().security_turn.clone();
        let _turn = if security && !matches!(request, ManageRequest::SecurityLogins) {
            Some(turn.lock().await)
        } else {
            None
        };
        let discover = !matches!(request, ManageRequest::PluginList | ManageRequest::PluginView);
        let conflict = conflict_key(&request);
        let result = match self.core.backend.manage(access.host, access.line, request, None).await {
            Ok(bytes) => decode_about(&bytes, plugin).map_err(|error| match error {
                (ManageFailure::Conflict { .. }, _) => (
                    ManageFailure::Conflict {
                        message: crate::i18n::t(conflict),
                    },
                    conflict,
                ),
                (ManageFailure::Failed { message: detail }, "ui-manage-failed") if security => (
                    ManageFailure::Diagnostic {
                        message: crate::i18n::t("manage-security-failed"),
                        detail,
                        kind: DiagnosticKind::Other,
                    },
                    "manage-security-failed",
                ),
                other => other,
            }),
            Err(fault) => Err((self.fault(access, fault), fault_key(fault))),
        };
        if discover && matches!(result, Err((_, "manage-busy"))) {
            self.look_for_plugins(access);
        }
        result
    }

    fn record_management(&self, access: Access, action: &'static str, target: String, detail: Option<Text>) {
        self.record_result(access, action, target, detail.is_some(), detail);
    }

    fn record_result(&self, access: Access, action: &'static str, target: String, failed: bool, detail: Option<Text>) {
        self.record_event(access, Event::Management { action, target, failed }, detail);
    }

    fn set_installer(&self, access: Access, installer: Option<Installer>) {
        let mut state = self.state.lock().unwrap();
        if state.epoch == access.epoch {
            state.installer = installer;
        }
    }

    fn record_event(&self, access: Access, event: Event, detail: Option<Text>) {
        if self.core.unlocked() != Some(access.generation) {
            return;
        }
        let host = Some((access.host, self.hosts.name(access.host)));
        if self.core.record(event, host, None, detail) {
            self.core.notify(ModelId::Activity);
        }
    }

    fn access(&self) -> Result<Access, ManageFailure> {
        self.core.admit_unlocked().map_err(|_| ManageFailure::unavailable())?;
        let state = self.state.lock().unwrap();
        let host = state.host.ok_or_else(ManageFailure::unavailable)?;
        let line = state.line.ok_or_else(ManageFailure::unavailable)?;
        if state.status(self.monitor.management(host)) != ManageStatus::Available {
            return Err(ManageFailure::unavailable());
        }
        Ok(Access {
            host,
            line,
            epoch: state.epoch,
            generation: self.core.unlocked().ok_or_else(ManageFailure::unavailable)?,
        })
    }

    fn current(&self, access: Access) -> bool {
        self.core.unlocked() == Some(access.generation)
            && self.state.lock().unwrap().epoch == access.epoch
            && self.monitor.management(access.host).is_some_and(|(line, _)| line == access.line)
    }

    fn fault(&self, access: Access, fault: ManageFault) -> ManageFailure {
        if fault == ManageFault::NeedsUpdate && self.current(access) {
            let mut state = self.state.lock().unwrap();
            if state.epoch == access.epoch {
                state.status = ManageStatus::NeedsUpdate;
                state.drop_question();
            }
            drop(state);
            self.core.notify(ModelId::Manage);
        }
        ManageFailure::transport(fault)
    }
}
