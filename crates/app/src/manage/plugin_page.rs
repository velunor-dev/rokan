//! A host shares one queue across all installed releases and keeps one cache per release. Only the current page read may publish results or start the
//! next query. A queued action checks its work ticket, listed release and row again after the in-flight reply.
//! The dialog holds the initial display values, never the edited inputs. An uncertain write consumes the ticket.
//! Only the terminal result of a local install can carry port choices into the firewall flow.
//! A manual port question follows the displayed rule and expires when that rule changes.
//! Table rows carry translated words, so another language gives every table a new version.

use super::*;
use crate::i18n::{current, list, t};
use crate::plugins::form::{self, PluginFieldIssue, PluginForm, PluginInput};
use crate::plugins::page::{self as display, PageInput, PluginBlock, PluginLoad, PluginPage, PluginRowBlock, QueryData};
use crate::plugins::ports::{PortState, port_name, port_state};
use crate::plugins::text::{local, name, paragraph};
use crate::plugins::{PluginText, say};
use rokan_core::collect::plugins::{InstalledPlugin, PluginActionReply, PluginArgs, PluginFault, PluginRows, PluginState, PluginTask, ScriptErrorKind};
use rokan_plugin_core::manifest::{Action, Manifest, Port, Protocol, QueryKind};
use std::collections::BTreeMap;

pub(super) struct Cache {
    sha: String,
    manifest: Arc<Manifest>,
    data: BTreeMap<String, QueryData>,
    load: BTreeMap<String, PluginLoad>,
}

impl Cache {
    pub(super) fn matches(&self, p: &InstalledPlugin) -> bool {
        p.current.as_ref().is_some_and(|r| r.sha256 == self.sha && r.version == self.manifest.version)
    }

    fn fresh(&self, id: &str) -> Option<&QueryData> {
        let l = self.load.get(id)?;
        self.data.get(id).filter(|_| l.loaded && !l.loading && l.failure.is_none())
    }

    fn valid_row(&self, a: &Action, row: Option<&str>) -> bool {
        let Some(row) = row else { return !a.row };
        a.row
            && a.on
                .as_deref()
                .and_then(|on| self.manifest.query(on).zip(self.data.get(on)))
                .is_some_and(|(q, d)| display::keys(q, d).any(|k| k == row))
    }

    fn wanted(&self, a: &Action) -> ManageAction {
        let id = self.manifest.id.clone();
        if a.long {
            ManageAction::Plugin { id }
        } else {
            ManageAction::PluginAction { id }
        }
    }

    fn order(&self) -> Vec<String> {
        let m = &self.manifest;
        let mut queries: Vec<_> = m.queries.iter().collect();
        queries.sort_by_key(|q| {
            let from = m.services.iter().chain(&m.logs).any(|s| s.from.as_ref() == Some(&q.id));
            let form = m.actions.iter().any(|a| {
                q.kind == QueryKind::Status && a.on.as_ref() == Some(&q.id) && !a.fields.is_empty()
                    || a.fields.iter().any(|f| f.options_from.as_ref() == Some(&q.id))
            });
            !(from || form)
        });
        queries.into_iter().map(|q| q.id.clone()).collect()
    }
}

impl HostPlugins {
    fn runnable(&self, id: &str) -> Option<&Cache> {
        let p = self.entry(id)?;
        self.pages
            .get(id)
            .filter(|c| c.matches(p) && matches!(p.state, PluginState::Installed | PluginState::UpdateFailed))
    }
}

impl State {
    fn cache(&self) -> Option<&Cache> {
        if self.page.section != ManageSection::Plugins {
            return None;
        }
        let h = self.host_plugins()?;
        h.runnable(h.selected.as_deref()?)
    }

    fn page_view(&self) -> Option<PluginPage> {
        let c = self.cache()?;
        let m = &c.manifest;
        let lang = current();
        Some(display::page(&PageInput {
            manifest: m,
            manager: self.manager().flatten(),
            data: &c.data,
            load: &c.load,
            services: &self.page.rows,
            system_complete: self.page.system_services_complete,
            firewall: self.page.guard.firewall.as_ref(),
            blocked: &|id| self.refusal_text(&c.wanted(m.action(id)?)),
            waiting: self.page.plugin_waiting.as_deref(),
            opening: self
                .page
                .guard
                .plugin_port
                .as_ref()
                .filter(|(id, _)| id == &m.id && self.page.guard.control.verifying.is_some())
                .map(|(_, index)| *index),
            lang: &lang,
        }))
    }

    pub(super) fn relabel_plugin_tables(&mut self) {
        for data in self.plugins.values_mut().flat_map(|h| h.pages.values_mut()).flat_map(|c| c.data.values_mut()) {
            data.version = self.page.next_ticket();
        }
    }

    pub(super) fn notice(&mut self, message: String) {
        if let Some(h) = self.host.and_then(|host| self.plugins.get_mut(&host)) {
            h.notice = Some(message);
            self.plugins_version += 1;
        }
    }

    fn action_form(&self) -> Option<(&Action, &PluginForm)> {
        let d = self.page.plugin_dialog.as_ref()?;
        let PluginDialog::Action { form } = &d.view else { return None };
        let (manifest, id) = d.action.as_ref()?;
        let c = self.cache()?;
        if !Arc::ptr_eq(&c.manifest, manifest) {
            return None;
        }
        let a = manifest.action(id)?;
        c.valid_row(a, form.row.as_deref()).then_some((a, form))
    }

    pub(super) fn check_plugin_form(&mut self) {
        if self.page.plugin_waiting.is_some() && self.cache().is_none() {
            self.page.plugin_waiting = None;
            self.notice(t("plugin-page-gone"));
        }
        if self.page.plugin_dialog.as_ref().is_some_and(|d| d.action.is_some()) && self.action_form().is_none() {
            self.page.plugin_dialog = None;
            self.page.plugin_dialog_version += 1;
            self.notice(t("plugin-page-gone"));
        }
    }

    fn offer_action(&mut self, id: &str, row: Option<&str>) -> Option<()> {
        let c = self.cache()?;
        let m = &c.manifest;
        let a = m.action(id)?;
        if self.page.plugin_dialog.is_some() || !c.valid_row(a, row) || self.refused(&c.wanted(a)) {
            return None;
        }
        if let Some(q) = a.on.as_deref().and_then(|on| m.query(on)) {
            if q.kind == QueryKind::Status && !a.fields.is_empty() {
                if !self.page.plugin_read || c.load.get(&q.id).is_some_and(|l| l.loading) {
                    self.page.plugin_waiting = Some(id.to_owned());
                    self.page.plugin_page_version += 1;
                    return Some(());
                }
                if !form::readable(q, a, c.fresh(&q.id)) {
                    return None;
                }
            } else if c.load.get(&q.id).is_some_and(|l| !l.loaded && l.failure.is_some()) {
                return None;
            }
        }
        let mut view = form::form(m, a, row, &|q| c.fresh(q), &current());
        let action = (m.clone(), id.to_owned());
        view.ticket = self.page.next_ticket();
        self.page.show_action(action, view);
        Some(())
    }

    fn accept_query(&mut self, manifest: &Arc<Manifest>, id: &str, result: Result<PluginRows, PluginText>) -> bool {
        let Some(c) = self
            .host
            .and_then(|host| self.plugins.get_mut(&host))
            .and_then(|h| h.pages.get_mut(&manifest.id))
            .filter(|c| Arc::ptr_eq(manifest, &c.manifest))
        else {
            return false;
        };
        let Some(q) = manifest.query(id) else { return false };
        let load = c.load.entry(id.into()).or_default();
        load.loading = false;
        match result {
            Ok(answer) => {
                let mut data = QueryData::new(manifest, q, answer, 0, (crate::monitor::now() / 1000) as i64);
                data.version = match c.data.get(id) {
                    Some(old) if old.rows == data.rows && old.invalid == data.invalid => old.version,
                    _ => self.page.next_ticket(),
                };
                c.data.insert(id.into(), data);
                load.loaded = true;
                load.failure = None;
            }
            Err(e) => load.failure = Some(e),
        }
        self.page.plugin_page_version += 1;
        self.check_plugin_form();
        self.check_plugin_question();
        if let Some(action) = self
            .page
            .plugin_waiting
            .take_if(|a| manifest.action(a).and_then(|a| a.on.as_deref()) == Some(id))
        {
            self.offer_action(&action, None);
        }
        true
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl ManageModel {
    pub fn plugin_page(&self) -> Option<PluginPage> {
        self.visible(State::page_view)
    }

    pub fn plugin_rows(&self, query: String, offset: u32, limit: u32) -> PluginRowBlock {
        self.visible(|s| {
            let c = s.cache()?;
            let q = c.manifest.query(&query).filter(|q| q.kind == QueryKind::Table)?;
            Some(display::table_rows(&c.manifest, q, c.data.get(&query)?, offset, limit.min(200), &current()))
        })
        .unwrap_or_default()
    }

    pub fn refresh_plugin_page(&self) -> Arc<ManageWork> {
        self.read(
            Scope::PluginPage,
            |s| {
                if s.page.section != ManageSection::Plugins {
                    return None;
                }
                let reading = s.running_plugin().is_none();
                let h = s.plugins.get_mut(&s.host?)?;
                let id = h.selected.clone()?;
                let p = h.entry(&id)?;
                if !matches!(p.state, PluginState::Installed | PluginState::UpdateFailed) {
                    return None;
                }
                if !h.pages.contains_key(&id) {
                    let r = p.current.as_ref()?;
                    let manifest = crate::plugins::list::stored(r).filter(|m| m.id == id)?;
                    h.pages.insert(
                        id.clone(),
                        Cache {
                            sha: r.sha256.clone(),
                            manifest: Arc::new(manifest),
                            data: Default::default(),
                            load: Default::default(),
                        },
                    );
                }
                s.page.plugin_read = reading;
                let c = h.pages.get_mut(&id)?;
                for q in &c.manifest.queries {
                    let load = c.load.entry(q.id.clone()).or_default();
                    load.loading = reading;
                }
                s.page.plugin_page_version += 1;
                Some(true)
            },
            |m| async move { m.read_queries().await },
        )
    }

    pub fn request_plugin_action(&self, action: String, row: Option<String>) -> Arc<ManageWork> {
        let Some(m) = self.connection() else { return ManageWork::empty() };
        let mut send = None;
        let mut refresh = false;
        m.change(|s| {
            let Some(c) = s.cache() else { return false };
            let Some(a) = c.manifest.action(&action) else { return false };
            if s.page.plugin_waiting.is_some() || s.page.plugin_dialog.is_some() || !c.valid_row(a, row.as_deref()) {
                return false;
            }
            if a.danger || !a.fields.is_empty() {
                let offered = s.offer_action(&action, row.as_deref()).is_some();
                refresh = offered && !s.page.plugin_read && s.page.plugin_waiting.is_some();
                return offered;
            }
            if let Ok(args) = form::args(a, row.as_deref(), &[], &current()) {
                send = Some((c.manifest.clone(), args));
            }
            false
        });
        if refresh {
            return m.refresh_plugin_page();
        }
        match send {
            Some((manifest, args)) => m.run_action(manifest, action, None, args),
            None => ManageWork::empty(),
        }
    }

    pub fn check_plugin_form(&self, ticket: u64, inputs: Vec<PluginInput>) -> Vec<PluginFieldIssue> {
        self.visible(|s| {
            s.action_form()
                .filter(|(_, f)| f.ticket == ticket)
                .map(|(a, _)| form::check(a, &inputs, &current()))
                .unwrap_or_default()
        })
    }

    pub fn submit_plugin_form(&self, ticket: u64, inputs: Vec<PluginInput>) -> Arc<ManageWork> {
        let Some(m) = self.connection() else { return ManageWork::empty() };
        let Some((manifest, id, args)) = m
            .inspect(|s| {
                let (a, f) = s.action_form().filter(|(_, f)| f.ticket == ticket && !f.busy)?;
                let args = form::args(a, f.row.as_deref(), &inputs, &current()).ok()?;
                Some((s.cache()?.manifest.clone(), a.id.clone(), args))
            })
            .flatten()
        else {
            return ManageWork::empty();
        };
        let work = m.run_action(manifest, id, Some(ticket), args);
        if let Some(error) = &work.rejected {
            m.change(|s| {
                let Some(PluginDialog::Action { form }) = s.page.plugin_dialog.as_mut().map(|d| &mut d.view) else {
                    return false;
                };
                if form.ticket != ticket || form.busy {
                    return false;
                }
                form.issue = Some(PluginText {
                    message: error.to_string(),
                    detail: None,
                });
                s.page.plugin_dialog_version += 1;
                true
            });
        }
        work
    }

    pub fn close_plugin_form(&self, ticket: u64) {
        if self.visible(|s| s.action_form().is_some_and(|(_, f)| f.ticket == ticket)) {
            self.close_plugin_dialog(ticket)
        }
    }
}

impl ManageModel {
    async fn read_queries(&self) {
        let Some((m, turn, queries)) = self
            .inspect(|s| {
                let c = s.cache()?;
                Some((c.manifest.clone(), s.host_plugins()?.turn.clone(), c.order()))
            })
            .flatten()
        else {
            return;
        };
        for id in queries {
            for attempt in 0..=3 {
                let guard = turn.lock().await;
                let result = {
                    if self.inspect(|s| {
                        s.running_plugin().is_none()
                            && !s.refused(&ManageAction::PluginAction { id: m.id.clone() })
                            && s.cache().is_some_and(|c| Arc::ptr_eq(&m, &c.manifest))
                    }) != Some(true)
                    {
                        return;
                    }
                    let Ok(access) = self.access() else { return };
                    self.inner
                        .exchange_about::<PluginRows>(
                            access,
                            ManageRequest::PluginQuery {
                                id: m.id.clone(),
                                query: id.clone(),
                            },
                            Some(&m),
                        )
                        .await
                };
                if matches!(result, Err((_, "manage-busy"))) && attempt < 3 {
                    drop(guard);
                    tokio::time::sleep(Duration::from_secs(1)).await;
                    continue;
                }
                let rows = result.map(|r| r.0).map_err(|(error, _)| {
                    let e = ManageIssue::from(error);
                    PluginText {
                        message: paragraph(&e.message),
                        detail: e.detail.map(|s| paragraph(&s)),
                    }
                });
                self.change(|s| s.accept_query(&m, &id, rows));
                break;
            }
        }
    }

    fn run_action(&self, manifest: Arc<Manifest>, action: String, ticket: Option<u64>, args: PluginArgs) -> Arc<ManageWork> {
        let Some((wanted, turn)) = self
            .inspect(|s| {
                let c = s.cache()?;
                Some((c.wanted(manifest.action(&action)?), s.host_plugins()?.turn.clone()))
            })
            .flatten()
        else {
            return ManageWork::empty();
        };
        self.write(
            wanted,
            String::new(),
            |s| {
                let c = s.cache()?;
                if !Arc::ptr_eq(&manifest, &c.manifest) {
                    return None;
                }
                if let Some(ticket) = ticket {
                    s.action_form().filter(|(a, f)| a.id == action && f.ticket == ticket && !f.busy)?;
                    let PluginDialog::Action { form } = &mut s.page.plugin_dialog.as_mut()?.view else {
                        return None;
                    };
                    form.busy = true;
                    form.issue = None;
                    s.page.plugin_dialog_version += 1;
                }
                s.page.plugin_read = false;
                Some(())
            },
            |model| {
                let manifest = manifest.clone();
                let action = action.clone();
                async move {
                    let guard = turn.lock().await;
                    let Ok(access) = model.access() else { return };
                    let Some(a) = manifest.action(&action) else { return };
                    let Some(valid) = model
                        .inspect(|s| {
                            s.work.iter().find(|w| w.id == model.id())?;
                            Some(
                                s.host_plugins()
                                    .and_then(|h| h.runnable(&manifest.id))
                                    .is_some_and(|c| Arc::ptr_eq(&manifest, &c.manifest) && c.valid_row(a, args.0.get("row").and_then(|v| v.as_str())))
                                    && s.running_plugin() != Some(&manifest.id),
                            )
                        })
                        .flatten()
                    else {
                        return;
                    };
                    if !valid {
                        if let Some(ticket) = ticket {
                            model.close_plugin_form(ticket)
                        }
                        drop(guard);
                        model.finish(|_| {});
                        model.refresh_plugin_page().wait().await;
                        return;
                    }
                    let title = local(&a.label, &current());
                    let target = format!("{} · {}", name(&manifest, &current()), title);
                    let request = ManageRequest::PluginAction {
                        id: manifest.id.clone(),
                        action: action.clone(),
                        args,
                    };
                    let reply = model.inner.core.backend.manage(access.host, access.line, request, None).await;
                    drop(guard);
                    let result = reply.and_then(|bytes| ManageReply::<PluginActionReply>::decode(&bytes).map_err(|_| ManageFault::Invalid));
                    let task = PluginTask::Action { action };
                    let label = plugins::label(&task);
                    let mut issue = None;
                    let mut unknown = false;
                    let mut run = None;
                    match result {
                        Ok(ManageReply::Data {
                            data: PluginActionReply::Started { run: number },
                            ..
                        }) => run = Some(number),
                        Ok(ManageReply::Data {
                            data: PluginActionReply::Done, ..
                        }) => {}
                        Ok(ManageReply::Error(
                            wire::ManageError::Timeout
                            | wire::ManageError::Plugin {
                                fault:
                                    PluginFault::Script {
                                        kind: ScriptErrorKind::Timeout,
                                        ..
                                    },
                            },
                        )) => unknown = true,
                        Err(ManageFault::Busy) | Ok(ManageReply::Error(wire::ManageError::Busy)) => {
                            model.inner.look_for_plugins(access);
                            issue = Some(action_issue(wire::ManageError::Busy, &manifest));
                        }
                        Err(_) => unknown = true,
                        Ok(ManageReply::Error(error)) => issue = Some(action_issue(error, &manifest)),
                    }
                    if let Some(run) = run {
                        if let Some(ticket) = ticket {
                            model.close_plugin_form(ticket)
                        }
                        model
                            .follow_own(Own {
                                summary: None,
                                run,
                                id: manifest.id.clone(),
                                version: manifest.version.clone(),
                                title,
                                target,
                                task,
                                removal: None,
                                ports: None,
                            })
                            .await;
                        return;
                    }
                    if unknown {
                        model.inner.record_event(access, Event::ManagementInterrupted { action: label, target }, None);
                    } else {
                        model.inner.record_result(access, label, target, issue.is_some(), None);
                    }
                    model.finish(|s| {
                        if let Some(d) = &mut s.page.plugin_dialog
                            && let PluginDialog::Action { form } = &mut d.view
                            && Some(form.ticket) == ticket
                        {
                            s.page.plugin_dialog_version += 1;
                            if let Some(error) = issue.take() {
                                form.issue = Some(error);
                                form.busy = false;
                                return;
                            }
                            s.page.plugin_dialog = None;
                        }
                        let message = if unknown {
                            t("plugin-page-unknown")
                        } else if let Some(e) = issue {
                            e.detail.unwrap_or(e.message)
                        } else {
                            say("plugin-task-done", &[("task", "action"), ("name", &title), ("version", "")], &current())
                        };
                        s.notice(message);
                    });
                    if unknown {
                        model.load_plugins(true).await;
                    }
                    model.refresh_plugin_page().wait().await;
                }
            },
        )
    }
}

fn action_issue(error: wire::ManageError, m: &Manifest) -> PluginText {
    match error {
        wire::ManageError::Failed { message }
        | wire::ManageError::Plugin {
            fault: PluginFault::Script {
                kind: ScriptErrorKind::Fail,
                message,
            },
        } => PluginText {
            message: t("plugin-view-refused"),
            detail: Some(paragraph(&message)),
        },
        wire::ManageError::Plugin { fault } => crate::plugins::errors::fault(&fault, &m.id, Some(m), &current()),
        error => PluginText {
            message: ManageFailure::agent(error).to_string(),
            detail: None,
        },
    }
}

#[derive(Clone, Debug)]
pub(super) struct Ports {
    pub sha: String,
    pub chosen: Vec<(u32, u16, Protocol)>,
}

impl Cache {
    fn fresh_port(&self, p: &Port) -> Option<u16> {
        if p.current.is_none() {
            Some(p.port)
        } else {
            display::current_port(p, |query| self.fresh(query))
        }
    }
}

impl State {
    pub(super) fn checked_plugin_port(&self, id: &str, index: u32, sha: &str, change: &GuardedChange) -> Option<()> {
        let c = self.cache().filter(|c| c.sha == sha && c.manifest.id == id)?;
        let p = c.manifest.ports.get(index as usize)?;
        let entry = self.host_plugins().filter(|h| h.issue.is_none())?.entry(id)?;
        if entry.state != PluginState::Installed
            || self.running_plugin().is_some()
            || self.page.guard.control.question.is_some()
            || c.fresh_port(p) != Some(p.port)
        {
            return None;
        }
        matches!(change,GuardedChange::Firewall{change} if self.plugin_rule(id,index).as_ref()==Some(change)).then_some(())
    }

    fn plugin_port(&self, id: &str, index: u32) -> Option<(u16, Protocol)> {
        let c = self.cache().filter(|c| c.manifest.id == id)?;
        let p = c.manifest.ports.get(index as usize)?;
        let used = display::current_port(p, |query| c.data.get(query)).unwrap_or(p.port);
        Some((used, p.protocol))
    }

    pub(super) fn plugin_rule(&self, id: &str, index: u32) -> Option<FirewallChange> {
        let (used, protocol) = self.plugin_port(id, index)?;
        let fw = self.page.guard.firewall.as_ref().filter(|fw| fw.can_edit_rules)?;
        if !matches!(port_state(fw, used, protocol).0, PortState::Closed | PortState::Unknown) {
            return None;
        }
        let protocol = match protocol {
            Protocol::Tcp => RuleProtocol::Tcp,
            Protocol::Udp => RuleProtocol::Udp,
        };
        Some(guard::allow_ports(vec![used], protocol))
    }

    pub(super) fn check_plugin_question(&mut self) {
        let g = &self.page.guard;
        let (Some((id, index)), Some(q)) = (&g.plugin_port, &g.control.question) else {
            return;
        };
        if self.plugin_rule(id, *index).as_ref() == Some(&q.change) {
            return;
        }
        let message = match self.plugin_port(id, *index) {
            None => t("plugin-dialog-changed"),
            Some((used, protocol))
                if let FirewallChange::Add { rule, .. } = &q.change
                    && let Some(old) = rule.ports.first()
                    && old.from != used =>
            {
                moved_port(old.from, used, protocol, &current())
            }
            _ => t("manage-firewall-conflict"),
        };
        self.page.guard.plugin_port = None;
        self.page.guard.edit(|g| g.question = None);
        self.notice(message);
    }

    pub(super) fn plugin_unit(&self, unit: &str, action: ServiceAction) -> Option<Service> {
        let valid = self
            .page_view()?
            .blocks
            .iter()
            .any(|b| matches!(b,PluginBlock::Services{rows,..} if rows.iter().any(|s|s.unit==unit && s.commands.contains(&action))));
        self.page
            .rows
            .iter()
            .find(|s| valid && s.scope == ManageScope::System && s.unit == unit)
            .cloned()
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl ManageModel {
    pub fn plugin_service(&self, unit: String, action: ServiceAction) -> Arc<ManageWork> {
        let Some(m) = self.connection() else { return ManageWork::empty() };
        let Some(service) = m.visible(|s| s.plugin_unit(&unit, action)) else {
            return ManageWork::empty();
        };
        m.request_service(service, action)
    }

    pub fn show_plugin_log(&self, index: u32) -> Arc<ManageWork> {
        self.change(|s| {
            let Some(page) = s.page_view() else { return false };
            let Some(title) = page.blocks.into_iter().find_map(|b| match b {
                PluginBlock::Logs { rows, .. } => rows.into_iter().find(|r| r.index == index && r.blocked.is_none()).map(|r| r.title),
                _ => None,
            }) else {
                return false;
            };
            if let Some(path) = log_name(&title) {
                s.open_log(path.into());
            } else if rokan_plugin_core::manifest::unit(&title) {
                s.open_journal(ManageScope::System, title);
            } else {
                return false;
            }
            true
        });
        ManageWork::empty()
    }

    pub fn open_plugin_port(&self, index: u32) -> Arc<ManageWork> {
        let Some(m) = self.connection() else { return ManageWork::empty() };
        m.change(|s| {
            let Some(c) = s.cache() else { return false };
            let id = c.manifest.id.clone();
            if s.refused(&ManageAction::Firewall) || s.page.guard.control.question.is_some() {
                return false;
            }
            let Some(change) = s.plugin_rule(&id, index) else { return false };
            let Some(host) = s.host else { return false };
            let ticket = s.page.next_ticket();
            let Some(fw) = s.page.guard.firewall.as_ref() else { return false };
            let q = fw.question(change, None, m.inner.hosts.name(host), ticket);
            s.page.guard.plugin_port = Some((id, index));
            s.page.guard.edit(|g| g.question = Some(q))
        });
        ManageWork::empty()
    }
}

fn moved_port(port: u16, used: u16, protocol: Protocol, lang: &str) -> String {
    say(
        "plugin-port-moved",
        &[("port", &port_name(port, protocol)), ("current", &port_name(used, protocol))],
        lang,
    )
}

impl ManageModel {
    pub(super) async fn open_chosen(&self, id: String, ports: Ports) {
        let mut notes = Vec::new();
        let lang = current();
        let mut fresh = self.load_firewall().await;
        for (i, &(index, port, protocol)) in ports.chosen.iter().enumerate() {
            let before = self
                .inspect(|s| {
                    if !fresh {
                        return None;
                    }
                    let c = s.cache().filter(|c| c.sha == ports.sha && c.manifest.id == id)?;
                    let p = c.manifest.ports.get(index as usize).filter(|p| p.port == port && p.protocol == protocol)?;
                    let fw = s.page.guard.firewall.as_ref()?;
                    Some((c.fresh_port(p), port_state(fw, port, protocol).0))
                })
                .flatten();
            if let Some((Some(used), state)) = before {
                if used != port {
                    notes.push(moved_port(port, used, protocol, &lang));
                    continue;
                }
                if matches!(state, PortState::Open | PortState::Limited) {
                    continue;
                }
                if let Some(read) = self.apply_plugin_port(&id, index, &ports.sha).await {
                    fresh = read;
                    continue;
                }
            }
            let left = ports.chosen[i..].iter().map(|&(_, p, proto)| port_name(p, proto)).collect::<Vec<_>>();
            notes.push(say("plugin-port-stopped", &[("ports", &list(&left, &lang))], &lang));
            break;
        }
        if !notes.is_empty() {
            self.change(|s| {
                s.notice(notes.join("\n"));
                true
            });
        }
    }
}
