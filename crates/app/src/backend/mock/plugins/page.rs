//! The hosts of the boards of the plugins page: those of the latency boards, five of which `overview` connects, all with
//! apt, and `nas-home` without an agent. Redis is offered in a version of its own, so both hosts that have it can update.
//! `Home` is what the page, a plugin of this computer, the installation, the update and the management page start from.
//! The other scenes change only what comes next. In `Installing` the packages of `prod-web-01` never end and those of
//! `prod-web-02` cannot be installed: `App::mock_plugins_install` starts both. `Refusals` and `Systems` refuse Redis on
//! every host for another reason, `Systems` where version 8.4 is chosen. `Failures` has a catalog that could not be
//! renewed and a key that no longer fits.

use super::*;
use crate::backend::mock::tunnels::mock_ufw;
use crate::backend::mock::{AgentInfo, MockAgent, MockLatencyScene, demo_info};
use crate::backend::{AgentFault, Installed};
#[cfg(feature = "mock")]
use rokan_plugin_core::package::{Entry, write};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(all(feature = "uniffi", feature = "mock"), derive(uniffi::Enum))]
pub enum MockPluginsScene {
    Home,
    Installing,
    Refusals,
    Systems,
    Failures,
}

fn embedded(id: &str) -> &'static Bundle {
    official().iter().find(|b| b.package.manifest.id == id).expect("an embedded plugin")
}

#[cfg(feature = "mock")]
pub(crate) fn next_redis() -> Arc<Bundle> {
    let b = embedded("redis");
    let manifest = edited(b, |m| {
        m.insert("version".into(), "1.1.1".into());
    });
    let changed = |f: &Entry| f.path == "server.js" || f.path.ends_with(".asc");
    let files: Vec<_> = b
        .package
        .files
        .iter()
        .map(|f| Entry {
            path: f.path.clone(),
            executable: f.executable,
            data: if changed(f) { [&f.data[..], b"\n"].concat() } else { f.data.clone() },
        })
        .collect();
    Bundle::read(write(manifest.as_bytes(), &files), PluginSource::Official).expect("a whole package")
}

fn from_source(b: &Bundle, version: &str) -> PluginRelease {
    PluginRelease {
        source_version: Some(version.into()),
        ..release(b, PluginSource::Official, true)
    }
}

fn running(agent: AgentInfo) -> MockAgent {
    MockAgent {
        probe: Ok(Some(agent)),
        install: Ok(()),
        upgrade: Err(AgentFault::Other),
        root_check: Ok(()),
        uninstall: Ok(()),
        past: None,
    }
}

impl MockBackend {
    pub fn set_plugins_page(&self, scene: MockPluginsScene) {
        self.set_latency_scene(MockLatencyScene::Empty);
        let mut state = self.lock();
        for (name, os) in [("test-worker-01", "Ubuntu 22.04"), ("pi-lab", "Debian 12"), ("vps-tokyo", "Debian 12")] {
            let (host, _) = state.tunnel_place(name);
            let info = rokan_core::collect::Info {
                os: os.into(),
                ..demo_info(host)
            };
            state.host_info.insert(host, (info, NOW));
        }
        let hosts = ["prod-web-01", "prod-web-02", "prod-db-01", "test-api-01"].map(|name| state.tunnel_place(name).0);
        for host in hosts {
            let fixture = state.management.entry(host).or_default();
            fixture.security.installer = Some(Installer::Apt);
            fixture.firewall = Some(mock_ufw());
            fixture.plugin_scene(Some(PluginScene::None));
        }
        let [web, second, db, api] = hosts;
        let (postgresql, redis) = (embedded("postgresql"), embedded("redis"));
        let fixture = state.plugins(db);
        fixture.put_official(postgresql, release(postgresql, PluginSource::Official, true));
        fixture.put_official(redis, from_source(redis, "8.10"));
        fixture.plugins.put(node_exporter());
        let fixture = state.plugins(api);
        fixture.put_official(postgresql, from_source(postgresql, "18"));
        fixture.put_official(redis, release(redis, PluginSource::Official, true));
        for host in hosts {
            let p = &mut state.plugins(host).plugins;
            p.judged.extend(p.list.iter().map(|p| p.id.clone()));
        }
        match scene {
            MockPluginsScene::Home => {}
            MockPluginsScene::Installing => {
                state.plugins(web).plugins.held_step = Some(PluginStep::Packages);
                state.plugins(second).plugins.script = MockRun {
                    output: vec![(PluginStep::Packages, locked(Installer::Apt).into())],
                    failure: Some(PluginFailure {
                        step: PluginStep::Packages,
                        cause: PluginCause::Package {
                            failure: InstallFailure::Locked,
                        },
                    }),
                };
            }
            MockPluginsScene::Failures => {
                let mut p = installed("redis", from_source(redis, "8.12"));
                p.target = p.current.take();
                p.state = PluginState::Installing;
                let cause = PluginCause::Package {
                    failure: InstallFailure::Signature,
                };
                let step = PluginStep::Repository;
                failed(&mut p, PluginFailure { step, cause }, None);
                state.plugins(web).plugins.put(p);
            }
            MockPluginsScene::Refusals | MockPluginsScene::Systems => {
                for host in [db, api] {
                    state.plugins(host).plugins.list.retain(|p| p.id != "redis");
                }
            }
        }
        if scene == MockPluginsScene::Refusals {
            state.plugins(db).plugins.held_step = Some(PluginStep::StopServices);
            let options = UninstallOptions {
                stop_services: true,
                remove_packages: false,
                remove_data: false,
            };
            state.plugins(db).uninstall_plugin("node-exporter", options, false).expect("a free host");
        }
        if scene == MockPluginsScene::Systems {
            for (host, os, installer) in [(web, "Alpine 3.24", None), (second, "Arch Linux", Some(Installer::Pacman))] {
                let fixture = state.plugins(host);
                fixture.security.installer = installer;
                fixture.firewall = Some(rokan_core::collect::manage::FirewallState {
                    installer,
                    ..Default::default()
                });
                if let Some(system) = &mut state.monitor(host).system {
                    (system.os, system.short) = (os.into(), os.into());
                }
            }
            state.monitor(api).agent = Some(running(AgentInfo::linux(Installed::Outdated)));
        }
        drop(state);
        let kept = |path: &str| Some(PluginRefusal::Kept { path: path.into() });
        match scene {
            MockPluginsScene::Refusals => {
                self.set_plugin_options(web, |version| {
                    version.map(|_| PluginRefusal::Installed {
                        name: "redis-server".into(),
                        version: "7.0".into(),
                    })
                });
                self.set_plugin_options(second, move |version| {
                    (version != Some("8.10")).then(|| kept("/etc/apt/sources.list.d/rokan-redis.sources")).flatten()
                });
                self.set_plugin_options(api, |version| {
                    version.map(|_| PluginRefusal::Repository {
                        path: "/etc/apt/sources.list.d/redis.list".into(),
                    })
                });
            }
            MockPluginsScene::Systems => self.set_plugin_options(db, |version| (version == Some("8.4")).then_some(PluginRefusal::Release)),
            _ => {}
        }
    }
}
