//! The states of the boards on the hosts of the mock scenes. A page is ready when every connected host has been heard and
//! its system is known, so its lines and logos no longer change. The hosts of `TopologyMany` take over places of the
//! overview, one of which has no monitor and so no system.
use super::*;
use crate::{shell::Shell, shot::ShotPage};
use rokan_app::{
    app::{App as Core, AppPage},
    backend::mock::{MockMonitorMode, MockTunnelScene as Scene},
    settings::OverviewMode,
};
use std::time::Duration;

const CONNECTED: [&str; 5] = ["prod-web-01", "prod-web-02", "prod-db-01", "test-api-01", "nas-home"];

struct Stage {
    page: ShotPage,
    shell: Entity<Shell>,
    core: Arc<Core>,
    chosen: bool,
}

impl Stage {
    async fn set(&self) -> bool {
        let scene = match self.page {
            ShotPage::TopologyFaults => Scene::TopologyFaults,
            ShotPage::TopologyEmpty => Scene::TopologyEmpty,
            ShotPage::TopologyMany => Scene::TopologyMany,
            _ => Scene::Topology,
        };
        if !self.core.mock_tunnels(scene).await {
            return false;
        }
        let many = self.page == ShotPage::TopologyMany;
        for host in self.core.hosts().rows(0, 100).rows {
            if many {
                self.core.mock_monitor(host.id.clone(), MockMonitorMode::Demo);
            }
            if many || CONNECTED.contains(&&*host.name) {
                self.core.sessions().connect(host.id);
            }
        }
        self.core.settings().set_overview_mode(OverviewMode::Topology);
        true
    }

    fn done(&mut self, cx: &mut App) -> bool {
        if self.shell.read(cx).store.read(cx).boot().page != AppPage::Overview {
            self.core.navigate(AppPage::Overview);
            return false;
        }
        let Some(graph) = self.shell.read(cx).hosts().read(cx).topology.clone() else {
            return false;
        };
        let shown = graph.read(cx).shown.clone();
        let hosts = || shown.hosts.iter().chain(&shown.idle);
        let expected = if self.page == ShotPage::TopologyMany { 14 } else { CONNECTED.len() };
        let connected = hosts().filter(|host| host.connected).count();
        let known = hosts().filter(|host| host.connected).all(|host| host.os.is_some());
        if shown.loading || connected < expected || !known {
            return false;
        }
        if !std::mem::replace(&mut self.chosen, true) {
            let named = |i: u32, name: &str| shown.hosts[i as usize].name == name;
            match self.page {
                ShotPage::Topology => {
                    let link = shown
                        .links
                        .iter()
                        .find(|link| named(link.ends.from, "prod-web-01") && named(link.ends.to, "prod-db-01"));
                    self.core.tunnels().select_link(link.map(|link| link.key.clone()))
                }
                ShotPage::TopologyHost => {
                    let host = shown.hosts.iter().find(|host| host.name == "prod-web-02");
                    self.core.hosts().select_host(host.and_then(|host| host.connection.clone()))
                }
                _ => self.core.hosts().select_host(None),
            }
            return false;
        }
        match self.page {
            ShotPage::Topology => shown.links.iter().any(|link| link.selected),
            ShotPage::TopologyHost => shown.hosts.iter().any(|host| host.selected),
            _ => true,
        }
    }
}

pub(crate) fn prepare(page: ShotPage, shell: Entity<Shell>, w: &mut Window, cx: &mut App) {
    let store = shell.read(cx).store.read(cx);
    let (core, motion) = (store.core().clone(), store.theme().motion);
    let mut stage = Stage {
        page,
        shell,
        core,
        chosen: false,
    };
    w.spawn(cx, async move |cx| {
        if !stage.set().await {
            eprintln!("SHOT {}: mock tunnels failed", page.name());
            return;
        }
        for _ in 0..1500 {
            let Ok(done) = cx.update(|w, cx| {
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
crate::shot::shot_tests!(topology_shots:
    Topology("topology-title"),
    TopologyFaults("topology-state-0"),
    TopologyEmpty("topology-empty"),
    TopologyMany("topology-Host(13)"),
    TopologyHost("topology-Host(1)"),
);

#[cfg(test)]
fn topology_shots(cx: &mut gpui_kit::TestAppContext, page: ShotPage, area: &'static str) {
    use crate::shell::tests::{open, shutdown};
    let (root, shell, cx) = open(cx, rokan_app::backend::mock::MockScenario::Overview);
    cx.update(|w, cx| crate::shot::prepare(page, shell.clone(), w, cx));
    crate::shot::wait_ready(cx);
    assert!(cx.debug_bounds(area).is_some(), "{area}");
    shutdown(&root, cx)
}
