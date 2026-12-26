//! The states of the boards with their data. A page connects the hosts of the mock scene, enters its state once the
//! values are there, and is ready when what it shows has been read. The page of a refused save changes the limit of the
//! loss, as the core sends nothing for a form without a change. The page of an old agent has one that stopped, which is
//! told and mended the same way: the monitor updates an old one by itself before anything can be shown.
use super::*;
use crate::{monitor::panel::MonitorPanel, shell::Shell, shot::ShotPage};
use gpui_kit::{point, size};
use rokan_app::{
    app::{App as Core, AppPage},
    backend::mock::{MockAgentMode, MockLatencyScene as Scene},
    hosts::HostAction,
    layout::LayoutEdit,
    monitor::monitor_sections,
    settings::{MonitorWidget, OverviewMode, WidgetStyle},
};
use std::time::Duration;

const OFFICE: &str = "办公室出口";

fn scene(page: ShotPage) -> Scene {
    use ShotPage::*;
    match page {
        LatencyStatesEmpty | LatencyMatrixEmpty | LatencyForm | LatencyFormAddress => Scene::Empty,
        LatencyStatesSilent => Scene::Silent,
        LatencyStatesUnresolved => Scene::Unresolved,
        LatencyStatesAlerts | LatencyStatesActivity => Scene::Alerts,
        LatencyStatesFull => Scene::Full,
        LatencyMatrixMany => Scene::Many,
        _ => Scene::Boards,
    }
}

fn overview(page: ShotPage) -> bool {
    let name = page.name();
    name.starts_with("latency-matrix") || name.starts_with("latency-mutual") || page == ShotPage::LatencyStatesActivity
}

struct Stage {
    page: ShotPage,
    shell: Entity<Shell>,
    store: Entity<Store>,
    core: Arc<Core>,
    latency: Arc<Latency>,
    menu: Rc<ui::MenuSample>,
    entered: bool,
}

impl Stage {
    fn id(&self, name: &str) -> String {
        let rows = self.core.hosts().rows(0, 100).rows;
        rows.into_iter().find(|row| row.name == name).unwrap().id
    }

    async fn set(&self) -> Result<(), String> {
        use ShotPage::*;
        if !self.core.mock_latency(scene(self.page)).await {
            return Err("mock latency failed".into());
        }
        let web = self.id("prod-web-01");
        match self.page {
            LatencyStatesAbsent => self.core.mock_agent(web.clone(), MockAgentMode::Absent),
            LatencyStatesOld => self.core.mock_agent(web.clone(), MockAgentMode::Stopped),
            _ => true,
        };
        if overview(self.page) {
            if !self.core.mock_overview().await {
                return Err("mock overview failed".into());
            }
            let matrix = self.page.name().starts_with("latency-matrix") && self.page != LatencyMatrixMenu;
            self.core
                .settings()
                .set_overview_mode(if matrix { OverviewMode::Matrix } else { OverviewMode::List });
            self.core.hosts().select_host(Some(web));
            return Ok(());
        }
        let settings = self.core.settings();
        let mut widgets = settings.monitor_widgets();
        if self.page.name().starts_with("latency-widget") {
            widgets = [("latency", WidgetStyle::Line), ("memory", WidgetStyle::Bar)]
                .map(|(id, style)| MonitorWidget { id: id.into(), style })
                .into();
            settings.set_monitor_widgets(Some(widgets.clone())).await.map_err(|error| error.to_string())?;
        } else {
            let edit = LayoutEdit::CollapseDetail {
                defaults: monitor_sections(&widgets),
                id: "targets".into(),
                on: false,
            };
            let write = settings.edit_layout("terminal".into(), vec![], edit);
            write.wait().await.map_err(|error| error.to_string())?;
        }
        self.core.sessions().connect(web);
        Ok(())
    }

    fn enter(&self, w: &mut Window, cx: &mut App) -> bool {
        use ShotPage::*;
        let web = self.id("prod-web-01");
        if overview(self.page) {
            return self.over(web, w, cx);
        }
        let shown = self.latency.panel(web.clone());
        if shown.loading {
            return false;
        }
        let view = self.shell.read(cx).dock().map(|dock| dock.read(cx).panel_view("monitor"));
        let Some(Ok(panel)) = view.map(|view| view.downcast::<MonitorPanel>()) else {
            return false;
        };
        let row = |name: &str| shown.rows.iter().find(|row| row.name == name).map(|row| row.id);
        let open = |name: &str, range| {
            self.latency.expand(web.clone(), row(name));
            self.latency.set_range(web.clone(), range)
        };
        match self.page {
            LatencyPanel | LatencyPanelHover => open("test-api-01", LatencyRange::Hour),
            LatencyPanelGap => open("prod-db-01", LatencyRange::Day),
            LatencyPanelQuarter => open("test-api-01", LatencyRange::Quarter),
            LatencyStatesSilent => open(OFFICE, LatencyRange::Day),
            LatencyStatesUnresolved => open("vpn.example.com", LatencyRange::Hour),
            LatencyStatesAlerts => open(OFFICE, LatencyRange::Hour),
            LatencyStatesFull => panel.read(cx).targets.clone().update(cx, |section, cx| {
                section.tip = true;
                cx.notify()
            }),
            LatencyStatesEmpty | LatencyStatesAbsent | LatencyStatesOld => {}
            LatencyWidget => {}
            LatencyWidgetTarget => self.latency.set_source(web, row("test-api-01")),
            LatencyWidgetMenu => panel.read(cx).source.clone().update(cx, |source, cx| {
                source.menu_sample = Some(self.menu.clone());
                cx.notify()
            }),
            LatencyFormDelete => form::delete(&self.latency, &web, row(OFFICE).unwrap(), w, cx),
            _ => self.form(web, row(OFFICE), w, cx),
        }
        true
    }

    fn form(&self, web: String, office: Option<u32>, w: &mut Window, cx: &mut App) {
        use LatencyFormChange as Change;
        use ShotPage::*;
        let edited = matches!(self.page, LatencyFormEdit | LatencyStatesConflict);
        let target = office.filter(|_| edited).map_or(LatencyFormTarget::New, |id| LatencyFormTarget::Edit { id });
        form::open(&self.store, &web, target, w, cx);
        let host = Change::Choose {
            connection: self.id("test-api-01"),
        };
        let address = |text: &str| Change::Address { text: text.into() };
        let changes = match self.page {
            LatencyForm => vec![host],
            LatencyFormAddress => vec![Change::Type, address("192.0.2.140"), Change::Name { text: OFFICE.into() }],
            LatencyFormSsh => vec![host, Change::Tcp { on: true }],
            LatencyFormErrors => vec![
                Change::Type,
                address("203.0.113.999"),
                Change::Tcp { on: true },
                Change::Port { text: "70000".into() },
                Change::Loss { text: "0".into() },
                Change::AlertDelay { on: true },
                Change::Left { field: LatencyField::Address },
                Change::Left { field: LatencyField::Port },
                Change::Left { field: LatencyField::Loss },
                Change::Left { field: LatencyField::Delay },
            ],
            LatencyFormEdit => vec![address("192.0.2.141"), Change::AlertDelay { on: true }, Change::Delay { text: "80".into() }],
            _ => vec![],
        };
        let Some(Ok(dialog)) = self.shell.read(cx).sheet.clone().map(|sheet| sheet.downcast::<form::Dialog>()) else {
            return;
        };
        dialog.update(cx, |dialog, cx| {
            for change in changes {
                dialog.edit(change, w, cx)
            }
            if self.page == LatencyFormMenu {
                dialog.menu_sample = Some(self.menu.clone())
            }
            cx.notify()
        });
        if self.page == LatencyStatesConflict {
            self.core.mock_latency_edit(web, office.unwrap());
            self.latency.edit_form(Change::Loss { text: "20".into() });
            self.latency.save_form()
        }
    }

    fn over(&self, web: String, w: &mut Window, cx: &mut App) -> bool {
        use ShotPage::*;
        let store = self.store.read(cx);
        if store.boot().page != AppPage::Overview {
            self.core.navigate(AppPage::Overview);
            return false;
        }
        let ids = |names: [&str; 3]| names.map(|name| self.id(name));
        match self.page {
            LatencyStatesActivity => return true,
            LatencyMutual | LatencyMutualAgent => {
                let last = if self.page == LatencyMutual {
                    ["prod-web-01", "prod-web-02", "test-api-01"]
                } else {
                    ["prod-web-01", "prod-db-01", "nas-home"]
                };
                mutual::open(self.store.clone(), ids(last).into(), w, cx);
                return true;
            }
            LatencyMatrixMenu => {
                let rows = self.core.hosts().rows(0, 100).rows;
                let ids = ids(["prod-web-01", "prod-web-02", "test-api-01"]);
                let actions = store.overview.clone();
                let hosts = self.shell.read(cx).hosts().clone();
                hosts.update(cx, |hosts, cx| {
                    for (i, id) in ids.iter().enumerate() {
                        let index = rows.iter().position(|row| row.id == *id).unwrap();
                        hosts.select(index as u32, i > 0, false, cx)
                    }
                });
                if !crate::overview::actions::available(self.store.read(cx), &ids)
                    .iter()
                    .any(|item| item.action == HostAction::MonitorLatency)
                {
                    return false;
                }
                let area = w.viewport_size();
                actions.update(cx, |actions, cx| actions.menu(ids.into(), point(area.width * 0.45, area.height * 0.35), cx));
                return true;
            }
            _ => {}
        }
        let Some(matrix) = self.shell.read(cx).hosts().read(cx).matrix.clone() else {
            return false;
        };
        let shown = matrix.read(cx).shown.clone();
        let settled = |row: &LatencyMatrixRow| row.cells.iter().all(|cell| cell.state != LatencyCellState::Loading);
        if shown.rows.is_empty() || !shown.rows.iter().all(settled) {
            return false;
        }
        let at = |start: &str, end: &str| {
            Some((
                shown.rows.iter().position(|row| row.name == start)?,
                shown.columns.iter().position(|column| column.name == end)?,
            ))
        };
        matrix.update(cx, |matrix, cx| match self.page {
            LatencyMatrix => matrix.hover = at("prod-web-02", "nas-home"),
            LatencyMatrixCard => matrix.show(web, self.id("test-api-01"), cx),
            LatencyMatrixMany => {
                let cell = matrix.scroll.max_offset();
                matrix.scroll.set_offset(point(-cell.x.min(px(240.)), px(0.)))
            }
            _ => {}
        });
        w.refresh();
        true
    }

    fn done(&self, cx: &mut App) -> bool {
        use ShotPage::*;
        let web = self.id("prod-web-01");
        let shell = self.shell.read(cx);
        let drawn = |chart: &LatencyChart| chart.points.iter().any(|dot| dot.average.is_some());
        match self.page {
            LatencyPanel | LatencyPanelHover | LatencyPanelGap | LatencyPanelQuarter | LatencyStatesSilent | LatencyStatesUnresolved | LatencyStatesAlerts => {
                let Some(detail) = self.latency.panel(web).expanded.filter(|detail| !detail.loading && drawn(&detail.chart)) else {
                    return false;
                };
                if self.page != LatencyPanelHover {
                    return true;
                }
                let view = shell.dock().unwrap().read(cx).panel_view("monitor");
                let section = view.downcast::<MonitorPanel>().unwrap().read(cx).targets.clone();
                let peak = detail.chart.points.iter().enumerate().max_by(|a, b| a.1.max.total_cmp(&b.1.max));
                let chart = section.read(cx).chart();
                chart.is_some_and(|chart| {
                    chart.update(cx, |chart, cx| chart.point_at(peak.map(|(i, _)| i), cx));
                    true
                })
            }
            LatencyWidgetTarget => self.latency.source(web).chart.is_some_and(|chart| drawn(&chart)),
            LatencyWidget => self.store.read(cx).features.monitor.read(cx).points.len() > 1,
            LatencyWidgetMenu | LatencyFormMenu => self.menu.ready.get(),
            LatencyStatesConflict => self.latency.form().is_some_and(|form| form.can_reload),
            LatencyStatesActivity => self.store.read(cx).activity().entries.iter().filter(|entry| entry.alert).count() > 1,
            LatencyMutual | LatencyMutualAgent => self.latency.mutual().is_some_and(|mutual| mutual.can_start),
            LatencyMatrixCard => {
                let id = |name| self.id(name);
                let shown = self.latency.cell(id("prod-web-01"), id("test-api-01"));
                shown
                    .and_then(|shown| shown.detail)
                    .is_some_and(|detail| !detail.loading && drawn(&detail.chart))
            }
            _ => !self.page.name().starts_with("latency-form") || shell.sheet.is_some(),
        }
    }
}

pub(crate) fn prepare(page: ShotPage, shell: Entity<Shell>, w: &mut Window, cx: &mut App) {
    if page == ShotPage::LatencyMatrixNarrow {
        w.resize(size(px(960.), px(600.)))
    }
    let store = shell.read(cx).store.clone();
    let core = store.read(cx).core().clone();
    let motion = store.read(cx).theme().motion;
    let mut stage = Stage {
        page,
        shell,
        latency: core.latency(),
        store,
        core,
        menu: Default::default(),
        entered: false,
    };
    w.spawn(cx, async move |cx| {
        if let Err(error) = stage.set().await {
            eprintln!("SHOT {}: {error}", page.name());
            return;
        }
        for _ in 0..1500 {
            let Ok(done) = cx.update(|w, cx| {
                if !overview(page) && stage.store.read(cx).boot().page != AppPage::Terminal {
                    stage.core.navigate(AppPage::Terminal);
                    return false;
                }
                if !stage.entered {
                    stage.entered = stage.enter(w, cx);
                    return false;
                }
                let done = stage.done(cx);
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
        eprintln!("SHOT {}: timed out", page.name())
    })
    .detach()
}

#[cfg(test)]
crate::shot::shot_tests!(latency_shots:
    LatencyPanel("latency-facts"),
    LatencyPanelHover("latency-reading"),
    LatencyPanelGap("latency-chart"),
    LatencyPanelQuarter("latency-chart"),
    LatencyStatesEmpty("latency-section"),
    LatencyStatesAbsent("latency-section"),
    LatencyStatesOld("latency-section"),
    LatencyStatesSilent("latency-chart"),
    LatencyStatesUnresolved("latency-chart"),
    LatencyStatesAlerts("latency-chart"),
    LatencyStatesFull("latency-section"),
    LatencyStatesConflict("form-dialog"),
    LatencyStatesActivity("host-row-0"),
    LatencyForm("form-dialog"),
    LatencyFormMenu("form-dialog"),
    LatencyFormAddress("form-dialog"),
    LatencyFormSsh("latency-ssh"),
    LatencyFormErrors("field-error"),
    LatencyFormEdit("form-dialog"),
    LatencyFormDelete("confirm-dialog"),
    LatencyMatrix("latency-cell-add"),
    LatencyMatrixCard("latency-card"),
    LatencyMatrixMenu("host-row-0"),
    LatencyMatrixEmpty("latency-note"),
    LatencyMatrixMany("latency-end-2"),
    LatencyMatrixNarrow("latency-start-0"),
    LatencyMutual("confirm-dialog"),
    LatencyMutualAgent("confirm-dialog"),
    LatencyWidget("monitor-latency"),
    LatencyWidgetTarget("latency-chart"),
    LatencyWidgetMenu("monitor-latency"),
);

#[cfg(test)]
fn particular(page: ShotPage, latency: &Latency, web: String, w: &Window) -> bool {
    use ShotPage::*;
    use gpui_kit::test::TestQueryExt as _;
    let panel = latency.panel(web.clone());
    let detail = |held: fn(&LatencyDetail) -> bool| panel.expanded.as_ref().is_some_and(held);
    let form = |held: fn(&rokan_app::latency::LatencyForm) -> bool| latency.form().is_some_and(|form| held(&form));
    let mends = |action| panel.missing.as_ref().and_then(|missing| missing.action) == Some(action);
    let finds = |label: String| !w.find_all_by_label(&label).is_empty();
    match page {
        LatencyPanel | LatencyPanelHover => detail(|detail| detail.range == LatencyRange::Hour),
        LatencyPanelGap => detail(|detail| detail.range == LatencyRange::Day && detail.chart.points.iter().any(|dot| dot.average.is_none())),
        LatencyPanelQuarter => detail(|detail| detail.range == LatencyRange::Quarter),
        LatencyStatesEmpty => panel.empty.is_some() && finds(panel.add.clone()),
        LatencyStatesAbsent => mends(RouteAction::InstallAgent) && finds(title(RouteAction::InstallAgent)),
        LatencyStatesOld => mends(RouteAction::UpdateAgent) && finds(title(RouteAction::UpdateAgent)),
        LatencyStatesUnresolved => detail(|detail| detail.note.is_some()),
        LatencyStatesSilent | LatencyStatesAlerts => panel.rows.iter().any(|row| row.delay.tone == LatencyTone::Alert),
        LatencyStatesFull => panel.add_hint.is_some(),
        LatencyStatesConflict => form(|form| form.can_reload && form.error.is_some()) && finds(t("manage-reload")),
        LatencyForm => form(|form| form.can_save && form.problems.is_empty() && !form.typed),
        LatencyFormMenu => finds(latency.form().unwrap().labels.type_address),
        LatencyFormAddress => form(|form| form.can_save && form.problems.is_empty() && form.typed),
        LatencyFormErrors => form(|form| form.problems.len() == 4),
        LatencyFormEdit => form(|form| form.can_save && form.changed.is_some()),
        LatencyMatrixMenu => finds(t("ui-host-action-monitor-latency")),
        LatencyMatrixNarrow => w.viewport_size().width == px(960.),
        LatencyMutual => latency.mutual().is_some_and(|mutual| mutual.reasons.is_empty()),
        LatencyMutualAgent => latency.mutual().is_some_and(|mutual| !mutual.reasons.is_empty()),
        LatencyWidget | LatencyWidgetMenu => latency.source(web).id.is_none(),
        LatencyWidgetTarget => latency.source(web).id.is_some(),
        _ => true,
    }
}

#[cfg(test)]
fn latency_shots(cx: &mut gpui_kit::TestAppContext, page: ShotPage, area: &'static str) {
    use crate::shell::tests::{open, shutdown};
    let (root, shell, cx) = open(cx, rokan_app::backend::mock::MockScenario::Overview);
    let core = root.read_with(cx, |s, _| s.core().clone());
    let language = rokan_app::i18n::LanguageChoice::Tag { tag: "zh-Hans".into() };
    futures::executor::block_on(core.settings().set_language(language)).unwrap();
    if page == ShotPage::LatencyMatrixNarrow {
        cx.simulate_resize(size(px(960.), px(600.)));
    }
    cx.update(|w, cx| crate::shot::prepare(page, shell.clone(), w, cx));
    crate::shot::wait_ready(cx);
    assert!(cx.debug_bounds(area).is_some(), "{area}");
    let rows = core.hosts().rows(0, 100).rows;
    let web = rows.into_iter().find(|row| row.name == "prod-web-01").unwrap().id;
    assert!(cx.update(|w, _| particular(page, &core.latency(), web, w)), "what the page is for");
    if page == ShotPage::LatencyPanel {
        let [ranges, chart] = ["latency-range", "latency-chart"].map(|area| cx.debug_bounds(area).unwrap().size.width);
        assert!(ranges < chart * 0.65, "the ranges end where their texts do");
    }
    shutdown(&root, cx)
}
