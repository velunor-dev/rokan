//! Mirrors Rokan/ProbeShots.swift and RokanKit/MonitorStore.swift seedChartHistory.
//! Anchor the chart once the process list is ready so its startup samples cannot displace the tapered tail.
use super::*;
use crate::{shell::Shell, shot::ShotPage};
use rokan_app::{
    app::AppPage,
    backend::mock::{MockAgentMode, MockMonitorMode},
};
use std::time::Duration;

impl super::store::MonitorStore {
    pub(super) fn seed_axes(&mut self, model: &rokan_app::monitor::Monitor) {
        let (net, io) = self.points.iter().fold((0, 0), |(n, i), p| {
            (n.max(p.rx.max(p.tx).unwrap_or_default()), i.max(p.read.max(p.written).unwrap_or_default()))
        });
        self.network = model.axis(net);
        self.io = model.axis(io);
    }
}

pub(crate) fn can_seed(m: &store::MonitorStore) -> bool {
    m.points
        .last()
        .is_some_and(|p| p.cpu.is_some() && p.rx.is_some() && p.tx.is_some() && p.read.is_some() && p.written.is_some())
}
pub(crate) fn seed(root: &Entity<Store>, cx: &mut App) {
    let monitor = root.read(cx).core().monitor();
    root.read(cx).features.monitor.clone().update(cx, |s, cx| {
        if !seed_points(&mut s.points) {
            return;
        }
        s.seeded = true;
        s.seed_axes(&monitor);
        cx.notify()
    })
}

pub(crate) fn seed_points(points: &mut Vec<MonitorPoint>) -> bool {
    let count = u64::from(monitor_live_seconds() - 1);
    let Some(mut last) = points.last().filter(|p| p.at >= count * 1000).cloned() else {
        return false;
    };
    last.gap = false;
    *points = (0..count)
        .map(|index| {
            let phase = index as f64;
            let wave = |offset: f64, scale: f64, current: Option<u64>, seconds: f64| {
                let weight = (1. - (std::f64::consts::PI * ((count as f64 - phase) / seconds).min(1.)).cos()) / 2.;
                let value = (380. + 180. * (phase / 17. + offset).sin() + 90. * (phase / 6. + offset).sin()) * scale;
                current.map_or(value as u64, |n| (value * weight + n as f64 * (1. - weight)).round() as u64)
            };
            let traffic = |offset, scale, current: Option<u64>| {
                let peak = current.unwrap_or_default() as f64;
                if peak > 650. * scale {
                    wave(offset, peak / 650., current, 48.)
                } else {
                    wave(offset, scale, current, 24.)
                }
            };
            MonitorPoint {
                at: last.at - (count - index) * 1000,
                gap: false,
                cpu: Some(wave(0., 1., last.cpu.map(u64::from), 24.) as u16),
                gpu: last.gpu.map(|n| wave(5., 1., Some(n.into()), 24.) as u16),
                rx: Some(traffic(1., 320., last.rx)),
                tx: Some(traffic(2., 128., last.tx)),
                read: Some(wave(3., 2048., last.read, 24.)),
                written: Some(wave(4., 4096., last.written, 24.)),
                ..last.clone()
            }
        })
        .collect();
    points.push(last);
    true
}

pub fn prepare(page: ShotPage, shell: Entity<Shell>, window: &mut Window, cx: &mut App) {
    use ShotPage::*;
    let name = page.name();
    let root = shell.read(cx).store.clone();
    let core = root.read(cx).core().clone();
    let motion = root.read(cx).theme().motion;
    let local = page == MonitorLocal;
    let chart = matches!(page, MonitorLocal | Widgets | SudoPrompt);
    let uninstall = page == AgentUninstall;
    let id = if local {
        core.monitor().local_id()
    } else if uninstall {
        "5c020000-0000-4000-8000-00000000000b".into()
    } else {
        crate::bench::shot::HOST.into()
    };
    if matches!(page, MonitorLocal | SudoPrompt) {
        core.mock_chart(&id);
    }
    let (prompt, output) = if local {
        (
            "dev@MacBook-Pro ~/code/rokan % ",
            "cargo build --release\r\n   Compiling rokan-core v0.1.0\r\n   Compiling rokan-app v0.1.0\r\n    Finished `release` profile [optimized] target(s) in 48.21s",
        )
    } else if uninstall {
        ("mock@web-12:~/app$ ", "systemctl is-active redis-server\r\nactive")
    } else {
        (
            "deploy@prod-web-01:~/app$ ",
            "nvidia-smi --query-gpu=name,utilization.gpu --format=csv\r\nname, utilization.gpu [%]\r\nNVIDIA L4, 87 %\r\nNVIDIA L4, 34 %",
        )
    };
    window
        .spawn(cx, async move |cx| {
            if page == SudoPrompt && !core.mock_agent(id.clone(), MockAgentMode::Password) || uninstall && !core.mock_monitor(id.clone(), MockMonitorMode::Demo)
            {
                eprintln!("SHOT {name}: mock setup failed");
                return;
            }
            if page == Widgets {
                let items = [("cpu", WidgetStyle::Line), ("memory", WidgetStyle::Ring), ("disk", WidgetStyle::Bar)]
                    .map(|(id, style)| MonitorWidget { id: id.into(), style });
                if let Err(e) = core.settings().set_monitor_widgets(Some(items.into())).await {
                    eprintln!("SHOT {name}: {e}");
                    return;
                }
            }
            let session = if local {
                core.sessions().open_local()
            } else {
                core.sessions().connect(id.clone())
            };
            core.navigate(AppPage::Terminal);
            let mut fed = false;
            let mut prepared = false;
            let mut requested = false;
            for _ in 0..1500 {
                let Ok(ready) = cx.update(|w, cx| {
                    let s = root.read(cx);
                    let monitor = s.features.monitor.read(cx);
                    if !prepared {
                        if monitor.points.len() < 2
                            || !monitor.host.as_ref().is_some_and(|h| {
                                h.usage.connection == id
                                    && (page == Widgets
                                        || h.gpus.len()
                                            == if local {
                                                1
                                            } else if uninstall {
                                                0
                                            } else {
                                                2
                                            })
                            })
                        {
                            return false;
                        }
                        if page != Widgets {
                            let Some(view) = shell.read(cx).terminal_page.read(cx).views.get(&session).map(|v| v.read(cx)) else {
                                return false;
                            };
                            if !fed {
                                fed = view.drawn_generation() > 0
                                    && core.mock_feed(session.clone(), format!("\x1b[2J\x1b[H{prompt}{output}\r\n{prompt}").into_bytes());
                                return false;
                            }
                            if !view.has_line(output.rsplit("\r\n").next().unwrap()) {
                                return false;
                            }
                        }
                        if page == SudoPrompt && !crate::processes::shot::ready(s, &id, cx) {
                            return false;
                        }
                        let Some(dock) = shell.read(cx).dock().cloned() else { return false };
                        match page {
                            MonitorLocal => dock.update(cx, |d, cx| d.toggle(Dock::Bottom, w, cx)),
                            Widgets => root.read(cx).features.monitor.clone().update(cx, |s, cx| {
                                s.editing = true;
                                cx.notify()
                            }),
                            SystemConfig | BenchConfirm | BenchResult | BenchCompare | AgentStates | AgentUninstall => {
                                dock.update(cx, |d, cx| d.activate("system", cx))
                            }
                            SudoPrompt => agent::install_agent(&crate::shortcuts::InstallAgent { connection: id.clone() }, w, cx),
                            _ => return false,
                        }
                        prepared = true;
                        return false;
                    }
                    if chart && !can_seed(monitor) {
                        return false;
                    }
                    match page {
                        MonitorLocal => crate::processes::shot::ready(s, &id, cx) && monitor.points.last().is_some_and(|p| p.rx > Some(0) && p.tx > Some(0)),
                        Widgets => monitor.editing,
                        SystemConfig => monitor.summary.dock.is_none() && core.monitor().info(id.clone()).iter().any(|l| l.group == InfoGroup::Gpu),
                        BenchConfirm | BenchResult | BenchCompare => {
                            if !requested && monitor.summary.dock.is_none() {
                                requested = crate::bench::shot::present(page, &root, w, cx);
                            }
                            requested && shell.read(cx).sheet.is_some()
                        }
                        SudoPrompt => s
                            .prompts()
                            .pending
                            .iter()
                            .any(|p| matches!(p.kind, rokan_app::prompts::PromptKind::Sudo { .. })),
                        AgentUninstall if requested => shell.read(cx).sheet.is_some(),
                        AgentUninstall | AgentStates => {
                            if monitor.summary.dock.is_some()
                                || !core
                                    .monitor()
                                    .agent(id.clone())
                                    .is_some_and(|a| a.state == MonitorAgentState::Running && !a.failed)
                            {
                                return false;
                            }
                            if uninstall {
                                agent::confirm(id.clone(), w, cx);
                                requested = true;
                                return false;
                            }
                            true
                        }
                        _ => false,
                    }
                }) else {
                    return;
                };
                if ready {
                    let _ = cx.update(|w, cx| {
                        if chart {
                            seed(&root, cx);
                        }
                        page.after_transition(motion, w)
                    });
                    return;
                }
                cx.background_executor().timer(Duration::from_millis(10)).await;
            }
            eprintln!("SHOT {name}: timed out waiting for monitor");
        })
        .detach()
}

#[gpui_kit::test]
fn monitor_shots_and_agent_close_on_lock(cx: &mut gpui_kit::TestAppContext) {
    use crate::{
        bridge::wait_until,
        shell::tests::{open, shutdown},
    };
    use ShotPage::*;
    use rokan_app::backend::mock::MockScenario;
    let pages = [MonitorLocal, Widgets, AgentStates, SudoPrompt, AgentUninstall];
    if crate::shot::check_output(&pages) {
        return;
    }
    for page in pages {
        let scenario = if matches!(page, MonitorLocal | Widgets) {
            MockScenario::Showcase
        } else {
            MockScenario::Management
        };
        let (root, shell, cx) = open(cx, scenario);
        let core = root.read_with(cx, |s, _| s.core().clone());
        if page == AgentUninstall {
            futures::executor::block_on(core.set_password(None, "temporary-password".into())).unwrap()
        }
        cx.update(|w, cx| crate::shot::prepare(page, shell.clone(), w, cx));
        wait_until(cx, |cx| {
            cx.executor().advance_clock(Duration::from_millis(10));
            root.read_with(cx, |s, cx| {
                let m = s.features.monitor.read(cx);
                match page {
                    MonitorLocal => {
                        m.seeded
                            && s.features.processes.read(cx).rows.first().is_some_and(|r| r.cpu_permille.is_some())
                            && m.points.len() == monitor_live_seconds() as usize
                            && m.host.as_ref().is_some_and(|h| h.usage.connection == m.local)
                    }
                    Widgets => m.editing && m.seeded,
                    AgentStates => m.summary.dock.is_none() && shell.read(cx).terminal().is_some_and(|v| v.read(cx).has_line("NVIDIA L4, 34 %")),
                    SudoPrompt => {
                        m.seeded
                            && s.prompts()
                                .pending
                                .iter()
                                .any(|p| matches!(p.kind, rokan_app::prompts::PromptKind::Sudo { .. }))
                    }
                    AgentUninstall => shell.read(cx).sheet.is_some(),
                    _ => unreachable!(),
                }
            })
        });
        crate::shot::finish_frames(cx);
        if matches!(page, MonitorLocal | SudoPrompt) {
            root.read_with(cx, |s, cx| {
                let m = s.features.monitor.read(cx);
                let tail = &m.points[m.points.len() - 12..];
                assert!(tail.windows(2).any(|p| p[0].cpu != p[1].cpu));
                assert!(tail.windows(2).any(|p| p[0].read != p[1].read));
                assert!(m.points.windows(2).all(|p| p[0].at < p[1].at && !p[1].gap));
                assert!(m.points.iter().all(|p| p.rx.is_some() && p.tx.is_some() && p.cpu.is_some()));
            });
        }
        if page == MonitorLocal {
            let space = cx.debug_bounds("monitor-process-space").unwrap();
            let list = cx.debug_bounds("monitor-process-list").unwrap();
            assert_eq!(list.size.height, gpui_kit::px(10. * 22.));
            assert!(list.bottom() <= space.bottom() && space.bottom() - list.bottom() < gpui_kit::px(22.));
        }
        if page == SudoPrompt {
            assert!(cx.debug_bounds("monitor-interface-names").is_some());
            assert_eq!(cx.debug_bounds("form-dialog").unwrap().size.width, gpui_kit::px(448.));
        }
        if matches!(page, AgentStates | AgentUninstall) {
            let uptime = cx.debug_bounds("system-detail-uptime").unwrap();
            assert_eq!(uptime.size.height, root.read_with(cx, |s, _| gpui_kit::px(s.theme().metrics.h24)));
            let row = cx.debug_bounds("system-agent-row").unwrap();
            assert!(row.size.height <= gpui_kit::px(28.));
        }
        if page == AgentUninstall {
            let warning = cx.debug_bounds("monitor-agent-uninstall-warning").unwrap();
            let text = cx.debug_bounds("warning-message").unwrap();
            assert!(text.left() > warning.left() && text.right() <= warning.right());
            assert!(text.size.height >= gpui_kit::px(32.));
            futures::executor::block_on(core.lock());
            wait_until(cx, |cx| shell.read_with(cx, |s, _| s.sheet.is_none()));
        }
        shutdown(&root, cx)
    }
}
