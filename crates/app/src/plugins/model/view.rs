//! What the plugins page shows: the list, the counts beside the filters and the selected plugin.
//! The rows are the official plugins for hosts, then the others on hosts, then those of this computer in the same order.
//! `status` of a row counts the hosts that have the plugin; while work started here goes on, it says how many of its hosts are
//! done. A host is listed if it is connected and has the plugin, or if work on it is under way or did not reach it.
//! What is shown of a plugin is that of the offered package, unless a file brought the one on this computer (`bundle`).
//! The colours of a theme are its background, text, red, green and blue, as hexadecimal texts like those of `ThemeColor`.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use rokan_core::collect::newer;
use rokan_core::collect::plugins::{InstalledPlugin, PluginSource, PluginState, PluginTask};
use rokan_plugin_core::manifest::Manifest;
use uuid::Uuid;

use super::hosts::{Job, Phase, Unread, left_ports};
use super::{Inner, State};
use crate::format::day_time;
use crate::i18n::{Arg, Text, current, list, t};
use crate::manage::{ManageDot, ManageIssue};
use crate::plugins::confirm::{PluginTerm, granted};
use crate::plugins::errors::{failure, step};
use crate::plugins::list::{PluginButton, PluginCommand, button, chosen, icon, outdated, release, stored, working};
use crate::plugins::official::Bundle;
use crate::plugins::ports::port_name;
use crate::plugins::say;
use crate::plugins::text::{line, local, long, name, visible};
use crate::route::Reason;
use crate::text::TextQuery;
use crate::theme::{Theme, hex};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum PluginFilter {
    #[default]
    All,
    Installed,
    Updates,
    Hosts,
    Local,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn plugin_filter_title(filter: PluginFilter) -> String {
    t(match filter {
        PluginFilter::All => "ui-manage-all",
        PluginFilter::Installed => "plugin-list-installed",
        PluginFilter::Updates => "plugin-list-update",
        PluginFilter::Hosts => "plugin-home-host",
        PluginFilter::Local => "plugin-home-local",
    })
}

/// `checked` and `issue` are about the catalog. `empty` stands in place of the rows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PluginsView {
    pub filter: PluginFilter,
    pub query: String,
    pub counts: PluginCounts,
    pub rows: Vec<PluginEntry>,
    pub selected: Option<String>,
    pub detail: Option<PluginDetail>,
    pub checked: Option<String>,
    pub checking: bool,
    pub issue: Option<ManageIssue>,
    pub empty: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PluginCounts {
    pub all: u32,
    pub installed: u32,
    pub updates: u32,
    pub hosts: u32,
    pub local: u32,
}

/// `busy`: a spinner stands for the dot.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PluginEntry {
    pub id: String,
    pub name: String,
    pub summary: String,
    pub icon: Option<String>,
    pub place: String,
    pub source: String,
    pub status: String,
    pub note: Option<String>,
    pub dot: ManageDot,
    pub busy: bool,
    pub button: Option<PluginButton>,
}

/// `hosts` is there for a plugin for hosts. `menu` is its «more actions».
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PluginDetail {
    pub id: String,
    pub name: String,
    pub icon: Option<String>,
    pub buttons: Vec<PluginButton>,
    pub menu: Vec<PluginButton>,
    pub about: String,
    pub hosts: Option<PluginHosts>,
    pub themes: Vec<PluginTheme>,
    pub commands: Vec<PluginLocalCommand>,
    pub effects_title: String,
    pub effects: Vec<PluginTerm>,
    pub facts: Vec<PluginTerm>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PluginHosts {
    pub rows: Vec<PluginHostRow>,
    pub note: Option<String>,
}

/// `open`: the host has a page of the plugin. `note` and `raw` say why something failed or was left undone. `button` repeats what did not reach the host.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PluginHostRow {
    pub host: String,
    pub open: bool,
    pub name: String,
    pub text: String,
    pub note: Option<String>,
    pub raw: Option<String>,
    pub dot: ManageDot,
    pub busy: bool,
    pub alert: bool,
    pub button: Option<PluginButton>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PluginTheme {
    pub title: String,
    pub colors: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PluginLocalCommand {
    pub name: String,
    pub command: String,
}

struct Known<'a> {
    id: String,
    offered: Option<Arc<Bundle>>,
    here: Option<Option<Arc<Bundle>>>,
    manifest: Option<Manifest>,
    hosts: Vec<(Uuid, Option<&'a InstalledPlugin>, Option<&'a Job>)>,
}

impl Known<'_> {
    fn local(&self) -> bool {
        self.here.is_some() || self.offered.as_ref().is_some_and(|b| b.package.manifest.is_local())
    }

    fn bundle(&self) -> Option<&Arc<Bundle>> {
        let here = self.here.as_ref().and_then(|b| b.as_ref());
        here.filter(|b| self.offered.is_none() || b.origin == PluginSource::File)
            .or(self.offered.as_ref())
    }

    fn manifest(&self) -> Option<&Manifest> {
        self.bundle().map(|b| &b.package.manifest).or(self.manifest.as_ref())
    }

    fn name(&self, lang: &str) -> String {
        self.manifest().map_or_else(|| line(&self.id), |m| name(m, lang))
    }

    fn outdated(&self) -> bool {
        let Some(offered) = &self.offered else { return false };
        let here = self.here.as_ref().and_then(|b| b.as_ref()).filter(|b| b.origin == PluginSource::Official);
        here.is_some_and(|b| newer(&offered.package.manifest.version, &b.package.manifest.version))
            || self.hosts.iter().any(|(_, p, _)| p.is_some_and(|p| updatable(p, offered)))
    }

    fn installed(&self) -> bool {
        self.here.is_some() || self.hosts.iter().any(|(_, p, _)| p.is_some())
    }
}

fn updatable(p: &InstalledPlugin, offered: &Bundle) -> bool {
    matches!(p.state, PluginState::Installed | PluginState::UpdateFailed) && outdated(p, offered)
}

fn failed(p: &InstalledPlugin) -> bool {
    matches!(
        p.state,
        PluginState::InstallFailed | PluginState::UpdateFailed | PluginState::UninstallFailed | PluginState::Damaged
    )
}

fn state_text(p: &InstalledPlugin) -> &'static str {
    match p.state {
        PluginState::InstallFailed => "plugin-list-install-failed",
        PluginState::UpdateFailed => "plugin-list-update-failed",
        PluginState::UninstallFailed => "plugin-list-uninstall-failed",
        PluginState::Damaged => "plugin-list-damaged",
        _ => "plugin-list-installed",
    }
}

fn count(id: &'static str, n: usize, lang: &str) -> String {
    Text::new(id).arg("n", Arg::Num(n as i64)).render(lang)
}

impl Inner {
    pub(super) fn name(&self, state: &State, id: &str, lang: &str) -> String {
        let known = self.known(state).into_iter().find(|known| known.id == id);
        known.map_or_else(|| line(id), |known| known.name(lang))
    }

    fn known<'a>(&self, state: &'a State) -> Vec<Known<'a>> {
        let mut known: BTreeMap<String, Known> = BTreeMap::new();
        fn of<'k, 'a>(known: &'k mut BTreeMap<String, Known<'a>>, id: &str) -> &'k mut Known<'a> {
            known.entry(id.into()).or_insert_with(|| Known {
                id: id.into(),
                offered: None,
                here: None,
                manifest: None,
                hosts: vec![],
            })
        }
        for b in self.library.offered() {
            of(&mut known, &b.package.manifest.id).offered = Some(b.clone());
        }
        for p in self.library.installed() {
            of(&mut known, &p.id).here = Some(p.bundle);
        }
        for place in &state.places {
            let listed = state.listed.get(&place.host).and_then(|listed| listed.list.as_ref());
            let entries: BTreeMap<_, _> = listed.into_iter().flat_map(|list| list.iter()).map(|p| (p.id.as_str(), p)).collect();
            let jobs: BTreeMap<_, _> = state
                .jobs
                .iter()
                .filter(|((host, _), _)| *host == place.host)
                .map(|((_, id), job)| (id.as_str(), job))
                .collect();
            for id in entries.keys().chain(jobs.keys()).collect::<BTreeSet<_>>() {
                let known = of(&mut known, id);
                known.hosts.push((place.host, entries.get(id).copied(), jobs.get(id).copied()));
            }
        }
        for known in known.values_mut().filter(|known| known.offered.is_none() && known.here.is_none()) {
            let planned = known
                .hosts
                .iter()
                .filter_map(|(_, _, job)| Manifest::from_json(&(*job)?.plan.as_ref()?.bundle.package.manifest_json).ok());
            let releases = known.hosts.iter().filter_map(|(_, p, _)| release(p.as_ref()?));
            let found: Vec<_> = releases.filter_map(stored).chain(planned).collect();
            known.manifest = found.into_iter().reduce(|a, b| if newer(&b.version, &a.version) { b } else { a });
        }
        let lang = current();
        let mut known: Vec<_> = known.into_values().collect();
        known.sort_by_cached_key(|known| {
            let other = known.offered.is_none();
            (known.local(), other, other.then(|| known.name(&lang).to_lowercase()))
        });
        known
    }

    pub(super) fn view(&self) -> PluginsView {
        let state = self.lock();
        let lang = &current();
        let known = self.known(&state);
        let fits = |known: &Known, filter| match filter {
            PluginFilter::All => true,
            PluginFilter::Installed => known.installed(),
            PluginFilter::Updates => known.outdated(),
            PluginFilter::Hosts => !known.local(),
            PluginFilter::Local => known.local(),
        };
        let number = |filter| known.iter().filter(|known| fits(known, filter)).count() as u32;
        let query = TextQuery::new(state.query.trim());
        let rows: Vec<_> = known
            .iter()
            .filter(|known| fits(known, state.filter))
            .map(|known| self.row(&state, known, lang))
            .filter(|row| query.matches(&format!("{}\n{}\n{}", row.name, row.id, row.summary)))
            .collect();
        let selected = known.iter().find(|known| state.selected.as_ref() == Some(&known.id));
        let checked = self.library.checked();
        let at = checked.at.map(|at| day_time(at, false, None));
        PluginsView {
            filter: state.filter,
            query: state.query.clone(),
            counts: PluginCounts {
                all: known.len() as u32,
                installed: number(PluginFilter::Installed),
                updates: number(PluginFilter::Updates),
                hosts: number(PluginFilter::Hosts),
                local: number(PluginFilter::Local),
            },
            empty: rows.is_empty().then(|| {
                t(if state.query.trim().is_empty() {
                    "plugin-home-empty"
                } else {
                    "plugin-home-no-match"
                })
            }),
            rows,
            selected: selected.map(|known| known.id.clone()),
            detail: selected.map(|known| self.detail(&state, known, lang)),
            checked: at.as_ref().map(|at| say("plugin-home-checked", &[("time", at)], lang)),
            checking: checked.busy,
            issue: checked.failed.then(|| ManageIssue {
                message: say("plugin-home-check-failed", &[], lang),
                action: String::new(),
                detail: Some(match &at {
                    Some(at) => say("plugin-home-check-shown", &[("time", at)], lang),
                    None => say("plugin-home-check-embedded", &[], lang),
                }),
            }),
        }
    }

    fn row(&self, state: &State, known: &Known, lang: &str) -> PluginEntry {
        let word = |id| say(id, &[], lang);
        let update = known.outdated().then(|| word("plugin-list-update"));
        let planned = |job: Option<&Job>| Some(job?.plan.as_ref()?.bundle.origin);
        let there = |(_, p, job): &(Uuid, Option<&InstalledPlugin>, Option<&Job>)| {
            let release = p.and_then(release);
            release.map(|r| r.source).or_else(|| planned(*job))
        };
        let source = known.bundle().map(|b| b.origin).or_else(|| known.hosts.iter().find_map(there));
        let mut entry = PluginEntry {
            id: known.id.clone(),
            name: known.name(lang),
            summary: known.manifest().map(|m| local(&m.summary, lang)).unwrap_or_default(),
            icon: known.bundle().filter(|b| b.origin == PluginSource::Official).and_then(|b| icon(b)),
            place: word(if known.local() { "plugin-home-local" } else { "plugin-home-host" }),
            source: match source {
                Some(PluginSource::Official) => word("plugin-confirm-official"),
                Some(PluginSource::File) => word("plugin-confirm-local"),
                None => "—".into(),
            },
            status: String::new(),
            note: None,
            dot: ManageDot::Ok,
            busy: false,
            button: self.buttons(state, known, false, lang).into_iter().next(),
        };
        if known.local() {
            let changing = state.changing.get(&known.id);
            entry.busy = changing.is_some();
            (entry.status, entry.note, entry.dot) = match &known.here {
                _ if changing == Some(&PluginCommand::Uninstall) => (word("plugin-home-removing"), None, ManageDot::Offline),
                _ if entry.busy => (word("plugin-list-installing"), None, ManageDot::Offline),
                None => (word("plugin-list-not-installed"), None, ManageDot::Offline),
                Some(None) => (word("plugin-list-damaged"), None, ManageDot::Alert),
                Some(Some(_)) => (word("plugin-list-installed"), update, ManageDot::Ok),
            };
            return entry;
        }
        let active: Vec<_> = known
            .hosts
            .iter()
            .filter_map(|(_, p, job)| Some((p, job.filter(|job| job.active())?)))
            .collect();
        let own: Vec<_> = active.iter().filter_map(|(_, job)| job.plan.as_ref()).collect();
        if !active.is_empty() {
            let updates =
                own.iter().any(|plan| plan.task == PluginTask::Update) || active.iter().any(|(p, _)| p.is_some_and(|p| p.state == PluginState::Updating));
            let removes = own.is_empty() && active.iter().any(|(p, _)| p.is_some_and(|p| p.state == PluginState::Uninstalling));
            let task = word(match (removes, updates) {
                (true, _) => "plugin-list-uninstalling",
                (_, true) => "plugin-home-updating",
                _ => "plugin-list-installing",
            });
            let total = own.iter().map(|plan| plan.total.max(own.len())).max().unwrap_or(1);
            entry.busy = true;
            entry.dot = ManageDot::Offline;
            entry.button = None;
            entry.status = match total {
                1 => task,
                _ => {
                    let done = (total - own.len()).to_string();
                    say("plugin-home-progress", &[("task", &task), ("done", &done), ("total", &total.to_string())], lang)
                }
            };
            return entry;
        }
        let broken = known
            .hosts
            .iter()
            .filter(|(_, p, job)| p.is_some_and(failed) || job.is_some_and(|job| matches!(job.phase, Phase::Failed(_))));
        let broken = broken.count();
        let on = known.hosts.iter().filter(|(_, p, _)| p.is_some_and(|p| p.current.is_some())).count();
        entry.status = match on {
            0 => word("plugin-list-not-installed"),
            n => count("plugin-home-hosts", n, lang),
        };
        (entry.note, entry.dot) = match (broken, on) {
            (0, 0) => (None, ManageDot::Offline),
            (0, _) => (update, ManageDot::Ok),
            (n, _) => (Some(count("plugin-home-failed", n, lang)), ManageDot::Alert),
        };
        entry
    }

    fn buttons(&self, state: &State, known: &Known, all: bool, lang: &str) -> Vec<PluginButton> {
        let mut buttons = vec![];
        if state.changing.contains_key(&known.id) {
            return buttons;
        }
        if known.local() {
            if known.offered.is_some() && known.here.is_none() {
                buttons.push(button(PluginCommand::Install, false, None, lang));
            } else if known.outdated() {
                buttons.push(button(PluginCommand::Update, false, None, lang));
            }
            if all && known.here.is_some() {
                let mut remove = button(PluginCommand::Uninstall, false, None, lang);
                remove.title = say("plugin-remove", &[], lang) + if self.theme_in_use(&known.id).is_some() { "…" } else { "" };
                remove.danger = false;
                buttons.push(remove);
            }
            return buttons;
        }
        let Some(offered) = &known.offered else { return buttons };
        if known.outdated() {
            buttons.push(button(PluginCommand::Update, offered.scripts(), None, lang));
        }
        let mut install = button(PluginCommand::Install, true, None, lang);
        if all {
            install.title = say("plugin-home-install-on", &[], lang) + "…";
        }
        buttons.push(install);
        buttons
    }

    fn detail(&self, state: &State, known: &Known, lang: &str) -> PluginDetail {
        let m = known.manifest();
        let here = known
            .here
            .as_ref()
            .and_then(|b| b.clone())
            .or_else(|| known.offered.clone().filter(|_| known.local()));
        let file = known.bundle().is_some_and(|b| b.origin == PluginSource::File);
        let row = self.row(state, known, lang);
        let term = |id, text: String| PluginTerm {
            label: say(id, &[], lang),
            text,
            note: None,
            mono: false,
            warn: false,
        };
        let scripts = known.offered.as_ref().is_none_or(|b| b.scripts());
        let mut facts: Vec<_> = m
            .map(|m| vec![term("plugin-view-version", line(&m.version)), term("plugin-confirm-author", line(&m.author))])
            .unwrap_or_default();
        facts.push(term("plugin-confirm-source", row.source));
        if let Some(m) = m.filter(|_| !known.local()) {
            facts.push(term("plugin-home-supports", list(&m.managers(), lang)));
        }
        PluginDetail {
            id: known.id.clone(),
            name: row.name,
            icon: row.icon,
            buttons: self.buttons(state, known, true, lang),
            menu: known
                .offered
                .iter()
                .filter(|_| !file)
                .map(|_| button(PluginCommand::Files, true, None, lang))
                .collect(),
            about: m
                .map(|m| long(if m.description.is_empty() { &m.summary } else { &m.description }, lang))
                .unwrap_or_default(),
            hosts: (!known.local()).then(|| self.hosts_of(state, known, lang)),
            themes: here
                .iter()
                .flat_map(|b| Theme::preview(b))
                .map(|theme| PluginTheme {
                    title: theme.title,
                    colors: [
                        theme.palette.background,
                        theme.palette.foreground,
                        theme.palette.ansi[1],
                        theme.palette.ansi[2],
                        theme.palette.ansi[4],
                    ]
                    .map(hex)
                    .into(),
                })
                .collect(),
            commands: here
                .iter()
                .flat_map(|b| &b.package.manifest.commands)
                .map(|command| PluginLocalCommand {
                    name: local(&command.name, lang),
                    command: visible(&command.command),
                })
                .collect(),
            effects_title: say(if known.local() { "plugin-home-here" } else { "plugin-confirm-will-install" }, &[], lang),
            effects: if known.local() {
                let no = || say("plugin-home-no", &[], lang);
                vec![term("plugin-home-run-code", no()), term("plugin-home-use-network", no())]
            } else {
                m.map(|m| effects(m, scripts, lang)).unwrap_or_default()
            },
            facts,
        }
    }

    fn hosts_of(&self, state: &State, known: &Known, lang: &str) -> PluginHosts {
        let mut rows: Vec<_> = known.hosts.iter().map(|(host, p, job)| self.host_row(known, *host, *p, *job, lang)).collect();
        rows.sort_by_key(|row| !row.busy && !row.alert);
        let offline = state.places.iter().filter(|place| place.ready == Err(Reason::Offline)).count();
        let unread: Vec<_> = state
            .listed
            .iter()
            .filter(|(_, listed)| matches!(listed.unread, Some(Unread::Failed(_))))
            .map(|(host, _)| line(&self.hosts.name(*host)))
            .collect();
        let notes = [
            (offline > 0).then(|| count("plugin-home-offline", offline, lang)),
            (!unread.is_empty()).then(|| say("plugin-home-unread", &[("names", &list(&unread, lang))], lang)),
        ];
        let notes: Vec<_> = notes.into_iter().flatten().collect();
        PluginHosts {
            rows,
            note: (!notes.is_empty()).then(|| notes.join("\n")),
        }
    }

    fn host_row(&self, known: &Known, host: Uuid, p: Option<&InstalledPlugin>, job: Option<&Job>, lang: &str) -> PluginHostRow {
        let word = |id| say(id, &[], lang);
        let mut row = PluginHostRow {
            host: host.to_string(),
            open: p.is_some(),
            name: line(&self.hosts.name(host)),
            text: String::new(),
            note: None,
            raw: None,
            dot: ManageDot::Ok,
            busy: false,
            alert: false,
            button: None,
        };
        let alert = |row: &mut PluginHostRow, text, note, raw| {
            (row.text, row.note, row.raw) = (text, note, raw);
            (row.dot, row.alert) = (ManageDot::Alert, true);
        };
        if let Some((job, plan)) = job.and_then(|job| Some((job, job.plan.as_ref()?)))
            && let Phase::Failed(trouble) = &job.phase
        {
            let text = trouble.text(plan, &row.name, lang);
            let failed = if plan.task == PluginTask::Update {
                "plugin-list-update-failed"
            } else {
                "plugin-list-install-failed"
            };
            alert(&mut row, word(failed), Some(text.message), text.detail);
            row.button = job.repeatable().then(|| button(PluginCommand::Retry, false, None, lang));
            return row;
        }
        let running = match job.map(|job| &job.phase) {
            Some(Phase::Waiting) => Some(word("plugin-home-uploading")),
            Some(Phase::Running(at)) => {
                let task = match p.map(|p| p.state) {
                    Some(PluginState::Uninstalling) => PluginTask::Uninstall,
                    Some(PluginState::Updating) => PluginTask::Update,
                    _ => job.and_then(|job| job.plan.as_ref()).map_or(PluginTask::Install, |plan| plan.task.clone()),
                };
                Some(step(*at, &task, lang))
            }
            _ => p.filter(|p| working(p)).map(|_| word("plugin-list-checking")),
        };
        if let Some(text) = running {
            (row.text, row.busy, row.dot) = (text, true, ManageDot::Offline);
            return row;
        }
        let Some(p) = p else { return row };
        if failed(p) {
            let task = match p.state {
                PluginState::UpdateFailed => PluginTask::Update,
                PluginState::UninstallFailed => PluginTask::Uninstall,
                _ => PluginTask::Install,
            };
            let version = |r: &Option<rokan_core::collect::plugins::PluginRelease>| r.as_ref().map(|r| r.version.clone());
            let report = p
                .failure
                .as_ref()
                .map(|f| failure(f, &task, version(&p.current).as_deref(), version(&p.target).as_deref(), lang));
            let (note, raw) = report.map_or((None, None), |report| (Some(report.title), report.raw));
            alert(&mut row, word(state_text(p)), note, raw);
            return row;
        }
        let release = release(p);
        let own = release.filter(|r| r.source == PluginSource::File).and_then(stored);
        let m = own.as_ref().or(known.manifest());
        let update = known.offered.as_ref().is_some_and(|b| updatable(p, b));
        let choice = release.zip(m).and_then(|(r, m)| match &r.source_version {
            Some(version) if update => Some(line(version)),
            _ => chosen(m, r, lang),
        });
        let text = choice.or_else(|| Some(line(&release?.version))).unwrap_or_default();
        row.text = if update { format!("{text} · {}", word("plugin-list-update")) } else { text };
        if let Some(Phase::Left(ports)) = job.map(|job| &job.phase) {
            row.note = Some(left_ports(ports, lang));
        }
        row
    }
}

fn effects(m: &Manifest, scripts: bool, lang: &str) -> Vec<PluginTerm> {
    let term = |id, text: String, note: Option<String>, mono| PluginTerm {
        label: say(id, &[], lang),
        text,
        note,
        mono,
        warn: false,
    };
    let all = |names: fn(&Manifest, &str, Option<&str>) -> Vec<String>| {
        let mut found: Vec<String> = vec![];
        for name in m.managers().into_iter().flat_map(|manager| names(m, manager, None)).map(|name| line(&name)) {
            if !found.contains(&name) {
                found.push(name);
            }
        }
        (!found.is_empty()).then(|| list(&found, lang))
    };
    let ports: Vec<_> = m.ports.iter().map(|port| port_name(port.port, port.protocol)).collect();
    [
        all(Manifest::install_packages).map(|names| term("plugin-confirm-packages", names, None, true)),
        (!m.sources.is_empty()).then(|| term("plugin-confirm-repository", say("plugin-home-when-official", &[], lang), None, false)),
        all(Manifest::units).map(|names| term("plugin-home-services", names, None, true)),
        (!ports.is_empty()).then(|| term("plugin-home-ports", list(&ports, lang), None, true)),
    ]
    .into_iter()
    .flatten()
    .chain(m.permissions.iter().filter_map(|permission| granted(permission, lang)))
    .chain(scripts.then(|| term("plugin-home-root", say("plugin-home-yes", &[], lang), None, false)))
    .collect()
}
