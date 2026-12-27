//! Mirrors ManageStoreTests.swift. One service refresh reads system, user and selected detail.
//! Opening Cron reads the list and then, deferred, the selected job's last backup, which does not belong to the page
//! load, so tests that count calls wait for the reads a section makes before counting.
use super::*;
use crate::{
    bridge::{draw, lock_hidden, wait_until},
    shell::tests::{assert_static, open, shutdown},
};
use ManageSection::*;
use futures::executor::block_on;
use gpui_kit::{TestAppContext, VisualTestContext, test::TestWindowExt};
use rokan_app::backend::mock::MockScenario;

pub(super) fn host(i: u32) -> String {
    format!("5c020000-0000-4000-8000-{i:012x}")
}
pub(super) fn assert_tab_leaves(input: &Entity<gpui_kit::base::input::EditorState>, cx: &mut VisualTestContext) {
    use gpui_kit::Focusable as _;
    let text = cx.update(|w, cx| {
        input.update(cx, |i, cx| i.focus(w, cx));
        ui::input_value(input, cx)
    });
    for (key, here) in [("tab", false), ("shift-tab", true), ("shift-tab", false)] {
        crate::shot::press(key, cx);
        cx.update(|w, cx| {
            assert_eq!(ui::input_value(input, cx), text, "{key}");
            assert_eq!(input.focus_handle(cx).is_focused(w), here, "{key}")
        })
    }
}
pub(super) struct Scene {
    pub(super) root: Entity<Store>,
    pub(super) shell: Entity<Shell>,
    pub(super) store: Entity<ManageStore>,
    pub(super) core: Arc<rokan_app::app::App>,
}
impl Scene {
    pub(super) fn open(cx: &mut TestAppContext, scenario: MockScenario) -> (Self, &mut VisualTestContext) {
        let (root, shell, cx) = open(cx, scenario);
        let (store, core) = root.read_with(cx, |s, _| (s.features.manage.clone(), s.core().clone()));
        (Self { root, shell, store, core }, cx)
    }
    pub(super) fn show(&self, page: AppPage, cx: &mut VisualTestContext) {
        self.shell.update_in(cx, |s, w, cx| s.show(Some(page), w, cx));
        wait_until(cx, |cx| self.shell.read_with(cx, |s, _| s.page() == page));
    }
    pub(super) fn ready(cx: &mut TestAppContext, i: u32, section: ManageSection) -> (Self, &mut VisualTestContext) {
        let (s, cx) = Self::open(cx, MockScenario::Management);
        s.core.sessions().connect(host(i));
        s.show(AppPage::Manage, cx);
        s.store.update(cx, |m, cx| m.jump(host(i), section, cx));
        s.wait(cx, |m| {
            m.section() == section
                && m.snapshot.status == ManageStatus::Available
                && m.count(Services).is_some_and(|n| n > 0)
                && m.count(Cron).is_some_and(|n| n > 0)
                && (section != Sites || m.count(Sites).is_some())
                && m.model.settled()
        });
        draw(cx);
        (s, cx)
    }
    pub(super) fn hide(&self, cx: &mut VisualTestContext) {
        cx.update(crate::shell::hide);
        cx.simulate_visibility_change(gpui_kit::WindowVisibility::Hidden);
        draw(cx)
    }
    pub(super) fn raise(&self, page: Option<AppPage>, cx: &mut VisualTestContext) {
        let hidden = self.store.read_with(cx, |m, _| m.sheets_hidden);
        if hidden {
            assert!(self.shell.read_with(cx, |s, _| s.sheet.is_none()));
        }
        cx.update(|w, cx| crate::shell::raise(page, w, cx));
        if hidden {
            cx.simulate_visibility_change(gpui_kit::WindowVisibility::Visible);
        }
        crate::shot::finish_frames(cx);
        assert_eq!(self.core.state().page, AppPage::Manage, "{hidden} {page:?}");
        assert!(self.shell.read_with(cx, |s, _| s.sheet.is_some()));
    }
    pub(super) fn select(&self, id: &str, cx: &mut VisualTestContext) {
        self.store.update(cx, |m, cx| m.started(m.model.select_plugin(Some(id.into())), cx));
        self.wait(cx, |m| m.plugin().is_some_and(|p| p.id == id) && m.model.settled());
        crate::shot::finish_frames(cx)
    }
    pub(super) fn wait(&self, cx: &mut TestAppContext, f: impl Fn(&ManageStore) -> bool) {
        wait_until(cx, |cx| self.store.read_with(cx, |m, _| f(m)));
    }
}
#[cfg(not(windows))]
#[gpui_kit::test]
fn the_next_window_shows_the_same_host_and_section(cx: &mut TestAppContext) {
    let (s, cx) = Scene::ready(cx, 6, Sites);
    let (root, core) = (s.root.clone(), s.core.clone());
    core.sessions().connect(host(0)); // the terminal in front is of another host
    wait_until(cx, |_| core.sessions().state().sessions.len() == 2);
    core.navigate(AppPage::Manage);
    s.wait(cx, |m| m.snapshot.connection == host(6));
    let targets = s.store.read_with(cx, |m, _| m.targets.len());
    crate::main_window::tests::own(&root, cx);
    drop(s);
    cx.update(|w, cx| crate::shell::close_with_tray(true, w, cx));
    cx.run_until_parked();
    assert!(cx.windows().is_empty());
    crate::main_window::tests::show(&root, cx);
    let store = root.read_with(cx, |s, _| s.features.manage.clone());
    store.read_with(cx, |m, _| {
        assert_eq!((m.targets.len(), &m.snapshot.connection, m.section()), (targets, &host(6), Sites));
    });
    core.shutdown()
}
#[gpui_kit::test]
fn manage_page_routes_and_watches(cx: &mut TestAppContext) {
    let (s, cx) = Scene::open(cx, MockScenario::Management);
    s.core.sessions().connect(host(0));
    s.show(AppPage::Manage, cx);
    s.wait(cx, |m| m.snapshot.connection == host(0));
    s.store.update(cx, |m, cx| {
        m.jump(host(1), Cron, cx);
        m.choose_host(&[host(0), host(1)], Some(host(0)), None, cx);
        assert_eq!(m.snapshot.connection, host(1));
        m.choose_host(&[host(0)], None, Some(host(0)), cx);
        assert_eq!(m.snapshot.connection, host(0));
    });
    shutdown(&s.root, cx)
}
#[gpui_kit::test]
fn every_section_builds_an_accessibility_tree(cx: &mut TestAppContext) {
    let (s, cx) = Scene::ready(cx, 0, Services);
    cx.simulate_accessibility_activation();
    for section in [Services, Cron, Logs, Firewall, Security, Sites, Certs] {
        s.store.update(cx, |m, cx| m.set_section(section, cx));
        s.wait(cx, |m| m.model.settled());
        crate::shot::finish_frames(cx);
    }
    s.select("postgresql", cx);
    assert!(cx.debug_bounds("plugins-page").is_some());
    shutdown(&s.root, cx)
}
#[gpui_kit::test]
fn management_page_loads_and_releases_the_watch(cx: &mut TestAppContext) {
    let (s, cx) = Scene::ready(cx, 0, Services);
    s.store.read_with(cx, |m, _| {
        assert_eq!(m.count(Cron), Some(12));
        assert_eq!(m.snapshot.name, "prod-web-01");
        assert!(m.snapshot.agent_version.is_some());
    });
    s.show(AppPage::Overview, cx);
    s.wait(cx, |m| m.model.state().connection.is_empty() && m.timers.is_empty());
    s.show(AppPage::Manage, cx);
    s.wait(cx, |m| m.snapshot.connection == host(0));
    s.core.sessions().open_local();
    wait_until(cx, |cx| s.shell.read_with(cx, |sh, _| sh.page() == AppPage::Terminal));
    shutdown(&s.root, cx)
}
#[gpui_kit::test]
fn manage_page_static_no_frames(cx: &mut TestAppContext) {
    let (s, cx) = Scene::ready(cx, 0, Services);
    assert_static(cx);
    s.select("postgresql", cx);
    s.wait(cx, |m| m.shows_plugin("postgresql"));
    crate::shot::finish_frames(cx);
    assert_static(cx);
    shutdown(&s.root, cx)
}
#[gpui_kit::test]
fn mac_manage_shows_cron_and_logs_only(cx: &mut TestAppContext) {
    let (s, cx) = Scene::open(cx, MockScenario::Management);
    s.core.sessions().connect(host(12));
    s.show(AppPage::Manage, cx);
    s.wait(cx, |m| m.snapshot.status == ManageStatus::NotInstalled);
    block_on(s.core.monitor().install_agent(host(12))).unwrap();
    s.wait(cx, |m| m.snapshot.status == ManageStatus::Available && m.count(Cron) == Some(2));
    s.store.read_with(cx, |m, _| assert_eq!(m.snapshot.sections, [Cron, Logs]));
    shutdown(&s.root, cx)
}
#[gpui_kit::test]
fn windows_services_have_no_actions(cx: &mut TestAppContext) {
    let (s, cx) = Scene::open(cx, MockScenario::Management);
    let windows = block_on(s.core.mock_desktops(rokan_app::backend::mock::MockDesktopScene::Mixed))
        .unwrap()
        .remove(0);
    s.core.sessions().connect(windows);
    s.show(AppPage::Manage, cx);
    s.wait(cx, |m| {
        m.snapshot.system == ManageSystem::Windows && m.model.settled() && !m.services.rows.is_empty()
    });
    s.store.read_with(cx, |m, _| assert_eq!(m.snapshot.sections, [Services]));
    crate::shot::finish_frames(cx);
    let unit = s.store.read_with(cx, |m, _| m.services.rows[m.services.view.order[0] as usize].unit.clone());
    let row = cx.update(|w, _| w.find(gpui_kit::SharedString::from(unit)).bounds().center());
    for right in [false, true] {
        if right {
            crate::ui::right_press(row, cx)
        } else {
            cx.simulate_click(row, Default::default())
        }
        crate::shot::finish_frames(cx);
        for id in [
            "service-more",
            "start",
            "manage-stop",
            "manage-restart",
            "manage-service-more",
            "manage-service-stop",
            "manage-service-start",
        ] {
            assert!(cx.update(|w, _| w.try_find(id).is_none()), "{id}");
        }
        assert!(cx.update(|w, _| gpui_kit::test::TestQueryExt::find_all_by_role(w, gpui_kit::Role::Menu).is_empty()));
    }
    let units: Vec<_> = s.store.read_with(cx, |m, _| {
        m.services.view.order.iter().map(|i| m.services.rows[*i as usize].unit.clone()).collect()
    });
    let chosen = |cx: &mut VisualTestContext| {
        let picked = |unit: &&String| cx.update(|w, _| w.try_find(gpui_kit::SharedString::from((*unit).clone())).and_then(|e| e.selected())) == Some(true);
        units.iter().filter(picked).cloned().collect::<Vec<_>>()
    };
    assert_eq!(chosen(cx), units[..1]);
    for (key, at) in [("down", 1), ("down", 2), ("up", 1)] {
        crate::shot::press(key, cx);
        assert_eq!(chosen(cx), units[at..=at], "{key}");
    }
    s.store.read_with(cx, |m, _| assert!(m.services.pane.selected.is_none()));
    shutdown(&s.root, cx)
}
#[gpui_kit::test]
fn management_probe_states(cx: &mut TestAppContext) {
    use ManageStatus::*;
    for (i, action, status) in [
        (12, "ui-manage-install", None),
        (14, "monitor-agent-authorize", None),
        (16, "manage-terminal", None),
        (1, "", Some(NotInstalled)),
        (2, "", Some(NeedsUpdate)),
        (3, "", Some(Unsupported)),
    ] {
        let (s, cx) = Scene::open(cx, if status.is_some() { MockScenario::Management } else { MockScenario::Showcase });
        block_on(s.core.monitor().set_enabled(false)).unwrap();
        s.show(AppPage::Manage, cx);
        s.store.update(cx, |m, cx| m.jump(host(i), Services, cx));
        s.wait(cx, |m| m.snapshot.empty.as_ref().is_some_and(|e| e.action == t("manage-connect")));
        s.core.sessions().connect(host(i));
        s.wait(cx, |m| {
            status.map_or_else(
                || {
                    m.snapshot
                        .empty
                        .as_ref()
                        .is_some_and(|e| !e.title.is_empty() && !e.detail.is_empty() && e.action == t(action))
                },
                |v| m.snapshot.status == v,
            )
        });
        shutdown(&s.root, cx)
    }
}
#[gpui_kit::test]
fn management_headers_align_and_stats_tabs_switch(cx: &mut TestAppContext) {
    let (s, cx) = Scene::ready(cx, 0, Sites);
    crate::shot::finish_frames(cx);
    let toolbar = cx.debug_bounds("manage-toolbar").unwrap();
    assert_eq!(cx.debug_bounds("manage-refresh").unwrap().size, gpui_kit::size(px(32.), px(32.)));
    let header = cx.debug_bounds("manage-inspector-header").unwrap();
    assert_eq!(header.size.height, px(44.));
    assert_eq!(header.bottom(), toolbar.bottom());
    let toggle = cx.update(|w, _| w.find(("dock-menu", Dock::Trailing as usize)).bounds());
    assert_eq!(toggle.center().y, header.center().y);
    assert_eq!(toggle.size.width, px(32.));
    assert_eq!(toggle.left() - cx.debug_bounds("manage-inspector-title").unwrap().right(), px(8.));
    for (id, visible) in [("site-stats-tab", true), ("site-list-tab", false)] {
        cx.update(|w, cx| w.click(id, cx));
        s.wait(cx, |m| {
            m.model.stats_state().visible == visible && m.snapshot.detail_shown != visible && m.model.settled()
        });
        crate::shot::finish_frames(cx);
        assert_eq!(cx.debug_bounds("manage-inspector-header").is_none(), visible);
    }
    shutdown(&s.root, cx)
}
#[gpui_kit::test]
fn rail_replaces_collapsed_sidebar(cx: &mut TestAppContext) {
    let (s, cx) = Scene::ready(cx, 0, Services);
    for collapsed in [true, false] {
        cx.update(|w, cx| s.shell.read(cx).dock().unwrap().clone().update(cx, |d, cx| d.toggle(Dock::Leading, w, cx)));
        crate::shot::finish_frames(cx);
        assert_eq!(cx.debug_bounds("manage-rail").map(|b| b.size.width), collapsed.then_some(px(52.)));
        for id in sidebar::IDS {
            assert_eq!(cx.debug_bounds(id).unwrap().size.height, px(if collapsed { 32. } else { 28. }), "{id}");
        }
        let picker = cx.debug_bounds("manage-host").unwrap();
        if collapsed {
            assert_eq!(picker.size.width, px(36.));
            assert_eq!(cx.debug_bounds("manage-host-dot").unwrap().size.width, px(12.));
        } else {
            assert_eq!(picker.right(), cx.debug_bounds("manage-services").unwrap().right());
            let name = cx.debug_bounds("manage-host-name").unwrap();
            assert!(!name.is_empty() && name.intersect(&picker) == name && name.right() < picker.right());
        }
    }
    shutdown(&s.root, cx)
}
#[gpui_kit::test]
fn rail_rows_keep_native_32_in_standard_density(cx: &mut TestAppContext) {
    let (s, cx) = Scene::ready(cx, 0, Services);
    block_on(s.core.settings().set_density(rokan_app::theme::Density::Standard)).unwrap();
    wait_until(cx, |cx| s.root.read_with(cx, |r, _| r.theme().metrics.h32 == 36.));
    cx.update(|w, _| w.activate_window());
    cx.update(|w, cx| s.shell.read(cx).dock().unwrap().clone().update(cx, |d, cx| d.toggle(Dock::Leading, w, cx)));
    crate::shot::finish_frames(cx);
    let rows: Vec<_> = sidebar::IDS.iter().map(|id| cx.debug_bounds(id).unwrap()).collect();
    for (row, next) in rows.iter().zip(&rows[1..]) {
        assert_eq!((row.size.height, next.top() - row.top()), (px(32.), px(34.)), "{row:?}");
    }
    s.store.update(cx, |m, cx| m.set_section(Logs, cx));
    draw(cx);
    assert_eq!(cx.debug_bounds("selection-slide"), Some(rows[0]));
    let fill = s.root.read_with(cx, |r, _| r.theme().color(crate::theme::ThemeColorName::SelectionNav));
    let rail = cx.debug_bounds("manage-rail").unwrap();
    let fills = cx.update(|w, _| {
        let rail = rail.scale(w.scale_factor());
        let mut shapes: Vec<_> = w
            .painted_scene()
            .quads
            .iter()
            .filter(|q| q.background.as_solid() == Some(fill) && rail.contains(&q.bounds.origin))
            .map(|q| q.bounds)
            .collect();
        shapes.dedup();
        shapes.len()
    });
    assert_eq!(fills, 1, "one highlight while the block moves");
    shutdown(&s.root, cx)
}
#[gpui_kit::test]
fn stale_generation_results_dropped(cx: &mut TestAppContext) {
    let (s, cx) = Scene::ready(cx, 0, Services);
    let (tx, rx) = futures::channel::oneshot::channel();
    let applied = std::rc::Rc::new(std::cell::Cell::new(false));
    let mark = applied.clone();
    s.store.update(cx, |m, cx| {
        m.after(async move { rx.await.unwrap() }, cx, move |_, (), _| mark.set(true));
        m.jump(host(1), Cron, cx);
    });
    tx.send(()).unwrap();
    cx.run_until_parked();
    assert!(!applied.get());
    shutdown(&s.root, cx)
}
#[gpui_kit::test]
fn version_change_syncs_only_its_section(cx: &mut TestAppContext) {
    let (s, cx) = Scene::ready(cx, 0, Services);
    s.store.update(cx, |m, cx| {
        let mut next = m.snapshot.clone();
        next.cron_version += 1;
        m.synced.clear();
        m.sync(next, cx);
        assert_eq!(m.synced, ["cron"]);
    });
    shutdown(&s.root, cx)
}
#[gpui_kit::test]
fn switching_host_clears_section_state(cx: &mut TestAppContext) {
    let (s, cx) = Scene::ready(cx, 0, Services);
    s.store.update(cx, |m, cx| {
        let generation = m.generation;
        m.packages.pane.include_output = Some("sample".into());
        m.jump(host(1), Cron, cx);
        assert!(m.generation > generation && m.timers.is_empty());
        assert_eq!(m.packages.pane, PackagePane::default());
    });
    shutdown(&s.root, cx)
}
#[gpui_kit::test]
fn page_polls_wait_for_the_whole_read(cx: &mut TestAppContext) {
    let (s, cx) = Scene::ready(cx, 0, Services);
    for (page, count) in [(Services, 3), (Firewall, 1), (Security, 3)] {
        s.store.update(cx, |m, cx| m.set_section(page, cx));
        s.wait(cx, |m| m.model.settled());
        s.core.mock_hold("manage".into());
        let base = s.core.mock_calls("manage".into());
        s.store.update(cx, |m, cx| {
            for _ in 0..3 {
                m.refresh(true, cx)
            }
        });
        s.wait(cx, |_| s.core.mock_calls("manage".into()) > base);
        s.store.update(cx, |m, cx| m.refresh(true, cx));
        assert_eq!(s.core.mock_calls("manage".into()), base + 1);
        s.core.mock_release("manage".into());
        s.wait(cx, |m| m.model.settled());
        assert_eq!(s.core.mock_calls("manage".into()) - base, count);
    }
    shutdown(&s.root, cx)
}
#[gpui_kit::test]
fn periodic_refresh_only_on_visible_services(cx: &mut TestAppContext) {
    let (s, cx) = Scene::ready(cx, 0, Services);
    block_on(s.core.set_password(None, "temporary-password".into())).unwrap();
    let calls = || s.core.mock_calls("manage".into());
    for (phase, reads) in [0, 2, 3, 0].into_iter().enumerate() {
        let before = calls();
        if let Some(section) = [None, Some(Cron), Some(Services), None][phase] {
            s.store.update(cx, |m, cx| m.set_section(section, cx));
        }
        s.wait(cx, |m| m.model.settled() && calls() >= before + reads);
        match phase {
            2 => s.root.update(cx, |r, cx| r.set_visible(false, cx)),
            3 => lock_hidden(&s.root, cx),
            _ => {}
        }
        let base = calls();
        for n in 1..=3 {
            cx.executor().advance_clock(Duration::from_secs(5));
            cx.run_until_parked();
            if phase == 0 {
                s.wait(cx, |m| m.model.settled() && calls() >= base + n * 3);
            }
        }
        assert_eq!(calls() - base, if phase == 0 { 9 } else { 0 });
    }
    shutdown(&s.root, cx)
}
#[gpui_kit::test]
fn lock_while_hidden_clears_sheets_and_timers(cx: &mut TestAppContext) {
    let (s, cx) = Scene::ready(cx, 0, Services);
    block_on(s.core.set_password(None, "temporary-password".into())).unwrap();
    cx.update(|w, cx| sheet::push(cx.new(|_| gpui_kit::Empty).into(), w, cx));
    s.store.update(cx, |m, cx| {
        m.debounce("search", Duration::from_millis(250), |_, _| panic!(), cx);
        assert_eq!(m.timers.len(), 2);
        m.cleared.clear();
    });
    lock_hidden(&s.root, cx);
    assert!(s.shell.read_with(cx, |s, _| s.sheet.is_none() && s.underlays.is_empty()));
    s.store.read_with(cx, |m, _| {
        assert!(m.timers.is_empty());
        for part in [
            "services", "logs", "cron", "sites", "certs", "order", "stats", "firewall", "security", "packages",
        ] {
            assert!(m.cleared.contains(&part));
        }
    });
    shutdown(&s.root, cx)
}
#[gpui_kit::test]
fn manage_sheets_follow_store_keys(cx: &mut TestAppContext) {
    let (s, cx) = Scene::ready(cx, 6, Sites);
    let model = s.core.manage();
    block_on(model.request_package(Package::Nginx, PackageAction::InstallWithUpgrade).wait());
    wait_until(cx, |cx| s.shell.read_with(cx, |s, _| s.sheet.is_some()));
    let ticket = model.package_state().prompt.unwrap().ticket;
    draw(cx);
    assert_eq!(cx.debug_bounds("form-dialog").unwrap().size.width, px(448.));
    crate::shot::tab_to("package-confirm", cx);
    crate::shot::press("enter", cx);
    wait_until(cx, |_| model.package_state().prompt.is_none_or(|p| p.ticket != ticket));
    crate::shot::finish_frames(cx);
    assert!(model.package_state().job.is_none(), "Enter never accepts an upgrade of the system");
    assert!(s.shell.read_with(cx, |s, _| s.sheet.is_none()));
    shutdown(&s.root, cx)
}
fn start(m: &ManageModel) {
    m.sample_install(InstallChunk::Started {
        installer: Installer::Apt,
        package: Package::Nginx,
        action: PackageAction::Install,
    });
}
#[gpui_kit::test]
fn package_prompt_and_install_output_stream(cx: &mut TestAppContext) {
    let (s, cx) = Scene::ready(cx, 6, Sites);
    let model = s.core.manage();
    start(&model);
    let mut height = px(0.);
    for text in ["first", "\nsecond", "\n3\n4\n5\n6\n7\n8\n9\n10\n11\n12"] {
        model.sample_install(InstallChunk::Output { text: text.into() });
        s.wait(cx, |m| m.packages.output.bytes.ends_with(text.as_bytes()));
        draw(cx);
        let output = cx.debug_bounds("install-output").unwrap();
        assert!(output.size.height > height);
        height = output.size.height;
    }
    assert_eq!(height, px(192.));
    model.sample_install(InstallChunk::Slow);
    s.wait(cx, |m| m.packages.pane.job.as_ref().is_some_and(|j| j.slow));
    draw(cx);
    assert!(cx.debug_bounds("ui-site-slow").is_some());
    let spinner = cx.debug_bounds("banner-spinner").unwrap();
    assert_eq!(cx.debug_bounds("banner-text").unwrap().left() - spinner.right(), px(8.));
    model.sample_install(InstallChunk::Done {
        installed: false,
        enabled: false,
        started: false,
        code: Some(1),
        failure: Some(InstallFailure::Locked),
        notes: vec![],
        version: None,
    });
    s.wait(cx, |m| m.packages.pane.job.as_ref().is_some_and(|j| j.failure == Some(InstallFailure::Locked)));
    draw(cx);
    assert!(cx.debug_bounds("package-failure").is_some());
    assert!(cx.debug_bounds("banner-spinner").is_none());
    shutdown(&s.root, cx)
}
#[gpui_kit::test]
fn job_output_trims_to_core_window(cx: &mut TestAppContext) {
    let (s, cx) = Scene::ready(cx, 6, Sites);
    let model = s.core.manage();
    start(&model);
    let mut out = install::JobOutput::default();
    for text in ["a".repeat(65536), "tail".into()] {
        model.sample_install(InstallChunk::Output { text });
        let p = model.package_state();
        out.read(&model, OutputSource::Install, p.stream, p.version);
    }
    assert!(out.truncated);
    assert_eq!(out.bytes.len(), 65536);
    assert!(out.bytes.ends_with(b"tail"));
    assert_eq!(out.lines.text().as_bytes(), out.bytes);
    start(&model);
    let p = model.package_state();
    out.read(&model, OutputSource::Install, p.stream, p.version);
    assert!(out.bytes.is_empty() && out.lines.text().is_empty());
    shutdown(&s.root, cx)
}

crate::shot::shot_tests!(management_shell_shots:
    ManageEmpty,
    ManageUnselected,
    ManageStates,
    ManageMac,
    ManageRail,
    Manage,
    ManageConfirmSSH,
    ManageCron,
    ManageCronEdit,
    ManageLogs,
);
fn management_shell_shots(cx: &mut TestAppContext, page: ShotPage) {
    use ShotPage::*;
    let scenario = match page {
        ManageEmpty => MockScenario::Populated { connections: 0, groups: 0 },
        ManageUnselected => MockScenario::Populated { connections: 3, groups: 1 },
        _ => MockScenario::Management,
    };
    let (s, cx) = Scene::open(cx, scenario);
    cx.update(|w, cx| crate::shot::prepare(page, s.shell.clone(), w, cx));
    crate::shot::wait_ready(cx);
    assert_eq!(s.shell.read_with(cx, |s, _| s.page()), AppPage::Manage);
    let selector = match page {
        ManageEmpty => "manage-add-host",
        ManageUnselected => "ui-manage-select-host",
        ManageStates => "manage-agent",
        ManageConfirmSSH => "ssh-warning",
        ManageCronEdit => "value-cron-source",
        _ => "manage-refresh",
    };
    assert!(cx.debug_bounds(selector).is_some(), "{page:?} {selector}");
    if matches!(page, ManageUnselected | ManageMac) {
        assert!(cx.update(|w, _| w.try_find(("dock-menu", Dock::Leading as usize)).is_none()));
    }
    s.store.read_with(cx, |m, _| match page {
        ManageEmpty | ManageUnselected => assert!(m.snapshot.connection.is_empty()),
        ManageMac => assert_eq!(m.count(Cron), Some(2)),
        ManageStates => assert!(m.snapshot.empty.as_ref().unwrap().locked),
        _ => assert_eq!(m.count(Services), Some(14)),
    });
    shutdown(&s.root, cx)
}
#[gpui_kit::test]
fn follow_stops_on_hide_and_exit(cx: &mut TestAppContext) {
    let (s, cx) = Scene::open(cx, MockScenario::Management);
    cx.update(|w, cx| shot::setup(ShotPage::ManageLogs, &s.shell, w, cx));
    for leave in [false, true] {
        s.wait(cx, |m| shot::ready(m) && m.section() == Logs && m.snapshot.log_version > 0);
        let model = s.core.manage();
        model.set_following(true);
        s.wait(cx, |m| m.snapshot.following);
        if leave {
            s.show(AppPage::Overview, cx)
        } else {
            s.root.update(cx, |r, cx| r.set_visible(false, cx))
        }
        wait_until(cx, |_| !model.state().following);
        assert_eq!(model.state().connection.is_empty(), leave);
        if !leave {
            s.root.update(cx, |r, cx| r.set_visible(true, cx))
        }
    }
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn search_debounces_and_stops_on_section_change(cx: &mut TestAppContext) {
    let (s, cx) = Scene::ready(cx, 0, Services);
    let search = cx.update(|w, cx| {
        common::ManageSearch::new("ui-manage-search-services", &s.store, w, cx, |m, value, _| {
            m.local_issue = Some(ManageIssue {
                message: value,
                action: String::new(),
                detail: None,
            })
        })
    });
    let mut field = s.root.read_with(cx, |r, _| search.view(r.theme()));
    assert_eq!(field.style().size.width, Some(px(160.).into()));
    for text in ["first", "last"] {
        search.0.update_in(cx, |input, w, cx| input.replace_all(text, w, cx));
        cx.run_until_parked();
    }
    cx.executor().advance_clock(Duration::from_millis(249));
    cx.run_until_parked();
    assert!(s.store.read_with(cx, |m, _| m.issue().is_none()));
    cx.executor().advance_clock(Duration::from_millis(1));
    cx.run_until_parked();
    s.store.read_with(cx, |m, _| assert_eq!(m.issue().unwrap().message, "last"));
    search.0.update_in(cx, |input, w, cx| input.replace_all("stale", w, cx));
    cx.run_until_parked();
    s.store.update(cx, |m, cx| m.set_section(Cron, cx));
    cx.executor().advance_clock(Duration::from_millis(250));
    cx.run_until_parked();
    assert!(s.store.read_with(cx, |m, _| m.local_issue.is_none()));
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn section_controls_use_shell_headers(cx: &mut TestAppContext) {
    let (s, cx) = Scene::ready(cx, 0, Services);
    let reads = || s.core.mock_calls("manage".into());
    for (section, filter, action, inspector, count) in [
        (
            Services,
            "manage-filter-0",
            "ui-manage-search-services",
            Some(("service-title", "manage-service-more")),
            0,
        ),
        (Cron, "cron-paused", "cron-new", Some(("job-title", "manage-job-more")), 2),
        (Logs, "manage-files", "logs-save", None, 0),
    ] {
        let before = reads();
        s.store.update(cx, |m, cx| m.set_section(section, cx));
        s.wait(cx, |m| m.section() == section && m.model.settled() && reads() >= before + count);
        crate::shot::finish_frames(cx);
        let toolbar = cx.debug_bounds("manage-toolbar").unwrap();
        for id in [filter, action] {
            let control = cx.debug_bounds(id).unwrap_or_else(|| cx.update(|w, _| w.find(id).bounds()));
            assert!(toolbar.contains(&control.center()), "{id}");
        }
        if let Some((title, more)) = inspector {
            let header = cx.debug_bounds("manage-inspector-header").unwrap();
            assert_eq!(header.bottom(), toolbar.bottom());
            assert!(header.contains(&cx.debug_bounds(title).unwrap().center()));
            assert!(header.contains(&cx.update(|w, _| w.find(more).bounds().center())));
        } else {
            s.wait(cx, |m| m.model.settled());
            let held = reads() + 1;
            s.core.mock_hold("manage".into());
            cx.update(|w, cx| w.click(filter, cx));
            s.wait(cx, |m| m.snapshot.files_mode && reads() == held);
            draw(cx);
            let field = cx.debug_bounds("ui-manage-filter-file").unwrap();
            assert!(toolbar.contains(&field.center()));
            assert!(reads() == held && s.store.read_with(cx, |m, _| !m.model.settled()));
            s.core.mock_release("manage".into());
            cx.update(|w, cx| w.click("manage-journal", cx));
            s.wait(cx, |m| !m.snapshot.files_mode && m.model.settled());
        }
    }
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn another_section_fades_in(cx: &mut TestAppContext) {
    use gpui_kit::{Bounds, point};
    let (s, cx) = Scene::ready(cx, 0, Services);
    cx.update(|w, _| w.activate_window());
    crate::shot::finish_frames(cx);
    let center = cx.debug_bounds("dock-center").unwrap();
    let detail = cx.debug_bounds("manage-inspector-header").unwrap();
    let sidebar = Bounds::from_corners(point(px(0.), center.top()), center.bottom_left());
    for (section, area) in [(Cron, center), (Services, detail), (Cron, detail), (Services, center)] {
        s.store.update(cx, |m, cx| m.set_section(section, cx));
        s.wait(cx, |m| m.section() == section);
        crate::shell::tests::assert_fades_in(area, sidebar, cx);
        assert_static(cx);
    }
    shutdown(&s.root, cx)
}
