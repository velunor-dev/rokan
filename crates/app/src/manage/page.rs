//! Commands reserve a sequence and capture the line before returning to the caller.
//! Only the runtime owns completion. Every kind of read has its own sequence in `Scope`,
//! so a read is dropped only for a newer one of its kind or another connection. Lists
//! outlive the section that asked for them. What opens or fills a view ends with it.
//! A poll waits for the previous load, otherwise answers slower than the interval would
//! never be accepted. A failed write stays on the page until it is dismissed or another
//! write starts. A failed read goes with the next refresh.
//! Certificates, sites, security and firewall get their texts when they are read, so `relabel` reads them again.
//! `Plugins` is the page of the selected plugin and not among the sections of the sidebar.
//! The report of a site holds numbers only: `relabel_stats` has both apps write them out again.
use super::*;

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum ManageSection {
    #[default]
    Services,
    Cron,
    Logs,
    Firewall,
    Security,
    Sites,
    Certs,
    Plugins,
}

/// `alert`: the count is of what needs attention.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct SectionCount {
    pub section: ManageSection,
    pub count: Option<u32>,
    pub alert: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ManageIssue {
    pub message: String,
    pub action: String,
    pub detail: Option<String>,
}

impl From<ManageFailure> for ManageIssue {
    fn from(error: ManageFailure) -> Self {
        Self {
            message: error.to_string(),
            action: String::new(),
            detail: match error {
                ManageFailure::Diagnostic { detail, .. } => Some(detail),
                _ => None,
            },
        }
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn manage_issue(error: ManageFailure, action: String) -> ManageIssue {
    ManageIssue { action, ..error.into() }
}

#[derive(Default)]
pub(super) struct Page {
    pub plugin_page_version: u64,
    pub plugin_read: bool,
    pub plugin_waiting: Option<String>,
    pub plugin_dialog: Option<Dialog>,
    pub plugin_dialog_version: u64,
    pub upload: Option<UploadState>,
    pub upload_digest: Option<[u8; 32]>,
    pub order_version: u64,
    pub stats: stats::Statistics,
    pub stats_version: u64,
    pub reads: [u64; Scope::Connection as usize + 1],
    pub loading: std::sync::Weak<()>,
    pub editing: draft::Editing,
    pub guard: guard::Protection,
    pub locale: &'static str,
    pub connection_version: u64,
    pub rows: Vec<Service>,
    pub system_services_complete: bool,
    pub service: ServicePane,
    pub service_version: u64,
    /// The service of a jump until it is found. While it is not, no other one is selected.
    pub service_target: Option<String>,
    pub forwarding: bool,
    pub forward: Option<crate::tunnels::HostForwardKey>,
    pub cron: CronPane,
    pub cron_version: u64,
    pub jobs: u32,
    pub job_version: u64,
    pub ticket: u64,
    pub section: ManageSection,
    pub files: bool,
    pub issue: Option<ManageIssue>,
    pub user_issue: Option<ManageIssue>,
    pub truncated: bool,
    pub sites_version: u64,
    pub certs_version: u64,
    pub site_version: u64,
    pub cert_version: u64,
    pub logs: logs::Logs,
}

impl ManageSystem {
    pub(super) fn sections(self) -> &'static [ManageSection] {
        use ManageSection::*;
        match self {
            Self::Linux => &[Services, Cron, Logs, Firewall, Security, Sites, Certs],
            Self::Mac => &[Cron, Logs],
            Self::Windows => &[Services],
        }
    }
}

impl Page {
    pub fn section(&self, system: ManageSystem) -> ManageSection {
        let shown = system.sections();
        let plugin = system == ManageSystem::Linux && self.section == ManageSection::Plugins;
        if plugin || shown.contains(&self.section) { self.section } else { shown[0] }
    }
    pub fn reset(&mut self) {
        *self = Self {
            reads: self.reads.map(|n| n + 1),
            connection_version: self.connection_version + 1,
            plugin_page_version: self.plugin_page_version + 1,
            plugin_dialog_version: self.plugin_dialog_version + 1,
            service: ServicePane {
                version: self.service.version + 1,
                ..Default::default()
            },
            service_version: self.service_version + 1,
            cron_version: self.cron_version + 1,
            job_version: self.job_version + 1,
            ticket: self.ticket + 1,
            section: self.section,
            files: self.files,
            forwarding: self.forwarding,
            forward: self.forward.take(),
            sites_version: self.sites_version,
            certs_version: self.certs_version,
            site_version: self.site_version,
            cert_version: self.cert_version,
            logs: self.logs.cleared(),
            ..Default::default()
        };
    }
    pub fn next_ticket(&mut self) -> u64 {
        self.ticket += 1;
        self.ticket
    }
    pub fn list_error(&mut self, sections: &[ManageSection], e: ManageFailure) -> bool {
        sections.contains(&self.section) && self.error(e)
    }
    fn clear_error(&mut self) -> bool {
        self.issue.take_if(|i| i.action.is_empty()).is_some()
    }
    pub fn error(&mut self, e: ManageFailure) -> bool {
        if self.issue.as_ref().is_none_or(|i| i.action.is_empty()) {
            let next = Some(ManageIssue {
                message: e.to_string(),
                action: String::new(),
                detail: None,
            });
            if self.issue != next {
                self.issue = next;
                return true;
            }
        }
        false
    }
}

impl Page {
    pub(super) fn begin(&mut self, scope: Scope) -> u64 {
        let n = &mut self.reads[scope as usize];
        *n += 1;
        *n
    }
}

impl State {
    pub(super) fn leave_section(&mut self) {
        self.streams[Stream::Log as usize].stop();
        self.jobs.leave();
        let page = &mut self.page;
        page.clear_error();
        page.service_target = None;
        page.truncated = false;
        page.loading = Default::default();
        page.logs.clear_matches();
        if page.service.pending.take().is_some() {
            page.service_version += 1;
        }
        page.close_sheets();
        page.plugin_read = false;
        page.plugin_waiting = None;
        if page.plugin_dialog.take().is_some() {
            page.plugin_dialog_version += 1;
        }
        if matches!(
            page.section,
            ManageSection::Firewall | ManageSection::Security | ManageSection::Sites | ManageSection::Plugins
        ) {
            page.guard.clear();
        }
        page.upload_digest = None;
        page.upload = None;
        for n in &mut page.reads[..Scope::Services as usize] {
            *n += 1;
        }
        if page.stats.pane != StatsPane::default() {
            page.stats_version += 1;
        }
        page.stats = Default::default();
        page.editing = Default::default();
        self.site_pick.unfilter();
        self.cert_pick.unfilter();
        self.place_sites(None);
        self.place_certs(None);
    }

    pub(super) fn header(&self, view: &mut ManageSnapshot) {
        use ManageSection::*;
        let available = view.status == ManageStatus::Available;
        let p = &self.page;
        view.sections = view.system.sections().into();
        view.connection_version = p.connection_version;
        view.section = p.section(view.system);
        view.files_mode = view.system != ManageSystem::Linux || p.files;
        if !available {
            return;
        }
        view.plugins_nav = if view.system == ManageSystem::Linux {
            self.plugins_nav(&view.name)
        } else {
            vec![]
        };
        view.counts = view
            .sections
            .iter()
            .map(|&section| {
                let (count, alert) = match section {
                    Services => (Some(p.service.count), false),
                    Cron => (Some(p.jobs), false),
                    Sites => (self.sites.as_ref().map(|v| v.sites.len() as u32), false),
                    Certs => {
                        let attention = self.certs.as_ref().map(|v| v.attention).filter(|&n| n > 0);
                        (attention, attention.is_some())
                    }
                    Logs | Firewall | Security | Plugins => (None, false),
                };
                SectionCount { section, count, alert }
            })
            .collect();
        view.issue = p.issue.clone();
        view.user_issue = p.user_issue.clone();
        view.truncated = p.truncated;
        view.detail_shown = match view.section {
            Logs | Plugins => false,
            Services => view.system == ManageSystem::Linux,
            Firewall => p.forwarding && p.forward.is_some(),
            Sites => !p.stats.pane.visible && self.sites.as_ref().is_some_and(|v| !v.sites.is_empty()),
            _ => true,
        };
        view.following = self.streams[Stream::Log as usize].active();
        view.work_version = self.work_version;
        view.order_version = p.order_version;
        view.stats_version = p.stats_version;
        view.package_version = self.jobs.package_version;
        view.renewal_version = self.jobs.renewal_version;
        view.guard_version = p.guard.version;
        view.firewall_version = p.guard.fw_version;
        view.security_version = p.guard.sec_version;
        view.login_version = p.guard.login_version;
        view.sites_version = p.sites_version;
        view.certs_version = p.certs_version;
        view.site_version = p.site_version;
        view.cert_version = p.cert_version;
        view.log_version = p.logs.version;
        view.service_version = p.service_version;
        view.cron_version = p.cron_version;
        view.job_version = p.job_version;
        view.plugin_page_version = p.plugin_page_version + self.plugins_version + p.service_version + p.guard.fw_version + p.guard.version + self.work_version;
        view.plugin_dialog_version = p.plugin_dialog_version;
        view.plugins_version = self.plugins_version + p.guard.fw_version + p.guard.version + self.library.as_ref().map_or(0, |l| l.version());
        view.plugin_output_version = self.plugin_output_version;
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Scope {
    Page,
    Report,
    Errors,
    Settings,
    Logs,
    Search,
    Editor,
    Logins,
    Ports,
    Config,
    Site,
    PluginPage,
    Services,
    Detail,
    Cron,
    Firewall,
    Security,
    Plugins,
    Connection,
}
impl Scope {
    fn stats(self) -> bool {
        matches!(self, Self::Report | Self::Errors | Self::Settings)
    }
}

#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
#[derive(Default)]
pub struct ManageWork {
    pub(super) ticket: Option<u64>,
    pub(super) rejected: Option<ManageFailure>,
    task: Mutex<Option<tokio::task::JoinHandle<()>>>,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl ManageWork {
    pub async fn wait(&self) {
        let task = self.task.lock().unwrap().take();
        if let Some(task) = task {
            let _ = task.await;
        }
    }
}

impl ManageModel {
    pub(super) fn system(&self, state: &State) -> ManageSystem {
        state.host.map_or(ManageSystem::Linux, |h| self.inner.monitor.agent_details(h).0)
    }

    pub(super) fn linux(&self, state: &State) -> bool {
        self.system(state) == ManageSystem::Linux
    }

    pub(super) fn section(&self, state: &State) -> ManageSection {
        state.page.section(self.system(state))
    }

    pub(super) fn valid(&self, s: &State) -> bool {
        self.bound.is_none_or(|(access, ticket, scope)| {
            (match scope {
                Scope::Connection => true,
                _ => s.page.reads[scope as usize] == ticket,
            }) && s.host == Some(access.host)
                && s.epoch == access.epoch
                && s.line == Some(access.line)
                && self.inner.core.unlocked() == Some(access.generation)
                && s.status(self.inner.monitor.management(access.host)) == ManageStatus::Available
        })
    }

    pub(super) fn same(&self) -> Self {
        Self {
            inner: self.inner.clone(),
            bound: self.bound,
        }
    }
    pub(super) fn id(&self) -> u64 {
        self.bound.map_or(0, |b| b.1)
    }
    pub(super) fn begin(&self, scope: Scope) -> Option<Self> {
        let a = self.access().ok()?;
        let mut s = self.inner.state.lock().unwrap();
        if !self.valid(&s) || s.epoch != a.epoch || s.line != Some(a.line) {
            return None;
        }
        Some(Self {
            inner: self.inner.clone(),
            bound: Some((a, s.page.begin(scope), scope)),
        })
    }
    pub(super) fn access(&self) -> Result<Access, ManageFailure> {
        if let Some((a, ..)) = self.bound {
            if self.valid(&self.inner.state.lock().unwrap()) {
                Ok(a)
            } else {
                Err(ManageFailure::unavailable())
            }
        } else {
            self.inner.access()
        }
    }

    pub(super) fn inspect<T>(&self, f: impl FnOnce(&State) -> T) -> Option<T> {
        let state = self.inner.state.lock().unwrap();
        self.valid(&state).then(|| f(&state))
    }

    pub(super) fn visible<T: Default>(&self, read: impl FnOnce(&State) -> T) -> T {
        self.inner.core.snapshot(
            || {
                let s = self.inner.state.lock().unwrap();
                if s.host.is_some_and(|h| s.status(self.inner.monitor.management(h)) == ManageStatus::Available) {
                    read(&s)
                } else {
                    T::default()
                }
            },
            |v| *v = T::default(),
        )
    }

    pub(super) fn change(&self, apply: impl FnOnce(&mut State) -> bool) {
        let mut s = self.inner.state.lock().unwrap();
        if !self.valid(&s) {
            return;
        }
        let before = self.bound.filter(|b| b.2.stats()).map(|_| s.page.stats.pane.clone());
        if apply(&mut s) | s.page.stats_changed(before) {
            drop(s);
            self.inner.core.notify(ModelId::Manage);
        }
    }

    pub(super) fn read<F: Future<Output = ()> + Send + 'static>(
        &self,
        scope: Scope,
        begin: impl FnOnce(&mut State) -> Option<bool>,
        run: impl FnOnce(Self) -> F,
    ) -> Arc<ManageWork> {
        let task = (|| {
            let a = self.access().ok()?;
            let mut s = self.inner.state.lock().unwrap();
            if !self.valid(&s) || s.epoch != a.epoch || s.line != Some(a.line) {
                return None;
            }
            let before = scope.stats().then(|| s.page.stats.pane.clone());
            let notify = begin(&mut s)? | s.page.stats_changed(before);
            let ticket = s.page.begin(scope);
            let m = Self {
                inner: self.inner.clone(),
                bound: Some((a, ticket, scope)),
            };
            drop(s);
            let task = self.inner.core.spawn(run(m));
            if notify {
                self.inner.core.notify(ModelId::Manage);
            }
            Some(task)
        })();
        Arc::new(ManageWork {
            ticket: None,
            rejected: None,
            task: Mutex::new(task),
        })
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl ManageModel {
    pub fn select_section(&self, section: ManageSection) {
        self.change(|s| {
            s.goal.take_if(|(_, goal)| goal.section() != section);
            let system = self.system(s);
            if section == s.page.section(system) || !system.sections().contains(&section) {
                return false;
            }
            s.leave_section();
            s.page.section = section;
            true
        });
    }
    pub fn set_files_mode(&self, on: bool) {
        self.change(|s| {
            if !self.linux(s) || s.page.files == on {
                return false;
            }
            s.leave_section();
            s.page.files = on;
            if on {
                s.drop_question();
            }
            true
        });
    }
    pub fn dismiss_issue(&self) {
        self.change(|s| s.page.issue.take().is_some());
    }
}

#[cfg(any(test, feature = "mock"))]
#[cfg_attr(feature = "uniffi", uniffi::export)]
impl ManageModel {
    /// No write runs and the page has finished loading.
    pub fn settled(&self) -> bool {
        self.visible(|s| s.work.is_empty() && s.page.loading.strong_count() == 0)
    }
}

impl ManageWork {
    pub(super) fn rejected(failure: ManageFailure) -> Arc<Self> {
        Arc::new(Self {
            rejected: Some(failure),
            ..Self::default()
        })
    }
    pub(super) fn started(id: u64, task: tokio::task::JoinHandle<()>) -> Arc<Self> {
        Arc::new(Self {
            ticket: Some(id),
            rejected: None,
            task: Mutex::new(Some(task)),
        })
    }
    pub(super) fn empty() -> Arc<Self> {
        Arc::default()
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl ManageModel {
    pub fn refresh(&self, periodic: bool) -> Arc<ManageWork> {
        use ManageSection::*;
        if periodic
            && self.inspect(|s| s.page.section == Plugins && (s.page.guard.control.verifying.is_some() || s.page.guard.control.retry_id.is_some()))
                == Some(true)
        {
            return self.read(
                Scope::Connection,
                |_| Some(false),
                |m| async move {
                    m.load_firewall().await;
                },
            );
        }
        if periodic && self.inspect(|s| !matches!(self.section(s), Services | Firewall | Security)) == Some(true) {
            return self.read(
                Scope::Connection,
                |s| (self.linux(s) && s.plugin_unfollowed()).then_some(false),
                |m| async move { m.load_plugins(false).await },
            );
        }
        let loading = Arc::new(());
        self.read(
            Scope::Page,
            |s| {
                if periodic && (self.system(s) == ManageSystem::Mac || s.page.loading.strong_count() > 0) {
                    return None;
                }
                s.page.loading = Arc::downgrade(&loading);
                if periodic {
                    return Some(false);
                }
                let log = &mut s.streams[Stream::Log as usize];
                let following = log.active();
                log.stop();
                Some(s.page.clear_error() | std::mem::take(&mut s.page.truncated) | following)
            },
            |m| {
                let loading = loading.clone();
                async move {
                    m.load_page(periodic).await;
                    drop(loading)
                }
            },
        )
    }
}

impl ManageModel {
    pub(super) fn relabel(&self) {
        let m = self.same();
        self.inner.core.spawn(async move {
            let Some(sections) = m.inspect(|s| m.system(s).sections()) else { return };
            if sections.contains(&ManageSection::Certs) {
                m.load_certs().await;
            }
            if sections.contains(&ManageSection::Sites) {
                m.load_sites(false).await;
            }
            if sections.contains(&ManageSection::Security) {
                m.load_security().await;
            }
            if sections.contains(&ManageSection::Firewall) {
                m.load_firewall().await;
            }
        });
    }
    pub(super) async fn load_page(&self, periodic: bool) {
        use ManageSection::*;
        let Some((system, section, services, cron, certs, sites, plugins, file)) = self.inspect(|s| {
            let system = self.system(s);
            let p = &s.page;
            (
                system,
                p.section(system),
                p.rows.is_empty(),
                p.cron.list.is_none(),
                s.certs.is_none(),
                s.sites.is_none(),
                (!periodic && !s.plugins_listed()) || s.plugin_unfollowed(),
                system != ManageSystem::Linux || p.files,
            )
        }) else {
            return;
        };
        if system == ManageSystem::Windows {
            return self.refresh_services().await;
        }
        let mac = system == ManageSystem::Mac;
        if !mac && !periodic {
            self.watch_jobs(section);
            let library = self.inner.state.lock().unwrap().library.clone();
            if let Some(library) = library {
                self.inner.core.spawn(async move { library.check(false).await });
            }
        }
        if !mac && (section == Services || section != Plugins && services && !periodic) {
            self.refresh_services().await;
        }
        if !periodic && (section == Cron || cron) {
            self.refresh_schedule().await;
        }
        if !periodic && !mac && section != Security {
            if section == Certs || certs {
                self.load_certs().await;
            }
            if section == Sites || sites {
                self.load_sites(section == Sites).await;
            }
        }
        if matches!(section, Security | Sites) {
            self.load_security().await;
        }
        if matches!(section, Security | Firewall) {
            self.load_firewall().await;
        }
        if section == Sites || section == Logs && file {
            self.load_files(section == Logs).await;
        } else if section == Logs {
            self.load_journal().await;
        }
        if section == Plugins {
            self.load_plugin_section().await;
        } else if !mac && plugins {
            self.load_plugins(false).await;
        }
    }
}
