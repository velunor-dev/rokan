//! The boards of the design with their data, over the overview. The hosts connect first, as a run starts by itself on
//! a host that is ready and the dialog shows it as missing until then. The places are set before the dialog is made.
use super::*;
use crate::{shell::Shell, shot::ShotPage};
use rokan_app::{
    app::AppPage,
    backend::mock::{MockAgentMode, MockRouteScene},
};
use std::time::Duration;

fn enter(page: ShotPage, route: &RouteTest, id: impl Fn(&str) -> String) {
    use ShotPage::*;
    let place = |name| RoutePlace::Host { connection: id(name) };
    let (entry, start, end, port) = match page {
        RouteServers => ("test-api-01", place("prod-web-01"), place("test-api-01"), Some("443")),
        RouteProxy => ("prod-web-01", RoutePlace::Local, RoutePlace::Address { text: "8.8.8.8".into() }, Some("443")),
        RouteOffline => ("test-worker-01", RoutePlace::Local, place("test-worker-01"), Some("22")),
        RouteAgent => ("prod-web-01", place("nas-home"), place("prod-web-01"), None),
        _ => ("prod-web-01", RoutePlace::Local, place("prod-web-01"), None),
    };
    route.open(RouteEntry::Host { connection: id(entry) });
    route.set_start(start);
    route.set_end(end);
    if let Some(port) = port {
        route.set_port(port.into());
        route.set_tcp(true)
    }
    if page == RouteBack {
        route.select(RouteSide::Back)
    }
}

fn complete(page: ShotPage, shown: &RouteSnapshot) -> bool {
    let results = shown.cards.iter().filter(|card| !card.value.is_empty()).count();
    match page {
        ShotPage::RouteAgent => shown.missing.as_ref().is_some_and(|missing| missing.action.is_some()),
        ShotPage::RouteProxy | ShotPage::RouteOffline => results == 1,
        _ => results == 2,
    }
}

pub(crate) fn prepare(page: ShotPage, shell: Entity<Shell>, w: &mut Window, cx: &mut App) {
    if page == ShotPage::RouteNarrow {
        w.resize(gpui_kit::size(gpui_kit::px(960.), gpui_kit::px(600.)))
    }
    let store = shell.read(cx).store.clone();
    let core = store.read(cx).core().clone();
    let (route, motion) = (core.route(), store.read(cx).theme().motion);
    core.mock_routes(match page {
        ShotPage::RouteServers => MockRouteScene::Servers,
        ShotPage::RouteProxy => MockRouteScene::Proxy,
        ShotPage::RouteSilent => MockRouteScene::Silent,
        ShotPage::RouteOffline => MockRouteScene::Cut,
        _ => MockRouteScene::Home,
    });
    let hosts: &[_] = match page {
        ShotPage::RouteServers => &[("prod-web-01", MockAgentMode::Running), ("test-api-01", MockAgentMode::Running)],
        ShotPage::RouteAgent => &[("prod-web-01", MockAgentMode::Running), ("nas-home", MockAgentMode::Absent)],
        _ => &[("prod-web-01", MockAgentMode::Running)],
    };
    let rows = core.hosts().rows(0, 100).rows;
    let id = move |name: &str| rows.iter().find(|row| row.name == name).unwrap().id.clone();
    for (name, agent) in hosts {
        core.mock_agent(id(name), *agent);
        core.sessions().connect(id(name));
    }
    w.spawn(cx, async move |cx| {
        for _ in 0..1200 {
            let Ok(done) = cx.update(|w, cx| {
                if shell.read(cx).sheet.is_none() {
                    if hosts.iter().all(|(name, _)| core.monitor().agent(id(name)).is_some()) {
                        shell.update(cx, |s, cx| s.show(Some(AppPage::Overview), w, cx));
                        enter(page, &route, &id);
                        present(store.clone(), route.clone(), w, cx)
                    }
                    return false;
                }
                let done = route.snapshot().is_some_and(|shown| complete(page, &shown));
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
    })
    .detach()
}

#[cfg(test)]
crate::shot::shot_tests!(route_shots:
    RouteOut("route-table", 12),
    RouteBack("route-table", 11),
    RouteServers("route-table", 7),
    RouteProxy("route-table", 2),
    RouteSilent("route-table", 11),
    RouteOffline("route-table", 6),
    RouteAgent("route-missing", 0),
    RouteNarrow("route-table", 12),
);

#[cfg(test)]
fn route_shots(cx: &mut gpui_kit::TestAppContext, page: ShotPage, area: &'static str, rows: usize) {
    use crate::shell::tests::{open, shutdown};
    use gpui_kit::{px, test::TestWindowExt as _};
    let (root, shell, cx) = open(cx, rokan_app::backend::mock::MockScenario::Management);
    let settings = root.read_with(cx, |s, _| s.core().settings());
    let language = rokan_app::i18n::LanguageChoice::Tag { tag: "zh-Hans".into() };
    futures::executor::block_on(settings.set_language(language)).unwrap();
    let height = if page == ShotPage::RouteNarrow {
        cx.simulate_resize(gpui_kit::size(px(960.), px(600.)));
        536.
    } else {
        720.
    };
    cx.update(|w, cx| crate::shot::prepare(page, shell.clone(), w, cx));
    crate::shot::wait_ready(cx);
    let area = cx.debug_bounds(area).unwrap();
    let dialog = cx.debug_bounds("form-dialog").unwrap();
    let shown = root.read_with(cx, |s, _| s.core().route().snapshot().unwrap());
    assert_eq!(shown.rows.len(), rows);
    assert_eq!(dialog.size.width, px(880.));
    assert_eq!(dialog.size.height, px(height));
    assert!(dialog.contains(&area.origin) && dialog.contains(&area.bottom_right()));
    if page != ShotPage::RouteNarrow && rows > 0 {
        let last = cx.update(|w, _| w.find(("route-hop", rows - 1)).bounds());
        assert!(last.bottom() < area.bottom(), "every row shows without scrolling: {last:?} in {area:?}");
    }
    shutdown(&root, cx)
}
