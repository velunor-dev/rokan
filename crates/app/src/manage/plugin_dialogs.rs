//! One dialog belongs to the current page and connection. A fresh list must still match the plugin it was opened for
//! before a write.
//! Installing, updating and reinstalling belong to `Plugins`, which can do it on several hosts and without this page. What
//! stays here is about the plugin of the host: its files, its removal and going on with a task that failed.
//! Before the initial package step completes, an empty added list gives no evidence that stopping services is safe.
//! A lost reply leads only to discovery.

use super::*;
use crate::i18n::{current, list, t};
use crate::plugins::confirm::{self, PluginFiles};
use crate::plugins::list::{PluginCommand, stored};
use crate::plugins::official::Bundle;
use crate::plugins::say;
use crate::plugins::text::{line, paragraph};
use rokan_core::collect::manage::ManageError;
use rokan_core::collect::plugins::{InstalledPlugin, PluginFault, PluginRelease, PluginSource, PluginStarted, PluginState, PluginStep, PluginTask};

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum PluginDialog {
    Action {
        form: crate::plugins::form::PluginForm,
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
}

struct Subject {
    id: String,
    title: String,
    version: String,
    task: PluginTask,
    entry: Option<InstalledPlugin>,
    bundle: Option<Arc<Bundle>>,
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
            PluginDialog::Uninstall { confirm } => confirm.ticket,
            PluginDialog::Files { files } => files.ticket,
            PluginDialog::Refused { ticket, .. } => *ticket,
        }
    }
}

impl Page {
    fn show_plugin(&mut self, view: PluginDialog, subject: Option<Subject>) {
        self.plugin_dialog = Some(Dialog {
            reader: Default::default(),
            view,
            subject,
            action: None,
        });
        self.plugin_dialog_version += 1;
    }

    pub(super) fn show_action(&mut self, action: (Arc<rokan_plugin_core::manifest::Manifest>, String), form: crate::plugins::form::PluginForm) {
        self.plugin_dialog = Some(Dialog {
            reader: Default::default(),
            view: PluginDialog::Action { form },
            subject: None,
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
        if let Some(subject) = self.page.plugin_dialog.as_ref().and_then(|d| d.subject.as_ref())
            && !subject.matches(self)
        {
            let name = subject.title.clone();
            self.page.changed_plugin(&name);
        }
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl ManageModel {
    pub fn plugin_dialog(&self) -> Option<PluginDialog> {
        self.visible(|s| s.page.plugin_dialog.as_ref().map(|d| d.view.clone()))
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

    pub fn run_plugin_command(&self, id: String, command: PluginCommand) -> Arc<ManageWork> {
        use PluginCommand::*;
        match command {
            Refresh => return self.refresh_plugins(),
            Cancel => {
                let run = self.visible(|s| Some(s.host_plugins()?.running().filter(|r| r.id == id)?.number));
                if let Some(run) = run {
                    return self.cancel_plugin_run(run);
                }
            }
            Files => self.show_files(&id),
            Install | Update | Reinstall => {}
            Retry | Uninstall | ForceRemove => return self.stored_command(id, command),
        }
        ManageWork::empty()
    }

    pub fn answer_plugin_uninstall(&self, ticket: u64, accept: bool, stop_services: bool, remove_packages: bool, remove_data: bool) -> Arc<ManageWork> {
        let Some(m) = self.connection() else { return ManageWork::empty() };
        let mut send = None;
        m.change(|s| {
            let Some(d) = s
                .page
                .plugin_dialog
                .take_if(|d| d.ticket() == ticket && matches!(d.view, PluginDialog::Uninstall { .. }))
            else {
                return false;
            };
            s.page.plugin_dialog_version += 1;
            if let (true, PluginDialog::Uninstall { confirm }, Some(subject)) = (accept, d.view, d.subject) {
                let request = ManageRequest::PluginUninstall {
                    id: subject.id.clone(),
                    force: confirm.force,
                    stop_services: stop_services && confirm.stop_services.shown,
                    remove_packages: remove_packages && confirm.remove_packages.shown,
                    remove_data,
                };
                send = Some((subject, request));
            }
            true
        });
        match send {
            Some((subject, request)) => m.submit_plugin(subject, request),
            None => ManageWork::empty(),
        }
    }
}

impl ManageModel {
    fn can_offer(&self, s: &State) -> bool {
        self.linux(s)
            && s.page.section == ManageSection::Plugins
            && s.plugins_listed()
            && s.page.plugin_dialog.is_none()
            && !s.work.iter().any(|w| matches!(w.action, ManageAction::Plugin { .. }))
    }

    fn show_files(&self, id: &str) {
        self.change(|s| {
            if !self.can_offer(s) {
                return false;
            }
            let Some(b) = s.offered().into_iter().find(|b| b.package.manifest.id == id) else {
                return false;
            };
            let entry = s.host_plugins().and_then(|h| h.entry(id));
            let same = |r: &PluginRelease| r.source == PluginSource::Official && r.sha256 == b.sha256;
            let Some(entry) = entry.filter(|p| matches!(p.state, PluginState::Installed | PluginState::UpdateFailed) && p.current.as_ref().is_some_and(same))
            else {
                return false;
            };
            let m = &b.package.manifest;
            let subject = Subject {
                id: id.into(),
                title: crate::plugins::text::name(m, &current()),
                version: m.version.clone(),
                task: PluginTask::Install,
                entry: Some(entry.clone()),
                bundle: Some(b.clone()),
            };
            let files = confirm::package_files(&b, s.page.next_ticket(), "plugin-confirm-files-installed", &current());
            s.page.show_plugin(PluginDialog::Files { files }, Some(subject));
            true
        });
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
                title: h.name(&id, &s.offered(), &lang),
                version,
                task,
                entry: Some(p.clone()),
                bundle: None,
            };
            if command == PluginCommand::Retry {
                retry = Some(subject);
                return false;
            }
            let Some(host) = s.host else { return false };
            let host = line(&m.inner.hosts.name(host));
            let services = h.services(&id, s.manager().flatten());
            let mut confirm = removal(p, &subject.title, &host, services, force, &lang);
            confirm.ticket = s.page.next_ticket();
            s.page.show_plugin(PluginDialog::Uninstall { confirm }, Some(subject));
            true
        });
        match retry {
            Some(subject) => m.submit_plugin(subject, ManageRequest::PluginRetry { id }),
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

impl ManageModel {
    fn submit_plugin(&self, subject: Subject, request: ManageRequest) -> Arc<ManageWork> {
        let action = ManageAction::Plugin { id: subject.id.clone() };
        let work = self.write(action, String::new(), |_| Some(()), |m| async move { m.send_plugin(&subject, request).await });
        if work.rejected.is_some() {
            self.change(|s| {
                s.page.plugin_refusal(t("manage-busy"), t("plugin-dialog-busy-detail"), None, false);
                true
            });
        }
        work
    }

    async fn send_plugin(&self, subject: &Subject, request: ManageRequest) {
        let Ok(access) = self.access() else { return };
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
        if !send {
            return;
        }
        let reply = self.inner.core.backend.manage(access.host, access.line, request, None).await;
        if self.access().is_err() {
            return;
        }
        let decoded = reply.and_then(|bytes| ManageReply::<PluginStarted>::decode(&bytes).map_err(|_| ManageFault::Unavailable));
        match decoded {
            Ok(ManageReply::Data { data, .. }) => {
                let target = format!("{} {}", subject.title, line(&subject.version)).trim_end().to_owned();
                self.follow_own(Own {
                    removal,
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
                    } else if let Some(h) = s.plugins.get_mut(&access.host)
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
                    let title = if let PluginFault::Unsupported { .. } = &fault {
                        say("plugin-dialog-unsupported", &[("name", &subject.title)], &current())
                    } else {
                        subject.error_title()
                    };
                    let stored = subject.entry.as_ref().and_then(plugins::newest).and_then(stored);
                    s.page.plugin_error(title, ManageFailure::plugin(&fault, &subject.id, stored.as_ref()));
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
