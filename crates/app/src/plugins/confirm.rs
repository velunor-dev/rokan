//! What an installation or update asks consent for, computed from the package itself: the same `Bundle` is uploaded.
//! WAIT applies to server scripts and to every package from a file. A package from a file keeps its source warning.
//! One package can go to several hosts, or to this computer when it is a local plugin. A `Place` is a host that was
//! chosen, or without a choice one it could go to; `Request::chosen` counts them and is `None` for this computer. What
//! differs between them is listed once for each package manager.
//! An update lists only what it adds: packages, services and permissions the release on the host does not declare, and
//! a script. It neither starts nor enables a service. Files are compared with the oldest release on the chosen hosts.
//! Services a query reports are only shown on the plugin's page; the lifecycle never touches them.
//! The agent returns the installed manifest and the hashes of `server.js` and `ui.js`. When this app still has the old
//! package (`Place::old`), every file is compared with it. Otherwise nobody can tell whether an update changes another
//! file, and its mark says so.
//! `new_key`: the key of an official source changed. Without the old package only another key file name shows that;
//! under the same name it stays unknown and nothing is said. Only hosts that use the source are asked about.
//! Ports are listed when the installed release did not declare them: those it did are on the plugin's page already. A
//! port is offered if it can be opened on one of the hosts; its state is only shown when it is the same on all of them.
//! Only the package hash shows that a file without a hash of its own, such as a module, is gone.
//! `admit_file` lets a plugin with a task under way pass: only the agent knows whether the task still runs.
//! A script can run or read any file of the package, so every file without a role of its own says that.
//! The viewer shows a script whole whatever its bytes: the engine takes a file that is not UTF-8, so calling such a
//! script «not a text file» would hide what runs. Bytes that are not UTF-8 are marked like hidden characters.
//! A dialog keeps the display text of one file. Offsets address bytes in that text. The index in each
//! PluginFileRow identifies the file regardless of display order. The role may be empty.

use std::collections::BTreeMap;
use std::sync::Arc;

use rokan_core::collect::newer;
use rokan_core::collect::plugins::{InstalledPlugin, PluginFault, PluginRelease, PluginSource, PluginState, PluginUnsupported};
use rokan_core::collect::sites::Installer;
use rokan_plugin_core::manifest::{Manifest, Port, Repository};

use super::official::{Bundle, sha256};
use super::ports::{PortState, open_text, port_name, port_state};
use super::text::{line, local, visible, visible_bytes};
use super::{PluginText, manager_name, say};
use crate::format::bytes;
use crate::i18n::{Arg, Text, current_tag, list};
use crate::manage::{FirewallView, OutputBlock};
use crate::theme::Theme;

pub const WAIT: u32 = 3;

const SCRIPT: &str = "server.js";
const CLIENT_SCRIPT: &str = "ui.js";
const MANIFEST: &str = "plugin.json";
const UNKNOWN: &str = "plugin-confirm-file-unknown";

/// A labelled fact or effect. `note` is quiet and follows `text`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PluginTerm {
    pub label: String,
    pub text: String,
    pub note: Option<String>,
    pub mono: bool,
    pub warn: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PluginFiles {
    pub ticket: u64,
    pub title: String,
    pub footer: String,
    pub files: Vec<PluginFileRow>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PluginFileRow {
    pub index: u32,
    pub path: String,
    pub size: String,
    pub role: String,
    pub mark: Option<String>,
    pub changed: bool,
}

/// `wide`: something is replaced, so the files are listed in the dialog itself with what changes. Otherwise a button
/// opens them. It belongs to the script, which is the last of `effects` if there is one. The countdown changes
/// `footer`, `action` and `ready` only.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PluginConfirm {
    pub ticket: u64,
    pub title: String,
    pub wide: bool,
    pub facts: Vec<PluginTerm>,
    pub warnings: Vec<PluginText>,
    pub effects_title: String,
    pub effects: Vec<PluginTerm>,
    pub ports: Vec<PluginPortChoice>,
    pub ports_note: Option<String>,
    pub files_note: String,
    pub files: PluginFiles,
    pub footer: Option<String>,
    pub action: String,
    pub spoken_action: String,
    pub ready: bool,
    pub spoken: Option<String>,
}

/// A port the plugin uses. `offered` ones can be opened after the installation; none is ever preselected.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PluginPortChoice {
    pub index: u32,
    pub label: String,
    pub detail: String,
    pub offered: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Purpose {
    Install,
    Update,
    Reinstall,
}

#[derive(Clone, Default)]
pub(crate) struct Place<'a> {
    pub manager: Option<Installer>,
    pub firewall: Option<&'a FirewallView>,
    pub release: Option<&'a PluginRelease>,
    pub old: Option<Arc<Bundle>>,
    pub version: Option<&'a str>,
}

pub(crate) struct Request<'a> {
    pub bundle: &'a Bundle,
    pub file: Option<&'a str>,
    pub purpose: Purpose,
    pub places: &'a [Place<'a>],
    pub replaced: Option<&'a Bundle>,
    pub chosen: Option<u32>,
}

pub(crate) fn waits(b: &Bundle) -> bool {
    b.scripts() || b.origin == PluginSource::File
}

pub(crate) fn review(r: &Request, ticket: u64, left: u32, lang: &str) -> PluginConfirm {
    let b = r.bundle;
    let m = &b.package.manifest;
    let scripts = b.scripts();
    let name = super::text::name(m, lang);
    let (title, action, effects_title) = match r.purpose {
        Purpose::Install => ("plugin-confirm-title-install", "plugin-confirm-install", "plugin-confirm-will-install"),
        Purpose::Update => ("plugin-confirm-title-update", "plugin-confirm-update", "plugin-confirm-will-update"),
        Purpose::Reinstall => ("plugin-confirm-title-reinstall", "plugin-confirm-reinstall", "plugin-confirm-will-install"),
    };
    let count = |id, n: u32| Text::new(id).arg("n", Arg::Num(n.into())).render(lang);
    let action = match (r.purpose, r.chosen) {
        (Purpose::Install, Some(n)) if n > 0 => count("plugin-confirm-install-on", n),
        (Purpose::Update, Some(n)) if n > 0 => count("plugin-confirm-update-on", n),
        _ => say(action, &[], lang),
    };
    let replaced = r.replaced.map(Old::of);
    let old = r.places.iter().filter_map(Old::at).chain(replaced);
    let old = old.reduce(|a, b| if newer(a.version, b.version) { b } else { a });

    let mut warnings = Vec::new();
    for replaced in r.places.iter().filter_map(|p| manifest(p.release?)) {
        if (&replaced.name, &replaced.author) == (&m.name, &m.author) {
            continue;
        }
        let words = [("name", &*super::text::name(&replaced, lang)), ("author", &line(&replaced.author))];
        let warning = PluginText {
            message: say("plugin-confirm-replaces", &words, lang),
            detail: None,
        };
        if !warnings.contains(&warning) {
            warnings.push(warning);
        }
    }
    let mut warn = |message, detail| {
        warnings.push(PluginText {
            message: say(message, &[], lang),
            detail: Some(say(detail, &[], lang)),
        })
    };
    if b.origin == PluginSource::File {
        warn("plugin-confirm-warn-local", "plugin-confirm-warn-local-detail");
    }
    if scripts {
        warn("plugin-confirm-warn-root", "plugin-confirm-warn-root-detail");
    }
    let spoken = (!warnings.is_empty()).then(|| {
        let warnings = warnings.iter().flat_map(|w| [Some(w.message.clone()), w.detail.clone()]).flatten();
        warnings.chain(waits(b).then(|| waiting(WAIT, lang))).collect::<Vec<_>>().join("\n")
    });

    let files = file_rows(b, old.as_ref(), scripts, lang);
    let (ports, ports_note) = ports(m, r.places, lang);
    let mut view = PluginConfirm {
        ticket,
        title: say(title, &[("name", &name)], lang),
        wide: old.is_some(),
        facts: r.file.map(|file| facts(m, file, old.as_ref(), lang)).unwrap_or_default(),
        warnings,
        effects_title: say(effects_title, &[], lang),
        effects: effects(b, r, lang),
        ports,
        ports_note,
        files_note: match &old {
            None => files.len().to_string(),
            Some(old) => compared(b, old, &files, lang),
        },
        files: PluginFiles {
            ticket,
            title: files_title(m, lang),
            footer: say("plugin-confirm-files-footer", &[], lang),
            files,
        },
        footer: None,
        action: String::new(),
        spoken_action: action,
        ready: false,
        spoken,
    };
    let nowhere = r.chosen == Some(0); // the countdown starts over with the first host
    let left = if nowhere { 0 } else { left };
    view.ready = left == 0 && !nowhere;
    view.footer = match left {
        0 if scripts => None,
        0 => Some(say("plugin-confirm-no-scripts", &[], lang)),
        _ => Some(waiting(left, lang)),
    };
    view.action = match left {
        0 => view.spoken_action.clone(),
        _ => say(
            "plugin-confirm-counting",
            &[("action", &view.spoken_action), ("seconds", &left.to_string())],
            lang,
        ),
    };
    view
}

fn manifest(release: &PluginRelease) -> Option<Manifest> {
    Manifest::from_json(release.manifest.as_bytes()).ok()
}

fn waiting(left: u32, lang: &str) -> String {
    say("plugin-confirm-wait", &[("seconds", &left.to_string())], lang)
}

fn files_title(m: &Manifest, lang: &str) -> String {
    let (name, version) = (super::text::name(m, lang), line(&m.version));
    say("plugin-confirm-files-title", &[("name", &name), ("version", &version)], lang)
}

fn facts(m: &Manifest, file: &str, old: Option<&Old>, lang: &str) -> Vec<PluginTerm> {
    let version = match old.filter(|old| old.version != m.version) {
        Some(old) => format!("{} → {}", line(old.version), line(&m.version)),
        None => line(&m.version),
    };
    let term = |id, text, mono, warn| PluginTerm {
        label: say(id, &[], lang),
        text,
        note: None,
        mono,
        warn,
    };
    vec![
        term("plugin-confirm-file", line(file), true, false),
        term("plugin-confirm-version", version, true, false),
        term("plugin-confirm-author", line(&m.author), false, false),
        term("plugin-confirm-source", say("plugin-confirm-local", &[], lang), false, true),
        term("plugin-confirm-id", line(&m.id), true, false),
    ]
}

pub(crate) fn domain(source: &Repository) -> String {
    line(source.url.split('/').nth(2).unwrap_or_default())
}

fn key<'a>(b: &'a Bundle, manager: &str) -> Option<&'a [u8]> {
    data(b, &b.package.manifest.repository(manager)?.key)
}

fn new_key(b: &Bundle, place: &Place) -> bool {
    let Some(manager) = place.manager.map(manager_name).filter(|_| place.version.is_some()) else {
        return false;
    };
    if let Some(old) = &place.old {
        return key(old, manager) != key(b, manager);
    }
    let path = |m: &Manifest| Some(m.repository(manager)?.key.clone());
    let old = place.release.and_then(manifest).and_then(|m| path(&m));
    old.is_some_and(|old| path(&b.package.manifest) != Some(old))
}

fn effects(b: &Bundle, r: &Request, lang: &str) -> Vec<PluginTerm> {
    let m = &b.package.manifest;
    let mut effects = Vec::new();
    let mut add = |id, text: String, note: Option<String>| {
        let term = PluginTerm {
            label: say(id, &[], lang),
            mono: !text.is_empty() && id != "plugin-confirm-theme",
            text,
            note,
            warn: false,
        };
        if !effects.contains(&term) {
            effects.push(term);
        }
    };
    let cleaned = |names: Vec<String>, known: Vec<String>| {
        let mut new: Vec<String> = Vec::new();
        for name in names.iter().filter(|name| !known.contains(name)).map(|name| line(name)) {
            if !new.contains(&name) {
                new.push(name);
            }
        }
        list(&new, lang)
    };
    let known = |place: &Place| place.release.filter(|_| r.purpose == Purpose::Update).and_then(manifest);
    let sources = |place: &Place| Some(domain(m.repository(manager_name(place.manager?)).filter(|_| place.version.is_some())?));
    for place in r.places {
        let Some(domain) = sources(place) else { continue };
        if r.purpose == Purpose::Install && place.release.is_none() {
            add("plugin-confirm-repository", domain, Some(say("plugin-confirm-repository-key", &[], lang)));
        } else if r.purpose != Purpose::Reinstall && new_key(b, place) {
            add("plugin-confirm-new-key", domain, Some(say("plugin-confirm-new-key-hosts", &[], lang)));
        }
    }
    let of = |place: &Place, names: fn(&Manifest, &str, Option<&str>) -> Vec<String>| {
        let manager = manager_name(place.manager?);
        let old = known(place).map(|old| names(&old, manager, place.version)).unwrap_or_default();
        Some((manager, cleaned(names(m, manager, place.version), old))).filter(|(_, names)| !names.is_empty())
    };
    for (manager, packages) in r.places.iter().filter_map(|place| of(place, Manifest::install_packages)) {
        add("plugin-confirm-packages", packages, Some(manager.into()));
    }
    let units: Vec<_> = r.places.iter().filter_map(|place| of(place, Manifest::units)).collect();
    for (manager, names) in &units {
        let id = if r.purpose == Purpose::Update {
            "plugin-confirm-new-services"
        } else {
            "plugin-confirm-services"
        };
        let differs = units.iter().any(|(_, other)| other != names);
        add(id, names.clone(), differs.then(|| (*manager).into()));
    }
    let themes: Vec<_> = Theme::preview(b).into_iter().map(|theme| theme.title).collect();
    if !themes.is_empty() {
        add("plugin-confirm-theme", list(&themes, lang), None);
    }
    for command in &m.commands {
        add("plugin-confirm-command", visible(&command.command), Some(local(&command.name, lang)));
    }
    let permitted = |permission: &String| {
        let old: Vec<_> = r.places.iter().map(known).collect();
        !old.is_empty() && old.iter().all(|old| old.as_ref().is_some_and(|old| old.permissions.contains(permission)))
    };
    let script = b.scripts().then(|| PluginTerm {
        label: say("plugin-confirm-script", &[], lang),
        text: SCRIPT.into(),
        note: None,
        mono: true,
        warn: false,
    });
    let new = m.permissions.iter().filter(|permission| !permitted(permission));
    effects.extend(new.filter_map(|permission| granted(permission, lang)));
    effects.extend(script);
    effects
}

pub(crate) fn granted(permission: &str, lang: &str) -> Option<PluginTerm> {
    let id = match permission {
        "network" => "plugin-confirm-network",
        "docker" => "plugin-confirm-docker",
        "system-files" => "plugin-confirm-system-files",
        "users" => "plugin-confirm-users",
        "scheduled" => "plugin-confirm-scheduled",
        _ => return None,
    };
    Some(PluginTerm {
        label: say(id, &[], lang),
        text: say("plugin-confirm-declared", &[], lang),
        note: None,
        mono: false,
        warn: false,
    })
}

pub(crate) fn package_files(b: &Bundle, ticket: u64, footer: &'static str, lang: &str) -> PluginFiles {
    PluginFiles {
        ticket,
        title: files_title(&b.package.manifest, lang),
        footer: say(footer, &[], lang),
        files: file_rows(b, None, b.scripts(), lang),
    }
}

struct Old<'a> {
    version: &'a str,
    sha256: &'a str,
    manifest: &'a [u8],
    scripts: Option<&'a BTreeMap<String, String>>,
    bundle: Option<&'a Bundle>,
}

impl<'a> Old<'a> {
    fn of(b: &'a Bundle) -> Self {
        Self {
            version: &b.package.manifest.version,
            sha256: &b.sha256,
            manifest: &b.package.manifest_json,
            scripts: None,
            bundle: Some(b),
        }
    }

    fn at(place: &'a Place) -> Option<Self> {
        let r = place.release?;
        Some(Self {
            version: &r.version,
            sha256: &r.sha256,
            manifest: r.manifest.as_bytes(),
            scripts: Some(&r.files),
            bundle: place.old.as_deref(),
        })
    }

    fn mark(&self, path: &str, new: &[u8]) -> &'static str {
        let same = |same| if same { "plugin-confirm-file-same" } else { "plugin-confirm-file-changed" };
        if path == MANIFEST {
            return same(self.manifest == new);
        }
        if let Some(b) = self.bundle {
            return data(b, path).map_or("plugin-confirm-file-new", |old| same(old == new));
        }
        match self.scripts.and_then(|files| files.get(path)) {
            Some(old) => same(*old == sha256(new)),
            None if matches!(path, SCRIPT | CLIENT_SCRIPT) => "plugin-confirm-file-new",
            None => UNKNOWN,
        }
    }

    fn gone(&self, b: &Bundle) -> usize {
        let missing = |old: &str| files(b).all(|(path, _)| path != old);
        match self.bundle {
            Some(old) => files(old).filter(|(path, _)| missing(path)).count(),
            None => self.scripts.into_iter().flat_map(BTreeMap::keys).filter(|path| missing(path)).count(),
        }
    }
}

fn file_rows(b: &Bundle, old: Option<&Old>, scripts: bool, lang: &str) -> Vec<PluginFileRow> {
    let m = &b.package.manifest;
    let mut rows: Vec<(u8, PluginFileRow)> = files(b)
        .enumerate()
        .map(|(index, (path, data))| {
            let (place, role) = match path {
                SCRIPT => (0, Some("plugin-confirm-role-server")),
                MANIFEST => (2, Some("plugin-confirm-role-manifest")),
                _ if m.sources.iter().any(|source| source.key == path) => (3, Some("plugin-confirm-role-key")),
                CLIENT_SCRIPT if scripts => (4, Some("plugin-confirm-role-ui-loaded")),
                CLIENT_SCRIPT => (4, Some("plugin-confirm-role-ui")),
                _ if m.themes.iter().any(|theme| theme == path) => (5, Some("plugin-confirm-role-theme")),
                "icon.svg" => (6, Some("plugin-confirm-role-icon")),
                _ if path.ends_with(".js") => (1, scripts.then_some("plugin-confirm-role-module")),
                _ => (7, scripts.then_some("plugin-confirm-role-other")),
            };
            let mark = old.map(|old| old.mark(path, data));
            let row = PluginFileRow {
                index: index as u32,
                path: visible(path),
                size: bytes(data.len() as u64),
                role: role.map(|id| say(id, &[], lang)).unwrap_or_default(),
                mark: mark.map(|id| say(id, &[], lang)),
                changed: matches!(mark, Some("plugin-confirm-file-changed" | "plugin-confirm-file-new")),
            };
            (place, row)
        })
        .collect();
    rows.sort_by_key(|(place, _)| *place);
    rows.into_iter().map(|(_, row)| row).collect()
}

fn compared(b: &Bundle, old: &Old, rows: &[PluginFileRow], lang: &str) -> String {
    let count = |id, n: usize| (n > 0).then(|| say(id, &[("n", &n.to_string())], lang));
    let changed = rows.iter().filter(|f| f.changed).count();
    let unknown = files(b).filter(|(path, data)| old.mark(path, data) == UNKNOWN).count();
    let gone = old.gone(b);
    if old.sha256 != b.sha256 && changed == 0 && unknown == 0 && gone == 0 {
        return say("plugin-confirm-files-differ", &[], lang);
    }
    let parts = [
        Some(say(
            "plugin-confirm-files-compared",
            &[("version", &line(old.version)), ("n", &changed.to_string())],
            lang,
        )),
        count("plugin-confirm-files-unknown", unknown),
        count("plugin-confirm-files-gone", gone),
    ];
    parts.into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

fn files(b: &Bundle) -> impl Iterator<Item = (&str, &[u8])> {
    let rest = b.package.files.iter().map(|f| (f.path.as_str(), f.data.as_slice()));
    std::iter::once((MANIFEST, b.package.manifest_json.as_slice())).chain(rest)
}

fn data<'a>(b: &'a Bundle, path: &str) -> Option<&'a [u8]> {
    files(b).find(|(name, _)| *name == path).map(|(_, data)| data)
}

fn ports(m: &Manifest, places: &[Place], lang: &str) -> (Vec<PluginPortChoice>, Option<String>) {
    let mut ports: BTreeMap<u32, PluginPortChoice> = BTreeMap::new();
    for new in places.iter().flat_map(|place| port_choices(m, place, lang)) {
        let port = ports.entry(new.index).or_insert_with(|| new.clone());
        port.offered |= new.offered;
        if port.detail != new.detail {
            let port_of = &m.ports[new.index as usize];
            port.detail = port_name(port_of.port, port_of.protocol);
        }
    }
    let ports: Vec<_> = ports.into_values().collect();
    let note = |place: &Place| match place.firewall {
        None => Some("plugin-confirm-ports-unread"),
        Some(f) if f.kind.is_none() => Some("plugin-confirm-ports-none"),
        Some(f) if !f.enabled => Some("plugin-confirm-ports-off"),
        Some(f) if !f.can_edit_rules => Some("plugin-confirm-ports-read-only"),
        Some(_) => None,
    };
    let shown = !ports.is_empty() && ports.iter().all(|port| !port.offered);
    let note = places.iter().find_map(note).filter(|_| shown);
    (ports, note.map(|id| say(id, &[], lang)))
}

fn port_choices(m: &Manifest, place: &Place, lang: &str) -> Vec<PluginPortChoice> {
    let firewall = place.firewall;
    let known = place.release.and_then(manifest).map(|old| old.ports).unwrap_or_default();
    let same = |a: &Port, b: &Port| (a.port, a.protocol) == (b.port, b.protocol);
    let ports = m.ports.iter().enumerate().filter(|(_, port)| !known.iter().any(|old| same(old, port)));
    ports
        .map(|(index, port)| {
            let found = firewall.map(|f| port_state(f, port.port, port.protocol));
            let name = port_name(port.port, port.protocol);
            PluginPortChoice {
                index: index as u32,
                label: local(&port.label, lang),
                detail: match found.as_ref().and_then(|(state, rule)| open_text(*state, rule.as_ref(), lang)) {
                    Some(open) => format!("{name} · {open}"),
                    None => name,
                },
                offered: found.is_some_and(|(state, _)| matches!(state, PortState::Closed | PortState::Unknown))
                    && firewall.is_some_and(|f| f.kind.is_some() && f.enabled && f.can_edit_rules),
            }
        })
        .collect()
}

pub(crate) fn admit_file(b: &Bundle, installed: Option<&InstalledPlugin>, manager: Option<Installer>, agent: &str) -> Result<(), PluginFault> {
    let m = &b.package.manifest;
    if let Some(state @ (PluginState::Damaged | PluginState::UninstallFailed)) = installed.map(|p| p.state) {
        return Err(PluginFault::State { state: Some(state) });
    }
    if newer(&m.agent, agent) {
        return Err(PluginFault::Unsupported {
            reason: PluginUnsupported::AgentVersion { needs: m.agent.clone() },
        });
    }
    if !manager.is_some_and(|manager| m.managers().contains(&manager_name(manager))) {
        return Err(PluginFault::Unsupported {
            reason: PluginUnsupported::PackageManager,
        });
    }
    match installed.and_then(|p| p.current.as_ref().or(p.target.as_ref())) {
        Some(r) if newer(&r.version, &m.version) => Err(PluginFault::Older { installed: r.version.clone() }),
        Some(r) if r.source == PluginSource::Official => Err(PluginFault::Official),
        _ => Ok(()),
    }
}

#[cfg(test)]
thread_local! {
    pub(crate) static FILE_RENDERS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[derive(Default)]
pub(crate) struct FileReader {
    index: Option<u32>,
    text: String,
}

impl FileReader {
    pub(crate) fn block(&mut self, b: &Bundle, index: u32, offset: u64, limit: u32) -> OutputBlock {
        if self.index != Some(index) {
            *self = Self::default();
            let Some((path, data)) = files(b).nth(index as usize) else {
                return OutputBlock::default();
            };
            #[cfg(test)]
            FILE_RENDERS.set(FILE_RENDERS.get() + 1);
            self.text = if path.ends_with(".js") || path.ends_with(".sh") || data.starts_with(b"#!") || !data.contains(&0) {
                visible_bytes(data)
            } else {
                let size = bytes(data.len() as u64);
                say("plugin-confirm-binary", &[("size", &size), ("sha256", &sha256(data))], current_tag())
            };
            self.index = Some(index);
        }
        let text = &self.text;
        let start = (offset as usize).min(text.len());
        let end = start.saturating_add(limit as usize).min(text.len());
        OutputBlock {
            next: end as u64,
            bytes: text.as_bytes()[start..end].to_vec(),
            ..OutputBlock::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::official::embedded;
    use super::super::ports::tests::{rule, view};
    use super::super::testing::{KEY, LANGUAGES, bundle, manifest};
    use super::*;
    use rokan_core::collect::manage::{FirewallKind, RuleAction, RuleProtocol};
    use rokan_core::collect::plugins::PluginRelease;
    use serde_json::json;

    fn redis() -> &'static Bundle {
        embedded().iter().find(|b| b.package.manifest.id == "redis").unwrap()
    }

    fn whole(b: &Bundle, index: u32, step: u32) -> String {
        let (mut text, mut offset) = (vec![], 0);
        let mut reader = FileReader::default();
        loop {
            let block = reader.block(b, index, offset, step);
            assert_eq!((block.first, block.truncated), (0, false));
            if block.bytes.is_empty() {
                return String::from_utf8(text).unwrap();
            }
            assert_eq!(block.next, offset + block.bytes.len() as u64);
            text.extend(block.bytes);
            offset = block.next;
        }
    }

    const APT: Place = Place {
        manager: Some(Installer::Apt),
        firewall: None,
        release: None,
        old: None,
        version: None,
    };

    fn ask<'a>(bundle: &'a Bundle, purpose: Purpose, places: &'a [Place<'a>]) -> Request<'a> {
        Request {
            bundle,
            file: (bundle.origin == PluginSource::File).then_some("de\u{202e}mo.tar.gz"),
            purpose,
            places,
            replaced: None,
            chosen: Some(places.len() as u32),
        }
    }

    fn installing(b: &Bundle, place: Place, lang: &str) -> PluginConfirm {
        review(&ask(b, Purpose::Install, &[place]), 0, 0, lang)
    }

    fn release(version: &str, manifest: &str) -> PluginRelease {
        PluginRelease {
            version: version.into(),
            source: PluginSource::Official,
            sha256: "00".into(),
            manifest: manifest.into(),
            files: BTreeMap::new(),
            scripts_ok: true,
            source_version: None,
        }
    }

    fn terms(terms: &[PluginTerm]) -> Vec<(&str, &str, &str, bool, bool)> {
        terms
            .iter()
            .map(|t| (t.label.as_str(), t.text.as_str(), t.note.as_deref().unwrap_or_default(), t.mono, t.warn))
            .collect()
    }

    #[test]
    fn redis_review_lists_effects() {
        let view = review(&ask(redis(), Purpose::Install, &[APT]), 7, WAIT, "zh-Hans");
        assert!(waits(redis()) && !view.wide && view.facts.is_empty());
        assert_eq!((view.ticket, view.files.ticket, view.title.as_str()), (7, 7, "安装 Redis"));
        let root = PluginText {
            message: "包含以 root 身份运行的脚本".into(),
            detail: Some("脚本在所选主机上运行，Rokan 不限制脚本的行为。".into()),
        };
        assert_eq!(view.warnings, [root]);
        assert_eq!(view.effects_title, "此插件将");
        assert_eq!(
            terms(&view.effects),
            [
                ("安装系统包", "redis-server", "apt", true, false),
                ("启用并启动服务", "redis-server.service", "", true, false),
                ("修改系统配置文件", "由插件声明", "", false, false),
                ("运行脚本", "server.js", "", true, false),
            ]
        );
        assert_eq!((view.files_note.as_str(), view.files.title.as_str()), ("6", "Redis 1.1.0 的文件"));
        let rows: Vec<_> = view.files.files.iter().map(|f| (f.index, f.path.as_str(), f.role.as_str())).collect();
        assert_eq!(
            rows,
            [
                (4, "server.js", "在主机上以 root 运行：安装、更新、卸载、读取页面数据、执行操作"),
                (0, "plugin.json", "清单：系统包、服务、端口和页面"),
                (2, "redis-deb.asc", "软件源的公钥"),
                (3, "redis-rpm.asc", "软件源的公钥"),
                (
                    5,
                    "ui.js",
                    "在本机运行，不能访问网络、文件和凭据；此版本不使用。由脚本加载时在主机上以 root 运行"
                ),
                (1, "icon.svg", "图标"),
            ]
        );
        assert_eq!(rows.len(), redis().package.files.len() + 1);
        assert!(view.files.files.iter().all(|f| f.size.ends_with('B') && f.mark.is_none() && !f.changed));
        assert_eq!(whole(redis(), 4, 1000).into_bytes(), redis().package.files[3].data);

        assert_eq!(view.spoken_action, "安装到 1 台主机");
        assert_eq!(
            view.spoken.as_deref(),
            Some("包含以 root 身份运行的脚本\n脚本在所选主机上运行，Rokan 不限制脚本的行为。\n3 秒后可以确认")
        );
        for (left, footer, action, ready) in [
            (3, Some("3 秒后可以确认"), "安装到 1 台主机（3）", false),
            (1, Some("1 秒后可以确认"), "安装到 1 台主机（1）", false),
            (0, None, "安装到 1 台主机", true),
        ] {
            let view = review(&ask(redis(), Purpose::Install, &[APT]), 7, left, "zh-Hans");
            assert_eq!((view.footer.as_deref(), view.action.as_str(), view.ready), (footer, action, ready));
        }
        let nowhere = Request {
            chosen: Some(0),
            ..ask(redis(), Purpose::Install, &[APT])
        };
        for left in [3, 0] {
            let nowhere = review(&nowhere, 7, left, "zh-Hans");
            assert_eq!((nowhere.footer.as_deref(), nowhere.action.as_str(), nowhere.ready), (None, "安装", false));
        }

        let dnf = Place {
            manager: Some(Installer::Dnf),
            ..APT
        };
        let dnf = installing(redis(), dnf, "en");
        assert_eq!(
            terms(&dnf.effects)[..2],
            [
                ("Install system packages", "valkey", "dnf", true, false),
                ("Enable and start services", "valkey.service", "", true, false)
            ]
        );
    }

    #[test]
    fn replacement_names_previous_identity() {
        let b = bundle(manifest(json!({"author":"New"})), &[], PluginSource::File);
        let old = manifest(json!({"name":{"en":"Old"}})).to_string();
        let place = Place {
            release: Some(&release("1.0.0", &old)),
            ..APT
        };
        let view = review(&ask(&b, Purpose::Update, &[place]), 0, 0, "zh-Hans");
        assert!(view.spoken.unwrap().contains("将替换已安装的「Old」（Someone）"));
    }

    #[test]
    fn update_lists_only_new_units() {
        let b = bundle(
            manifest(json!({"version":"2.0.0","services":[{"unit":"old.service"},{"unit":"new.service"}]})),
            &[],
            PluginSource::File,
        );
        let old = manifest(json!({"services":[{"unit":"old.service"}]})).to_string();
        let place = Place {
            release: Some(&release("1.0.0", &old)),
            ..APT
        };
        let view = review(&ask(&b, Purpose::Update, &[place]), 0, 0, "en");
        assert!(view.effects.iter().any(|e| e.text == "new.service"));
    }

    #[test]
    fn local_id_survives_an_invisible_name() {
        let b = bundle(manifest(json!({"name":{"en":"\u{200b}"}})), &[], PluginSource::File);
        let view = installing(&b, APT, "en");
        assert!(view.title.contains("demo") && view.facts.iter().any(|f| f.text == "demo"));
    }

    #[test]
    fn scripts_and_non_binary_files_mark_invalid_bytes() {
        for (path, data) in [("a.sh", b"a\xff\0".as_slice()), ("tool", b"#!\xff\0"), ("notes", b"hi\xff")] {
            let b = bundle(manifest(json!({})), &[(path, data)], PluginSource::File);
            assert!(whole(&b, 1, 4).contains("⟨0xFF⟩"));
        }
    }

    #[test]
    fn effects_name_only_what_happens() {
        let more = json!({
            "packages": {"apt": []},
            "services": [{"unit": {"apt": "a.service", "dnf": "b.service"}}, {"unit": "a.service"}, {"from": "units"}],
            "queries": [{"id": "units", "label": {"en": "Units"}, "columns": [{"id": "unit", "label": {"en": "Unit"}, "chars": "a-z.", "max": 9}]}],
            "permissions": ["network", "docker", "users", "scheduled"],
        });
        let b = bundle(manifest(more), &[], PluginSource::Official);
        let view = installing(&b, APT, "en");
        let declared = ["Download from the network", "Use Docker", "Create system users", "Add scheduled tasks"]
            .map(|label| (label, "declared by the plugin", "", false, false));
        assert_eq!(terms(&view.effects)[0], ("Enable and start services", "a.service", "", true, false));
        assert_eq!(terms(&view.effects)[1..], declared);
    }

    #[test]
    fn scriptless_official_does_not_wait() {
        let files: [(&str, &[u8]); 2] = [("ui.js", b"export function f() {}"), ("lib/a.js", b"")];
        let b = bundle(manifest(json!({})), &files, PluginSource::Official);
        let view = installing(&b, APT, "zh-Hans");
        assert!(!waits(&b) && !view.wide && view.ready);
        assert_eq!(
            (view.footer.as_deref(), view.action.as_str(), view.spoken),
            (Some("不包含脚本"), "安装到 1 台主机", None)
        );
        assert!(view.warnings.is_empty() && view.effects.is_empty());
        let role = |path: &str| view.files.files.iter().find(|f| f.path == path).unwrap().role.as_str();
        assert_eq!(role("lib/a.js"), "", "nothing on the host loads a script without server.js");
        assert!(!role("ui.js").contains("root"));
    }

    #[test]
    fn a_package_from_a_file_waits_with_or_without_scripts() {
        for (files, scripts) in [
            (&[][..], false),
            (&[("server.js", b"".as_slice()), ("lib/a.js", b""), ("ui.js", b""), ("run.sh", b"")], true),
        ] {
            let b = bundle(manifest(json!({})), files, PluginSource::File);
            let view = review(&ask(&b, Purpose::Install, &[APT]), 0, WAIT, "zh-Hans");
            assert_eq!((waits(&b), view.ready, view.warnings.len()), (true, false, 1 + usize::from(scripts)));
            assert_eq!(
                terms(&view.facts),
                [
                    ("文件", "demo.tar.gz", "", true, false),
                    ("版本", "1.0.0", "", true, false),
                    ("作者", "Someone", "", false, false),
                    ("来源", "本地文件", "", false, true),
                    ("插件 ID", "demo", "", true, false)
                ]
            );
            assert_eq!(view.warnings[0].message, "来自本地文件，未经 Rokan 审核，风险自行承担");
            assert_eq!(view.warnings[0].detail.as_deref(), Some("作者、权限和说明均由插件自行声明，Rokan 未核实。"));
            let spoken = view.spoken.clone().unwrap();
            assert!(spoken.starts_with("来自本地文件") && spoken.ends_with("3 秒后可以确认"), "{spoken}");
            assert_eq!(spoken.contains("root"), scripts);
            let rows: Vec<_> = view.files.files.iter().map(|f| (f.path.as_str(), f.role.contains("root"))).collect();
            match scripts {
                true => assert_eq!(
                    rows,
                    [
                        ("server.js", true),
                        ("lib/a.js", true),
                        ("plugin.json", false),
                        ("ui.js", true),
                        ("run.sh", false)
                    ]
                ),
                false => assert_eq!(rows, [("plugin.json", false)]),
            }
            let view = installing(&b, APT, "zh-Hans");
            assert_eq!((view.ready, view.footer.as_deref()), (true, (!scripts).then_some("不包含脚本")));
        }
    }

    #[test]
    fn update_marks_known_hashes_only() {
        let files: [(&str, &[u8]); 4] = [("server.js", b"new"), ("ui.js", b"same"), ("lib/a.js", b"a"), ("icon.svg", b"<svg/>")];
        let ports = json!([{"port": 1, "protocol": "tcp", "label": {"en": "Old"}}, {"port": 1, "protocol": "udp", "label": {"en": "New"}}]);
        let new = json!({"version": "1.1.0", "services": [{"unit": "a.service"}], "packages": {"apt": ["a", "b"]}, "ports": ports});
        let b = bundle(manifest(new), &files, PluginSource::Official);
        let view = |purpose, version: &str, manifest: &str, files: &BTreeMap<String, String>| {
            let release = PluginRelease {
                files: files.clone(),
                ..release(version, manifest)
            };
            let place = Place {
                release: Some(&release),
                ..APT
            };
            review(&ask(&b, purpose, &[place]), 0, 0, "zh-Hans")
        };
        let mark = |view: &PluginConfirm, path: &str| {
            let row = view.files.files.iter().find(|f| f.path == path).unwrap();
            (row.mark.clone().unwrap(), row.changed)
        };
        let (changed, same, unknown) = (("已更改".into(), true), ("未更改".into(), false), ("无法比较".into(), false));

        let old = BTreeMap::from([("server.js".into(), sha256(b"old")), ("ui.js".into(), sha256(b"same"))]);
        let declared = manifest(json!({"ports": [{"port": 1, "protocol": "tcp", "label": {"en": "Old"}}]})).to_string();
        let update = view(Purpose::Update, "1.0.0", &declared, &old);
        assert_eq!(
            (update.title.as_str(), update.spoken_action.as_str(), update.effects_title.as_str()),
            ("更新 Demo", "更新 1 台主机", "此次更新将")
        );
        assert!(update.wide && update.facts.is_empty());
        assert_eq!(
            terms(&update.effects),
            [
                ("安装系统包", "a、b", "apt", true, false),
                ("新增服务", "a.service", "", true, false),
                ("运行脚本", "server.js", "", true, false)
            ]
        );
        assert_eq!(update.files_note, "与 1.0.0 相比，已更改 2 · 无法比较 2");
        assert_eq!(
            [mark(&update, "server.js"), mark(&update, "plugin.json"), mark(&update, "ui.js")],
            [changed.clone(), changed, same.clone()]
        );
        assert_eq!([mark(&update, "lib/a.js"), mark(&update, "icon.svg")], [unknown.clone(), unknown]);
        assert_eq!(update.ports.iter().map(|p| (p.index, p.label.as_str())).collect::<Vec<_>>(), [(1, "New")]);

        let old = BTreeMap::from([("server.js".into(), sha256(b"new"))]);
        let own = std::str::from_utf8(&b.package.manifest_json).unwrap();
        let again = view(Purpose::Reinstall, "1.1.0", own, &old);
        assert_eq!((again.title.as_str(), again.effects_title.as_str()), ("重新安装 Demo", "此插件将"));
        assert_eq!(terms(&again.effects)[1].0, "启用并启动服务", "the agent runs an installation again");
        assert_eq!(
            [mark(&again, "server.js"), mark(&again, "plugin.json"), mark(&again, "ui.js")],
            [same.clone(), same, ("新增".into(), true)]
        );
        assert_eq!((again.files_note.as_str(), again.ports.len()), ("与 1.1.0 相比，已更改 1 · 无法比较 2", 0));
        let unreadable = view(Purpose::Update, "1.0.0", "{", &old);
        assert_eq!(unreadable.ports.len(), 2);

        let whole = bundle(manifest(json!({})), &[("server.js", b"new")], PluginSource::Official);
        let module = bundle(manifest(json!({})), &[("server.js", b"new"), ("lib/a.js", b"a")], PluginSource::Official);
        let manifest = std::str::from_utf8(&whole.package.manifest_json).unwrap();
        for (sha256, files, note) in [
            (&whole.sha256, json!({"server.js": sha256(b"new")}), "与 1.0.0 相比，已更改 0"),
            (&module.sha256, json!({"server.js": sha256(b"new")}), "包内容有变化，无法逐个比较"),
            (
                &module.sha256,
                json!({"server.js": sha256(b"new"), "ui.js": "00"}),
                "与 1.0.0 相比，已更改 0 · 已移除 1",
            ),
        ] {
            let release = PluginRelease {
                sha256: sha256.clone(),
                files: serde_json::from_value(files).unwrap(),
                ..release("1.0.0", manifest)
            };
            let place = Place {
                release: Some(&release),
                ..APT
            };
            let view = review(&ask(&whole, Purpose::Update, &[place]), 0, 0, "zh-Hans");
            assert_eq!(view.files_note, note);
        }
    }

    #[test]
    fn several_hosts_are_told_apart_only_where_they_differ() {
        let source = |key: &str| {
            json!({"version": "1.1.0", "packages": {"apt": ["demo"], "dnf": ["demo"]}, "services": [{"unit": "demo.service"}], "sources": [{
                "manager": "apt", "url": "https://apt.example.com/x", "key": key, "suite": "{release}", "component": "main",
                "releases": {"noble": ["18"]}, "packages": ["demo-{version}"], "take": ["demo-{version}"]
            }]})
        };
        let with = |key: &str, data: &[u8]| bundle(manifest(source(key)), &[(key, data)], PluginSource::Official);
        let b = with("key.asc", KEY);
        let official = Place { version: Some("18"), ..APT };
        let dnf = Place {
            manager: Some(Installer::Dnf),
            ..APT
        };
        let view = review(&ask(&b, Purpose::Install, &[official.clone(), APT, dnf, official.clone()]), 0, 0, "zh-Hans");
        assert_eq!(view.action, "安装到 4 台主机");
        assert_eq!(
            terms(&view.effects),
            [
                ("添加软件源", "apt.example.com", "签名密钥随插件提供", true, false),
                ("安装系统包", "demo-18", "apt", true, false),
                ("安装系统包", "demo", "apt", true, false),
                ("安装系统包", "demo", "dnf", true, false),
                ("启用并启动服务", "demo.service", "", true, false),
            ]
        );

        let changed = with("key.asc", &[KEY, b"\n"].concat());
        let renamed = with("other.asc", KEY);
        let installed = std::str::from_utf8(&b.package.manifest_json).unwrap();
        let release = release("1.0.0", installed);
        for (name, new, old, version, said) in [
            ("another key", &changed, Some(&b), Some("18"), true),
            ("the same key", &b, Some(&b), Some("18"), false),
            ("the source is not used", &changed, Some(&b), None, false),
            ("nobody can tell", &changed, None, Some("18"), false),
            ("another file", &renamed, None, Some("18"), true),
            ("the same key in another file", &renamed, Some(&b), Some("18"), false),
        ] {
            let place = Place {
                release: Some(&release),
                old: old.cloned(),
                version,
                ..APT
            };
            let view = review(&ask(new, Purpose::Update, &[place]), 0, 0, "zh-Hans");
            let key = ("更换源的密钥", "apt.example.com", "已添加官方源的主机", true, false);
            assert_eq!(terms(&view.effects), if said { vec![key] } else { vec![] }, "{name}");
        }
    }

    #[test]
    fn viewer_shows_hidden_characters() {
        let script = "let a = 1; /*\u{202e}*/\n\t\u{1b}[2J数据\r\nx".repeat(50);
        let files: [(&str, &[u8]); 4] = [
            ("server.js", script.as_bytes()),
            ("lib/a.js", b"/*\xff*/ run()"),
            ("a\u{200b}.txt", b""),
            ("data.bin", b"\xff\x00"),
        ];
        let b = bundle(manifest(json!({})), &files, PluginSource::File);
        let at = |path: &str| 1 + b.package.files.iter().position(|f| f.path == path).unwrap() as u32;
        let shown = "let a = 1; /*⟨U+202E⟩*/\n\t⟨U+001B⟩[2J数据⟨U+000D⟩\nx".repeat(50);
        for step in [7, 1000, u32::MAX] {
            assert_eq!(whole(&b, at("server.js"), step), shown);
        }
        assert_eq!(whole(&b, at("lib/a.js"), 1000), "/*⟨0xFF⟩*/ run()");
        let binary = whole(&b, at("data.bin"), 1000);
        assert!(
            !binary.contains('\n') && binary.contains("2 B") && binary.contains(&sha256(b"\xff\x00")),
            "{binary}"
        );
        assert_eq!(whole(&b, 0, 1000).into_bytes(), b.package.manifest_json);
        assert!(FileReader::default().block(&b, 9, 0, 1000).bytes.is_empty());
        let paths: Vec<_> = installing(&b, APT, "en").files.files.into_iter().map(|f| f.path).collect();
        assert!(paths.contains(&"a⟨U+200B⟩.txt".into()), "{paths:?}");
    }

    #[test]
    fn declared_texts_are_cleaned() {
        let more =
            json!({"name": {"en": "De\u{202e}mo"}, "author": "Some\u{200b}one", "ports": [{"port": 1, "protocol": "tcp", "label": {"en": "P\u{202e}"}}]});
        let view = installing(&bundle(manifest(more), &[], PluginSource::File), APT, "en");
        assert_eq!(
            [&*view.title, &*view.files.title, &*view.ports[0].label],
            ["Install Demo", "Files of Demo 1.0.0", "P"]
        );
        assert_eq!(view.facts[2].text, "Someone");
    }

    #[test]
    fn file_refusals() {
        use PluginSource::{File, Official};
        use PluginState as S;
        let with = |more| bundle(manifest(more), &[], File);
        let demo = with(json!({}));
        let apt = Some(Installer::Apt);
        let unsupported = |reason| Err(PluginFault::Unsupported { reason });
        let state = |state| Err(PluginFault::State { state: Some(state) });
        let older = |installed: &str| Err(PluginFault::Older { installed: installed.into() });
        for (name, b, manager, verdict) in [
            ("new", &demo, apt, Ok(())),
            (
                "old agent",
                &with(json!({"agent": "99.0.0"})),
                apt,
                unsupported(PluginUnsupported::AgentVersion { needs: "99.0.0".into() }),
            ),
            (
                "other manager",
                &with(json!({"packages": {"dnf": ["a"]}})),
                apt,
                unsupported(PluginUnsupported::PackageManager),
            ),
            ("no manager", &demo, None, unsupported(PluginUnsupported::PackageManager)),
        ] {
            assert_eq!(admit_file(b, None, manager, "0.1.1"), verdict, "{name}");
        }
        for (name, current, target, at, verdict) in [
            ("same version", Some(("1.0.0", File)), None, S::Installed, Ok(())),
            ("newer", Some(("0.9.9", File)), None, S::Installed, Ok(())),
            ("older", Some(("1.0.1", File)), None, S::Installed, older("1.0.1")),
            ("older than a failed one", None, Some(("1.0.1", File)), S::InstallFailed, older("1.0.1")),
            (
                "only the failed update was newer",
                Some(("1.0.0", File)),
                Some(("1.0.1", File)),
                S::UpdateFailed,
                Ok(()),
            ),
            ("from a newer app", Some(("0.9.0", Official)), None, S::Installed, Err(PluginFault::Official)),
            (
                "a failed one from a newer app",
                None,
                Some(("0.9.0", Official)),
                S::InstallFailed,
                Err(PluginFault::Official),
            ),
            ("half removed", Some(("1.0.0", File)), None, S::UninstallFailed, state(S::UninstallFailed)),
            ("damaged", None, None, S::Damaged, state(S::Damaged)),
        ] {
            let release = |(version, source): (&str, PluginSource)| PluginRelease {
                version: version.into(),
                source,
                sha256: String::new(),
                manifest: String::new(),
                files: BTreeMap::new(),
                scripts_ok: false,
                source_version: None,
            };
            let installed = InstalledPlugin {
                id: "demo".into(),
                current: current.map(release),
                target: target.map(release),
                state: at,
                step: None,
                failure: None,
                adopted: false,
                added: vec![],
                uninstall: None,
                output: None,
            };
            assert_eq!(admit_file(&demo, Some(&installed), apt, "0.1.1"), verdict, "{name}");
        }
    }

    #[test]
    fn ports_are_offered_only_when_openable() {
        let tcp = Some(RuleProtocol::Tcp);
        let ufw = |entries| view(Some(FirewallKind::Ufw), entries);
        let (mut off, mut fixed) = (ufw(vec![]), ufw(vec![]));
        off.enabled = false;
        fixed.can_edit_rules = false;
        for (name, firewall, offered, detail, note) in [
            ("not read", None, false, "6379/TCP", Some("not known yet")),
            ("no firewall", Some(view(None, vec![])), false, "6379/TCP", Some("no firewall")),
            ("disabled", Some(off), false, "6379/TCP", Some("is off")),
            ("read-only", Some(fixed), false, "6379/TCP", Some("cannot be changed")),
            ("closed", Some(ufw(vec![])), true, "6379/TCP", None),
            (
                "open",
                Some(ufw(vec![rule(RuleAction::Allow, &[(6379, 6379)], tcp, None)])),
                false,
                "6379/TCP · Open",
                None,
            ),
            (
                "one source",
                Some(ufw(vec![rule(RuleAction::Allow, &[(6379, 6379)], tcp, Some("10.0.0.0/8"))])),
                false,
                "6379/TCP · Open to 10.0.0.0/8",
                None,
            ),
            (
                "some refused, then all allowed",
                Some(ufw(vec![
                    rule(RuleAction::Deny, &[(6379, 6379)], tcp, Some("10.0.0.0/8")),
                    rule(RuleAction::Allow, &[(6379, 6379)], tcp, None),
                ])),
                true,
                "6379/TCP · Cannot be determined",
                None,
            ),
        ] {
            let place = Place {
                firewall: firewall.as_ref(),
                ..APT
            };
            let view = installing(redis(), place, "en");
            let expected = PluginPortChoice {
                index: 0,
                label: "Redis".into(),
                detail: detail.into(),
                offered,
            };
            assert_eq!(view.ports, [expected], "{name}");
            assert_eq!(view.ports_note.is_some(), note.is_some(), "{name}");
            assert!(view.ports_note.unwrap_or_default().contains(note.unwrap_or_default()), "{name}");
        }
        let none = installing(&bundle(manifest(json!({})), &[], PluginSource::Official), APT, "en");
        assert_eq!((none.ports, none.ports_note), (vec![], None));
    }

    #[test]
    fn every_language_names_root() {
        for lang in LANGUAGES {
            let view = review(&ask(redis(), Purpose::Install, &[APT]), 0, WAIT, lang);
            let texts = [&view.warnings[0].message, &view.files.files[0].role, view.spoken.as_ref().unwrap()];
            assert!(texts.iter().all(|text| text.contains("root")), "{lang}");
            let ui = view.files.files.iter().find(|f| f.path == "ui.js").unwrap();
            assert!(ui.role.contains("root"), "{lang}: a script can load it on the host");
        }
    }
}
