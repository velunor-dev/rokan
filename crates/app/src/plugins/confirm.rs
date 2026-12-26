//! What an installation or update asks consent for, computed from the package itself: the same `Bundle` is uploaded.
//! WAIT applies only to server scripts. Local packages always keep their source warning.
//! An update installs the packages of the list that are missing and neither starts nor enables a service, so newly declared services are listed separately.
//! Services a query reports are only shown on the plugin's page; the lifecycle never touches them.
//! The agent returns the installed manifest and the hashes of `server.js` and `ui.js`; of any other file nobody can
//! tell whether an update changes it, and its mark says so. Ports are listed when the installed release did not
//! declare them: those it did are on the plugin's page already.
//! Only the package hash shows that a file without a hash of its own, such as a module, is gone.
//! `admit_file` lets a plugin with a task under way pass: only the agent knows whether the task still runs.
//! A script can run or read any file of the package, so every file without a role of its own says that.
//! The viewer shows a script whole whatever its bytes: the engine takes a file that is not UTF-8, so calling such a
//! script «not a text file» would hide what runs. Bytes that are not UTF-8 are marked like hidden characters.
//! A dialog keeps the display text of one file. Offsets address bytes in that text. The index in each
//! PluginFileRow identifies the file regardless of display order. The role may be empty.

use std::collections::BTreeMap;

use rokan_core::collect::newer;
use rokan_core::collect::plugins::{InstalledPlugin, PluginFault, PluginSource, PluginState, PluginUnsupported};
use rokan_core::collect::sites::Installer;
use rokan_plugin_core::manifest::{Manifest, Port};

use super::official::{Bundle, official, sha256};
use super::ports::{PortState, open_text, port_name, port_state};
use super::text::{line, local, visible, visible_bytes};
use super::{PluginText, manager_name, say};
use crate::format::bytes;
use crate::i18n::{current_tag, list};
use crate::manage::{FirewallView, OutputBlock};

pub const WAIT: u32 = 3;

const SCRIPT: &str = "server.js";
const CLIENT_SCRIPT: &str = "ui.js";
const MANIFEST: &str = "plugin.json";
const UNKNOWN: &str = "plugin-confirm-file-unknown";

/// A labelled fact or effect. `note` is quiet and follows `text`, after « · » when there is a text.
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

/// `wide`: it has scripts. The countdown changes `footer`, `action` and `ready` only.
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

pub(crate) struct Installed<'a> {
    pub version: &'a str,
    pub sha256: &'a str,
    pub manifest: &'a str,
    pub files: &'a BTreeMap<String, String>,
}

pub(crate) struct Review {
    pub view: PluginConfirm,
    pub wait: bool,
}

pub(crate) fn review(
    b: &Bundle,
    (host, file): (&str, Option<&str>),
    installed: Option<&Installed>,
    manager: Installer,
    firewall: Option<&FirewallView>,
    lang: &str,
) -> Review {
    let m = &b.package.manifest;
    let scripts = b.scripts();
    let local_file = b.origin == PluginSource::File;
    let wait = scripts;
    let (name, host) = (crate::plugins::text::name(m, lang), line(host));
    let version = line(&m.version);
    let update = installed.is_some_and(|i| i.version != m.version);
    let (title, action, effects_title) = match installed {
        None => ("plugin-confirm-title-install", "plugin-confirm-install", "plugin-confirm-will-install"),
        Some(_) if update => ("plugin-confirm-title-update", "plugin-confirm-update", "plugin-confirm-will-update"),
        Some(_) => ("plugin-confirm-title-reinstall", "plugin-confirm-reinstall", "plugin-confirm-will-install"),
    };

    let previous = installed.and_then(|old| Manifest::from_json(old.manifest.as_bytes()).ok());
    let mut warnings = Vec::new();
    if let Some(old) = &previous
        && (old.name != m.name || old.author != m.author)
    {
        let old_name = super::text::name(old, lang);
        warnings.push(PluginText {
            message: say("plugin-confirm-replaces", &[("name", &old_name), ("author", &line(&old.author))], lang),
            detail: None,
        });
    }
    if local_file {
        warnings.push(PluginText {
            message: say("plugin-confirm-warn-local", &[], lang),
            detail: Some(say("plugin-confirm-warn-local-detail", &[], lang)),
        });
    }
    if scripts {
        warnings.push(PluginText {
            message: say("plugin-confirm-warn-root", &[], lang),
            detail: Some(say("plugin-confirm-warn-root-detail", &[("host", &host)], lang)),
        });
    }
    let spoken = (!warnings.is_empty()).then(|| {
        let warnings = warnings.iter().flat_map(|w| [Some(w.message.clone()), w.detail.clone()]).flatten();
        warnings.chain(wait.then(|| waiting(WAIT, lang))).collect::<Vec<_>>().join("\n")
    });

    let files = file_rows(b, installed, scripts, lang);
    let ports = port_choices(m, installed, firewall, lang);
    let mut view = PluginConfirm {
        ticket: 0,
        title: say(title, &[("name", &name)], lang),
        wide: scripts,
        facts: facts(b, &host, file, installed.filter(|_| update), lang),
        warnings,
        effects_title: say(effects_title, &[], lang),
        effects: effects(m, manager, update, previous.as_ref(), scripts, lang),
        ports_note: if ports.is_empty() { None } else { ports_note(firewall, lang) },
        ports,
        files_note: match installed {
            None => files.len().to_string(),
            Some(i) => compared(b, i, &files, lang),
        },
        files: PluginFiles {
            ticket: 0,
            title: say("plugin-confirm-files-title", &[("name", &name), ("version", &version)], lang),
            footer: say("plugin-confirm-files-footer", &[], lang),
            files,
        },
        footer: None,
        action: String::new(),
        spoken_action: say(action, &[], lang),
        ready: false,
        spoken,
    };
    count_down(&mut view, if wait { WAIT } else { 0 }, lang);
    Review { view, wait }
}

fn ports_note(firewall: Option<&FirewallView>, lang: &str) -> Option<String> {
    let id = match firewall {
        None => "plugin-confirm-ports-unread",
        Some(f) if f.kind.is_none() => "plugin-confirm-ports-none",
        Some(f) if !f.enabled => "plugin-confirm-ports-off",
        Some(f) if !f.can_edit_rules => "plugin-confirm-ports-read-only",
        Some(_) => return None,
    };
    Some(say(id, &[], lang))
}

fn waiting(left: u32, lang: &str) -> String {
    say("plugin-confirm-wait", &[("seconds", &left.to_string())], lang)
}

fn facts(b: &Bundle, host: &str, file: Option<&str>, from: Option<&Installed>, lang: &str) -> Vec<PluginTerm> {
    let m = &b.package.manifest;
    let term = |id, text: String| PluginTerm {
        label: say(id, &[], lang),
        text,
        ..PluginTerm::default()
    };
    let version = match from {
        Some(from) => format!("{} → {}", line(from.version), line(&m.version)),
        None => line(&m.version),
    };
    let (source, warn) = match b.origin {
        PluginSource::Official => ("plugin-confirm-official", false),
        PluginSource::File => ("plugin-confirm-local", true),
    };
    let mut facts = vec![
        term("plugin-confirm-host", host.into()),
        PluginTerm {
            mono: true,
            ..term("plugin-confirm-version", version)
        },
        term("plugin-confirm-author", line(&m.author)),
        PluginTerm {
            warn,
            ..term("plugin-confirm-source", say(source, &[], lang))
        },
    ];
    facts.extend(file.map(|file| PluginTerm {
        mono: true,
        ..term("plugin-confirm-file", line(file))
    }));
    if b.origin == PluginSource::File {
        facts.push(PluginTerm {
            mono: true,
            ..term("plugin-confirm-id", line(&m.id))
        });
    }
    facts
}

fn effects(m: &Manifest, manager: Installer, update: bool, previous: Option<&Manifest>, scripts: bool, lang: &str) -> Vec<PluginTerm> {
    let manager = manager_name(manager);
    let mut effects = Vec::new();
    let mut add = |label: String, names: &[String], note: Option<String>| {
        effects.push(PluginTerm {
            label,
            text: list(names, lang),
            note,
            mono: !names.is_empty(),
            warn: false,
        });
    };
    let packages: Vec<String> = m.packages.get(manager).into_iter().flatten().map(|name| line(name)).collect();
    if !packages.is_empty() {
        let (label, note) = match update {
            true => ("plugin-confirm-packages-check", say("plugin-confirm-packages-missing", &[], lang)),
            false => ("plugin-confirm-packages", manager.into()),
        };
        add(say(label, &[], lang), &packages, Some(note));
    }
    let mut units: Vec<String> = Vec::new();
    for unit in m.services.iter().filter_map(|s| s.unit.as_ref()?.get(manager)).map(line) {
        if !units.contains(&unit) {
            units.push(unit);
        }
    }
    if update && let Some(old) = previous {
        units.retain(|unit| {
            !old.services
                .iter()
                .any(|s| s.unit.as_ref().and_then(|units| units.get(manager)) == Some(unit.as_str()))
        });
    }
    if !units.is_empty() {
        let label = if update { "plugin-confirm-new-services" } else { "plugin-confirm-services" };
        add(say(label, &[], lang), &units, None);
    }
    if update && scripts {
        add(say("plugin-confirm-update-script", &[], lang), &[SCRIPT.into()], None);
    }
    for permission in &m.permissions {
        let label = match permission.as_str() {
            "network" => say("plugin-confirm-network", &[], lang),
            "docker" => say("plugin-confirm-docker", &[], lang),
            "system-files" => say("plugin-confirm-system-files", &[], lang),
            "users" => say("plugin-confirm-users", &[], lang),
            "scheduled" => say("plugin-confirm-scheduled", &[], lang),
            other => line(other),
        };
        add(label, &[], Some(say("plugin-confirm-declared", &[], lang)));
    }
    effects
}

pub(crate) fn installed_files(b: &Bundle, ticket: u64, lang: &str) -> PluginFiles {
    let m = &b.package.manifest;
    PluginFiles {
        ticket,
        title: say(
            "plugin-confirm-files-title",
            &[("name", &super::text::name(m, lang)), ("version", &line(&m.version))],
            lang,
        ),
        footer: say("plugin-confirm-files-installed", &[], lang),
        files: file_rows(b, None, b.scripts(), lang),
    }
}

fn file_rows(b: &Bundle, installed: Option<&Installed>, scripts: bool, lang: &str) -> Vec<PluginFileRow> {
    let mut rows: Vec<(u8, PluginFileRow)> = files(b)
        .enumerate()
        .map(|(index, (path, data))| {
            let (place, role) = match path {
                SCRIPT => (0, Some("plugin-confirm-role-server")),
                CLIENT_SCRIPT if scripts => (3, Some("plugin-confirm-role-ui-loaded")),
                CLIENT_SCRIPT => (3, Some("plugin-confirm-role-ui")),
                MANIFEST => (2, Some("plugin-confirm-role-manifest")),
                "icon.svg" => (4, Some("plugin-confirm-role-icon")),
                _ if path.ends_with(".js") => (1, scripts.then_some("plugin-confirm-role-module")),
                _ => (5, scripts.then_some("plugin-confirm-role-other")),
            };
            let mark = installed.map(|i| mark(i, path, data));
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

fn mark(installed: &Installed, path: &str, data: &[u8]) -> &'static str {
    match (path, installed.files.get(path)) {
        (MANIFEST, _) if installed.manifest.as_bytes() == data => "plugin-confirm-file-same",
        (MANIFEST, _) => "plugin-confirm-file-changed",
        (_, Some(old)) if *old == sha256(data) => "plugin-confirm-file-same",
        (_, Some(_)) => "plugin-confirm-file-changed",
        (SCRIPT | CLIENT_SCRIPT, None) => "plugin-confirm-file-new",
        (_, None) => UNKNOWN,
    }
}

fn compared(b: &Bundle, installed: &Installed, rows: &[PluginFileRow], lang: &str) -> String {
    let count = |id, n: usize| (n > 0).then(|| say(id, &[("n", &n.to_string())], lang));
    let changed = rows.iter().filter(|f| f.changed).count();
    let unknown = files(b).filter(|(path, data)| mark(installed, path, data) == UNKNOWN).count();
    let gone = installed.files.keys().filter(|old| files(b).all(|(path, _)| path != *old)).count();
    if installed.sha256 != b.sha256 && changed == 0 && unknown == 0 && gone == 0 {
        return say("plugin-confirm-files-differ", &[], lang);
    }
    let parts = [
        Some(say(
            "plugin-confirm-files-compared",
            &[("version", &line(installed.version)), ("n", &changed.to_string())],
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

fn port_choices(m: &Manifest, installed: Option<&Installed>, firewall: Option<&FirewallView>, lang: &str) -> Vec<PluginPortChoice> {
    let known = installed
        .and_then(|i| Manifest::from_json(i.manifest.as_bytes()).ok())
        .map(|old| old.ports)
        .unwrap_or_default();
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

pub(crate) fn count_down(view: &mut PluginConfirm, left: u32, lang: &str) {
    view.ready = left == 0;
    view.footer = match left {
        0 if view.wide => None,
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
}

pub(crate) fn admit_file(b: &Bundle, installed: Option<&InstalledPlugin>, manager: Option<Installer>, agent: &str) -> Result<(), PluginFault> {
    let m = &b.package.manifest;
    if official().iter().any(|o| o.package.manifest.id == m.id) {
        return Err(PluginFault::Official);
    }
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
    use super::super::ports::tests::{rule, view};
    use super::super::testing::{LANGUAGES, bundle, manifest};
    use super::*;
    use rokan_core::collect::manage::{FirewallKind, RuleAction, RuleProtocol};
    use rokan_core::collect::plugins::PluginRelease;
    use serde_json::json;

    fn redis() -> &'static Bundle {
        official().iter().find(|b| b.package.manifest.id == "redis").unwrap()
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

    const HOST: (&str, Option<&str>) = ("db-01", None);

    fn terms(terms: &[PluginTerm]) -> Vec<(&str, &str, &str, bool, bool)> {
        terms
            .iter()
            .map(|t| (t.label.as_str(), t.text.as_str(), t.note.as_deref().unwrap_or_default(), t.mono, t.warn))
            .collect()
    }

    #[test]
    fn redis_review_lists_effects() {
        let Review { mut view, wait } = review(redis(), HOST, None, Installer::Apt, None, "zh-Hans");
        assert!(wait && view.wide);
        assert_eq!((view.ticket, view.files.ticket, view.title.as_str()), (0, 0, "安装 Redis"));
        assert_eq!(
            terms(&view.facts),
            [
                ("主机", "db-01", "", false, false),
                ("版本", "1.0.2", "", true, false),
                ("作者", "Rokan", "", false, false),
                ("来源", "官方", "", false, false)
            ]
        );
        let root = PluginText {
            message: "包含以 root 身份运行的脚本".into(),
            detail: Some("脚本在「db-01」上运行，Rokan 不限制脚本的行为。运行内容即下列文件，可逐个查看。".into()),
        };
        assert_eq!(view.warnings, [root]);
        assert_eq!(view.effects_title, "此插件将");
        assert_eq!(
            terms(&view.effects),
            [
                ("安装系统包", "redis-server", "apt", true, false),
                ("启用并启动服务", "redis-server.service", "", true, false),
                ("修改系统配置文件", "", "由插件声明", false, false),
            ]
        );
        assert_eq!((view.files_note.as_str(), view.files.title.as_str()), ("4", "Redis 1.0.2 的文件"));
        let rows: Vec<_> = view.files.files.iter().map(|f| (f.index, f.path.as_str(), f.role.as_str())).collect();
        assert_eq!(
            rows,
            [
                (2, "server.js", "在主机上以 root 运行：安装、更新、卸载、读取页面数据、执行操作"),
                (0, "plugin.json", "清单：系统包、服务、端口和页面"),
                (
                    3,
                    "ui.js",
                    "在本机运行，不能访问网络、文件和凭据；此版本不使用。由脚本加载时在主机上以 root 运行"
                ),
                (1, "icon.svg", "图标"),
            ]
        );
        assert_eq!(rows.len(), redis().package.files.len() + 1);
        assert!(view.files.files.iter().all(|f| f.size.ends_with('B') && f.mark.is_none() && !f.changed));
        assert_eq!(whole(redis(), 2, 1000).into_bytes(), redis().package.files[1].data);

        assert_eq!(view.spoken_action, "安装");
        assert_eq!(
            view.spoken.as_deref(),
            Some("包含以 root 身份运行的脚本\n脚本在「db-01」上运行，Rokan 不限制脚本的行为。运行内容即下列文件，可逐个查看。\n3 秒后可以确认")
        );
        for (left, footer, action, ready) in [
            (3, Some("3 秒后可以确认"), "安装（3）", false),
            (1, Some("1 秒后可以确认"), "安装（1）", false),
            (0, None, "安装", true),
        ] {
            if left != 3 {
                count_down(&mut view, left, "zh-Hans");
            }
            assert_eq!((view.footer.as_deref(), view.action.as_str(), view.ready), (footer, action, ready));
        }

        let dnf = review(redis(), HOST, None, Installer::Dnf, None, "en").view;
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
        let prev = Installed {
            version: "1.0.0",
            sha256: "",
            manifest: &old,
            files: &Default::default(),
        };
        let view = review(&b, HOST, Some(&prev), Installer::Apt, None, "zh-Hans").view;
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
        let prev = Installed {
            version: "1.0.0",
            sha256: "",
            manifest: &old,
            files: &Default::default(),
        };
        let view = review(&b, HOST, Some(&prev), Installer::Apt, None, "en").view;
        assert!(view.effects.iter().any(|e| e.text == "new.service"));
    }

    #[test]
    fn local_id_survives_an_invisible_name() {
        let b = bundle(manifest(json!({"name":{"en":"\u{200b}"}})), &[], PluginSource::File);
        let view = review(&b, HOST, None, Installer::Apt, None, "en").view;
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
        let view = review(&b, HOST, None, Installer::Apt, None, "en").view;
        let declared = ["Download from the network", "Use Docker", "Create system users", "Add scheduled tasks"]
            .map(|label| (label, "", "declared by the plugin", false, false));
        assert_eq!(terms(&view.effects)[0], ("Enable and start services", "a.service", "", true, false));
        assert_eq!(terms(&view.effects)[1..], declared);
    }

    #[test]
    fn scriptless_official_does_not_wait() {
        let files: [(&str, &[u8]); 2] = [("ui.js", b"export function f() {}"), ("lib/a.js", b"")];
        let Review { view, wait } = review(
            &bundle(manifest(json!({})), &files, PluginSource::Official),
            HOST,
            None,
            Installer::Apt,
            None,
            "zh-Hans",
        );
        assert!(!wait && !view.wide && view.ready);
        assert_eq!((view.footer.as_deref(), view.action.as_str(), view.spoken), (Some("不包含脚本"), "安装", None));
        assert!(view.warnings.is_empty() && view.effects.is_empty());
        let role = |path: &str| view.files.files.iter().find(|f| f.path == path).unwrap().role.as_str();
        assert_eq!(role("lib/a.js"), "", "nothing on the host loads a script without server.js");
        assert!(!role("ui.js").contains("root"));
    }

    #[test]
    fn only_server_scripts_require_a_wait() {
        for (files, scripts) in [
            (&[][..], false),
            (&[("server.js", b"".as_slice()), ("lib/a.js", b""), ("ui.js", b""), ("run.sh", b"")], true),
        ] {
            let b = bundle(manifest(json!({})), files, PluginSource::File);
            let Review { mut view, wait } = review(&b, ("db-01", Some("de\u{202e}mo.tar.gz")), None, Installer::Apt, None, "zh-Hans");
            assert_eq!(
                (wait, view.wide, view.ready, view.warnings.len()),
                (scripts, scripts, !scripts, 1 + usize::from(scripts))
            );
            assert_eq!(
                terms(&view.facts)[3..5],
                [("来源", "本地文件", "", false, true), ("文件", "demo.tar.gz", "", true, false)]
            );
            assert_eq!(view.warnings[0].message, "来自本地文件，未经 Rokan 审核，风险自行承担");
            assert_eq!(view.warnings[0].detail.as_deref(), Some("作者、权限和说明均由插件自行声明，Rokan 未核实。"));
            let spoken = view.spoken.clone().unwrap();
            assert!(spoken.starts_with("来自本地文件") && spoken.ends_with("3 秒后可以确认") == scripts, "{spoken}");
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
            count_down(&mut view, 0, "zh-Hans");
            assert_eq!((view.ready, view.footer.as_deref()), (true, (!scripts).then_some("不包含脚本")));
        }
    }

    #[test]
    fn update_marks_known_hashes_only() {
        let files: [(&str, &[u8]); 4] = [("server.js", b"new"), ("ui.js", b"same"), ("lib/a.js", b"a"), ("icon.svg", b"<svg/>")];
        let ports = json!([{"port": 1, "protocol": "tcp", "label": {"en": "Old"}}, {"port": 1, "protocol": "udp", "label": {"en": "New"}}]);
        let new = json!({"version": "1.1.0", "services": [{"unit": "a.service"}], "packages": {"apt": ["a", "b"]}, "ports": ports});
        let b = bundle(manifest(new), &files, PluginSource::Official);
        let view = |installed: &Installed| review(&b, HOST, Some(installed), Installer::Apt, None, "zh-Hans").view;
        let mark = |view: &PluginConfirm, path: &str| {
            let row = view.files.files.iter().find(|f| f.path == path).unwrap();
            (row.mark.clone().unwrap(), row.changed)
        };
        let (changed, same, unknown) = (("已更改".into(), true), ("未更改".into(), false), ("无法比较".into(), false));

        let old = BTreeMap::from([("server.js".into(), sha256(b"old")), ("ui.js".into(), sha256(b"same"))]);
        let update = view(&Installed {
            version: "1.0.0",
            sha256: "00",
            manifest: &manifest(json!({"ports": [{"port": 1, "protocol": "tcp", "label": {"en": "Old"}}]})).to_string(),
            files: &old,
        });
        assert_eq!(
            (update.title.as_str(), update.spoken_action.as_str(), update.effects_title.as_str()),
            ("更新 Demo", "更新", "此次更新将")
        );
        assert_eq!(terms(&update.facts)[1], ("版本", "1.0.0 → 1.1.0", "", true, false));
        assert_eq!(
            terms(&update.effects),
            [
                ("检查系统包", "a、b", "缺少时安装", true, false),
                ("新增服务", "a.service", "", true, false),
                ("运行更新脚本", "server.js", "", true, false)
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
        let again = view(&Installed {
            version: "1.1.0",
            sha256: "00",
            manifest: std::str::from_utf8(&b.package.manifest_json).unwrap(),
            files: &old,
        });
        assert_eq!((again.title.as_str(), again.effects_title.as_str()), ("重新安装 Demo", "此插件将"));
        assert_eq!(terms(&again.effects)[1].0, "启用并启动服务", "the agent runs an installation again");
        assert_eq!(
            [mark(&again, "server.js"), mark(&again, "plugin.json"), mark(&again, "ui.js")],
            [same.clone(), same, ("新增".into(), true)]
        );
        assert_eq!((again.files_note.as_str(), again.ports.len()), ("与 1.1.0 相比，已更改 1 · 无法比较 2", 0));
        let unreadable = view(&Installed {
            version: "1.0.0",
            sha256: "00",
            manifest: "{",
            files: &old,
        });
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
            let files = serde_json::from_value(files).unwrap();
            let installed = Installed {
                version: "1.0.0",
                sha256,
                manifest,
                files: &files,
            };
            assert_eq!(review(&whole, HOST, Some(&installed), Installer::Apt, None, "zh-Hans").view.files_note, note);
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
        let paths: Vec<_> = review(&b, HOST, None, Installer::Apt, None, "en")
            .view
            .files
            .files
            .into_iter()
            .map(|f| f.path)
            .collect();
        assert!(paths.contains(&"a⟨U+200B⟩.txt".into()), "{paths:?}");
    }

    #[test]
    fn declared_texts_are_cleaned() {
        let more =
            json!({"name": {"en": "De\u{202e}mo"}, "author": "Some\u{200b}one", "ports": [{"port": 1, "protocol": "tcp", "label": {"en": "P\u{202e}"}}]});
        let view = review(
            &bundle(manifest(more), &[], PluginSource::File),
            ("h\u{202e}", None),
            None,
            Installer::Apt,
            None,
            "en",
        )
        .view;
        assert_eq!(
            [&*view.title, &*view.files.title, &*view.ports[0].label],
            ["Install Demo", "Files of Demo 1.0.0", "P"]
        );
        assert_eq!([&*view.facts[0].text, &*view.facts[2].text], ["h", "Someone"]);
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
                "built-in id",
                &with(json!({"id": "redis", "version": "9.0.0"})),
                apt,
                Err(PluginFault::Official),
            ),
            (
                "old agent",
                &with(json!({"agent": "0.2.0"})),
                apt,
                unsupported(PluginUnsupported::AgentVersion { needs: "0.2.0".into() }),
            ),
            (
                "other manager",
                &with(json!({"packages": {"dnf": ["a"]}})),
                apt,
                unsupported(PluginUnsupported::PackageManager),
            ),
            ("no manager", &demo, None, unsupported(PluginUnsupported::PackageManager)),
        ] {
            assert_eq!(admit_file(b, None, manager, "0.1.0"), verdict, "{name}");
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
            assert_eq!(admit_file(&demo, Some(&installed), apt, "0.1.0"), verdict, "{name}");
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
            let view = review(redis(), HOST, None, Installer::Apt, firewall.as_ref(), "en").view;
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
        let none = review(
            &bundle(manifest(json!({})), &[], PluginSource::Official),
            HOST,
            None,
            Installer::Apt,
            None,
            "en",
        )
        .view;
        assert_eq!((none.ports, none.ports_note), (vec![], None));
    }

    #[test]
    fn every_language_names_root() {
        for lang in LANGUAGES {
            let view = review(redis(), HOST, None, Installer::Apt, None, lang).view;
            let texts = [&view.warnings[0].message, &view.files.files[0].role, view.spoken.as_ref().unwrap()];
            assert!(texts.iter().all(|text| text.contains("root")), "{lang}");
            let ui = view.files.files.iter().find(|f| f.path == "ui.js").unwrap();
            assert!(ui.role.contains("root"), "{lang}: a script can load it on the host");
            assert!(view.warnings[0].detail.as_ref().unwrap().contains("db-01"), "{lang}");
        }
    }
}
