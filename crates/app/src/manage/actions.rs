//! Approval and editor tickets identify the exact displayed request, including across
//! identical rows on different hosts. Polling preserves editors.
use super::*;
use crate::i18n::t;
use rokan_core::collect::manage::ManageError;

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ServiceQuestion {
    pub ticket: u64,
    pub service: Service,
    pub action: ServiceAction,
    pub disconnect: bool,
}

#[derive(Default, Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ServicePane {
    pub selected: Option<Service>,
    pub detail: Option<ServiceDetail>,
    pub pending: Option<ServiceQuestion>,
    pub count: u32,
    pub version: u64,
}

#[derive(Default)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ServiceBlock {
    pub version: u64,
    pub rows: Vec<Service>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum ScheduleJob {
    Cron(CronSource, CronEntry),
    Timer(ManageScope, Timer),
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CronEditor {
    pub ticket: u64,
    pub table: CronTable,
    pub entry: Option<CronEntry>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CronHistory {
    pub ticket: u64,
    pub source: CronSource,
    pub items: Vec<CronBackup>,
}

#[derive(Default, Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CronPane {
    pub list: Option<CronList>,
    pub job: Option<ScheduleJob>,
    pub editor: Option<CronEditor>,
    pub history: Option<CronHistory>,
}

impl CronList {
    fn find(&self, selected: Option<&ScheduleJob>) -> Option<ScheduleJob> {
        use ScheduleJob::*;
        if let Some(job) = selected {
            match job {
                Cron(source, e) => {
                    if let Some(row) = self
                        .groups
                        .iter()
                        .find(|g| g.source == *source)
                        .and_then(|g| g.entries.iter().find(|r| r.line == e.line))
                    {
                        return Some(Cron(source.clone(), row.clone()));
                    }
                }
                Timer(scope, t) => {
                    if let Some(row) = self
                        .timers
                        .iter()
                        .find(|g| g.scope == *scope)
                        .and_then(|g| g.timers.iter().find(|r| r.unit == t.unit))
                    {
                        return Some(Timer(*scope, row.clone()));
                    }
                }
            }
        }
        self.groups
            .iter()
            .find_map(|g| Some(Cron(g.source.clone(), g.entries.first()?.clone())))
            .or_else(|| self.timers.iter().find_map(|g| Some(Timer(g.scope, g.timers.first()?.clone()))))
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn cron_source_title(source: CronSource) -> String {
    match source {
        CronSource::User => t("ui-manage-current-user"),
        CronSource::Root => "root".into(),
        CronSource::File(name) => format!("/etc/cron.d/{name}"),
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn service_action_title(action: ServiceAction) -> String {
    t(service_key(action))
}

pub(super) fn service_key(action: ServiceAction) -> &'static str {
    match action {
        ServiceAction::Start => "manage-start",
        ServiceAction::Stop => "manage-stop",
        ServiceAction::Restart => "manage-restart",
        ServiceAction::Reload => "manage-reload",
        ServiceAction::Enable => "manage-enable",
        ServiceAction::Disable => "manage-disable",
    }
}

pub(super) fn timer_key(action: TimerAction) -> &'static str {
    match action {
        TimerAction::Enable => "manage-enable-timer",
        TimerAction::Disable => "manage-disable-timer",
        TimerAction::Run => "manage-run",
    }
}

impl Page {
    pub(super) fn localize_schedule(&mut self) -> bool {
        let lang = crate::i18n::current_tag();
        if self.locale == lang {
            return false;
        }
        let shown = !std::mem::replace(&mut self.locale, lang).is_empty();
        let Some(list) = &mut self.cron.list else {
            return shown;
        };
        let mut changed = false;
        for group in &mut list.groups {
            let title = cron_source_title(group.source.clone());
            changed |= group.source_title != title;
            group.source_title = title;
            for entry in &mut group.entries {
                let summary = entry.schedule.summary(lang);
                changed |= entry.summary != summary;
                entry.summary = summary;
            }
        }
        for group in &mut list.timers {
            for timer in &mut group.timers {
                let summary = super::schedule::calendar_summary(&timer.expression, lang);
                changed |= timer.summary != summary;
                timer.summary = summary;
            }
        }
        if changed {
            self.cron.job = list.find(self.cron.job.as_ref());
            self.cron_version += 1;
        }
        shown
    }

    pub(super) fn close_sheets(&mut self) {
        let closed = self.cron.editor.take().is_some();
        if self.cron.history.take().is_some() || closed {
            self.cron_version += 1;
        }
    }
    fn close_editor(&mut self, ticket: u64) -> bool {
        let closed = self.cron.editor.take_if(|e| e.ticket == ticket).is_some();
        self.cron_version += u64::from(closed);
        closed
    }
    fn close_history(&mut self, ticket: u64) -> bool {
        let closed = self.cron.history.take_if(|h| h.ticket == ticket).is_some();
        self.cron_version += u64::from(closed);
        closed
    }
    pub(super) fn unit(&self, name: &str) -> Option<Service> {
        let mut rows = self.rows.iter();
        rows.find(|r| r.scope == ManageScope::System && r.unit.strip_suffix(".service") == Some(name))
            .cloned()
    }
    pub(super) fn select(&mut self, row: Option<Service>) -> bool {
        let pane = &mut self.service;
        if pane.selected == row {
            return false;
        }
        if !matches!((&pane.selected, &row), (Some(a), Some(b)) if a.scope == b.scope && a.unit == b.unit) {
            pane.detail = None;
        }
        pane.selected = row;
        self.service_version += 1;
        true
    }
}

impl ManageModel {
    pub(super) async fn refresh_services(&self) {
        let Some(m) = self.begin(Scope::Services) else { return };
        let mut rows = vec![];
        let mut partial = false;
        let mut system_complete = false;
        let mut issue = None;
        let mut user = None;
        let Some(system) = m.inspect(|s| m.system(s)) else { return };
        let scopes: &[_] = match system {
            ManageSystem::Windows => &[ManageScope::System],
            _ => &[ManageScope::System, ManageScope::User],
        };
        for &scope in scopes {
            match m.services(scope).await {
                Ok(v) => {
                    if scope == ManageScope::System {
                        system_complete = !v.truncated;
                    }
                    rows.extend(v.services);
                    partial |= v.truncated;
                }
                Err(e) if scope == ManageScope::User => user = Some(ManageIssue::from(e)),
                Err(e) => issue = Some(e),
            }
        }
        let mut selected = None;
        m.change(|s| {
            let p = &mut s.page;
            let show = p.section(system) == ManageSection::Services;
            let complete = issue.is_none();
            let mut changed = p.user_issue != user;
            p.user_issue = user;
            if let Some(e) = issue.filter(|_| show) {
                changed |= p.error(e);
            }
            if p.rows != rows || p.system_services_complete != system_complete {
                p.system_services_complete = system_complete;
                p.rows = rows;
                p.service.count = p.rows.len() as u32;
                p.service.version += 1;
                p.service_version += 1;
                changed = true;
            }
            if show {
                changed |= p.truncated != partial;
                p.truncated = partial;
                let chosen = || {
                    let r = p.service.selected.as_ref()?;
                    p.rows.iter().find(|v| v.unit == r.unit && v.scope == r.scope)
                };
                selected = match &p.service_target {
                    _ if system == ManageSystem::Windows => None,
                    Some(name) => p.unit(name),
                    None => chosen().or(p.rows.first()).cloned(),
                };
                if selected.is_some() {
                    p.service_target = None;
                } else if p.service_target.is_some() && complete {
                    changed |= p.error(ManageFailure::agent(ManageError::NotFound));
                }
                changed |= p.select(selected.clone());
            }
            changed
        });
        if let Some(row) = selected {
            self.load_detail(row).await;
        }
    }

    async fn load_detail(&self, row: Service) {
        if let Some(m) = self.begin(Scope::Detail) {
            m.read_detail(row).await
        }
    }
    async fn read_detail(&self, row: Service) {
        let result = self.service_detail(row.scope, row.unit.clone()).await;
        self.change(|s| {
            let p = &mut s.page;
            if p.service.selected.as_ref() != Some(&row) {
                return false;
            }
            match result {
                Ok(detail) if p.service.detail.as_ref() != Some(&detail) => {
                    p.service.detail = Some(detail);
                    p.service_version += 1;
                    true
                }
                Ok(_) => false,
                Err(e) => p.section == ManageSection::Services && p.error(e),
            }
        });
    }

    pub(super) async fn refresh_schedule(&self) {
        let Some(m) = self.begin(Scope::Cron) else { return };
        let result = m.cron_list().await;
        m.change(|s| {
            let system = m.system(s);
            let p = &mut s.page;
            match result {
                Ok(list) if p.cron.list.as_ref() != Some(&list) => {
                    p.locale = crate::i18n::current_tag();
                    p.cron.job = list.find(p.cron.job.as_ref());
                    p.jobs = (list.groups.iter().map(|g| g.entries.len()).sum::<usize>() + list.timers.iter().map(|g| g.timers.len()).sum::<usize>()) as u32;
                    p.cron.list = Some(list);
                    p.cron_version += 1;
                    true
                }
                Ok(_) => false,
                Err(e) => p.section(system) == ManageSection::Cron && p.error(e),
            }
        });
    }

    fn control(&self, service: Service, action: ServiceAction, begin: impl FnOnce(&mut State) -> Option<()>) -> Arc<ManageWork> {
        let label = format!("{} {}", service_action_title(action), service.unit);
        let wanted = ManageAction::Service {
            scope: service.scope,
            unit: service.unit.clone(),
            action,
        };
        self.write(wanted, label.clone(), begin, |m| async move {
            let result = m.service_action(service.scope, service.unit, action).await;
            let done = result.is_ok();
            m.finish(|s| {
                if let Err(e) = result {
                    s.page.issue = Some(manage_issue(e, label));
                }
            });
            if done {
                m.refresh_services().await;
                if m.inspect(|s| s.page.section) == Some(ManageSection::Plugins) {
                    m.refresh_plugin_page().wait().await;
                }
                if m.inspect(|s| s.page.section) == Some(ManageSection::Sites) {
                    m.load_sites(false).await;
                }
            }
        })
    }

    async fn save(&self, draft: CronEditor, change: CronEdit, label: String) {
        let result = self.cron_save(draft.table, change).await;
        self.settle(label, result, ManageSection::Cron, |p| p.close_editor(draft.ticket)).await;
    }

    fn show_unit(&self, name: &str) {
        self.change(|s| {
            if !self.linux(s) {
                return false;
            }
            let changed = s.page.section != ManageSection::Services;
            if changed {
                s.leave_section();
                s.page.section = ManageSection::Services;
            }
            s.page.service_target = Some(name.into());
            let row = s.page.unit(name);
            s.page.select(row) || changed
        });
    }
}

fn cron_label(entry: Option<&CronEntry>, change: &CronEdit) -> String {
    let key = match change {
        CronEdit::Delete { .. } => "ui-manage-delete",
        CronEdit::Pause { paused: true, .. } => "ui-manage-pause",
        CronEdit::Pause { paused: false, .. } => "ui-manage-resume",
        _ => "manage-save",
    };
    let command = match change {
        CronEdit::Upsert { command, .. } => command.as_str(),
        _ => entry.map_or("", |e| e.command.as_str()),
    };
    format!("{} {command}", t(key))
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl ManageModel {
    pub fn service_state(&self) -> ServicePane {
        self.visible(|s| s.page.service.clone())
    }
    pub fn service_rows(&self, offset: u32, limit: u32) -> ServiceBlock {
        self.visible(|s| ServiceBlock {
            version: s.page.service.version,
            rows: logs::rows(&s.page.rows, offset, limit),
        })
    }
    pub fn show_nginx(&self) {
        self.show_unit("nginx")
    }
    pub fn show_firewall_service(&self, name: String) {
        self.show_unit(&name)
    }

    pub fn select_service(&self, service: Service) -> Arc<ManageWork> {
        self.read(
            Scope::Detail,
            |s| {
                if s.page.section != ManageSection::Services || self.system(s) == ManageSystem::Windows || !s.page.rows.contains(&service) {
                    return None;
                }
                s.page.service_target = None;
                Some(s.page.select(Some(service.clone())))
            },
            |m| {
                let row = service.clone();
                async move { m.read_detail(row).await }
            },
        )
    }

    pub fn request_service(&self, service: Service, action: ServiceAction) -> Arc<ManageWork> {
        if self.inspect(|s| self.system(s)) == Some(ManageSystem::Windows) {
            return ManageWork::empty();
        }
        let disconnect = disconnect_warning(service.scope, &service.unit, action);
        let plugin = self.inspect(|s| s.page.section) == Some(ManageSection::Plugins);
        if disconnect || matches!(action, ServiceAction::Stop | ServiceAction::Disable) || plugin && action == ServiceAction::Restart {
            self.change(|s| {
                let allowed = if plugin {
                    s.plugin_unit(&service.unit, action).as_ref() == Some(&service)
                } else {
                    s.page.section == ManageSection::Services
                };
                let p = &mut s.page;
                if !allowed || !p.rows.contains(&service) || p.service.pending.is_some() {
                    return false;
                }
                p.service.pending = Some(ServiceQuestion {
                    ticket: p.next_ticket(),
                    service,
                    action,
                    disconnect,
                });
                p.service_version += 1;
                true
            });
            return ManageWork::empty();
        }
        self.control(service.clone(), action, |s| {
            let site_start = s.page.section == ManageSection::Sites
                && service.scope == ManageScope::System
                && service.unit == "nginx.service"
                && action == ServiceAction::Start;
            let plugin_start = plugin && action == ServiceAction::Start && s.plugin_unit(&service.unit, action).as_ref() == Some(&service);
            let allowed = (plugin_start || site_start || s.page.section == ManageSection::Services) && s.page.service.pending.is_none();
            (allowed && s.page.rows.contains(&service)).then_some(())
        })
    }

    pub fn answer_service(&self, ticket: u64, yes: bool) -> Arc<ManageWork> {
        let Some(q) = self.visible(|s| s.page.service.pending.clone()).filter(|q| q.ticket == ticket) else {
            return ManageWork::empty();
        };
        if !yes {
            self.change(|s| {
                let left = s.page.service.pending.take_if(|q| q.ticket == ticket).is_some();
                s.page.service_version += u64::from(left);
                left
            });
            return ManageWork::empty();
        }
        self.control(q.service.clone(), q.action, |s| {
            let q = s.page.service.pending.take_if(|q| q.ticket == ticket)?;
            s.page.service_version += 1;
            if s.page.section == ManageSection::Plugins && s.plugin_unit(&q.service.unit, q.action).as_ref() != Some(&q.service) {
                s.notice(t("plugin-dialog-changed"));
                return None;
            }
            Some(())
        })
    }

    pub fn cron_state(&self) -> CronPane {
        self.visible(|s| s.page.cron.clone())
    }
    pub fn selected_job(&self) -> Option<ScheduleJob> {
        self.visible(|s| s.page.cron.job.clone())
    }
    pub fn select_job(&self, job: Option<ScheduleJob>) {
        self.change(|s| {
            let p = &mut s.page;
            if p.cron.job == job || job.is_some() && p.cron.list.as_ref().and_then(|v| v.find(job.as_ref())) != job {
                return false;
            }
            p.cron.job = job;
            p.job_version += 1;
            true
        })
    }
    pub fn edit_cron(&self, source: CronSource, entry: Option<CronEntry>, change: Option<CronEdit>) -> Arc<ManageWork> {
        let Some(change) = change else {
            return self.read(
                Scope::Editor,
                |s| (self.section(s) == ManageSection::Cron).then(|| s.page.issue.take().is_some()),
                |m| async move {
                    let result = m.cron_draft(source, entry).await;
                    m.change(|s| match result {
                        Ok((table, entry)) => {
                            s.page.cron.editor = Some(CronEditor {
                                ticket: s.page.next_ticket(),
                                table,
                                entry,
                            });
                            s.page.cron_version += 1;
                            true
                        }
                        Err(e) => s.page.error(e),
                    })
                },
            );
        };
        let label = cron_label(entry.as_ref(), &change);
        let wanted = ManageAction::Cron { source: source.clone() };
        self.write(
            wanted,
            label.clone(),
            |s| (self.section(s) == ManageSection::Cron).then_some(()),
            |m| async move {
                let result = async {
                    let (table, _) = m.cron_draft(source, entry).await?;
                    m.cron_save(table, change).await
                };
                m.settle(label, result.await, ManageSection::Cron, |_| false).await
            },
        )
    }

    pub fn close_editor(&self, ticket: u64) {
        self.change(|s| s.page.close_editor(ticket))
    }

    pub async fn preview_cron(&self, ticket: u64, expression: String) -> Result<Vec<u64>, ManageFailure> {
        let current = || self.visible(|s| s.page.cron.editor.as_ref().is_some_and(|e| e.ticket == ticket));
        let access = self.access()?;
        if !current() {
            return Err(ManageFailure::unavailable());
        }
        let result = self.preview_on(access, expression).await;
        if !current() {
            return Err(ManageFailure::unavailable());
        }
        result
    }

    pub fn save_cron(&self, ticket: u64, change: CronEdit) -> Arc<ManageWork> {
        let Some(editor) = self.visible(|s| s.page.cron.editor.clone()).filter(|e| e.ticket == ticket) else {
            return ManageWork::empty();
        };
        let wanted = ManageAction::Cron {
            source: editor.table.source.clone(),
        };
        let label = cron_label(editor.entry.as_ref(), &change);
        self.write(
            wanted,
            label.clone(),
            |s| (s.page.cron.editor.as_ref()?.ticket == ticket).then_some(()),
            |m| async move { m.save(editor, change, label).await },
        )
    }

    pub async fn last_backup(&self, source: CronSource) -> Option<u64> {
        self.cron_backups(source).await.ok()?.iter().map(|b| b.time).max()
    }

    pub fn open_history(&self, source: CronSource) -> Arc<ManageWork> {
        self.read(
            Scope::Editor,
            |s| (self.section(s) == ManageSection::Cron).then(|| s.page.issue.take().is_some()),
            move |m| async move {
                let result = m.cron_backups(source.clone()).await;
                m.change(|s| {
                    match result {
                        Ok(items) => {
                            s.page.cron.history = Some(CronHistory {
                                ticket: s.page.next_ticket(),
                                source,
                                items,
                            });
                            s.page.cron_version += 1;
                        }
                        Err(e) => {
                            s.page.error(e);
                        }
                    }
                    true
                });
            },
        )
    }

    pub fn close_history(&self, ticket: u64) {
        self.change(|s| s.page.close_history(ticket))
    }

    pub fn rollback_cron(&self, ticket: u64, backup: CronBackup) -> Arc<ManageWork> {
        let Some(source) = self.visible(|s| s.page.cron.history.as_ref().map(|h| h.source.clone())) else {
            return ManageWork::empty();
        };
        let label = format!("{} {}", t("ui-manage-restore"), cron_source_title(source.clone()));
        self.write(
            ManageAction::Cron { source: source.clone() },
            label.clone(),
            |s| {
                let h = s.page.cron.history.as_ref()?;
                (h.ticket == ticket && h.items.contains(&backup)).then_some(())
            },
            |m| {
                let id = backup.id.clone();
                async move {
                    let result = m.cron_rollback(source, id).await;
                    m.settle(label, result, ManageSection::Cron, |p| p.close_history(ticket)).await;
                }
            },
        )
    }

    pub fn run_timer(&self, scope: ManageScope, timer: Timer, action: TimerAction) -> Arc<ManageWork> {
        let label = format!("{} {}", t(timer_key(action)), timer.unit);
        let wanted = ManageAction::Timer {
            scope,
            unit: timer.unit.clone(),
        };
        self.write(
            wanted,
            label.clone(),
            |s| {
                let listed = s.page.cron.list.as_ref()?.timers.iter().any(|g| g.scope == scope && g.timers.contains(&timer));
                (listed && s.page.section == ManageSection::Cron).then_some(())
            },
            |m| {
                let unit = timer.unit.clone();
                async move {
                    let result = m.timer_action(scope, unit, action).await;
                    m.settle(label, result, ManageSection::Cron, |_| false).await;
                }
            },
        )
    }
}

impl ManageModel {
    async fn cron_draft(&self, source: CronSource, entry: Option<CronEntry>) -> Result<(CronTable, Option<CronEntry>), ManageFailure> {
        let table = self.cron_read(source).await?;
        if let Some(e) = &entry
            && !table.entries.iter().any(|r| {
                r.line == e.line && r.command == e.command && r.expression == e.expression && r.user == e.user && r.state == e.state && r.comment == e.comment
            })
        {
            return Err(ManageFailure::Conflict { message: t("manage-conflict") });
        }
        Ok((table, entry))
    }
}
