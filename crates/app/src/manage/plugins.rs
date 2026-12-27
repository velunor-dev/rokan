//! The plugins of the host: the rows of the sidebar, the page of the selected one, and the one long task the agent runs at
//! a time, whoever started it. A plugin's page is shown while `ManageSection::Plugins` is, which needs a selected plugin:
//! once it is gone the first section is shown again.
//! The list is shared with `Plugins`, which reads those of the other hosts and tells this page (`renew_plugins`) when it
//! started or ended something here.
//! Only the stream identifies our run. Its matching Done decides the result. Idle after a restart lets the list
//! decide by task and version. A different run leaves the result unknown. A lost stream alone decides nothing.
//! Matching Done outranks replacement, which outranks an unsettled Idle. A replay cannot undo Done.
//! The list shows the current installation. Until the next successful read, Done supersedes an older working row.
//! Settlement and list changes share a read ticket. Frames and follow-up reads also belong to one subscription.
//! A run of a plugin that is not listed yet has the list read again.
//! Stored output has its own stream, replaced on selection or when its prefix changes.
//! Numbers are seconds, so another client's run could only be taken for ours if it started on a new agent within the
//! second ours did, before the list was read.
//! Other clients' runs are not polled for. They are noticed when the section opens, on a refresh and when the agent
//! answers `busy`; from then on they are followed to their end, because they refuse other work (`work.rs`).
//! Everything is kept per host. A reconnect drops the list and keeps the selection, the run and what it ended with.

use super::*;
use crate::i18n::{current, t};
use crate::plugins::errors::fault;
use crate::plugins::list::{PluginButton, PluginCommand, PluginRow, PluginStatus, button, rows, stored};
use crate::plugins::official::Bundle;
use crate::plugins::task::{Phase, PluginRunView, Task, closed};
use crate::plugins::text::{self, line, local};
use crate::plugins::{manager_name, say};
use rokan_core::collect::plugins::{
    InstalledPlugin, PluginChunk, PluginFailure, PluginFault, PluginRelease, PluginState, PluginStep, PluginTask, UninstallOptions,
};
use rokan_plugin_core::manifest::Manifest;
use std::borrow::Cow;
use std::collections::BTreeMap;

const REOPEN: Duration = Duration::from_secs(1);
const REOPENINGS: u32 = 3;

/// `Notice`: a plugin without a page, because its record is damaged or was made by a newer Rokan.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum PluginView {
    Page,
    Task,
    Notice {
        title: String,
        detail: String,
        raw: Option<String>,
        button: Option<PluginButton>,
    },
}

/// A row of the sidebar. `mark` says that there is an update or what failed. `busy`: a spinner.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PluginNav {
    pub id: String,
    pub name: String,
    pub icon: Option<String>,
    pub mark: Option<String>,
    pub busy: bool,
    pub alert: bool,
    pub selected: bool,
}

/// `task` is the one of the selected plugin, over its page or instead of it.
/// `issue`: the list could not be read, `rows` are the last known.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PluginsPane {
    pub rows: Vec<PluginRow>,
    pub selected: Option<String>,
    pub loading: bool,
    pub issue: Option<ManageIssue>,
    pub notice: Option<String>,
    pub view: Option<PluginView>,
    pub task: Option<PluginRunView>,
    pub port_note: Option<String>,
}

type Outcome = Result<(), PluginFailure>;

enum End {
    Idle,
    Replaced,
    Done(Outcome),
}

#[derive(Clone, Debug)]
pub(super) struct Own {
    pub run: u64,
    pub id: String,
    pub task: PluginTask,
    pub version: String,
    pub title: String,
    pub target: String,
    pub removal: Option<(UninstallOptions, bool)>,
}

pub(super) struct Run {
    pub(super) number: u64,
    pub(super) id: String,
    task: PluginTask,
    version: String,
    at: Option<PluginStep>,
    forced: bool,
    cancelling: bool,
    done: Option<Outcome>,
    awaiting_list: bool,
}

#[derive(Default)]
pub(super) struct HostPlugins {
    pub(super) turn: Arc<tokio::sync::Mutex<()>>,
    list: Option<Arc<Vec<InstalledPlugin>>>,
    pub(super) selected: Option<String>,
    loading: bool,
    pub(super) issue: Option<ManageIssue>,
    pub(super) run: Option<Run>,
    output: jobs::Tail,
    stream: u64,
    stored_stream: u64,
    end: Option<End>,
    lost: bool,
    pub(super) own: Option<Own>,
    ended: Option<(Own, Outcome)>,
    pub(super) notice: Option<String>,
    pub(super) pages: BTreeMap<String, plugin_page::Cache>,
}

pub(super) fn working(p: &InstalledPlugin) -> bool {
    matches!(p.state, PluginState::Installing | PluginState::Updating | PluginState::Uninstalling)
}

pub(super) fn newest(p: &InstalledPlugin) -> Option<&PluginRelease> {
    p.target.as_ref().or(p.current.as_ref())
}

pub(super) fn label(task: &PluginTask) -> &'static str {
    match task {
        PluginTask::Install => "plugin-task-label-install",
        PluginTask::Update => "plugin-task-label-update",
        PluginTask::Uninstall => "plugin-task-label-uninstall",
        PluginTask::Action { .. } => "plugin-task-label-action",
    }
}

fn outcome(own: &Own, list: &[InstalledPlugin]) -> Option<Outcome> {
    use PluginState as S;
    let p = list.iter().find(|p| p.id == own.id);
    match (&own.task, p.map(|p| p.state)) {
        (PluginTask::Uninstall, None) => Some(Ok(())),
        (PluginTask::Install | PluginTask::Update, Some(S::Installed)) => {
            let current = p.and_then(|p| p.current.as_ref());
            current.is_some_and(|r| r.version == own.version).then_some(Ok(()))
        }
        (PluginTask::Install, Some(S::InstallFailed)) | (PluginTask::Update, Some(S::UpdateFailed)) | (PluginTask::Uninstall, Some(S::UninstallFailed)) => {
            let p = p?;
            let release = match own.task {
                PluginTask::Uninstall => p.current.as_ref().or(p.target.as_ref()),
                _ => p.target.as_ref(),
            };
            release.filter(|r| r.version == own.version)?;
            p.failure.clone().map(Err)
        }
        _ => None,
    }
}

impl HostPlugins {
    pub(super) fn entry(&self, id: &str) -> Option<&InstalledPlugin> {
        self.list.as_ref()?.iter().find(|p| p.id == id)
    }

    pub(super) fn running(&self) -> Option<&Run> {
        self.run.as_ref().filter(|run| run.done.is_none())
    }

    fn visible_run(&self) -> Option<&Run> {
        self.run.as_ref().filter(|r| r.done.is_none() || r.awaiting_list)
    }

    fn pending(&self, id: &str) -> Option<&Run> {
        self.run.as_ref().filter(|r| r.id == id && r.awaiting_list)
    }

    fn followed(&self, id: &str) -> bool {
        self.run.as_ref().is_some_and(|r| {
            r.id == id
                && (r.done.is_none()
                    || r.awaiting_list
                    || self
                        .ended
                        .as_ref()
                        .is_some_and(|(own, _)| own.id == id && own.run == r.number && own.task == r.task))
        })
    }

    fn selectable(&self, id: &str) -> bool {
        self.entry(id).is_some() || self.visible_run().is_some_and(|r| r.id == id)
    }

    pub(super) fn select(&mut self, id: Option<String>, stream: u64) {
        if self.selected != id {
            self.stored_stream = stream;
            self.selected = id;
        }
    }

    fn action_without_output(&self, id: &str) -> bool {
        self.ended
            .as_ref()
            .is_some_and(|(own, _)| own.id == id && matches!(own.task, PluginTask::Action { .. }))
            && !self.followed(id)
    }

    fn stored_output(&self) -> Option<&str> {
        self.entry(self.selected.as_ref()?)?.output.as_deref()
    }

    fn busy(&self) -> Option<&str> {
        let listed = || {
            self.list
                .as_ref()?
                .iter()
                .find(|p| working(p) && self.pending(&p.id).is_none())
                .map(|p| p.id.as_str())
        };
        self.running().map(|run| run.id.as_str()).or_else(listed)
    }

    pub(super) fn services(&self, id: &str, manager: Option<Installer>) -> Vec<String> {
        let release = self.entry(id).and_then(|p| p.current.as_ref().or(p.target.as_ref()));
        let units = |r: &PluginRelease| Some(stored(r)?.units(manager_name(manager?), r.source_version.as_deref()));
        release.and_then(units).unwrap_or_default()
    }

    pub(super) fn manifest(&self, id: &str) -> Option<Manifest> {
        let p = self.entry(id)?;
        stored(p.current.as_ref().or(p.target.as_ref())?)
    }

    pub(super) fn name(&self, id: &str, offered: &[Arc<Bundle>], lang: &str) -> String {
        let official = || offered.iter().map(|b| &b.package.manifest).find(|m| m.id == id);
        let own = || self.own.as_ref().filter(|own| own.id == id && !matches!(own.task, PluginTask::Action { .. }));
        match self.manifest(id) {
            Some(m) => crate::plugins::text::name(&m, lang),
            None => official().map_or_else(
                || own().map_or_else(|| line(id), |own| own.title.clone()),
                |m| crate::plugins::text::name(m, lang),
            ),
        }
    }

    pub(super) fn reconnect(&mut self) {
        self.list = None;
        self.loading = false;
        self.issue = None;
    }

    fn start(&mut self, run: Run, stream: u64) {
        self.lost = false;
        self.output = jobs::Tail::default();
        self.stream = stream;
        self.ended.take_if(|(own, _)| own.id == run.id && own.run != run.number);
        self.run = Some(run);
    }

    pub(super) fn receive(&mut self, chunk: PluginChunk, stream: u64) -> bool {
        match chunk {
            PluginChunk::Idle => {
                self.run = None;
                if self.own.is_some() {
                    self.end.get_or_insert(End::Idle);
                }
            }
            PluginChunk::Started { run, id, version, task, .. } => {
                if self.own.as_ref().is_some_and(|own| own.run != run || own.id != id) && !matches!(self.end, Some(End::Done(_))) {
                    self.end = Some(End::Replaced);
                }
                if self.run.as_ref().is_some_and(|old| old.number == run && old.id == id && old.done.is_some()) {
                    return false;
                }
                let same = self.running().is_some_and(|old| old.number == run && old.id == id && old.cancelling);
                let run = Run {
                    number: run,
                    id: id.clone(),
                    task,
                    version,
                    at: None,
                    forced: self.own.as_ref().is_some_and(|o| o.run == run && o.id == id && o.removal.is_some_and(|r| r.1)),
                    cancelling: same,
                    done: None,
                    awaiting_list: false,
                };
                self.start(run, stream);
            }
            PluginChunk::Step { step } => {
                if let Some(run) = self.run.as_mut().filter(|r| r.done.is_none()) {
                    run.forced |= run.at.is_none() && step == PluginStep::Remove;
                    run.at = Some(step);
                }
            }
            PluginChunk::Output { text } => {
                if self.running().is_none() {
                    return false;
                }
                self.output.append(&text::output(&text));
                return true;
            }
            PluginChunk::Done { run, id, failure, .. } => {
                if let Some(old) = self.run.as_mut().filter(|old| old.number == run && old.id == id && old.done.is_none()) {
                    let result = failure.map_or(Ok(()), Err);
                    if self.own.as_ref().is_some_and(|own| own.run == run && own.id == id) {
                        self.end = Some(End::Done(result.clone()));
                    }
                    old.done = Some(result);
                    old.awaiting_list = true;
                }
            }
        }
        false
    }

    pub(super) fn listed(&mut self, list: Vec<InstalledPlugin>, next: u64) {
        let output = self
            .selected
            .as_ref()
            .and_then(|id| list.iter().find(|p| p.id == *id))
            .and_then(|p| p.output.as_deref());
        let kept = match (self.stored_output(), output) {
            (Some(old), Some(new)) => new.starts_with(old),
            (old, new) => old.is_none() && new.is_none(),
        };
        if !kept {
            self.stored_stream = next;
        }
        self.pages.retain(|id, cache| list.iter().any(|p| p.id == *id && cache.matches(p)));
        self.list = Some(Arc::new(list));
        self.issue = None;
        if let Some(run) = &mut self.run {
            run.awaiting_list = false;
        }
        let stands = |own: &Own| match (&own.task, self.entry(&own.id)) {
            (PluginTask::Action { .. }, Some(p)) => matches!(p.state, PluginState::Installed | PluginState::UpdateFailed),
            (_, Some(p)) => p.state == PluginState::Installed && p.current.as_ref().is_some_and(|r| r.version == own.version),
            _ => false,
        };
        if self.ended.as_ref().is_some_and(|(own, _)| !stands(own)) {
            self.ended = None;
        }
    }

    pub(super) fn settle(&mut self) -> Option<(Own, Option<bool>)> {
        let result = match self.end.as_ref()? {
            End::Idle => outcome(self.own.as_ref()?, self.list.as_ref().filter(|_| self.issue.is_none())?),
            End::Replaced => None,
            End::Done(result) => Some(result.clone()),
        };
        let own = self.own.take()?;
        self.end = None;
        let failed = result.as_ref().map(Result::is_err);
        if let Some(result) = result {
            let action = matches!(own.task, PluginTask::Action { .. });
            let gone = own.task == PluginTask::Uninstall && result.is_ok();
            if action
                || (result.is_ok() && !gone && self.issue.is_some())
                || (result.is_ok()
                    && self
                        .entry(&own.id)
                        .is_some_and(|p| p.state == PluginState::Installed && p.current.as_ref().is_some_and(|r| r.version == own.version)))
            {
                self.ended = Some((own.clone(), result));
            }
        }
        Some((own, failed))
    }
}

impl State {
    fn plugin_job(&self) -> bool {
        self.streams[Stream::Plugin as usize]
            .job
            .as_ref()
            .is_some_and(|job| job.id() == tokio::task::id())
    }

    pub(super) fn plugin_unfollowed(&self) -> bool {
        !self.streams[Stream::Plugin as usize].active() && self.host_plugins().is_some_and(|h| h.busy().is_some() || h.own.is_some())
    }

    pub(super) fn host_plugins(&self) -> Option<&HostPlugins> {
        self.plugins.get(&self.host?)
    }

    pub(super) fn plugins_listed(&self) -> bool {
        self.host_plugins().is_some_and(|h| h.list.is_some())
    }

    pub(super) fn running_plugin(&self) -> Option<&str> {
        self.host_plugins()?.busy()
    }

    pub(super) fn offered(&self) -> Vec<Arc<Bundle>> {
        self.library.as_ref().map(|library| library.offered()).unwrap_or_default()
    }

    pub(super) fn plugin_reason(&self) -> Option<Text> {
        let h = self.host_plugins()?;
        let name = h.name(h.busy()?, &self.offered(), &current());
        Some(Text::new("plugin-task-busy").arg("name", crate::i18n::Arg::Str(name)))
    }

    pub(super) fn plugins_changed(&mut self) {
        self.plugins_version += 1;
        self.plugin_output_version += 1;
        if let Some(h) = self.host.and_then(|host| self.plugins.get_mut(&host))
            && h.list.is_some()
            && h.selected.as_deref().is_some_and(|id| !h.selectable(id))
        {
            h.select(None, self.plugin_output_version);
        }
        self.need_plugin();
    }

    pub(super) fn need_plugin(&mut self) {
        if self.page.section == ManageSection::Plugins && self.host_plugins().is_none_or(|h| h.selected.is_none()) {
            self.leave_section();
            self.page.section = ManageSection::default();
        }
    }

    pub(super) fn open_plugin(&mut self, id: String) {
        let Some(host) = self.host else { return };
        self.plugins.entry(host).or_default().select(Some(id), self.plugin_output_version + 1);
        if self.page.section != ManageSection::Plugins {
            self.leave_section();
            self.page.section = ManageSection::Plugins;
        }
        self.plugins_changed();
    }

    pub(super) fn plugins_nav(&self, name: &str) -> Vec<PluginNav> {
        let open = self.page.section == ManageSection::Plugins;
        let selected = self.host_plugins().and_then(|h| h.selected.as_ref()).filter(|_| open);
        let nav = |row: PluginRow| PluginNav {
            selected: selected == Some(&row.id),
            alert: row.dot == ManageDot::Alert,
            mark: match row.status {
                PluginStatus::UpdateAvailable => Some(t("plugin-list-update")),
                _ => (row.dot == ManageDot::Alert).then_some(row.status_text),
            },
            busy: row.busy,
            id: row.id,
            name: row.name,
            icon: row.icon,
        };
        self.plugin_rows(name).into_iter().map(nav).collect()
    }

    fn plugin_rows(&self, name: &str) -> Vec<PluginRow> {
        let Some((h, listed)) = self.host_plugins().and_then(|h| Some((h, h.list.as_ref()?))) else {
            return vec![];
        };
        let mut list = Cow::Borrowed(listed.as_slice());
        if let Some(run) = h.running()
            && let Some(at) = listed.iter().position(|p| p.id == run.id && working(p))
        {
            list.to_mut()[at].step = run.at.or(listed[at].step);
        }
        let mut rows = rows(name, &list, &self.offered(), &|id, command| self.plugin_blocked(id, command), &current());
        for row in rows.iter_mut().filter(|r| r.busy && h.pending(&r.id).is_some()) {
            row.busy = false;
            row.status = PluginStatus::Checking;
            row.status_text = t("plugin-list-checking");
        }
        rows
    }

    pub(super) fn plugin_output(&self) -> Option<(u64, u64, Cow<'_, [u8]>, bool)> {
        let h = self.host_plugins()?;
        let id = h.selected.as_ref()?;
        if h.followed(id) {
            let (version, first, bytes, truncated) = h.output.block(self.plugin_output_version);
            return Some((version, first, bytes.into(), truncated));
        }
        if h.action_without_output(id) {
            return None;
        }
        let output = text::output(h.entry(id)?.output.as_ref()?);
        Some((self.plugin_output_version, 0, output.into_bytes().into(), false))
    }

    pub(super) fn manager(&self) -> Option<Option<Installer>> {
        self.page.guard.firewall.as_ref().map(|fw| fw.installer)
    }

    fn plugin_blocked(&self, id: &str, command: PluginCommand) -> Option<String> {
        match command {
            PluginCommand::Files | PluginCommand::Cancel | PluginCommand::Refresh => None,
            _ => self.refusal_text(&ManageAction::Plugin { id: id.into() }),
        }
    }

    fn plugin_task(&self, h: &HostPlugins, id: &str, lang: &str) -> Option<PluginRunView> {
        let p = h.entry(id);
        let name = h.name(id, &self.offered(), lang);
        let services = h.services(id, self.manager().flatten());
        let version = p.and_then(newest).map(|r| r.version.as_str()).unwrap_or_default();
        let task = |kind, at, phase| Task {
            id,
            name: &name,
            kind,
            version,
            plugin: p,
            removal: None,
            services: &services,
            run: None,
            at,
            forced: false,
            phase,
        };
        let kind = match p.map(|p| p.state) {
            Some(PluginState::Updating | PluginState::UpdateFailed) => PluginTask::Update,
            Some(PluginState::Uninstalling | PluginState::UninstallFailed) => PluginTask::Uninstall,
            _ => PluginTask::Install,
        };
        let title;
        let task = if let Some(run) = h.visible_run().filter(|run| run.id == id) {
            title = match &run.task {
                PluginTask::Action { action } => {
                    let label = h.manifest(id).and_then(|m| Some(local(&m.action(action)?.label, lang)));
                    label.unwrap_or_else(|| line(action))
                }
                _ => name.clone(),
            };
            let phase = if let Some(result) = &run.done {
                result.as_ref().map_or_else(Phase::Failed, |()| Phase::Done)
            } else if h.lost {
                Phase::Lost
            } else {
                Phase::Running { cancelling: run.cancelling }
            };
            Task {
                name: &title,
                version: &run.version,
                run: Some(run.number),
                removal: p.filter(|p| p.state == PluginState::Uninstalling).and_then(|p| p.uninstall).or_else(|| {
                    h.own
                        .as_ref()
                        .filter(|o| o.run == run.number && o.id == run.id)
                        .and_then(|o| o.removal.map(|r| r.0))
                }),
                forced: run.forced,
                ..task(
                    &run.task,
                    run.done
                        .as_ref()
                        .and_then(|r| r.as_ref().err())
                        .map(|f| f.step)
                        .or(run.at)
                        .unwrap_or(PluginStep::Prepare),
                    phase,
                )
            }
        } else if let Some(p) = p.filter(|p| working(p)) {
            task(
                &kind,
                p.step.unwrap_or(PluginStep::Prepare),
                if h.lost { Phase::Lost } else { Phase::Running { cancelling: false } },
            )
        } else if let Some((own, outcome)) = h.ended.as_ref().filter(|(own, _)| own.id == id) {
            let phase = outcome.as_ref().map_or_else(Phase::Failed, |()| Phase::Done);
            Task {
                name: &own.title,
                version: &own.version,
                run: Some(own.run),
                ..task(&own.task, PluginStep::Action, phase)
            }
        } else {
            let failure = p.and_then(|p| p.failure.as_ref())?;
            task(&kind, failure.step, Phase::Failed(failure))
        };
        let followed = h.followed(id);
        let has_output = if followed {
            !h.output.text.is_empty()
        } else {
            !h.action_without_output(id) && p.and_then(|p| p.output.as_ref()).is_some_and(|text| !text.is_empty())
        };
        let stream = if followed { h.stream } else { h.stored_stream };
        let mut view = task.view(&|command| self.plugin_blocked(id, command), has_output, stream, lang);
        if h.pending(id).is_some() {
            view.dismissable = false;
            view.buttons = vec![button(PluginCommand::Refresh, false, None, lang)];
        }
        Some(view)
    }

    fn plugin_view(&self, h: &HostPlugins, id: &str, lang: &str) -> PluginView {
        let running = h.running().filter(|run| run.id == id).map(|run| &run.task);
        match (running, h.entry(id)) {
            (Some(PluginTask::Action { .. }), _) => PluginView::Page,
            (Some(_), _) | (None, None) => PluginView::Task,
            (None, Some(p)) => {
                let damaged = p.state == PluginState::Damaged;
                if !damaged && (working(p) || matches!(p.state, PluginState::InstallFailed | PluginState::UninstallFailed)) {
                    return PluginView::Task;
                }
                if !damaged && p.current.as_ref().and_then(stored).is_some() {
                    return PluginView::Page;
                }
                let name = h.name(id, &self.offered(), lang);
                let text = |key| say(key, &[("name", &name)], lang);
                let (title, detail, command) = if damaged {
                    ("plugin-notice-damaged", "plugin-notice-damaged-detail", PluginCommand::ForceRemove)
                } else {
                    ("plugin-notice-newer", "plugin-notice-newer-detail", PluginCommand::Uninstall)
                };
                PluginView::Notice {
                    title: text(title),
                    detail: text(detail),
                    raw: p.output.as_ref().filter(|_| damaged).map(|text| text::output(text)),
                    button: Some(button(command, true, self.plugin_blocked(id, command), lang)),
                }
            }
        }
    }
}

impl ManageFailure {
    pub(super) fn plugin(f: &PluginFault, id: &str, m: Option<&Manifest>) -> Self {
        let text = fault(f, id, m, &current());
        match text.detail {
            Some(detail) => Self::Diagnostic {
                message: text.message,
                detail,
                kind: DiagnosticKind::Other,
            },
            None => Self::Failed { message: text.message },
        }
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl ManageModel {
    pub fn plugins_state(&self) -> PluginsPane {
        self.visible(|s| {
            let Some(host) = s.host.filter(|_| self.linux(s)) else {
                return PluginsPane::default();
            };
            let lang = current();
            let empty = HostPlugins::default();
            let h = s.plugins.get(&host).unwrap_or(&empty);
            let selected = h.selected.clone().filter(|_| s.page.section == ManageSection::Plugins);
            let guard = &s.page.guard;
            PluginsPane {
                rows: s.plugin_rows(&self.inner.hosts.name(host)),
                loading: h.loading,
                issue: h.issue.clone(),
                notice: h.notice.clone(),
                view: selected.as_ref().map(|id| s.plugin_view(h, id, &lang)),
                task: selected.as_ref().and_then(|id| s.plugin_task(h, id, &lang)),
                port_note: (guard.plugin_port.is_some() && (guard.control.verifying.is_some() || guard.control.retry_id.is_some()))
                    .then(|| t("plugin-port-note")),
                selected,
            }
        })
    }

    /// Shows the page of a plugin. Without one, the first section is shown again.
    pub fn select_plugin(&self, id: Option<String>) -> Arc<ManageWork> {
        let Some(m) = self.connection() else { return ManageWork::empty() };
        let mut entered = None;
        m.change(|s| {
            let open = s.page.section == ManageSection::Plugins;
            let Some(h) = s.host_plugins() else { return false };
            if open && h.selected == id || id.as_ref().is_some_and(|id| !h.selectable(id)) || !open && id.is_none() {
                return false;
            }
            entered = Some(!open || id.is_none());
            s.goal = None;
            if s.page.guard.plugin_port.is_some() {
                s.page.guard.clear();
            }
            s.page.begin(Scope::PluginPage);
            s.page.plugin_read = false;
            s.page.plugin_waiting = None;
            match id {
                Some(id) => {
                    s.open_plugin(id);
                    s.show_plugin_page();
                }
                None => {
                    if let Some(h) = s.host.and_then(|host| s.plugins.get_mut(&host)) {
                        h.select(None, 0);
                    }
                    s.plugins_changed();
                }
            }
            s.check_plugin_form();
            true
        });
        match entered {
            Some(true) => m.refresh(false),
            Some(false) => m.refresh_plugin_page(),
            None => ManageWork::empty(),
        }
    }

    pub fn refresh_plugins(&self) -> Arc<ManageWork> {
        self.read(
            Scope::Connection,
            |s| self.linux(s).then_some(false),
            |m| async move { m.load_plugin_section().await },
        )
    }

    pub fn cancel_plugin_run(&self, run: u64) -> Arc<ManageWork> {
        self.read(
            Scope::Connection,
            |s| {
                let h = s.plugins.get_mut(&s.host?)?;
                let wanted = h.run.as_mut().filter(|r| r.number == run && r.done.is_none() && !r.cancelling && !h.lost)?;
                if wanted.at.is_some_and(|at| closed(at, "en").is_some()) {
                    return None;
                }
                wanted.cancelling = true;
                s.plugins_changed();
                Some(true)
            },
            move |m| async move {
                let Ok(access) = m.access() else { return };
                let Err((error, key)) = m.inner.exchange::<()>(access, ManageRequest::PluginCancel { run }).await else {
                    return;
                };
                let ended = key == "manage-not-found";
                m.change(|s| {
                    if let Some(run) = s.host.and_then(|h| s.plugins.get_mut(&h)?.run.as_mut()).filter(|r| r.number == run) {
                        run.cancelling = false;
                    }
                    if !ended {
                        s.page.issue = Some(manage_issue(error, t("plugin-task-cancel")));
                    }
                    s.plugins_changed();
                    true
                });
                if ended {
                    m.load_plugins(true).await;
                }
            },
        )
    }

    pub fn dismiss_plugin_notice(&self) {
        self.plugins(|h, _| h.notice.take().is_some());
    }

    pub fn dismiss_plugin_task(&self, run: u64) {
        self.plugins(|h, _| h.ended.take_if(|(own, _)| own.run == run && h.selected.as_ref() == Some(&own.id)).is_some());
    }
}

impl ManageModel {
    pub(crate) fn forget_plugins(&self, hosts: &[Uuid]) {
        self.change(|s| {
            for host in hosts {
                s.plugins.remove(host);
            }
            if s.host.is_some_and(|h| hosts.contains(&h)) {
                s.check_plugin_form();
                s.plugins_changed();
                return true;
            }
            false
        });
    }

    pub(crate) fn forget_all_plugins(&self) {
        for h in self.inner.state.lock().unwrap().plugins.values_mut() {
            h.pages.clear();
            h.select(None, 0);
        }
    }

    fn plugins(&self, apply: impl FnOnce(&mut HostPlugins, u64) -> bool) {
        self.change(|s| {
            let Some(host) = s.host else { return false };
            let next = s.plugin_output_version + 1;
            let h = s.plugins.entry(host).or_default();
            let before = h.busy().map(str::to_owned);
            let changed = apply(h, next);
            s.work_version += u64::from(before.as_deref() != h.busy());
            if changed {
                s.plugins_changed();
            }
            changed
        });
    }

    pub(super) fn connection(&self) -> Option<Self> {
        Some(Self {
            inner: self.inner.clone(),
            bound: Some((self.access().ok()?, 0, Scope::Connection)),
        })
    }

    pub(crate) fn listed_plugins(&self, host: Uuid) -> Option<Arc<Vec<InstalledPlugin>>> {
        let access = self.inner.access().ok().filter(|access| access.host == host)?;
        let s = self.inner.state.lock().unwrap();
        s.host_plugins().filter(|h| s.epoch == access.epoch && h.issue.is_none())?.list.clone()
    }

    pub(crate) fn renew_plugins(&self, host: Uuid) {
        if let Some(m) = self.connection().filter(|m| m.access().is_ok_and(|access| access.host == host)) {
            self.inner.core.spawn(async move { m.load_plugins(true).await });
        }
    }

    pub(crate) fn plugin_refusal(&self, host: Uuid, id: &str) -> Option<String> {
        self.visible(|s| s.refusal_text(&ManageAction::Plugin { id: id.into() }).filter(|_| s.host == Some(host)))
    }

    pub(crate) fn plugin_task_on(&self, host: Uuid) -> Option<Text> {
        self.visible(|s| s.plugin_reason().filter(|_| s.host == Some(host)))
    }

    pub(super) async fn follow_own(&self, own: Own) {
        let Some(m) = self.connection() else { return };
        let Ok(access) = m.access() else { return };

        let action = label(&own.task);
        let event = Event::ManagementStarted {
            action,
            target: own.target.clone(),
        };
        let mut previous = None;
        let mut accepted = false;
        m.change(|s| {
            if !self.valid(s) {
                return false;
            }
            s.streams[Stream::Plugin as usize].stop();
            s.page.begin(Scope::Plugins);
            let stream = s.plugin_output_version + 1;
            let h = s.plugins.entry(access.host).or_default();
            if h.own.is_some() {
                if !matches!(h.end, Some(End::Done(_))) {
                    h.end = Some(End::Replaced);
                }
                previous = h.settle();
                if let Some(old) = h.own.take() {
                    previous = Some((old, None));
                    h.end = None;
                }
            }
            s.work_version += u64::from(h.busy() != Some(&own.id));
            h.notice = None;
            h.select(Some(own.id.clone()), stream);
            let run = Run {
                number: own.run,
                id: own.id.clone(),
                task: own.task.clone(),
                version: own.version.clone(),
                at: None,
                forced: own.removal.is_some_and(|r| r.1),
                cancelling: false,
                done: None,
                awaiting_list: false,
            };
            h.start(run, stream);
            h.own = Some(own);
            accepted = true;
            s.plugins_changed();
            true
        });
        if !accepted {
            return;
        }
        m.record_plugin_end(access, previous);
        m.inner.record_event(access, event, None);
        m.load_plugins(true).await;
    }

    pub(super) async fn load_plugin_section(&self) {
        tokio::join!(self.load_firewall(), self.load_plugins(false));
        if self.inspect(|s| s.page.guard.control.verifying.is_none() && s.page.guard.control.retry_id.is_none()) == Some(true) {
            self.refresh_services().await;
        }
        self.refresh_plugin_page().wait().await;
    }

    pub(super) async fn load_plugins(&self, look: bool) {
        let Some(m) = self.connection() else { return };
        let resume = m.inspect(State::plugin_unfollowed) == Some(true);
        if !m.read_plugins(false).await {
            return;
        }
        let follow = m.inspect(|s| {
            let Some(h) = s.host_plugins() else { return false };
            let may = resume || (s.page.section == ManageSection::Plugins && h.list.is_some()) || h.own.is_some() || h.busy().is_some();
            look || (may && !s.streams[Stream::Plugin as usize].active())
        });
        if follow == Some(true) {
            let _ = m.follow(Stream::Plugin, ManageRequest::PluginView);
        }
    }

    pub(super) async fn read_plugins(&self, subscription: bool) -> bool {
        let Ok(access) = self.access() else { return false };
        let mut read = None;
        self.change(|s| {
            if subscription && !s.plugin_job() {
                return false;
            }
            read = Some(Self {
                inner: self.inner.clone(),
                bound: Some((access, s.page.begin(Scope::Plugins), Scope::Plugins)),
            });
            let h = s.plugins.entry(access.host).or_default();
            h.loading = true;
            s.plugins_version += 1;
            true
        });
        let Some(m) = read else { return false };
        let result = m.request::<Vec<InstalledPlugin>>(ManageRequest::PluginList).await;
        let mut applied = false;
        let mut ended = None;
        let mut reload = false;
        let mut fell = false;
        m.change(|s| {
            if subscription && !s.plugin_job() {
                return false;
            }
            let h = s.plugins.entry(access.host).or_default();
            let before = h.busy().map(str::to_owned);
            reload = h.run.as_ref().is_some_and(|r| r.awaiting_list) || h.end.is_some();
            applied = true;
            h.loading = false;
            match result {
                Ok((list, _)) => h.listed(list, s.plugin_output_version + 1),
                Err(error) => {
                    let error = match error {
                        ManageFailure::Invalid { .. } => ManageFailure::transport(ManageFault::NeedsUpdate),
                        error => error,
                    };
                    h.issue = Some(error.into());
                }
            }
            ended = h.settle();
            s.work_version += u64::from(before.as_deref() != h.busy());
            let open = s.page.section;
            s.check_plugin_dialog();
            s.check_plugin_form();
            s.check_plugin_question();
            s.plugins_changed();
            fell = s.page.section != open;
            true
        });
        self.record_plugin_end(access, ended);
        if fell {
            if let Some(m) = self.connection() {
                m.refresh(false);
            }
        } else if reload {
            self.refresh_services().await;
            self.refresh_plugin_page().wait().await;
        }
        applied
    }

    fn record_plugin_end(&self, access: Access, ended: Option<(Own, Option<bool>)>) {
        if let Some((own, failed)) = ended {
            let action = label(&own.task);
            if let Some(failed) = failed {
                self.inner.record_result(access, action, own.target, failed, None);
            } else {
                self.inner
                    .record_event(access, Event::ManagementInterrupted { action, target: own.target }, None);
            }
        }
    }
}

#[cfg(feature = "mock")]
impl ManageModel {
    pub(crate) fn sample_own_run(&self, host: Uuid, run: u64, p: &InstalledPlugin) {
        let mut s = self.inner.state.lock().unwrap();
        let stream = s.plugin_output_version + 1;
        let h = s.plugins.entry(host).or_default();
        let version = newest(p).map(|r| r.version.clone()).unwrap_or_default();
        let title = newest(p)
            .and_then(stored)
            .map_or_else(|| line(&p.id), |m| crate::plugins::text::name(&m, &current()));
        h.select(Some(p.id.clone()), stream);
        h.own = Some(Own {
            run,
            id: p.id.clone(),
            task: PluginTask::Install,
            target: format!("{title} {version}"),
            removal: None,
            version,
            title,
        });
    }
}

impl Inner {
    pub(super) async fn run_plugins(self: Arc<Self>, access: Access, request: ManageRequest) {
        let model = ManageModel {
            inner: self.clone(),
            bound: Some((access, 0, Scope::Connection)),
        };
        for opened in 0.. {
            if model.inspect(State::plugin_job) != Some(true) {
                return;
            }
            let _ = self.receive(access, Stream::Plugin, &request).await;
            model.read_plugins(true).await;
            let mut again = false;
            model.change(|s| {
                if !s.plugin_job() {
                    return false;
                }
                let h = s.plugins.entry(access.host).or_default();
                let active = h.busy().is_some() || h.own.is_some();
                again = active && opened < REOPENINGS;
                if !again {
                    s.streams[Stream::Plugin as usize].job = None;
                    h.lost = active;
                    s.plugins_version += 1;
                }
                !again
            });
            if !again {
                return;
            }
            tokio::time::sleep(REOPEN).await;
        }
    }

    pub(super) fn look_for_plugins(self: &Arc<Self>, access: Access) {
        let model = ManageModel {
            inner: self.clone(),
            bound: Some((access, 0, Scope::Connection)),
        };
        if model.inspect(|s| model.linux(s) && s.running_plugin().is_none()) == Some(true) {
            self.core.spawn(async move { model.load_plugins(true).await });
        }
    }

    pub(super) async fn plugin_frame(self: &Arc<Self>, access: Access, chunk: PluginChunk, cut: bool) -> bool {
        let model = ManageModel {
            inner: self.clone(),
            bound: Some((access, 0, Scope::Connection)),
        };
        let finished = matches!(chunk, PluginChunk::Idle | PluginChunk::Done { .. });
        let mut replaced = false;
        model.change(|s| {
            if !s.plugin_job() {
                return false;
            }
            let next = s.plugin_output_version + 1;
            let h = s.plugins.entry(access.host).or_default();
            let transition = matches!(chunk, PluginChunk::Started { .. } | PluginChunk::Done { .. } | PluginChunk::Idle);
            let before = if transition { h.busy().map(str::to_owned) } else { None };
            if let PluginChunk::Started { run, id, .. } = &chunk {
                replaced = h.entry(id).is_none() || h.own.as_ref().is_some_and(|own| *run != own.run || *id != own.id);
            }
            if finished || replaced {
                s.page.begin(Scope::Plugins);
            }
            let empty = h.output.text.is_empty();
            let output = h.receive(chunk, next);
            if transition {
                s.work_version += u64::from(before.as_deref() != h.busy());
            }
            h.output.truncated |= output && cut;
            s.plugin_output_version += 1;
            s.plugins_version += u64::from(!output || empty);
            true
        });
        if replaced {
            model.read_plugins(true).await;
        }
        finished
    }
}
