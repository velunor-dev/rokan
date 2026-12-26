//! The cards on the hosts of the mock scenes. A page is ready when every card in view shows its picture or says why there
//! is none, and once more after what the page does then. One host of `States` never answers. Its two pages list only the
//! group of the scene, so the cards have all the room and the two of them show every state.
use super::{desktops::Cards, *};
use crate::{shell::Shell, shot::ShotPage};
use rokan_app::{
    app::AppPage,
    backend::mock::{MockAgentMode, MockDesktopScene as Scene},
    desktops::DesktopAccess,
    hosts::{HostRow, HostStatus, Scope},
    layout::{Dock, LayoutEdit},
};
use std::time::Duration;

const SILENT: &str = "pc-loading";

const CHOSEN: &str = "office-pc";
const REFUSING: &str = "home-pc";
const INSTALLING: &str = "render-01";

fn scene(page: ShotPage) -> Scene {
    match page {
        ShotPage::DesktopsStates | ShotPage::DesktopsStatesMore => Scene::States,
        ShotPage::DesktopsMany => Scene::Many,
        ShotPage::DesktopsOnly => Scene::Only,
        _ => Scene::Mixed,
    }
}

fn closed(page: ShotPage) -> &'static [Dock] {
    match page {
        ShotPage::DesktopsStates | ShotPage::DesktopsStatesMore => &[Dock::Leading, Dock::Trailing, Dock::Bottom],
        ShotPage::DesktopsInspectorClosed => &[Dock::Leading, Dock::Trailing],
        _ => &[],
    }
}

pub(super) fn count(scene: Scene) -> usize {
    match scene {
        Scene::Mixed | Scene::Only | Scene::Overview => 3,
        Scene::States => 15,
        Scene::Many => 20,
    }
}

pub(super) fn done(cards: &Cards) -> bool {
    let known = |host: &String| {
        let Some(row) = cards.rows.iter().find(|row| row.id == *host) else {
            return false;
        };
        let Some(card) = cards.card(host) else { return false };
        if matches!(row.status, HostStatus::Connecting { .. }) {
            return false;
        }
        match cards.desktops.tile(Some(card.clone()), row.clone()) {
            Some(tile) => tile.title != t("desktop-loading") || row.name == SILENT,
            None => cards.pictures.get(host).is_some_and(|picture| picture.image.is_some()),
        }
    };
    !cards.shown.is_empty() && cards.shown.iter().all(known)
}

fn arrange(page: ShotPage, table: &Entity<HostsView>, w: &mut Window, cx: &mut App) {
    let (store, cards) = table.read_with(cx, |table, _| (table.store.clone(), table.cards.clone()));
    let (core, Some(cards)) = (store.read(cx).core().clone(), cards) else {
        return;
    };
    let host = cards.read(cx).rows.iter().find(|row| row.name == CHOSEN).map(|row| row.id.clone());
    match page {
        ShotPage::Desktops | ShotPage::DesktopsInspectorClosed | ShotPage::DesktopsNarrow | ShotPage::HostDesktopAccess | ShotPage::HostDesktopStopped => {
            core.hosts().select_host(host)
        }
        ShotPage::DesktopsHover => {
            let Some(host) = host else { return };
            let monitors = cards
                .read(cx)
                .card(&host)
                .and_then(|card| card.picture.as_ref())
                .map(|picture| &picture.monitors);
            if let Some(second) = monitors.and_then(|monitors| monitors.get(1)) {
                core.desktops().set_monitor(host.clone(), second.number)
            }
            cards.update(cx, |cards, _| cards.hover = Some(host))
        }
        ShotPage::DesktopsInstalling => {
            if let Some(host) = cards.read(cx).rows.iter().find(|row| row.name == REFUSING).map(|row| row.id.clone()) {
                cx.spawn(async move |_| core.monitor().install_agent(host).await).detach()
            }
        }
        ShotPage::DesktopsMenu => {
            core.hosts().select_host(host.clone());
            cards.update(cx, |cards, _| cards.menu = host)
        }
        ShotPage::DesktopsColumns => table.update(cx, |table, cx| table.open_columns(gpui_kit::point(px(600.), px(102.)), false, w, cx)),
        ShotPage::DesktopsAsRows => core.settings().set_desktop_cards(false),
        ShotPage::DesktopsCollapsed => core.hosts().toggle_desktops(),
        ShotPage::DesktopsStatesMore => cards.update(cx, |cards, _| {
            let last = cards.rows.len().saturating_sub(1) / cards.columns;
            ui::list_nav::Reveal::reveal(&cards.scroll, last)
        }),
        _ => {}
    }
    w.refresh()
}

fn arranged(page: ShotPage, table: &HostsView, cx: &App) -> bool {
    let store = table.store.read(cx);
    let hosts = store.hosts();
    let usage = &store.features.monitor.read(cx).usage;
    match (page, &table.cards) {
        (ShotPage::DesktopsAsRows, None) => {
            let rows = store.core().hosts().rows(0, hosts.shown).rows;
            let read = |id: &str| usage.get(id).is_some_and(|usage| usage.cpu.is_some());
            rows.iter()
                .filter(|row| matches!(row.status, HostStatus::Connected { .. }))
                .all(|row| read(&row.id))
        }
        (ShotPage::DesktopsAsRows, _) | (_, None) => false,
        (ShotPage::DesktopsCollapsed, _) => hosts.desktops_collapsed,
        (_, Some(cards)) => {
            let cards = cards.read(cx);
            let there = match page {
                ShotPage::HostDesktopAccess | ShotPage::HostDesktopStopped => {
                    let settings = hosts.selected.as_ref().and_then(|row| cards.desktops.settings(row.id.clone()));
                    settings.is_some_and(|settings| settings.access.is_some())
                }
                ShotPage::DesktopsStatesMore => cards.shown.last() == cards.rows.last().map(|row| &row.id),
                ShotPage::DesktopsInstalling => {
                    let tile = |row: &HostRow| cards.desktops.tile(Some(cards.card(&row.id)?.clone()), row.clone());
                    cards.rows.iter().filter_map(tile).any(|tile| tile.failed)
                }
                ShotPage::DesktopsHover => {
                    let shown = cards.hover.as_ref().and_then(|host| cards.card(host)?.picture.as_ref());
                    shown.is_some_and(|picture| picture.monitors.get(1).is_some_and(|second| second.number == picture.monitor))
                }
                _ => true,
            };
            there && done(cards)
        }
    }
}

pub(crate) fn prepare(page: ShotPage, shell: Entity<Shell>, w: &mut Window, cx: &mut App) {
    let store = shell.read(cx).store.read(cx);
    let (core, motion) = (store.core().clone(), store.theme().motion);
    if page == ShotPage::DesktopsNarrow {
        w.resize(gpui_kit::size(px(1024.), px(640.)))
    }
    w.spawn(cx, async move |cx| {
        for &dock in closed(page) {
            if let Err(error) = core.settings().edit_layout("overview".into(), vec![], LayoutEdit::Toggle { dock }).wait().await {
                eprintln!("SHOT {}: {error}", page.name());
                return;
            }
        }
        let scene = scene(page);
        let Some(hosts) = core.mock_desktops(scene).await else {
            eprintln!("SHOT {}: mock desktops failed", page.name());
            return;
        };
        if page == ShotPage::DesktopsInstalling {
            for host in core.hosts().command_targets() {
                match host.name.as_str() {
                    REFUSING => core.mock_agent(host.id, MockAgentMode::AbsentFails),
                    INSTALLING => core.mock_agent(host.id, MockAgentMode::Installing),
                    _ => continue,
                };
            }
        }
        let access = DesktopAccess {
            allowed: true,
            stopped_at: (page == ShotPage::HostDesktopStopped).then(|| jiff::Timestamp::now().as_second().unsigned_abs() - 300),
        };
        if matches!(page, ShotPage::HostDesktopAccess | ShotPage::HostDesktopStopped) && !core.mock_desktop_access(hosts[0].clone(), access) {
            eprintln!("SHOT {}: mock access failed", page.name());
            return;
        }
        for host in &hosts {
            core.sessions().connect(host.clone());
        }
        core.hosts().select_host(None);
        if scene == Scene::States
            && let Some(group) = core
                .hosts()
                .command_targets()
                .into_iter()
                .find(|host| host.id == hosts[0])
                .and_then(|host| host.group)
        {
            core.hosts().set_scope(Scope::Group { id: group })
        }
        let mut started = false;
        for _ in 0..1500 {
            let Ok(ready) = cx.update(|w, cx| {
                if shell.read(cx).store.read(cx).boot().page != AppPage::Overview {
                    core.navigate(AppPage::Overview);
                    return false;
                }
                let table = shell.read(cx).hosts().clone();
                if !started {
                    let cards = table.read(cx).cards.as_ref().map(|cards| cards.read(cx));
                    started = cards.is_some_and(|cards| cards.rows.len() == count(scene) && done(cards));
                    if started {
                        arrange(page, &table, w, cx)
                    }
                    return false;
                }
                let ready = arranged(page, table.read(cx), cx);
                if ready {
                    page.after_transition(motion, w)
                }
                ready
            }) else {
                return;
            };
            if ready {
                return;
            }
            cx.background_executor().timer(Duration::from_millis(10)).await
        }
        eprintln!("SHOT {}: timed out", page.name())
    })
    .detach()
}

#[cfg(test)]
crate::shot::shot_tests!(desktop_shots:
    Desktops("detail-desktop"),
    DesktopsInspectorClosed("desktop-picture-1"),
    DesktopsNarrow("detail-desktop"),
    DesktopsStates("desktop-tile-0"),
    DesktopsStatesMore("desktop-tile-14"),
    DesktopsHover("desktop-tools-1"),
    DesktopsInstalling("desktop-tile-failed-0"),
    DesktopsMenu("host-menu"),
    DesktopsColumns("overview-columns-panel"),
    DesktopsAsRows("host-row-0"),
    DesktopsCollapsed("desktop-cards"),
    DesktopsMany("desktop-card-0"),
    DesktopsOnly("desktop-picture-1"),
    HostDesktopAccess("desktop-ai"),
    HostDesktopStopped("desktop-ai"),
);

#[cfg(test)]
fn desktop_shots(cx: &mut gpui_kit::TestAppContext, page: ShotPage, area: &'static str) {
    use crate::shell::tests::{open, shutdown};
    use gpui_kit::test::TestWindowExt as _;
    let (root, shell, cx) = open(cx, rokan_app::backend::mock::MockScenario::Overview);
    cx.update(|w, cx| crate::shot::prepare(page, shell.clone(), w, cx));
    crate::shot::wait_ready(cx);
    if area == "desktop-ai" {
        crate::shot::settles(cx, |cx| cx.debug_bounds(area).is_some());
        let stopped = cx.update(|w, _| w.try_find("desktop-ai-allow").is_some());
        assert_eq!(stopped, page == ShotPage::HostDesktopStopped);
    }
    assert!(cx.debug_bounds(area).is_some(), "{area}");
    let alone = matches!(page, ShotPage::DesktopsOnly | ShotPage::DesktopsStates | ShotPage::DesktopsStatesMore);
    assert_eq!(cx.debug_bounds("hosts-header-name").is_none(), alone);
    if page == ShotPage::DesktopsInstalling {
        let tile = |i: usize| {
            shell.read_with(cx, |s, cx| {
                let cards = s.hosts().read(cx).cards.as_ref().unwrap().read(cx);
                let row = cards.rows[i].clone();
                cards.desktops.tile(cards.card(&row.id).cloned(), row).unwrap()
            })
        };
        assert_eq!((tile(2).busy, tile(2).title), (true, t("monitor-agent-installing")));
    }
    let whole = match page {
        ShotPage::DesktopsStates => 0..10,
        ShotPage::DesktopsStatesMore => 10..15,
        _ => 0..0,
    };
    let room = cx.debug_bounds("desktop-cards");
    for i in whole {
        let card = cx.debug_bounds(format!("desktop-card-{i}").leak()).unwrap();
        assert!(
            room.unwrap().contains(&card.origin) && room.unwrap().contains(&card.bottom_right()),
            "{i}: {card:?} {room:?}"
        );
    }
    shutdown(&root, cx)
}
