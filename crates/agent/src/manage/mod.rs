//! The connection owns the caller. Only user-scoped commands change credentials.
//! The sibling of proc supplies run/user for the systemd bus availability check.
//! As in source, an explicit proc path selects Linux fixtures even on macOS.

pub(crate) mod acme;
pub(crate) mod certs;
mod cron;
pub(crate) mod files;
pub(crate) mod firewall;
pub(crate) mod guard;
mod job;
mod logs;
pub(crate) mod nginx;
pub(crate) mod packages;
pub(crate) mod plugin;
mod repository;
pub(crate) mod security;
mod services;
pub(crate) mod sites;
pub(crate) mod stats;
#[cfg(test)]
mod tests;
#[cfg(any(test, target_os = "linux"))]
pub(crate) mod tunnel;

use std::ffi::OsStr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rokan_collect::manage::{ManageError, ManageReply, ManageRequest, Scope};
use rokan_collect::plugins::UninstallOptions;

use crate::exec::{self, Output, Program, checked};
use crate::serve::Operation;
use crate::wire::file_error;
use crate::{latency, route};

#[derive(Clone)]
pub(crate) struct Manager {
    pub proc: PathBuf,
    pub etc: PathBuf,
    pub www: PathBuf,
    pub selinux: PathBuf,
    pub security_write: Arc<Mutex<()>>,
    pub stats: Arc<stats::State>,
    pub stats_handle: Option<Arc<stats::StatsHandle>>,
    pub latency: Option<Arc<latency::Latency>>,
    pub nginx_write: Arc<Mutex<()>>,
    pub issue: Arc<job::Job<Arc<acme::Task>>>,
    #[cfg(test)]
    pub test_ca: Option<(String, rustls::RootCertStore)>,
    pub probe_port: u16,
    pub dns_wait: Duration,
    pub install: Arc<packages::Install>,
    pub logs: PathBuf,
    pub cron_dir: PathBuf,
    pub directory: PathBuf,
    pub cron_write: Arc<Mutex<()>>,
    pub firewall_write: Arc<Mutex<Option<guard::Timer>>>,
    pub firewall_confirm: Duration,
    pub limits: exec::Limits<'static>,
    pub plugins: Arc<plugin::Plugins>,
    #[cfg(any(test, target_os = "linux"))]
    pub tunnel_write: Arc<Mutex<bool>>,
    #[cfg(any(test, target_os = "linux"))]
    pub ping: fn(&[std::net::IpAddr], Duration) -> Vec<Option<Duration>>,
}

impl Manager {
    pub(crate) fn native_mac(&self) -> bool {
        cfg!(target_os = "macos") && self.proc.as_os_str().is_empty()
    }
}

type Reply = Result<Vec<u8>, ManageError>;

pub(crate) fn dispatch(request: ManageRequest, op: &mut Operation<'_>) -> Reply {
    use ManageRequest::*;
    let source_for = |source| {
        if op.caller.uid == 0 && source == rokan_collect::manage::CronSource::Root {
            rokan_collect::manage::CronSource::User
        } else {
            source
        }
    };
    match request {
        ServiceList { .. }
        | ServiceDetail { .. }
        | ServiceAction { .. }
        | JournalQuery { .. }
        | JournalFollow { .. }
        | TimerAction { .. }
        | FirewallState { .. }
        | GuardedApply { .. }
        | GuardedConfirm { .. }
        | GuardedRevert { .. }
        | CertIssue { .. }
        | CertIssueView { .. }
        | CertIssueContinue { .. }
        | CertIssueDeploy { .. }
        | CertList
        | CertRenew { .. }
        | CertRenewView
        | SiteStats { .. }
        | SiteStatsSettings
        | SiteStatsErrors { .. }
        | SiteStatsSettingsSave { .. }
        | SiteList
        | SiteGet { .. }
        | SiteSave { .. }
        | SiteBanCleanup { .. }
        | SiteState { .. }
        | NginxInclude
        | SiteRestore
        | SiteFileRead { .. }
        | SiteFileWrite { .. }
        | CertUpload { .. }
        | CertDelete { .. }
        | SecurityLogins
        | SecurityState
        | SecurityBans { .. }
        | SecurityBan { .. }
        | SecurityUnban { .. }
        | SecurityJail { .. }
        | SecurityAllow { .. }
        | Package { .. }
        | PackageView
        | SelinuxAllow
        | PluginList
        | PluginCheck { .. }
        | PluginInstall { .. }
        | PluginRetry { .. }
        | PluginUninstall { .. }
        | PluginQuery { .. }
        | PluginAction { .. }
        | PluginView
        | PluginCancel { .. }
        | TunnelList
        | TunnelPrepare { .. }
        | TunnelApply { .. }
        | TunnelRemove { .. }
        | ListenList
            if op.manager.native_mac() =>
        {
            Err(ManageError::UNAVAILABLE)
        }
        ServiceList { scope } => services::list(op, scope),
        ServiceDetail { scope, unit } => services::detail(op, scope, &unit),
        ServiceAction { scope, unit, action } => services::action(op, scope, &unit, action),
        JournalQuery { filter, cursor } => logs::query(op, &filter, cursor.as_deref()),
        JournalFollow { filter } => logs::follow_journal(op, &filter),
        LogList => logs::list(&op.manager.logs),
        LogRead { path, offset, length } => logs::read(op, &path, offset, length),
        LogSearch { path, keyword } => logs::search(op, &path, &keyword),
        LogFollow { path, offset, identity } => logs::follow_file(op, &path, offset, identity.as_deref()),
        CronList => cron::list(op),
        CronPreview { expression } => cron::preview(&expression),
        CronRead { source } => cron::read(op, source_for(source)),
        CronSave { source, content, digest } => cron::write(op, source_for(source), cron::Change::Save { content, digest }),
        CronBackups { source } => cron::backups(op, source_for(source)),
        CronRollback { source, backup } => cron::write(op, source_for(source), cron::Change::Restore(backup)),
        TimerAction { scope, unit, action } => cron::timer_action(op, scope, &unit, action),
        FirewallState { link } => ManageReply::Data {
            data: firewall::state(op.manager, link.as_ref())?,
            truncated: false,
        }
        .encode(),
        GuardedApply { change, link, force } => ManageReply::Data {
            data: guard::apply(op.manager, change, link, force)?,
            truncated: false,
        }
        .encode(),
        GuardedConfirm { id } => {
            guard::confirm(op.manager, &id)?;
            ManageReply::Data { data: (), truncated: false }.encode()
        }
        GuardedRevert { id } => ManageReply::Data {
            data: guard::revert(op.manager, &id)?,
            truncated: false,
        }
        .encode(),
        req @ (CertIssue { .. } | CertIssueDeploy { .. }) => ManageReply::Data {
            data: acme::start(op.manager, req)?,
            truncated: false,
        }
        .encode(),
        CertIssueContinue { id, abort } => {
            acme::resume(op.manager, &id, abort)?;
            ManageReply::Data { data: (), truncated: false }.encode()
        }
        CertIssueView { id } => acme::view(op, id.as_deref()),
        CertList => ManageReply::Data {
            data: certs::list(op.manager)?,
            truncated: false,
        }
        .encode(),
        CertRenew { name, mode } => {
            op.renewal.start(name, mode, op.manager)?;
            ManageReply::Data { data: (), truncated: false }.encode()
        }
        CertRenewView => op.renewal.view(op),
        req @ (SiteStats { .. } | SiteStatsSettings | SiteStatsErrors { .. } | SiteStatsSettingsSave { .. }) => stats::dispatch(op.manager, req),
        SiteList => sites::list(op),
        NginxInclude => {
            let _lock = sites::apply::lock(op.manager)?;
            let backup = sites::ensure_include(op.manager, &op.command_limits()?)?;
            ManageReply::Data {
                data: rokan_collect::sites::IncludeResult { backup },
                truncated: false,
            }
            .encode()
        }
        SiteRestore => {
            sites::apply::retry(op.manager)?;
            ManageReply::Data { data: (), truncated: false }.encode()
        }
        SiteFileRead { path } => sites::files::read(op, &path),
        SiteFileWrite { path, digest, change } => sites::files::write(op, &path, &digest, change),
        SiteGet { name } => sites::get(op, &name),
        SiteSave { site, revision, link } => sites::save(op, site, revision, link.as_ref()),
        SiteBanCleanup { name } => sites::cleanup(op.manager, &name),
        SiteState { name, revision, change, link } => sites::state(op, &name, revision, change, link.as_ref()),
        CertUpload { id, chain, key, confirm } => certs::store::upload(op, id, &chain, &key, confirm),
        CertDelete { id } => certs::store::delete(op, &id),
        SecurityLogins => security::logins::query(op),
        req @ (SecurityState | SecurityBans { .. } | SecurityBan { .. } | SecurityUnban { .. } | SecurityJail { .. } | SecurityAllow { .. }) => {
            security::dispatch(op.manager, req)
        }
        Package { package, action, link } => packages::install(op, package, action, link),
        PackageView => packages::view(op),
        SelinuxAllow => nginx::allow(op),
        PluginList => ManageReply::Data {
            data: plugin::store::list(&op.manager.plugins)?,
            truncated: false,
        }
        .encode(),
        PluginCheck { manifest, keys } => plugin::source::check(op.manager, &manifest, &keys),
        PluginInstall {
            path,
            sha256,
            source,
            scripts_ok,
            expected_sha256,
            source_version,
        } => plugin::task::install(op, &path, &sha256, source, scripts_ok, expected_sha256.as_deref(), source_version.as_deref()),
        PluginRetry { id } => plugin::task::retry(op, &id),
        PluginUninstall {
            id,
            stop_services,
            remove_packages,
            remove_data,
            force,
        } => plugin::task::uninstall(
            op,
            &id,
            UninstallOptions {
                stop_services,
                remove_packages,
                remove_data,
            },
            force,
        ),
        PluginView => plugin::task::view(op),
        PluginCancel { run } => plugin::task::cancel(op, run),
        PluginQuery { id, query } => plugin::task::query(op, &id, &query),
        PluginAction { id, action, args } => plugin::task::action(op, &id, &action, args),
        #[cfg(any(test, target_os = "linux"))]
        req @ (TunnelList | TunnelPrepare { .. } | TunnelApply { .. } | TunnelRemove { .. }) => tunnel::dispatch(op, req),
        #[cfg(not(any(test, target_os = "linux")))]
        TunnelList | TunnelPrepare { .. } | TunnelApply { .. } | TunnelRemove { .. } => Err(ManageError::UNAVAILABLE),
        ListenList => ManageReply::Data {
            data: firewall::listen::list(op.manager)?,
            truncated: false,
        }
        .encode(),
        RouteTest { route } => route::run(&route, |report| match report {
            None => op.check(),
            Some(report) => op.chunk(report),
        }),
        req @ (LatencyList { .. } | LatencyHistory { .. } | LatencySet { .. }) => latency::dispatch(op.manager.latency.as_ref(), req),
        Heartbeat => Err(ManageError::Invalid),
    }
}

impl Operation<'_> {
    fn command_limits(&self) -> Result<exec::Limits<'_>, ManageError> {
        Ok(exec::Limits {
            timeout: crate::remaining(self.deadline).ok_or(ManageError::Timeout)?,
            peer: Some(self.stream),
            ..self.manager.limits.clone()
        })
    }

    fn check_scope(&self, scope: Scope) -> Result<(), ManageError> {
        if scope == Scope::User && !self.manager.proc.with_file_name("run/user").join(self.caller.uid.to_string()).is_dir() {
            return Err(ManageError::UserUnavailable);
        }
        Ok(())
    }

    fn command(&self, scope: Scope, program: Program, args: &[&OsStr], bytes: usize) -> Result<Output, ManageError> {
        self.check_scope(scope)?;
        let limits = exec::Limits {
            bytes,
            user: (scope == Scope::User).then_some(self.caller),
            ..self.command_limits()?
        };
        let output = exec::run(program, args, limits)?;
        if matches!(program, Program::Journalctl) && exec::empty_grep(&output, args) {
            return Ok(output);
        }
        checked(output)
    }
}
