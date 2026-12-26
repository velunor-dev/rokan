//! Mirrors Rokan/ProbeShots.swift. Use the same mock terminal and readiness checks as system configuration.
use super::*;
use crate::{shell::Shell, shot::ShotPage};
pub(crate) const HOST: &str = "5c020000-0000-4000-8000-000000000000";

pub fn prepare(page: ShotPage, shell: Entity<Shell>, window: &mut Window, cx: &mut App) {
    let root = shell.read(cx).store.clone();
    if !root.read(cx).core().mock_agent(HOST.into(), rokan_app::backend::mock::MockAgentMode::Running) {
        eprintln!("SHOT {}: benchmark mock setup failed", page.name());
        return;
    }
    root.read(cx).features.bench.clone().update(cx, |s, _| s.preview = true);
    monitor::shot::prepare(page, shell, window, cx)
}
pub(crate) fn present(page: ShotPage, root: &Entity<Store>, w: &mut Window, cx: &mut App) -> bool {
    let model = root.read(cx).core().bench();
    if model.availability(HOST.into()) != BenchAvailability::Ready {
        return false;
    }
    let page = match page {
        ShotPage::BenchConfirm => Page::Confirm,
        ShotPage::BenchResult => {
            let Some(r) = model.history(HOST.into()).into_iter().next() else {
                return false;
            };
            Page::Result(r.id)
        }
        ShotPage::BenchCompare => Page::Compare,
        _ => unreachable!(),
    };
    flow::present(root.clone(), HOST.into(), page, true, w, cx);
    true
}

#[gpui_kit::test]
fn bench_and_system_shots(cx: &mut gpui_kit::TestAppContext) {
    use crate::{
        bridge::wait_until,
        shell::tests::{open, shutdown},
    };
    use ShotPage::*;
    use rokan_app::backend::mock::MockScenario;
    let pages = [SystemConfig, BenchConfirm, BenchResult, BenchCompare];
    if crate::shot::check_output(&pages) {
        return;
    }
    for page in pages {
        let config = page == SystemConfig;
        let (root, shell, cx) = open(cx, if config { MockScenario::Showcase } else { MockScenario::Management });
        cx.update(|w, cx| crate::shot::prepare(page, shell.clone(), w, cx));
        wait_until(cx, |cx| {
            cx.executor().advance_clock(std::time::Duration::from_millis(10));
            shell.read_with(cx, |s, cx| {
                if config {
                    let store = s.store.read(cx);
                    s.terminal().is_some_and(|v| v.read(cx).has_line("NVIDIA L4, 34 %"))
                        && store.features.monitor.read(cx).summary.dock.is_none()
                        && store
                            .core()
                            .monitor()
                            .info(HOST.into())
                            .iter()
                            .any(|l| l.group == rokan_app::monitor::InfoGroup::Gpu)
                } else {
                    s.sheet.is_some()
                }
            })
        });
        crate::shot::finish_frames(cx);
        if config {
            assert!(cx.debug_bounds("system-config-gpu").is_some())
        } else if page == BenchCompare {
            let first = cx.debug_bounds("bench-candidate-0").unwrap();
            let sixth = cx.debug_bounds("bench-candidate-5").unwrap();
            let stride = root.read_with(cx, |s, _| px(s.theme().metrics.h44 + s.theme().metrics.spacing[0]));
            assert_eq!(first.size.height, stride);
            assert_eq!(sixth.origin.y - first.origin.y, stride * 5.);
        }
        shutdown(&root, cx);
    }
}
