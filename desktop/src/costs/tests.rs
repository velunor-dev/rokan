use super::*;
use crate::{
    shell::{
        Shell,
        tests::{click, open, shutdown},
    },
    shot::{finish_frames, press, settles},
};
use futures::executor::block_on;
use gpui_kit::{Modifiers, TestAppContext, VisualTestContext, test::TestWindowExt as _};
use rokan_app::{
    app::{App as Core, AppPage},
    backend::mock::{MockCostScene, MockScenario, method},
};

const PRODUCTION: &str = "生产环境";

struct Scene {
    root: Entity<Store>,
    shell: Entity<Shell>,
    core: Arc<Core>,
    costs: Arc<Costs>,
}

impl Scene {
    fn new(cx: &mut TestAppContext, scene: MockCostScene, page: AppPage) -> (Self, &mut VisualTestContext) {
        let (s, cx) = Self::on(cx, MockScenario::Overview, page);
        assert!(block_on(shot::set(&s.core, scene)));
        finish_frames(cx);
        (s, cx)
    }

    fn on(cx: &mut TestAppContext, scenario: MockScenario, page: AppPage) -> (Self, &mut VisualTestContext) {
        let (root, shell, cx) = open(cx, scenario);
        cx.update(|w, _| w.activate_window());
        let core = root.read_with(cx, |s, _| s.core().clone());
        core.navigate(page);
        settles(cx, |cx| shell.read_with(cx, |s, _| s.page() == page));
        let costs = core.costs();
        (Self { root, shell, core, costs }, cx)
    }

    fn host(&self, name: &str) -> String {
        let rows = self.core.hosts().rows(0, 100).rows;
        rows.into_iter().find(|row| row.name == name).unwrap().id
    }

    fn cost(&self, name: &str) -> String {
        let mut rows = self.costs.state().sections.into_iter().flat_map(|group| group.rows);
        rows.find(|row| row.name == name).unwrap().id
    }

    fn actions(&self, name: &str) -> Vec<CostAction> {
        let mut rows = self.costs.state().sections.into_iter().flat_map(|group| group.rows);
        rows.find(|row| row.name == name).unwrap().actions
    }

    fn selected(&self) -> Option<String> {
        self.costs.state().detail.map(|detail| detail.name)
    }

    fn open(&self, start: CostFormStart, cx: &mut VisualTestContext) -> Entity<sheet::Dialog> {
        cx.update(|w, cx| actions::open(&self.root, start, w, cx));
        finish_frames(cx);
        self.sheet(cx).unwrap()
    }

    fn sheet(&self, cx: &mut TestAppContext) -> Option<Entity<sheet::Dialog>> {
        self.shell.read_with(cx, |s, _| s.sheet.clone()?.downcast().ok())
    }

    fn gone(&self, cx: &mut VisualTestContext) {
        settles(cx, |cx| self.shell.read_with(cx, |s, _| s.sheet.is_none()))
    }
}

fn shown(id: impl Into<gpui_kit::ElementId>, cx: &mut VisualTestContext) -> bool {
    let id = id.into();
    cx.update(|w, _| w.try_find(id).is_some())
}

fn at(name: &str, cx: &mut VisualTestContext) -> gpui_kit::Bounds<gpui_kit::Pixels> {
    cx.debug_bounds(format!("cost-row-{name}").leak()).unwrap()
}

fn press_row(name: &str, cx: &mut VisualTestContext) {
    let row = at(name, cx).bottom_left() + gpui_kit::point(px(24.), px(-3.));
    cx.simulate_click(row, Modifiers::none());
    finish_frames(cx)
}

#[gpui_kit::test]
fn changes_keep_a_newer_failure(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockCostScene::Board, AppPage::Costs);
    let page = s.root.read_with(cx, |s, _| s.features.costs.clone());
    crate::lock::failure::tests::keeps_a_newer_failure(&page, |p| &p.error, |work, cx| CostsStore::run(&page, cx, work), cx);
    shutdown(&s.root, cx);
}

#[gpui_kit::test]
fn table_follows_the_snapshot(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockCostScene::Board, AppPage::Costs);
    let sections = s.costs.state().sections;
    assert!(
        sections
            .iter()
            .all(|group| cx.debug_bounds(format!("cost-row-{}", group.rows[0].name).leak()).is_some())
    );

    press_row("hk-relay", cx);
    settles(cx, |cx| cx.debug_bounds("cost-detail").is_some());
    assert_eq!(s.selected().as_deref(), Some("hk-relay"));
    press("down", cx);
    let next = &sections[1].rows[1].name;
    assert_eq!(s.selected().as_ref(), Some(next));
    press("enter", cx);
    assert!(s.costs.form().unwrap().title.contains(next));
    press("escape", cx);
    s.gone(cx);
    assert!(s.costs.form().is_none());

    let row = s.cost("example.org");
    cx.update(|w, cx| w.within(SharedString::from(row.clone())).double_click("cost-row", cx));
    settles(cx, |cx| s.sheet(cx).is_some());
    assert!(s.costs.form().unwrap().title.contains("example.org"));
    press("escape", cx);
    s.gone(cx);
    for name in ["example.org", "hk-relay"] {
        let row = s.cost(name);
        cx.update(|w, cx| w.within(SharedString::from(row)).right_click("cost-row", cx));
        finish_frames(cx);
        assert_eq!(s.selected().as_deref(), Some(name));
        let offered = s.actions(name);
        for (item, there) in [
            ("renew", offered.contains(&CostAction::Renew)),
            ("look-up", offered.contains(&CostAction::LookUp)),
            ("edit", true),
            ("delete", true),
        ] {
            assert_eq!(shown(SharedString::from(format!("cost-action-{item}")), cx), there, "{name} {item}");
        }
        press("escape", cx);
    }
    assert_ne!(s.actions("example.org"), s.actions("hk-relay"));

    let group = sections[0].section;
    click(cx, ("cost-group", group as usize));
    settles(cx, |cx| cx.debug_bounds("cost-row-old-project.net").is_none());
    assert!(s.costs.state().sections[0].collapsed);
    let head = cx.update(|w, _| w.find("cost-sort-name").bounds().center());
    ui::assert_column_menu(head, cx);
    click(cx, "cost-sort-name");
    assert_eq!(s.costs.state().sort.unwrap().column, "name");

    s.costs.select(Some(s.cost("hk-relay")));
    finish_frames(cx);
    cx.update(|w, cx| w.focused(cx)).unwrap();
    click(cx, "cost-renew");
    settles(cx, |cx| s.sheet(cx).is_some());
    assert_eq!(s.costs.form().unwrap().kind, CostFormKind::Renew);
    press("escape", cx);
    s.gone(cx);

    press_row("hk-relay", cx);
    finish_frames(cx);
    press("delete", cx);
    assert!(shown("dialog-confirm", cx) && s.costs.form().is_none());
    click(cx, "dialog-confirm");
    settles(cx, |_| {
        s.costs.state().sections.iter().flat_map(|group| &group.rows).all(|row| row.name != "hk-relay")
    });

    s.costs.set_filter("nothing like this".into());
    settles(cx, |cx| cx.debug_bounds("costs-empty").is_some());
    click(cx, "costs-clear");
    settles(cx, |cx| cx.debug_bounds("costs-empty").is_none());
    assert!(s.costs.state().filter.is_empty());
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn a_hidden_record_is_left_alone_and_shown_once_it_is_back(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockCostScene::Board, AppPage::Costs);
    cx.simulate_resize(gpui_kit::size(px(1024.), px(480.)));
    finish_frames(cx);
    let last = s.costs.state().sections.pop().unwrap();
    let name = &last.rows.last().unwrap().name;
    let inside = |cx: &mut VisualTestContext| {
        let table = cx.debug_bounds("cost-table").unwrap();
        let row = cx.debug_bounds(format!("cost-row-{name}").leak());
        row.is_some_and(|row| row.bottom() <= table.bottom())
    };
    assert!(!inside(cx), "the table is longer than the window");
    s.costs.select(Some(s.cost(name)));
    settles(cx, inside);
    for how in ["folded", "filtered"] {
        let folded = how == "folded";
        press_row(name, cx);
        if folded {
            s.costs.toggle(last.section)
        } else {
            s.costs.set_filter("nothing".into())
        }
        finish_frames(cx);
        assert_eq!(s.selected(), None, "{how}");
        for key in ["enter", "delete"] {
            press(key, cx);
            assert!(s.costs.form().is_none() && !shown("dialog-confirm", cx), "{how} {key}");
        }
        if folded {
            s.costs.toggle(last.section)
        } else {
            s.costs.clear_filter()
        }
        settles(cx, inside);
        assert_eq!(s.selected().as_ref(), Some(name), "{how}");
    }
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn hosts_without_a_record_are_reached_with_the_keys(cx: &mut TestAppContext) {
    let (s, cx) = Scene::on(cx, MockScenario::Populated { connections: 30, groups: 1 }, AppPage::Costs);
    s.costs.show(CostScope::Unrecorded);
    settles(cx, |cx| cx.debug_bounds("cost-unrecorded").is_some());
    let hosts = s.costs.state().unrecorded;
    let last = hosts.last().unwrap();
    let host = |host: &CostHost, cx: &mut VisualTestContext| {
        let id = SharedString::from(host.connection.clone());
        cx.update(|w, _| {
            let row = w.within(id).try_find("cost-host")?;
            (row.focused() == Some(true)).then(|| row.bounds())
        })
    };
    let first = cx.debug_bounds("cost-unrecorded").unwrap().origin + gpui_kit::point(px(40.), px(40.));
    cx.simulate_click(first, Modifiers::none());
    finish_frames(cx);
    assert!(host(&hosts[0], cx).is_some());
    for _ in 1..hosts.len() {
        press("down", cx)
    }
    let area = cx.debug_bounds("cost-unrecorded").unwrap();
    assert!(host(last, cx).unwrap().bottom() <= area.bottom());
    assert!(
        px(28. + 32. * hosts.len() as f32) > area.size.height,
        "longer than the window: {area:?}, {}",
        hosts.len()
    );
    press("enter", cx);
    assert_eq!(s.costs.form().unwrap().name, last.name);
    press("escape", cx);
    s.gone(cx);

    s.costs.set_filter("nothing like this".into());
    settles(cx, |cx| shown("costs-clear", cx));
    click(cx, "costs-clear");
    settles(cx, |cx| cx.debug_bounds("cost-unrecorded").is_some());
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn records_stay_when_they_cannot_be_read_again(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockCostScene::Board, AppPage::Costs);
    s.core.mock_fail_next(method::COSTS.into());
    block_on(s.costs.reload());
    settles(cx, |cx| cx.debug_bounds("costs-error").is_some());
    assert!(cx.debug_bounds("cost-row-hk-relay").is_some() && shown("costs-add", cx));
    assert!(cx.debug_bounds("costs-empty").is_none());
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn another_record_starts_at_the_top_of_the_details(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockCostScene::Board, AppPage::Costs);
    cx.simulate_resize(gpui_kit::size(px(1440.), px(480.)));
    for name in [PRODUCTION, "hk-relay"] {
        s.costs.open_form(CostFormStart::Edit { id: s.cost(name) });
        let text = "A long note. ".repeat(70);
        s.costs.edit_form(CostFormChange::Notes { text });
        s.costs.save_form();
        settles(cx, |_| s.costs.form().is_none());
    }
    let top = |cx: &mut VisualTestContext| {
        finish_frames(cx);
        cx.debug_bounds("cost-renewal").unwrap().top()
    };
    s.costs.select(Some(s.cost(PRODUCTION)));
    finish_frames(cx);
    let middle = cx.debug_bounds("cost-detail").unwrap().center();
    crate::bridge::scroll(cx, middle, 0., -200.);
    let scrolled = top(cx);
    s.costs.set_sort("name".into(), true);
    assert_eq!(top(cx), scrolled, "the same record stays where it was");
    s.costs.select(Some(s.cost("hk-relay")));
    assert_eq!(top(cx) - scrolled, px(200.));
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn typing_in_a_form_leaves_the_page_alone(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockCostScene::Board, AppPage::Costs);
    s.open(CostFormStart::Host { connection: None }, cx);
    let feature = s.root.read_with(cx, |root, _| root.features.costs.clone());
    let read = cx.new(|cx| {
        cx.observe(&feature, |read: &mut usize, _, _| *read += 1).detach();
        0
    });
    cx.simulate_accessibility_activation();
    cx.simulate_input("relay");
    s.costs.edit_form(CostFormChange::Cycle { cycle: CostCycle::Usage });
    finish_frames(cx);
    let form = s.costs.form().unwrap();
    assert_eq!(form.name, "relay");
    assert_eq!(read.read_with(cx, |read, _| *read), 0);
    cx.update(|w, _| ui::aria(w, &form.amount_label));
    s.costs.show(CostScope::Hosts);
    finish_frames(cx);
    assert_eq!(read.read_with(cx, |read, _| *read), 1);
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn a_refused_save_is_seen_wherever_the_fields_are(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockCostScene::Adding, AppPage::Costs);
    block_on(s.core.settings().set_cost_lookup(false)).unwrap();
    s.open(CostFormStart::Domains, cx);
    let names: Vec<_> = (0..40).map(|i| format!("example{i}.net")).collect();
    s.costs.edit_form(CostFormChange::Domains { text: names.join("\n") });
    for name in names {
        let text = "2028-05-01".into();
        s.costs.edit_form(CostFormChange::ResultDate { name, text })
    }
    settles(cx, |_| s.costs.form().unwrap().can_save);
    s.core.mock_fail_next(method::SAVE_COSTS.into());
    click(cx, "cost-save");
    settles(cx, |cx| cx.debug_bounds("cost-refused").is_some());
    let (error, fields) = (cx.debug_bounds("cost-refused").unwrap(), cx.debug_bounds("cost-fields").unwrap());
    let save = cx.update(|w, _| w.find("cost-save").bounds());
    assert!(fields.bottom() <= error.top() && error.bottom() <= save.top(), "{fields:?} {error:?} {save:?}");
    assert!(save.bottom() < cx.debug_bounds("form-dialog").unwrap().bottom());
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn amounts_and_buttons_keep_their_room(cx: &mut TestAppContext) {
    if crate::shot::check_output(&[]) {
        return;
    }
    let (s, cx) = Scene::new(cx, MockCostScene::Board, AppPage::Costs);
    cx.simulate_resize(gpui_kit::size(px(1024.), px(640.)));
    s.open(CostFormStart::Edit { id: s.cost(PRODUCTION) }, cx);
    for change in [
        CostFormChange::Name {
            text: "A record with a name that is much longer than its column".into(),
        },
        CostFormChange::Currency { code: "USD".into() },
        CostFormChange::Amount { text: "123456789".into() },
    ] {
        s.costs.edit_form(change)
    }
    s.costs.save_form();
    s.gone(cx);
    let language = rokan_app::i18n::LanguageChoice::Tag { tag: "ru".into() };
    block_on(s.core.settings().set_language(language)).unwrap();
    s.costs.select(None);
    s.costs.set_filter("a record".into());
    finish_frames(cx);
    let row = s
        .costs
        .state()
        .sections
        .into_iter()
        .flat_map(|group| group.rows)
        .find(|row| row.price.text.contains("123"))
        .unwrap();
    let body = s.root.read_with(cx, |s, _| s.theme().metrics.body);
    let price = cx.debug_bounds("cost-price").unwrap().size.width;
    let wide = cx.update(|w, _| crate::overview::measure(row.price.text.clone().into(), body, w));
    assert!(f32::from(price) >= wide, "{price:?} for {wide}");
    s.costs.set_filter("hk-relay".into());
    finish_frames(cx);
    let line = at("hk-relay", cx);
    let button = cx.update(|w, _| w.find("cost-renew").bounds());
    assert!(
        button.left() > line.left() && button.right() < line.right() && line.right() <= px(1024.),
        "{button:?} in {line:?}"
    );
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn sheets_for_every_kind(cx: &mut TestAppContext) {
    use CostFormChange as Change;
    let (s, cx) = Scene::new(cx, MockCostScene::Adding, AppPage::Costs);
    let text = |text: &str| text.to_owned();

    s.open(
        CostFormStart::Host {
            connection: Some(s.host("prod-web-01")),
        },
        cx,
    );
    assert!(shown("date-calendar", cx) && shown("cost-save", cx));
    assert!(cx.debug_bounds("form-dialog").is_some());
    s.costs.edit_form(Change::Cycle { cycle: CostCycle::Usage });
    finish_frames(cx);
    assert!(s.costs.form().unwrap().due.is_none() && !shown("date-calendar", cx), "no date without a cycle");
    s.costs.edit_form(Change::Amount { text: text("many") });
    s.costs.edit_form(Change::Left { field: CostField::Amount });
    finish_frames(cx);
    assert_eq!(s.costs.form().unwrap().problems[0].field, CostField::Amount);
    assert!(!s.costs.form().unwrap().can_save);
    press("escape", cx);
    s.gone(cx);

    let add = s.open(CostFormStart::Domains, cx);
    let domains = "example.net\nexample.de\nshop.example.net";
    s.costs.edit_form(Change::Domains { text: text(domains) });
    settles(cx, |cx| shown(("cost-result-remove", 2usize), cx));
    let form = s.costs.form().unwrap();
    assert!(form.results[0].due.is_some() && form.results[1].date.is_some());
    assert!(shown("date-calendar", cx), "a registry that gives no date lets one be typed");
    assert!(!shown(("cost-result-remove", 0usize), cx));
    click(cx, ("cost-result-remove", 2usize));
    settles(cx, |_| s.costs.form().unwrap().results.len() == 2);
    add.read_with(cx, |form, cx| assert_eq!(ui::input_value(&form.domains, cx), "example.net\nexample.de"));
    assert!(s.core.mock_hold(method::SAVE_COSTS.into()));
    click(cx, "cost-save");
    assert!(s.costs.form().unwrap().saving);
    press("escape", cx);
    assert!(s.sheet(cx).is_some(), "a dialog that saves stays");
    assert!(s.core.mock_release(method::SAVE_COSTS.into()));
    s.gone(cx);
    assert!(s.costs.form().is_none());

    s.open(CostFormStart::Renew { id: s.cost("hk-relay") }, cx);
    assert!(shown("date-calendar", cx) && !shown(("cost-source", 0usize), cx));
    press("escape", cx);
    s.gone(cx);

    s.open(CostFormStart::Edit { id: s.cost("example.com") }, cx);
    assert!(shown(("cost-source", 0usize), cx));
    s.costs.edit_form(Change::Source { source: CostDueSource::Manual });
    finish_frames(cx);
    assert!(s.costs.form().unwrap().due_note.is_some() && shown("date-calendar", cx));
    block_on(s.core.set_password(None, "temporary-password".into())).unwrap();
    block_on(s.core.lock());
    s.gone(cx);
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn inspector_shows_costs(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockCostScene::Board, AppPage::Overview);
    s.core.hosts().select_host(Some(s.host("prod-web-01")));
    settles(cx, |cx| shown("host-cost-edit", cx));
    assert!(!shown("host-cost-add", cx), "a cost that hosts share is shown for a host that is not connected");
    click(cx, "host-cost-edit");
    settles(cx, |cx| s.sheet(cx).is_some());
    assert!(s.costs.form().unwrap().title.contains(PRODUCTION));
    press("escape", cx);
    s.gone(cx);

    s.core.hosts().select_host(Some(s.host("pi-lab")));
    settles(cx, |cx| shown("host-cost-add", cx));
    assert!(!shown("host-cost-edit", cx));
    click(cx, "host-cost-add");
    settles(cx, |cx| s.sheet(cx).is_some());
    let form = s.costs.form().unwrap();
    assert_eq!(form.name, "pi-lab");
    assert_eq!(form.hosts.iter().filter(|host| host.chosen).count(), 1);
    s.costs.edit_form(CostFormChange::Due { text: "2028-05-01".into() });
    let listed = s.root.read_with(cx, |s, _| s.hosts().revision);
    s.costs.save_form();
    s.gone(cx);
    settles(cx, |cx| shown("host-cost-edit", cx));
    settles(cx, |cx| s.root.read_with(cx, |s, _| s.hosts().revision) != listed);

    let more = CostFormStart::Host {
        connection: Some(s.host("pi-lab")),
    };
    s.open(more, cx);
    s.costs.edit_form(CostFormChange::Name { text: "backup space".into() });
    s.costs.save_form();
    s.gone(cx);
    settles(cx, |cx| shown("host-cost-edit-0", cx) && shown("host-cost-edit-1", cx));
    shutdown(&s.root, cx)
}

#[gpui_kit::test]
fn cost_settings(cx: &mut TestAppContext) {
    let (s, cx) = Scene::new(cx, MockCostScene::Board, AppPage::Costs);
    click(cx, "costs-currency");
    finish_frames(cx);
    click(cx, "costs-other-currency");
    settles(cx, |cx| cx.debug_bounds("ui-costs-totals").is_some());
    let settings = s.core.settings();
    s.shell.read_with(cx, |shell, _| shell.settings.clone()).update(cx, |view, cx| {
        view.pick("ui-costs-reminder", Some(7u16), cx, async |m, v| m.set_cost_reminder(v).await)
    });
    click(cx, SharedString::from(t("ui-costs-lookup")));
    settles(cx, |_| settings.state().cost_reminder == Some(7) && !settings.state().cost_lookup);
    block_on(settings.set_cost_currency(CostCurrency::None)).unwrap();
    settles(cx, |_| settings.currency_choices().iter().any(|choice| choice.chosen && choice.code.is_none()));
    shutdown(&s.root, cx)
}
