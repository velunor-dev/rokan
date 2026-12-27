//! The dialogs of `Plugins`: choosing hosts and agreeing to an installation, the files of a package, taking away a plugin
//! whose theme is in use, and why something cannot be installed.
//!
//! A dialog keeps what was chosen, everything it shows is made when it is read. So a host that disconnects, gets the plugin
//! some other way or is busy by now cannot be chosen any more, whatever was checked.
//! Every host is asked for its package manager and firewall once per connection, and for the choices of the
//! plugin (`PluginCheck`) if there are any and it does not have the plugin yet. One that has it keeps its choice.
//! The versions to choose from are those that at least one host can have, and all of them until the first has answered.
//! `agreed` is what the countdown is for. Whatever changes the version or the hosts that would get the plugin, the user, an
//! answer or the end of another task on a host, starts it again, and nothing else is ever installed.
//! `note` of a host is a few words, `detail` the whole sentence when there is more to say.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rokan_core::collect::manage::ManageRequest;
use rokan_core::collect::plugins::{
    InstalledPlugin, PluginFault, PluginOptions, PluginRefusal, PluginRelease, PluginSource, PluginState, PluginTask, PluginUnsupported,
};
use rokan_core::collect::sites::Installer;
use rokan_core::collect::{AGENT_VERSION, newer};
use rokan_core::ssh::Line;
use rokan_plugin_core::manifest::Manifest;
use rokan_plugin_core::package::MAX_ARCHIVE;
use tokio::time::Instant;
use uuid::Uuid;

use super::hosts::{Phase, Place, Plan, Unread, working};
use super::{Inner, State};
use crate::i18n::{Text, current, t};
use crate::manage::{FirewallView, ManageDot};
use crate::plugins::confirm::{self, FileReader, PluginConfirm, PluginFiles, Purpose, Request, WAIT, admit_file, package_files};
use crate::plugins::errors::{fault, refusal};
use crate::plugins::list::{choice, chosen, outdated};
use crate::plugins::official::Bundle;
use crate::plugins::text::{line, name, paragraph};
use crate::plugins::{manager_name, managers, say};
use crate::route::Reason;
use crate::theme::Theme;

#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum PluginsDialog {
    Install {
        confirm: PluginInstall,
    },
    Files {
        files: PluginFiles,
    },
    Remove {
        ticket: u64,
        title: String,
        message: String,
        action: String,
    },
    Refused {
        ticket: u64,
        title: String,
        message: String,
        raw: Option<String>,
    },
}

/// `targets` is empty for a plugin of this computer, which has no hosts to choose.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PluginInstall {
    pub confirm: PluginConfirm,
    pub target_title: String,
    pub target_count: String,
    pub targets: Vec<PluginTarget>,
    pub versions: Option<PluginVersions>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PluginTarget {
    pub host: String,
    pub name: String,
    pub os: String,
    pub note: String,
    pub detail: Option<String>,
    pub dot: ManageDot,
    pub on: bool,
    pub blocked: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PluginVersions {
    pub label: String,
    pub hint: String,
    pub choices: Vec<PluginVersionChoice>,
    pub selected: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PluginVersionChoice {
    pub index: u32,
    pub title: String,
}

pub(super) struct Dialog {
    pub ticket: u64,
    pub reader: Arc<Mutex<FileReader>>,
    kind: Kind,
}

enum Kind {
    Install(Install),
    Files(Arc<Bundle>),
    Remove { id: String, theme: String },
    Refused { title: String, message: String, raw: Option<String> },
}

struct Install {
    bundle: Arc<Bundle>,
    file: Option<String>,
    purpose: Purpose,
    targets: Vec<Target>,
    versions: Vec<Option<String>>,
    version: usize,
    agreed: Option<(usize, Vec<Uuid>)>,
    deadline: Option<Instant>,
}

struct Target {
    host: Uuid,
    on: bool,
    asked: Option<Line>,
    facts: Option<Result<Facts, Text>>,
}

#[derive(Clone)]
struct Facts {
    firewall: FirewallView,
    options: Option<PluginOptions>,
}

#[derive(Default)]
struct Verdict {
    note: String,
    detail: Option<String>,
    blocked: bool,
    waiting: bool,
}

impl Dialog {
    pub fn bundle(&self) -> Option<&Arc<Bundle>> {
        match &self.kind {
            Kind::Install(install) => Some(&install.bundle),
            Kind::Files(b) => Some(b),
            Kind::Remove { .. } | Kind::Refused { .. } => None,
        }
    }
}

impl Verdict {
    fn no(note: String) -> Self {
        Self {
            note,
            blocked: true,
            ..Self::default()
        }
    }

    fn because(note: String, detail: String) -> Self {
        Self {
            detail: (detail != note).then_some(detail),
            ..Self::no(note)
        }
    }

    fn waiting(lang: &str) -> Self {
        Self {
            waiting: true,
            ..Self::no(say("plugin-list-checking", &[], lang))
        }
    }
}

impl Install {
    fn version(&self) -> Option<&str> {
        self.versions.get(self.version)?.as_deref()
    }

    fn choices(&self) -> Vec<usize> {
        let answers = self.targets.iter().filter_map(|target| target.facts.as_ref()?.as_ref().ok()?.options.as_ref());
        let answers: Vec<_> = answers.map(|found| &found.options).collect();
        let has = |version: &Option<String>| {
            answers.iter().any(|options| {
                options
                    .iter()
                    .any(|o| o.source_version == *version && o.refusal != Some(PluginRefusal::Release))
            })
        };
        let shown = |&index: &usize| index == self.version || answers.is_empty() || self.versions[index].is_none() || has(&self.versions[index]);
        (0..self.versions.len()).filter(shown).collect()
    }
}

impl State {
    fn show(&mut self, kind: Kind) -> u64 {
        let ticket = self.next();
        self.dialog = Some(Dialog {
            ticket,
            reader: Arc::default(),
            kind,
        });
        ticket
    }

    pub(super) fn refuse(&mut self, title: String, message: String, raw: Option<String>) {
        self.show(Kind::Refused { title, message, raw });
    }

    fn install(&mut self, ticket: u64) -> Option<&mut Install> {
        match &mut self.dialog.as_mut().filter(|dialog| dialog.ticket == ticket)?.kind {
            Kind::Install(install) => Some(install),
            _ => None,
        }
    }

    fn ready(&self, host: Uuid) -> Result<Line, Reason> {
        self.places
            .iter()
            .find(|place| place.host == host)
            .map_or(Err(Reason::Offline), |place| place.ready)
    }
}

pub(super) fn read_file(path: &str) -> Result<Arc<Bundle>, (String, String)> {
    use std::io::Read;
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

fn versions(m: &Manifest) -> Vec<Option<String>> {
    let versions = m.source_versions().into_iter().map(|version| Some(version.to_owned()));
    std::iter::once(None).chain(versions).collect()
}

fn lacks(reason: &PluginUnsupported, m: &Manifest, lang: &str) -> String {
    match reason {
        PluginUnsupported::AgentVersion { .. } => say("plugin-target-old-agent", &[], lang),
        PluginUnsupported::Docker => say("plugin-list-needs-docker", &[], lang),
        PluginUnsupported::PackageManager => say("plugin-list-needs-managers", &[("managers", &managers(Some(m), lang))], lang),
        PluginUnsupported::Systemd => say("plugin-list-needs-systemd", &[], lang),
    }
}

fn needs(refused: &PluginRefusal, m: &Manifest, manager: Installer, version: Option<&str>, options: &PluginOptions, lang: &str) -> String {
    let manager = manager_name(manager);
    match refused {
        PluginRefusal::Unsupported { reason } => lacks(reason, m, lang),
        PluginRefusal::Release if m.repository(manager).is_none() => say("plugin-target-no-source", &[], lang),
        PluginRefusal::Release => say("plugin-target-no-version", &[("version", &line(version.unwrap_or_default()))], lang),
        PluginRefusal::Installed { name: package, version } => {
            let software = if package.contains(&m.id) { name(m, lang) } else { line(package) };
            say("plugin-target-has", &[("name", &software), ("version", &line(version))], lang)
        }
        PluginRefusal::Repository { .. } => say("plugin-target-repository", &[], lang),
        PluginRefusal::Kept { .. } => {
            let mut open = options
                .options
                .iter()
                .filter(|o| o.refusal.is_none())
                .filter_map(|o| o.source_version.as_deref());
            match (open.next(), open.next()) {
                (Some(version), None) => say("plugin-target-keep", &[("version", &line(version))], lang),
                _ => say("plugin-target-keep-any", &[], lang),
            }
        }
    }
}

fn replaces(p: &InstalledPlugin) -> Option<&PluginRelease> {
    p.current.as_ref().or(p.target.as_ref())
}

impl Inner {
    fn judge(&self, state: &State, install: &Install, target: &Target, lang: &str) -> Verdict {
        let m = &install.bundle.package.manifest;
        let word = |id| say(id, &[], lang);
        match state.ready(target.host) {
            Ok(_) => {}
            Err(Reason::Pending) => return Verdict::waiting(lang),
            Err(Reason::NeedsAgent) => return Verdict::no(word("plugin-target-no-agent")),
            Err(Reason::NeedsUpdate) => return Verdict::no(word("plugin-target-old-agent")),
            Err(Reason::ProbeFailed) => return Verdict::no(word("manage-unavailable")),
            Err(Reason::Unsupported) => return Verdict::no(word("plugin-list-unsupported")),
            Err(_) => return Verdict::no(word("plugin-target-offline")),
        }
        let refused = |reason: PluginFault, note| Verdict::because(note, fault(&reason, &m.id, Some(m), lang).message);
        let agent = self.monitor.agent_details(target.host).1.and_then(|agent| agent.version);
        let agent = agent.as_deref().unwrap_or(AGENT_VERSION);
        if newer(&m.agent, agent) {
            let reason = PluginUnsupported::AgentVersion { needs: m.agent.clone() };
            return refused(PluginFault::Unsupported { reason }, word("plugin-target-old-agent"));
        }
        let listed = state.listed.get(&target.host);
        match listed.and_then(|listed| listed.unread.as_ref()) {
            Some(Unread::Outdated) => return Verdict::no(word("plugin-target-old-agent")),
            Some(Unread::Failed(text)) => return Verdict::because(word("plugin-target-unread"), text.render(lang)),
            None if listed.is_none_or(|listed| listed.list.is_none()) => return Verdict::waiting(lang),
            None => {}
        }
        let entry = state.entry(target.host, &m.id);
        if state.busy(target.host) {
            return Verdict::no(word("plugin-target-busy"));
        }
        if let Some(reason) = self.manage.plugin_refusal(target.host, &m.id) {
            return Verdict::because(word("plugin-target-busy"), reason);
        }
        let stands = entry.map(|p| (p.state, outdated(p, &install.bundle)));
        let id = match (install.purpose, stands) {
            _ if install.bundle.origin == PluginSource::File => None,
            (Purpose::Install, None | Some((PluginState::InstallFailed, true))) => None,
            (_, None) => Some("plugin-list-not-installed"),
            (_, Some((PluginState::InstallFailed, _))) => Some("plugin-list-install-failed"),
            (_, Some((PluginState::UninstallFailed, _))) => Some("plugin-list-uninstall-failed"),
            (_, Some((PluginState::Damaged, _))) => Some("plugin-list-damaged"),
            (Purpose::Update, Some((_, true))) | (Purpose::Reinstall, _) => None,
            (Purpose::Install | Purpose::Update, _) => Some("plugin-list-installed"),
        };
        if let Some(id) = id {
            return Verdict::no(word(id));
        }
        let facts = match &target.facts {
            None => return Verdict::waiting(lang),
            Some(Err(text)) => return Verdict::because(word("plugin-target-unread"), text.render(lang)),
            Some(Ok(facts)) => facts,
        };
        let manager = facts.firewall.installer.filter(|manager| m.managers().contains(&manager_name(*manager)));
        if install.bundle.origin == PluginSource::File
            && let Err(reason) = admit_file(&install.bundle, entry, manager, agent)
        {
            let note = match &reason {
                PluginFault::Unsupported { reason } => lacks(reason, m, lang),
                PluginFault::Older { installed } => say("plugin-target-has", &[("name", &name(m, lang)), ("version", &line(installed))], lang),
                PluginFault::State {
                    state: Some(PluginState::Damaged),
                } => word("plugin-list-damaged"),
                PluginFault::State { .. } => word("plugin-list-uninstall-failed"),
                _ => word("plugin-list-installed"),
            };
            return refused(reason, note);
        }
        let Some(manager) = manager else {
            let reason = PluginUnsupported::PackageManager;
            let note = lacks(&reason, m, lang);
            return refused(PluginFault::Unsupported { reason }, note);
        };
        if let Some(release) = entry.and_then(replaces) {
            let new = &m.version;
            let version = if release.version == *new {
                line(new)
            } else {
                format!("{} → {}", line(&release.version), line(new))
            };
            return Verdict {
                note: std::iter::once(version).chain(chosen(m, release, lang)).collect::<Vec<_>>().join(" · "),
                ..Verdict::default()
            };
        }
        let Some(options) = &facts.options else { return Verdict::default() };
        match options.options.iter().find(|o| o.source_version.as_deref() == install.version()) {
            Some(option) => match &option.refusal {
                None => Verdict::default(),
                Some(reason) => Verdict::because(needs(reason, m, manager, install.version(), options, lang), refusal(reason, Some(m), lang)),
            },
            None => Verdict::no(needs(&PluginRefusal::Release, m, manager, install.version(), options, lang)),
        }
    }

    fn chosen<'a>(&self, state: &'a State, install: &'a Install) -> Vec<&'a Target> {
        let on = |target: &&Target| target.on && !self.judge(state, install, target, "en").blocked;
        install.targets.iter().filter(on).collect()
    }

    pub(super) fn dialog(&self) -> Option<PluginsDialog> {
        let state = self.lock();
        let lang = &current();
        let dialog = state.dialog.as_ref()?;
        let ticket = dialog.ticket;
        Some(match &dialog.kind {
            Kind::Install(install) => PluginsDialog::Install {
                confirm: self.confirm(&state, install, ticket, lang),
            },
            Kind::Files(b) => PluginsDialog::Files {
                files: package_files(b, ticket, "plugin-confirm-files-offered", lang),
            },
            Kind::Remove { id, theme } => PluginsDialog::Remove {
                ticket,
                title: say("plugin-remove-title", &[("name", &self.name(&state, id, lang))], lang),
                message: say("plugin-remove-message", &[("theme", theme)], lang),
                action: say("plugin-remove", &[], lang),
            },
            Kind::Refused { title, message, raw } => PluginsDialog::Refused {
                ticket,
                title: title.clone(),
                message: message.clone(),
                raw: raw.clone(),
            },
        })
    }

    fn confirm(&self, state: &State, install: &Install, ticket: u64, lang: &str) -> PluginInstall {
        let b = &install.bundle;
        let m = &b.package.manifest;
        let judged: Vec<_> = install
            .targets
            .iter()
            .map(|target| (target, self.judge(state, install, target, lang)))
            .collect();
        let chosen: Vec<_> = judged
            .iter()
            .filter(|(target, verdict)| target.on && !verdict.blocked)
            .map(|(target, _)| *target)
            .collect();
        let count = chosen.len();
        let open = judged.iter().filter(|(_, verdict)| !verdict.blocked).map(|(target, _)| *target);
        let shown = if count > 0 { chosen } else { open.collect() };
        let mut places: Vec<_> = shown
            .into_iter()
            .map(|target| {
                let firewall = target.facts.as_ref().and_then(|facts| Some(&facts.as_ref().ok()?.firewall));
                let release = state.entry(target.host, &m.id).and_then(replaces);
                confirm::Place {
                    manager: firewall.and_then(|firewall| firewall.installer),
                    firewall,
                    release,
                    old: release.and_then(|release| self.library.package(&release.sha256)),
                    version: match release {
                        Some(release) => release.source_version.as_deref(),
                        None => install.version(),
                    },
                }
            })
            .collect();
        if places.is_empty() && !m.is_local() {
            let first = [Installer::Apt, Installer::Dnf, Installer::Pacman];
            places.push(confirm::Place {
                manager: first.into_iter().find(|manager| m.managers().contains(&manager_name(*manager))),
                version: install.version(),
                ..confirm::Place::default()
            });
        }
        let here = m
            .is_local()
            .then(|| self.library.installed().into_iter().find(|p| p.id == m.id)?.bundle)
            .flatten();
        let left = install
            .deadline
            .map_or(0, |end| end.saturating_duration_since(Instant::now()).as_secs_f64().ceil() as u32);
        let new = places.iter().any(|place| place.release.is_none());
        let request = Request {
            bundle: b,
            file: install.file.as_deref(),
            purpose: install.purpose,
            places: &places,
            replaced: here.as_deref(),
            chosen: (!m.is_local()).then_some(count as u32),
        };
        PluginInstall {
            confirm: confirm::review(&request, ticket, left, lang),
            target_title: say(
                if install.purpose == Purpose::Update {
                    "plugin-target-update"
                } else {
                    "plugin-target-install"
                },
                &[],
                lang,
            ),
            target_count: say("plugin-target-count", &[("n", &count.to_string())], lang),
            targets: judged
                .into_iter()
                .filter(|(target, _)| self.hosts.known(target.host).is_some())
                .map(|(target, verdict)| PluginTarget {
                    host: target.host.to_string(),
                    name: line(&self.hosts.name(target.host)),
                    os: self.monitor.os(target.host).map(|os| line(&os)).unwrap_or_default(),
                    dot: match state.ready(target.host) {
                        Err(Reason::Offline) => ManageDot::Offline,
                        _ => ManageDot::Ok,
                    },
                    on: target.on && !verdict.blocked,
                    blocked: verdict.blocked,
                    note: verdict.note,
                    detail: verdict.detail,
                })
                .collect(),
            versions: (new && install.versions.len() > 1).then(|| PluginVersions {
                label: say("plugin-version-label", &[("name", &name(m, lang))], lang),
                hint: say("plugin-version-hint", &[], lang),
                choices: install
                    .choices()
                    .into_iter()
                    .map(|index| PluginVersionChoice {
                        index: index as u32,
                        title: choice(install.versions[index].as_deref(), lang),
                    })
                    .collect(),
                selected: install.version as u32,
            }),
        }
    }

    pub(super) fn ask_hosts(self: &Arc<Self>, state: &mut State, b: Arc<Bundle>, purpose: Purpose, host: Option<Uuid>) {
        if state.dialog.is_some() {
            return;
        }
        let host = host.or(state.from.filter(|_| purpose == Purpose::Install));
        let id = b.package.manifest.id.clone();
        let fits = |place: &Place| {
            let entry = state.entry(place.host, &id);
            match purpose {
                Purpose::Install => true,
                Purpose::Update => {
                    entry.is_some_and(|p| (working(p) || matches!(p.state, PluginState::Installed | PluginState::UpdateFailed)) && outdated(p, &b))
                }
                Purpose::Reinstall => {
                    let same = |r: &PluginRelease| r.source == PluginSource::Official && r.sha256 == b.sha256;
                    host == Some(place.host)
                        && entry.is_some_and(|p| matches!(p.state, PluginState::Installed | PluginState::UpdateFailed) && p.current.as_ref().is_some_and(same))
                }
            }
        };
        let mut places: Vec<_> = state.places.iter().filter(|place| fits(place)).copied().collect();
        places.sort_by_key(|place| match place.ready {
            Ok(_) => 0,
            Err(Reason::Offline) => 2,
            Err(_) => 1,
        });
        let on = |place: &Place| host.map_or(purpose != Purpose::Install, |host| host == place.host);
        if purpose == Purpose::Update && !b.scripts() {
            let free = |place: &&Place| on(place) && !state.busy(place.host);
            let hosts: Vec<_> = places.iter().filter(free).map(|place| place.host).collect();
            for host in &hosts {
                self.put(state, &b, *host, None, vec![], hosts.len());
            }
            return;
        }
        if purpose != Purpose::Install && places.is_empty() {
            return;
        }
        let versions = if purpose == Purpose::Install { versions(&b.package.manifest) } else { vec![] };
        let targets = places
            .iter()
            .map(|place| Target {
                host: place.host,
                on: on(place),
                asked: None,
                facts: None,
            })
            .collect();
        self.show_install(state, b, None, purpose, targets, versions);
    }

    fn show_install(
        self: &Arc<Self>,
        state: &mut State,
        bundle: Arc<Bundle>,
        file: Option<String>,
        purpose: Purpose,
        targets: Vec<Target>,
        versions: Vec<Option<String>>,
    ) {
        state.show(Kind::Install(Install {
            bundle,
            file,
            purpose,
            targets,
            versions,
            version: 0,
            agreed: None,
            deadline: None,
        }));
        self.recount(state);
        self.look_at_targets(state);
    }

    pub(super) fn offer_file(self: &Arc<Self>, state: &mut State, read: Option<Result<Arc<Bundle>, (String, String)>>, file: String) {
        if state.dialog.is_some() {
            return;
        }
        let title = || t("plugin-dialog-file");
        let b = match read {
            Some(Ok(b)) => b,
            Some(Err((message, raw))) => return state.refuse(title(), message, Some(paragraph(&raw))),
            None => return state.refuse(title(), t("plugin-dialog-unreadable"), None),
        };
        let m = &b.package.manifest;
        let official = self.library.offered().iter().any(|o| o.package.manifest.id == m.id);
        let admitted = if official || !m.is_local() {
            if official { Err(PluginFault::Official) } else { Ok(()) }
        } else {
            self.library.admit_file(&b)
        };
        if let Err(reason) = admitted {
            let text = fault(&reason, &m.id, Some(m), &current());
            return state.refuse(title(), text.message, text.detail);
        }
        if m.is_local() {
            return self.show_install(state, b, Some(file), Purpose::Install, vec![], vec![]);
        }
        self.ask_hosts(state, b, Purpose::Install, None);
        if let Some(Kind::Install(install)) = state.dialog.as_mut().map(|dialog| &mut dialog.kind) {
            install.file = Some(file);
        }
    }

    pub(super) fn show_files(self: &Arc<Self>, state: &mut State, b: Arc<Bundle>) {
        if state.dialog.is_none() {
            state.show(Kind::Files(b));
        }
    }

    pub(super) fn ask_removal(self: &Arc<Self>, state: &mut State, id: &str) {
        if state.dialog.is_some() || self.installed_here(id).is_none() {
            return;
        }
        match self.theme_in_use(id) {
            Some(theme) => _ = state.show(Kind::Remove { id: id.into(), theme }),
            None => self.remove_here(state, id.into()),
        }
    }

    pub(super) fn theme_in_use(&self, id: &str) -> Option<String> {
        let used = self.core.settings.theme_name();
        used.strip_prefix(id)?.strip_prefix('/')?;
        let b = self.library.installed().into_iter().find(|p| p.id == id)?.bundle?;
        Theme::preview(&b).into_iter().find(|theme| theme.name == used).map(|theme| theme.title)
    }

    fn plan(&self, state: &State) -> Option<(u64, (usize, Vec<Uuid>))> {
        let Some(Dialog {
            ticket,
            kind: Kind::Install(install),
            ..
        }) = &state.dialog
        else {
            return None;
        };
        let hosts = self.chosen(state, install).iter().map(|target| target.host).collect();
        Some((*ticket, (install.version, hosts)))
    }

    pub(super) fn recount(self: &Arc<Self>, state: &mut State) -> bool {
        let Some((ticket, plan)) = self.plan(state) else { return false };
        let Some(install) = state.install(ticket).filter(|install| install.agreed.as_ref() != Some(&plan)) else {
            return false;
        };
        install.agreed = Some(plan);
        if !confirm::waits(&install.bundle) {
            return true;
        }
        let end = Instant::now() + Duration::from_secs(WAIT.into());
        install.deadline = Some(end);
        let inner = Arc::downgrade(self);
        self.core.spawn(async move {
            for left in (0..WAIT).rev() {
                tokio::time::sleep_until(end - Duration::from_secs(left.into())).await;
                let Some(inner) = inner.upgrade() else { return };
                if inner.lock().install(ticket).is_none_or(|install| install.deadline != Some(end)) {
                    return;
                }
                inner.core.notify(crate::app::ModelId::Plugins);
            }
        });
        true
    }

    pub(super) fn set_target(self: &Arc<Self>, state: &mut State, ticket: u64, host: &str, on: bool) {
        let Some(install) = state.install(ticket) else { return };
        let target = install.targets.iter_mut().find(|target| target.host.to_string() == host && target.on != on);
        let Some(target) = target else { return };
        target.on = on;
        self.recount(state);
    }

    pub(super) fn set_version(self: &Arc<Self>, state: &mut State, ticket: u64, index: usize) {
        let Some(install) = state
            .install(ticket)
            .filter(|install| index < install.versions.len() && index != install.version)
        else {
            return;
        };
        install.version = index;
        let judged = match &state.dialog {
            Some(Dialog {
                kind: Kind::Install(install), ..
            }) => install
                .targets
                .iter()
                .map(|target| self.judge(state, install, target, "en"))
                .collect::<Vec<_>>(),
            _ => vec![],
        };
        if let Some(install) = state.install(ticket) {
            for (target, verdict) in install.targets.iter_mut().zip(judged) {
                target.on &= !verdict.blocked || verdict.waiting;
            }
        }
        self.recount(state);
    }

    pub(super) fn look_at_targets(self: &Arc<Self>, state: &mut State) {
        let Some(Dialog {
            ticket,
            kind: Kind::Install(install),
            ..
        }) = &state.dialog
        else {
            return;
        };
        let ticket = *ticket;
        let b = &install.bundle;
        let m = &b.package.manifest;
        let check = || {
            let key = |source: &rokan_plugin_core::manifest::Repository| {
                let file = b.package.files.iter().find(|file| file.path == source.key)?;
                Some((source.key.clone(), String::from_utf8_lossy(&file.data).into_owned()))
            };
            ManageRequest::PluginCheck {
                manifest: String::from_utf8_lossy(&b.package.manifest_json).into_owned(),
                keys: m.sources.iter().filter_map(key).collect::<BTreeMap<_, _>>(),
            }
        };
        let due: Vec<_> = install
            .targets
            .iter()
            .filter_map(|target| {
                let line = state.ready(target.host).ok().filter(|line| target.asked != Some(*line))?;
                state.listed.get(&target.host)?.list.as_ref()?;
                let new = state.entry(target.host, &m.id).is_none();
                Some((target.host, line, (new && !m.sources.is_empty()).then(check)))
            })
            .collect();
        for (host, line, request) in due {
            let talk = self.talk(state);
            if let Some(target) = state
                .install(ticket)
                .and_then(|install| install.targets.iter_mut().find(|target| target.host == host))
            {
                (target.asked, target.facts) = (Some(line), None);
            }
            let inner = self.clone();
            self.core.spawn(async move {
                let options = async {
                    match request {
                        Some(request) => talk.ask::<PluginOptions>(host, request).await.map(Some),
                        None => Ok(None),
                    }
                };
                let facts = match tokio::join!(talk.firewall(host), options) {
                    (Ok(firewall), Ok(options)) => Ok(Facts { firewall, options }),
                    (Err(halt), _) | (_, Err(halt)) => Err(inner.words(&halt)),
                };
                inner.edit(|inner, state| {
                    let install = state.install(ticket);
                    let target = install.and_then(|install| install.targets.iter_mut().find(|target| target.host == host && target.asked == Some(line)));
                    let Some(target) = target else { return };
                    target.facts = Some(facts);
                    inner.recount(state);
                });
            });
        }
    }

    pub(super) fn accept(self: &Arc<Self>, state: &mut State, ticket: u64, ports: Vec<u32>) {
        if self.recount(state) {
            return;
        }
        let Some(dialog) = state.dialog.as_ref().filter(|dialog| dialog.ticket == ticket) else {
            return;
        };
        match &dialog.kind {
            Kind::Remove { id, .. } => {
                let id = id.clone();
                state.dialog = None;
                self.remove_here(state, id);
            }
            Kind::Install(install) => {
                if install.deadline.is_some_and(|end| Instant::now() < end) {
                    return;
                }
                let b = install.bundle.clone();
                let id = Some(b.package.manifest.id.clone());
                if b.package.manifest.is_local() {
                    (state.dialog, state.selected) = (None, id);
                    return self.install_here(state, b);
                }
                let hosts: Vec<_> = self.chosen(state, install).iter().map(|target| target.host).collect();
                if hosts.is_empty() {
                    return;
                }
                let version = install.version().map(str::to_owned);
                (state.dialog, state.selected) = (None, id);
                for host in &hosts {
                    self.put(state, &b, *host, version.clone(), ports.clone(), hosts.len());
                }
            }
            Kind::Files(_) | Kind::Refused { .. } => state.dialog = None,
        }
    }

    pub(super) fn put(self: &Arc<Self>, state: &mut State, b: &Arc<Bundle>, host: Uuid, version: Option<String>, ports: Vec<u32>, total: usize) {
        let m = &b.package.manifest;
        let entry = state.entry(host, &m.id).cloned();
        let update = entry.as_ref().and_then(|p| p.current.as_ref()).is_some_and(|r| r.version != m.version);
        let plan = Plan {
            bundle: b.clone(),
            task: if update { PluginTask::Update } else { PluginTask::Install },
            version: version.filter(|_| entry.is_none()),
            entry,
            ports,
            total,
        };
        self.begin(state, host, m.id.clone(), Some(Arc::new(plan)), Phase::Waiting);
    }
}
