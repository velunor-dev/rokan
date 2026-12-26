use super::*;
use crate::{
    bridge::{draw, poll_until, wait_until},
    shell::{
        Shell,
        tests::{assert_static, click, live, open, shutdown},
    },
    shot::finish_frames,
};
use futures::executor::block_on;
use gpui_kit::{
    SharedString, TestAppContext, VisualTestContext, point, px, size,
    test::{TestQueryExt as _, TestWindowExt as _},
};
use rokan_app::{
    app::App as Core,
    backend::mock::{MockAgentMode, MockRouteScene, MockScenario, PluginScene},
    forwards::ForwardKindView,
    manage::{ManageSection, ManageStatus},
    sessions::SessionStatus,
};

struct Scene {
    root: Entity<Store>,
    shell: Entity<Shell>,
    core: Arc<Core>,
    route: Arc<RouteTest>,
}

impl Scene {
    fn new(cx: &mut TestAppContext, scene: MockRouteScene) -> (Self, &mut VisualTestContext) {
        let (root, shell, cx) = open(cx, MockScenario::Management);
        cx.update(|w, _| w.activate_window());
        let core = root.read_with(cx, |s, _| s.core().clone());
        core.mock_routes(scene);
        let route = core.route();
        (Self { root, shell, core, route }, cx)
    }

    fn id(&self, name: &str) -> String {
        let rows = self.core.hosts().rows(0, 100).rows;
        rows.into_iter().find(|row| row.name == name).unwrap().id
    }

    fn connect(&self, name: &str, agent: MockAgentMode, cx: &mut VisualTestContext) -> String {
        let id = self.id(name);
        assert!(self.core.mock_agent(id.clone(), agent));
        let session = self.core.sessions().connect(id.clone());
        wait_until(cx, |_| {
            self.core.monitor().agent(id.clone()).is_some() && self.status(&session) == Some(SessionStatus::Connected)
        });
        session
    }

    fn status(&self, session: &str) -> Option<SessionStatus> {
        let sessions = self.core.sessions().state().sessions;
        sessions.into_iter().find(|s| s.id == session).map(|s| s.status)
    }

    fn open(&self, entry: RouteEntry, cx: &mut VisualTestContext) {
        cx.update(|w, cx| super::open(&OpenRoute { entry }, w, cx));
        finish_frames(cx);
        assert!(self.dialog(cx).is_some())
    }

    fn open_host(&self, name: &str, cx: &mut VisualTestContext) {
        self.open(RouteEntry::Host { connection: self.id(name) }, cx)
    }

    fn dialog(&self, cx: &mut TestAppContext) -> Option<Entity<Dialog>> {
        self.shell.read_with(cx, |s, _| s.sheet.clone()?.downcast::<Dialog>().ok())
    }

    fn shown(&self) -> RouteSnapshot {
        self.route.snapshot().unwrap()
    }

    fn until(&self, cx: &mut VisualTestContext, ready: impl Fn(&RouteSnapshot) -> bool) {
        wait_until(cx, |cx| self.dialog(cx).unwrap().read_with(cx, |d, _| ready(&d.shown)));
        finish_frames(cx)
    }

    fn close(&self, cx: &mut VisualTestContext) {
        click(cx, "route-done");
        finish_frames(cx);
        assert!(self.dialog(cx).is_none())
    }
}

fn label(key: &str) -> SharedString {
    t(key).into()
}

fn address(text: &str) -> RoutePlace {
    RoutePlace::Address { text: text.into() }
}

fn place(connection: &str) -> RoutePlace {
    RoutePlace::Host { connection: connection.into() }
}

fn exists(id: impl Into<gpui_kit::ElementId>, cx: &mut VisualTestContext) -> bool {
    let id = id.into();
    cx.update(|w, _| w.try_find(id).is_some())
}

fn appears(cx: &mut VisualTestContext, shown: impl Fn(&mut VisualTestContext) -> bool) {
    poll_until(|| {
        draw(cx);
        shown(cx)
    })
}

fn focused(id: impl Into<gpui_kit::ElementId>, cx: &mut VisualTestContext) -> Option<bool> {
    let id = id.into();
    cx.update(|w, _| w.find(id).focused())
}

#[gpui_kit::test]
fn the_host_menus_open_the_test_of_the_host(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockRouteScene::Home);
    let (web, api) = (s.id("prod-web-01"), s.id("test-api-01"));
    let actions = s.root.read_with(cx, |s, _| s.overview.clone());
    let menu = |ids: Vec<String>, cx: &mut VisualTestContext| {
        actions.update(cx, |a, cx| a.menu(ids, point(px(200.), px(100.)), cx));
        finish_frames(cx);
    };
    menu(vec![web.clone()], cx);
    click(cx, "ui-route-open");
    finish_frames(cx);
    assert!(s.dialog(cx).is_some());
    assert_eq!((s.shown().start, s.shown().end), (RoutePlace::Local, place(&web)));
    s.close(cx);
    menu(vec![web, api.clone()], cx);
    assert!(exists("ui-host-action-delete", cx));
    assert!(!exists("ui-route-open", cx), "two hosts have no test");
    actions.update(cx, |a, cx| a.close_menu(cx));
    s.core.hosts().select_host(Some(api.clone()));
    wait_until(cx, |cx| {
        s.root.read_with(cx, |s, _| s.hosts().selected.as_ref().is_some_and(|row| row.id == api))
    });
    finish_frames(cx);
    click(cx, "detail-more");
    finish_frames(cx);
    click(cx, "host-detail-route");
    finish_frames(cx);
    assert!(s.dialog(cx).is_some());
    assert_eq!(s.shown().end, place(&api));
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn a_forward_with_a_target_opens_the_test_and_a_dynamic_one_has_no_entry(cx: &mut TestAppContext) {
    let (root, shell, cx) = live(cx);
    cx.update(|w, _| w.activate_window());
    let core = root.read_with(cx, |s, _| s.core().clone());
    shell.update_in(cx, |s, w, cx| s.show(Some(rokan_app::app::AppPage::Forwards), w, cx));
    let model = core.forwards();
    let rows = model.state().rows;
    let find = |dynamic: bool| rows.iter().position(|row| (row.kind == ForwardKindView::Dynamic) == dynamic).unwrap();
    for (i, dynamic) in [(find(true), true), (find(false), false)] {
        let bounds = format!("forward-row-{i}");
        let bounds: &'static str = bounds.leak();
        appears(cx, |cx| cx.debug_bounds(bounds).is_some());
        let id = SharedString::from(rows[i].id.clone());
        cx.update(|w, cx| w.within(id).right_click("forward-row", cx));
        finish_frames(cx);
        assert!(exists("forward-action-stop", cx) || exists("forward-action-start", cx));
        assert_eq!(exists("forward-action-route", cx), !dynamic);
        if dynamic {
            cx.simulate_keystrokes("escape");
            finish_frames(cx);
            continue;
        }
        click(cx, "forward-action-route");
        finish_frames(cx);
        assert!(shell.read_with(cx, |s, _| s.sheet.clone().unwrap().downcast::<Dialog>().is_ok()));
        let (row, shown) = (&rows[i], core.route().snapshot().unwrap());
        assert_eq!(shown.end, address(&row.target_host));
        assert_eq!((shown.tcp, shown.port), (true, row.target_port.to_string()));
    }
    shutdown(&root, cx)
}

#[gpui_kit::test]
fn the_banner_offers_the_test_only_for_a_cut_ssh_session(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockRouteScene::Home);
    s.core.mock_fail_next("open_local_terminal".into());
    let local = s.core.sessions().open_local();
    let button = |session: &str| SharedString::from(format!("ui-route-title-{session}"));
    let banner = |session: &str| SharedString::from(format!("ui-session-retry-{session}"));
    appears(cx, |cx| exists(banner(&local), cx));
    assert!(!exists(button(&local), cx), "a local terminal has no host");
    let session = s.connect("prod-web-01", MockAgentMode::Running, cx);
    s.core.sessions().focus(session.clone());
    draw(cx);
    assert!(!exists(button(&session), cx), "the session is connected");
    assert!(s.core.mock_disconnect(session.clone()));
    appears(cx, |cx| exists(button(&session), cx));
    click(cx, button(&session));
    finish_frames(cx);
    assert!(s.dialog(cx).is_some());
    let shown = s.shown();
    assert_eq!((shown.start, shown.end), (RoutePlace::Local, place(&s.id("prod-web-01"))));
    assert_eq!((shown.tcp, shown.port.as_str()), (true, "22"));
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn closing_ends_the_test_before_the_exit_and_leaves_the_next_one_alone(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockRouteScene::Home);
    for close in ["escape", "enter", "route-done", &label("ui-close")] {
        s.open_host("prod-web-01", cx);
        assert!(s.route.snapshot().is_some());
        match close {
            "escape" | "enter" => cx.simulate_keystrokes(close),
            button => cx.update(|w, cx| w.click(SharedString::from(button.to_owned()), cx)),
        }
        assert!(s.route.snapshot().is_none(), "{close}");
        assert!(s.dialog(cx).is_some(), "{close} plays the exit");
        s.route.open(RouteEntry::Host {
            connection: s.id("test-api-01"),
        });
        finish_frames(cx);
        assert!(s.dialog(cx).is_none(), "{close}");
        assert_eq!(s.shown().end, place(&s.id("test-api-01")), "{close}");
    }
    s.open_host("prod-web-01", cx);
    click(cx, label("ui-route-end"));
    finish_frames(cx);
    cx.update(crate::shell::hide);
    cx.run_until_parked();
    assert!(
        s.route.snapshot().is_none(),
        "a hidden window tests nothing, and draws nothing that lets go of an open menu"
    );
    draw(cx);
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn a_lock_takes_the_dialog_and_the_test(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockRouteScene::Home);
    block_on(s.core.set_password(None, "temporary-password".into())).unwrap();
    s.open_host("prod-web-01", cx);
    block_on(s.core.lock());
    assert!(s.route.snapshot().is_none());
    wait_until(cx, |cx| s.dialog(cx).is_none());
    cx.update(|w, cx| {
        let connection = s.id("prod-web-01");
        super::open(
            &OpenRoute {
                entry: RouteEntry::Host { connection },
            },
            w,
            cx,
        )
    });
    draw(cx);
    assert!(s.dialog(cx).is_none(), "nothing opens while locked");
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn a_typed_address_counts_on_return_and_on_leaving_the_field(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockRouteScene::Home);
    s.open_host("prod-web-01", cx);
    let end = label("ui-route-end");
    let host = s.shown().end;
    for (text, key, entered) in [
        ("198.51.100.1", "escape", host.clone()),
        ("", "enter", host),
        ("db.example.com", "enter", address("db.example.com")),
        (" 192.0.2.7 ", "tab", address("192.0.2.7")),
    ] {
        let before = s.shown().end;
        click(cx, end.clone());
        finish_frames(cx);
        click(cx, "route-type-address");
        finish_frames(cx);
        assert!(!exists(end.clone(), cx), "the field takes the place of the menu");
        if text.is_empty() {
            cx.simulate_keystrokes("backspace")
        } else {
            cx.update(|w, cx| w.input(text, cx))
        }
        draw(cx);
        assert_eq!(s.shown().end, before, "{text} is not entered yet");
        cx.simulate_keystrokes(key);
        finish_frames(cx);
        assert_eq!(s.shown().end, entered, "{text} {key}");
        assert!(s.dialog(cx).is_some(), "{key} does not close the dialog");
        assert_eq!(focused(end.clone(), cx), Some(key != "tab"), "{key}");
    }
    assert!(!s.shown().can_swap);
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn the_port_counts_on_return_and_a_wrong_one_is_named(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockRouteScene::Home);
    s.open_host("prod-web-01", cx);
    click(cx, ("route-method", 1usize));
    s.until(cx, |shown| shown.tcp);
    let port = s.dialog(cx).unwrap().read_with(cx, |d, _| d.port.clone());
    cx.simulate_accessibility_activation();
    let wrong = t("editor-port-invalid");
    for (text, key, valid) in [("99999", "enter", false), ("443", "tab", true), ("0", "tab", false)] {
        cx.update(|w, cx| {
            port.update(cx, |input, cx| {
                input.focus(w, cx);
                input.select_all(w, cx)
            });
            w.input(text, cx)
        });
        draw(cx);
        assert_ne!(s.shown().port, text);
        cx.simulate_keystrokes(key);
        s.until(cx, |shown| shown.port == text);
        assert_eq!(s.shown().port_valid, valid);
        let hint = s.dialog(cx).unwrap().read_with(cx, |d, _| d.shown.hint.as_ref().map(|hint| hint.text.clone()));
        assert_eq!(hint.as_ref() == Some(&wrong), !valid, "{text}");
        if !valid {
            assert!(cx.debug_bounds("route-hint").is_some());
            cx.update(|w, _| assert_eq!(ui::aria(w, &wrong)["label"], wrong))
        }
    }
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn the_keyboard_picks_a_direction_and_walks_the_hops(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockRouteScene::Home);
    s.connect("prod-web-01", MockAgentMode::Running, cx);
    s.open_host("prod-web-01", cx);
    s.until(cx, |shown| shown.cards.iter().all(|card| !card.value.is_empty()));
    let last = s.shown().rows.len() - 1;
    cx.update(|w, cx| w.click(("route-hop", 0usize), cx));
    cx.simulate_keystrokes("down down");
    draw(cx);
    assert_eq!(focused(("route-hop", 2usize), cx), Some(true));
    cx.simulate_keystrokes("shift-tab");
    draw(cx);
    assert_eq!(focused(("route-side", 0usize), cx), Some(true), "the rows are one stop");
    cx.simulate_keystrokes("right");
    cx.update(|w, cx| w.press("space", cx));
    s.until(cx, |shown| shown.selected == RouteSide::Back);
    assert_eq!(cx.update(|w, _| w.find(("route-side", 1usize)).selected()), Some(true));
    assert_ne!(s.shown().rows.len() - 1, last);
    let shown = s.shown();
    let row = shown.rows.last().unwrap();
    assert!(row.end && row.loss_warning);
    let name = [&row.hop, &row.address, &row.network, &row.loss, &row.average].map(String::as_str).join(", ");
    cx.update(|w, _| assert_eq!(w.find_by_label(&name).bounds(), w.find(("route-hop", shown.rows.len() - 1)).bounds()));
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn a_click_picks_the_hop_and_a_new_round_begins_at_the_first(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockRouteScene::Home);
    cx.simulate_resize(size(px(960.), px(600.)));
    s.connect("prod-web-01", MockAgentMode::Running, cx);
    s.open_host("prod-web-01", cx);
    type Change = (&'static str, fn(&Scene, &mut VisualTestContext), fn(&RouteSnapshot) -> bool);
    let changes: [Change; 6] = [
        ("side", |s, _| s.route.select(RouteSide::Back), |shown| shown.selected == RouteSide::Back),
        ("side again", |s, _| s.route.select(RouteSide::Out), |shown| shown.selected == RouteSide::Out),
        ("places", |s, _| s.route.swap(), |shown| shown.end == RoutePlace::Local),
        ("end", |s, _| s.route.set_end(address("192.0.2.7")), |shown| shown.end == address("192.0.2.7")),
        ("method", |s, _| s.route.set_tcp(true), |shown| shown.tcp),
        (
            "round",
            |s, cx| {
                if s.shown().running {
                    click(cx, "route-run");
                    s.until(cx, |shown| !shown.running)
                }
                click(cx, "route-run")
            },
            |shown| shown.running,
        ),
    ];
    for (name, change, changed) in changes {
        s.until(cx, |shown| shown.rows.len() > 6);
        let table = cx.debug_bounds("route-table").unwrap();
        click(cx, ("route-hop", 3usize));
        for next in 4..7usize {
            cx.simulate_keystrokes("down");
            finish_frames(cx);
            assert_eq!(focused(("route-hop", next), cx), Some(true), "{name}");
            let row = cx.update(|w, _| w.find(("route-hop", next)).bounds());
            assert!(row.top() >= table.top() && row.bottom() <= table.bottom(), "{name} {next} {row:?}");
        }
        let dialog = s.dialog(cx).unwrap();
        let place = |cx: &mut VisualTestContext| dialog.read_with(cx, |d, _| (d.row, d.scroll.offset().y));
        assert!(place(cx).1 < px(0.), "{name}");
        change(&s, cx);
        s.until(cx, changed);
        assert_eq!(place(cx), (0, px(0.)), "{name}");
    }
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn the_size_follows_the_scale_and_all_of_it_stays_reachable(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockRouteScene::Home);
    s.open_host("prod-web-01", cx);
    s.until(cx, |shown| !shown.rows.is_empty());
    let head = cx.update(|w, _| w.find(("route-hop", 0usize)).bounds().top()) - cx.debug_bounds("route-table").unwrap().top();
    assert_eq!(head, px(29.), "the titles stay on one line");
    let size_of = |cx: &mut VisualTestContext| cx.debug_bounds("form-dialog").unwrap().size;
    block_on(s.core.settings().set_density(rokan_app::theme::Density::Standard)).unwrap();
    wait_until(cx, |cx| s.root.read_with(cx, |r, _| r.theme().metrics.h44 == 48.));
    finish_frames(cx);
    assert_eq!(size_of(cx), size(px(880.), px(720.)));
    for density in [rokan_app::theme::Density::Standard, rokan_app::theme::Density::Compact] {
        block_on(s.core.settings().set_density(density)).unwrap();
        block_on(s.core.settings().set_ui_scale(150)).unwrap();
        wait_until(cx, |cx| {
            s.root.read_with(cx, |r, _| r.settings().density == density && r.theme().metrics.scale == 1.5)
        });
        cx.simulate_resize(size(px(960.), px(600.)));
        finish_frames(cx);
        assert_eq!(size_of(cx).width, px(1320.));
        let window = gpui_kit::Bounds::new(Default::default(), size(px(960.), px(600.)));
        let inside = |id: SharedString, cx: &mut VisualTestContext| {
            let bounds = cx.update(|w, _| w.find(id).bounds());
            window.intersect(&bounds) == bounds
        };
        let at = point(px(100.), px(80.));
        crate::bridge::scroll(cx, at, 2000., 0.);
        crate::bridge::scroll(cx, at, 0., 2000.);
        assert!(inside(label("ui-route-start"), cx) && !inside("route-done".into(), cx));
        crate::bridge::scroll(cx, at, -2000., 0.);
        crate::bridge::scroll(cx, at, 0., -2000.);
        assert!(inside("route-done".into(), cx) && !inside(label("ui-route-start"), cx));
        let [table, networks] = [cx.debug_bounds("route-table"), cx.debug_bounds("route-networks-line")].map(Option::unwrap);
        assert!(table.size.height > px(150.) && table.bottom() < networks.top(), "{table:?} {networks:?}");
    }
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn a_closed_menu_of_places_copies_no_host(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockRouteScene::Home);
    s.open_host("prod-web-01", cx);
    s.dialog(cx).unwrap().update(cx, |d, cx| {
        let theme = s.root.read(cx).theme();
        let menus = [true, false].map(|start| d.place(start, theme, cx));
        assert_eq!(Rc::strong_count(&d.shown), 1 + menus.len(), "each holds the snapshot for the time it opens");
    });
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn names_say_what_is_offline_and_which_direction_a_button_acts_on(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockRouteScene::Home);
    s.open_host("prod-web-01", cx);
    click(cx, label("ui-route-end"));
    finish_frames(cx);
    let offline = s.root.read_with(cx, |s, _| s.theme().status_names[ui::Status::Offline as usize].to_string());
    cx.update(|w, _| assert_eq!(w.find_all_by_label(&format!("test-api-01, {offline}")).len(), 1));
    cx.simulate_keystrokes("escape");
    s.route.stop();
    s.until(cx, |shown| !shown.running);
    s.dialog(cx).unwrap().update(cx, |d, cx| {
        let mut shown = (*d.shown).clone();
        for card in &mut shown.cards {
            card.action = Some(RouteAction::Retry)
        }
        shown.networks.text.clear();
        d.shown = shown.into();
        cx.notify()
    });
    finish_frames(cx);
    for side in ["route-out", "route-back"] {
        cx.update(|w, _| assert_eq!(w.find_all_by_label(&format!("{}, {}", t("ui-retry"), t(side))).len(), 1, "{side}"));
    }
    assert!(cx.debug_bounds("route-networks-line").is_some(), "the line keeps its place");
    assert!(!exists("route-credit", cx), "no button without a name");
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn nothing_is_drawn_again_once_the_test_rests(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockRouteScene::Home);
    s.open_host("prod-web-01", cx);
    click(cx, "route-run");
    s.until(cx, |shown| !shown.running);
    assert_static(cx);
    let dialog = s.dialog(cx).unwrap();
    let drawn = Rc::new(std::cell::Cell::new(0));
    let count = drawn.clone();
    let _watch = cx.update(|_, cx| cx.observe(&dialog, move |_, _| count.set(count.get() + 1)));
    let pulse = s.root.read_with(cx, |s, _| s.pulse(ModelId::Route).clone());
    pulse.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    assert_eq!(drawn.get(), 0, "a signal without news");
    click(cx, "route-run");
    s.until(cx, |shown| shown.running);
    assert!(drawn.get() > 0);
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn the_hint_about_a_silent_end_offers_tcp(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockRouteScene::Silent);
    s.open_host("prod-web-01", cx);
    s.until(cx, |shown| shown.hint.is_some());
    assert!(cx.debug_bounds("route-hint").is_some());
    click(cx, "route-hint-action");
    s.until(cx, |shown| shown.tcp);
    assert_eq!(s.shown().port, "22");
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn a_missing_agent_is_installed_from_the_dialog_and_the_test_begins(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockRouteScene::Servers);
    let from = |connection: String| RouteEntry::Firewall {
        connection,
        address: "192.0.2.17".into(),
        port: 443,
        tcp: true,
    };
    s.connect("nas-home", MockAgentMode::AbsentFails, cx);
    s.open(from(s.id("nas-home")), cx);
    s.until(cx, |shown| shown.missing.as_ref().is_some_and(|missing| missing.action.is_some()));
    assert!(cx.debug_bounds("route-missing").is_some());
    assert!(!exists("route-copy", cx) && cx.debug_bounds("route-failure").is_none());
    for (port, wrong) in [("0", true), ("443", false)] {
        s.route.set_port(port.into());
        s.until(cx, |shown| shown.port == port);
        assert_eq!(cx.debug_bounds("route-hint").is_some(), wrong, "{port}");
    }
    click(cx, "route-missing-action");
    appears(cx, |cx| cx.debug_bounds("route-failure").is_some());
    assert!(s.core.mock_agent(s.id("nas-home"), MockAgentMode::Absent));
    s.core
        .monitor()
        .retry_for(rokan_app::monitor::MonitorSlot::Dock, "agent".into(), s.id("nas-home"));
    assert!(s.core.mock_hold("agent_install".into()));
    click(cx, "route-missing-action");
    s.until(cx, |shown| shown.missing.as_ref().is_some_and(|missing| missing.installing));
    assert!(cx.debug_bounds("route-installing").is_some() && !exists("route-missing-action", cx));
    assert!(s.core.mock_release("agent_install".into()));
    s.until(cx, |shown| shown.missing.is_none() && !shown.rows.is_empty());
    assert!(exists("route-copy", cx) && cx.debug_bounds("route-failure").is_none());
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn a_refused_update_shows_on_the_card_of_its_side_in_its_own_dialog(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockRouteScene::Refused);
    let web = s.id("prod-web-01");
    for name in ["prod-web-01", "test-api-01"] {
        s.connect(name, MockAgentMode::Running, cx);
    }
    assert!(s.core.mock_plugins(web.clone(), PluginScene::Running));
    let manage = s.core.manage();
    manage.watch(web.clone());
    wait_until(cx, |_| manage.state().status == ManageStatus::Available);
    manage.select_section(ManageSection::Plugins);
    block_on(manage.refresh(false).wait());
    let spoken = |cx: &mut VisualTestContext| [0usize, 1].map(|i| cx.update(|w, _| w.find(("route-side", i)).label().unwrap().to_owned()));
    for _ in 0..2 {
        s.open(RouteEntry::Host { connection: web.clone() }, cx);
        s.route.set_start(place(&s.id("test-api-01")));
        s.until(cx, |shown| {
            shown.cards.len() == 2 && shown.cards.iter().all(|card| card.action == Some(RouteAction::UpdateAgent))
        });
        let before = spoken(cx);
        assert!(before.iter().all(|label| !label.contains("PostgreSQL")), "a new dialog: {before:?}");
        cx.update(|w, cx| w.within(("route-card", 1usize)).click("action", cx));
        s.until(cx, |shown| shown.cards[1].failure.is_some());
        let [out, back] = spoken(cx);
        assert_eq!(out, before[0]);
        assert!(back.contains(s.shown().cards[1].failure.as_ref().unwrap()), "{back}");
        s.close(cx);
    }
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn restart_and_copy_are_disabled_where_they_would_do_nothing(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockRouteScene::Home);
    s.open_host("prod-web-01", cx);
    let web = s.shown().end;
    let enabled = |cx: &mut VisualTestContext| ["route-run", "route-copy"].map(|id| cx.update(|w, _| w.find(id).disabled() != Some(true)));
    for (what, end, tcp, port) in [("equal ends", RoutePlace::Local, false, "22"), ("a wrong port", web.clone(), true, "0")] {
        s.route.set_end(web.clone());
        s.route.set_tcp(false);
        s.until(cx, |shown| shown.running && !shown.rows.is_empty());
        assert_eq!(enabled(cx), [true; 2], "stop and copy");
        s.route.stop();
        s.until(cx, |shown| !shown.running);
        assert_eq!(enabled(cx), [true; 2], "restart and copy");
        s.route.set_end(end.clone());
        s.route.set_port(port.into());
        s.route.set_tcp(tcp);
        s.until(cx, |shown| shown.end == end && shown.tcp == tcp);
        assert_eq!(enabled(cx), [false; 2], "{what}");
    }
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn the_text_is_copied_and_the_source_of_the_names_is_linked(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockRouteScene::Home);
    s.open_host("prod-web-01", cx);
    s.until(cx, |shown| !shown.rows.is_empty() && !shown.networks.text.is_empty());
    click(cx, "route-copy");
    let copied = cx.update(|_, cx| cx.read_from_clipboard()).and_then(|item| item.text()).unwrap();
    assert!(copied.contains("203.0.113.24") && copied.contains("prod-web-01"));
    assert_eq!(s.shown().networks.state, NetworksState::Ready);
    click(cx, "route-credit");
    assert_eq!(cx.opened_url().as_deref(), Some("https://db-ip.com/"));
    shutdown(&s.root, cx)
}
