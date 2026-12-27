//! The boards of the design with their data: the page, its dialogs, the page of a plugin on a host, and what a plugin adds
//! to the themes and the commands. A scene is set before the hosts connect, and nothing is asked of the plugins before
//! every host has answered. Dialogs are taken once their countdown is over.
//! The page is known once both hosts that have PostgreSQL are read, one of which has too old an agent in `Systems`, and a
//! dialog once every host in it is judged.
use super::*;
use crate::{shell::Shell, shot::ShotPage};
use ShotPage::*;
use rokan_app::{
    app::{App as Core, AppPage},
    backend::mock::MockPluginsScene,
    manage::ManageSection,
};
use std::{rc::Rc, time::Duration};

pub(super) const NARROW: gpui_kit::Size<Pixels> = gpui_kit::size(px(960.), px(600.));

pub(super) async fn set(core: &Core, scene: MockPluginsScene) -> bool {
    core.mock_plugins_page(scene).await && core.mock_overview().await
}

pub(super) fn host(core: &Core, name: &str) -> String {
    let rows = core.hosts().rows(0, 100).rows;
    rows.into_iter().find(|row| row.name == name).unwrap().id
}

pub(super) fn known(plugins: &rokan_app::plugins::model::Plugins, scene: MockPluginsScene) -> bool {
    let hosts = if scene == MockPluginsScene::Systems { 1 } else { 2 };
    let hosts = rokan_app::i18n::label_count("plugin-home-hosts".into(), hosts);
    plugins.view().rows.iter().any(|row| row.id == "postgresql" && row.status == hosts)
}

pub(super) fn judged(confirm: &PluginInstall) -> bool {
    let checking = t("plugin-list-checking");
    confirm.targets.iter().all(|target| target.note != checking)
}

fn scene(page: ShotPage) -> MockPluginsScene {
    match page {
        PluginsRunning => MockPluginsScene::Installing,
        PluginsRefusals => MockPluginsScene::Refusals,
        PluginsSystems => MockPluginsScene::Systems,
        PluginsFailures => MockPluginsScene::Failures,
        _ => MockPluginsScene::Home,
    }
}

fn narrow(page: ShotPage) -> bool {
    matches!(page, PluginsNarrow | PluginsNarrowInstall | PluginsNarrowReader)
}

struct Stage {
    page: ShotPage,
    shell: Entity<Shell>,
    store: Entity<Store>,
    core: Arc<Core>,
    plugins: Arc<rokan_app::plugins::model::Plugins>,
    menu: Rc<ui::MenuSample>,
    step: usize,
}

impl Stage {
    async fn set(&self) -> Result<(), String> {
        if !set(&self.core, scene(self.page)).await {
            return Err("mock plugins failed".into());
        }
        if matches!(self.page, PluginsRemove | PluginsCatppuccin) {
            let theme = self.core.settings().set_theme("catppuccin/mocha".into()).await;
            theme.map_err(|error| error.to_string())?
        }
        Ok(())
    }

    fn page(&self) -> AppPage {
        match self.page {
            ManagePlugins | ManagePluginsEmpty => AppPage::Manage,
            PluginsThemes => AppPage::Settings,
            PluginsCommands => AppPage::Terminal,
            _ => AppPage::Plugins,
        }
    }

    fn known(&self) -> bool {
        self.page() != AppPage::Plugins || known(&self.plugins, scene(self.page))
    }

    fn enter(&self, w: &mut Window, cx: &mut App) {
        let host = |name| host(&self.core, name);
        let select = |id: &str| self.plugins.select(Some(id.into()));
        let run = |id: &str, command| self.plugins.run(id.into(), command, None);
        match self.page {
            PluginsLocal | PluginsCatppuccin => select("catppuccin"),
            PluginsRunning => {
                let hosts = ["prod-web-01", "prod-web-02"].map(host).into();
                self.core.mock_plugins_install("postgresql".into(), hosts);
                select("postgresql")
            }
            PluginsFailures => select("redis"),
            PluginsInstall | PluginsReader | PluginsNarrowInstall | PluginsNarrowReader => run("postgresql", PluginCommand::Install),
            PluginsUpdate => run("redis", PluginCommand::Update),
            PluginsRefusals | PluginsSystems => run("redis", PluginCommand::Install),
            PluginsRemove => run("catppuccin", PluginCommand::Uninstall),
            PluginsFile => self
                .plugins
                .open_file(concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/fixture-1.0.0.tar.gz").into()),
            PluginsRefused => self.plugins.open_file("missing.tar.gz".into()),
            PluginsThemes => self.shell.read(cx).settings.clone().update(cx, |view, cx| {
                view.select("appearance", cx);
                view.theme_menu = Some(self.menu.clone())
            }),
            PluginsCommands => {
                run("docker-commands", PluginCommand::Install);
                let dock = self.shell.read(cx).dock().cloned().unwrap();
                dock.update(cx, |dock, cx| dock.activate("commands", cx))
            }
            ManagePlugins => {
                let jump = self.core.open_host_plugin(host("prod-db-01"), "postgresql".into()).unwrap();
                crate::tunnels::follow(&self.store, jump, cx)
            }
            ManagePluginsEmpty => {
                let manage = self.store.read(cx).features.manage.clone();
                manage.update(cx, |m, cx| m.jump(host("prod-web-01"), ManageSection::Services, cx))
            }
            _ => select("postgresql"),
        }
        w.refresh()
    }

    fn choose(&self, confirm: &PluginInstall) {
        let ticket = confirm.confirm.ticket;
        let version = |prefix: &str| {
            let choices = &confirm.versions.as_ref().unwrap().choices;
            let choice = choices.iter().find(|choice| choice.title.starts_with(prefix)).unwrap();
            self.plugins.set_version(ticket, choice.index)
        };
        match self.page {
            PluginsRefusals | PluginsSystems => version("8.4"),
            PluginsInstall | PluginsNarrowInstall => {
                version("18");
                for name in ["prod-web-01", "prod-web-02"] {
                    self.plugins.set_target(ticket, host(&self.core, name), true)
                }
            }
            _ => {}
        }
    }

    fn dialog(&mut self, cx: &mut App) -> bool {
        let shell = self.shell.read(cx);
        let Some(sheet) = shell.sheet.clone().filter(|view| ui::shows_dialog(view.entity_id(), cx)) else {
            return false;
        };
        let feature = self.store.read(cx).features.plugins.clone();
        match self.plugins.dialog() {
            Some(PluginsDialog::Install { confirm }) if matches!(self.page, PluginsReader | PluginsNarrowReader) => {
                if let Ok(reader) = sheet.downcast::<files::Reader>() {
                    return reader.read(cx).editor.is_some();
                }
                let index = confirm.confirm.files.files.iter().position(|file| file.path == "server.js");
                feature.update(cx, |s, cx| {
                    s.reading = index;
                    cx.notify()
                });
                false
            }
            Some(PluginsDialog::Install { confirm: install }) => {
                if self.step == 0 {
                    self.step = 1;
                    self.choose(&install);
                    return false;
                }
                let confirm = &install.confirm;
                judged(&install) && confirm.action == confirm.spoken_action && feature.read(cx).dialog == self.plugins.dialog()
            }
            dialog => dialog.is_some(),
        }
    }

    fn done(&mut self, cx: &mut App) -> bool {
        let s = self.store.read(cx);
        let view = &s.features.plugins.read(cx).view;
        let hosts = view.detail.iter().flat_map(|detail| &detail.hosts).flat_map(|hosts| &hosts.rows);
        match self.page {
            ShotPage::Plugins | PluginsLocal | PluginsNarrow | PluginsCatppuccin => view.detail.is_some(),
            PluginsRunning => hosts.clone().any(|host| host.alert) && hosts.clone().any(|host| host.busy),
            PluginsFailures => view.issue.is_some() && hosts.clone().any(|host| host.alert),
            PluginsThemes => self.menu.ready.get(),
            PluginsCommands => s.quick_groups().iter().any(|group| group.plugin),
            ManagePlugins => s.features.manage.read(cx).shows_plugin("postgresql"),
            ManagePluginsEmpty => {
                let manage = s.features.manage.read(cx);
                manage.snapshot.connection == host(&self.core, "prod-web-01")
                    && manage.snapshot.status == rokan_app::manage::ManageStatus::Available
                    && manage.model.settled()
            }
            _ => self.dialog(cx),
        }
    }
}

pub(crate) fn prepare(page: ShotPage, shell: Entity<Shell>, w: &mut Window, cx: &mut App) {
    if narrow(page) {
        w.resize(NARROW)
    }
    let store = shell.read(cx).store.clone();
    let core = store.read(cx).core().clone();
    let motion = store.read(cx).theme().motion;
    let mut stage = Stage {
        page,
        shell,
        plugins: core.plugins(),
        store,
        core,
        menu: Default::default(),
        step: 0,
    };
    w.spawn(cx, async move |cx| {
        if let Err(error) = stage.set().await {
            eprintln!("SHOT {}: {error}", page.name());
            return;
        }
        let mut entered = false;
        for _ in 0..1500 {
            let Ok(done) = cx.update(|w, cx| {
                let shown = stage.page();
                if stage.store.read(cx).boot().page != shown {
                    stage.shell.update(cx, |shell, cx| shell.show(Some(shown), w, cx));
                    return false;
                }
                if !entered {
                    entered = stage.known();
                    if entered {
                        stage.enter(w, cx)
                    }
                    return false;
                }
                let done = stage.done(cx);
                if done {
                    page.after_transition(motion, w)
                }
                done
            }) else {
                return;
            };
            if done {
                return;
            }
            cx.background_executor().timer(Duration::from_millis(10)).await
        }
        eprintln!("SHOT {}: timed out", page.name());
    })
    .detach()
}

#[cfg(test)]
crate::shot::shot_tests!(plugins_shots:
    Plugins("plugins-detail"),
    PluginsLocal("plugins-detail"),
    PluginsInstall("form-dialog"),
    PluginsRunning("plugins-detail"),
    PluginsUpdate("form-dialog"),
    PluginsFile("form-dialog"),
    PluginsReader("form-dialog"),
    PluginsRefused("confirm-dialog"),
    PluginsRefusals("form-dialog"),
    PluginsSystems("form-dialog"),
    PluginsFailures("plugins-detail"),
    PluginsRemove("confirm-dialog"),
    PluginsNarrow("manage-rail"),
    PluginsNarrowInstall("form-dialog"),
    PluginsNarrowReader("form-dialog"),
    PluginsThemes("dropdown-title"),
    PluginsCommands("quick-plugin:docker-commands"),
    PluginsCatppuccin("plugins-detail"),
    ManagePlugins("plugins-page"),
    ManagePluginsEmpty("manage-plugins-install"),
);

#[cfg(test)]
fn plugins_shots(cx: &mut gpui_kit::TestAppContext, page: ShotPage, area: &'static str) {
    use crate::shell::tests::{open, shutdown};
    let (root, shell, cx) = open(cx, rokan_app::backend::mock::MockScenario::Overview);
    let settings = root.read_with(cx, |s, _| s.core().settings());
    let language = rokan_app::i18n::LanguageChoice::Tag { tag: "zh-Hans".into() };
    futures::executor::block_on(settings.set_language(language)).unwrap();
    if narrow(page) {
        cx.simulate_resize(NARROW);
    }
    cx.update(|w, cx| crate::shot::prepare(page, shell.clone(), w, cx));
    crate::shot::wait_ready(cx);
    assert!(cx.debug_bounds(area).is_some(), "{area}");
    shutdown(&root, cx)
}
