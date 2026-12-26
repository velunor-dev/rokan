//! One dialog belongs to the current page and connection. Its immutable bundle supplies the review, file reader,
//! SHA-256 and upload. A fresh list must still match the reviewed plugin before a write. Only server scripts wait,
//! using a monotonic deadline in the app. The agent separately validates the package and enforces its own rules.
//! Installation also compares the reviewed release under the job lock on the host.
//! The upload lives until its work ends, either at handoff to the numbered run or at release after a refusal,
//! failure or cancellation. Cancelling drops the sender. The transfer may finish later and still needs removal.
//! Before the initial package step completes, an empty added list gives no evidence that stopping services is safe.
//! Only offered ports from the reviewed package can pass to the numbered run.
//! A lost reply leads only to discovery. A discovered run carries no local consent for opening ports.

use super::*;
use crate::i18n::{current, list, t};
use crate::plugins::confirm::{self, Installed, PluginConfirm, PluginFiles};
use crate::plugins::list::{PluginCommand, PluginRow, PluginStatus, button, stored};
use crate::plugins::official::{Bundle, official};
use crate::plugins::task::{Phase, Task};
use crate::plugins::text::{line, local, paragraph};
use crate::plugins::{manager_name, say};
use rokan_core::collect::manage::ManageError;
use rokan_core::collect::plugins::{InstalledPlugin, PluginFault, PluginSource, PluginStarted, PluginState, PluginStep, PluginTask};
use rokan_core::collect::{AGENT_VERSION, newer};
use rokan_plugin_core::package::MAX_ARCHIVE;
use std::io::Read;
use tokio::sync::oneshot;
use tokio::time::Instant;

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum PluginDialog {
    Action {
        form: crate::plugins::form::PluginForm,
    },
    Install {
        confirm: PluginConfirm,
    },
    Uninstall {
        confirm: PluginRemoval,
    },
    Files {
        files: PluginFiles,
    },
    Refused {
        ticket: u64,
        title: String,
        message: String,
        raw: Option<String>,
        action: String,
        refresh: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PluginRemoval {
    pub ticket: u64,
    pub title: String,
    pub message: String,
    pub services: Vec<String>,
    pub packages: Vec<String>,
    pub stop_services: PluginChoice,
    pub remove_packages: PluginChoice,
    pub remove_data: PluginChoice,
    pub confirm: String,
    pub confirm_data: String,
    pub force: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PluginChoice {
    pub label: String,
    pub detail: String,
    pub shown: bool,
    pub on: bool,
}

pub(super) struct Dialog {
    pub(super) view: PluginDialog,
    pub(super) action: Option<(Arc<rokan_plugin_core::manifest::Manifest>, String)>,
    subject: Option<Subject>,
    reader: Arc<Mutex<confirm::FileReader>>,
    deadline: Option<Instant>,
}

struct Subject {
    id: String,
    title: String,
    version: String,
    task: PluginTask,
    entry: Option<InstalledPlugin>,
    bundle: Option<Arc<Bundle>>,
    ports: Option<plugin_page::Ports>,
}

impl Subject {
    fn matches(&self, s: &State) -> bool {
        s.plugins_listed() && s.host_plugins().and_then(|h| h.entry(&self.id)) == self.entry.as_ref()
    }

    fn error_title(&self) -> String {
        let task = match self.task {
            PluginTask::Update => "update",
            PluginTask::Uninstall => "uninstall",
            _ => "install",
        };
        say("plugin-dialog-failed", &[("task", task), ("name", &self.title)], &current())
    }
}

impl Dialog {
    fn ticket(&self) -> u64 {
        match &self.view {
            PluginDialog::Action { form } => form.ticket,
            PluginDialog::Install { confirm } => confirm.ticket,
            PluginDialog::Uninstall { confirm } => confirm.ticket,
            PluginDialog::Files { files } => files.ticket,
            PluginDialog::Refused { ticket, .. } => *ticket,
        }
    }
}

impl Page {
    pub(super) fn owns_upload(&self, work: u64) -> bool {
        self.plugin_upload.as_ref().is_some_and(|u| u.work == work)
    }

    pub(super) fn uploading(&self, id: &str) -> bool {
        self.plugin_upload.as_ref().is_some_and(|u| u.subject.id == id)
    }

    fn show_plugin(&mut self, view: PluginDialog, subject: Option<Subject>, deadline: Option<Instant>) {
        self.plugin_dialog = Some(Dialog {
            reader: Default::default(),
            view,
            subject,
            deadline,
            action: None,
        });
        self.plugin_dialog_version += 1;
    }

    pub(super) fn show_action(&mut self, action: (Arc<rokan_plugin_core::manifest::Manifest>, String), form: crate::plugins::form::PluginForm) {
        self.plugin_dialog = Some(Dialog {
            reader: Default::default(),
            view: PluginDialog::Action { form },
            subject: None,
            deadline: None,
            action: Some(action),
        });
        self.plugin_dialog_version += 1;
    }

    fn plugin_refusal(&mut self, title: String, message: String, raw: Option<String>, refresh: bool) {
        let ticket = self.next_ticket();
        let action = t(if refresh { "ui-hosts-refresh" } else { "ui-close" });
        self.show_plugin(
            PluginDialog::Refused {
                ticket,
                title,
                message,
                raw,
                action,
                refresh,
            },
            None,
            None,
        );
    }

    fn changed_plugin(&mut self, name: &str) {
        self.plugin_refusal(
            t("plugin-dialog-changed"),
            say("plugin-dialog-changed-detail", &[("name", name)], &current()),
            None,
            true,
        );
    }

    fn plugin_error(&mut self, title: String, error: ManageFailure) {
        let issue = ManageIssue::from(error);
        self.plugin_refusal(title, issue.message, issue.detail, false);
    }
}

impl State {
    pub(super) fn check_plugin_dialog(&mut self) {
        if let Some(subject) = self
            .page
            .plugin_dialog
            .as_ref()
            .and_then(|d| d.subject.as_ref())
            .or_else(|| self.page.plugin_upload.as_ref().filter(|u| u.cancel.is_some()).map(|u| u.subject.as_ref()))
            && !subject.matches(self)
        {
            let name = subject.title.clone();
            if let Some(upload) = &mut self.page.plugin_upload {
                upload.cancel.take();
            }
            self.page.changed_plugin(&name);
        }
    }

    pub(super) fn clear_plugin_refusals(&mut self) {
        if let Some(h) = self.host.and_then(|host| self.plugins.get_mut(&host))
            && !h.refused.is_empty()
        {
            h.refused.clear();
            self.plugins_version += 1;
        }
    }
}

fn read_file(path: &str) -> Result<Arc<Bundle>, (String, String)> {
    let read = || -> std::io::Result<Vec<u8>> {
        let path = std::path::Path::new(path);
        if !path.metadata()?.is_file() {
            return Err(std::io::Error::other("Not a regular file"));
        }
        let file = std::fs::File::open(path)?;
        if !file.metadata()?.is_file() {
            return Err(std::io::Error::other("Not a regular file"));
        }
        let mut bytes = vec![];
        file.take(MAX_ARCHIVE + 1).read_to_end(&mut bytes)?;
        Ok(bytes)
    };
    let bytes = read().map_err(|e| (t("plugin-dialog-unreadable"), e.to_string()))?;
    Bundle::read(bytes, PluginSource::File).map_err(|e| (t("plugin-error-package"), e))
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl ManageModel {
    pub fn plugin_dialog(&self) -> Option<PluginDialog> {
        self.visible(|s| {
            let dialog = s.page.plugin_dialog.as_ref()?;
            let mut view = dialog.view.clone();
            if let (PluginDialog::Install { confirm }, Some(end)) = (&mut view, dialog.deadline) {
                let left = end.saturating_duration_since(Instant::now()).as_secs_f64().ceil() as u32;
                confirm::count_down(confirm, left, &current());
            }
            Some(view)
        })
    }

    pub fn close_plugin_dialog(&self, ticket: u64) {
        self.change(|s| {
            if s.page.plugin_dialog.take_if(|d| d.ticket() == ticket).is_none() {
                return false;
            }
            s.page.plugin_dialog_version += 1;
            true
        });
    }

    pub fn plugin_file(&self, ticket: u64, index: u32, offset: u64, limit: u32) -> OutputBlock {
        self.visible(|s| {
            let d = s.page.plugin_dialog.as_ref().filter(|d| d.ticket() == ticket)?;
            Some((d.subject.as_ref()?.bundle.clone()?, d.reader.clone()))
        })
        .map_or_else(OutputBlock::default, |(b, reader)| reader.lock().unwrap().block(&b, index, offset, limit))
    }

    pub fn open_plugin_file(&self, path: String) -> Arc<ManageWork> {
        self.read(
            Scope::PluginFile,
            |s| {
                if !self.can_offer(s) {
                    return None;
                }
                s.page.reading_plugin = true;
                Some(false)
            },
            |m| async move {
                let file = std::path::Path::new(&path).file_name().map(|v| v.to_string_lossy().into_owned());
                let result = tokio::task::spawn_blocking(move || read_file(&path)).await;
                m.change(|s| {
                    s.page.reading_plugin = false;
                    true
                });
                match result {
                    Ok(Ok(bundle)) => m.offer_plugin(bundle, file, PluginCommand::Install).wait().await,
                    error => m.change(|s| {
                        let (message, raw) = match error {
                            Ok(Err((message, raw))) => (message, Some(paragraph(&raw))),
                            _ => (t("plugin-dialog-unreadable"), None),
                        };
                        s.page.plugin_refusal(t("plugin-dialog-file"), message, raw, false);
                        true
                    }),
                }
            },
        )
    }

    pub fn run_plugin_command(&self, id: String, command: PluginCommand) -> Arc<ManageWork> {
        use PluginCommand::*;
        match command {
            Refresh => return self.refresh_plugins(),
            Cancel => {
                let Some(m) = self.connection() else { return ManageWork::empty() };
                let mut run = None;
                m.change(|s| {
                    if s.page
                        .plugin_upload
                        .as_mut()
                        .filter(|u| u.subject.id == id)
                        .and_then(|u| u.cancel.take())
                        .is_some()
                    {
                        s.plugins_changed();
                        return true;
                    }
                    run = s
                        .host_plugins()
                        .filter(|h| h.selected.as_ref() == Some(&id))
                        .and_then(|h| h.running())
                        .filter(|r| r.id == id)
                        .map(|r| r.number);
                    false
                });
                if let Some(run) = run {
                    return m.cancel_plugin_run(run);
                }
            }
            Install | Update | Reinstall | Files => {
                if let Some(b) = official().iter().find(|b| b.package.manifest.id == id) {
                    return self.offer_plugin(b.clone(), None, command);
                }
            }
            Retry | Uninstall | ForceRemove => return self.stored_command(id, command),
        }
        ManageWork::empty()
    }

    pub fn answer_plugin_install(&self, ticket: u64, accept: bool, ports: Vec<u32>) -> Arc<ManageWork> {
        self.answer_plugin(ticket, accept, None, &ports)
    }

    pub fn answer_plugin_uninstall(&self, ticket: u64, accept: bool, stop_services: bool, remove_packages: bool, remove_data: bool) -> Arc<ManageWork> {
        self.answer_plugin(ticket, accept, Some((stop_services, remove_packages, remove_data)), &[])
    }
}

impl ManageModel {
    fn can_offer(&self, s: &State) -> bool {
        self.linux(s)
            && s.page.section == ManageSection::Plugins
            && s.plugins_listed()
            && s.page.plugin_dialog.is_none()
            && !s.page.reading_plugin
            && !s.work.iter().any(|w| matches!(w.action, ManageAction::Plugin { .. }))
    }

    fn answer_plugin(&self, ticket: u64, accept: bool, choices: Option<(bool, bool, bool)>, ports: &[u32]) -> Arc<ManageWork> {
        let Some(m) = self.connection() else { return ManageWork::empty() };
        let mut send = None;
        m.change(|s| {
            let Some(d) = s.page.plugin_dialog.as_ref().filter(|d| d.ticket() == ticket) else {
                return false;
            };
            let request = match (&d.view, choices) {
                (PluginDialog::Install { .. }, None) => {
                    if accept && d.deadline.is_some_and(|end| Instant::now() < end) {
                        return false;
                    }
                    None
                }
                (PluginDialog::Uninstall { confirm }, Some((stop, packages, data))) => {
                    let Some(subject) = &d.subject else { return false };
                    Some(ManageRequest::PluginUninstall {
                        id: subject.id.clone(),
                        force: confirm.force,
                        stop_services: stop && confirm.stop_services.shown,
                        remove_packages: packages && confirm.remove_packages.shown,
                        remove_data: data,
                    })
                }
                _ => return false,
            };
            let Some(d) = s.page.plugin_dialog.take() else { return false };
            s.page.plugin_dialog_version += 1;
            if accept {
                send = d.subject.map(|mut subject| {
                    if let PluginDialog::Install { confirm } = d.view
                        && let Some(b) = &subject.bundle
                    {
                        let chosen: Vec<_> = confirm
                            .ports
                            .into_iter()
                            .filter(|p| p.offered && ports.contains(&p.index))
                            .filter_map(|p| {
                                let port = b.package.manifest.ports.get(p.index as usize)?;
                                Some((p.index, port.port, port.protocol))
                            })
                            .collect();
                        if !chosen.is_empty() {
                            subject.ports = Some(plugin_page::Ports { sha: b.sha256.clone(), chosen })
                        }
                    }
                    (subject, request)
                });
            }
            true
        });
        match send {
            Some((subject, request)) => m.submit_plugin(subject, request),
            None => ManageWork::empty(),
        }
    }

    pub(super) fn offer_plugin(&self, b: Arc<Bundle>, file: Option<String>, command: PluginCommand) -> Arc<ManageWork> {
        let Ok(access) = self.access() else { return ManageWork::empty() };
        let mut direct = None;
        let mut timer = None;
        self.change(|s| {
            if !self.can_offer(s) || s.host != Some(access.host) || s.epoch != access.epoch {
                return false;
            }
            let manifest = &b.package.manifest;
            let id = &manifest.id;
            let entry = s.host_plugins().and_then(|h| h.entry(id));
            let current_release = entry.and_then(|p| p.current.as_ref());
            let lang = current();
            let manager = s.manager().flatten();
            let agent = self.inner.monitor.agent_details(access.host).1.and_then(|a| a.version);
            let agent = agent.as_deref().unwrap_or(AGENT_VERSION);
            if b.origin == PluginSource::File {
                if s.manager().is_none() {
                    s.page.plugin_refusal(t("plugin-dialog-file"), t("plugin-dialog-manager"), None, true);
                    return true;
                }
                if let Err(fault) = confirm::admit_file(&b, entry, manager, agent) {
                    s.page.plugin_error(t("plugin-dialog-file"), ManageFailure::plugin(&fault, id, Some(manifest)));
                    return true;
                }
            } else {
                let matches = current_release.is_some_and(|r| r.source == PluginSource::Official && r.sha256 == b.sha256);
                let allowed = match command {
                    PluginCommand::Files | PluginCommand::Reinstall => {
                        matches && entry.is_some_and(|p| matches!(p.state, PluginState::Installed | PluginState::UpdateFailed))
                    }
                    PluginCommand::Install => {
                        entry.is_none_or(|p| p.state == PluginState::InstallFailed && p.target.as_ref().is_some_and(|r| newer(&manifest.version, &r.version)))
                    }
                    PluginCommand::Update => entry.is_none_or(|p| {
                        matches!(p.state, PluginState::Installed | PluginState::UpdateFailed)
                            && plugins::newest(p).is_some_and(|r| newer(&manifest.version, &r.version))
                    }),
                    _ => false,
                };
                if !allowed {
                    return false;
                }
                if command != PluginCommand::Files
                    && (newer(&manifest.agent, agent)
                        || manager.is_none_or(|m| !manifest.managers().contains(&manager_name(m)))
                        || s.host_plugins().is_some_and(|h| h.refused.contains_key(id)))
                {
                    return false;
                }
            }

            let installed = current_release.map(|r| Installed {
                version: &r.version,
                sha256: &r.sha256,
                manifest: &r.manifest,
                files: &r.files,
            });
            let update = current_release.is_some_and(|r| r.version != manifest.version);
            let subject = Subject {
                id: id.clone(),
                title: crate::plugins::text::name(manifest, &lang),
                version: manifest.version.clone(),
                task: if update { PluginTask::Update } else { PluginTask::Install },
                entry: entry.cloned(),
                bundle: Some(b.clone()),
                ports: None,
            };
            if command == PluginCommand::Files {
                let files = confirm::installed_files(&b, s.page.next_ticket(), &lang);
                s.page.show_plugin(PluginDialog::Files { files }, Some(subject), None);
                return true;
            }
            let Some(manager) = manager else { return false };
            if update && command == PluginCommand::Update && b.origin == PluginSource::Official && !b.scripts() {
                direct = Some(subject);
                return false;
            }
            let host = self.inner.hosts.name(access.host);
            let mut review = confirm::review(&b, (&host, file.as_deref()), installed.as_ref(), manager, s.page.guard.firewall.as_ref(), &lang);
            let ticket = s.page.next_ticket();
            review.view.files.ticket = ticket;
            review.view.ticket = ticket;
            let deadline = review.wait.then(|| Instant::now() + Duration::from_secs(confirm::WAIT.into()));
            timer = deadline.map(|end| (ticket, end));
            s.page.show_plugin(PluginDialog::Install { confirm: review.view }, Some(subject), deadline);
            true
        });
        let m = Self {
            inner: self.inner.clone(),
            bound: Some((access, 0, Scope::Connection)),
        };
        if let Some(subject) = direct {
            return m.submit_plugin(subject, None);
        }
        if let Some((ticket, end)) = timer {
            self.inner.core.spawn(async move {
                for left in (0..confirm::WAIT).rev() {
                    tokio::time::sleep_until(end - Duration::from_secs(left.into())).await;
                    let mut open = false;
                    m.change(|s| {
                        open = s.page.plugin_dialog.as_ref().is_some_and(|d| d.ticket() == ticket);
                        s.page.plugin_dialog_version += u64::from(open);
                        open
                    });
                    if !open {
                        break;
                    }
                }
            });
        }
        ManageWork::empty()
    }

    fn stored_command(&self, id: String, command: PluginCommand) -> Arc<ManageWork> {
        let Some(m) = self.connection() else { return ManageWork::empty() };
        let mut retry = None;
        m.change(|s| {
            if !m.can_offer(s) {
                return false;
            }
            let Some(h) = s.host_plugins() else { return false };
            let Some(p) = h.entry(&id) else { return false };
            let lang = current();
            let force = command == PluginCommand::ForceRemove;
            let task = match command {
                PluginCommand::Retry => match p.state {
                    PluginState::InstallFailed => PluginTask::Install,
                    PluginState::UpdateFailed => PluginTask::Update,
                    PluginState::UninstallFailed => PluginTask::Uninstall,
                    _ => return false,
                },
                PluginCommand::ForceRemove if matches!(p.state, PluginState::UninstallFailed | PluginState::Damaged) => PluginTask::Uninstall,
                PluginCommand::Uninstall if !plugins::working(p) && p.state != PluginState::Damaged => PluginTask::Uninstall,
                _ => return false,
            };
            let release = if task == PluginTask::Uninstall {
                p.current.as_ref().or(p.target.as_ref())
            } else {
                p.target.as_ref()
            };
            let version = release.map(|r| r.version.clone()).unwrap_or_default();
            let subject = Subject {
                id: id.clone(),
                title: h.name(&id, &lang),
                version,
                task,
                entry: Some(p.clone()),
                bundle: None,
                ports: None,
            };
            if command == PluginCommand::Retry {
                retry = Some(subject);
                return false;
            }
            let Some(host) = s.host else { return false };
            let host = line(&m.inner.hosts.name(host));
            let services = HostPlugins::services(h.manifest(&id).as_ref(), s.manager().flatten());
            let mut confirm = removal(p, &subject.title, &host, services, force, &lang);
            confirm.ticket = s.page.next_ticket();
            s.page.show_plugin(PluginDialog::Uninstall { confirm }, Some(subject), None);
            true
        });
        match retry {
            Some(subject) => m.submit_plugin(subject, Some(ManageRequest::PluginRetry { id })),
            None => ManageWork::empty(),
        }
    }
}

fn removal(p: &InstalledPlugin, name: &str, host: &str, services: Vec<String>, force: bool, lang: &str) -> PluginRemoval {
    let title = say(if force { "plugin-force-title" } else { "plugin-uninstall-title" }, &[("name", name)], lang);
    let mut message = if force {
        t("plugin-force-message")
    } else {
        say("plugin-uninstall-message", &[("host", host)], lang)
    };
    if p.current.as_ref().or(p.target.as_ref()).is_some_and(|r| r.source == PluginSource::File) {
        message.push_str(&format!("\n{} · {}", say("plugin-confirm-local", &[], lang), line(&p.id)));
    }
    let packages: Vec<_> = p.added.iter().map(|name| line(name)).collect();
    let units = list(&services, lang);
    let added = list(&packages, lang);
    let stop = !force && !services.is_empty();
    let known = p.current.is_some() || !p.added.is_empty() || p.failure.as_ref().is_some_and(|f| matches!(f.step, PluginStep::Install | PluginStep::Services));
    PluginRemoval {
        ticket: 0,
        title,
        message,
        services,
        packages,
        stop_services: PluginChoice {
            shown: stop,
            on: stop && !p.adopted && known,
            label: t("plugin-uninstall-services"),
            detail: say("plugin-uninstall-services-detail", &[("units", &units)], lang),
        },
        remove_packages: PluginChoice {
            shown: !force && !p.added.is_empty(),
            on: false,
            label: t("plugin-uninstall-packages"),
            detail: say("plugin-uninstall-packages-detail", &[("packages", &added)], lang),
        },
        remove_data: PluginChoice {
            shown: true,
            on: false,
            label: t("plugin-uninstall-data"),
            detail: t("plugin-uninstall-data-detail"),
        },
        confirm: t(if force { "plugin-list-force-remove" } else { "plugin-list-uninstall" }),
        confirm_data: t(if force { "plugin-force-with-data" } else { "plugin-uninstall-with-data" }),
        force,
    }
}

pub(super) struct Uploading {
    work: u64,
    subject: Arc<Subject>,
    cancel: Option<oneshot::Sender<()>>,
}

impl PluginsPane {
    pub(super) fn install_row(&mut self, id: &str, title: &str, version: &str, update: bool, text: &str, summary: impl FnOnce() -> String) {
        if let Some(row) = self.rows.iter_mut().find(|r| r.id == id) {
            row.status = if update { PluginStatus::Updating } else { PluginStatus::Installing };
            row.status_text = text.to_owned();
            row.busy = true;
            row.tab = true;
            row.button = None;
            row.update = None;
            row.update_text = None;
            row.menu.clear();
            row.note = None;
        } else {
            self.rows.push(PluginRow {
                id: id.to_owned(),
                name: title.to_owned(),
                summary: summary(),
                icon: None,
                source: t("plugin-confirm-local"),
                version: Some(line(version)),
                status: PluginStatus::Installing,
                status_text: text.to_owned(),
                note: None,
                dot: ManageDot::Offline,
                busy: true,
                tab: true,
                headline: String::new(),
                update: None,
                update_text: None,
                button: None,
                menu: vec![],
            });
        }
    }
}

impl Uploading {
    pub(super) fn show(&self, pane: &mut PluginsPane, lang: &str) {
        let subject = &self.subject;
        let text = t("plugin-task-uploading");
        let update = subject.task == PluginTask::Update;
        pane.install_row(&subject.id, &subject.title, &subject.version, update, &text, || {
            subject.bundle.as_ref().map(|b| local(&b.package.manifest.summary, lang)).unwrap_or_default()
        });
        if pane.selected.as_ref() != Some(&subject.id) {
            return;
        }
        let mut view = Task {
            id: &subject.id,
            name: &subject.title,
            kind: &subject.task,
            version: &subject.version,
            plugin: None,
            services: &[],
            run: None,
            at: PluginStep::Prepare,
            removal: None,
            forced: false,
            phase: Phase::Running { cancelling: false },
        }
        .view(&|_| None, false, 0, lang);
        view.detail = Some(text);
        if self.cancel.is_some() {
            view.buttons.push(button(PluginCommand::Cancel, false, None, lang));
        }
        pane.view = PluginView::Task;
        pane.task = Some(view);
    }
}

impl ManageModel {
    fn submit_plugin(&self, subject: Subject, request: Option<ManageRequest>) -> Arc<ManageWork> {
        let action = ManageAction::Plugin { id: subject.id.clone() };
        let subject = Arc::new(subject);
        let (cancel, receiver) = subject.bundle.as_ref().map(|_| oneshot::channel()).unzip();
        let work = self.write_from(
            action,
            String::new(),
            |s, work| {
                if let Some(cancel) = cancel {
                    let h = s.plugins.get_mut(&s.host?)?;
                    h.select(Some(subject.id.clone()), s.plugin_output_version + 1);
                    s.page.plugin_upload = Some(Uploading {
                        work,
                        subject: subject.clone(),
                        cancel: Some(cancel),
                    });
                    s.plugins_changed();
                }
                Some(())
            },
            |m| {
                let subject = subject.clone();
                async move { m.send_plugin(&subject, request, receiver).await }
            },
        );
        if work.rejected.is_some() {
            self.change(|s| {
                s.page.plugin_refusal(t("manage-busy"), t("plugin-dialog-busy-detail"), None, false);
                true
            });
        }
        work
    }

    async fn upload_plugin(&self, access: Access, subject: &Subject, b: &Bundle, rx: oneshot::Receiver<()>) -> Option<rokan_core::ssh::Upload> {
        let inner = self.inner.clone();
        let bytes = b.bytes.clone();
        let mut sent = self
            .inner
            .core
            .spawn(async move { inner.core.backend.upload(access.host, access.line, bytes).await });
        let result = tokio::select! {
            result = &mut sent => result,
            _ = rx => {
                let inner = self.inner.clone();
                self.inner.core.spawn(async move {
                    if let Ok(Ok(upload)) = sent.await {
                        inner.core.backend.remove_upload(access.host, access.line, upload).await;
                    }
                });
                return None;
            }
        };
        if let Ok(Ok(upload)) = result {
            return Some(upload);
        }
        let host = line(&self.inner.hosts.name(access.host));
        self.change(|s| {
            if s.page.plugin_upload.as_ref().is_none_or(|u| u.cancel.is_none()) {
                return false;
            }
            let message = say("plugin-dialog-upload", &[("host", &host)], &current());
            s.page.plugin_refusal(subject.error_title(), message, None, false);
            s.plugins_changed();
            true
        });
        None
    }

    async fn send_plugin(&self, subject: &Subject, request: Option<ManageRequest>, cancel: Option<oneshot::Receiver<()>>) {
        let Ok(access) = self.access() else { return };
        let (request, upload) = match (&subject.bundle, request, cancel) {
            (Some(b), None, Some(rx)) => {
                let Some(upload) = self.upload_plugin(access, subject, b, rx).await else {
                    return;
                };
                let request = ManageRequest::PluginInstall {
                    path: upload.path.clone(),
                    sha256: b.sha256.clone(),
                    source: b.origin,
                    scripts_ok: b.scripts(),
                    expected_sha256: subject
                        .entry
                        .as_ref()
                        .and_then(|p| p.current.as_ref().or(p.target.as_ref()))
                        .map(|r| r.sha256.clone()),
                };
                (request, Some(upload))
            }
            (None, Some(request), None) => (request, None),
            _ => return,
        };
        let removal = match &request {
            ManageRequest::PluginUninstall {
                force,
                stop_services,
                remove_packages,
                remove_data,
                ..
            } => Some((
                rokan_core::collect::plugins::UninstallOptions {
                    stop_services: *stop_services,
                    remove_packages: *remove_packages,
                    remove_data: *remove_data,
                },
                *force,
            )),
            _ => None,
        };
        let fresh = self.read_plugins(false).await || self.read_plugins(false).await;
        let mut send = false;
        self.change(|s| {
            if upload.is_some() && s.page.plugin_upload.as_mut().and_then(|u| u.cancel.take()).is_none() {
                return false;
            }
            if let Some(issue) = s.host_plugins().and_then(|h| h.issue.clone()) {
                s.page.plugin_refusal(subject.error_title(), issue.message, issue.detail, true);
            } else if !fresh {
                s.page.plugin_refusal(subject.error_title(), t("manage-busy"), None, true);
            } else if !subject.matches(s) {
                s.page.changed_plugin(&subject.title);
            } else {
                send = true;
            }
            s.plugins_changed();
            true
        });
        let backend = &self.inner.core.backend;
        let reply = if send {
            Some(backend.manage(access.host, access.line, request, None).await)
        } else {
            None
        };
        if let Some(upload) = upload {
            let backend = backend.clone();
            self.inner.core.spawn(async move {
                backend.remove_upload(access.host, access.line, upload).await;
            });
        }
        let Some(reply) = reply.filter(|_| self.access().is_ok()) else { return };
        let decoded = reply.and_then(|bytes| ManageReply::<PluginStarted>::decode(&bytes).map_err(|_| ManageFault::Unavailable));
        match decoded {
            Ok(ManageReply::Data { data, .. }) => {
                let target = format!("{} {}", subject.title, line(&subject.version)).trim_end().to_owned();
                self.follow_own(Own {
                    summary: subject
                        .bundle
                        .as_ref()
                        .filter(|b| b.origin == PluginSource::File && subject.entry.is_none())
                        .map(|b| b.package.manifest.summary.clone()),
                    removal,
                    ports: subject.ports.clone(),
                    run: data.run,
                    id: subject.id.clone(),
                    title: subject.title.clone(),
                    task: subject.task.clone(),
                    version: subject.version.clone(),
                    target,
                })
                .await;
            }
            Ok(ManageReply::Error(error)) => self.refused_plugin(access, subject, error),
            Err(ManageFault::Busy) => self.refused_plugin(access, subject, ManageError::Busy),
            Err(fault) => {
                self.load_plugins(true).await;
                self.change(|s| {
                    if subject.matches(s) {
                        s.page.issue = Some(manage_issue(ManageFailure::transport(fault), t(plugins::label(&subject.task))));
                    } else if subject.bundle.is_none()
                        && let Some(h) = s.plugins.get_mut(&access.host)
                        && h.entry(&subject.id).is_some()
                    {
                        h.select(Some(subject.id.clone()), s.plugin_output_version + 1);
                    }
                    s.plugins_changed();
                    true
                });
            }
        }
    }

    fn refused_plugin(&self, access: Access, subject: &Subject, error: ManageError) {
        if error == ManageError::Busy {
            self.inner.look_for_plugins(access);
        }
        self.change(|s| {
            match error {
                ManageError::Busy => s.page.plugin_refusal(t("manage-busy"), t("plugin-dialog-busy-detail"), None, false),
                ManageError::NotFound
                | ManageError::Plugin {
                    fault: PluginFault::State { .. },
                } => s.page.changed_plugin(&subject.title),
                ManageError::Plugin { fault } => {
                    let title = if let PluginFault::Unsupported { reason } = &fault {
                        s.plugins.entry(access.host).or_default().refused.insert(subject.id.clone(), reason.clone());
                        s.plugins_version += 1;
                        say("plugin-dialog-unsupported", &[("name", &subject.title)], &current())
                    } else {
                        subject.error_title()
                    };
                    let stored = subject.entry.as_ref().and_then(plugins::newest).and_then(stored);
                    let manifest = subject.bundle.as_ref().map(|b| &b.package.manifest).or(stored.as_ref());
                    s.page.plugin_error(title, ManageFailure::plugin(&fault, &subject.id, manifest));
                }
                ManageError::Failed { message } => s
                    .page
                    .plugin_refusal(subject.error_title(), t("ui-manage-failed"), Some(paragraph(&message)), false),
                other => s.page.plugin_error(subject.error_title(), ManageFailure::agent(other)),
            }
            true
        });
    }
}
