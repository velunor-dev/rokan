//! The boards of the design with their data. The page shows the board, a form or a state over it, and the overview what a
//! host costs. The hosts of the boards come from the scene of the latency monitoring. A registry never answers for one
//! domain, so that is entered only when the others have their answers.
use super::*;
use crate::{shell::Shell, shot::ShotPage};
use rokan_app::{
    app::{App as Core, AppPage},
    backend::mock::{MockCostScene, MockLatencyScene},
    layout::LayoutEdit,
};
use std::time::Duration;

const PRODUCTION: &str = "生产环境";

pub(super) async fn set(core: &Core, scene: MockCostScene) -> bool {
    core.mock_latency(MockLatencyScene::Boards).await && core.mock_costs(scene).await
}

fn scene(page: ShotPage) -> MockCostScene {
    use ShotPage::*;
    match page {
        CostsAdd => MockCostScene::Adding,
        CostsEmpty => MockCostScene::Empty,
        CostsFailed => MockCostScene::Failed,
        _ if state(page).is_some() => MockCostScene::States,
        _ => MockCostScene::Board,
    }
}

fn state(page: ShotPage) -> Option<&'static str> {
    use ShotPage::*;
    Some(match page {
        CostsManual => "hk-relay",
        CostsOffline => "example.org",
        CostsUnpublished => "example.de",
        CostsMissing => "exmaple.org",
        CostsGrace => "old-project.net",
        CostsRedemption => "old-shop.net",
        CostsPinned => "example.com",
        _ => return None,
    })
}

fn overview(page: ShotPage) -> bool {
    matches!(page, ShotPage::OverviewCosts | ShotPage::OverviewCostsNone)
}

struct Stage {
    page: ShotPage,
    shell: Entity<Shell>,
    store: Entity<Store>,
    core: Arc<Core>,
    costs: Arc<Costs>,
    menu: Rc<ui::MenuSample>,
    entered: bool,
    asked: bool,
}

impl Stage {
    fn host(&self, name: &str) -> String {
        let rows = self.core.hosts().rows(0, 100).rows;
        rows.into_iter().find(|row| row.name == name).unwrap().id
    }

    fn cost(&self, name: &str) -> String {
        let sections = self.costs.state().sections;
        let mut rows = sections.into_iter().flat_map(|group| group.rows);
        rows.find(|row| row.name == name).unwrap().id
    }

    async fn set(&self) -> Result<(), String> {
        if !set(&self.core, scene(self.page)).await {
            return Err("mock costs failed".into());
        }
        if (overview(self.page) || matches!(self.page, ShotPage::Costs | ShotPage::CostsNarrow)) && !self.core.mock_overview().await {
            return Err("mock overview failed".into());
        }
        if overview(self.page) {
            let settings = self.core.settings();
            let columns = self.core.hosts().state().columns;
            let shown = ColumnsEdit::Visible {
                id: "expires".into(),
                on: true,
            };
            let write = settings.edit_columns("hosts".into(), columns, shown);
            write.wait().await.map_err(|error| error.to_string())?;
            let closed = LayoutEdit::CollapseDetail {
                defaults: crate::overview::detail_defaults(false),
                id: "resources".into(),
                on: true,
            };
            let write = settings.edit_layout("overview".into(), vec![], closed);
            write.wait().await.map_err(|error| error.to_string())?;
        }
        Ok(())
    }

    fn enter(&self, w: &mut Window, cx: &mut App) {
        use CostFormChange as Change;
        use ShotPage::*;
        let text = |text: &str| text.to_owned();
        let named = |name: &str, vendor: &str, amount: &str, currency: &str| {
            vec![
                Change::Name { text: text(name) },
                Change::Vendor { text: text(vendor) },
                Change::Amount { text: text(amount) },
                Change::Currency { code: text(currency) },
            ]
        };
        let linked = |names: &[&str]| {
            let link = |name: &&str| Change::Host {
                connection: self.host(name),
                on: true,
            };
            names.iter().map(link).collect::<Vec<_>>()
        };
        let dated = |day| Change::Due { text: text(day) };
        let host = CostFormStart::Host { connection: None };
        let (start, changes) = match self.page {
            Costs => return self.costs.select(Some(self.cost(PRODUCTION))),
            CostsNarrow => return self.costs.select(Some(self.cost("test-worker-01"))),
            CostsUnrecorded => return self.costs.show(CostScope::Unrecorded),
            CostsEmpty | CostsFailed => return,
            OverviewCosts => return self.core.hosts().select_host(Some(self.host("prod-web-01"))),
            OverviewCostsNone => return self.core.hosts().select_host(Some(self.host("nas-home"))),
            SettingsCosts => return self.shell.read(cx).settings.clone().update(cx, |view, cx| view.select(SECTION.id, cx)),
            CostsFormDelete => return actions::delete(&self.store, &self.cost(PRODUCTION), w, cx),
            CostsAdd => {
                let domains = "example.net\nexample.app\nexample.cn\nexample.de\nshop.example.net";
                let changes = vec![
                    Change::Domains { text: text(domains) },
                    Change::Amount { text: text("12.18") },
                    Change::Currency { code: text("USD") },
                ];
                (CostFormStart::Domains, changes)
            }
            CostsFormHost => {
                let mut changes = linked(&["prod-web-01", "prod-web-02", "prod-db-01"]);
                changes.extend(named(PRODUCTION, "Hetzner", "38.70", "EUR"));
                changes.extend([Change::Cycle { cycle: CostCycle::Month }, dated("2027-01-01"), Change::AutoRenew { on: true }]);
                (host, changes)
            }
            CostsFormUsage => {
                let mut changes = named("render-gpu", "AWS", "30.00", "USD");
                changes.push(Change::Cycle { cycle: CostCycle::Usage });
                (host, changes)
            }
            CostsFormCustom => {
                let mut changes = named("hk-backup", "搬瓦工", "65.00", "USD");
                changes.extend([
                    Change::Cycle { cycle: CostCycle::Custom },
                    Change::Every { text: text("18") },
                    Change::Unit { unit: CostUnit::Month },
                    dated("2028-02-10"),
                ]);
                (host, changes)
            }
            CostsFormRenew => (CostFormStart::Renew { id: self.cost("hk-relay") }, vec![]),
            CostsFormDomain => {
                let source = Change::Source { source: CostDueSource::Manual };
                (CostFormStart::Edit { id: self.cost("example.com") }, vec![source])
            }
            CostsCalendar => (host, named("hk-backup", "搬瓦工", "65.00", "USD")),
            CostsHostsMenu => (host, linked(&["prod-web-01", "prod-web-02"])),
            page => return self.costs.select(Some(self.cost(state(page).unwrap()))),
        };
        actions::open(&self.store, start, w, cx);
        self.dialog(cx).unwrap().update(cx, |dialog, cx| {
            for change in changes {
                self.costs.edit_form(change)
            }
            dialog.refresh(w, cx);
            match self.page {
                CostsHostsMenu => dialog.menu_sample = Some(self.menu.clone()),
                CostsCalendar => dialog.due.update(cx, |field, cx| field.open(cx)),
                _ => {}
            }
            cx.notify()
        })
    }

    fn dialog(&self, cx: &App) -> Option<Entity<sheet::Dialog>> {
        self.shell.read(cx).sheet.clone()?.downcast().ok()
    }

    fn done(&mut self, w: &mut Window, cx: &mut App) -> bool {
        use ShotPage::*;
        let shell = self.shell.read(cx);
        match self.page {
            CostsAdd => {
                let Some(form) = self.costs.form() else { return false };
                if self.asked {
                    return form.results.iter().any(|row| row.name == "example.io" && row.busy);
                }
                self.asked = form.results.last().is_some_and(|row| row.removable);
                if self.asked {
                    let text = form.domains.replace("\nshop.", "\nexample.io\nshop.");
                    self.costs.edit_form(CostFormChange::Domains { text: text.clone() });
                    let domains = self.dialog(cx).unwrap().read(cx).domains.clone();
                    ui::fill_input(&domains, text, w, cx)
                }
                false
            }
            CostsHostsMenu => self.menu.ready.get(),
            page if page.name().starts_with("costs-form") || page == CostsCalendar => shell.sheet.is_some(),
            CostsUnrecorded => !self.costs.state().unrecorded.is_empty(),
            CostsEmpty => self.costs.state().empty.is_some(),
            CostsFailed => self.costs.state().error.is_some(),
            SettingsCosts => true,
            OverviewCosts | OverviewCostsNone => self.store.read(cx).hosts().selected.is_some(),
            _ => self.store.read(cx).features.costs.read(cx).snapshot.detail.is_some(),
        }
    }
}

pub(crate) fn prepare(page: ShotPage, shell: Entity<Shell>, w: &mut Window, cx: &mut App) {
    if page == ShotPage::CostsNarrow {
        w.resize(gpui_kit::size(px(1024.), px(640.)))
    }
    let store = shell.read(cx).store.clone();
    let core = store.read(cx).core().clone();
    let motion = store.read(cx).theme().motion;
    let shown = match page {
        ShotPage::SettingsCosts => AppPage::Settings,
        _ if overview(page) => AppPage::Overview,
        _ => AppPage::Costs,
    };
    let mut stage = Stage {
        page,
        shell,
        costs: core.costs(),
        store,
        core,
        menu: Default::default(),
        entered: false,
        asked: false,
    };
    w.spawn(cx, async move |cx| {
        if let Err(error) = stage.set().await {
            eprintln!("SHOT {}: {error}", page.name());
            return;
        }
        for _ in 0..1500 {
            let Ok(done) = cx.update(|w, cx| {
                if stage.store.read(cx).boot().page != shown {
                    stage.shell.update(cx, |shell, cx| shell.show(Some(shown), w, cx));
                    return false;
                }
                if !stage.entered {
                    stage.enter(w, cx);
                    stage.entered = true;
                    return false;
                }
                let done = stage.done(w, cx);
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
crate::shot::shot_tests!(costs_shots:
    Costs("cost-detail"),
    CostsUnrecorded("cost-unrecorded"),
    CostsAdd("form-dialog"),
    CostsFormHost("form-dialog"),
    CostsFormUsage("form-dialog"),
    CostsFormCustom("form-dialog"),
    CostsFormRenew("form-dialog"),
    CostsFormDomain("form-dialog"),
    CostsFormDelete("confirm-dialog"),
    CostsCalendar("date-calendar"),
    CostsHostsMenu("form-dialog"),
    CostsEmpty("costs-empty"),
    CostsFailed("costs-empty"),
    CostsManual("cost-detail"),
    CostsOffline("cost-detail"),
    CostsUnpublished("cost-detail"),
    CostsMissing("cost-detail"),
    CostsGrace("cost-detail"),
    CostsRedemption("cost-detail"),
    CostsPinned("cost-detail"),
    CostsNarrow("cost-row-test-worker-01"),
    OverviewCosts("detail-costs"),
    OverviewCostsNone("detail-costs"),
    SettingsCosts("ui-costs-reminders"),
);

#[cfg(test)]
fn costs_shots(cx: &mut gpui_kit::TestAppContext, page: ShotPage, area: &'static str) {
    use crate::shell::tests::{open, shutdown};
    let (root, shell, cx) = open(cx, rokan_app::backend::mock::MockScenario::Overview);
    let settings = root.read_with(cx, |s, _| s.core().settings());
    let language = rokan_app::i18n::LanguageChoice::Tag { tag: "zh-Hans".into() };
    futures::executor::block_on(settings.set_language(language)).unwrap();
    if page == ShotPage::CostsNarrow {
        cx.simulate_resize(gpui_kit::size(px(1024.), px(640.)));
    }
    cx.update(|w, cx| crate::shot::prepare(page, shell.clone(), w, cx));
    crate::shot::wait_ready(cx);
    assert!(cx.debug_bounds(area).is_some(), "{area}");
    shutdown(&root, cx)
}
