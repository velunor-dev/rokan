use super::{
    lines::{between, distance},
    view::{Graph, Spot},
    *,
};
use crate::{
    bridge::{draw, poll_until, scroll},
    shell::{
        Shell,
        tests::{assert_static, click, open, shutdown},
    },
    shot::{finish_frames, press, settles},
    ui::right_press,
};
use futures::executor::block_on;
use gpui_kit::{
    Bounds, ElementId, Modifiers, MouseButton, TestAppContext, VisualTestContext, WindowVisibility,
    test::{TestQueryExt as _, TestWindowExt as _},
};
use rokan_app::{
    app::{App as Core, AppPage},
    backend::mock::{MockScenario, MockTunnelScene},
    editor::EditorField,
    manage::ManageSection,
};

struct Scene {
    root: Entity<Store>,
    shell: Entity<Shell>,
    core: Arc<Core>,
    tunnels: Arc<Tunnels>,
}

impl Scene {
    fn new(cx: &mut TestAppContext, scene: MockTunnelScene) -> (Self, &mut VisualTestContext) {
        Self::with(cx, scene, &["prod-web-01", "prod-web-02", "prod-db-01", "test-api-01", "nas-home"])
    }

    fn with<'a>(cx: &'a mut TestAppContext, scene: MockTunnelScene, hosts: &[&str]) -> (Self, &'a mut VisualTestContext) {
        let (root, shell, cx) = open(cx, MockScenario::Overview);
        cx.update(|w, _| w.activate_window());
        let core = root.read_with(cx, |s, _| s.core().clone());
        assert!(block_on(core.mock_tunnels(scene)));
        let many = scene == MockTunnelScene::TopologyMany;
        for host in core.hosts().rows(0, 100).rows {
            if many || hosts.contains(&&*host.name) {
                core.sessions().connect(host.id);
            }
        }
        let tunnels = core.tunnels();
        let s = Self { root, shell, core, tunnels };
        cx.simulate_resize(size(px(1600.), px(900.)));
        poll_until(|| {
            s.core.navigate(AppPage::Overview);
            draw(cx);
            cx.update(|w, _| w.try_find(("overview-view", 2usize)).is_some())
        });
        click(cx, ("overview-view", 2usize));
        settles(cx, |cx| {
            let Some(graph) = s.shell.read_with(cx, |s, cx| s.hosts().read(cx).topology.clone()) else {
                return false;
            };
            graph.read_with(cx, |graph, _| {
                let connected = graph.shown.hosts.iter().chain(&graph.shown.idle).filter(|host| host.connected).count();
                !graph.shown.loading && connected >= hosts.len()
            })
        });
        (s, cx)
    }
}

impl Scene {
    fn graph(&self, cx: &VisualTestContext) -> Entity<Graph> {
        self.shell.read_with(cx, |s, cx| s.hosts().read(cx).topology.clone()).unwrap()
    }

    fn see<T>(&self, cx: &VisualTestContext, look: impl FnOnce(&Graph) -> T) -> T {
        self.graph(cx).read_with(cx, |graph, _| look(graph))
    }

    fn id(&self, name: &str) -> String {
        let rows = self.core.hosts().rows(0, 100).rows;
        rows.into_iter().find(|row| row.name == name).unwrap().id
    }

    fn host(&self, name: &str, cx: &VisualTestContext) -> usize {
        self.see(cx, |graph| graph.shown.hosts.iter().position(|host| host.name == name)).unwrap()
    }

    fn link(&self, from: &str, to: &str, cx: &VisualTestContext) -> usize {
        let (from, to) = (self.host(from, cx) as u32, self.host(to, cx) as u32);
        let ends = |link: &TopologyLink| (link.ends.from, link.ends.to) == (from, to);
        self.see(cx, |graph| graph.shown.links.iter().position(ends)).unwrap()
    }

    fn asked(&self, from: &str, to: Option<&str>) -> bool {
        let Some(form) = self.tunnels.form() else { return false };
        let target = form.hosts.iter().find(|host| host.selected).map(|host| &*host.text);
        form.labels.port.ends_with(from) && form.target == TunnelTarget::Host && target == to
    }

    fn chosen(&self) -> Option<String> {
        self.core.hosts().state().selected.map(|row| row.name)
    }

    fn linked(&self, cx: &VisualTestContext) -> Option<usize> {
        self.see(cx, |graph| graph.shown.links.iter().position(|link| link.selected))
    }

    fn aimed(&self, cx: &VisualTestContext) -> Option<String> {
        let id = self.graph(cx).read_with(cx, |graph, cx| graph.aimed(cx).map(|(id, _)| id.clone()))?;
        self.core.hosts().row(id).map(|row| row.name)
    }

    fn question(&self, cx: &mut VisualTestContext) -> TunnelForm {
        settles(cx, |_| self.tunnels.form().is_some_and(|form| form.stage != TunnelStage::Reading));
        let form = self.tunnels.form().unwrap();
        self.tunnels.close();
        finish_frames(cx);
        form
    }

    fn asks(&self, forward: &TopologyForward, button: &HostForwardButton, cx: &mut VisualTestContext) -> TunnelForm {
        self.tunnels.act(forward.connection.clone(), button.action.clone());
        self.question(cx)
    }

    fn corner(&self, cx: &VisualTestContext) -> Point<Pixels> {
        self.see(cx, |graph| graph.scroll.bounds()).origin + point(px(4.), px(4.))
    }

    fn lock(&self) {
        block_on(self.core.set_password(None, "temporary-password".into())).unwrap();
        block_on(self.core.lock())
    }

    fn delete(&self, name: &str) {
        block_on(self.core.hosts().delete(vec![self.id(name)], vec![])).unwrap()
    }

    fn place(&self, x: f32, y: f32, cx: &mut VisualTestContext) -> Point<Pixels> {
        cx.debug_bounds("topology-graph").unwrap().origin + point(px(x), px(y))
    }
}

fn spot(spot: Spot, cx: &mut VisualTestContext) -> Bounds<Pixels> {
    cx.debug_bounds(format!("topology-{spot:?}").leak()).unwrap()
}

fn rest(at: Point<Pixels>, cx: &mut VisualTestContext) {
    cx.simulate_mouse_move(at, None, Modifiers::none());
    draw(cx)
}

fn grab(from: Spot, cx: &mut VisualTestContext) -> Point<Pixels> {
    let card = spot(from, cx);
    rest(card.center(), cx);
    finish_frames(cx);
    let dot = point(card.right() + px(4.), card.center().y);
    rest(dot, cx);
    cx.simulate_mouse_down(dot, MouseButton::Left, Modifiers::none());
    dot
}

fn carry(from: Point<Pixels>, to: Point<Pixels>, cx: &mut VisualTestContext) {
    for at in [from + point(px(12.), px(0.)), to] {
        cx.simulate_mouse_move(at, MouseButton::Left, Modifiers::none());
        draw(cx)
    }
}

fn pull(from: Spot, to: Point<Pixels>, cx: &mut VisualTestContext) {
    let dot = grab(from, cx);
    carry(dot, to, cx)
}

fn drop_at(at: Point<Pixels>, cx: &mut VisualTestContext) {
    cx.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
    finish_frames(cx)
}

fn pulling(cx: &mut VisualTestContext) -> bool {
    cx.debug_bounds("topology-pull").is_some()
}

fn tap(at: Point<Pixels>, cx: &mut VisualTestContext) {
    cx.simulate_click(at, Modifiers::none());
    finish_frames(cx)
}

#[gpui_kit::test]
fn the_cards_of_a_small_graph_stand_as_planned(cx: &mut TestAppContext) {
    stand_as_planned(MockTunnelScene::Topology, cx)
}

#[gpui_kit::test]
fn the_cards_of_a_large_graph_stand_as_planned(cx: &mut TestAppContext) {
    stand_as_planned(MockTunnelScene::TopologyMany, cx)
}

fn stand_as_planned(scene: MockTunnelScene, cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, scene);
    finish_frames(cx);
    let graph = cx.debug_bounds("topology-graph").unwrap();
    let (plan, sizes, area) = s.see(cx, |graph| (graph.plan.clone(), graph.sizes.clone(), graph.scroll.bounds()));
    let near = |a: Point<Pixels>, b: Point<Pixels>| {
        let far = a - b;
        assert!(f32::from(far.x).abs() <= 1. && f32::from(far.y).abs() <= 1., "{scene:?} {a:?} {b:?}")
    };
    assert!(!plan.hosts.is_empty());
    for (i, place) in plan.hosts.iter().enumerate() {
        let card = spot(Spot::Host(i), cx);
        near(card.origin, graph.origin + point(px(place.x), px(place.y)));
        assert_eq!(card.size, size(px(sizes.host_width), px(sizes.host_height)));
    }
    for (i, place) in plan.labels.iter().enumerate() {
        let label = spot(Spot::Link(i), cx);
        let middle = point(px(place.x + sizes.label_width / 2.), px(place.y + sizes.label_above));
        near(label.center(), graph.origin + middle);
        assert_eq!(f32::from(label.size.width), sizes.label_widths[i]);
    }
    if scene == MockTunnelScene::Topology {
        near(graph.center(), area.center())
    }
    assert_static(cx);
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn a_graph_larger_than_its_area_scrolls_both_ways(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockTunnelScene::TopologyMany);
    cx.simulate_resize(size(px(960.), px(600.)));
    finish_frames(cx);
    let (area, reach) = s.see(cx, |graph| (graph.scroll.bounds(), graph.scroll.max_offset()));
    assert!(reach.x > px(0.) && reach.y > px(0.), "{reach:?}");
    let before = cx.debug_bounds("topology-graph").unwrap();
    assert!(before.left() > area.left() && before.top() > area.top());
    scroll(cx, area.center(), -5000., 0.);
    scroll(cx, area.center(), 0., -5000.);
    finish_frames(cx);
    let after = cx.debug_bounds("topology-graph").unwrap();
    assert!(after.right() < area.right() && after.bottom() < area.bottom(), "{after:?} {area:?}");
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn a_narrow_window_keeps_the_legend_and_the_tray(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockTunnelScene::TopologyEmpty);
    cx.simulate_resize(size(px(960.), px(600.)));
    finish_frames(cx);
    let [legend, note, tray] = ["topology-legend", "topology-note", "topology-idle"].map(|id| cx.debug_bounds(id).unwrap());
    assert!(legend.right() <= note.left() && note.right() <= tray.right(), "{legend:?} {note:?}");
    assert!(cx.debug_bounds("topology-empty").unwrap().bottom() < tray.top());
    let last = s.see(cx, |graph| graph.shown.idle.len()) - 1;
    let hidden = cx.debug_bounds(format!("topology-{:?}", Spot::Idle(last)).leak());
    assert!(hidden.is_none(), "a chip out of view is not there");
    scroll(cx, tray.center(), -5000., 0.);
    finish_frames(cx);
    assert!(spot(Spot::Idle(last), cx).right() <= tray.right());
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn a_line_is_hit_within_five_pixels_and_empty_ground_lets_go(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockTunnelScene::Topology);
    let (link, x, y) = s.see(cx, |graph| {
        let lines = &graph.plan.lines;
        let clear = |(i, x, y): &(usize, f32, f32)| (0..lines.len()).all(|other| other == *i || distance(&lines[other], *x, *y) > 16.);
        let leaves = |(i, line): (usize, &TopologyLine)| {
            let right = line.curves[0].to.x > line.start.x;
            (i, line.start.x + if right { 14. } else { -14. }, line.start.y)
        };
        lines.iter().enumerate().map(leaves).find(clear).unwrap()
    });
    let beside = |far: f32| {
        let away = |y: &f32| s.see(cx, |graph| distance(&graph.plan.lines[link], x, *y)) >= far;
        (0..).map(|step| y - step as f32 * 0.02).find(away).unwrap()
    };
    let beside = [0., 4.9, 5.2].map(|far| (far, beside(far)));
    for ((aside, y), hit) in beside.into_iter().zip([true, true, false]) {
        let at = s.place(x, y, cx);
        rest(at, cx);
        assert_eq!(s.see(cx, |graph| graph.hover) == Some(Spot::Link(link)), hit, "{aside}");
        tap(at, cx);
        assert_eq!(s.linked(cx), hit.then_some(link), "{aside}");
    }
    tap(spot(Spot::Link(link), cx).center(), cx);
    assert_eq!(s.linked(cx), Some(link));
    let card = spot(Spot::Host(s.host("prod-web-02", cx)), cx);
    tap(card.center(), cx);
    assert_eq!((s.linked(cx), s.chosen().as_deref()), (None, Some("prod-web-02")));
    let corner = s.corner(cx);
    tap(corner, cx);
    assert_eq!((s.linked(cx), s.chosen()), (None, None));
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn a_drag_onto_a_host_opens_the_dialog(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockTunnelScene::Topology);
    let from = Spot::Host(s.host("prod-web-02", cx));
    let chip = Spot::Idle(0);
    let named = s.see(cx, |graph| graph.shown.idle[0].name.clone());
    let card = Spot::Host(s.host("nas-home", cx));
    for (from, to, names) in [
        (from, card, ("prod-web-02", "nas-home")),
        (from, chip, ("prod-web-02", &*named)),
        (chip, card, (&*named, "nas-home")),
    ] {
        let at = spot(to, cx).center();
        pull(from, at, cx);
        assert!(cx.debug_bounds("tooltip-shot").is_some(), "{names:?}");
        drop_at(at, cx);
        assert!(s.asked(names.0, Some(names.1)), "{names:?} {:?}", s.tunnels.form());
        press("escape", cx);
        settles(cx, |_| s.tunnels.form().is_none());
    }
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn a_drag_that_ends_elsewhere_asks_nothing(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockTunnelScene::Topology);
    let from = Spot::Host(s.host("prod-web-02", cx));
    let own = spot(from, cx).center();
    let corner = s.corner(cx);
    for at in [corner, own] {
        pull(from, at, cx);
        assert!(pulling(cx) && cx.debug_bounds("tooltip-shot").is_none());
        drop_at(at, cx);
        assert!(!pulling(cx) && s.tunnels.form().is_none());
    }
    let to = spot(Spot::Host(s.host("nas-home", cx)), cx).center();
    pull(from, to, cx);
    press("escape", cx);
    assert!(!pulling(cx));
    drop_at(to, cx);
    assert!(s.tunnels.form().is_none());

    s.delete("nas-home");
    let stranger = |graph: &Graph| graph.shown.hosts.iter().position(|host| host.connection.is_none());
    settles(cx, |cx| s.see(cx, stranger).is_some());
    let from = Spot::Host(s.host("prod-web-02", cx));
    let to = spot(Spot::Host(s.see(cx, stranger).unwrap()), cx).center();
    pull(from, to, cx);
    assert!(pulling(cx) && cx.debug_bounds("tooltip-shot").is_none());
    drop_at(to, cx);
    assert!(s.tunnels.form().is_none());

    let to = spot(Spot::Host(s.host("prod-db-01", cx)), cx).center();
    pull(from, to, cx);
    assert!(cx.debug_bounds("tooltip-shot").is_some());
    s.delete("prod-web-02");
    settles(cx, |cx| !pulling(cx));
    drop_at(to, cx);
    assert!(s.tunnels.form().is_none());
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn a_lock_ends_a_drag_and_the_claim(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockTunnelScene::Topology);
    let claimed = || s.tunnels.mock_topology_claimed();
    assert!(claimed());
    let link = s.link("prod-web-01", "prod-db-01", cx);
    tap(spot(Spot::Link(link), cx).center(), cx);
    for (visibility, on) in [(WindowVisibility::Hidden, false), (WindowVisibility::Visible, true)] {
        cx.simulate_visibility_change(visibility);
        draw(cx);
        assert_eq!(claimed(), on);
        assert_eq!(s.linked(cx), Some(link));
    }
    cx.simulate_resize(size(px(1800.), px(900.)));
    finish_frames(cx);
    click(cx, ("overview-view", 1usize));
    settles(cx, |_| !claimed());
    assert!(s.tunnels.topology_detail().is_none());
    click(cx, ("overview-view", 2usize));
    settles(cx, |_| claimed());
    assert_eq!(s.linked(cx), None);
    let to = spot(Spot::Host(s.host("nas-home", cx)), cx).center();
    pull(Spot::Host(s.host("prod-web-02", cx)), to, cx);
    assert!(pulling(cx));
    s.lock();
    settles(cx, |cx| !pulling(cx) && !claimed());
    block_on(s.core.unlock("temporary-password".into()));
    settles(cx, |_| claimed());
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn the_keyboard_walks_the_graph_then_the_tray(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockTunnelScene::Topology);
    let handle = s.see(cx, |graph| graph.focus().clone());
    click(cx, "refresh-hosts");
    press("tab", cx);
    assert!(cx.update(|w, _| handle.is_focused(w)));
    for key in ["right", "down", "right", "up", "left"] {
        let step = match key {
            "right" => TopologyStep::Right,
            "left" => TopologyStep::Left,
            "up" => TopologyStep::Up,
            _ => TopologyStep::Down,
        };
        let next = s.see(cx, |graph| topology_step(&graph.plan, &graph.sizes, graph.at, step).unwrap_or(graph.at));
        press(key, cx);
        assert_eq!(s.see(cx, |graph| graph.at), next, "{key}");
        assert!(cx.update(|w, _| handle.is_focused(w)));
        press("enter", cx);
        match next {
            TopologyItem::Link { index } => assert_eq!(s.linked(cx), Some(index as usize)),
            TopologyItem::Host { index } => assert_eq!(s.chosen(), Some(s.see(cx, |graph| graph.shown.hosts[index as usize].name.clone()))),
        }
    }
    press("tab", cx);
    assert!(!cx.update(|w, _| handle.is_focused(w)));
    assert_eq!(s.see(cx, |graph| graph.idle_at), 0);
    press("right", cx);
    assert_eq!(s.see(cx, |graph| graph.idle_at), 1);
    press("enter", cx);
    assert_eq!(s.chosen(), Some(s.see(cx, |graph| graph.shown.idle[1].name.clone())));
    press("shift-f10", cx);
    assert!(cx.debug_bounds("host-menu").is_some());
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn the_inspector_follows_the_selection_and_leads_to_the_forward(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockTunnelScene::Topology);
    let link = s.link("prod-web-01", "prod-db-01", cx);
    tap(spot(Spot::Link(link), cx).center(), cx);
    settles(cx, |cx| cx.debug_bounds("topology-title").is_some());
    let detail = s.tunnels.topology_detail().unwrap();
    click(cx, "topology-more");
    assert!(s.asked("prod-web-01", Some("prod-db-01")), "{:?}", s.tunnels.form());
    press("escape", cx);
    settles(cx, |_| s.tunnels.form().is_none());
    tap(spot(Spot::Host(s.host("nas-home", cx)), cx).center(), cx);
    settles(cx, |cx| cx.debug_bounds("topology-title").is_none());
    tap(spot(Spot::Link(link), cx).center(), cx);
    settles(cx, |cx| cx.debug_bounds("topology-title").is_some());
    let show = cx.update(|w, _| w.find("topology-show").bounds().center());
    rest(show, cx);
    finish_frames(cx);
    tap(show, cx);
    settles(cx, |_| s.core.state().page == AppPage::Manage);
    let manage = s.root.read_with(cx, |s, _| s.features.manage.clone());
    settles(cx, |cx| manage.read_with(cx, |m, _| m.section() == ManageSection::Firewall));
    assert_eq!(manage.read_with(cx, |m, _| m.snapshot.connection.clone()), detail.groups[0].rows[0].connection);
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn the_menu_of_a_card_leads_to_the_dialog(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockTunnelScene::Topology);
    right_press(spot(Spot::Host(s.host("prod-web-02", cx)), cx).center(), cx);
    finish_frames(cx);
    assert_eq!(s.chosen().as_deref(), Some("prod-web-02"));
    assert!(cx.debug_bounds("host-menu").is_some());
    click(cx, "ui-host-action-forward-to");
    finish_frames(cx);
    assert!(s.asked("prod-web-02", None), "{:?}", s.tunnels.form());
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn a_search_leaves_its_hosts_which_move_to_their_new_places(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockTunnelScene::Topology);
    finish_frames(cx);
    let all = s.see(cx, |graph| graph.shown.links.len());
    s.core.hosts().set_query("nas-home".into());
    poll_until(|| {
        draw(cx);
        s.see(cx, |graph| graph.shown.links.len() < all)
    });
    assert!(s.see(cx, |graph| graph.drawn != graph.plan));
    let apart = |graph: &Graph| {
        graph
            .drawn
            .hosts
            .iter()
            .zip(&graph.plan.hosts)
            .map(|(a, b)| (a.x - b.x).hypot(a.y - b.y))
            .fold(0., f32::max)
    };
    let far = s.see(cx, apart);
    cx.executor().advance_clock(std::time::Duration::from_millis(100));
    cx.update(|w, cx| w.simulate_next_frame(cx));
    draw(cx);
    let near = s.see(cx, apart);
    assert!(0. < near && near < far, "{near} {far}");
    finish_frames(cx);
    s.see(cx, |graph| {
        assert_eq!(graph.drawn, graph.plan);
        let nas = graph.shown.hosts.iter().position(|host| host.name == "nas-home").unwrap() as u32;
        assert!(graph.shown.links.iter().all(|link| [link.ends.from, link.ends.to].contains(&nas)));
        assert!(graph.shown.idle.is_empty())
    });
    assert_static(cx);
    cx.update(|_, cx| gpui_kit::base::set_reduce_motion_preference(gpui_kit::base::ReduceMotionPreference::Reduce, cx));
    s.core.hosts().set_query(String::new());
    poll_until(|| {
        draw(cx);
        s.see(cx, |graph| graph.shown.links.len()) == all
    });
    s.see(cx, |graph| assert_eq!(graph.drawn, graph.plan));
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn the_claim_outlives_a_new_place_in_the_window(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockTunnelScene::Topology);
    for (width, height) in [(900., 560.), (1600., 900.)] {
        cx.simulate_resize(size(px(width), px(height)));
        finish_frames(cx);
        assert!(s.tunnels.mock_topology_claimed(), "{width}");
    }
    click(cx, ("overview-view", 0usize));
    settles(cx, |_| !s.tunnels.mock_topology_claimed());
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn what_was_pressed_is_what_is_dragged(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockTunnelScene::TopologyMany);
    cx.simulate_resize(size(px(1100.), px(620.)));
    finish_frames(cx);
    let (below, above) = columns(&s, cx);
    let area = s.see(cx, |graph| graph.scroll.bounds());
    scroll(cx, area.center(), 0., -5000.);
    finish_frames(cx);
    let step = spot(Spot::Host(below), cx).top() - spot(Spot::Host(above), cx).top();
    let dot = grab(Spot::Host(below), cx);
    scroll(cx, dot, 0., step.into());
    finish_frames(cx);
    rest_held(dot, cx);
    let names = |i: usize, cx: &VisualTestContext| s.see(cx, |graph| graph.shown.hosts[i].name.clone());
    let to = spot(Spot::Host(above), cx).center();
    carry(dot, to, cx);
    assert_eq!(s.aimed(cx), Some(names(above, cx)));
    drop_at(to, cx);
    assert!(s.asked(&names(below, cx), Some(&names(above, cx))));
    shutdown(&s.root, cx)
}

fn columns(s: &Scene, cx: &VisualTestContext) -> (usize, usize) {
    s.see(cx, |graph| {
        let hosts = &graph.plan.hosts;
        let mut column: Vec<_> = (0..hosts.len()).filter(|i| hosts[*i].x == hosts[0].x).collect();
        column.sort_by(|a, b| hosts[*b].y.total_cmp(&hosts[*a].y));
        (column[0], column[1])
    })
}

fn rest_held(at: Point<Pixels>, cx: &mut VisualTestContext) {
    cx.simulate_mouse_move(at, MouseButton::Left, Modifiers::none());
    draw(cx)
}

#[gpui_kit::test]
fn the_target_follows_a_graph_that_moves_under_the_pointer(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockTunnelScene::TopologyMany);
    cx.simulate_resize(size(px(1100.), px(620.)));
    finish_frames(cx);
    let (below, above) = columns(&s, cx);
    let area = s.see(cx, |graph| graph.scroll.bounds());
    scroll(cx, area.center(), 0., -5000.);
    finish_frames(cx);
    let [low, high] = [below, above].map(|i| spot(Spot::Host(i), cx));
    let names = s.see(cx, |graph| [below, above].map(|i| graph.shown.hosts[i].name.clone()));
    let from = s.see(cx, |graph| graph.plan.hosts.iter().position(|host| host.x > graph.plan.hosts[below].x).unwrap());
    let from_name = s.see(cx, |graph| graph.shown.hosts[from].name.clone());
    assert!(low.center().y < area.bottom());
    pull(Spot::Host(from), low.center(), cx);
    assert_eq!(s.aimed(cx).as_ref(), Some(&names[0]));
    scroll(cx, low.center(), 0., (low.top() - high.top()).into());
    finish_frames(cx);
    assert_eq!(s.aimed(cx).as_ref(), Some(&names[1]));
    drop_at(low.center(), cx);
    assert!(s.asked(&from_name, Some(&names[1])));
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn a_target_that_is_gone_takes_nothing(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockTunnelScene::Topology);
    let to = spot(Spot::Idle(0), cx).left() + px(6.);
    let to = point(to, spot(Spot::Idle(0), cx).center().y);
    let from = Spot::Host(s.host("prod-web-02", cx));
    pull(from, to, cx);
    let target = s.aimed(cx).unwrap();
    s.delete(&target);
    settles(cx, |cx| s.see(cx, |graph| graph.shown.idle.iter().all(|host| host.name != target)));
    assert!(spot(Spot::Idle(0), cx).contains(&to), "another host has come under the pointer");
    assert!(!pulling(cx));
    rest_held(to + point(px(1.), px(0.)), cx);
    assert_eq!(s.aimed(cx), None);
    drop_at(to, cx);
    assert!(s.tunnels.form().is_none());

    let to = spot(Spot::Host(s.host("nas-home", cx)), cx).center();
    pull(from, to, cx);
    assert_eq!(s.aimed(cx).as_deref(), Some("nas-home"));
    let nas = s.host("nas-home", cx);
    s.graph(cx).update(cx, |graph, cx| {
        std::rc::Rc::make_mut(&mut graph.shown).hosts[nas].can_forward = false;
        cx.notify()
    });
    draw(cx);
    assert!(!pulling(cx));
    drop_at(to, cx);
    assert!(s.tunnels.form().is_none());
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn a_dot_over_the_next_chip_is_pressed_alone(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockTunnelScene::Topology);
    let [first, next] = [0, 1].map(|i| spot(Spot::Idle(i), cx));
    let name = s.see(cx, |graph| graph.shown.idle[0].name.clone());
    let to = spot(Spot::Host(s.host("nas-home", cx)), cx).center();
    rest(first.center(), cx);
    finish_frames(cx);
    let at = point(next.left() + px(1.), first.center().y);
    rest(at, cx);
    assert_eq!(s.see(cx, |graph| graph.hover), Some(Spot::Idle(0)));
    cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
    carry(at, to, cx);
    drop_at(to, cx);
    assert!(s.asked(&name, Some("nas-home")));
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn only_what_is_seen_takes_a_forward(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockTunnelScene::Topology);
    let from = Spot::Host(s.host("prod-web-02", cx));
    let nas = spot(Spot::Host(s.host("nas-home", cx)), cx).center();
    pull(from, nas, cx);
    assert_eq!(s.aimed(cx).as_deref(), Some("nas-home"));
    let corner = s.corner(cx);
    drop_at(corner, cx);
    assert!(s.tunnels.form().is_none(), "released beside the target");

    cx.simulate_resize(size(px(1600.), px(300.)));
    finish_frames(cx);
    let tray = s.see(cx, |graph| graph.tray.bounds());
    assert!(tray.top() > px(300.), "{tray:?}");
    let hidden = tray.origin + point(px(12.), tray.size.height / 2.);
    pull(from, hidden, cx);
    assert!(pulling(cx));
    assert_eq!(s.aimed(cx), None);
    drop_at(hidden, cx);
    assert!(s.tunnels.form().is_none());
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn every_way_to_cancel_a_drag_leaves_nothing_behind(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockTunnelScene::Topology);
    let from = Spot::Host(s.host("prod-web-02", cx));
    let to = spot(Spot::Host(s.host("nas-home", cx)), cx).center();
    let escapes = std::rc::Rc::new(std::cell::Cell::new(0));
    let seen = escapes.clone();
    let _keys = cx.update(|_, cx| {
        cx.observe_keystrokes(move |e, _, _| {
            if e.keystroke.key == "escape" {
                seen.set(seen.get() + 1)
            }
        })
    });
    type Way = fn(&Scene, Point<Pixels>, &mut VisualTestContext);
    let ways: [(&str, Way); 4] = [
        ("escape", |_, _, cx| press("escape", cx)),
        ("activation", |_, _, cx| cx.deactivate_window()),
        ("release elsewhere", |_, at, cx| rest(at + point(px(3.), px(0.)), cx)),
        ("page", |s, _, cx| {
            s.core.navigate(AppPage::Manage);
            settles(cx, |_| s.core.state().page == AppPage::Manage)
        }),
    ];
    for (name, way) in ways {
        pull(from, to, cx);
        assert!(pulling(cx), "{name}");
        way(&s, to, cx);
        finish_frames(cx);
        assert!(!pulling(cx), "{name}");
        let before = escapes.get();
        press("escape", cx);
        assert_eq!(escapes.get(), before + 1, "{name}");
        drop_at(to, cx);
        assert!(s.tunnels.form().is_none(), "{name}");
        cx.update(|w, _| w.activate_window());
        s.core.navigate(AppPage::Overview);
        settles(cx, |cx| cx.debug_bounds("topology-graph").is_some());
    }
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn a_release_that_was_missed_leaves_no_press(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockTunnelScene::Topology);
    let chip = spot(Spot::Idle(0), cx).center();
    let name = s.see(cx, |graph| graph.shown.idle[0].name.clone());
    let link = s.link("prod-web-01", "prod-db-01", cx);
    type Way = fn(Point<Pixels>, &mut VisualTestContext);
    let ways: [(&str, Way); 3] = [
        ("activation after escape", |_, cx| {
            press("escape", cx);
            cx.deactivate_window();
            cx.update(|w, _| w.activate_window())
        }),
        ("activation", |_, cx| {
            cx.deactivate_window();
            cx.update(|w, _| w.activate_window())
        }),
        ("release elsewhere", |at, cx| rest(at + point(px(3.), px(0.)), cx)),
    ];
    for (way, end) in ways {
        for far in [2., 40.] {
            rest(chip, cx);
            cx.simulate_mouse_down(chip, MouseButton::Left, Modifiers::none());
            rest_held(chip + point(px(far), px(0.)), cx);
            assert_eq!(pulling(cx), far > 4., "{way}");
            end(chip, cx);
            finish_frames(cx);
            assert!(!pulling(cx), "{way}");
            cx.simulate_mouse_down(chip, MouseButton::Middle, Modifiers::none());
            cx.simulate_mouse_up(chip, MouseButton::Middle, Modifiers::none());
            finish_frames(cx);
            assert_eq!(s.chosen(), None, "{way}: the old press is no click");
            tap(spot(Spot::Link(link), cx).center(), cx);
            assert_eq!(s.linked(cx), Some(link), "{way}: the first click counts");
            tap(s.corner(cx), cx);
        }
    }
    tap(chip, cx);
    assert_eq!(s.chosen(), Some(name));
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn a_drag_takes_no_click_no_menu_and_no_other_button(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockTunnelScene::Topology);
    let link = s.link("prod-web-01", "prod-db-01", cx);
    tap(spot(Spot::Link(link), cx).center(), cx);
    let from = Spot::Host(s.host("prod-web-02", cx));
    let to = spot(Spot::Host(s.host("nas-home", cx)), cx).center();
    pull(from, to, cx);
    right_press(to, cx);
    cx.simulate_mouse_down(to, MouseButton::Middle, Modifiers::none());
    cx.simulate_mouse_up(to, MouseButton::Middle, Modifiers::none());
    finish_frames(cx);
    assert!(cx.debug_bounds("host-menu").is_none() && s.tunnels.form().is_none());
    assert_eq!((s.linked(cx), s.aimed(cx).as_deref()), (Some(link), Some("nas-home")));
    let corner = s.corner(cx);
    rest_held(corner, cx);
    press("escape", cx);
    drop_at(corner, cx);
    assert_eq!(s.linked(cx), Some(link), "the release after a cancel is no click");
    tap(corner, cx);
    assert_eq!(s.linked(cx), None);
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn a_host_that_cannot_forward_takes_nothing(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockTunnelScene::Topology);
    let nas = s.host("nas-home", cx);
    let to = spot(Spot::Host(nas), cx).center();
    let dot = grab(Spot::Host(s.host("prod-web-02", cx)), cx);
    s.graph(cx)
        .update(cx, |graph, _| std::rc::Rc::make_mut(&mut graph.shown).hosts[nas].can_forward = false);
    carry(dot, to, cx);
    assert!(pulling(cx));
    assert_eq!(s.aimed(cx), None);
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn a_chip_is_dragged_by_its_middle(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockTunnelScene::Topology);
    let from = spot(Spot::Idle(0), cx).center();
    let name = s.see(cx, |graph| graph.shown.idle[0].name.clone());
    let to = spot(Spot::Host(s.host("nas-home", cx)), cx).center();
    rest(from, cx);
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
    carry(from, to, cx);
    drop_at(to, cx);
    assert!(s.asked(&name, Some("nas-home")));
    assert_eq!(s.chosen(), None);
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn no_place_for_a_panel_shows_during_a_drag(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockTunnelScene::Topology);
    cx.dispatch_action(crate::shortcuts::ToggleSidebar);
    settles(cx, |cx| cx.debug_bounds("dock-Leading").is_none());
    let to = spot(Spot::Host(s.host("nas-home", cx)), cx).center();
    pull(Spot::Host(s.host("prod-web-02", cx)), to, cx);
    assert!(pulling(cx) && cx.debug_bounds("dock-zone").is_none());
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn the_second_line_of_a_label_is_hit_in_its_own_width(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockTunnelScene::TopologyFaults);
    finish_frames(cx);
    let links = s.see(cx, |graph| graph.shown.links.len());
    let mut wider = 0;
    for i in 0..links {
        tap(s.corner(cx), cx);
        let Some(state) = cx.debug_bounds(format!("topology-state-{i}").leak()) else {
            continue;
        };
        let chip = spot(Spot::Link(i), cx);
        if state.right() < chip.right() + px(6.) {
            continue;
        }
        wider += 1;
        for x in [state.left() + px(2.), state.right() - px(2.)] {
            tap(s.corner(cx), cx);
            tap(point(x, state.center().y), cx);
            assert_eq!(s.linked(cx), Some(i));
        }
    }
    assert!(wider > 0);
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn where_lines_run_together_the_one_on_top_is_hit(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockTunnelScene::Topology);
    let links = ["prod-db-01", "prod-web-02", "nas-home"].map(|to| s.link("prod-web-01", to, cx));
    let start = s.see(cx, |graph| graph.plan.lines[links[0]].start);
    for link in links {
        tap(spot(Spot::Link(link), cx).center(), cx);
        let at = s.place(start.x + 2., start.y, cx);
        rest(at, cx);
        assert_eq!(s.see(cx, |graph| graph.hover), Some(Spot::Link(link)));
        rest(s.corner(cx), cx);
    }
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn the_focus_goes_on_when_its_host_goes(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockTunnelScene::TopologyEmpty);
    cx.simulate_resize(size(px(960.), px(600.)));
    finish_frames(cx);
    let tray = s.see(cx, |graph| graph.tray_focus.clone());
    cx.update(|w, cx| tray.row().focus(w, cx));
    let count = s.see(cx, |graph| graph.shown.idle.len());
    for _ in 1..count {
        press("right", cx)
    }
    assert_eq!(s.see(cx, |graph| graph.idle_at), count - 1);
    let last = s.see(cx, |graph| graph.shown.idle[count - 1].name.clone());
    s.delete(&last);
    settles(cx, |cx| s.see(cx, |graph| graph.shown.idle.len()) == count - 1);
    let at = s.see(cx, |graph| graph.idle_at);
    let (chip, area) = (spot(Spot::Idle(at), cx), s.see(cx, |graph| graph.tray.bounds()));
    assert!(chip.left() >= area.left() && chip.right() <= area.right(), "{chip:?} {area:?}");
    assert!(cx.update(|w, _| tray.row().is_focused(w)));
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn a_chip_with_the_focus_stays_in_view(cx: &mut TestAppContext) {
    stays_in_view(MockTunnelScene::TopologyEmpty, cx)
}

#[gpui_kit::test]
fn a_card_with_the_focus_stays_in_view(cx: &mut TestAppContext) {
    stays_in_view(MockTunnelScene::TopologyMany, cx)
}

fn stays_in_view(scene: MockTunnelScene, cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, scene);
    cx.simulate_resize(size(px(960.), px(600.)));
    let sort = |up: bool| block_on(s.core.hosts().set_sort("name".into(), up)).unwrap();
    block_on(s.core.hosts().set_grouped(false)).unwrap();
    sort(true);
    finish_frames(cx);
    let tray = scene == MockTunnelScene::TopologyEmpty;
    let current = |cx: &mut VisualTestContext| {
        s.see(cx, |graph| match (tray, graph.at) {
            (true, _) => (Spot::Idle(graph.idle_at), graph.shown.idle[graph.idle_at].name.clone()),
            (_, TopologyItem::Host { index }) => (Spot::Host(index as usize), graph.shown.hosts[index as usize].name.clone()),
            _ => panic!(),
        })
    };
    let area = |cx: &mut VisualTestContext| s.see(cx, |graph| if tray { graph.tray.bounds() } else { graph.scroll.bounds() });
    let seen = |cx: &mut VisualTestContext| {
        let (at, area) = (current(cx).0, area(cx));
        let place = cx.debug_bounds(format!("topology-{at:?}").leak());
        place.is_some_and(|place| {
            let across = place.left() >= area.left() && place.right() <= area.right();
            across && place.top() >= area.top() && place.bottom() <= area.bottom()
        })
    };
    let handle = s.see(cx, |graph| if tray { graph.tray_focus.clone() } else { graph.focus.clone() });
    cx.update(|w, cx| handle.row().focus(w, cx));
    press("home", cx);
    let name = current(cx).1;
    assert!(seen(cx));
    let middle = area(cx).center();
    let back = |cx: &mut VisualTestContext| {
        scroll(cx, middle, 5000., 0.);
        scroll(cx, middle, 0., 5000.);
        finish_frames(cx)
    };
    let place = |cx: &mut VisualTestContext| s.see(cx, |graph| (graph.scroll.offset(), graph.tray.offset()));
    back(cx);
    let before = current(cx).0;
    sort(false);
    settles(cx, |cx| current(cx).0 != before);
    assert_eq!(current(cx).1, name);
    assert!(seen(cx), "{scene:?} {:?} {:?}", current(cx), place(cx));

    back(cx);
    assert!(!seen(cx), "{scene:?}");
    let away = place(cx);
    let other = s
        .core
        .hosts()
        .rows(0, 100)
        .rows
        .into_iter()
        .find(|row| row.name != name && row.name != "nas-home")
        .unwrap();
    s.delete(&other.name);
    settles(cx, |cx| {
        s.see(cx, |graph| {
            graph
                .shown
                .hosts
                .iter()
                .chain(&graph.shown.idle)
                .all(|host| host.name != other.name || host.connection.is_none())
        })
    });
    assert_eq!(place(cx), away, "{scene:?}");
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn the_focus_follows_its_host_to_the_tray_and_leaves_a_tray_that_is_gone(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockTunnelScene::Topology);
    let link = s.link("prod-web-01", "nas-home", cx);
    let key = s.see(cx, |graph| graph.shown.links[link].key.clone());
    let (graph, tray) = s.see(cx, |graph| (graph.focus.clone(), graph.tray_focus.clone()));
    tap(spot(Spot::Host(s.host("nas-home", cx)), cx).center(), cx);
    assert!(cx.update(|w, _| graph.row().is_focused(w)));
    s.tunnels.select_link(Some(key));
    let row = s.tunnels.topology_detail().unwrap().groups[0].rows[0].clone();
    s.tunnels.act(row.connection, row.delete.unwrap().action);
    s.tunnels.start();
    let nas = |graph: &Graph| graph.shown.idle.iter().position(|host| host.name == "nas-home");
    settles(cx, |cx| s.see(cx, nas).is_some());
    s.tunnels.close();
    finish_frames(cx);
    assert!(cx.update(|w, _| tray.row().is_focused(w)));
    assert_eq!(s.see(cx, |graph| Some(graph.idle_at)), s.see(cx, nas));
    s.core.hosts().set_query("prod-db".into());
    settles(cx, |cx| s.see(cx, |graph| graph.shown.idle.is_empty()));
    assert!(cx.update(|w, _| graph.row().is_focused(w)));
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn a_card_is_known_by_its_server_not_by_its_name(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockTunnelScene::Topology);
    let id = s.id("prod-db-01");
    tap(spot(Spot::Host(s.host("prod-db-01", cx)), cx).center(), cx);
    let focus = s.see(cx, |graph| graph.focus.clone());
    block_on(s.core.editor().open(Some(id.clone()), None)).unwrap();
    s.core.editor().set_text(EditorField::Name, "nas-home".into());
    block_on(s.core.editor().save(None)).unwrap();
    s.core.editor().close();
    let same = |graph: &Graph| graph.shown.hosts.iter().filter(|host| host.name.starts_with("nas-home")).count();
    settles(cx, |cx| s.see(cx, same) == 2);
    let TopologyItem::Host { index } = s.see(cx, |graph| graph.at) else {
        panic!()
    };
    assert_eq!(s.see(cx, |graph| graph.shown.hosts[index as usize].id.clone()), id);
    assert!(cx.update(|w, _| focus.row().is_focused(w)));

    s.delete("prod-web-02");
    settles(cx, |cx| s.see(cx, |graph| graph.shown.hosts.iter().any(|host| host.connection.is_none())));
    let ids = s.see(cx, |graph| graph.shown.hosts.iter().map(|host| host.id.clone()).collect::<Vec<_>>());
    for (i, id) in ids.into_iter().enumerate() {
        let card = cx.update(|w, _| w.find(SharedString::from(format!("topology-host {id}"))).bounds());
        assert_eq!(card, spot(Spot::Host(i), cx));
    }
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn a_host_found_without_an_agent_is_shown_so(cx: &mut TestAppContext) {
    let (s, cx) = Scene::with(cx, MockTunnelScene::TopologyEmpty, &[]);
    assert!(s.core.mock_hold("agent_probe".into()));
    s.core.sessions().connect(s.id("test-worker-01"));
    settles(cx, |cx| {
        s.core.navigate(AppPage::Overview);
        s.see(cx, |graph| graph.shown.loading)
    });
    assert!(s.core.mock_release("agent_probe".into()));
    settles(cx, |cx| {
        s.see(cx, |graph| {
            let host = graph.shown.idle.iter().find(|host| host.name == "test-worker-01").unwrap();
            !graph.shown.loading && host.connected && host.os.is_some()
        })
    });
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn the_inspector_leads_to_every_step_of_a_forward(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockTunnelScene::TopologyFaults);
    let choose = |from: &str, to: &str, cx: &mut VisualTestContext| {
        let link = s.link(from, to, cx);
        tap(spot(Spot::Link(link), cx).center(), cx);
        settles(cx, |cx| cx.debug_bounds("topology-title").is_some());
        s.tunnels.topology_detail().unwrap()
    };
    let ends = s.see(cx, |graph| {
        let name = |i: u32| graph.shown.hosts[i as usize].name.clone();
        let ends = |link: &TopologyLink| (name(link.ends.from), name(link.ends.to));
        graph.shown.links.iter().map(ends).collect::<Vec<_>>()
    });
    let (mut asked, mut services) = (vec![], 0);
    for (from, to) in ends {
        let detail = choose(&from, &to, cx);
        let forward = &detail.groups[0].rows[0];
        if let Some(button) = detail.banner.and_then(|banner| banner.button) {
            tap(cx.update(|w, _| w.find_by_label(&button.text).bounds().center()), cx);
            if let HostForwardAction::ShowService { connection, .. } = button.action {
                let manage = s.root.read_with(cx, |s, _| s.features.manage.clone());
                settles(cx, |_| s.core.state().page == AppPage::Manage);
                settles(cx, |cx| {
                    manage.read_with(cx, |m, _| m.snapshot.connection == connection && m.section() == ManageSection::Services)
                });
                assert_eq!(connection, s.id(&to));
                s.core.navigate(AppPage::Overview);
                settles(cx, |cx| cx.debug_bounds("topology-title").is_some());
                services += 1
            } else {
                let form = s.question(cx);
                assert_eq!(form, s.asks(forward, &button, cx));
                asked.push(form)
            }
        }
        let at = cx.update(|w, _| w.find("topology-delete").bounds().center());
        rest(at, cx);
        finish_frames(cx);
        tap(at, cx);
        let form = s.question(cx);
        assert_eq!(form, s.asks(forward, forward.delete.as_ref().unwrap(), cx));
        asked.push(form)
    }
    assert_eq!(services, 1);
    assert!(
        asked.len() > 4 && asked.iter().enumerate().all(|(i, form)| !asked[..i].contains(form)),
        "{asked:#?}"
    );
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn a_line_with_forwards_both_ways_lists_both(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockTunnelScene::Topology);
    let link = s.link("prod-web-01", "prod-db-01", cx);
    s.tunnels.open_between(s.id("prod-db-01"), Some(s.id("prod-web-01")));
    settles(cx, |_| s.tunnels.form().is_some_and(|form| !form.services.is_empty()));
    let service = s.tunnels.form().unwrap().services[0].change.clone();
    for change in [TunnelChange::Port { text: "9001".into() }, service] {
        s.tunnels.edit(change)
    }
    settles(cx, |_| s.tunnels.form().is_some_and(|form| form.can_continue));
    s.tunnels.next();
    s.tunnels.start();
    settles(cx, |cx| s.see(cx, |graph| graph.shown.links[link].ends.both));
    s.tunnels.close();
    tap(spot(Spot::Link(link), cx).center(), cx);
    settles(cx, |cx| cx.debug_bounds("topology-back").is_some());
    let detail = s.tunnels.topology_detail().unwrap();
    for (i, group) in detail.groups.iter().enumerate() {
        let at = cx.update(|w, _| w.find_all("topology-delete")[i].bounds().center());
        rest(at, cx);
        finish_frames(cx);
        tap(at, cx);
        let form = s.question(cx);
        assert_eq!(form, s.asks(&group.rows[0], group.rows[0].delete.as_ref().unwrap(), cx));
    }
    let shows = cx.update(|w, _| w.find_all("topology-show"));
    assert_eq!((shows.len(), detail.groups.len()), (2, 2));
    let lower = shows
        .iter()
        .map(|show| show.bounds().center())
        .max_by(|a, b| a.y.partial_cmp(&b.y).unwrap())
        .unwrap();
    rest(lower, cx);
    finish_frames(cx);
    tap(lower, cx);
    settles(cx, |_| s.core.state().page == AppPage::Manage);
    let manage = s.root.read_with(cx, |s, _| s.features.manage.clone());
    settles(cx, |cx| {
        manage.read_with(cx, |m, _| m.snapshot.connection == detail.groups[1].rows[0].connection)
    });
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn a_plain_forward_goes_on_at_the_firewall(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockTunnelScene::Topology);
    let to = spot(Spot::Host(s.host("prod-web-02", cx)), cx).center();
    pull(Spot::Host(s.host("test-api-01", cx)), to, cx);
    drop_at(to, cx);
    settles(cx, |_| s.tunnels.form().is_some_and(|form| !form.services.is_empty()));
    let service = TunnelChange::Service { address: None, port: 22 };
    let changes = [TunnelChange::Port { text: "9001".into() }, service, TunnelChange::Via { via: TunnelVia::Plain }];
    changes.into_iter().for_each(|change| s.tunnels.edit(change));
    settles(cx, |_| s.tunnels.form().is_some_and(|form| form.can_continue));
    click(cx, "tunnel-next");
    settles(cx, |_| s.core.state().page == AppPage::Manage);
    let manage = s.root.read_with(cx, |s, _| s.features.manage.clone());
    let entry = s.id("test-api-01");
    settles(cx, |cx| {
        manage.read_with(cx, |m, _| m.snapshot.connection == entry && m.section() == ManageSection::Firewall)
    });
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn a_host_that_is_not_saved_is_read_out_as_no_button(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockTunnelScene::Topology);
    s.delete("nas-home");
    let stranger = |graph: &Graph| graph.shown.hosts.iter().position(|host| host.connection.is_none());
    settles(cx, |cx| s.see(cx, stranger).is_some());
    let at = s.see(cx, stranger).unwrap();
    let place = spot(Spot::Host(at), cx);
    let role = |place: Bounds<Pixels>, cx: &mut VisualTestContext| {
        let items = cx.update(|w, _| w.find_all_by_role(gpui_kit::Role::ListItem));
        items.iter().any(|item| item.bounds() == place)
    };
    assert!(role(place, cx));
    let known = spot(Spot::Host(s.host("prod-web-01", cx)), cx);
    assert!(!role(known, cx));
    tap(place.center(), cx);
    assert_eq!(s.chosen(), None);
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn a_narrow_toolbar_keeps_the_switch_longest(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockTunnelScene::Topology);
    let bounds = |id: ElementId, cx: &mut VisualTestContext| cx.update(|w, _| w.try_find(id).map(|item| item.bounds()));
    for mode in [2usize, 0] {
        cx.simulate_resize(size(px(1700.), px(900.)));
        finish_frames(cx);
        click(cx, ("overview-view", mode));
        let (mut steps, mut start) = (vec![], None);
        for width in (960..=1700).rev().step_by(20) {
            cx.simulate_resize(size(px(width as f32), px(900.)));
            finish_frames(cx);
            let area = cx.debug_bounds("dock-center").unwrap();
            let import = bounds("overview-import".into(), cx);
            let switch = bounds(("overview-view", 0usize).into(), cx);
            let more = bounds("ui-more".into(), cx);
            let batch = bounds("overview-batch".into(), cx).unwrap();
            let new = bounds("overview-new".into(), cx).unwrap();
            let filter = bounds(("overview-filter", 3usize).into(), cx);
            let last = more.or(bounds("refresh-hosts".into(), cx)).unwrap();
            assert!(last.right() <= area.right() - px(15.), "{width}: {last:?} {area:?}");
            if let Some(filter) = filter {
                let first = bounds(("overview-filter", 0usize).into(), cx).unwrap().left() - area.left();
                assert_eq!(*start.get_or_insert(first), first, "{width}: the title gives way");
                let next = switch.unwrap_or(batch);
                assert!(filter.right() < next.left(), "{width}: {filter:?} {next:?}");
            }
            assert!(batch.right() < new.left());
            let step = (import.is_some(), switch.is_some(), filter.is_some());
            if steps.last() != Some(&step) {
                steps.push(step)
            }
        }
        assert!(steps.starts_with(&[(true, true, true), (false, true, true), (false, false, true)]), "{steps:?}");
    }
    shutdown(&s.root, cx)
}

#[test]
fn a_line_on_its_way_starts_at_the_old_place_and_ends_at_the_new_one() {
    let at = |x: f32, y: f32| TopologyPoint { x, y };
    let line = |points: &[f32]| TopologyLine {
        start: at(0., points[0]),
        curves: (1..)
            .zip(&points[1..])
            .map(|(i, y)| TopologyCurve {
                c1: at(i as f32, *y),
                c2: at(i as f32, *y),
                to: at(i as f32 * 100., *y),
            })
            .collect(),
        arrows: vec![TopologyArrow {
            tip: at((points.len() - 1) as f32 * 100. + 9., points[points.len() - 1]),
            right: true,
        }],
        dots: vec![at(0., points[0])],
    };
    let plan = |points: &[f32]| TopologyPlan {
        lines: vec![line(points)],
        ..TopologyPlan::default()
    };
    let (old, new) = (plan(&[0., 20.]), plan(&[50., 60., 70.]));
    let first = &between(&old, &new, 0.).lines[0];
    assert_eq!((first.start, first.curves.last().unwrap().to), (at(0., 0.), at(100., 20.)));
    assert_eq!((first.dots[0], first.arrows[0].tip), (at(0., 0.), at(109., 20.)));
    assert_eq!(between(&old, &new, 1.), new);
}
