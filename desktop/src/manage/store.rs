//! Mirrors RokanKit/ManageStore.swift and ManagePresentation. A watch outlives
//! minimization, but timers, follow streams and section drafts have shorter lifetimes.
//! `list` is the roving focus of the one section list on screen (sites, certificates, services or cron jobs).
use super::*;
use crate::bridge::Pulse;
use ManageSection::*;

pub struct ManageStore {
    pub model: Arc<ManageModel>,
    tunnels: Arc<rokan_app::tunnels::Tunnels>,
    pub snapshot: ManageSnapshot,
    pub generation: u64,
    pub plugins: plugins::State,
    pub(super) library: Arc<rokan_app::plugins::model::Plugins>,
    pub(super) plugin_icons: HashMap<String, gpui_kit::SharedString>,
    pub services: services::State,
    pub cron: cron::State,
    pub logs: logs::State,
    pub firewall: firewall::State,
    pub security: security::State,
    pub sites: sites::State,
    pub stats: stats::State,
    pub certs: certs::State,
    pub order: issue::State,
    pub packages: install::State,
    pub list: ui::list_nav::ListFocus,
    pub(super) local_issue: Option<ManageIssue>,
    pub(super) visible: bool,
    pub(crate) sheets_hidden: bool,
    page: bool,
    lock_epoch: u64,
    pub(super) targets: Vec<rokan_app::batch::BatchTarget>,
    pub(crate) last_host: Option<String>,
    jump: Option<(String, ManageSection)>,
    pub(super) sample_time: Option<u64>,
    pub(super) searches: HashMap<&'static str, common::PendingSearch>,
    pub(super) timers: HashMap<&'static str, gpui_kit::Task<()>>,
    #[cfg(test)]
    pub(super) synced: Vec<&'static str>,
    #[cfg(test)]
    pub(super) cleared: Vec<&'static str>,
}
pub fn new(core: Arc<rokan_app::app::App>, pulses: [Entity<Pulse>; 2], store: &Entity<Store>, cx: &mut App) -> Entity<ManageStore> {
    let model = core.manage();
    cx.new(|cx| {
        for pulse in &pulses {
            cx.observe(pulse, |m: &mut ManageStore, _, cx| m.update(cx)).detach()
        }
        cx.observe(store, |m: &mut ManageStore, root, cx| {
            let epoch = root.read(cx).lock_epoch;
            if epoch != m.lock_epoch {
                m.lock_epoch = epoch;
                m.jump = None;
                m.last_host = None;
                m.leave(cx);
            }
            let r = root.read(cx);
            let page = r.boot().screen == BootScreen::Shell && !r.boot().lock.locked && r.boot().page == AppPage::Manage;
            let visible = r.visible;
            let focused = match crate::monitor::store::focused(r) {
                Some(SessionTarget::Ssh { connection, .. }) if page => Some(connection.clone()),
                _ => None,
            };
            m.set_visible(page, visible, cx);
            if page {
                if m.section() == Plugins && m.plugins.language != rokan_app::i18n::current() {
                    m.update(cx)
                }
                let targets = root.read(cx).core().hosts().command_targets();
                let changed = targets != m.targets;
                if changed {
                    m.targets = targets;
                    cx.notify()
                }
                if changed || m.jump.is_some() || m.snapshot.connection.is_empty() {
                    m.select_target(focused, cx)
                }
            }
        })
        .detach();
        cx.on_release(|m: &mut ManageStore, _| m.model.unwatch()).detach();
        ManageStore {
            model,
            tunnels: core.tunnels(),
            library: core.plugins(),
            plugin_icons: HashMap::new(),
            list: ui::list_nav::ListFocus::new(cx),
            snapshot: Default::default(),
            generation: 0,
            plugins: Default::default(),
            services: Default::default(),
            cron: Default::default(),
            logs: Default::default(),
            firewall: Default::default(),
            security: Default::default(),
            sites: Default::default(),
            stats: Default::default(),
            certs: Default::default(),
            order: Default::default(),
            packages: Default::default(),
            local_issue: None,
            visible: false,
            sheets_hidden: false,
            page: false,
            #[allow(clippy::disallowed_methods)]
            lock_epoch: core.lock_epoch(),
            targets: Vec::new(),
            last_host: None,
            jump: None,
            sample_time: None,
            searches: HashMap::new(),
            timers: HashMap::new(),
            #[cfg(test)]
            synced: vec![],
            #[cfg(test)]
            cleared: vec![],
        }
    })
}
impl ManageStore {
    pub(super) fn account(&self) -> &str {
        self.targets.iter().find(|h| h.id == self.snapshot.connection).map_or("", |h| h.user.as_str())
    }
    pub(super) fn inspector_error(&self) -> bool {
        matches!(self.section(), Services | Cron) && self.issue().is_some_and(|i| !i.action.is_empty())
    }
    pub(crate) fn has_editor(&self) -> bool {
        self.sites.form.is_some() || self.sites.config.is_some() || self.cron.pane.editor.is_some()
    }
    pub fn refused(&self, action: ManageAction) -> bool {
        self.model.refusal(&action).is_some()
    }
    pub fn issue(&self) -> Option<&ManageIssue> {
        self.local_issue.as_ref().or(self.snapshot.issue.as_ref()).or(self.plugins.pane.issue.as_ref())
    }
    pub fn started(&mut self, _: Arc<ManageWork>, cx: &mut Context<Self>) {
        self.local_issue = None;
        self.update(cx);
        cx.notify()
    }
    pub(super) fn after<T: 'static>(
        &mut self,
        work: impl Future<Output = T> + 'static,
        cx: &mut Context<Self>,
        finish: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        let ticket = self.generation;
        cx.spawn(async move |weak, cx| {
            let result = work.await;
            let _ = weak.update(cx, |m, cx| {
                if m.generation == ticket {
                    m.update(cx);
                }
                if m.generation == ticket {
                    finish(m, result, cx);
                    cx.notify()
                }
            });
        })
        .detach()
    }
    pub fn every(&mut self, key: &'static str, period: Duration, tick: fn(&mut Self, &mut Context<Self>), cx: &mut Context<Self>) {
        if !self.visible || self.timers.contains_key(key) {
            return;
        }
        self.timers.insert(
            key,
            cx.spawn(async move |weak, cx| {
                loop {
                    cx.background_executor().timer(period).await;
                    if weak
                        .update(cx, |m, cx| {
                            if m.visible {
                                tick(m, cx)
                            }
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            }),
        );
    }
    pub fn debounce(&mut self, key: &'static str, delay: Duration, run: impl FnOnce(&mut Self, &mut Context<Self>) + 'static, cx: &mut Context<Self>) {
        if !self.visible {
            return;
        }
        self.timers.insert(
            key,
            cx.spawn(async move |weak, cx| {
                cx.background_executor().timer(delay).await;
                let _ = weak.update(cx, |m, cx| {
                    m.cancel(key);
                    if m.visible {
                        run(m, cx)
                    }
                });
            }),
        );
    }
    pub fn cancel(&mut self, key: &'static str) {
        self.timers.remove(key);
    }
    fn clear_window(&mut self) {
        self.generation += 1;
        self.local_issue = None;
        self.timers.clear();
        self.searches.clear();
        macro_rules! clear {
            ($($part:ident),*) => {
                $(
                    self.$part.clear();
                    #[cfg(test)]
                    self.cleared.push(stringify!($part));
                )*
            }
        }
        clear!(plugins, services, cron, logs, firewall, security, sites, stats, certs, order, packages);
    }
    fn leave(&mut self, cx: &mut Context<Self>) {
        self.page = false;
        self.visible = false;
        self.model.unwatch();
        self.targets.clear();
        self.clear_window();
        self.snapshot = self.model.state();
        cx.notify();
    }
    pub fn set_visible(&mut self, page: bool, window: bool, cx: &mut Context<Self>) {
        if self.page && !page {
            return self.leave(cx);
        }
        let visible = page && window;
        self.page = page;
        if self.visible == visible {
            return;
        }
        self.visible = visible;
        if visible {
            self.order_clock(cx);
            self.load(cx);
            for key in self.searches.keys().copied().collect::<Vec<_>>() {
                self.schedule_search(key, cx)
            }
        } else {
            self.timers.clear();
            self.model.set_following(false);
            self.snapshot.following = false;
        }
    }
    fn select_target(&mut self, focused: Option<String>, cx: &mut Context<Self>) {
        let targets = &self.targets;
        let connected = targets.iter().find(|h| h.connected).map(|h| h.id.clone());
        self.choose_host(&targets.iter().map(|h| h.id.clone()).collect::<Vec<_>>(), focused, connected, cx)
    }
    pub fn choose_host(&mut self, targets: &[String], focused: Option<String>, connected: Option<String>, cx: &mut Context<Self>) {
        if !self.page {
            return;
        }
        let jump = self.jump.take_if(|(id, _)| targets.contains(id));
        let host = jump
            .as_ref()
            .map(|j| &j.0)
            .or_else(|| {
                [self.last_host.as_ref(), focused.as_ref(), connected.as_ref()]
                    .into_iter()
                    .flatten()
                    .find(|id| targets.contains(id))
            })
            .cloned();
        if host.as_deref().unwrap_or_default() != self.snapshot.connection {
            if let Some(id) = host {
                self.model.watch(id.clone());
                self.last_host = Some(id)
            } else {
                self.model.unwatch()
            }
        }
        if let Some((_, section)) = jump {
            self.model.select_section(section)
        }
        self.update(cx);
    }
    pub fn jump(&mut self, host: String, section: ManageSection, cx: &mut Context<Self>) {
        self.jump = Some((host, section));
        if self.page {
            self.select_target(None, cx)
        }
    }
    pub(super) fn plugin(&self) -> Option<&PluginNav> {
        self.snapshot.plugins_nav.iter().find(|p| p.selected)
    }
    pub fn section(&self) -> ManageSection {
        self.snapshot.section
    }
    pub fn set_section(&mut self, section: ManageSection, cx: &mut Context<Self>) {
        self.model.select_section(section);
        self.update(cx)
    }
    pub fn set_files_mode(&mut self, on: bool, cx: &mut Context<Self>) {
        self.model.set_files_mode(on);
        self.update(cx);
    }
    pub fn count(&self, section: ManageSection) -> Option<u32> {
        self.snapshot.counts.iter().find(|c| c.section == section)?.count
    }
    pub fn now(&self) -> i64 {
        self.sample_time
            .unwrap_or_else(|| std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs()) as i64
    }
    pub(super) fn update(&mut self, cx: &mut Context<Self>) {
        if self.page {
            self.sync(self.model.state(), cx)
        }
    }
    pub(super) fn sync(&mut self, new: ManageSnapshot, cx: &mut Context<Self>) {
        let old = std::mem::replace(&mut self.snapshot, new);
        let n = &self.snapshot;
        let connection = old.connection != n.connection || old.connection_version != n.connection_version;
        let section = old.section != n.section || old.files_mode != n.files_mode;
        let load = connection || section || old.status != n.status || old.system != n.system;
        if connection || section || old.status == ManageStatus::Available && n.status != old.status {
            self.clear_window()
        }
        let n = &self.snapshot;
        fn empty(s: &ManageSnapshot) -> Option<(&str, &str, &str, bool)> {
            let e = s.empty.as_ref()?;
            Some((&e.title, &e.detail, &e.action, e.locked))
        }
        let mut changed = load
            || old.name != n.name
            || old.agent_version != n.agent_version
            || old.agent_error != n.agent_error
            || old.sections != n.sections
            || old.counts != n.counts
            || old.work_version != n.work_version
            || old.detail_shown != n.detail_shown
            || old.issue != n.issue
            || old.user_issue != n.user_issue
            || old.following != n.following
            || old.truncated != n.truncated
            || empty(&old) != empty(n);
        if old.plugins_nav != n.plugins_nav {
            let path = |p: &PluginNav| Some((p.id.clone(), crate::icons::plugin(p.icon.as_deref()?)));
            self.plugin_icons = n.plugins_nav.iter().filter_map(path).collect();
            changed = true
        }
        macro_rules! sync {
            ($part:ident,$condition:expr) => {
                if $condition {
                    #[cfg(test)]
                    self.synced.push(stringify!($part));
                    changed |= self.$part.sync(&self.model, &old, n, cx);
                }
            };
        }
        sync!(
            services,
            old.service_version != n.service_version || old.user_issue != n.user_issue || section && matches!(n.section, Services | Logs)
        );
        if n.section == Cron && (section || connection || old.counts != n.counts) {
            self.cron.total = self.count(Cron).unwrap_or_default()
        }
        if n.section == Cron && (section || connection || self.cron.pane.list.is_none()) {
            self.cron.account = self.account().to_owned()
        }
        sync!(
            cron,
            old.cron_version != n.cron_version || old.job_version != n.job_version || section && n.section == Cron
        );
        sync!(
            logs,
            section && n.section == Logs || old.log_version != n.log_version || old.files_mode != n.files_mode
        );
        let packages = old.package_version != n.package_version;
        sync!(packages, packages || old.sites_version != n.sites_version || section);
        sync!(sites, packages || old.site_version != n.site_version || section && n.section == Sites);
        sync!(
            certs,
            old.renewal_version != n.renewal_version
                || old.cert_version != n.cert_version
                || (section || connection) && matches!(n.section, Certs | Sites)
                || n.section == Certs && (old.order_version != n.order_version || old.work_version != n.work_version || old.sites_version != n.sites_version)
        );
        if n.section == Plugins && n.status == ManageStatus::Available {
            changed |= self.plugins.sync(&self.model, &old, n, load);
        }
        let protection = matches!(n.section, Firewall | Security | Plugins);
        let guard = old.guard_version != n.guard_version || old.firewall_version != n.firewall_version;
        sync!(firewall, guard || load && (protection || n.section == Sites));
        if n.section == Firewall {
            let busy = self.refused(ManageAction::Firewall);
            changed |= std::mem::replace(&mut self.firewall.busy, busy) != busy;
            changed |= self.firewall.list(self.tunnels.forwards(n.connection.clone()))
        }
        let security = old.security_version != n.security_version;
        let logins =
            old.login_version != n.login_version || guard && self.firewall.guard.sheet != Some(SecuritySheet::Logins) && self.security.logins.is_some();
        sync!(security, security || logins || load && matches!(n.section, Security | Sites));
        if old.order_version != n.order_version || load || old.certs_version != n.certs_version && self.order.flags.finished {
            changed |= self.order.sync(&self.model, self.certs.view.as_ref(), n)
        }
        sync!(stats, old.stats_version != n.stats_version);
        if old.stats_version != n.stats_version || old.sites_version != n.sites_version {
            self.stats.index = self.stats_row();
        }
        if security && !load && self.section() == Security {
            security::timer(self, cx)
        }
        if guard && !load && protection {
            firewall::timers(self, cx)
        }
        self.order_clock(cx);
        if load {
            self.load(cx)
        }
        if changed {
            cx.notify()
        }
    }
    fn load(&mut self, cx: &mut Context<Self>) {
        self.cancel("periodic");
        if self.visible && self.snapshot.status == ManageStatus::Available {
            self.refresh(false, cx);
            if self.section() == Cron && self.cron.draft.is_some() {
                cron_sheets::preview(self, cx)
            }
            if matches!(self.section(), Firewall | Security | Plugins) {
                firewall::timers(self, cx)
            }
            if self.section() == Security {
                security::timer(self, cx)
            }
            if self.section() == Services {
                self.every("periodic", Duration::from_secs(5), |m, cx| m.refresh(true, cx), cx)
            }
        }
    }
    pub fn refresh(&mut self, periodic: bool, cx: &mut Context<Self>) {
        if !self.visible || self.snapshot.status != ManageStatus::Available {
            return;
        }
        let work = self.model.refresh(periodic);
        if !periodic {
            self.started(work, cx)
        }
    }
}
