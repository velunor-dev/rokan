use super::*;
use crate::{
    bridge::{draw, poll_until, wait_until},
    shell::{
        Shell,
        tests::{assert_static, click, open, shutdown},
    },
    shot::{finish_frames, settles},
};
use futures::executor::block_on;
use gpui_kit::{
    Focusable as _, Modifiers, TestAppContext, VisualTestContext, WindowVisibility,
    base::input::InputState,
    test::{TestEventExt as _, TestQueryExt as _, TestWindowExt as _},
};
use rokan_app::{
    app::{App as Core, AppPage},
    backend::mock::{MockLatencyScene, MockScenario},
    hosts::HostAction,
    settings::{MonitorWidget, OverviewMode, WidgetStyle},
};

struct Scene {
    root: Entity<Store>,
    shell: Entity<Shell>,
    core: Arc<Core>,
    latency: Arc<Latency>,
}

impl Scene {
    fn new(cx: &mut TestAppContext, scene: MockLatencyScene) -> (Self, &mut VisualTestContext) {
        let (root, shell, cx) = open(cx, MockScenario::Overview);
        cx.update(|w, _| w.activate_window());
        let core = root.read_with(cx, |s, _| s.core().clone());
        assert!(block_on(core.mock_latency(scene)));
        let latency = core.latency();
        (Self { root, shell, core, latency }, cx)
    }

    fn id(&self, name: &str) -> String {
        let rows = self.core.hosts().rows(0, 100).rows;
        rows.into_iter().find(|row| row.name == name).unwrap().id
    }

    fn panel(&self, name: &str, cx: &mut VisualTestContext) -> String {
        let id = self.id(name);
        self.core.sessions().connect(id.clone());
        self.core.navigate(AppPage::Terminal);
        appears(cx, |cx| exists("monitor-targets", cx));
        poll_until(|| {
            draw(cx);
            !self.latency.panel(id.clone()).loading
        });
        click(cx, "monitor-targets");
        finish_frames(cx);
        appears(cx, |cx| cx.debug_bounds("latency-section").is_some());
        finish_frames(cx);
        id
    }

    fn lock(&self) {
        block_on(self.core.set_password(None, "temporary-password".into())).unwrap();
        block_on(self.core.lock())
    }

    fn sheet<T: 'static>(&self, cx: &mut TestAppContext) -> Option<Entity<T>> {
        self.shell.read_with(cx, |s, _| s.sheet.clone()?.downcast::<T>().ok())
    }
}

fn exists(id: impl Into<ElementId>, cx: &mut VisualTestContext) -> bool {
    let id = id.into();
    cx.update(|w, _| w.try_find(id).is_some())
}

fn appears(cx: &mut VisualTestContext, shown: impl Fn(&mut VisualTestContext) -> bool) {
    poll_until(|| {
        draw(cx);
        shown(cx)
    })
}

fn width(selector: &'static str, cx: &mut VisualTestContext) -> f32 {
    cx.debug_bounds(selector).unwrap().size.width.into()
}

#[gpui_kit::test]
fn targets_are_read_while_their_section_shows(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockLatencyScene::Boards);
    let id = s.panel("prod-web-01", cx);
    let claimed = |on: bool| s.latency.mock_claims() == if on { vec![id.clone()] } else { vec![] };
    assert!(claimed(true));
    for (visibility, on) in [(WindowVisibility::Hidden, false), (WindowVisibility::Visible, true)] {
        cx.simulate_visibility_change(visibility);
        draw(cx);
        assert!(claimed(on));
    }
    click(cx, "monitor-targets");
    settles(cx, |_| claimed(false));
    click(cx, "monitor-targets");
    settles(cx, |_| claimed(true));
    s.core.navigate(AppPage::Overview);
    settles(cx, |_| claimed(false));
    s.core.navigate(AppPage::Terminal);
    settles(cx, |_| claimed(true));
    s.lock();
    settles(cx, |_| claimed(false));
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn a_target_opens_below_its_row(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockLatencyScene::Boards);
    let id = s.panel("prod-web-01", cx);
    let rows = s.latency.panel(id.clone()).rows;
    assert_eq!(rows.len(), 4);
    let height = |i: usize, cx: &mut VisualTestContext| {
        let name: &'static str = ["latency-row-0", "latency-row-1", "latency-row-2", "latency-row-3"][i];
        cx.debug_bounds(name).unwrap()
    };
    let m = s.root.read_with(cx, |s, _| s.theme().metrics.clone());
    assert_eq!(f32::from(height(0, cx).size.height), m.h24);
    assert_eq!(width("latency-spark-0", cx), 56. * m.scale);
    click(cx, ("latency-row", rows[0].id));
    finish_frames(cx);
    let chart = cx.debug_bounds("latency-chart").unwrap();
    assert_eq!((chart.size.width, f32::from(chart.size.height)), (height(0, cx).size.width, m.chart_height));
    assert!(height(1, cx).top() >= cx.debug_bounds("latency-facts").unwrap().bottom());
    assert!(cx.update(|w, _| w.find(("latency-row", rows[0].id)).expanded()) == Some(true));

    for key in ["down", "down", "enter"] {
        cx.update(|w, cx| w.press(key, cx));
        draw(cx)
    }
    finish_frames(cx);
    let open = || s.latency.panel(id.clone()).expanded.map(|detail| detail.id);
    assert_eq!(open(), Some(rows[2].id));
    finish_frames(cx);
    assert_eq!(height(0, cx).bottom(), height(1, cx).top());
    assert!(cx.debug_bounds("latency-chart").unwrap().top() > height(2, cx).bottom());
    click(cx, ("latency-row", rows[2].id));
    finish_frames(cx);
    assert_eq!(open(), None);
    assert!(cx.debug_bounds("latency-chart").is_none());
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn the_arrows_bring_a_row_into_view(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockLatencyScene::Full);
    let id = s.panel("prod-web-01", cx);
    let rows = s.latency.panel(id).rows;
    assert_eq!(rows.len(), 32);
    click(cx, ("latency-row", rows[0].id));
    let (first, last) = ("latency-row-0", "latency-row-31");
    for (key, row) in [("down", last), ("up", first)] {
        for _ in 1..rows.len() {
            cx.update(|w, cx| w.press(key, cx));
            draw(cx)
        }
        draw(cx);
        let [panel, row] = ["monitor-panel", row].map(|area| cx.debug_bounds(area).unwrap());
        assert!(row.top() >= panel.top() && row.bottom() <= panel.bottom(), "{key} {row:?} {panel:?}");
    }
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn the_button_of_an_empty_list_takes_the_focus(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockLatencyScene::Boards);
    let id = s.panel("prod-web-01", cx);
    let rows = s.latency.panel(id.clone()).rows;
    click(cx, ("latency-row", rows[0].id));
    for (i, row) in rows.iter().enumerate() {
        s.latency.delete(id.clone(), row.id).unwrap();
        s.latency.confirm_delete(id.clone(), row.id);
        settles(cx, |_| s.latency.panel(id.clone()).count as usize == rows.len() - 1 - i);
    }
    appears(cx, |cx| exists("latency-first", cx));
    draw(cx);
    assert_eq!(cx.update(|w, _| w.find("latency-first").focused()), Some(true));
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn the_chart_reads_the_point_under_the_pointer_and_the_keys(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockLatencyScene::Boards);
    let id = s.panel("prod-web-01", cx);
    let row = s.latency.panel(id.clone()).rows[0].id;
    click(cx, ("latency-row", row));
    finish_frames(cx);
    let chart = cx.debug_bounds("latency-chart").unwrap();
    let last = s.latency.panel(id.clone()).expanded.unwrap().chart.points.len() - 1;
    let value = |cx: &mut VisualTestContext| {
        draw(cx);
        cx.debug_bounds("latency-reading").map(|bounds| bounds.left())
    };
    assert_eq!(value(cx), None);
    let at = |part: f32| gpui_kit::point(chart.left() + chart.size.width * part, chart.center().y);
    cx.simulate_mouse_move(at(0.1), None, Modifiers::none());
    assert!(value(cx).unwrap() > at(0.1).x);
    cx.simulate_mouse_move(at(0.9), None, Modifiers::none());
    assert!(value(cx).unwrap() < at(0.9).x);
    cx.simulate_mouse_move(chart.origin - gpui_kit::point(px(0.), px(40.)), None, Modifiers::none());
    assert_eq!(value(cx), None);

    cx.simulate_accessibility_activation();
    let mut stops = 0;
    while cx.update(|w, _| w.find("latency-chart").focused()) != Some(true) {
        cx.simulate_keystrokes("tab");
        draw(cx);
        stops += 1;
        assert!(stops < 60)
    }
    let said = |cx: &mut VisualTestContext| {
        draw(cx);
        cx.update(|w, _| {
            let tree: serde_json::Value = serde_json::from_str(&w.debug_a11y_tree_json().unwrap()).unwrap();
            let nodes = tree["nodes"].as_object().unwrap();
            let node = nodes
                .values()
                .find(|node| node["aria"]["role"] == "Slider" && node["aria"]["label"] == "prod-db-01");
            node.unwrap()["aria"]["value"].as_str().map(str::to_owned)
        })
    };
    let mut spoken = |keys: &str| {
        cx.simulate_keystrokes(keys);
        said(cx)
    };
    let text = |point: usize| {
        let reading = Latency::hover(&s.latency, id.clone(), point as u32).unwrap();
        let facts = reading.facts.iter().map(|fact| format!("{} {}", fact.label, fact.value.text));
        std::iter::once(reading.time.clone()).chain(facts).collect::<Vec<_>>().join(", ")
    };
    assert_eq!(spoken("left"), Some(text(last)));
    assert_eq!(spoken("left left right"), Some(text(last - 1)));
    assert_eq!(spoken("escape"), None);
    assert!(spoken("left").is_some());
    assert_eq!(spoken("tab"), None, "without the focus");
    assert!(spoken("shift-tab left").is_some());
    s.latency.set_range(id.clone(), LatencyRange::Day);
    settles(cx, |_| s.latency.panel(id.clone()).expanded.is_some_and(|detail| !detail.loading));
    assert_eq!(said(cx), None, "of another range");
    assert_static(cx);
    shutdown(&s.root, cx)
}

fn enter(input: &Entity<InputState>, text: &str, cx: &mut VisualTestContext) {
    cx.update(|w, cx| {
        input.update(cx, |input, cx| {
            input.focus(w, cx);
            input.select_all(w, cx)
        });
    });
    draw(cx);
    cx.simulate_input(text);
    draw(cx)
}

#[gpui_kit::test]
fn the_form_takes_a_host_or_an_address(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockLatencyScene::Boards);
    let id = s.panel("prod-web-02", cx);
    let before = s.latency.panel(id.clone()).count;
    click(cx, "latency-add");
    finish_frames(cx);
    let dialog = s.sheet::<form::Dialog>(cx).unwrap();
    let input = |i: usize, cx: &mut VisualTestContext| dialog.read_with(cx, |d, _| d.inputs[i].clone());
    let value = |i: usize, cx: &mut VisualTestContext| {
        let input = input(i, cx);
        cx.update(|_, cx| ui::input_value(&input, cx).to_string())
    };
    let off = |cx: &mut VisualTestContext| cx.update(|w, _| w.find("latency-save").disabled());
    assert_eq!(off(cx), Some(true));
    let host = s.id("test-worker-01");
    dialog.update_in(cx, |d, w, cx| d.edit(LatencyFormChange::Choose { connection: host.clone() }, w, cx));
    click(cx, ("latency-method", 1usize));
    assert_eq!((value(2, cx).as_str(), off(cx)), ("22", None), "the port follows the host");
    assert!(cx.debug_bounds("latency-ssh").is_some());

    dialog.update_in(cx, |d, w, cx| d.type_address(w, cx));
    draw(cx);
    let address = input(0, cx);
    assert!(cx.update(|w, cx| address.focus_handle(cx).is_focused(w)));
    enter(&address, "203.0.113.999", cx);
    assert!(cx.debug_bounds("field-error").is_none(), "no error while typing");
    enter(&input(2, cx), "443", cx);
    let name = input(1, cx);
    enter(&name, &"n".repeat(80), cx);
    cx.update(|w, cx| address.update(cx, |input, cx| input.focus(w, cx)));
    draw(cx);
    assert_eq!(value(1, cx), "n".repeat(64), "as the core has it");
    enter(&name, " ", cx);
    assert!(cx.debug_bounds("field-error").is_some());
    assert_eq!(off(cx), Some(true));
    enter(&address, "203.0.113.9", cx);
    assert_eq!(off(cx), None);
    cx.update(|w, cx| w.press("enter", cx));
    poll_until(|| {
        finish_frames(cx);
        s.sheet::<form::Dialog>(cx).is_none()
    });
    let panel = s.latency.panel(id);
    assert_eq!(panel.count, before + 1);
    assert_eq!(panel.rows.last().unwrap().name, "203.0.113.9:443");
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn a_form_that_saves_waits_for_the_answer(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockLatencyScene::Boards);
    s.panel("prod-web-02", cx);
    click(cx, "latency-add");
    finish_frames(cx);
    let dialog = s.sheet::<form::Dialog>(cx).unwrap();
    let connection = s.id("nas-home");
    dialog.update_in(cx, |d, w, cx| d.edit(LatencyFormChange::Choose { connection }, w, cx));
    assert!(s.latency.form().unwrap().can_save);
    draw(cx);
    s.core.mock_hold("latency_call".into());
    click(cx, "latency-save");
    finish_frames(cx);
    assert!(s.latency.form().unwrap().saving);
    let labels = s.latency.form().unwrap().labels;
    for label in [&t("ui-cancel"), &t("ui-fw-add"), "TCP", &labels.target] {
        assert_eq!(cx.update(|w, _| w.find_by_label(label).disabled()), Some(true), "{label}");
    }
    assert!(dialog.read_with(cx, |d, cx| d.inputs.iter().all(|input| !input.read(cx).is_editable())));
    assert!(s.core.tray().state().busy);
    cx.update(|w, cx| {
        w.press("escape", cx);
        crate::shell::close_with_tray(true, w, cx)
    });
    finish_frames(cx);
    assert!(s.sheet::<form::Dialog>(cx).is_some());
    s.lock();
    settles(cx, |_| s.latency.form().is_none());
    assert!(s.sheet::<form::Dialog>(cx).is_none());
    s.core.mock_release("latency_call".into());
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn a_target_is_deleted_after_the_question(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockLatencyScene::Boards);
    let id = s.panel("prod-web-01", cx);
    let rows = s.latency.panel(id.clone()).rows;
    click(cx, ("latency-row", rows[2].id));
    finish_frames(cx);
    for (answer, count) in [("dialog-cancel", 4), ("dialog-confirm", 3)] {
        click(cx, "latency-delete");
        finish_frames(cx);
        click(cx, answer);
        poll_until(|| {
            finish_frames(cx);
            s.latency.panel(id.clone()).count == count
        });
    }
    assert!(!exists(("latency-row", rows[2].id), cx));
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn several_hosts_are_monitored_mutually(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockLatencyScene::Boards);
    assert!(block_on(s.core.mock_overview()));
    let hosts = ["prod-web-01", "prod-web-02", "test-api-01"].map(|name| s.id(name));
    let actions = s.root.read_with(cx, |s, _| s.overview.clone());
    actions.update_in(cx, |a, w, cx| a.perform(HostAction::MonitorLatency, hosts.to_vec(), w, cx));
    finish_frames(cx);
    assert!(s.sheet::<mutual::Dialog>(cx).is_some());
    poll_until(|| {
        draw(cx);
        s.latency.mutual().unwrap().can_start
    });
    draw(cx);
    assert!(exists(("latency-direction", 5usize), cx));
    s.core.mock_fail_next("latency_call".into());
    click(cx, "dialog-confirm");
    let failed = |row: &LatencyDirection| row.state == LatencyDirectionState::Failed;
    settles(cx, |_| s.latency.mutual().is_some_and(|mutual| !mutual.busy && mutual.rows.iter().any(failed)));
    assert!(cx.debug_bounds("latency-reason").is_some());
    s.core.mock_hold("latency_call".into());
    click(cx, "dialog-confirm");
    finish_frames(cx);
    assert!(s.latency.mutual().unwrap().busy);
    assert_eq!(cx.update(|w, _| w.find("dialog-cancel").disabled()), Some(true));
    cx.update(|w, cx| w.press("escape", cx));
    finish_frames(cx);
    assert!(s.sheet::<mutual::Dialog>(cx).is_some());
    s.core.mock_release("latency_call".into());
    poll_until(|| {
        finish_frames(cx);
        s.sheet::<mutual::Dialog>(cx).is_none()
    });
    assert!(s.latency.mutual().is_none());
    shutdown(&s.root, cx)
}

impl Scene {
    fn matrix(&self, cx: &mut VisualTestContext) -> Entity<matrix::Matrix> {
        assert!(block_on(self.core.mock_overview()));
        poll_until(|| {
            self.core.navigate(AppPage::Overview);
            draw(cx);
            exists("overview-batch", cx)
        });
        click(cx, ("overview-view", 1usize));
        poll_until(|| {
            finish_frames(cx);
            exists(("latency-start", 0usize), cx) && {
                let ids = self.core.hosts().state();
                let shown = self.latency.matrix(self.core.hosts().visible_ids(ids.revision).unwrap_or_default());
                shown.rows.iter().flat_map(|row| &row.cells).all(|cell| cell.state != LatencyCellState::Loading)
            }
        });
        finish_frames(cx);
        self.shell.read_with(cx, |s, cx| s.hosts().read(cx).matrix.clone()).unwrap()
    }
}

#[gpui_kit::test]
fn the_matrix_keeps_its_names_in_place_and_draws_what_shows(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockLatencyScene::Many);
    let matrix = s.matrix(cx);
    assert_eq!(s.latency.mock_claims(), ["matrix"]);
    let scale = s.root.read_with(cx, |s, _| s.theme().metrics.scale);
    assert_eq!(width("latency-start-0", cx), 176. * scale);
    assert_eq!(width("latency-end-0", cx), 120. * scale);
    let [name, end, cell] = ["latency-start-1", "latency-end-2", "latency-cell-1-2"].map(|name| cx.debug_bounds(name).unwrap());
    assert_eq!((cell.left(), cell.right()), (end.left(), end.right()));
    assert_eq!((cell.top(), cell.bottom()), (name.top(), name.bottom()));
    cx.simulate_resize(gpui_kit::size(px(960.), px(600.)));
    finish_frames(cx);
    let start = cx.debug_bounds("latency-start-0").unwrap();
    assert!(cx.debug_bounds("latency-end-11").is_none());
    let area = matrix.read_with(cx, |m, _| m.scroll.bounds());
    crate::bridge::scroll(cx, area.center(), -5000., 0.);
    draw(cx);
    assert_eq!(cx.debug_bounds("latency-start-0").unwrap().origin, start.origin);
    assert!(cx.debug_bounds("latency-end-11").unwrap().right() <= area.right());
    assert!(cx.debug_bounds("latency-end-0").is_none());
    crate::bridge::scroll(cx, area.center(), 0., -5000.);
    draw(cx);
    assert!(cx.debug_bounds("latency-start-0").is_none());
    assert_eq!(cx.debug_bounds("latency-end-11").unwrap().top(), area.top());
    s.core.navigate(AppPage::Terminal);
    settles(cx, |_| s.latency.mock_claims().is_empty());
    assert_static(cx);
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn the_matrix_works_with_the_keys_and_opens_a_card(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockLatencyScene::Boards);
    let matrix = s.matrix(cx);
    let press = |key: &str, cx: &mut VisualTestContext| {
        cx.update(|w, cx| w.press(key, cx));
        draw(cx)
    };
    click(cx, ("latency-start", 1usize));
    let second = matrix.read_with(cx, |m, _| m.shown.rows[1].clone());
    wait_until(cx, |cx| {
        s.root.read_with(cx, |s, _| {
            s.hosts().selected.as_ref().map(|host| host.id.clone()) == Some(second.connection.clone())
        })
    });
    let at = |cx: &mut VisualTestContext| matrix.read_with(cx, |m, _| (m.at.0, m.column()));
    for (key, place) in [("right", (1, 1)), ("right", (1, 3)), ("up", (0, 0)), ("down", (1, 3)), ("right", (1, 4))] {
        press(key, cx);
        assert_eq!(at(cx), place, "{key}");
    }
    let card = |cx: &mut VisualTestContext| {
        finish_frames(cx);
        cx.debug_bounds("latency-card").map(|card| card.size.width)
    };
    press("enter", cx);
    let scale = s.root.read_with(cx, |s, _| s.theme().metrics.scale);
    assert_eq!(card(cx), Some(px(320. * scale)));
    appears(cx, |cx| cx.debug_bounds("latency-chart").is_some());
    click(cx, ("latency-way", 1usize));
    finish_frames(cx);
    assert!(card(cx).is_some());
    press("escape", cx);
    assert_eq!(card(cx), None);
    press("enter", cx);
    assert!(card(cx).is_some());
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn the_card_follows_its_direction_and_goes_with_its_cell(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockLatencyScene::Boards);
    let matrix = s.matrix(cx);
    let (web, api) = (s.id("prod-web-01"), s.id("test-api-01"));
    let cell = matrix.read_with(cx, |m, _| {
        let place = |id: &str| m.shown.columns.iter().position(|column| column.connection == id).unwrap();
        place(&web) * m.shown.columns.len() + place(&api)
    });
    let open = |cx: &mut VisualTestContext| {
        matrix.update(cx, |m, cx| m.show(web.clone(), api.clone(), cx));
        finish_frames(cx);
        assert_eq!(s.latency.mock_claims(), ["matrix".to_owned(), format!("{web} {api}")]);
    };
    open(cx);
    assert_eq!(cx.update(|w, _| w.find(("latency-cell", cell)).expanded()), Some(true));
    click(cx, ("latency-way", 1usize));
    finish_frames(cx);
    assert_eq!(s.latency.mock_claims(), ["matrix".to_owned(), format!("{api} {web}")]);
    assert_eq!(cx.update(|w, _| w.find(("latency-way", 1usize)).selected()), Some(true));
    click(cx, "latency-card-edit");
    finish_frames(cx);
    assert!(s.latency.form().unwrap().start.contains("test-api-01"));
    click(cx, "latency-cancel");
    finish_frames(cx);

    open(cx);
    s.core.hosts().set_query("web".into());
    settles(cx, |_| s.latency.mock_claims() == ["matrix"]);
    s.core.hosts().set_query(String::new());
    settles(cx, |_| true);
    open(cx);
    let target = s.latency.cell(web.clone(), api.clone()).unwrap().detail.unwrap().id;
    s.latency.delete(web.clone(), target).unwrap();
    s.latency.confirm_delete(web.clone(), target);
    settles(cx, |_| s.latency.mock_claims() == ["matrix"]);
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn the_focus_stays_with_its_hosts(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockLatencyScene::Boards);
    let matrix = s.matrix(cx);
    let place = |cx: &mut VisualTestContext| {
        matrix.read_with(cx, |m, _| {
            let end = m.column().checked_sub(1).map(|j| m.shown.columns[j].name.clone());
            (m.shown.rows[m.at.0].name.clone(), end)
        })
    };
    let asked = |query: &str, rows: usize, cx: &mut VisualTestContext| {
        s.core.hosts().set_query(query.into());
        poll_until(|| {
            finish_frames(cx);
            matrix.read_with(cx, |m, _| m.shown.rows.len() == rows)
        })
    };
    matrix.update(cx, |m, _| {
        let at = |id: &str| m.shown.columns.iter().position(|column| column.name == id).unwrap();
        m.at = (at("prod-web-02"), at("prod-db-01") + 1);
        m.hover = Some((at("prod-web-02"), at("nas-home")));
    });
    asked("203.0.113", 3, cx);
    assert_eq!(place(cx), ("prod-web-02".into(), Some("prod-db-01".into())));
    assert_eq!(matrix.read_with(cx, |m, _| m.hover), None);
    asked("prod-web", 2, cx);
    assert_eq!(place(cx), ("prod-web-02".into(), None));
    asked("203.0.113.31", 1, cx);
    assert_eq!(place(cx).0, "prod-db-01");
    matrix.update(cx, |m, _| m.at = (0, 0));
    asked("prod-", 3, cx);
    matrix.update(cx, |m, _| m.at = (1, 2));
    assert_eq!(place(cx), ("prod-web-02".into(), Some("prod-web-01".into())));
    asked("", 6, cx);
    assert_eq!(place(cx), ("prod-web-02".into(), Some("prod-web-01".into())));
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn a_row_without_cells_has_its_button_for_the_keys(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockLatencyScene::Boards);
    let matrix = s.matrix(cx);
    let press = |key: &str, cx: &mut VisualTestContext| {
        cx.update(|w, cx| w.press(key, cx));
        draw(cx)
    };
    let focused = |id: ElementId, cx: &mut VisualTestContext| cx.update(|w, _| w.find(id).focused()) == Some(true);
    click(cx, ("latency-start", 1usize));
    press("up", cx);
    let repair = ElementId::from(gpui_kit::SharedString::from(format!("latency-repair-{}", s.id("nas-home"))));
    assert!(focused(repair, cx));
    let last = matrix.read_with(cx, |m, _| m.shown.rows.len() - 1);
    let place = cx.update(|w, _| w.find(("latency-connect", last)).bounds());
    cx.simulate_mouse_down(
        place.center() - gpui_kit::point(place.size.width, px(0.)),
        gpui_kit::MouseButton::Left,
        Default::default(),
    );
    draw(cx);
    assert!(focused(("latency-connect", last).into(), cx));
    click(cx, ("latency-start", 0usize));
    for _ in 0..last {
        press("down", cx)
    }
    assert!(focused(("latency-connect", last).into(), cx));
    press("tab", cx);
    matrix.read_with(cx, |m, _| assert_eq!(m.at.0, last));
    assert!(!cx.update(|w, cx| matrix.read(cx).focus().is_focused(w)));

    let worker = s.id("test-worker-01");
    s.core.mock_hold("open_ssh_terminal".into());
    s.core.sessions().connect(worker.clone());
    let label = spoken([t("ui-cancel").as_str(), "test-worker-01"]);
    appears(cx, |cx| {
        s.core.navigate(AppPage::Overview);
        cx.update(|w, _| w.try_find_by_label(&label).is_some())
    });
    s.core.mock_release("open_ssh_terminal".into());
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn the_list_has_the_host_chosen_in_the_matrix(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockLatencyScene::Boards);
    cx.simulate_resize(gpui_kit::size(px(1800.), px(900.)));
    s.matrix(cx);
    click(cx, ("latency-start", 2usize));
    let chosen = |cx: &mut VisualTestContext| s.root.read_with(cx, |s, _| s.hosts().selected.as_ref().map(|host| host.id.clone()));
    let id = s.id("prod-web-02");
    appears(cx, |cx| chosen(cx).as_ref() == Some(&id));
    let list = s.shell.read_with(cx, |s, _| s.hosts().clone());
    for _ in 0..2 {
        click(cx, ("overview-view", 0usize));
        finish_frames(cx);
        assert_eq!(list.read_with(cx, |list, _| list.selected().map(str::to_owned)).as_ref(), Some(&id));
        assert_eq!(chosen(cx).as_ref(), Some(&id));
    }
    click(cx, ("overview-view", 1usize));
    finish_frames(cx);
    click(cx, ("latency-start", 2usize));
    appears(cx, |cx| chosen(cx).as_ref() == Some(&id));
    s.core.hosts().set_query("prod-db".into());
    appears(cx, |cx| {
        list.read_with(cx, |list, cx| list.matrix.as_ref().unwrap().read(cx).shown.rows.len()) == 1
    });
    click(cx, ("overview-view", 0usize));
    s.core.hosts().set_query(String::new());
    appears(cx, |cx| chosen(cx).is_none());
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn the_note_of_an_empty_matrix_is_not_covered(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockLatencyScene::Empty);
    let matrix = s.matrix(cx);
    let apart = |cx: &mut VisualTestContext| {
        let [names, note] = ["latency-names", "latency-note"].map(|area| cx.debug_bounds(area).unwrap());
        assert_eq!(names.bottom(), note.top())
    };
    apart(cx);
    cx.simulate_resize(gpui_kit::size(px(1200.), px(520.)));
    finish_frames(cx);
    matrix.read_with(cx, |m, _| m.scroll.set_offset(gpui_kit::point(px(0.), -m.scroll.max_offset().y)));
    matrix.update(cx, |_, cx| cx.notify());
    finish_frames(cx);
    assert!(matrix.read_with(cx, |m, _| m.scroll.offset().y) < px(0.));
    apart(cx);
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn the_dialogs_keep_their_buttons_in_a_small_window(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockLatencyScene::Many);
    cx.simulate_resize(gpui_kit::size(px(960.), px(600.)));
    let inside = |id: &'static str, cx: &mut VisualTestContext| {
        finish_frames(cx);
        let button = cx.update(|w, _| w.find(id).bounds());
        assert!(button.top() > px(0.) && button.bottom() < px(600.), "{id} {button:?}");
    };
    let hosts = s.core.hosts().rows(0, 100).rows.into_iter().map(|row| row.id).collect::<Vec<_>>();
    cx.update(|w, cx| mutual::open(s.root.clone(), hosts.clone(), w, cx));
    settles(cx, |_| s.latency.mutual().unwrap().reasons.len() > 9);
    inside("dialog-cancel", cx);
    click(cx, "dialog-cancel");
    finish_frames(cx);
    cx.update(|w, cx| form::open(&s.root, &hosts[0], LatencyFormTarget::New, w, cx));
    let dialog = s.sheet::<form::Dialog>(cx).unwrap();
    dialog.update_in(cx, |d, w, cx| {
        use LatencyFormChange::*;
        for change in [Type, Tcp { on: true }, AlertDelay { on: true }] {
            d.edit(change, w, cx)
        }
        for text in ["0", "none"] {
            d.edit(Loss { text: text.into() }, w, cx)
        }
        d.reply(&true, w, cx)
    });
    draw(cx);
    assert!(s.latency.form().unwrap().problems.len() > 2);
    inside("latency-save", cx);
    shutdown(&s.root, cx)
}

fn choose(label: &str, cx: &mut VisualTestContext) {
    cx.update(|w, cx| {
        let item = w.find_by_label(label).bounds().center();
        w.pointer_down(item, gpui_kit::MouseButton::Left, cx);
        w.pointer_up(item, gpui_kit::MouseButton::Left, cx)
    });
    finish_frames(cx)
}

#[gpui_kit::test]
fn the_switch_joins_the_menu_of_a_narrow_toolbar(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockLatencyScene::Boards);
    s.matrix(cx);
    let mode = || s.core.settings().overview_mode();
    assert_eq!(mode(), OverviewMode::Matrix);
    cx.simulate_resize(gpui_kit::size(px(960.), px(600.)));
    finish_frames(cx);
    assert!(!exists(("overview-view", 0usize), cx));
    click(cx, "ui-more");
    finish_frames(cx);
    choose(&t("ui-hosts-list"), cx);
    finish_frames(cx);
    assert_eq!(mode(), OverviewMode::List);
    assert!(cx.debug_bounds("host-row-0").is_some());
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn the_widget_draws_the_chart_of_its_target(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockLatencyScene::Boards);
    let widget = MonitorWidget {
        id: "latency".into(),
        style: WidgetStyle::Line,
    };
    block_on(s.core.settings().set_monitor_widgets(Some(vec![widget]))).unwrap();
    let id = s.panel("prod-web-01", cx);
    click(cx, "monitor-targets");
    finish_frames(cx);
    let targets = s.latency.source(id.clone()).targets;
    assert!(cx.debug_bounds("latency-chart").is_none());
    click(cx, "latency-source");
    finish_frames(cx);
    choose(&targets[3].name, cx);
    assert_eq!(s.latency.source(id.clone()).id, Some(targets[3].id));
    draw(cx);
    appears(cx, |cx| cx.debug_bounds("latency-chart").is_some());
    let edit = |on: bool, cx: &mut VisualTestContext| {
        let monitor = s.root.read_with(cx, |s, _| s.features.monitor.clone());
        monitor.update(cx, |m, cx| {
            m.editing = on;
            cx.notify()
        });
        finish_frames(cx)
    };
    let fixed = |cx: &mut VisualTestContext| cx.update(|w, _| w.find(("widget-style", 0usize)).disabled());
    edit(true, cx);
    assert!(cx.debug_bounds("latency-chart").is_some());
    assert_eq!(fixed(cx), Some(true));
    s.latency.set_source(id.clone(), None);
    appears(cx, |cx| cx.debug_bounds("latency-chart").is_none());
    assert_eq!(fixed(cx), None);
    s.latency.set_source(id.clone(), Some(targets[3].id));
    edit(false, cx);
    s.latency.set_source(id, None);
    appears(cx, |cx| cx.debug_bounds("latency-chart").is_none());
    shutdown(&s.root, cx)
}
