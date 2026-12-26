use super::*;
use crate::{
    bridge::{draw, poll_until},
    shell::{
        Shell,
        tests::{click, open as window, shutdown},
    },
    shot::{finish_frames, press, settles},
};
use futures::executor::block_on;
use gpui_kit::{
    TestAppContext, VisualTestContext,
    base::input::InputState,
    size,
    test::{TestQueryExt as _, TestWindowExt as _},
};
use rokan_app::{
    app::{App as Core, AppPage},
    backend::mock::{MockScenario, MockTunnelScene},
    layout::{LayoutEdit, PageLayout},
    manage::{ManageSection, OrderFailure, OrderStep, StepMark},
};

struct Scene {
    root: Entity<Store>,
    shell: Entity<Shell>,
    core: Arc<Core>,
    tunnels: Arc<Tunnels>,
}

impl Scene {
    fn new<'a>(cx: &'a mut TestAppContext, scene: MockTunnelScene, hosts: &[&str]) -> (Self, &'a mut VisualTestContext) {
        let (root, shell, cx) = window(cx, MockScenario::Overview);
        cx.update(|w, _| w.activate_window());
        let core = root.read_with(cx, |s, _| s.core().clone());
        assert!(block_on(core.mock_tunnels(scene)));
        let tunnels = core.tunnels();
        let s = Self { root, shell, core, tunnels };
        for host in hosts {
            s.core.sessions().connect(s.id(host));
        }
        (s, cx)
    }

    fn id(&self, name: &str) -> String {
        let rows = self.core.hosts().rows(0, 100).rows;
        rows.into_iter().find(|row| row.name == name).unwrap().id
    }

    fn stage(&self) -> TunnelStage {
        self.tunnels.form().unwrap().stage
    }

    fn sheet<T: 'static>(&self, cx: &mut VisualTestContext) -> Option<Entity<T>> {
        self.shell.read_with(cx, |s, _| s.sheet.clone()?.downcast::<T>().ok())
    }

    fn edit(&self, change: TunnelChange, cx: &mut VisualTestContext) {
        let dialog = self.sheet::<dialog::Dialog>(cx).unwrap();
        dialog.update_in(cx, |dialog, w, cx| dialog.edit(change, w, cx));
        draw(cx)
    }

    fn form(&self, to: &str, cx: &mut VisualTestContext) {
        let (web, to) = (self.id("prod-web-01"), self.id(to));
        cx.update(|w, cx| open(&self.root, web, w, cx));
        finish_frames(cx);
        self.edit(TunnelChange::Target { target: TunnelTarget::Host }, cx);
        self.edit(TunnelChange::Host { connection: to }, cx);
        settles(cx, |_| self.tunnels.form().is_some_and(|form| !form.services.is_empty()));
    }

    fn filled(&self, cx: &mut VisualTestContext) {
        self.form("prod-db-01", cx);
        self.edit(TunnelChange::Port { text: "5432".into() }, cx);
        let service = TunnelChange::Service {
            address: Some("127.0.0.1".into()),
            port: 5432,
        };
        self.edit(service, cx);
        settles(cx, |_| self.tunnels.form().is_some_and(|form| form.can_continue));
    }

    fn forwards(&self, name: &str, ready: impl Fn(&HostForwardsView) -> bool, cx: &mut VisualTestContext) -> String {
        let id = self.id(name);
        self.core.navigate(AppPage::Manage);
        let manage = self.root.read_with(cx, |s, _| s.features.manage.clone());
        settles(cx, |_| self.core.state().page == AppPage::Manage);
        manage.update(cx, |m, cx| m.jump(id.clone(), ManageSection::Firewall, cx));
        poll_until(|| {
            finish_frames(cx);
            manage.read_with(cx, |m, _| {
                m.snapshot.connection == id && m.section() == ManageSection::Firewall && m.model.settled()
            })
        });
        self.core.manage().show_forwards(true);
        settles(cx, |_| ready(&self.tunnels.forwards(id.clone())));
        id
    }
}

fn rows(cx: &mut VisualTestContext) -> Vec<gpui_kit::test::ElementSnapshot> {
    cx.update(|w, _| w.find_all_by_role(gpui_kit::Role::Row))
}

fn has(id: &'static str, cx: &mut VisualTestContext) -> bool {
    cx.update(|w, _| w.try_find(id).is_some())
}

#[gpui_kit::test]
fn the_keyboard_fills_the_form_and_passes_a_way_that_is_off(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockTunnelScene::Fresh, &["prod-web-01", "prod-db-01"]);
    s.filled(cx);
    finish_frames(cx);
    for _ in 0..40 {
        if cx.update(|w, _| w.find(("tunnel-via", 0usize)).focused()) == Some(true) {
            break;
        }
        press("tab", cx)
    }
    assert_eq!(cx.update(|w, _| w.find(("tunnel-via", 0usize)).focused()), Some(true));
    press("down", cx);
    let selected = |s: &Scene| s.tunnels.form().unwrap().vias.iter().position(|via| via.selected);
    assert_eq!(selected(&s), Some(0));
    let dialog = s.sheet::<dialog::Dialog>(cx).unwrap();
    let source = dialog.read_with(cx, |dialog, _| dialog.inputs[1].clone());
    source.update_in(cx, |input: &mut InputState, w, cx| input.focus(w, cx));
    cx.simulate_input("10.0.0.0/8");
    draw(cx);
    assert_eq!(s.tunnels.form().unwrap().source, "10.0.0.0/8");
    press("enter", cx);
    assert!(matches!(s.stage(), TunnelStage::Confirm { .. }));
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn an_option_is_chosen_by_what_it_is_and_wireguard_has_a_way_without_a_transport(cx: &mut TestAppContext) {
    use TunnelVia::*;
    for (scene, vias) in [
        (MockTunnelScene::Fresh, vec![(Plain, 0, 0), (Direct, 1, 1), (WireGuard, 1, 0)]),
        (MockTunnelScene::WireGuardStanding, vec![(Plain, 0, 0), (WireGuard, 0, 0)]),
    ] {
        let (s, cx) = Scene::new(cx, scene, &["prod-web-01", "prod-web-02"]);
        s.form("prod-web-02", cx);
        s.edit(TunnelChange::Port { text: "8081".into() }, cx);
        s.edit(TunnelChange::Service { address: None, port: 8080 }, cx);
        settles(cx, |_| s.tunnels.form().is_some_and(|form| form.vias.len() == vias.len()));
        let option = |via, cx: &mut VisualTestContext| {
            let vias = s.tunnels.form().unwrap().vias;
            let choice = vias.into_iter().find(|choice| choice.change == TunnelChange::Via { via }).unwrap();
            let options = cx.update(|w, _| w.find_all_by_role(gpui_kit::Role::RadioButton));
            options.into_iter().find(|option| option.label() == Some(choice.text.as_str())).unwrap()
        };
        for (via, ways, transports) in vias {
            finish_frames(cx);
            let at = option(via, cx).bounds().center();
            cx.simulate_click(at, Default::default());
            finish_frames(cx);
            assert_eq!(option(via, cx).selected(), Some(true), "{scene:?} {via:?}");
            let way = s.tunnels.form().unwrap().labels.way;
            let shown = cx.update(|w, _| [&*way, "QUIC"].map(|label| w.find_all_by_label(label).len()));
            assert_eq!(shown, [ways, transports], "{scene:?} {via:?}");
            if let (WireGuard, 1) = (via, ways) {
                let [last, way] = [option(Plain, cx).bounds(), cx.update(|w, _| w.find_by_label(&way).bounds())];
                let note = cx.debug_bounds("tunnel-note").unwrap();
                assert!(last.bottom() <= note.top() && note.bottom() <= way.top(), "{last:?} {note:?} {way:?}");
                assert!(way.left() <= last.left() && way.right() >= last.right(), "{last:?} {way:?}");
            }
        }
        shutdown(&s.root, cx)
    }
}

#[gpui_kit::test]
fn the_ports_of_a_host_stand_below_one_label(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockTunnelScene::Fresh, &["prod-web-01", "prod-web-02"]);
    s.form("prod-web-02", cx);
    for change in [
        TunnelChange::Port { text: "8081".into() },
        TunnelChange::Service { address: None, port: 8080 },
        TunnelChange::Via { via: TunnelVia::WireGuard },
    ] {
        s.edit(change, cx)
    }
    settles(cx, |_| s.tunnels.form().is_some_and(|form| form.can_continue));
    click(cx, "tunnel-next");
    finish_frames(cx);
    let TunnelStage::Confirm { mut sides, footer } = s.stage() else {
        panic!("{:?}", s.stage())
    };
    let [.., first, second] = &sides[1].rows[..] else { panic!("{sides:?}") };
    assert_eq!(first.label, second.label);
    let label: &'static str = format!("fact-label-{}", first.label).leak();
    let labels = |cx: &mut VisualTestContext| {
        let [first, second, value] = [label, "fact-label-", "fact-value"].map(|id| cx.debug_bounds(id).unwrap());
        assert!(first.bottom() <= second.top() && second.top() == value.top(), "{first:?} {second:?} {value:?}");
        value
    };
    labels(cx);
    let long = "2001:db8:85a3:0:0:8a2e:370:7334".repeat(6);
    sides[1].title = long.clone();
    sides[1].rows.iter_mut().for_each(|row| row.text = long.clone());
    let dialog = s.sheet::<dialog::Dialog>(cx).unwrap();
    dialog.update(cx, |dialog, cx| {
        let mut form = (*dialog.shown).clone();
        form.stage = TunnelStage::Confirm { sides, footer };
        dialog.shown = form.into();
        cx.notify()
    });
    finish_frames(cx);
    let (value, frame) = (labels(cx), cx.debug_bounds("form-dialog").unwrap());
    assert!(value.right() <= frame.right() && value.size.height > px(40.), "{value:?} {frame:?}");
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn the_dialog_goes_through_its_stages(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockTunnelScene::Fresh, &["prod-web-01", "prod-db-01"]);
    s.filled(cx);
    click(cx, "tunnel-next");
    finish_frames(cx);
    assert!(cx.debug_bounds("fact-value").is_some());
    click(cx, "tunnel-back");
    finish_frames(cx);
    let dialog = s.sheet::<dialog::Dialog>(cx).unwrap();
    let port = dialog.read_with(cx, |dialog, cx| ui::input_value(&dialog.inputs[0], cx).to_string());
    assert_eq!((s.stage(), port.as_str()), (TunnelStage::Form, "5432"));
    click(cx, "tunnel-next");
    finish_frames(cx);
    click(cx, "tunnel-next");
    settles(cx, |_| matches!(s.stage(), TunnelStage::Done { .. }));
    assert!(cx.debug_bounds("tunnel-preview").is_some());
    click(cx, "tunnel-next");
    settles(cx, |_| s.tunnels.form().is_none());
    assert!(s.sheet::<dialog::Dialog>(cx).is_none());
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn running_steps_keep_the_dialog_on_every_page(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockTunnelScene::Fresh, &["prod-web-01", "prod-db-01"]);
    let servers = |cx: &mut VisualTestContext| {
        ["prod-web-01", "prod-db-01"].map(|name| {
            let id = s.forwards(name, |view| view.shown, cx);
            let firewall = s.core.manage().firewall_state().unwrap();
            assert_eq!(firewall.pending, None);
            (firewall.entries, s.tunnels.forwards(id))
        })
    };
    let before = servers(cx);
    s.filled(cx);
    click(cx, "tunnel-next");
    assert!(cx.debug_bounds("form-dialog-close").is_some());
    s.core.mock_hold("reachable".into());
    click(cx, "tunnel-next");
    poll_until(|| {
        finish_frames(cx);
        cx.debug_bounds("step-time").is_some()
    });
    assert!(cx.debug_bounds("step-detail").is_some() && !has("tunnel-next", cx));
    assert!(cx.debug_bounds("form-dialog-close").is_none());
    assert!(s.core.tray().state().busy);
    for page in [AppPage::Manage, AppPage::Terminal] {
        s.core.navigate(page);
        settles(cx, |_| s.core.state().page == page);
        cx.update(|w, cx| {
            w.press("escape", cx);
            w.press("enter", cx);
            crate::shell::close_with_tray(true, w, cx)
        });
        finish_frames(cx);
        assert!(s.sheet::<dialog::Dialog>(cx).is_some() && running(&s.core), "{page:?}");
    }
    click(cx, "tunnel-back");
    s.core.mock_release("reachable".into());
    settles(cx, |_| s.tunnels.form().is_none());
    assert_eq!(servers(cx), before);
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn a_lock_closes_the_dialog(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockTunnelScene::Fresh, &["prod-web-01", "prod-db-01"]);
    s.filled(cx);
    click(cx, "tunnel-next");
    s.core.mock_hold("reachable".into());
    click(cx, "tunnel-next");
    settles(cx, |_| running(&s.core));
    block_on(s.core.set_password(None, "temporary-password".into())).unwrap();
    block_on(s.core.lock());
    settles(cx, |_| s.tunnels.form().is_none());
    assert!(s.sheet::<dialog::Dialog>(cx).is_none());
    s.core.mock_release("reachable".into());
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn the_buttons_stay_in_a_small_window(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockTunnelScene::Fresh, &["prod-web-01", "prod-db-01"]);
    s.filled(cx);
    let inside = |cx: &mut VisualTestContext| {
        finish_frames(cx);
        let [dialog, next] = [cx.debug_bounds("form-dialog").unwrap(), cx.update(|w, _| w.find("tunnel-next").bounds())];
        assert!(dialog.top() >= px(0.) && dialog.bottom() <= px(600.), "{dialog:?}");
        assert!(next.bottom() < dialog.bottom() && next.right() < dialog.right(), "{next:?} {dialog:?}");
    };
    cx.simulate_resize(size(px(960.), px(600.)));
    inside(cx);
    click(cx, "tunnel-next");
    inside(cx);
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn what_the_model_reports_is_drawn(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockTunnelScene::Slow, &["prod-web-01", "prod-db-01"]);
    s.filled(cx);
    let dialog = s.sheet::<dialog::Dialog>(cx).unwrap();
    let show = |change: &dyn Fn(&mut TunnelForm), cx: &mut VisualTestContext| {
        dialog.update(cx, |dialog, cx| {
            let mut form = (*dialog.shown).clone();
            change(&mut form);
            dialog.shown = form.into();
            cx.notify()
        });
        draw(cx)
    };
    cx.simulate_accessibility_activation();
    let labels = |role: &str, cx: &mut VisualTestContext| {
        let tree = cx.update(|w, _| w.debug_a11y_tree_json()).unwrap();
        let tree: serde_json::Value = serde_json::from_str(&tree).unwrap();
        let aria = tree["nodes"].as_object().unwrap().values().map(|node| &node["aria"]);
        let named = aria.filter(|aria| aria["role"] == role).filter_map(|aria| aria["label"].as_str());
        let mut labels: Vec<_> = named.map(str::to_owned).collect();
        labels.sort();
        labels
    };
    let missing = || TunnelMissing {
        connection: s.id("prod-db-01"),
        text: "No answer".into(),
        hint: None,
        action: Some(TunnelAction::Retry),
        action_text: Some("Retry".into()),
        installing: false,
        failure: None,
    };
    show(
        &|form| {
            (form.missing, form.note) = (Some(missing()), Some("Docker".into()));
            (form.error, form.can_continue) = (Some("Busy".into()), false)
        },
        cx,
    );
    assert_eq!(labels("Alert", cx), ["Busy", "No answer"]);
    assert!(cx.debug_bounds("tunnel-note").is_some() && has("tunnel-repair", cx));
    assert_eq!(cx.update(|w, _| w.find("tunnel-next").disabled()), Some(true));
    let fact = || TunnelFact {
        label: "Port".into(),
        text: "28417/TCP".into(),
        good: false,
    };
    show(
        &|form| {
            form.stage = TunnelStage::Running {
                steps: vec![],
                slow: Some(TunnelWait {
                    title: "Not connected".into(),
                    hint: "Check the security group".into(),
                    facts: vec![fact()],
                    keep_waiting: "Keep waiting".into(),
                }),
            };
            form.back = Some("Cancel and revert".into())
        },
        cx,
    );
    assert!(cx.debug_bounds("tunnel-slow").is_some() && has("tunnel-next", cx) && has("tunnel-back", cx));
    for (mark, failed) in [(StepMark::Failed, true), (StepMark::Complete, false)] {
        show(
            &|form| {
                let step = OrderStep {
                    title: "Delete".into(),
                    mark,
                    detail: None,
                    deadline: None,
                };
                form.stage = TunnelStage::Failed {
                    steps: vec![step],
                    failure: OrderFailure {
                        title: "Ended".into(),
                        detail: None,
                    },
                    left: vec!["A change was taken back".into()],
                };
                (form.back, form.next) = (Some("Close".into()), failed.then(|| "Retry".into()))
            },
            cx,
        );
        let ended = ["Alert", "Status"].map(|role| labels(role, cx).contains(&"Ended".to_owned()));
        assert_eq!(ended, [failed, !failed]);
        assert_eq!(has("tunnel-next", cx), failed);
    }
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn the_selected_forward_fills_the_inspector_and_stays(cx: &mut TestAppContext) {
    for with_tunnel in [true, false] {
        let (s, cx) = Scene::new(cx, MockTunnelScene::List, &["prod-web-01", "prod-db-01", "nas-home"]);
        let web = s.forwards("prod-web-01", |view| view.rows.len() == 5, cx);
        assert!(cx.debug_bounds("forward-title").is_none());
        let first = rows(cx)[0].bounds().center();
        cx.simulate_click(first, Default::default());
        let selected = |s: &Scene| s.tunnels.forwards(web.clone()).rows.into_iter().find(|row| row.selected).map(|row| row.key);
        let keys: Vec<_> = s.tunnels.forwards(web.clone()).rows.into_iter().map(|row| row.key).collect();
        for key in ["down", "down", "down"] {
            press(key, cx)
        }
        finish_frames(cx);
        assert_eq!(selected(&s).as_ref(), Some(&keys[3]));
        assert!(cx.debug_bounds("forward-title").is_some() && has("forward-delete", cx));
        let wide = cx.update(|w, _| w.viewport_size());
        for width in [1280., 960.] {
            cx.simulate_resize(size(px(width), px(600.)));
            finish_frames(cx);
            for [head, cell] in [
                ["forward-head-protocol", "forward-protocol"],
                ["forward-head-port", "forward-port"],
                ["forward-head-source", "forward-source"],
                ["forward-head-target", "forward-target"],
                ["forward-head-to", "forward-to"],
                ["forward-head-via", "forward-via"],
            ] {
                let [head, cell] = [head, cell].map(|part| cx.debug_bounds(part).unwrap());
                assert_eq!((head.left(), head.right()), (cell.left(), cell.right()), "{width}");
                assert!(cell.size.width > px(0.) && cell.right() < px(width), "{width} {cell:?}");
            }
        }
        cx.simulate_resize(wide);
        finish_frames(cx);
        click(cx, "forward-delete");
        settles(cx, |_| matches!(s.stage(), TunnelStage::Question { .. }));
        let chosen = |s: &Scene| match s.stage() {
            TunnelStage::Question { tunnel: Some(tunnel), .. } => tunnel,
            stage => panic!("{stage:?}"),
        };
        if chosen(&s).on != with_tunnel {
            let at = cx.update(|w, _| w.find_by_label(&chosen(&s).title).bounds().center());
            cx.simulate_click(at, Default::default());
            draw(cx);
        }
        assert_eq!(chosen(&s).on, with_tunnel);
        click(cx, "dialog-confirm");
        settles(cx, |_| s.tunnels.form().is_none());
        settles(cx, |_| s.tunnels.forwards(web.clone()).rows.len() == 4);
        let view = s.tunnels.forwards(web.clone());
        let left: Vec<_> = view.rows.into_iter().map(|row| row.key).collect();
        assert_eq!(left, [&keys[..3], &keys[4..]].concat());
        assert_eq!(view.banners.len(), usize::from(!with_tunnel));
        shutdown(&s.root, cx)
    }
}

#[gpui_kit::test]
fn a_refresh_moves_neither_the_selection_nor_the_focus_to_another_forward(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockTunnelScene::List, &["prod-web-01", "prod-db-01", "prod-web-02", "nas-home"]);
    let web = s.forwards("prod-web-01", |view| view.rows.len() == 5, cx);
    let view = || s.tunnels.forwards(web.clone());
    s.form("prod-web-02", cx);
    s.edit(TunnelChange::Port { text: "8081".into() }, cx);
    s.edit(TunnelChange::Service { address: None, port: 8080 }, cx);
    settles(cx, |_| s.tunnels.form().is_some_and(|form| form.can_continue));
    click(cx, "tunnel-next");
    finish_frames(cx);
    click(cx, "tunnel-next");
    settles(cx, |_| matches!(s.stage(), TunnelStage::Done { .. }));
    click(cx, "tunnel-next");
    settles(cx, |_| s.tunnels.form().is_none() && view().rows.len() == 6);
    let twins: Vec<_> = (0..6)
        .filter(|&i| matches!(view().rows[i].key, HostForwardKey::Tunnel { rule: Some(1), .. }))
        .collect();
    assert_eq!(twins.len(), 2);
    for &twin in twins.iter().rev() {
        finish_frames(cx);
        let at = rows(cx)[twin].bounds().center();
        cx.simulate_click(at, Default::default());
        draw(cx);
        let selected: Vec<_> = (0..6).filter(|&i| view().rows[i].selected).collect();
        assert_eq!(selected, [twin]);
    }
    let focused = |cx: &mut VisualTestContext| {
        let mut buttons = cx.update(|w, _| w.find_all("fw-remove"));
        buttons.sort_by_key(|button| button.bounds().top());
        buttons.iter().position(|button| button.focused() == Some(true))
    };
    let nas = view().rows.into_iter().find(|row| row.target == "nas-home").unwrap().key;
    assert_eq!(view().rows[3].target, "prod-db-01");
    press("tab", cx);
    press("tab", cx);
    assert!(focused(cx).is_some());
    assert!(block_on(s.core.mock_tunnels(MockTunnelScene::Orphaned)));
    s.core.manage().refresh(false);
    settles(cx, |_| view().rows.len() == 4);
    finish_frames(cx);
    assert_eq!((view().rows[3].key.clone(), focused(cx)), (nas.clone(), None));
    let at = rows(cx)[3].bounds().center();
    cx.simulate_click(at, Default::default());
    press("tab", cx);
    press("tab", cx);
    assert_eq!(focused(cx), Some(3));
    assert!(block_on(s.core.mock_tunnels(MockTunnelScene::List)));
    s.core.manage().refresh(false);
    settles(cx, |_| view().rows.len() == 5);
    finish_frames(cx);
    assert_eq!(view().rows.into_iter().position(|row| row.selected && row.key == nas), Some(4));
    assert_eq!(focused(cx), Some(4));
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn a_forward_from_another_host_leads_to_its_row_there(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockTunnelScene::List, &["prod-web-01", "prod-db-01", "nas-home"]);
    let mut layout = PageLayout::default();
    for (dock, panel) in [(&mut layout.bottom, "manage-detail"), (&mut layout.leading, "manage-hosts")] {
        (dock.panels, dock.active, dock.size) = (vec![panel.into()], Some(panel.into()), Some(400));
    }
    block_on(s.core.settings().edit_layout("manage".into(), vec![], LayoutEdit::Replace { layout }).wait()).unwrap();
    cx.simulate_resize(size(px(1440.), px(600.)));
    s.forwards("prod-db-01", |view| view.incoming.iter().any(|forward| forward.button.is_some()), cx);
    finish_frames(cx);
    assert!(cx.debug_bounds("forward-incoming").is_some());
    let show = s.tunnels.forwards(s.id("prod-db-01")).incoming[0].button.clone().unwrap().action;
    let HostForwardAction::Show { key, .. } = show else { panic!("{show:?}") };
    click(cx, "fw-incoming-button");
    let web = s.id("prod-web-01");
    let manage = s.root.read_with(cx, |s, _| s.features.manage.clone());
    let position = || s.tunnels.forwards(web.clone()).rows.into_iter().position(|row| row.selected && row.key == key);
    poll_until(|| {
        finish_frames(cx);
        manage.read_with(cx, |m, _| m.snapshot.connection == web && m.snapshot.detail_shown) && position().is_some()
    });
    finish_frames(cx);
    let in_view = |i: usize, cx: &mut VisualTestContext| {
        let row = rows(cx)[i].bounds();
        let area = cx.debug_bounds("fw-list").unwrap();
        assert!(row.top() >= area.top() && row.bottom() <= area.bottom(), "{i} {row:?} {area:?}");
    };
    in_view(position().unwrap(), cx);
    let at = rows(cx)[position().unwrap()].bounds().center();
    cx.simulate_click(at, Default::default());
    for (key, row) in [("down", 4), ("up", 0)] {
        for _ in 0..5 {
            press(key, cx)
        }
        finish_frames(cx);
        in_view(row, cx);
    }
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn a_forward_to_an_address_is_confirmed_as_a_rule_is(cx: &mut TestAppContext) {
    for (scene, host) in [
        (MockTunnelScene::List, "prod-web-01"),
        (MockTunnelScene::List, "prod-db-01"),
        (MockTunnelScene::Orphaned, "prod-db-01"),
    ] {
        let (s, cx) = Scene::new(cx, scene, &["prod-web-01", "prod-db-01", "nas-home"]);
        let id = s.forwards(
            host,
            |view| {
                if host == "prod-db-01" {
                    view.incoming.iter().any(|row| row.button.is_some())
                } else {
                    view.rows.len() == 5
                }
            },
            cx,
        );
        let first = rows(cx)[0].bounds().center();
        cx.simulate_click(first, Default::default());
        click(cx, "fw-add");
        finish_frames(cx);
        let text = |text: &str| text.to_owned();
        for change in [
            TunnelChange::Target { target: TunnelTarget::Address },
            TunnelChange::Address { text: text("10.0.3.8") },
            TunnelChange::ToPort { text: text("22") },
            TunnelChange::Port { text: text("2202") },
        ] {
            s.edit(change, cx)
        }
        settles(cx, |_| s.tunnels.form().is_some_and(|form| form.can_continue));
        click(cx, "tunnel-next");
        settles(cx, |_| s.tunnels.form().is_none());
        settles(cx, |_| s.core.manage().guard_state().question.is_some());
        assert!(s.sheet::<dialog::Dialog>(cx).is_none());
        s.core.mock_hold("reachable".into());
        click(cx, "dialog-confirm");
        settles(cx, |_| s.core.manage().guard_state().verifying.is_some());
        let state = |id: &'static str, cx: &mut VisualTestContext| {
            let buttons = cx.update(|w, _| w.find_all(id));
            buttons.iter().map(|button| button.disabled() == Some(true)).collect::<Vec<_>>()
        };
        let orphaned = matches!(scene, MockTunnelScene::Orphaned);
        let held = |on: bool, cx: &mut VisualTestContext| {
            assert_eq!(state("fw-add", cx), [on], "{scene:?} {host}");
            let rows = s.tunnels.forwards(id.clone()).rows;
            assert!(
                !rows.is_empty() && state("fw-remove", cx) == vec![on; rows.iter().filter(|row| row.delete.is_some()).count()],
                "{scene:?} {host}"
            );
            assert_eq!(state("forward-delete", cx), [on], "{scene:?} {host}");
            for (id, there) in [("fw-incoming-button", host == "prod-db-01"), ("fw-banner-button", orphaned)] {
                assert_eq!(state(id, cx), if there { vec![on && orphaned] } else { vec![] }, "{scene:?} {host} {id}");
            }
        };
        held(true, cx);
        s.core.mock_release("reachable".into());
        settles(cx, |_| s.core.manage().guard_state().verifying.is_none() && s.core.manage().settled());
        settles(cx, |_| s.tunnels.forwards(id.clone()).rows.iter().any(|row| row.port == "2202"));
        held(false, cx);
        shutdown(&s.root, cx)
    }
}
