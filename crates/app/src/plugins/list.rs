//! The rows of the plugin list: the official plugins this app carries, then what else is on the host.
//! What cannot be known is not shown as known. The agent sends nothing of a damaged plugin but its id and one
//! sentence. A stored manifest this app cannot read was made for a newer one: the plugin keeps its id as name, or the
//! embedded name when it is an official one, and can still be uninstalled. Icons come from embedded packages only,
//! and a plugin installed from a file never gets one, whatever its id.
//! The agent returns no files, so the installed ones can be shown, and installed again, only while they are the ones
//! of the embedded package.
//! That a host has no Docker or no systemd is known only once the agent has refused; `Host::refused` remembers it.
//! `Host::manager` is `None` until it is known, and `Some(None)` for a host without one the agent can use.
//! `menu` leaves out Retry and Cancel: those belong to the task, not to the plugin.

use std::collections::BTreeMap;
use std::sync::Arc;

use rokan_core::collect::newer;
use rokan_core::collect::plugins::{InstalledPlugin, PluginRelease, PluginSource, PluginState, PluginTask, PluginUnsupported};
use rokan_core::collect::sites::Installer;
use rokan_plugin_core::manifest::Manifest;

use super::errors::step;
use super::official::Bundle;
use super::text::{line, local};
use super::{manager_name, managers, say};
use crate::manage::ManageDot;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum PluginStatus {
    Checking,
    NotInstalled,
    Installed,
    UpdateAvailable,
    Installing,
    Updating,
    Uninstalling,
    InstallFailed,
    UpdateFailed,
    UninstallFailed,
    Damaged,
    Unsupported,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum PluginCommand {
    #[default]
    Install,
    Update,
    Reinstall,
    Files,
    Retry,
    Uninstall,
    ForceRemove,
    Cancel,
    Refresh,
}

/// `blocked`: why it cannot be used now.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PluginButton {
    pub command: PluginCommand,
    pub title: String,
    pub danger: bool,
    pub blocked: Option<String>,
}

/// `busy`: a spinner stands for the dot. `tab`: it is on this host, in any state. `button` is the one in the list row,
/// `update` and `update_text` stand in the header of the plugin's page, `menu` is its «more actions».
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PluginRow {
    pub id: String,
    pub name: String,
    pub summary: String,
    pub icon: Option<String>,
    pub source: String,
    pub version: Option<String>,
    pub status: PluginStatus,
    pub status_text: String,
    pub note: Option<String>,
    pub dot: ManageDot,
    pub busy: bool,
    pub tab: bool,
    pub headline: String,
    pub update: Option<PluginButton>,
    pub update_text: Option<String>,
    pub button: Option<PluginButton>,
    pub menu: Vec<PluginButton>,
}

pub(crate) struct Host<'a> {
    pub name: &'a str,
    pub installed: Option<&'a [InstalledPlugin]>,
    pub manager: Option<Option<Installer>>,
    pub agent: &'a str,
    pub refused: &'a BTreeMap<String, PluginUnsupported>,
}

pub(crate) fn rows(host: &Host, official: &[Arc<Bundle>], blocked: &dyn Fn(&str, PluginCommand) -> Option<String>, lang: &str) -> Vec<PluginRow> {
    let show = Show { host, blocked, lang };
    let installed = host.installed.unwrap_or_default();
    let is_official = |id: &str| official.iter().any(|b| b.package.manifest.id == id);
    let mut rows: Vec<_> = official
        .iter()
        .map(|b| match installed.iter().find(|p| p.id == b.package.manifest.id) {
            Some(p) => show.on_host(p, Some(b)),
            None => show.absent(b),
        })
        .collect();
    let mut others: Vec<_> = installed.iter().filter(|p| !is_official(&p.id)).map(|p| show.on_host(p, None)).collect();
    others.sort_by_cached_key(|row| (row.name.to_lowercase(), row.id.clone()));
    rows.append(&mut others);
    rows
}

struct Show<'a> {
    host: &'a Host<'a>,
    blocked: &'a dyn Fn(&str, PluginCommand) -> Option<String>,
    lang: &'a str,
}

impl Show<'_> {
    fn say(&self, id: &'static str) -> String {
        say(id, &[], self.lang)
    }

    fn unsupported(&self, m: &Manifest) -> Option<String> {
        let needs = |id, version: &str| say(id, &[("version", &line(version))], self.lang);
        let managers = || say("plugin-list-needs-managers", &[("managers", &managers(Some(m), self.lang))], self.lang);
        if newer(&m.agent, self.host.agent) {
            return Some(needs("plugin-list-needs-agent", &m.agent));
        }
        if let Some(manager) = self.host.manager
            && !manager.is_some_and(|manager| m.managers().contains(&manager_name(manager)))
        {
            return Some(managers());
        }
        self.host.refused.get(&m.id).map(|reason| match reason {
            PluginUnsupported::AgentVersion { needs: version } => needs("plugin-list-needs-agent", version),
            PluginUnsupported::Docker => self.say("plugin-list-needs-docker"),
            PluginUnsupported::PackageManager => managers(),
            PluginUnsupported::Systemd => self.say("plugin-list-needs-systemd"),
        })
    }

    fn button(&self, id: &str, command: PluginCommand) -> PluginButton {
        button(command, true, (self.blocked)(id, command), self.lang)
    }

    fn absent(&self, b: &Bundle) -> PluginRow {
        let m = &b.package.manifest;
        let reason = self.unsupported(m);
        let (status, text) = match reason {
            Some(_) => (PluginStatus::Unsupported, "plugin-list-unsupported"),
            None if self.host.installed.is_none() || self.host.manager.is_none() => (PluginStatus::Checking, "plugin-list-checking"),
            None => (PluginStatus::NotInstalled, "plugin-list-not-installed"),
        };
        PluginRow {
            id: m.id.clone(),
            name: crate::plugins::text::name(m, self.lang),
            summary: local(&m.summary, self.lang),
            icon: icon(b),
            source: self.say("plugin-confirm-official"),
            version: Some(line(&m.version)),
            status,
            status_text: self.say(text),
            note: reason,
            dot: ManageDot::Offline,
            busy: status == PluginStatus::Checking,
            tab: false,
            headline: String::new(),
            update: None,
            update_text: None,
            button: (status == PluginStatus::NotInstalled).then(|| self.button(&m.id, PluginCommand::Install)),
            menu: Vec::new(),
        }
    }

    fn on_host(&self, p: &InstalledPlugin, b: Option<&Arc<Bundle>>) -> PluginRow {
        let lang = self.lang;
        let release = p.current.as_ref().or(p.target.as_ref());
        let manifest = release.and_then(stored);
        let source = release.map(|r| match r.source {
            PluginSource::Official => self.say("plugin-confirm-official"),
            PluginSource::File => self.say("plugin-confirm-local"),
        });
        let known = manifest.as_ref().or(b.map(|b| &b.package.manifest));
        let version = release.map(|r| line(&r.version));
        let version_text = match &version {
            Some(version) => say("plugin-list-version", &[("version", version)], lang),
            None => self.say("plugin-list-version-unknown"),
        };
        let author = manifest.as_ref().map(|m| line(&m.author));

        let running = |id, task| {
            let target = p.target.as_ref().map(|r| line(&r.version)).unwrap_or_default();
            let text = say(id, &[("version", &target)], lang);
            p.step.map_or(text.clone(), |at| format!("{text} · {}", step(at, &task, lang)))
        };
        let stopped = |task| p.failure.as_ref().map(|f| step(f.step, &task, lang));
        let newest = p.target.as_ref().or(p.current.as_ref());
        let update = b.filter(|b| newest.is_some_and(|r| newer(&b.package.manifest.version, &r.version)));
        let update_text = update.map(|b| say("plugin-list-available", &[("version", &line(&b.package.manifest.version))], lang));
        let (status, status_text, note) = match p.state {
            PluginState::Installed if update.is_some() => (PluginStatus::UpdateAvailable, self.say("plugin-list-installed"), update_text.clone()),
            PluginState::Installed => (PluginStatus::Installed, self.say("plugin-list-installed"), None),
            PluginState::Installing => (PluginStatus::Installing, running("plugin-list-installing", PluginTask::Install), None),
            PluginState::Updating => (PluginStatus::Updating, running("plugin-list-updating", PluginTask::Update), None),
            PluginState::Uninstalling => (PluginStatus::Uninstalling, running("plugin-list-uninstalling", PluginTask::Uninstall), None),
            PluginState::InstallFailed => (
                PluginStatus::InstallFailed,
                self.say("plugin-list-install-failed"),
                stopped(PluginTask::Install),
            ),
            PluginState::UpdateFailed => {
                let using = version.as_ref().map(|version| say("plugin-list-still-using", &[("version", version)], lang));
                (PluginStatus::UpdateFailed, self.say("plugin-list-update-failed"), using)
            }
            PluginState::UninstallFailed => (
                PluginStatus::UninstallFailed,
                self.say("plugin-list-uninstall-failed"),
                stopped(PluginTask::Uninstall),
            ),
            PluginState::Damaged => (
                PluginStatus::Damaged,
                self.say("plugin-list-damaged"),
                Some(self.say("plugin-list-damaged-note")),
            ),
        };
        let note = match status {
            PluginStatus::Installed if manifest.is_none() => Some(self.say("plugin-list-newer-rokan")),
            _ => note,
        };

        let replace = |b: &Bundle, command, dialog| {
            let checking = || self.host.manager.is_none().then(|| self.say("plugin-list-checking"));
            let reason = self.unsupported(&b.package.manifest).or_else(checking);
            button(command, dialog, reason.or_else(|| (self.blocked)(&p.id, command)), lang)
        };
        let reinstall = b.filter(|b| p.current.as_ref().is_some_and(|r| r.source == PluginSource::Official && r.sha256 == b.sha256));
        let install = update
            .filter(|_| p.state == PluginState::InstallFailed)
            .map(|b| replace(b, PluginCommand::Install, true));
        let update = match p.state {
            PluginState::Installed | PluginState::UpdateFailed => update.map(|b| replace(b, PluginCommand::Update, b.scripts())),
            _ => None,
        };
        let menu: &[PluginCommand] = match p.state {
            PluginState::Installing | PluginState::Updating | PluginState::Uninstalling => &[],
            PluginState::Installed | PluginState::UpdateFailed if reinstall.is_some() => {
                &[PluginCommand::Files, PluginCommand::Reinstall, PluginCommand::Uninstall]
            }
            PluginState::Installed | PluginState::UpdateFailed | PluginState::InstallFailed => &[PluginCommand::Uninstall],
            PluginState::UninstallFailed => &[PluginCommand::Uninstall, PluginCommand::ForceRemove],
            PluginState::Damaged => &[PluginCommand::ForceRemove],
        };
        PluginRow {
            id: p.id.clone(),
            name: known.map_or_else(|| line(&p.id), |m| crate::plugins::text::name(m, lang)),
            summary: known.map(|m| local(&m.summary, lang)).unwrap_or_default(),
            icon: b.filter(|_| release.is_none_or(|r| r.source == PluginSource::Official)).and_then(|b| icon(b)),
            headline: [Some(line(self.host.name)), Some(version_text), source.clone(), author]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" · "),
            source: source.unwrap_or_else(|| "—".into()),
            version,
            status,
            status_text,
            note,
            dot: match p.state {
                PluginState::Installed => ManageDot::Ok,
                PluginState::Installing | PluginState::Updating | PluginState::Uninstalling => ManageDot::Offline,
                PluginState::InstallFailed | PluginState::UpdateFailed | PluginState::UninstallFailed | PluginState::Damaged => ManageDot::Alert,
            },
            busy: matches!(p.state, PluginState::Installing | PluginState::Updating | PluginState::Uninstalling),
            tab: true,
            update_text: update_text.filter(|_| update.is_some()),
            button: install.or_else(|| update.clone()),
            update,
            menu: menu
                .iter()
                .map(|&command| match reinstall {
                    Some(b) if command == PluginCommand::Reinstall => replace(b, command, true),
                    _ => self.button(&p.id, command),
                })
                .collect(),
        }
    }
}

pub(crate) fn stored(release: &PluginRelease) -> Option<Manifest> {
    let m = Manifest::from_json(release.manifest.as_bytes()).ok()?;
    m.validate().is_empty().then_some(m)
}

fn icon(b: &Bundle) -> Option<String> {
    let file = b.package.files.iter().find(|f| f.path == "icon.svg")?;
    String::from_utf8(file.data.clone()).ok()
}

pub(crate) fn button(command: PluginCommand, dialog: bool, blocked: Option<String>, lang: &str) -> PluginButton {
    let id = match command {
        PluginCommand::Install => "plugin-confirm-install",
        PluginCommand::Update => "plugin-confirm-update",
        PluginCommand::Reinstall => "plugin-confirm-reinstall",
        PluginCommand::Files => "plugin-list-files",
        PluginCommand::Retry => "ui-retry",
        PluginCommand::Uninstall => "plugin-list-uninstall",
        PluginCommand::ForceRemove => "plugin-list-force-remove",
        PluginCommand::Cancel => "ui-cancel",
        PluginCommand::Refresh => "ui-hosts-refresh",
    };
    let title = say(id, &[], lang);
    PluginButton {
        command,
        title: if dialog { title + "…" } else { title },
        danger: matches!(command, PluginCommand::Uninstall | PluginCommand::ForceRemove),
        blocked,
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::{LANGUAGES, bundle, manifest};
    use super::*;
    use PluginCommand::*;
    use rokan_core::collect::plugins::{PluginCause, PluginFailure, PluginStep};
    use serde_json::json;

    fn official(version: &str) -> Vec<Arc<Bundle>> {
        let more = json!({"version": version, "summary": {"en": "A demo", "zh-Hans": "示例"}, "packages": {"apt": ["a"], "dnf": ["a"]}});
        vec![bundle(
            manifest(more),
            &[("icon.svg", b"<svg/>"), ("server.js", version.as_bytes())],
            PluginSource::Official,
        )]
    }

    fn release(b: &Bundle, source: PluginSource) -> PluginRelease {
        PluginRelease {
            version: b.package.manifest.version.clone(),
            source,
            sha256: b.sha256.clone(),
            manifest: String::from_utf8(b.package.manifest_json.clone()).unwrap(),
            files: BTreeMap::new(),
            scripts_ok: true,
        }
    }

    fn plugin(state: PluginState, current: Option<&str>, target: Option<&str>) -> InstalledPlugin {
        let of = |version: &str| release(&official(version)[0], PluginSource::Official);
        InstalledPlugin {
            id: "demo".into(),
            current: current.map(of),
            target: target.map(of),
            state,
            step: Some(PluginStep::Packages),
            failure: Some(PluginFailure {
                step: PluginStep::Install,
                cause: PluginCause::Interrupted,
            }),
            adopted: false,
            added: vec![],
            uninstall: None,
            output: None,
        }
    }

    static NONE: BTreeMap<String, PluginUnsupported> = BTreeMap::new();

    fn host<'a>(installed: Option<&'a [InstalledPlugin]>, refused: &'a BTreeMap<String, PluginUnsupported>) -> Host<'a> {
        Host {
            name: "db-01",
            installed,
            manager: Some(Some(Installer::Apt)),
            agent: "0.1.0",
            refused,
        }
    }

    fn shown(host: &Host, built_in: &str) -> PluginRow {
        let mut rows = rows(host, &official(built_in), &|_, _| None, "zh-Hans");
        assert_eq!(rows.len(), 1);
        rows.remove(0)
    }

    fn commands(buttons: &[PluginButton]) -> Vec<(PluginCommand, &str)> {
        buttons.iter().map(|b| (b.command, b.title.as_str())).collect()
    }

    #[test]
    fn status_table() {
        use PluginState as S;
        use PluginStatus as T;
        let whole = vec![(Files, "查看插件文件…"), (Reinstall, "重新安装…"), (Uninstall, "卸载…")];
        let gone = vec![(Uninstall, "卸载…")];
        let (ok, off, bad) = (ManageDot::Ok, ManageDot::Offline, ManageDot::Alert);
        let update = Some((Update, "更新…"));
        for (state, current, target, built_in, status, text, note, dot, version, button, menu) in [
            (
                S::Installed,
                Some("1.0.0"),
                None,
                "1.0.0",
                T::Installed,
                "已安装",
                None,
                ok,
                "1.0.0",
                None,
                whole.clone(),
            ),
            (
                S::Installed,
                Some("1.0.0"),
                None,
                "1.1.0",
                T::UpdateAvailable,
                "已安装",
                Some("可更新到 1.1.0"),
                ok,
                "1.0.0",
                update,
                gone.clone(),
            ),
            (
                S::Installing,
                None,
                Some("1.0.0"),
                "1.0.0",
                T::Installing,
                "正在安装 · 安装系统包",
                None,
                off,
                "1.0.0",
                None,
                vec![],
            ),
            (
                S::Updating,
                Some("1.0.0"),
                Some("1.1.0"),
                "1.1.0",
                T::Updating,
                "正在更新到 1.1.0 · 检查系统包",
                None,
                off,
                "1.0.0",
                None,
                vec![],
            ),
            (
                S::Uninstalling,
                Some("1.0.0"),
                None,
                "1.1.0",
                T::Uninstalling,
                "正在卸载 · 安装系统包",
                None,
                off,
                "1.0.0",
                None,
                vec![],
            ),
            (
                S::InstallFailed,
                None,
                Some("1.0.0"),
                "1.0.0",
                T::InstallFailed,
                "安装失败",
                Some("运行安装脚本"),
                bad,
                "1.0.0",
                None,
                gone.clone(),
            ),
            (
                S::InstallFailed,
                None,
                Some("1.0.0"),
                "1.1.0",
                T::InstallFailed,
                "安装失败",
                Some("运行安装脚本"),
                bad,
                "1.0.0",
                Some((Install, "安装…")),
                gone.clone(),
            ),
            (
                S::UpdateFailed,
                Some("1.0.0"),
                Some("1.1.0"),
                "1.1.0",
                T::UpdateFailed,
                "更新失败",
                Some("仍在使用 1.0.0"),
                bad,
                "1.0.0",
                None,
                gone.clone(),
            ),
            (
                S::UpdateFailed,
                Some("1.0.0"),
                Some("1.1.0"),
                "1.2.0",
                T::UpdateFailed,
                "更新失败",
                Some("仍在使用 1.0.0"),
                bad,
                "1.0.0",
                update,
                gone.clone(),
            ),
            (
                S::UninstallFailed,
                Some("1.0.0"),
                None,
                "1.1.0",
                T::UninstallFailed,
                "卸载失败",
                Some("运行安装脚本"),
                bad,
                "1.0.0",
                None,
                vec![(Uninstall, "卸载…"), (ForceRemove, "强制移除…")],
            ),
        ] {
            let installed = [plugin(state, current, target)];
            let row = shown(&host(Some(&installed), &NONE), built_in);
            let name = format!("{state:?} {built_in}");
            assert_eq!(
                (row.status, row.status_text.as_str(), row.note.as_deref(), row.dot),
                (status, text, note, dot),
                "{name}"
            );
            assert_eq!((row.version.as_deref(), row.tab), (Some(version), true), "{name}");
            assert_eq!(row.busy, matches!(state, S::Installing | S::Updating | S::Uninstalling), "{name}");
            assert_eq!(row.button.as_ref().map(|b| (b.command, b.title.as_str())), button, "{name}");
            let updates = button.is_some_and(|(command, _)| command == Update);
            assert_eq!(row.update, row.button.clone().filter(|_| updates), "{name}");
            assert_eq!(row.update_text, updates.then(|| format!("可更新到 {built_in}")), "{name}");
            assert_eq!(commands(&row.menu), menu, "{name}");
            assert!(row.menu.iter().all(|b| b.danger == matches!(b.command, Uninstall | ForceRemove)), "{name}");
            assert_eq!(
                [&*row.name, &*row.summary, &*row.source, &*row.icon.unwrap()],
                ["Demo", "示例", "官方", "<svg/>"],
                "{name}"
            );
            assert_eq!(row.headline, format!("db-01 · 插件版本 {version} · 官方 · Someone"), "{name}");
        }
    }

    #[test]
    fn plugins_that_are_not_installed() {
        use PluginStatus as T;
        let docker = BTreeMap::from([("demo".to_owned(), PluginUnsupported::Docker)]);
        let systemd = BTreeMap::from([("demo".to_owned(), PluginUnsupported::Systemd)]);
        let agent = |agent| Host {
            agent,
            ..host(Some(&[]), &NONE)
        };
        let manager = |manager| Host {
            manager,
            ..host(Some(&[]), &NONE)
        };
        for (name, host, status, text, note, busy) in [
            ("not installed", host(Some(&[]), &NONE), T::NotInstalled, "未安装", None, false),
            ("list not read", host(None, &NONE), T::Checking, "正在检查", None, true),
            ("manager not read", manager(None), T::Checking, "正在检查", None, true),
            (
                "no manager",
                manager(Some(None)),
                T::Unsupported,
                "不支持此主机",
                Some("需要 apt 或 dnf"),
                false,
            ),
            (
                "other manager",
                manager(Some(Some(Installer::Pacman))),
                T::Unsupported,
                "不支持此主机",
                Some("需要 apt 或 dnf"),
                false,
            ),
            (
                "old agent",
                agent("0.0.9"),
                T::Unsupported,
                "不支持此主机",
                Some("需要 agent 0.1.0 或更高版本"),
                false,
            ),
            (
                "docker",
                self::host(Some(&[]), &docker),
                T::Unsupported,
                "不支持此主机",
                Some("需要 Docker 和 Docker Compose"),
                false,
            ),
            (
                "systemd",
                self::host(Some(&[]), &systemd),
                T::Unsupported,
                "不支持此主机",
                Some("需要 systemd"),
                false,
            ),
        ] {
            let row = shown(&host, "1.0.0");
            assert_eq!((row.status, row.status_text.as_str(), row.note.as_deref()), (status, text, note), "{name}");
            assert_eq!(
                (row.dot, row.busy, row.tab, row.version.as_deref()),
                (ManageDot::Offline, busy, false, Some("1.0.0")),
                "{name}"
            );
            let install = (status == T::NotInstalled).then_some((Install, "安装…"));
            assert_eq!(row.button.as_ref().map(|b| (b.command, b.title.as_str())), install, "{name}");
            assert!(row.menu.is_empty() && row.update.is_none(), "{name}");
        }
    }

    #[test]
    fn damaged_plugins_can_only_be_removed() {
        let damaged = |id: &str| InstalledPlugin {
            id: id.into(),
            step: None,
            failure: None,
            output: Some("1.0.0: plugin.json is damaged".into()),
            ..plugin(PluginState::Damaged, None, None)
        };
        let installed = [damaged("demo"), damaged("other")];
        let rows = rows(&host(Some(&installed), &NONE), &official("1.1.0"), &|_, _| None, "zh-Hans");
        for (row, name, icon) in [(&rows[0], "Demo", true), (&rows[1], "other", false)] {
            assert_eq!((row.name.as_str(), row.icon.is_some(), row.tab), (name, icon, true));
            assert_eq!(
                (row.status, row.status_text.as_str(), row.note.as_deref()),
                (PluginStatus::Damaged, "已损坏", Some("无法读取安装记录"))
            );
            assert_eq!((row.version.as_deref(), row.source.as_str(), row.dot), (None, "—", ManageDot::Alert));
            assert_eq!(row.headline, "db-01 · 插件版本未知");
            assert_eq!(commands(&row.menu), [(ForceRemove, "强制移除…")]);
            assert!(row.button.is_none() && row.update.is_none());
        }
    }

    #[test]
    fn files_and_reinstall_need_the_embedded_bytes() {
        let mut other = plugin(PluginState::Installed, Some("1.0.0"), None);
        let mut file = other.clone();
        file.current.as_mut().unwrap().source = PluginSource::File;
        assert_eq!(commands(&shown(&host(Some(&[file]), &NONE), "1.0.0").menu), [(Uninstall, "卸载…")]);
        other.current.as_mut().unwrap().sha256 = "00".into();
        assert_eq!(commands(&shown(&host(Some(&[other]), &NONE), "1.0.0").menu), [(Uninstall, "卸载…")]);
    }

    #[test]
    fn newer_host_version_is_not_flagged() {
        let row = shown(&host(Some(&[plugin(PluginState::Installed, Some("2.0.0"), None)]), &NONE), "1.0.0");
        assert_eq!((row.status, row.note, row.button), (PluginStatus::Installed, None, None));
        assert_eq!(row.version.as_deref(), Some("2.0.0"));
    }

    #[test]
    fn scriptless_updates_open_no_dialog() {
        let plain = [bundle(manifest(json!({"version": "1.1.0"})), &[], PluginSource::Official)];
        let installed = [plugin(PluginState::Installed, Some("1.0.0"), None)];
        let row = rows(&host(Some(&installed), &NONE), &plain, &|_, _| None, "zh-Hans").remove(0);
        assert_eq!(row.button.unwrap().title, "更新");
    }

    #[test]
    fn blocked_buttons_say_why() {
        let installed = [plugin(PluginState::Installed, Some("1.0.0"), None)];
        let blocked = |id: &str, command| (command != Uninstall).then(|| format!("{id} {command:?}"));
        let of = |host: &Host, version: &str| rows(host, &official(version), &blocked, "zh-Hans").remove(0);
        let host = host(Some(&installed), &NONE);
        assert_eq!(of(&host, "1.1.0").update.unwrap().blocked.as_deref(), Some("demo Update"));
        let menu: Vec<_> = of(&host, "1.0.0").menu.into_iter().map(|b| b.blocked).collect();
        assert_eq!(menu, [Some("demo Files".into()), Some("demo Reinstall".into()), None]);
        assert_eq!(
            of(&self::host(Some(&[]), &NONE), "1.0.0").button.unwrap().blocked.as_deref(),
            Some("demo Install")
        );
        let docker = BTreeMap::from([("demo".to_owned(), PluginUnsupported::Docker)]);
        let row = of(&self::host(Some(&installed), &docker), "1.1.0");
        assert_eq!(
            (row.status, row.update.unwrap().blocked.as_deref()),
            (PluginStatus::UpdateAvailable, Some("需要 Docker 和 Docker Compose"))
        );
    }

    #[test]
    fn a_replacement_needs_a_host_that_supports_it() {
        let docker = BTreeMap::from([("demo".to_owned(), PluginUnsupported::Docker)]);
        let needs = "需要 Docker 和 Docker Compose";
        for (manager, refused, reason) in [
            (Some(Some(Installer::Apt)), &NONE, None),
            (None, &NONE, Some("正在检查")),
            (None, &docker, Some(needs)),
            (Some(Some(Installer::Apt)), &docker, Some(needs)),
            (Some(Some(Installer::Pacman)), &NONE, Some("需要 apt 或 dnf")),
            (Some(None), &NONE, Some("需要 apt 或 dnf")),
        ] {
            let of = |p: InstalledPlugin, version| {
                shown(
                    &Host {
                        manager,
                        ..host(Some(&[p]), refused)
                    },
                    version,
                )
            };
            let installed = || plugin(PluginState::Installed, Some("1.0.0"), None);
            let failed = plugin(PluginState::InstallFailed, None, Some("1.0.0"));
            let menu = of(installed(), "1.0.0").menu;
            let blocked: Vec<_> = menu.iter().map(|b| (b.command, b.blocked.as_deref())).collect();
            assert_eq!(blocked, [(Files, None), (Reinstall, reason), (Uninstall, None)], "{manager:?}");
            for (row, command) in [(of(installed(), "1.1.0"), Update), (of(failed, "1.1.0"), Install)] {
                let button = row.button.unwrap();
                assert_eq!((button.command, button.blocked.as_deref()), (command, reason), "{manager:?}");
            }
        }
    }

    #[test]
    fn unreadable_manifest_keeps_uninstall() {
        for (id, name) in [("demo", "Demo"), ("other", "other")] {
            for text in [r#"{"id": "demo", "news": 1}"#.to_owned(), manifest(json!({"api": 2})).to_string()] {
                let mut p = plugin(PluginState::Installed, Some("2.0.0"), None);
                p.id = id.into();
                p.current.as_mut().unwrap().manifest = text;
                let row = rows(&host(Some(&[p]), &NONE), &official("1.0.0"), &|_, _| None, "zh-Hans")
                    .into_iter()
                    .find(|r| r.id == id)
                    .unwrap();
                assert_eq!(
                    (row.name.as_str(), row.status, row.note.as_deref()),
                    (name, PluginStatus::Installed, Some("需要更高版本的 Rokan"))
                );
                assert_eq!(row.headline, "db-01 · 插件版本 2.0.0 · 官方");
                assert_eq!(commands(&row.menu), [(Uninstall, "卸载…")]);
            }
        }
    }

    #[test]
    fn local_plugins_follow_the_official_ones() {
        let local = |id: &str, name: &str| {
            let b = bundle(manifest(json!({"id": id, "name": {"en": name}})), &[], PluginSource::File);
            InstalledPlugin {
                id: id.into(),
                current: Some(release(&b, PluginSource::File)),
                ..plugin(PluginState::Installed, None, None)
            }
        };
        let installed = [local("zz", "alpha"), local("aa", "Beta"), local("demo", "Mine")];
        let rows = rows(&host(Some(&installed), &NONE), &official("1.1.0"), &|_, _| None, "zh-Hans");
        let shown: Vec<_> = rows
            .iter()
            .map(|r| (r.id.as_str(), r.name.as_str(), r.source.as_str(), r.icon.is_some()))
            .collect();
        assert_eq!(
            shown,
            [
                ("demo", "Mine", "本地文件", false),
                ("zz", "alpha", "本地文件", false),
                ("aa", "Beta", "本地文件", false)
            ]
        );
        assert_eq!(rows[0].status, PluginStatus::UpdateAvailable, "a built-in version replaces a local one");
        assert_eq!(commands(&rows[1].menu), [(Uninstall, "卸载…")]);
    }

    #[test]
    fn row_texts_are_cleaned() {
        let mut p = plugin(PluginState::Installed, Some("1.0.0"), None);
        let hostile = json!({"name": {"en": "De\u{202e}mo"}, "summary": {"en": "A\u{200b}b"}, "author": "Some\u{2066}one"});
        p.current.as_mut().unwrap().manifest = manifest(hostile).to_string();
        let h = Host {
            name: "d\u{202e}b",
            ..host(None, &NONE)
        };
        let row = rows(&Host { installed: Some(&[p]), ..h }, &official("1.0.0"), &|_, _| None, "en").remove(0);
        assert_eq!(
            [&*row.name, &*row.summary, &*row.headline],
            ["Demo", "Ab", "db · Plugin version 1.0.0 · Official · Someone"]
        );
    }

    #[test]
    fn every_command_has_a_title() {
        for lang in LANGUAGES {
            let titles = [Install, Update, Reinstall, Files, Retry, Uninstall, ForceRemove, Cancel].map(|c| button(c, false, None, lang).title);
            assert!(titles.iter().all(|t| !t.is_empty() && !t.contains('-')), "{lang}: {titles:?}");
        }
    }
}
