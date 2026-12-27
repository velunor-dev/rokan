//! Exercises the mounted dock with the Showcase Docker backend.
use super::*;
use crate::{
    bridge::{draw, poll_until, wait_until},
    shell::{
        Shell,
        tests::{assert_static, open, shutdown},
    },
    shot::ShotPage,
};
use futures::executor::block_on;
use gpui_kit::{TestAppContext, VisualTestContext, test::TestWindowExt};
use rokan_app::backend::mock::MockScenario;

fn setup(page: ShotPage, cx: &mut TestAppContext) -> (Entity<Store>, Entity<Shell>, &mut VisualTestContext) {
    let (root, shell, cx) = open(cx, MockScenario::Showcase);
    cx.update(|w, cx| crate::shot::prepare(page, shell.clone(), w, cx));
    (root, shell, cx)
}
#[gpui_kit::test]
fn container_shot_pages(cx: &mut TestAppContext) {
    use ShotPage::{ContainerImages, ContainerLogs, ContainerRun, ContainerStates, ContainerVolumes};
    let pages = [
        ShotPage::Containers,
        ContainerImages,
        ContainerVolumes,
        ContainerLogs,
        ContainerRun,
        ContainerStates,
    ];
    if crate::shot::check_output(&pages) {
        return;
    }
    for page in pages {
        let (root, shell, cx) = setup(page, cx);
        wait_until(cx, |cx| {
            cx.executor().advance_clock(std::time::Duration::from_millis(20));
            shell.read_with(cx, |sh, cx| {
                let s = sh.store.read(cx);
                let c = s.features.containers.read(cx);
                match page {
                    ContainerStates => c.snapshot.status == ContainerStatus::PermissionDenied,
                    ContainerImages => c.snapshot.tab == Tab::Images && c.rows().len() == 5,
                    ContainerVolumes => c.snapshot.tab == Tab::Volumes && c.rows().len() == 5,
                    ContainerRun => sh.sheet.is_some(),
                    _ => shot::logs_ready(s, cx),
                }
            })
        });
        crate::shot::finish_frames(cx);
        if page == ContainerVolumes {
            let value = cx.debug_bounds("value-ui-container-location").unwrap();
            let panel = cx.debug_bounds("container-details").unwrap();
            let inset = root.read_with(cx, |s, _| px(s.theme().metrics.spacing[2]));
            assert!(!value.is_empty() && value.intersect(&panel) == value, "{value:?} {panel:?}");
            assert!(value.right() <= panel.right() - inset, "{value:?} {panel:?}");
        }
        if page == ContainerImages || page == ShotPage::Containers {
            let id = if page == ContainerImages {
                "container-image-create".into()
            } else {
                t("ui-container-update")
            };
            cx.update(|w, cx| assert_eq!(w.find(id).bounds().size.height, px(root.read(cx).theme().metrics.h24)));
        }
        if page == ContainerRun {
            assert!(cx.debug_bounds("sheet-scrim").is_none());
            assert!(cx.debug_bounds("run-preview").is_some());
            let fields = cx.debug_bounds("run-fields").unwrap();
            let label = cx.debug_bounds("run-restart-label").unwrap();
            assert!(label.bottom() <= fields.bottom(), "{label:?} {fields:?}");
            cx.update(|w, cx| sheets::assert_run_inputs(shell.read(cx).sheet.clone().unwrap(), w, cx));
        }
        if page == ShotPage::Containers {
            for visible in [false, true] {
                cx.update(|w, cx| w.click("ui-container-resources", cx));
                cx.executor().advance_clock(std::time::Duration::from_secs(1));
                draw(cx);
                assert_eq!(cx.debug_bounds("container-meters").is_some(), visible);
            }
        }
        if page == ContainerLogs {
            assert_static(cx);
            for (width, wrapped) in [(800., true), (1800., false)] {
                cx.simulate_resize(gpui_kit::size(px(width), px(900.)));
                draw(cx);
                let search = cx.debug_bounds("container-log-search").unwrap();
                cx.update(|w, cx| {
                    let m = &root.read(cx).theme().metrics;
                    let tab = w.find(("container-console-tabs", 0_usize)).bounds();
                    assert_eq!(search.top() > tab.bottom(), wrapped, "{tab:?} {search:?}");
                    let levels = w.find("levels").bounds();
                    let follow = w.find(t("ui-container-follow")).bounds();
                    assert_eq!(search.size.width, px(m.h40 * 4.));
                    assert!(levels.left() >= search.right() + px(m.spacing[2]));
                    assert!(follow.left() >= levels.right() + px(m.spacing[2] * 2.));
                });
            }
        }
        shutdown(&root, cx)
    }
}
fn ready(cx: &mut TestAppContext) -> (Entity<Store>, Entity<Shell>, Arc<Containers>, &mut VisualTestContext) {
    let (root, shell, cx) = setup(ShotPage::Containers, cx);
    let model = root.read_with(cx, |s, _| s.core().containers());
    wait_until(cx, |cx| root.read_with(cx, |s, cx| s.features.containers.read(cx).snapshot.details.is_some()));
    draw(cx);
    (root, shell, model, cx)
}
#[gpui_kit::test]
fn row_cells_keep_their_measurements(cx: &mut TestAppContext) {
    let (root, _, _, cx) = ready(cx);
    crate::ui::remeasures(cx);
    assert_eq!(crate::ui::remeasures(cx), 0);
    shutdown(&root, cx)
}
#[gpui_kit::test]
fn containers_states_render(cx: &mut TestAppContext) {
    use ContainerStatus::*;
    let (root, _, cx) = open(cx, MockScenario::Showcase);
    for status in [
        Idle,
        Connecting,
        ConnectionFailed,
        Loading,
        Ready,
        Empty,
        PermissionDenied,
        NotInstalled,
        DaemonDown,
    ] {
        root.read_with(cx, |s, _| {
            let state = ContainersSnapshot { status, ..Default::default() };
            let _ = page::state_view(&state, "host", "user", s);
        });
    }
    shutdown(&root, cx)
}
fn click_selection(cx: &mut VisualTestContext) {
    draw(cx);
    let point = cx.debug_bounds("container-selected").unwrap().center();
    cx.simulate_click(point, gpui_kit::Modifiers::none());
}
#[gpui_kit::test]
fn containers_tabs_filters_groups(cx: &mut TestAppContext) {
    let (root, _, m, cx) = ready(cx);
    let group = cx.debug_bounds("container-group-0").unwrap();
    let selected = cx.debug_bounds("container-selected").unwrap();
    let (header, row) = root.read_with(cx, |s, _| (px(s.theme().metrics.h28), px(s.theme().metrics.h32)));
    assert_eq!(group.size.height, header);
    assert_eq!(selected.size.height, row);
    assert_eq!(selected.origin.y, group.bottom());
    cx.update(|w, cx| {
        let m = &root.read(cx).theme().metrics;
        let more = w
            .find_all("more")
            .into_iter()
            .map(|e| e.bounds())
            .find(|b| selected.contains(&b.center()))
            .unwrap();
        assert!(more.right() <= selected.right() - px(m.radius + m.accent_line), "{more:?} {selected:?}");
    });
    for tab in [Tab::Images, Tab::Volumes, Tab::Networks, Tab::Containers] {
        m.set_tab(tab);
        wait_until(cx, |cx| {
            root.read_with(cx, |s, cx| {
                let c = s.features.containers.read(cx);
                c.snapshot.tab == tab && !c.rows().is_empty()
            })
        });
        draw(cx);
        assert_eq!(cx.debug_bounds("container-dangling").is_some(), tab == Tab::Images);
    }
    m.select_row(root.read_with(cx, |s, cx| s.features.containers.read(cx).containers[0].0.clone()));
    let selected = |cx: &mut TestAppContext, index: usize| {
        root.read_with(cx, |s, cx| {
            let c = s.features.containers.read(cx);
            c.snapshot.row_selection.as_ref() == Some(&c.containers[index].0)
        })
    };
    wait_until(cx, |cx| selected(cx, 0));
    click_selection(cx);
    for (key, index) in [("down", 1), ("up", 0)] {
        cx.simulate_keystrokes(key);
        wait_until(cx, |cx| selected(cx, index));
    }
    for (control, index, shown) in [
        ("container-filter", 2usize, false),
        ("container-filter", 0, true),
        ("compose-toggle", 0, false),
        ("compose-toggle", 0, true),
    ] {
        cx.update(|w, cx| w.click((control, index), cx));
        cx.executor().advance_clock(std::time::Duration::from_secs(1));
        draw(cx);
        assert_eq!(cx.debug_bounds("container-selected").is_some(), shown, "{control} {index}");
    }
    m.set_tab(Tab::Images);
    cx.update(|w, _| w.activate_window());
    poll_until(|| {
        draw(cx);
        cx.debug_bounds("container-dangling").is_some()
    });
    crate::shot::finish_frames(cx);
    let mark = cx.debug_bounds("container-dangling").unwrap().center();
    cx.simulate_mouse_move(mark, None, Default::default());
    draw(cx);
    cx.executor().advance_clock(std::time::Duration::from_secs(1));
    draw(cx);
    draw(cx);
    assert!(cx.debug_bounds(format!("tooltip: {}", t("ui-tip-dangling")).leak()).is_some());
    shutdown(&root, cx)
}
#[gpui_kit::test]
fn container_actions_confirm(cx: &mut TestAppContext) {
    let (root, shell, m, cx) = ready(cx);
    let id = root.read_with(cx, |s, cx| {
        s.features
            .containers
            .read(cx)
            .containers
            .iter()
            .find(|r| matches!(&r.1,ResourceRow::Container(v) if v.name=="db-migrate"))
            .unwrap()
            .0
            .clone()
    });
    m.select_row(id.clone());
    wait_until(cx, |cx| {
        root.read_with(cx, |s, cx| s.features.containers.read(cx).snapshot.row_selection.as_ref() == Some(&id))
    });
    click_selection(cx);
    cx.simulate_keystrokes("delete");
    wait_until(cx, |cx| shell.read_with(cx, |s, _| s.sheet.is_some()));
    draw(cx);
    assert!(cx.debug_bounds("container-anonymous").is_some());
    m.answer_request(m.state().pending.unwrap().id, false, false);
    wait_until(cx, |cx| shell.read_with(cx, |s, _| s.sheet.is_none()));
    m.request_prune();
    wait_until(cx, |cx| shell.read_with(cx, |s, _| s.sheet.is_some()));
    assert!(m.state().pending.unwrap().confirmation.size.is_some());
    shutdown(&root, cx)
}
#[gpui_kit::test]
fn run_sheet_preview_and_enter(cx: &mut TestAppContext) {
    let (root, shell, m, cx) = ready(cx);
    let n = root.read_with(cx, |s, _| s.sessions().tabs.len());
    m.present(Some(ContainerSheet::Run), "nginx:latest".into());
    wait_until(cx, |cx| shell.read_with(cx, |s, _| s.sheet.is_some()));
    draw(cx);
    assert!(cx.debug_bounds("run-preview").is_some());
    cx.update(|w, cx| w.click(gpui_kit::SharedString::from(t("ui-container-enter-after")), cx));
    cx.update(|w, cx| w.click("run-submit", cx));
    wait_until(cx, |cx| {
        root.read_with(cx, |s, _| s.boot().page == AppPage::Terminal && s.sessions().tabs.len() > n)
    });
    shutdown(&root, cx)
}
#[gpui_kit::test]
fn pull_sheet_layers(cx: &mut TestAppContext) {
    for (status, f) in [("Downloading", 0.5), ("Pull complete", 1.), ("Extracting", 1.), ("Already exists", 1.)] {
        let layer = PullLayer {
            id: String::new(),
            status: status.into(),
            current: Some(1),
            total: Some(2),
        };
        assert_eq!(display::fraction(&layer), f);
        assert!(!display::layer(&layer).is_empty());
    }
    let (root, shell, m, cx) = ready(cx);
    m.present(Some(ContainerSheet::Pull), "nginx:latest".into());
    wait_until(cx, |cx| shell.read_with(cx, |s, _| s.sheet.is_some()));
    draw(cx);
    cx.update(|w, cx| w.click("container-submit", cx));
    wait_until(cx, |cx| root.read_with(cx, |s, cx| s.features.containers.read(cx).pull.layers.len() == 6));
    draw(cx);
    m.cancel_pull();
    wait_until(cx, |cx| root.read_with(cx, |s, cx| !s.features.containers.read(cx).pull.running));
    m.present(None, String::new());
    wait_until(cx, |cx| shell.read_with(cx, |s, _| s.sheet.is_none()));
    m.present(Some(ContainerSheet::Pull), "-x".into());
    wait_until(cx, |cx| shell.read_with(cx, |s, _| s.sheet.is_some()));
    m.pull("-x".into());
    wait_until(cx, |cx| root.read_with(cx, |s, cx| s.features.containers.read(cx).pull.failure.is_some()));
    draw(cx);
    assert!(cx.debug_bounds("field-error").is_some());
    shutdown(&root, cx)
}
#[gpui_kit::test]
fn pull_sheet_starts_stops_and_closes_from_the_keyboard(cx: &mut TestAppContext) {
    let (root, shell, m, cx) = ready(cx);
    m.present(Some(ContainerSheet::Pull), "nginx:latest".into());
    wait_until(cx, |cx| shell.read_with(cx, |s, _| s.sheet.is_some()));
    crate::shot::finish_frames(cx);
    cx.update(|w, _| {
        use gpui_kit::test::TestQueryExt;
        assert_eq!(w.find_by_label(&rokan_app::i18n::t("ui-container-image")).focused(), Some(true))
    });
    cx.simulate_keystrokes("enter");
    wait_until(cx, |cx| root.read_with(cx, |s, cx| s.features.containers.read(cx).pull.running));
    crate::shot::finish_frames(cx);
    crate::shot::tab_to("container-submit", cx);
    crate::shot::press("enter", cx);
    wait_until(cx, |cx| root.read_with(cx, |s, cx| !s.features.containers.read(cx).pull.running));
    cx.simulate_keystrokes("escape");
    crate::shot::finish_frames(cx);
    assert_eq!(m.state().sheet, None);
    shutdown(&root, cx)
}
#[gpui_kit::test]
fn logs_poll_only_while_visible(cx: &mut TestAppContext) {
    let (root, shell, m, cx) = ready(cx);
    let store = root.read_with(cx, |s, _| s.features.containers.clone());
    wait_until(cx, |cx| {
        cx.executor().advance_clock(std::time::Duration::from_millis(110));
        store.read_with(cx, |s, _| !s.logs.lines.is_empty())
    });
    store.update(cx, |s, cx| {
        s.visibility(false, cx);
        assert!(!s.polling());
        s.visibility(true, cx);
        assert!(s.polling())
    });
    m.set_console(ContainerConsole::Mounts);
    wait_until(cx, |cx| store.read_with(cx, |s, _| !s.polling()));
    shell.update_in(cx, |s, w, cx| s.show(Some(AppPage::Settings), w, cx));
    wait_until(cx, |_| m.state().status == ContainerStatus::Idle);
    shutdown(&root, cx)
}
#[gpui_kit::test]
fn env_reveal_cleared_on_hide_and_lock(cx: &mut TestAppContext) {
    let (root, _, m, cx) = ready(cx);
    let (core, store) = root.read_with(cx, |s, _| (s.core().clone(), s.features.containers.clone()));
    block_on(core.set_password(None, "temporary-password".into())).unwrap();
    m.set_console(ContainerConsole::Environment);
    wait_until(cx, |cx| store.read_with(cx, |s, _| s.snapshot.console == ContainerConsole::Environment));
    store.update(cx, |s, cx| {
        s.toggle("NODE_ENV", cx);
        assert!(!s.revealed.is_empty());
        s.visibility(false, cx);
        assert!(s.revealed.is_empty());
        s.visibility(true, cx);
        s.toggle("NODE_ENV", cx);
        assert!(!s.revealed.is_empty());
    });
    block_on(core.lock());
    wait_until(cx, |cx| store.read_with(cx, |s, _| s.revealed.is_empty()));
    shutdown(&root, cx)
}
#[gpui_kit::test]
fn inspector_section_and_search_show(cx: &mut TestAppContext) {
    let (root, shell, m, cx) = ready(cx);
    let id = m.state().selected.unwrap();
    shell.update_in(cx, |s, w, cx| s.show(Some(AppPage::Overview), w, cx));
    wait_until(cx, |_| m.state().status == ContainerStatus::Idle);
    cx.dispatch_action(crate::shortcuts::ShowContainer {
        connection: shot::HOST.into(),
        id: id.clone(),
    });
    wait_until(cx, |cx| {
        shell.read_with(cx, |s, _| s.page() == AppPage::Containers) && m.state().selected.as_ref() == Some(&id)
    });
    shutdown(&root, cx)
}
#[test]
fn log_time_needs_a_complete_stamp() {
    assert_eq!(display::log_time("14:05:03  "), Some("14:05:03"));
    assert_eq!(display::log_time("14:05:03"), None);
}
#[gpui_kit::test]
fn containers_close_on_lock(cx: &mut TestAppContext) {
    let (root, shell, m, cx) = ready(cx);
    let core = root.read_with(cx, |s, _| s.core().clone());
    block_on(core.set_password(None, "temporary-password".into())).unwrap();
    m.present(Some(ContainerSheet::Run), "nginx".into());
    wait_until(cx, |cx| shell.read_with(cx, |s, _| s.sheet.is_some()));
    let inputs = cx.update(|w, cx| {
        let sheet = shell.read(cx).sheet.clone().unwrap();
        sheets::run_buffers(sheet, w, cx)
    });
    crate::bridge::lock_hidden(&root, cx);
    for input in inputs {
        assert!(cx.read(|cx| ui::input_value(&input, cx).is_empty()));
    }
    assert!(shell.read_with(cx, |s, _| s.sheet.is_none()));
    shutdown(&root, cx)
}
#[gpui_kit::test]
fn another_tab_fades_in(cx: &mut TestAppContext) {
    use crate::shell::tests::{assert_fades_in, ink};
    use gpui_kit::{Bounds, point};
    let (root, _, m, cx) = ready(cx);
    cx.update(|w, _| w.activate_window());
    crate::shot::finish_frames(cx);
    let center = cx.debug_bounds("dock-center").unwrap();
    let below = |area: Bounds<gpui_kit::Pixels>, by: f32| Bounds::from_corners(area.origin + point(px(0.), px(by)), area.bottom_right());
    let sidebar = Bounds::from_corners(point(px(0.), center.top()), center.bottom_left());
    let console = Bounds::from_corners(center.bottom_left(), point(center.right(), px(870.)));
    let store = root.read_with(cx, |s, _| s.features.containers.clone());
    for tab in [ContainerConsole::Mounts, ContainerConsole::Logs] {
        crate::shot::finish_frames(cx);
        m.set_console(tab);
        wait_until(cx, |cx| store.read_with(cx, |s, _| s.snapshot.console == tab));
    }
    draw(cx);
    let faint = ink(below(console, 80.), cx);
    crate::shot::finish_frames(cx);
    assert!(faint < ink(below(console, 80.), cx));
    for (i, tab) in [Tab::Images, Tab::Containers, Tab::Images].into_iter().enumerate() {
        m.set_tab(tab);
        let loaded = |c: &ContainersStore| c.snapshot.tab == tab && (i == 0 || !c.rows().is_empty() && !c.snapshot.loading_resources);
        wait_until(cx, |cx| store.read_with(cx, |c, _| loaded(c)));
        if i > 0 {
            assert_fades_in(below(center, 44.), sidebar, cx);
        }
        wait_until(cx, |cx| store.read_with(cx, |c, _| !c.rows().is_empty() && !c.snapshot.loading_resources));
        crate::shot::finish_frames(cx);
    }
    shutdown(&root, cx)
}
#[gpui_kit::test]
fn the_header_opens_the_columns(cx: &mut TestAppContext) {
    let (root, _, m, cx) = ready(cx);
    cx.update(|w, _| w.activate_window());
    crate::shot::finish_frames(cx);
    let group = cx.debug_bounds("container-group-0").unwrap();
    let at = gpui_kit::point(group.center().x, group.top() - px(14.));
    for tab in page::TABS {
        m.set_tab(tab);
        wait_until(cx, |cx| {
            root.read_with(cx, |s, cx| {
                let c = s.features.containers.read(cx);
                c.snapshot.tab == tab && !c.rows().is_empty()
            })
        });
        crate::shot::finish_frames(cx);
        crate::ui::assert_column_menu(at, cx);
    }
    assert!(cx.update(|w, _| w.try_find("columns").is_none()));
    for _ in 0..60 {
        if cx.update(|w, _| w.find("container-header").focused()) == Some(true) {
            break;
        }
        crate::shot::press("tab", cx);
    }
    let shown = |cx: &mut VisualTestContext| {
        use gpui_kit::test::TestQueryExt as _;
        let reset = rokan_app::i18n::t("ui-columns-reset");
        cx.update(|w, _| w.try_find_by_label(&reset).map(|e| e.bounds()))
    };
    let header = cx.update(|w, _| w.find("container-header").bounds());
    crate::shot::press("shift-f10", cx);
    assert!(shown(cx).unwrap().top() > header.bottom());
    crate::shot::press("escape", cx);
    assert_eq!(shown(cx), None);
    assert_eq!(cx.update(|w, _| w.find("container-header").focused()), Some(true));
    shutdown(&root, cx)
}
