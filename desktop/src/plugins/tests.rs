//! The countdown of a dialog runs on the real clock, so a test that installs takes about four seconds.
use super::*;
use crate::{
    shell::{
        Shell,
        tests::{click, open, shutdown},
    },
    shot::{finish_frames, press, settles},
};
use futures::executor::block_on;
use gpui_kit::{TestAppContext, VisualTestContext, size, test::TestWindowExt as _};
use rokan_app::{
    app::{App as Core, AppPage},
    backend::mock::{MockPluginsScene, MockScenario},
    manage::ManageSection,
};

struct Scene {
    root: Entity<Store>,
    shell: Entity<Shell>,
    core: Arc<Core>,
    plugins: Arc<Plugins>,
}

impl Scene {
    fn new(cx: &mut TestAppContext, scene: MockPluginsScene) -> (Self, &mut VisualTestContext) {
        let (root, shell, cx) = open(cx, MockScenario::Overview);
        cx.update(|w, _| w.activate_window());
        let core = root.read_with(cx, |s, _| s.core().clone());
        assert!(block_on(shot::set(&core, scene)));
        finish_frames(cx);
        let plugins = core.plugins();
        let s = Self { root, shell, core, plugins };
        s.show(AppPage::Plugins, cx);
        s.known(scene, cx);
        (s, cx)
    }

    fn show(&self, page: AppPage, cx: &mut VisualTestContext) {
        self.core.navigate(page);
        settles(cx, |cx| self.shell.read_with(cx, |s, _| s.page() == page))
    }

    fn known(&self, scene: MockPluginsScene, cx: &mut VisualTestContext) {
        settles(cx, |_| shot::known(&self.plugins, scene));
        finish_frames(cx)
    }

    fn host(&self, name: &str) -> String {
        shot::host(&self.core, name)
    }

    fn target(&self, name: &str) -> SharedString {
        format!("plugin-target-{}", self.host(name)).into()
    }

    fn run(&self, id: &str, command: PluginCommand, cx: &mut VisualTestContext) {
        self.plugins.run(id.into(), command, None);
        settles(cx, |cx| self.shell.read_with(cx, |s, _| s.sheet.is_some()));
        self.judged(cx)
    }

    fn judged(&self, cx: &mut VisualTestContext) {
        settles(cx, |_| match self.plugins.dialog() {
            Some(PluginsDialog::Install { confirm }) => shot::judged(&confirm),
            _ => true,
        });
        finish_frames(cx)
    }

    fn install(&self) -> PluginInstall {
        match self.plugins.dialog() {
            Some(PluginsDialog::Install { confirm }) => confirm,
            other => panic!("{other:?}"),
        }
    }

    fn ready(&self, cx: &mut VisualTestContext) {
        settles(cx, |cx| cx.update(|w, _| w.find("plugins-confirm").disabled() != Some(true)))
    }

    fn check(&self, name: &str, cx: &mut VisualTestContext) {
        let id = self.target(name);
        cx.update(|w, cx| w.within(id).click(SharedString::from(name.to_owned()), cx));
        finish_frames(cx)
    }

    fn scroll_down(&self, cx: &mut VisualTestContext) {
        let point = cx.debug_bounds("form-dialog").unwrap().center();
        crate::bridge::scroll(cx, point, 0., -20000.);
        finish_frames(cx)
    }

    fn gone(&self, cx: &mut VisualTestContext) {
        settles(cx, |cx| self.shell.read_with(cx, |s, _| s.sheet.is_none()))
    }

    fn reader(&self, cx: &mut VisualTestContext) -> Entity<files::Reader> {
        let reader = |cx: &mut VisualTestContext| self.shell.read_with(cx, |s, _| s.sheet.clone()?.downcast::<files::Reader>().ok());
        settles(cx, |cx| reader(cx).is_some_and(|r| r.read_with(cx, |r, _| r.editor.is_some())));
        finish_frames(cx);
        reader(cx).unwrap()
    }
}

fn copied(cx: &mut VisualTestContext) -> String {
    click(cx, "plugins-copy");
    cx.update(|_, cx| cx.read_from_clipboard().unwrap().text().unwrap())
}

#[gpui_kit::test]
fn the_table_follows_the_filters_the_keys_and_the_search(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockPluginsScene::Home);
    for (id, filter) in [
        ("plugins-filter-installed", PluginFilter::Installed),
        ("plugins-filter-updates", PluginFilter::Updates),
        ("plugins-filter-hosts", PluginFilter::Hosts),
        ("plugins-filter-local", PluginFilter::Local),
        ("plugins-filter-all", PluginFilter::All),
    ] {
        click(cx, id);
        finish_frames(cx);
        let view = s.plugins.view();
        assert_eq!(view.filter, filter);
        cx.update(|w, _| {
            assert_eq!(w.find(id).selected(), Some(true), "{id}");
            for row in &view.rows {
                let label = w
                    .within(SharedString::from(format!("plugin-row-{}", row.id)))
                    .find("plugin")
                    .label()
                    .unwrap()
                    .to_owned();
                assert!(
                    [&row.name, &row.place, &row.source, &row.status].iter().all(|text| label.contains(*text)),
                    "{label}"
                );
            }
        });
    }

    let rows = s.plugins.view().rows;
    cx.update(|w, cx| w.within(SharedString::from(format!("plugin-row-{}", rows[0].id))).click("plugin", cx));
    finish_frames(cx);
    assert_eq!(s.plugins.view().selected.as_ref(), Some(&rows[0].id));
    settles(cx, |cx| cx.debug_bounds("plugins-detail").is_some());
    press("down", cx);
    assert_eq!(s.plugins.view().selected.as_ref(), Some(&rows[1].id));

    s.plugins.set_query("redis".into());
    finish_frames(cx);
    cx.update(|w, cx| w.within("plugin-row-redis").click("plugins-action", cx));
    settles(cx, |cx| s.shell.read_with(cx, |s, _| s.sheet.is_some()));
    assert_eq!(s.plugins.view().selected.as_deref(), Some("redis"), "its button shows it too");
    press("escape", cx);
    s.gone(cx);
    assert!(cx.debug_bounds("plugin-row-redis").is_some() && cx.debug_bounds("plugin-row-catppuccin").is_none());
    s.plugins.set_query("no such plugin".into());
    finish_frames(cx);
    assert!(cx.debug_bounds("plugins-empty").is_some());
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn a_narrow_window_has_icons_for_the_filters_and_no_summary(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockPluginsScene::Home);
    assert!(cx.debug_bounds("plugin-view-summary").is_some() && cx.debug_bounds("manage-rail").is_none());
    cx.simulate_resize(shot::NARROW);
    finish_frames(cx);
    assert!(cx.debug_bounds("plugin-view-summary").is_none() && cx.debug_bounds("manage-rail").is_some());
    cx.update(|w, _| assert!(w.try_find("nav-plugins").is_some()));
    click(cx, "plugins-filter-local");
    finish_frames(cx);
    assert_eq!(s.plugins.view().filter, PluginFilter::Local);
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn the_top_bar_marks_updates(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockPluginsScene::Home);
    let updates = s.plugins.view().counts.updates;
    assert!(updates > 0);
    cx.simulate_accessibility_activation();
    finish_frames(cx);
    let spoken = rokan_app::i18n::label_count("ui-plugins-updates-count".into(), updates);
    cx.update(|w, _| {
        assert_eq!(w.find("nav-plugins").selected(), Some(true));
        assert!(w.debug_a11y_tree_json().unwrap().contains(&spoken));
    });
    s.show(AppPage::Overview, cx);
    click(cx, "nav-plugins");
    settles(cx, |cx| s.shell.read_with(cx, |s, _| s.page() == AppPage::Plugins));
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn hosts_are_counted_and_every_change_counts_down_again(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockPluginsScene::Home);
    s.run("postgresql", PluginCommand::Install, cx);
    let targets = s.install().targets;
    cx.update(|w, _| {
        for target in &targets {
            let id = SharedString::from(format!("plugin-target-{}", target.host));
            let check = w.within(id).find(SharedString::from(target.name.clone()));
            assert_eq!(
                (check.checked(), check.disabled() == Some(true)),
                (Some(target.on), target.blocked),
                "{target:?}"
            );
            let reason = target.detail.as_ref().unwrap_or(&target.note);
            assert!(check.description().unwrap_or_default().contains(reason.as_str()));
        }
    });
    let label = |cx: &mut VisualTestContext| cx.update(|w, _| w.find("plugins-confirm").label().unwrap().to_owned());
    let none = label(cx);
    s.check("prod-web-01", cx);
    let one = label(cx);
    s.ready(cx);
    s.check("prod-web-02", cx);
    let two = label(cx);
    assert!(none != one && one != two && two.contains('2'), "{none} {one} {two}");
    assert!(!s.install().confirm.ready, "another host counts down again");
    s.ready(cx);
    s.check("prod-web-02", cx);
    assert_eq!(label(cx), one);

    let blocked = targets.iter().find(|target| target.blocked).unwrap();
    s.check(&blocked.name, cx);
    assert!(!s.install().targets.iter().any(|target| target.host == blocked.host && target.on));
    press("escape", cx);
    s.gone(cx);
    assert_eq!(s.plugins.dialog(), None);
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn another_version_can_rule_out_a_chosen_host(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockPluginsScene::Refusals);
    s.run("redis", PluginCommand::Install, cx);
    s.check("prod-web-01", cx);
    assert_eq!(s.install().targets.iter().filter(|target| target.on).count(), 1);

    let versions = s.install().versions.unwrap();
    let to = versions.choices.iter().position(|choice| choice.title.starts_with("8.4")).unwrap();
    click(cx, SharedString::from(versions.label));
    finish_frames(cx);
    click(cx, ("menu-item", to));
    s.judged(cx);
    let id = s.target("prod-web-01");
    let detail = s
        .install()
        .targets
        .into_iter()
        .find(|target| target.name == "prod-web-01")
        .unwrap()
        .detail
        .unwrap();
    cx.update(|w, _| {
        let check = w.within(id).find("prod-web-01");
        assert_eq!((check.checked(), check.disabled()), (Some(false), Some(true)));
        assert!(check.description().unwrap().contains(&detail));
        assert_eq!(w.find("plugins-confirm").disabled(), Some(true));
    });
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn an_installation_goes_on_without_its_dialog(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockPluginsScene::Installing);
    s.run("postgresql", PluginCommand::Install, cx);
    s.check("prod-web-01", cx);
    s.ready(cx);
    click(cx, "plugins-confirm");
    s.gone(cx);
    let web = s.host("prod-web-01");
    let row = || s.plugins.view().detail?.hosts?.rows.into_iter().find(|row| row.host == web);
    settles(cx, |_| row().is_some_and(|row| row.busy));
    finish_frames(cx);
    assert!(cx.debug_bounds(format!("plugin-host-{web}").leak()).is_some());

    s.run("redis", PluginCommand::Install, cx);
    press("escape", cx);
    s.gone(cx);
    assert!(row().unwrap().busy);
    s.core.mock_plugin_release(web.clone());
    settles(cx, |_| row().is_some_and(|row| !row.busy && !row.alert));
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn a_host_opens_its_page_of_the_plugin(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockPluginsScene::Home);
    s.plugins.select(Some("postgresql".into()));
    let id = SharedString::from(format!("plugin-host-{}", s.host("prod-db-01")));
    settles(cx, |cx| cx.update(|w, _| w.try_find(id.clone()).is_some()));
    finish_frames(cx);
    click(cx, id);
    let manage = s.root.read_with(cx, |s, _| s.features.manage.clone());
    settles(cx, |cx| manage.read_with(cx, |m, _| m.shows_plugin("postgresql")));
    assert_eq!(manage.read_with(cx, |m, _| m.section()), ManageSection::Plugins);

    s.plugins.run("redis".into(), PluginCommand::Update, Some(s.host("prod-db-01")));
    settles(cx, |cx| s.shell.read_with(cx, |s, _| s.sheet.is_some()));
    finish_frames(cx);
    cx.update(|w, _| assert!(w.try_find("plugins-confirm").is_some(), "the dialog stands over any page"));
    assert!(s.install().confirm.wide);
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn a_failed_host_says_why(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockPluginsScene::Failures);
    assert!(cx.debug_bounds("plugins-checked").is_none());
    cx.update(|w, _| assert!(w.try_find("plugins-retry").is_some()));
    s.plugins.select(Some("redis".into()));
    cx.simulate_accessibility_activation();
    settles(cx, |cx| cx.update(|w, _| w.debug_a11y_tree_json().unwrap().contains(&t("plugin-error-source"))));
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn return_never_installs_and_ports_start_unticked(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockPluginsScene::Home);
    s.run("redis", PluginCommand::Install, cx);
    s.check("prod-web-01", cx);
    s.ready(cx);
    let port = SharedString::from(t("plugin-view-open-port"));
    let detail = s.install().confirm.ports[0].detail.clone();
    cx.update(|w, _| {
        let check = w.find(port.clone());
        assert_eq!((check.checked(), check.description()), (Some(false), Some(detail.as_str())));
    });
    s.scroll_down(cx);
    click(cx, port.clone());
    cx.update(|w, _| assert_eq!(w.find(port).checked(), Some(true)));
    s.plugins.close(s.install().confirm.ticket);
    s.gone(cx);

    s.run("redis", PluginCommand::Install, cx);
    s.check("prod-web-01", cx);
    s.ready(cx);
    for _ in 0..30 {
        if cx.update(|w, _| w.find("plugins-confirm").focused() == Some(true)) {
            break;
        }
        press("tab", cx)
    }
    cx.update(|w, _| assert_eq!(w.find("plugins-confirm").focused(), Some(true)));
    press("enter", cx);
    s.gone(cx);
    assert_eq!(s.plugins.dialog(), None);
    assert!(s.plugins.view().rows.iter().all(|row| !row.busy));
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn the_reader_shows_whole_files_and_gives_the_focus_back(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockPluginsScene::Home);
    s.run("postgresql", PluginCommand::Install, cx);
    click(cx, "plugins-files");
    let reader = s.reader(cx);
    let confirm = s.install().confirm;
    let bytes = |index: usize| s.plugins.file(confirm.ticket, confirm.files.files[index].index, 0, files::BLOCK).bytes;
    assert_eq!(copied(cx).as_bytes(), bytes(0));
    click(cx, ("plugins-file", 0usize));
    press("down", cx);
    assert_eq!(s.reader(cx), reader);
    assert_eq!(copied(cx).as_bytes(), bytes(1));
    press("escape", cx);
    settles(cx, |cx| {
        cx.update(|w, _| w.try_find("plugins-copy").is_none() && w.find("plugins-files").focused() == Some(true))
    });

    click(cx, "plugins-files");
    s.reader(cx);
    s.plugins.close(confirm.ticket);
    s.gone(cx);
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn a_file_is_chosen_read_and_refused(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockPluginsScene::Home);
    let fixture = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures/reader.tar.gz");
    for path in [None, Some(fixture)] {
        click(cx, "plugins-from-file");
        let chosen = path.is_some();
        cx.simulate_path_prompt_response(move |_| path.map(|path| vec![path]));
        cx.run_until_parked();
        if chosen {
            settles(cx, |_| s.plugins.dialog().is_some());
        }
        assert_eq!(s.plugins.dialog().is_some(), chosen);
    }
    finish_frames(cx);
    assert!(!s.install().confirm.warnings.is_empty());
    click(cx, "plugins-files");
    s.reader(cx);
    let last = s.install().confirm.files.files.len() - 1;
    for _ in 0..last {
        press("down", cx)
    }
    cx.update(|w, _| assert_eq!(w.find(("plugins-file", last)).focused(), Some(true)));
    s.reader(cx);
    assert!(copied(cx) == "reader line\n".repeat(6000));
    cx.update(crate::shell::hide);
    finish_frames(cx);
    assert_eq!(s.plugins.dialog(), None);
    assert!(s.shell.read_with(cx, |s, _| s.sheet.is_none() && s.underlays.is_empty()));

    s.plugins.open_file("missing.tar.gz".into());
    settles(cx, |cx| cx.update(|w, _| w.try_find("dialog-confirm").is_some()));
    finish_frames(cx);
    cx.update(|w, _| assert!(w.try_find("dialog-cancel").is_none()));
    click(cx, "dialog-confirm");
    s.gone(cx);
    assert_eq!(s.plugins.dialog(), None);
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn a_long_dialog_keeps_its_buttons_in_the_window(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockPluginsScene::Home);
    s.run("redis", PluginCommand::Update, cx);
    for window in [shot::NARROW, size(px(680.), px(480.))] {
        cx.simulate_resize(window);
        finish_frames(cx);
        assert!(cx.debug_bounds("form-dialog").unwrap().size.width <= window.width);
        let button = cx.update(|w, _| w.find("plugins-confirm").bounds());
        assert!(button.bottom() < window.height);
        let last = s.install().confirm.files.files.len() - 1;
        s.scroll_down(cx);
        let row = cx.update(|w, _| w.find(("plugins-view", last)).bounds());
        assert!(row.top() > px(0.) && row.bottom() < button.top(), "{row:?}");
    }
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn a_theme_in_use_asks_before_it_goes(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockPluginsScene::Home);
    block_on(s.core.settings().set_theme("catppuccin/mocha".into())).unwrap();
    for id in ["dialog-cancel", "dialog-confirm"] {
        s.run("catppuccin", PluginCommand::Uninstall, cx);
        click(cx, id);
        s.gone(cx);
        let kept = id == "dialog-cancel";
        settles(cx, |_| (s.core.settings().state().theme == "catppuccin/mocha") == kept);
    }
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn commands_of_a_plugin_are_read_only(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockPluginsScene::Home);
    s.plugins.run("docker-commands".into(), PluginCommand::Install, None);
    let at = |cx: &mut VisualTestContext| s.root.read_with(cx, |s, _| s.quick_groups().iter().position(|group| group.plugin));
    settles(cx, |cx| at(cx).is_some());
    let at = at(cx).unwrap();
    let item = s.root.read_with(cx, |s, _| s.quick_groups()[at].items[0].clone());

    s.core.sessions().open_local();
    settles(cx, |cx| s.shell.read_with(cx, |s, _| s.page() == AppPage::Terminal && s.terminal().is_some()));
    let dock = s.shell.read_with(cx, |s, _| s.dock().cloned().unwrap());
    dock.update(cx, |dock, cx| dock.activate("commands", cx));
    settles(cx, |cx| cx.debug_bounds("quick-plugin:docker-commands").is_some());
    let sent = std::rc::Rc::new(std::cell::RefCell::new(vec![]));
    let _watch = cx.update(|_, cx| {
        let sent = sent.clone();
        cx.subscribe(&s.root, move |_, event: &crate::terminal::command_bar::Apply, _| {
            sent.borrow_mut().push((event.0.clone(), event.1))
        })
    });
    let id = SharedString::from(item.id.clone());
    settles(cx, |cx| cx.update(|w, _| w.within(id.clone()).find("apply").disabled() != Some(true)));
    cx.update(|w, cx| {
        assert!(w.within(id.clone()).try_find(SharedString::from(t("ui-batch-execute"))).is_none());
        w.within(id).click("apply", cx)
    });
    finish_frames(cx);
    assert_eq!(*sent.borrow(), [(item.command, rokan_app::settings::QuickClick::Fill)]);

    s.show(AppPage::Settings, cx);
    s.shell
        .read_with(cx, |s, _| s.settings.clone())
        .update(cx, |view, cx| view.select("quick-commands", cx));
    finish_frames(cx);
    cx.update(|w, _| {
        assert!(w.try_find("quick-new").is_some() && w.try_find(("quick-group", at)).is_none());
        assert!(at == 0 || w.try_find(("quick-group", 0usize)).is_some());
    });
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn a_lock_ends_the_dialog_and_the_page_comes_back(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockPluginsScene::Home);
    block_on(s.core.set_password(None, "test".into())).unwrap();
    s.run("postgresql", PluginCommand::Install, cx);
    block_on(s.core.lock());
    settles(cx, |cx| {
        s.root
            .read_with(cx, |s, cx| s.boot().lock.locked && s.features.plugins.read(cx).dialog.is_none())
    });
    block_on(s.core.unlock("test".into()));
    s.known(MockPluginsScene::Home, cx);
    settles(cx, |cx| cx.debug_bounds("plugin-row-postgresql").is_some());
    assert!(s.shell.read_with(cx, |s, _| s.sheet.is_none()));
    shutdown(&s.root, cx)
}
