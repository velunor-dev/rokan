//! The plugins on one host, as the sidebar and the header of its management page show them: the official ones first.
//! What cannot be known is not shown as known. The agent sends nothing of a damaged plugin but its id and one
//! sentence. A stored manifest this app cannot read was made for a newer one: the plugin keeps its id as name, or the
//! offered name when it is an official one, and can still be uninstalled. Icons come from offered packages only,
//! and a plugin installed from a file never gets one, whatever its id.
//! The agent returns no files, so the installed ones can be shown, and installed again, only while they are the ones
//! of the offered package.
//! `menu` leaves out Retry and Cancel: those belong to the task, not to the plugin.
//! `outdated` compares with what the host has or last tried. A plugin from a file stays what the user chose, so the
//! official one of its id is no update for it.
//! `chosen` says where the software came from, for plugins that let the user choose it.

use std::sync::Arc;

use rokan_core::collect::newer;
use rokan_core::collect::plugins::{InstalledPlugin, PluginRelease, PluginSource, PluginState, PluginTask};
use rokan_plugin_core::manifest::Manifest;

use super::errors::step;
use super::official::Bundle;
use super::say;
use super::text::{line, name};
use crate::manage::ManageDot;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum PluginStatus {
    Checking,
    Installed,
    UpdateAvailable,
    Installing,
    Updating,
    Uninstalling,
    InstallFailed,
    UpdateFailed,
    UninstallFailed,
    Damaged,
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

/// `busy`: a spinner stands for the dot. `headline`, `update` and `update_text` stand in the header of the plugin's page,
/// `menu` is its «more actions».
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PluginRow {
    pub id: String,
    pub name: String,
    pub icon: Option<String>,
    pub status: PluginStatus,
    pub status_text: String,
    pub note: Option<String>,
    pub dot: ManageDot,
    pub busy: bool,
    pub headline: String,
    pub update: Option<PluginButton>,
    pub update_text: Option<String>,
    pub menu: Vec<PluginButton>,
}

pub(crate) fn rows(
    host: &str,
    installed: &[InstalledPlugin],
    offered: &[Arc<Bundle>],
    blocked: &dyn Fn(&str, PluginCommand) -> Option<String>,
    lang: &str,
) -> Vec<PluginRow> {
    let show = Show { host, blocked, lang };
    let mut rows: Vec<_> = installed
        .iter()
        .map(|p| {
            let official = offered.iter().find(|b| b.package.manifest.id == p.id);
            (official.is_none(), show.on_host(p, official))
        })
        .collect();
    rows.sort_by_cached_key(|(other, row)| (*other, other.then(|| row.name.to_lowercase()), row.id.clone()));
    rows.into_iter().map(|(_, row)| row).collect()
}

struct Show<'a> {
    host: &'a str,
    blocked: &'a dyn Fn(&str, PluginCommand) -> Option<String>,
    lang: &'a str,
}

impl Show<'_> {
    fn say(&self, id: &'static str) -> String {
        say(id, &[], self.lang)
    }

    fn button(&self, id: &str, command: PluginCommand, dialog: bool) -> PluginButton {
        button(command, dialog, (self.blocked)(id, command), self.lang)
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
        let choice = manifest.as_ref().zip(release).and_then(|(m, r)| chosen(m, r, lang));

        let running = |id, task| {
            let target = p.target.as_ref().map(|r| line(&r.version)).unwrap_or_default();
            let text = say(id, &[("version", &target)], lang);
            p.step.map_or(text.clone(), |at| format!("{text} · {}", step(at, &task, lang)))
        };
        let stopped = |task| p.failure.as_ref().map(|f| step(f.step, &task, lang));
        let update = b.filter(|b| outdated(p, b));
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

        let reinstall = b.is_some_and(|b| p.current.as_ref().is_some_and(|r| r.source == PluginSource::Official && r.sha256 == b.sha256));
        let update = update.and_then(|b| match p.state {
            PluginState::InstallFailed => Some(self.button(&p.id, PluginCommand::Install, true)),
            PluginState::Installed | PluginState::UpdateFailed => Some(self.button(&p.id, PluginCommand::Update, b.scripts())),
            _ => None,
        });
        let menu: &[PluginCommand] = match p.state {
            PluginState::Installing | PluginState::Updating | PluginState::Uninstalling => &[],
            PluginState::Installed | PluginState::UpdateFailed if reinstall => &[PluginCommand::Files, PluginCommand::Reinstall, PluginCommand::Uninstall],
            PluginState::Installed | PluginState::UpdateFailed | PluginState::InstallFailed => &[PluginCommand::Uninstall],
            PluginState::UninstallFailed => &[PluginCommand::Uninstall, PluginCommand::ForceRemove],
            PluginState::Damaged => &[PluginCommand::ForceRemove],
        };
        PluginRow {
            id: p.id.clone(),
            name: known.map_or_else(|| line(&p.id), |m| name(m, lang)),
            icon: b.filter(|_| release.is_none_or(|r| r.source == PluginSource::Official)).and_then(|b| icon(b)),
            headline: [Some(line(self.host)), choice, Some(version_text), source, author]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" · "),
            status,
            status_text,
            note,
            dot: match p.state {
                PluginState::Installed => ManageDot::Ok,
                PluginState::Installing | PluginState::Updating | PluginState::Uninstalling => ManageDot::Offline,
                PluginState::InstallFailed | PluginState::UpdateFailed | PluginState::UninstallFailed | PluginState::Damaged => ManageDot::Alert,
            },
            busy: matches!(p.state, PluginState::Installing | PluginState::Updating | PluginState::Uninstalling),
            update_text: update_text.filter(|_| update.is_some()),
            update,
            menu: menu.iter().map(|&command| self.button(&p.id, command, true)).collect(),
        }
    }
}

pub(crate) fn outdated(p: &InstalledPlugin, offered: &Bundle) -> bool {
    let newest = p.target.as_ref().or(p.current.as_ref());
    newest.is_some_and(|r| r.source == PluginSource::Official && newer(&offered.package.manifest.version, &r.version))
}

pub(crate) fn choice(version: Option<&str>, lang: &str) -> String {
    match version {
        Some(version) => say("plugin-choice-official", &[("version", &line(version))], lang),
        None => say("plugin-choice-system", &[], lang),
    }
}

pub(crate) fn chosen(m: &Manifest, release: &PluginRelease, lang: &str) -> Option<String> {
    (!m.sources.is_empty()).then(|| choice(release.source_version.as_deref(), lang))
}

pub(crate) fn stored(release: &PluginRelease) -> Option<Manifest> {
    let m = Manifest::from_json(release.manifest.as_bytes()).ok()?;
    m.validate().is_empty().then_some(m)
}

pub(crate) fn icon(b: &Bundle) -> Option<String> {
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
    use super::super::testing::{KEY, LANGUAGES, bundle, manifest};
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
            files: Default::default(),
            scripts_ok: true,
            source_version: None,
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

    fn all(installed: &[InstalledPlugin], offered: &str) -> Vec<PluginRow> {
        rows("db-01", installed, &official(offered), &|_, _| None, "zh-Hans")
    }

    fn shown(p: InstalledPlugin, offered: &str) -> PluginRow {
        all(&[p], offered).remove(0)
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
            let row = shown(plugin(state, current, target), built_in);
            let name = format!("{state:?} {built_in}");
            assert_eq!(
                (row.status, row.status_text.as_str(), row.note.as_deref(), row.dot),
                (status, text, note, dot),
                "{name}"
            );
            assert_eq!(row.busy, matches!(state, S::Installing | S::Updating | S::Uninstalling), "{name}");
            assert_eq!(row.update.as_ref().map(|b| (b.command, b.title.as_str())), button, "{name}");
            assert_eq!(row.update_text, button.map(|_| format!("可更新到 {built_in}")), "{name}");
            assert_eq!(commands(&row.menu), menu, "{name}");
            assert!(row.menu.iter().all(|b| b.danger == matches!(b.command, Uninstall | ForceRemove)), "{name}");
            assert_eq!([&*row.name, &*row.icon.unwrap()], ["Demo", "<svg/>"], "{name}");
            assert_eq!(row.headline, format!("db-01 · 插件版本 {version} · 官方 · Someone"), "{name}");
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
        let rows = all(&installed, "1.1.0");
        for (row, name, icon) in [(&rows[0], "Demo", true), (&rows[1], "other", false)] {
            assert_eq!((row.name.as_str(), row.icon.is_some()), (name, icon));
            assert_eq!(
                (row.status, row.status_text.as_str(), row.note.as_deref()),
                (PluginStatus::Damaged, "已损坏", Some("无法读取安装记录"))
            );
            assert_eq!(row.dot, ManageDot::Alert);
            assert_eq!(row.headline, "db-01 · 插件版本未知");
            assert_eq!(commands(&row.menu), [(ForceRemove, "强制移除…")]);
            assert!(row.update.is_none());
        }
    }

    #[test]
    fn files_and_reinstall_need_the_embedded_bytes() {
        let mut other = plugin(PluginState::Installed, Some("1.0.0"), None);
        let mut file = other.clone();
        file.current.as_mut().unwrap().source = PluginSource::File;
        assert_eq!(commands(&shown(file, "1.0.0").menu), [(Uninstall, "卸载…")]);
        other.current.as_mut().unwrap().sha256 = "00".into();
        assert_eq!(commands(&shown(other, "1.0.0").menu), [(Uninstall, "卸载…")]);
    }

    #[test]
    fn only_an_official_plugin_is_updated() {
        for (version, source, updates) in [
            ("2.0.0", PluginSource::Official, false),
            ("1.0.0", PluginSource::File, false),
            ("1.0.0", PluginSource::Official, true),
        ] {
            let mut p = plugin(PluginState::Installed, Some(version), None);
            p.current.as_mut().unwrap().source = source;
            let row = shown(p, "1.1.0");
            let status = if updates { PluginStatus::UpdateAvailable } else { PluginStatus::Installed };
            assert_eq!((row.status, row.note.is_some(), row.update.is_some()), (status, updates, updates), "{version}");
        }
    }

    #[test]
    fn the_header_names_the_chosen_software() {
        let more = json!({"packages": {"apt": ["demo"]}, "sources": [{
            "manager": "apt", "url": "https://apt.example.com", "key": "key.asc", "suite": "{release}", "component": "main",
            "releases": {"noble": ["18"]}, "packages": ["demo-{version}"], "take": ["demo-{version}"]
        }]});
        let b = bundle(manifest(more), &[("key.asc", KEY)], PluginSource::Official);
        for (version, choice) in [(None, "系统自带"), (Some("18"), "18 · 官方源")] {
            let mut p = plugin(PluginState::Installed, Some("1.0.0"), None);
            p.current = Some(PluginRelease {
                source_version: version.map(Into::into),
                ..release(&b, PluginSource::Official)
            });
            assert_eq!(shown(p, "1.0.0").headline, format!("db-01 · {choice} · 插件版本 1.0.0 · 官方 · Someone"));
        }
    }

    #[test]
    fn scriptless_updates_open_no_dialog() {
        let plain = [bundle(manifest(json!({"version": "1.1.0"})), &[], PluginSource::Official)];
        let installed = [plugin(PluginState::Installed, Some("1.0.0"), None)];
        let row = rows("db-01", &installed, &plain, &|_, _| None, "zh-Hans").remove(0);
        assert_eq!(row.update.unwrap().title, "更新");
    }

    #[test]
    fn blocked_buttons_say_why() {
        let installed = [plugin(PluginState::Installed, Some("1.0.0"), None)];
        let blocked = |id: &str, command| (command != Uninstall).then(|| format!("{id} {command:?}"));
        let of = |version: &str| rows("db-01", &installed, &official(version), &blocked, "zh-Hans").remove(0);
        assert_eq!(of("1.1.0").update.unwrap().blocked.as_deref(), Some("demo Update"));
        let menu: Vec<_> = of("1.0.0").menu.into_iter().map(|b| b.blocked).collect();
        assert_eq!(menu, [Some("demo Files".into()), Some("demo Reinstall".into()), None]);
    }

    #[test]
    fn unreadable_manifest_keeps_uninstall() {
        for (id, name) in [("demo", "Demo"), ("other", "other")] {
            for text in [r#"{"id": "demo", "news": 1}"#.to_owned(), manifest(json!({"api": 2})).to_string()] {
                let mut p = plugin(PluginState::Installed, Some("2.0.0"), None);
                p.id = id.into();
                p.current.as_mut().unwrap().manifest = text;
                let row = shown(p, "1.0.0");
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
        let rows = all(&installed, "1.1.0");
        let shown: Vec<_> = rows.iter().map(|r| (r.id.as_str(), r.name.as_str(), r.icon.is_some())).collect();
        assert_eq!(shown, [("demo", "Mine", false), ("zz", "alpha", false), ("aa", "Beta", false)]);
        assert_eq!(commands(&rows[1].menu), [(Uninstall, "卸载…")]);
    }

    #[test]
    fn row_texts_are_cleaned() {
        let mut p = plugin(PluginState::Installed, Some("1.0.0"), None);
        let hostile = json!({"name": {"en": "De\u{202e}mo"}, "summary": {"en": "A\u{200b}b"}, "author": "Some\u{2066}one"});
        p.current.as_mut().unwrap().manifest = manifest(hostile).to_string();
        let row = rows("d\u{202e}b", &[p], &official("1.0.0"), &|_, _| None, "en").remove(0);
        assert_eq!([&*row.name, &*row.headline], ["Demo", "db · Plugin version 1.0.0 · Official · Someone"]);
    }

    #[test]
    fn every_command_has_a_title() {
        for lang in LANGUAGES {
            let titles = [Install, Update, Reinstall, Files, Retry, Uninstall, ForceRemove, Cancel].map(|c| button(c, false, None, lang).title);
            assert!(titles.iter().all(|t| !t.is_empty() && !t.contains('-')), "{lang}: {titles:?}");
        }
    }
}
