use super::{
    desktops::{Cards, columns, height, in_view, note, title},
    desktops_shot::{count, done},
    *,
};
use crate::{
    bridge::draw,
    shell::{
        Shell,
        tests::{assert_static, click, open, shutdown},
    },
    shot::{finish_frames, press, settles},
    ui::right_press,
};
use futures::executor::block_on;
use gpui_kit::{
    Bounds, Image, ImageFormat, Modifiers, Pixels, RenderImage, TestAppContext, VisualTestContext, WindowVisibility, point, size,
    test::{TestQueryExt as _, TestWindowExt as _},
};
use rokan_app::{
    app::{App as Core, AppPage},
    backend::mock::{MockDesktopScene as Scene, MockScenario, method},
    desktops::{DesktopAccess, DesktopSettings, DesktopState},
    hosts::{HostAction, HostStatus},
    settings::OverviewMode,
};
use std::sync::Arc;

struct Stage {
    root: Entity<Store>,
    shell: Entity<Shell>,
    core: Arc<Core>,
}

impl Stage {
    fn new(cx: &mut TestAppContext, scene: Scene) -> (Self, &mut VisualTestContext) {
        let (root, shell, cx) = open(cx, MockScenario::Overview);
        cx.update(|w, _| w.activate_window());
        let core = root.read_with(cx, |s, _| s.core().clone());
        for host in block_on(core.mock_desktops(scene)).unwrap() {
            core.sessions().connect(host);
        }
        core.hosts().select_host(None);
        let s = Self { root, shell, core };
        settles(cx, |cx| {
            if s.core.state().page != AppPage::Overview {
                s.core.navigate(AppPage::Overview);
                return false;
            }
            let ready = |cards: &Cards| cards.rows.len() == count(scene) && done(cards);
            s.table(cx)
                .read_with(cx, |table, cx| table.cards.as_ref().is_some_and(|cards| ready(cards.read(cx))))
        });
        (s, cx)
    }

    fn table(&self, cx: &VisualTestContext) -> Entity<HostsView> {
        self.shell.read_with(cx, |s, _| s.hosts().clone())
    }

    fn cards(&self, cx: &VisualTestContext) -> Entity<Cards> {
        self.table(cx).read_with(cx, |table, _| table.cards.clone()).unwrap()
    }

    fn see<T>(&self, cx: &VisualTestContext, look: impl FnOnce(&Cards) -> T) -> T {
        self.cards(cx).read_with(cx, |cards, _| look(cards))
    }

    fn chosen(&self) -> Option<String> {
        self.core.hosts().state().selected.map(|row| row.name)
    }

    fn images(&self, cx: &VisualTestContext) -> Vec<Arc<RenderImage>> {
        self.see(cx, |cards| cards.pictures.values().filter_map(|picture| picture.image.clone()).collect())
    }

    fn at(&self, name: &str, cx: &VisualTestContext) -> usize {
        self.see(cx, |cards| cards.rows.iter().position(|row| row.name == name)).unwrap()
    }
}

fn bounds(name: String, cx: &mut VisualTestContext) -> Option<Bounds<Pixels>> {
    cx.debug_bounds(name.leak())
}

fn tap(name: String, cx: &mut VisualTestContext) {
    let at = bounds(name, cx).unwrap().center();
    cx.simulate_click(at, Modifiers::none());
    finish_frames(cx)
}

fn kept(images: &[Arc<RenderImage>], cx: &mut VisualTestContext) -> usize {
    cx.update(|w, _| images.iter().filter(|image| w.has_image_atlas_entry(image)).count())
}

#[test]
fn columns_follow_the_width() {
    for (width, count) in [(896., 3), (684., 2), (1392., 5), (300., 1), (120., 1)] {
        assert_eq!(columns(width, width, 320., 1.).0, count, "{width}");
        assert_eq!(columns(width * 1.5, width * 1.5, 480., 1.5).0, count, "{width} at 150%");
    }
    for (full, counts) in [(1200., [4, 3]), (900., [3, 2]), (1392., [5, 3]), (720., [2, 1])] {
        let [alone, beside] = [full, full - 320.].map(|room| columns(room, full, 320., 1.));
        assert_eq!(
            ([alone.0, beside.0], alone.1),
            (counts, beside.1),
            "the inspector takes columns, not width: {full}"
        );
    }
    assert_eq!(columns(200., 1200., 320., 1.), (1, 168.));
}

#[gpui_kit::test]
fn choosing_a_card_moves_none_and_a_click_beside_them_chooses_none(cx: &mut TestAppContext) {
    let (s, cx) = Stage::new(cx, Scene::Mixed);
    cx.simulate_resize(size(px(1440.), px(1400.)));
    finish_frames(cx);
    let cards = |cx: &mut VisualTestContext| [0, 1].map(|i| bounds(format!("desktop-card-{i}"), cx).unwrap());
    let before = cards(cx);
    for blank in ["hosts-blank", "desktop-cards"] {
        tap("desktop-card-1".into(), cx);
        assert!(s.chosen().is_some());
        assert_eq!(cards(cx), before);
        let area = bounds(blank.into(), cx).unwrap();
        cx.simulate_click(area.bottom_left() + point(px(4.), px(-4.)), Modifiers::none());
        finish_frames(cx);
        assert_eq!(s.chosen(), None, "{blank}");
    }
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn a_double_click_opens_the_card_that_was_clicked_first(cx: &mut TestAppContext) {
    let (s, cx) = Stage::new(cx, Scene::Mixed);
    let position = bounds("desktop-card-0".into(), cx).unwrap().center();
    tap("desktop-card-0".into(), cx);
    let clicked = bounds("desktop-card-1".into(), cx).unwrap().center();
    cx.simulate_click(clicked, Modifiers::none());
    let first = s.core.hosts().state().selected.unwrap().id;
    let (button, modifiers) = (gpui_kit::MouseButton::Left, Modifiers::none());
    cx.simulate_event(gpui_kit::MouseDownEvent {
        position,
        modifiers,
        button,
        click_count: 2,
        first_mouse: false,
    });
    cx.simulate_event(gpui_kit::MouseUpEvent {
        position,
        modifiers,
        button,
        click_count: 2,
    });
    settles(cx, |_| s.core.state().page == AppPage::Terminal);
    let sessions = s.core.sessions().state();
    let opened = sessions.sessions.iter().find(|v| Some(&v.id) == sessions.focused.as_ref()).unwrap();
    assert!(matches!(&opened.target, rokan_app::sessions::SessionTarget::Ssh { connection, .. } if *connection == first));
    shutdown(&s.root, cx)
}

#[test]
fn the_table_keeps_its_share() {
    for (cards, table, room, expected) in [
        (300., 0., 800., 300.),
        (2000., 0., 800., 800.),
        (2000., 200., 800., 600.),
        (2000., 3000., 800., 440.),
        (300., 3000., 800., 300.),
    ] {
        assert_eq!(height(cards, table, room), expected, "{cards} {table} {room}");
    }
}

#[test]
fn the_rows_in_view_follow_the_offset() {
    let (row, gap) = (100., 10.);
    for room in [0., 90., 330.] {
        for top in (-40..900).step_by(5).map(|top| top as f32) {
            let shows = |i: &usize| (*i as f32) * (row + gap) < top + room && (*i as f32) * (row + gap) + row > top;
            let expected: Vec<_> = (0..20).filter(shows).collect();
            assert_eq!(in_view(top, room, row, gap).collect::<Vec<_>>(), expected, "{top} {room}");
        }
    }
}

#[gpui_kit::test]
fn no_cards_without_windows_hosts(cx: &mut TestAppContext) {
    let (root, shell, cx) = open(cx, MockScenario::Overview);
    draw(cx);
    assert!(shell.read_with(cx, |s, cx| s.hosts().read(cx).cards.is_none()));
    assert!(cx.debug_bounds("desktop-cards").is_none());
    let core = root.read_with(cx, |s, _| s.core().clone());
    for row in core.hosts().rows(0, 3).rows {
        core.hosts().select_host(Some(row.id));
        finish_frames(cx);
    }
    assert_eq!(core.mock_calls(method::DESKTOP_SETTINGS.into()), 0);
    shell.update_in(cx, |s, w, cx| {
        s.hosts()
            .update(cx, |table, cx| table.open_columns(gpui_kit::point(px(600.), px(102.)), false, w, cx))
    });
    finish_frames(cx);
    assert!(cx.debug_bounds("overview-columns-panel").is_some());
    assert!(cx.update(|w, _| w.try_find_by_label(&t("desktop-cards-option")).is_none()));
    shutdown(&root, cx)
}

#[gpui_kit::test]
fn the_option_for_cards_stands_above_the_columns(cx: &mut TestAppContext) {
    let (s, cx) = Stage::new(cx, Scene::Mixed);
    s.table(cx)
        .update_in(cx, |table, w, cx| table.open_columns(gpui_kit::point(px(600.), px(102.)), false, w, cx));
    finish_frames(cx);
    let label = gpui_kit::SharedString::from(t("desktop-cards-option"));
    let panel = cx.debug_bounds("overview-columns-panel").unwrap();
    for shown in [0, 3] {
        let (option, column) = cx.update(|w, _| {
            let column = w.find_all_by_role(gpui_kit::Role::CheckBox)[0].bounds();
            (w.find(label.clone()).bounds(), column)
        });
        assert!(panel.contains(&option.origin) && option.bottom() < column.top(), "{option:?} {column:?}");
        click(cx, label.clone());
        settles(cx, |_| s.core.hosts().state().desktops == shown);
        finish_frames(cx);
    }
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn the_title_of_the_cards_opens_the_columns(cx: &mut TestAppContext) {
    for scene in [Scene::Only, Scene::Mixed] {
        let (s, cx) = Stage::new(cx, scene);
        let listed = scene == Scene::Mixed;
        let panel = |cx: &mut VisualTestContext| cx.debug_bounds("overview-columns-panel");
        let boxes = |cx: &mut VisualTestContext| cx.update(|w, _| w.find_all_by_role(gpui_kit::Role::CheckBox).len());
        let says = |key: &str, cx: &mut VisualTestContext| cx.update(|w, _| w.try_find_by_label(&t(key)).is_some());
        assert_eq!(cx.debug_bounds("hosts-header-name").is_some(), listed);
        let title = cx.update(|w, _| w.find("desktops-toggle").bounds());
        right_press(title.center(), cx);
        finish_frames(cx);
        let open = panel(cx).unwrap();
        assert!((open.origin - title.center()).magnitude() <= 1., "{open:?} {title:?}");
        assert!(says("desktop-cards-option", cx) && says("ui-columns-grouped", cx));
        assert_eq!(says("ui-columns-reset", cx), listed);
        if listed {
            assert!(boxes(cx) > 6)
        } else {
            let column = |id: &str| {
                let state = s.core.hosts().state();
                state.columns.into_iter().find(|c| c.id == id).unwrap().title
            };
            for id in ["os", "cpu", "memory", "disk", "latency"] {
                assert!(cx.update(|w, _| w.try_find_by_label(&column(id)).is_some()), "{id}")
            }
            assert_eq!((boxes(cx), says("ui-host-size-columns", cx)), (6, false));
            assert!(cx.update(|w, _| w.try_find((gpui_kit::ElementId::from("cpu"), "grip")).is_none()));
            let cards = |id: &str, cx: &mut VisualTestContext| (0..3).filter(|i| bounds(format!("desktop-{id}-{i}"), cx).is_some()).count();
            let measured = cards("cpu", cx);
            assert!(measured > 0 && cards("memory", cx) == measured);
            click(cx, gpui_kit::SharedString::from(column("cpu")));
            settles(cx, |cx| cards("cpu", cx) == 0);
            assert_eq!(cards("memory", cx), measured);
        }
        press("escape", cx);
        assert_eq!(panel(cx), None);
        for _ in 0..40 {
            if cx.update(|w, _| w.find("desktops-toggle").focused()) == Some(true) {
                break;
            }
            press("tab", cx);
        }
        for key in ["shift-f10", "menu"] {
            press(key, cx);
            let open = panel(cx).unwrap();
            assert!((open.origin - title.bottom_left()).magnitude() <= 13., "{open:?} {title:?}");
            assert!(!s.core.hosts().state().desktops_collapsed);
            press("escape", cx);
            assert_eq!(panel(cx), None);
            assert_eq!(cx.update(|w, _| w.find("desktops-toggle").focused()), Some(true));
        }
        press("menu", cx);
        press("tab", cx);
        press("space", cx);
        settles(cx, |_| s.core.hosts().state().desktops == 0);
        finish_frames(cx);
        assert!(cx.debug_bounds("hosts-header-name").is_some());
        assert!(boxes(cx) > 1 && says("ui-columns-reset", cx));
        press("escape", cx);
        assert_eq!(panel(cx), None);
        let table = s.table(cx);
        assert!(cx.update(|w, cx| table.read(cx).focus.is_focused(w)), "the title is gone");
        shutdown(&s.root, cx)
    }
}

struct Words(Entity<Store>, usize);
impl Render for Words {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let text = "Windows 10 1809 ".repeat(self.1);
        let text = text.trim_end().to_owned();
        ui::vstack(0.)
            .debug_selector(|| "words".into())
            .w(px(200.))
            .items_center()
            .text_center()
            .line_height(px(20.))
            .child(title(text.clone()).debug_selector(|| "title".into()))
            .child(note(text, false, self.0.read(cx).theme()).debug_selector(|| "note".into()))
    }
}

#[gpui_kit::test]
fn long_words_wrap_in_the_card(cx: &mut TestAppContext) {
    let (root, _, cx) = open(cx, MockScenario::Overview);
    let store = root.clone();
    let (view, words) = cx.add_window_view(|_, _| Words(store, 1));
    for (repeat, lines) in [(1, (1., 1.)), (40, (2., 3.))] {
        view.update(words, |view, cx| {
            view.1 = repeat;
            cx.notify()
        });
        draw(words);
        let [room, title, note] = ["words", "title", "note"].map(|id| words.debug_bounds(id).unwrap());
        assert_eq!((title.size.height, note.size.height), (px(20. * lines.0), px(16. * lines.1)), "{repeat}");
        for line in [title, note] {
            assert!(line.left() >= room.left() && line.right() <= room.right(), "{line:?} {room:?}");
        }
    }
    root.read_with(words, |s, _| s.core().shutdown())
}

#[gpui_kit::test]
fn only_visible_cards_are_shown(cx: &mut TestAppContext) {
    let (s, cx) = Stage::new(cx, Scene::Many);
    let first = s.see(cx, |cards| cards.shown.clone());
    assert!(!first.is_empty() && first.len() < 20, "{}", first.len());
    assert!(s.see(cx, |cards| cards.rows.iter().map(|row| &row.id).take(first.len()).eq(&first)));
    let old = s.images(cx);
    assert_eq!((old.len(), kept(&old, cx)), (first.len(), first.len()));
    let at = bounds("desktop-card-0".into(), cx).unwrap().center();
    crate::bridge::scroll(cx, at, 0., -4000.);
    settles(cx, |cx| {
        s.see(cx, |cards| cards.shown.last() == cards.rows.last().map(|row| &row.id) && done(cards))
    });
    s.see(cx, |cards| {
        assert!(!cards.shown.contains(&first[0]) && cards.shown.len() < 20);
        assert!(cards.pictures.keys().all(|host| cards.shown.contains(host)));
    });
    let gone: Vec<_> = old.into_iter().filter(|image| !s.images(cx).iter().any(|kept| kept.id == image.id)).collect();
    assert!(!gone.is_empty() && kept(&gone, cx) == 0);
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn hiding_drops_the_pictures(cx: &mut TestAppContext) {
    let (s, cx) = Stage::new(cx, Scene::Mixed);
    let cards = s.cards(cx);
    let back = |s: &Stage, cx: &mut VisualTestContext| {
        settles(cx, |cx| {
            s.table(cx).read_with(cx, |table, cx| table.cards.as_ref().is_some_and(|c| done(c.read(cx))))
        })
    };
    type Act = fn(&Stage, bool, &mut VisualTestContext);
    let ways: [(&str, Act); 5] = [
        ("window", |_, on, cx| {
            cx.simulate_visibility_change(if on { WindowVisibility::Visible } else { WindowVisibility::Hidden })
        }),
        ("fold", |s, _, _| s.core.hosts().toggle_desktops()),
        ("page", |s, on, _| s.core.navigate(if on { AppPage::Overview } else { AppPage::Settings })),
        ("mode", |s, on, cx| {
            let mode = if on { OverviewMode::List } else { OverviewMode::Matrix };
            s.table(cx).update(cx, |table, cx| table.show_mode(mode, cx))
        }),
        ("panel", |s, on, cx| {
            let dock = s.shell.read_with(cx, |s, _| s.dock().unwrap().clone());
            dock.update(cx, |dock, cx| {
                dock.maximized = !on;
                cx.notify()
            });
            assert_eq!(cx.update(|w, cx| dock.read(cx).center_visible(w, cx)), on);
        }),
    ];
    for (way, act) in ways {
        let old = s.images(cx);
        assert!(!old.is_empty(), "{way}");
        act(&s, false, cx);
        settles(cx, |_| s.core.desktops().snapshot().is_empty());
        assert_eq!(kept(&old, cx), 0, "{way}");
        if way != "mode" {
            assert!(cards.read_with(cx, |cards, _| cards.shown.is_empty()
                && cards.pictures.values().all(|picture| picture.image.is_none())));
        }
        act(&s, true, cx);
        back(&s, cx);
    }
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn a_late_decode_is_dropped(cx: &mut TestAppContext) {
    let (s, cx) = Stage::new(cx, Scene::Mixed);
    let cards = s.cards(cx);
    let host = s.see(cx, |cards| cards.rows[s.at("office-pc", cx)].id.clone());
    let shown = s.see(cx, |cards| cards.pictures[&host].image.clone()).unwrap();
    let late = swatch(cx);
    cards.update(cx, |cards, cx| cards.decoded(host.clone(), "older".into(), Some(late.clone()), cx));
    let now = s.see(cx, |cards| cards.pictures[&host].image.clone()).unwrap();
    assert_eq!(now.id, shown.id);
    s.core.hosts().toggle_desktops();
    settles(cx, |cx| s.see(cx, |cards| cards.shown.is_empty()));
    cards.update(cx, |cards, cx| cards.decoded(host.clone(), "older".into(), Some(late), cx));
    assert!(s.see(cx, |cards| cards.pictures.values().all(|picture| picture.image.is_none())));
    shutdown(&s.root, cx)
}

fn swatch(cx: &mut VisualTestContext) -> Arc<RenderImage> {
    let drawing = br#"<svg xmlns="http://www.w3.org/2000/svg" width="4" height="4"><path d="M0 0h4v4H0z"/></svg>"#;
    let renderer = cx.update(|_, cx| cx.svg_renderer());
    Image::from_bytes(ImageFormat::Svg, drawing.to_vec()).to_image_data(renderer).unwrap()
}

#[gpui_kit::test]
fn replaced_pictures_leave_the_atlas(cx: &mut TestAppContext) {
    let (s, cx) = Stage::new(cx, Scene::Mixed);
    let cards = s.cards(cx);
    let host = s.see(cx, |cards| cards.rows[s.at("office-pc", cx)].id.clone());
    let swaps: Vec<_> = (0..100)
        .map(|_| {
            let next = swatch(cx);
            cards.update(cx, |cards, cx| {
                let id = cards.card(&host).unwrap().picture.as_ref().unwrap().id.clone();
                cards.decoded(host.clone(), id, Some(next.clone()), cx)
            });
            draw(cx);
            next
        })
        .collect();
    assert_eq!((kept(&swaps[..99], cx), kept(&swaps[99..], cx)), (0, 1));
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn arrows_move_in_the_grid(cx: &mut TestAppContext) {
    let (s, cx) = Stage::new(cx, Scene::Many);
    tap("desktop-card-0".into(), cx);
    let across = (0..20)
        .filter(|i| bounds(format!("desktop-card-{i}"), cx).is_some_and(|b| b.top() == bounds("desktop-card-0".into(), cx).unwrap().top()))
        .count();
    assert!(across > 1);
    let name = |i: usize| s.see(cx, |cards| cards.rows[i].name.clone());
    let names: Vec<_> = (0..20).map(name).collect();
    for (key, at) in [
        ("right", 1),
        ("down", 1 + across),
        ("left", across),
        ("up", 0),
        ("up", 0),
        ("left", 0),
        ("end", 19),
        ("right", 19),
        ("down", 19),
        ("home", 0),
    ] {
        press(key, cx);
        assert_eq!(s.chosen().as_ref(), Some(&names[at]), "{key}");
        assert!(bounds(format!("desktop-card-{at}"), cx).is_some(), "{key}");
    }
    let focus = s.see(cx, |cards| cards.focus.row().clone());
    let tabs = |cx: &mut VisualTestContext| {
        press("tab", cx);
        cx.update(|w, _| w.try_find("desktop-terminal").is_some_and(|tool| tool.focused() == Some(true)))
    };
    assert!(tabs(cx), "the next stop is a button of the card");
    press("shift-tab", cx);
    assert!(cx.update(|w, _| focus.is_focused(w)));
    press("delete", cx);
    assert!(s.shell.read_with(cx, |s, _| s.sheet.is_some()));
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn one_selection_across_cards_and_table(cx: &mut TestAppContext) {
    let (s, cx) = Stage::new(cx, Scene::Mixed);
    let table = s.table(cx);
    let picked = |cx: &VisualTestContext| table.read_with(cx, |table, _| table.selection.len());
    let row = s.core.hosts().rows(0, 1).rows.remove(0);
    tap("host-row-0".into(), cx);
    assert_eq!((s.chosen(), picked(cx)), (Some(row.name.clone()), 1));
    tap("desktop-card-1".into(), cx);
    let card = s.see(cx, |cards| cards.rows[1].name.clone());
    assert_eq!((s.chosen(), picked(cx)), (Some(card.clone()), 0));
    let all: Vec<_> = s.core.hosts().visible_ids(s.core.hosts().state().revision).unwrap();
    let unique: std::collections::HashSet<_> = all.iter().collect();
    assert_eq!((all.len(), all.len() as u32), (unique.len(), s.core.hosts().state().total));
    s.table(cx).update(cx, |table, cx| table.show_mode(OverviewMode::Matrix, cx));
    finish_frames(cx);
    s.table(cx).update(cx, |table, cx| table.show_mode(OverviewMode::List, cx));
    settles(cx, |_| s.core.hosts().state().desktops == 3);
    finish_frames(cx);
    assert_eq!((s.chosen(), picked(cx)), (Some(card), 0));
    tap("host-row-0".into(), cx);
    assert_eq!((s.chosen(), picked(cx)), (Some(row.name), 1));
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn every_state_has_its_text(cx: &mut TestAppContext) {
    let (s, cx) = Stage::new(cx, Scene::States);
    cx.simulate_resize(size(px(1800.), px(2400.)));
    settles(cx, |cx| s.see(cx, |cards| cards.shown.len() == 15 && done(cards)));
    for (name, title) in [
        ("pc-loading", "desktop-loading"),
        ("pc-locked", "desktop-locked"),
        ("pc-no-user", "desktop-no-user"),
        ("pc-other-user", "desktop-other-user"),
        ("pc-stopped", "desktop-stopped"),
        ("pc-off", "desktop-off"),
        ("pc-no-agent", "desktop-needs-agent"),
        ("pc-failed", "desktop-failed"),
        ("pc-old-agent", "manage-needs-update"),
        ("pc-agent-stopped", "desktop-agent-stopped"),
        ("pc-newer-agent", "desktop-agent-newer"),
    ] {
        let at = s.at(name, cx);
        assert!(bounds(format!("desktop-tile-{at}"), cx).is_some(), "{name}");
        let tile = s
            .see(cx, |cards| cards.desktops.tile(cards.card(&cards.rows[at].id).cloned(), cards.rows[at].clone()))
            .unwrap();
        assert_eq!(tile.title, t(title), "{name}");
    }
    let show = |name: &str, cx: &mut VisualTestContext| s.core.hosts().select_host(Some(s.see(cx, |cards| cards.rows[s.at(name, cx)].id.clone())));
    show("pc-no-agent", cx);
    settles(cx, |cx| cx.update(|w, _| w.try_find("monitor-agent-install").is_some()));
    assert!(cx.debug_bounds("monitor-needs-agent-detail").is_none());
    assert!(cx.debug_bounds("detail-desktop").is_none(), "nothing to say of the desktop");
    show("pc-live", cx);
    settles(cx, |cx| cx.debug_bounds("value-desktop-user").is_some());
    assert!(cx.debug_bounds("detail-desktop").is_some());
    let live = s.at("pc-live", cx);
    assert!(bounds(format!("desktop-picture-{live}"), cx).is_some() && bounds(format!("desktop-tile-{live}"), cx).is_none());
    let offline = s.at("pc-offline", cx);
    assert!(bounds(format!("desktop-tile-{offline}"), cx).is_some());
    let refused = |name: &str| s.see(cx, |cards| cards.card(&cards.rows[s.at(name, cx)].id).unwrap().state);
    assert!(matches!(refused("pc-standard-user"), DesktopState::NeedsAgent { refusal: Some(_) }));
    assert!(matches!(refused("pc-old-windows"), DesktopState::NeedsAgent { refusal: Some(_) }));
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn keys_act_on_the_host_in_the_inspector(cx: &mut TestAppContext) {
    let (s, cx) = Stage::new(cx, Scene::Mixed);
    let table = s.table(cx);
    let picked = |cx: &VisualTestContext| table.read_with(cx, |table, _| table.selection.values().cloned().collect::<Vec<_>>());
    let [first, second, third] = [0, 1, 2].map(|i| s.core.hosts().rows(i, 1).rows.remove(0));
    let status = |id: &str| s.core.hosts().row(id.to_owned()).map(|row| row.status);
    let show = |id: &str, cx: &mut VisualTestContext| {
        s.core.hosts().select_host(Some(id.to_owned()));
        settles(cx, |cx| {
            s.root.read_with(cx, |s, _| s.hosts().selected.as_ref().is_some_and(|row| row.id == id))
        });
    };
    tap("host-row-0".into(), cx);
    assert_eq!(picked(cx), std::slice::from_ref(&first.id));
    show(&s.see(cx, |cards| cards.rows[1].id.clone()), cx);
    assert!(picked(cx).is_empty());
    for key in ["delete", "enter"] {
        press(key, cx);
        assert!(s.shell.read_with(cx, |s, _| s.sheet.is_none()), "{key}");
        assert_eq!(
            (s.core.state().page, status(&first.id)),
            (AppPage::Overview, Some(first.status.clone())),
            "{key}"
        );
    }
    tap("host-row-0".into(), cx);
    show(&second.id, cx);
    assert_eq!(picked(cx), std::slice::from_ref(&second.id));
    press("delete", cx);
    click(cx, "dialog-confirm");
    settles(cx, |_| status(&second.id).is_none());
    assert!(status(&first.id).is_some());
    show(&third.id, cx);
    let sessions = || s.core.sessions().state().sessions.len();
    let before = sessions();
    press("enter", cx);
    settles(cx, |_| sessions() == before + 1);
    assert_ne!(status(&third.id), Some(third.status));
    assert_eq!(status(&first.id), Some(first.status));
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn a_chosen_host_stays_chosen_when_cards_come_and_go(cx: &mut TestAppContext) {
    let (s, cx) = Stage::new(cx, Scene::Mixed);
    block_on(s.core.hosts().set_grouped(false)).unwrap();
    finish_frames(cx);
    let table = s.table(cx);
    let actions = s.root.read_with(cx, |s, _| s.overview.clone());
    let picked = |cx: &VisualTestContext| table.read_with(cx, |table, _| table.selection.clone().into_iter().collect::<Vec<_>>());
    let last = s.core.hosts().state().shown - 1;
    let host = s.core.hosts().rows(last, 1).rows.remove(0);
    let card = s.see(cx, |cards| cards.rows[1].clone());
    for (row, carded) in [(host, false), (card, true)] {
        if carded {
            tap("desktop-card-1".into(), cx)
        } else {
            table.update(cx, |table, cx| table.select(last, false, false, cx))
        }
        for batch in [false, true] {
            for rows in [true, false] {
                if batch && rows {
                    actions.update_in(cx, |a, w, cx| a.start_batch("", w, cx))
                } else if batch {
                    actions.update(cx, |a, cx| a.exit_batch(cx))
                } else {
                    s.core.settings().set_desktop_cards(!rows);
                }
                settles(cx, |cx| s.root.read_with(cx, |s, _| s.hosts().desktops == if rows { 0 } else { 3 }));
                assert_eq!(s.chosen().as_ref(), Some(&row.name), "{batch} {rows}");
                let ids = s.core.hosts().visible_ids(s.core.hosts().state().revision).unwrap();
                let at = ids.iter().position(|id| *id == row.id).unwrap() as u32;
                let expected = if carded && !rows { vec![] } else { vec![(at, row.id.clone())] };
                assert_eq!(picked(cx), expected, "{} {batch} {rows}", row.name);
            }
        }
    }
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn opening_a_terminal_keeps_the_connection(cx: &mut TestAppContext) {
    let (s, cx) = Stage::new(cx, Scene::Mixed);
    let host = s.see(cx, |cards| cards.rows[s.at("office-pc", cx)].id.clone());
    let status = || s.core.hosts().row(host.clone()).unwrap().status;
    s.core.disconnect_host(host.clone());
    settles(cx, |_| status() == HostStatus::Idle);
    assert!(s.core.mock_hold("open_ssh_terminal".into()));
    let session = s.core.sessions().connect(host.clone());
    let waits = || status() == HostStatus::Connecting { session: session.clone() };
    crate::bridge::wait_until(cx, |_| waits());
    s.core.navigate(AppPage::Overview);
    let sessions = || s.core.sessions().state().sessions.len();
    let count = sessions();
    let actions = s.root.read_with(cx, |s, _| s.overview.clone());
    actions.update_in(cx, |a, w, cx| a.perform(HostAction::OpenTerminal, vec![host.clone()], w, cx));
    finish_frames(cx);
    assert!(waits(), "{:?}", status());
    assert_eq!(
        (s.core.state().page, sessions(), s.core.sessions().state().focused),
        (AppPage::Terminal, count, Some(session.clone()))
    );
    s.core.mock_release("open_ssh_terminal".into());
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn connecting_from_a_card_opens_no_terminal(cx: &mut TestAppContext) {
    let (s, cx) = Stage::new(cx, Scene::Mixed);
    let at = s.at("office-pc", cx);
    let host = s.see(cx, |cards| cards.rows[at].id.clone());
    let status = || s.core.hosts().row(host.clone()).unwrap().status;
    let connected = |cx: &VisualTestContext| s.root.read_with(cx, |s, _| crate::status_bar::StatusBar::counts(s).0);
    let before = connected(cx);
    s.core.disconnect_host(host.clone());
    settles(cx, |cx| status() == HostStatus::Idle && connected(cx) == before - 1);
    let sessions = s.core.sessions().state().sessions.len();
    let card = bounds(format!("desktop-card-{at}"), cx).unwrap();
    let connect = cx.update(|w, _| {
        let buttons = w
            .find_all_by_label(&t("ui-host-action-connect"))
            .into_iter()
            .map(|button| button.bounds().center());
        buttons.into_iter().find(|center| card.contains(center)).unwrap()
    });
    cx.simulate_click(connect, Modifiers::none());
    settles(cx, |cx| status() == HostStatus::Connected { sessions: 0 } && connected(cx) == before);
    settles(cx, |cx| s.see(cx, |cards| cards.card(&host).is_some_and(|card| card.picture.is_some())));
    assert_eq!((s.core.state().page, s.core.sessions().state().sessions.len()), (AppPage::Overview, sessions));
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn a_refused_login_is_edited_not_repeated(cx: &mut TestAppContext) {
    let (s, cx) = Stage::new(cx, Scene::Mixed);
    let mut row = s.see(cx, |cards| cards.rows[s.at("office-pc", cx)].clone());
    row.status = HostStatus::LoginFailed { reason: "denied".into() };
    let sessions = || s.core.sessions().state().sessions.len();
    let count = sessions();
    let actions = s.root.read_with(cx, |s, _| s.overview.clone());
    actions.update_in(cx, |a, w, cx| a.terminal(row, w, cx));
    settles(cx, |_| s.core.editor().state().open);
    assert_eq!((s.core.state().page, sessions()), (AppPage::Overview, count));
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn card_keys_need_a_chosen_card(cx: &mut TestAppContext) {
    let (s, cx) = Stage::new(cx, Scene::Mixed);
    let copy = if cfg!(target_os = "macos") { "cmd-c" } else { "ctrl-c" };
    tap("host-row-0".into(), cx);
    let (row, sessions) = (s.chosen(), s.core.sessions().state().sessions.len());
    let focus = s.see(cx, |cards| cards.focus.row().clone());
    cx.update(|w, cx| focus.focus(w, cx));
    for key in ["enter", "delete", copy, "shift-f10"] {
        press(key, cx);
        finish_frames(cx);
        assert!(
            s.shell.read_with(cx, |s, _| s.sheet.is_none()) && cx.debug_bounds("host-menu").is_none(),
            "{key}"
        );
        assert!(cx.read_from_clipboard().is_none(), "{key}");
        assert_eq!(
            (s.chosen(), s.core.state().page, s.core.sessions().state().sessions.len()),
            (row.clone(), AppPage::Overview, sessions),
            "{key}"
        );
    }
    press("right", cx);
    assert_eq!(s.chosen(), Some(s.see(cx, |cards| cards.rows[0].name.clone())));
    press(copy, cx);
    assert!(cx.read_from_clipboard().is_some());
    press("shift-f10", cx);
    finish_frames(cx);
    assert!(cx.debug_bounds("host-menu").is_some());
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn a_hidden_host_stays_chosen_and_is_found_again(cx: &mut TestAppContext) {
    let (s, cx) = Stage::new(cx, Scene::Mixed);
    let (hosts, table) = (s.core.hosts(), s.table(cx));
    let actions = s.root.read_with(cx, |s, _| s.overview.clone());
    let office = s.see(cx, |cards| cards.rows[s.at("office-pc", cx)].clone());
    let group = hosts.command_targets().into_iter().find(|host| host.id == office.id).unwrap().group;
    let check = |found: bool, step: &str, cx: &mut VisualTestContext| {
        finish_frames(cx);
        assert_eq!(s.chosen().as_ref(), Some(&office.name), "{step}");
        let picked = table.read_with(cx, |table, _| table.selection.values().cloned().collect::<Vec<_>>());
        assert_eq!(picked, if found { vec![office.id.clone()] } else { vec![] }, "{step}");
    };
    let rows = |on: bool, cx: &mut VisualTestContext| {
        s.core.settings().set_desktop_cards(!on);
        settles(cx, |cx| s.root.read_with(cx, |s, _| s.hosts().desktops == if on { 0 } else { 3 }));
    };
    rows(true, cx);
    hosts.set_query("render-01".into());
    finish_frames(cx);
    hosts.select_host(Some(office.id.clone()));
    check(false, "chosen while it is filtered out", cx);
    hosts.set_query(String::new());
    check(true, "no filter", cx);
    hosts.set_query("render-01".into());
    check(false, "filtered out", cx);
    hosts.set_query(String::new());
    check(true, "no filter again", cx);
    hosts.toggle_section(group.clone());
    check(false, "folded", cx);
    hosts.toggle_section(group.clone());
    check(true, "unfolded", cx);
    hosts.toggle_section(group);
    rows(false, cx);
    check(false, "a card", cx);
    actions.update_in(cx, |a, w, cx| a.start_batch("", w, cx));
    settles(cx, |cx| s.root.read_with(cx, |s, _| s.hosts().desktops == 0));
    check(false, "a batch with the group folded", cx);
    actions.update(cx, |a, cx| a.exit_batch(cx));
    settles(cx, |cx| s.root.read_with(cx, |s, _| s.hosts().desktops == 3));
    check(false, "a card again", cx);
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn installing_from_a_card_selects_it(cx: &mut TestAppContext) {
    let (s, cx) = Stage::new(cx, Scene::States);
    cx.simulate_resize(size(px(1800.), px(2400.)));
    settles(cx, |cx| s.see(cx, |cards| cards.shown.len() == 15 && done(cards)));
    tap("desktop-card-0".into(), cx);
    for name in ["pc-no-agent", "pc-old-agent"] {
        let at = s.at(name, cx);
        let card = bounds(format!("desktop-card-{at}"), cx).unwrap();
        let action = cx.update(|w, _| {
            let all = gpui_kit::test::TestQueryExt::find_all_by_role(w, gpui_kit::Role::Button);
            all.into_iter()
                .map(|e| e.bounds())
                .find(|b| card.contains(&b.center()) && b.center().y < card.center().y && b.center().x < card.right() - px(80.))
        });
        cx.simulate_click(action.unwrap().center(), Modifiers::none());
        finish_frames(cx);
        assert_eq!(s.chosen().as_deref(), Some(name));
    }
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn tools_appear_with_focus(cx: &mut TestAppContext) {
    let (s, cx) = Stage::new(cx, Scene::Mixed);
    let at = s.at("render-01", cx);
    let shown = |cx: &mut VisualTestContext| {
        finish_frames(cx);
        bounds(format!("desktop-tools-{at}"), cx).is_some()
    };
    assert!(at != 0 && !shown(cx));
    let place = bounds(format!("desktop-card-{at}"), cx).unwrap().center();
    cx.simulate_mouse_move(place, None, Modifiers::none());
    assert!(shown(cx));
    cx.simulate_mouse_move(gpui_kit::point(px(1.), px(1.)), None, Modifiers::none());
    assert!(!shown(cx));
    s.cards(cx).update(cx, |cards, cx| cards.select(at, cx));
    assert!(shown(cx));
    let focus = s.see(cx, |cards| cards.focus.row().clone());
    cx.update(|w, cx| focus.focus(w, cx));
    press("tab", cx);
    assert_eq!(cx.update(|w, _| w.find("desktop-terminal").focused()), Some(true));
    let row = s.see(cx, |cards| cards.rows[at].clone());
    right_press(place, cx);
    finish_frames(cx);
    assert!(cx.debug_bounds("host-menu").is_some());
    click(cx, "ui-host-action-disconnect");
    settles(cx, |_| s.core.hosts().row(row.id.clone()).is_some_and(|row| row.status == HostStatus::Idle));
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn the_monitor_badge_steps_through_the_monitors(cx: &mut TestAppContext) {
    let (s, cx) = Stage::new(cx, Scene::Mixed);
    let at = s.at("office-pc", cx);
    let host = s.see(cx, |cards| cards.rows[at].id.clone());
    s.cards(cx).update(cx, |cards, cx| cards.select(at, cx));
    finish_frames(cx);
    let monitor = |cx: &VisualTestContext| s.see(cx, |cards| cards.card(&host).unwrap().picture.as_ref().unwrap().monitor);
    let first = monitor(cx);
    let place = bounds(format!("desktop-card-{at}"), cx).unwrap().center();
    cx.simulate_mouse_move(place, None, Modifiers::none());
    finish_frames(cx);
    click(cx, "next-monitor");
    settles(cx, |cx| monitor(cx) != first && s.see(cx, done));
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn reduced_motion_has_no_fade(cx: &mut TestAppContext) {
    let (s, cx) = Stage::new(cx, Scene::Mixed);
    cx.update(|_, cx| gpui_kit::base::set_reduce_motion_preference(gpui_kit::base::ReduceMotionPreference::Reduce, cx));
    draw(cx);
    let place = bounds("desktop-card-1".into(), cx).unwrap().center();
    cx.simulate_mouse_move(place, None, Modifiers::none());
    draw(cx);
    assert!(bounds("desktop-tools-1".into(), cx).is_some());
    s.core.hosts().toggle_desktops();
    settles(cx, |cx| s.see(cx, |cards| cards.shown.is_empty()));
    assert!(bounds("desktop-card-1".into(), cx).is_none());
    assert_static(cx);
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn a_batch_lists_every_host_until_its_window_closes(cx: &mut TestAppContext) {
    let (s, cx) = Stage::new(cx, Scene::Mixed);
    let actions = s.root.read_with(cx, |s, _| s.overview.clone());
    let cards = |cx: &mut VisualTestContext| {
        finish_frames(cx);
        (s.core.hosts().state().desktops, s.table(cx).read_with(cx, |table, _| table.cards.is_some()))
    };
    type End = fn(&mut actions::Actions, &mut Context<actions::Actions>);
    for end in [actions::Actions::exit_batch as End, actions::Actions::reset] {
        actions.update_in(cx, |a, w, cx| a.start_batch("", w, cx));
        assert_eq!(cards(cx), (0, false));
        let state = s.core.hosts().state();
        assert_eq!(state.shown, state.total);
        actions.update(cx, end);
        assert_eq!(cards(cx), (3, true));
    }
    actions.update_in(cx, |a, w, cx| a.start_batch("", w, cx));
    assert_eq!(cards(cx), (0, false));
    let Stage { root, shell, core } = s;
    drop(shell);
    cx.update(|w, _| w.remove_window());
    cx.run_until_parked();
    assert_eq!(core.hosts().state().desktops, 3);
    root.read_with(cx, |s, _| s.core().shutdown())
}

#[gpui_kit::test]
fn the_inspector_shows_the_desktop(cx: &mut TestAppContext) {
    let (s, cx) = Stage::new(cx, Scene::Mixed);
    let host = s.see(cx, |cards| cards.rows[s.at("office-pc", cx)].id.clone());
    s.core.hosts().select_host(Some(host.clone()));
    settles(cx, |cx| cx.debug_bounds("desktop-preview").is_some());
    let [desktop, resources] = ["detail-desktop", "detail-resources"].map(|id| cx.debug_bounds(id).unwrap().top());
    assert!(desktop < resources);
    for id in ["value-desktop-user", "value-desktop-monitor-1", "value-desktop-monitor-2"] {
        assert!(cx.debug_bounds(id).is_some(), "{id}");
    }
    assert!(cx.debug_bounds("detail-containers").is_none(), "Windows hosts have no containers");
    let label = gpui_kit::SharedString::from(t("desktop-preview-setting"));
    assert!(s.settings(&host).unwrap().preview == Some(true));
    assert!(s.core.mock_hold(method::SET_DESKTOP_PREVIEW.into()));
    click(cx, label.clone());
    settles(cx, |cx| cx.update(|w, _| w.find(label.clone()).checked() == Some(false)));
    cx.update(|w, cx| w.click(label.clone(), cx));
    assert_eq!(s.settings(&host).unwrap().preview, Some(false), "it cannot be changed while it is saved");
    s.core.mock_release(method::SET_DESKTOP_PREVIEW.into());
    settles(cx, |_| {
        s.settings(&host).is_some_and(|settings| settings.preview == Some(false) && !settings.saving)
    });
    assert_eq!(s.core.mock_calls(method::SET_DESKTOP_PREVIEW.into()), 1);
    cx.simulate_visibility_change(WindowVisibility::Hidden);
    assert_eq!(s.settings(&host), None, "it is not read behind a hidden window");
    cx.simulate_visibility_change(WindowVisibility::Visible);
    settles(cx, |_| s.settings(&host).is_some_and(|settings| settings.preview == Some(false)));
    let linux = s.core.hosts().rows(0, 1).rows.remove(0);
    s.core.hosts().select_host(Some(linux.id));
    settles(cx, |cx| cx.debug_bounds("detail-desktop").is_none());
    assert_eq!(s.settings(&host), None, "nor out of sight");
    shutdown(&s.root, cx)
}

impl Stage {
    fn host(&self, name: &str, cx: &VisualTestContext) -> String {
        self.see(cx, |cards| cards.rows[self.at(name, cx)].id.clone())
    }

    fn set_access(&self, host: &str, allowed: bool, stopped_at: Option<u64>) {
        assert!(self.core.mock_desktop_access(host.into(), DesktopAccess { allowed, stopped_at }));
    }

    fn settings(&self, host: &str) -> Option<DesktopSettings> {
        self.core.desktops().settings(host.into())
    }

    fn access(&self, host: &str) -> Option<DesktopAccess> {
        self.settings(host).filter(|settings| !settings.saving)?.access
    }
}

fn ai_switch(cx: &mut VisualTestContext) -> Option<(bool, bool)> {
    let label = gpui_kit::SharedString::from(t("desktop-ai-setting"));
    let switch = cx.update(|w, _| w.try_find(label))?;
    Some((switch.checked() == Some(true), switch.disabled() != Some(true)))
}

const STOPPED: Option<u64> = Some(1_765_000_000);

#[gpui_kit::test]
fn a_stopped_host_offers_to_allow_again(cx: &mut TestAppContext) {
    let (s, cx) = Stage::new(cx, Scene::Mixed);
    let host = s.host("office-pc", cx);
    s.set_access(&host, false, STOPPED);
    s.core.hosts().select_host(Some(host.clone()));
    settles(cx, |cx| cx.debug_bounds("desktop-ai").is_some());
    let [preview, ai] = ["desktop-preview", "desktop-ai"].map(|id| cx.debug_bounds(id).unwrap());
    assert!(preview.bottom() < ai.top());
    assert_eq!(ai_switch(cx), None);
    click(cx, "desktop-ai-allow");
    settles(cx, |cx| ai_switch(cx) == Some((true, true)));
    let allowed = DesktopAccess {
        allowed: true,
        stopped_at: None,
    };
    assert_eq!(s.access(&host), Some(allowed));
    click(cx, gpui_kit::SharedString::from(t("desktop-ai-setting")));
    settles(cx, |cx| ai_switch(cx) == Some((false, true)));
    assert_eq!(s.access(&host), Some(DesktopAccess::default()));
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn a_change_that_fails_goes_back(cx: &mut TestAppContext) {
    let (s, cx) = Stage::new(cx, Scene::Mixed);
    for (name, allowed, stopped_at) in [("office-pc", false, None), ("render-01", true, None), ("home-pc", false, STOPPED)] {
        let host = s.host(name, cx);
        s.set_access(&host, allowed, stopped_at);
        s.core.hosts().select_host(Some(host.clone()));
        let before = |cx: &mut VisualTestContext| match stopped_at {
            None => ai_switch(cx) == Some((allowed, true)),
            Some(_) => cx.update(|w, _| w.try_find("desktop-ai-allow").is_some()),
        };
        settles(cx, before);
        assert!(cx.debug_bounds("desktop-settings-error").is_none(), "{name}");
        assert!(s.core.mock_hold(method::ALLOW_DESKTOP_USE.into()));
        s.core.mock_fail_next(method::ALLOW_DESKTOP_USE.into());
        match stopped_at {
            None => click(cx, gpui_kit::SharedString::from(t("desktop-ai-setting"))),
            Some(_) => click(cx, "desktop-ai-allow"),
        }
        settles(cx, |cx| ai_switch(cx) == Some((!allowed, false)));
        s.core.mock_release(method::ALLOW_DESKTOP_USE.into());
        settles(cx, |cx| before(cx) && cx.debug_bounds("desktop-settings-error").is_some());
        assert_eq!(s.access(&host), Some(DesktopAccess { allowed, stopped_at }), "{name}");
    }
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn a_failed_reading_is_told_beside_the_old_values(cx: &mut TestAppContext) {
    let (s, cx) = Stage::new(cx, Scene::Mixed);
    let host = s.host("office-pc", cx);
    s.core.hosts().select_host(Some(host));
    settles(cx, |cx| ai_switch(cx) == Some((false, true)));
    s.core.mock_fail_next(method::DESKTOP_SETTINGS.into());
    settles(cx, |cx| cx.debug_bounds("desktop-settings-error").is_some());
    assert_eq!(ai_switch(cx), Some((false, true)));
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn a_change_that_fails_after_another_host_was_chosen_is_a_message(cx: &mut TestAppContext) {
    let (s, cx) = Stage::new(cx, Scene::Mixed);
    let [office, render] = ["office-pc", "render-01"].map(|name| s.host(name, cx));
    s.core.hosts().select_host(Some(office.clone()));
    settles(cx, |cx| ai_switch(cx) == Some((false, true)));
    assert!(s.core.mock_hold(method::ALLOW_DESKTOP_USE.into()));
    s.core.mock_fail_next(method::ALLOW_DESKTOP_USE.into());
    click(cx, gpui_kit::SharedString::from(t("desktop-ai-setting")));
    s.core.hosts().select_host(Some(render));
    settles(cx, |cx| s.settings(&office).is_none() && ai_switch(cx) == Some((false, true)));
    assert!(cx.debug_bounds("toast").is_none());
    s.core.mock_release(method::ALLOW_DESKTOP_USE.into());
    settles(cx, |cx| cx.debug_bounds("toast").is_some());
    assert!(cx.debug_bounds("desktop-settings-error").is_none());
    assert_eq!(s.core.desktops().take_failure(), None);
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn a_new_connection_asks_the_host_again(cx: &mut TestAppContext) {
    let (s, cx) = Stage::new(cx, Scene::Mixed);
    let host = s.host("office-pc", cx);
    s.core.hosts().select_host(Some(host.clone()));
    settles(cx, |cx| ai_switch(cx) == Some((false, true)));
    s.core.disconnect_host(host.clone());
    settles(cx, |cx| ai_switch(cx).is_none());
    s.set_access(&host, true, None);
    s.core.sessions().connect(host);
    settles(cx, |cx| {
        if s.core.state().page != AppPage::Overview {
            s.core.navigate(AppPage::Overview);
        }
        ai_switch(cx) == Some((true, true))
    });
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn a_new_agent_is_asked(cx: &mut TestAppContext) {
    let (s, cx) = Stage::new(cx, Scene::States);
    let host = s.host("pc-no-agent", cx);
    s.set_access(&host, true, None);
    s.core.hosts().select_host(Some(host.clone()));
    finish_frames(cx);
    assert_eq!(ai_switch(cx), None);
    block_on(s.core.monitor().install_agent(host)).unwrap();
    settles(cx, |cx| ai_switch(cx) == Some((true, true)));
    shutdown(&s.root, cx)
}
