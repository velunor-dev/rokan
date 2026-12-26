//! Mirrors RokanViews/Monitor and the overview and terminal entry points.
mod agent;
mod cells;
mod display;
pub(crate) use display::usage;
pub(crate) mod grid;
pub(crate) mod panel;
pub mod settings;
pub mod shot;
pub mod store;
mod system;
mod widget_editor;
mod widgets;
pub mod windows_shot;
use crate::{
    bridge::Store,
    dock::PanelDef,
    icons::icon,
    theme::{
        Theme,
        ThemeColorName::{self, *},
    },
    ui,
};
pub use agent::install_agent;
pub(crate) use agent::{confirm as confirm_uninstall, controls as agent_controls, install_controls};
pub(crate) use cells::ink as level_ink;
pub use cells::{cell, cell_tooltip, inspector_resources, latency, sidebar_usage};
use gpui_kit::{AnyElement, App, Context, Div, Entity, Window, div, prelude::*, px};
pub use panel::panel;
use rokan_app::{
    i18n::{Arg, t, tf},
    icons::Icon as Glyph,
    layout::Dock,
    monitor::*,
    settings::{MonitorWidget, WidgetStyle},
};
pub(crate) use widgets::containers as container_summary;
pub(crate) use widgets::{process_usage, processes as process_summary};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        bridge::{draw, loaded_hosts, wait_until},
        shell::tests::{live, open, shutdown},
    };
    use futures::executor::block_on;
    use gpui_kit::{TestAppContext, VisualTestContext, test::TestWindowExt as _};
    use rokan_app::{app::AppPage, backend::mock::MockScenario, hosts::HostStatus};
    use std::time::Duration;

    #[gpui_kit::test]
    fn monitor_store_applies_usage_deltas(cx: &mut TestAppContext) {
        let root = loaded_hosts(cx, MockScenario::Populated { connections: 220, groups: 1 });
        let (core, store) = root.read_with(cx, |s, _| (s.core().clone(), s.features.monitor.clone()));
        for count in [210, 3, 0] {
            assert_eq!(core.mock_monitor_hosts(count), count);
            wait_until(cx, |cx| store.read_with(cx, |s, _| s.usage.len() == count as usize));
            let ids = core.hosts().rows(0, count).rows;
            store.read_with(cx, |s, _| assert!(ids.iter().all(|r| s.usage.contains_key(&r.id))));
        }
        core.shutdown();
    }

    #[gpui_kit::test]
    fn chart_feed_appends_drops_and_resets(cx: &mut TestAppContext) {
        let (root, _, cx) = live(cx);
        let core = root.read_with(cx, |s, _| s.core().clone());
        let monitor = core.monitor();
        let id = monitor.usage_since(None).changed[0].connection.clone();
        monitor.claim(MonitorSlot::Pin, "test".into(), Some(id));
        let mut pts = monitor.detail(MonitorSlot::Pin, None).delta.points;
        assert!(!pts.is_empty());
        let mut next = pts[0].clone();
        next.at += 1;
        pts.truncate(1);
        for (reset, drop, expected) in [(false, 0, 2), (false, 1, 2), (true, 0, 1)] {
            store::merge(
                &mut pts,
                MonitorDelta {
                    points: vec![next.clone()],
                    cursor: 2,
                    reset,
                },
                drop,
            );
            assert_eq!(pts.len(), expected);
            assert_eq!(pts.last(), Some(&next));
            next.at += 1;
        }
        shutdown(&root, cx);
    }

    #[gpui_kit::test]
    fn overview_cells_levels_and_stale(cx: &mut TestAppContext) {
        use MonitorLevel::*;
        let (root, _, cx) = live(cx);
        wait_until(cx, |cx| root.read_with(cx, |s, cx| !s.features.monitor.read(cx).usage.is_empty()));
        draw(cx);
        for key in ["usage-os", "usage-cpu", "usage-memory", "usage-disk", "usage-latency", "usage-merged"] {
            assert!(cx.debug_bounds(key).is_some(), "{key}");
        }
        let mut u = root.read_with(cx, |s, _| s.core().monitor().usage_since(None).changed.remove(0));
        u.stale = true;
        u.latency_high = true;
        u.latency_text = "100 ms".into();
        assert!(cells::reading(&u, "cpu").stale);
        assert!(!cells::reading(&u, "os").stale);
        assert_eq!(cells::reading(&u, "latency").level, High);
        (u.stale, u.status, u.cpu_level, u.cpu_reading_level) = (false, MonitorStatus::Live, Normal, Alert);
        (u.cpu, u.cpu_text, u.sidebar_text) = (Some(950), "95%".into(), "CPU 95%".into());
        assert_eq!(cells::reading(&u, "cpu").level, Alert);
        assert_eq!(cells::sidebar(&u, false).unwrap().1, TextTertiary);
        assert!(!crate::tray::pins::sample(rokan_app::pins::PinMetric::Cpu, Some(&u)).1);
        root.read_with(cx, |s, _| {
            let ink = |id, style| panel::heading_value(id, style, "95%".into(), &u, s.theme()).style().text.color;
            assert_eq!(ink("cpu", WidgetStyle::Line), Some(s.theme().color(StatusAlert)));
            assert_eq!(ink("cpu", WidgetStyle::Bar), None);
            assert_eq!(ink("memory", WidgetStyle::Line), None);
        });
        shutdown(&root, cx);
    }

    #[gpui_kit::test]
    fn bars_of_before_a_failed_reading_are_empty(cx: &mut TestAppContext) {
        let (root, _, cx) = live(cx);
        wait_until(cx, |cx| root.read_with(cx, |s, cx| !s.features.monitor.read(cx).usage.is_empty()));
        root.update(cx, |s, cx| {
            let rows = s.core().hosts().rows(0, 50).rows;
            let row = rows.iter().find(|row| matches!(row.status, HostStatus::Connected { .. })).unwrap();
            for (failure, bars) in [("", true), ("No data", false)] {
                s.features.monitor.update(cx, |m, _| m.usage.get_mut(&row.id).unwrap().failure = failure.into());
                assert_eq!(cells::usage(row, "disk", s, cx).is_some(), bars);
                assert!(cells::usage(row, "load", s, cx).is_some());
            }
        });
        shutdown(&root, cx);
    }

    struct Drawn(Entity<Store>, HostMonitor);
    impl Render for Drawn {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let (h, s) = (&self.1, self.0.read(cx));
            match display::state(Some(&h.usage.connection), true, true, Some(h)) {
                display::State::Live => cells::resources(h, s, cx),
                state => display::message(state, Some(h), s, cx),
            }
        }
    }

    #[gpui_kit::test]
    fn a_mac_without_the_agent_offers_only_the_installation(cx: &mut TestAppContext) {
        let edit = |h: &mut HostMonitor| {
            h.usage.status = MonitorStatus::NeedsAgent;
            h.agent = None;
            h.items = vec![reading("host", 0, Some(1))];
        };
        drawn(cx, edit, |view| {
            assert!(view.update(|w, _| w.try_find("monitor-agent-install").is_some()));
            assert!(view.debug_bounds("warning-message").is_none());
        });
    }

    #[gpui_kit::test]
    fn what_a_missing_agent_is_for_is_told_if_the_core_says_it(cx: &mut TestAppContext) {
        for purpose in [Some("The agent reads the host."), None] {
            let edit = |h: &mut HostMonitor| {
                h.usage.status = MonitorStatus::NeedsAgent;
                h.agent = Some(MonitorAgent {
                    state: MonitorAgentState::Absent,
                    text: "State".into(),
                    detail: None,
                    purpose: purpose.map(str::to_owned),
                    note: String::new(),
                    failed: false,
                    others: 0,
                });
            };
            drawn(cx, edit, |view| {
                assert_eq!(view.debug_bounds("monitor-needs-agent-detail").is_some(), purpose.is_some());
                assert!(view.update(|w, _| w.try_find("monitor-agent-install").is_some()));
            });
        }
    }

    #[gpui_kit::test]
    fn the_inspector_tells_the_age_of_a_stale_reading(cx: &mut TestAppContext) {
        let edit = |h: &mut HostMonitor| h.items = vec![reading("cpu", 7, None), reading("memory", 7, Some(1))];
        drawn(cx, edit, |view| {
            assert!(view.debug_bounds("warning-message").is_some());
            assert!(view.debug_bounds("stale-cpu").is_some());
            assert!(view.debug_bounds("stale-memory").is_none());
        });
    }

    #[gpui_kit::test]
    fn a_host_without_a_load_says_nothing_of_it(cx: &mut TestAppContext) {
        let edit = |h: &mut HostMonitor| {
            h.usage.load_text = "0.42".into();
            assert_eq!(cells::load(h), Some(format!("{} 0.42", t("ui-monitor-load-minute"))));
            (h.usage.load_text, h.text.load) = (String::new(), String::new());
            assert_eq!(cells::load(h), None);
        };
        drawn(cx, edit, |view| assert!(view.update(|w, _| w.try_find("host-load").is_none())));
    }

    fn reading(id: &str, stale_seconds: u64, failed_at: Option<u64>) -> MonitorItem {
        MonitorItem {
            id: id.into(),
            updating: false,
            stale_seconds,
            failed_at,
            reason: "Unsupported".into(),
            detail: String::new(),
        }
    }

    fn drawn(cx: &mut TestAppContext, edit: impl FnOnce(&mut HostMonitor), check: impl FnOnce(&mut VisualTestContext)) {
        let (root, _, cx) = open(cx, MockScenario::Showcase);
        let core = root.read_with(cx, |s, _| s.core().clone());
        let id = rokan_app::backend::mock::SHOWCASE_HOSTS[0].to_string();
        core.sessions().connect(id.clone());
        let monitor = core.monitor();
        monitor.claim(MonitorSlot::Pin, "test".into(), Some(id));
        let live = || monitor.detail(MonitorSlot::Pin, None).host;
        wait_until(cx, |_| live().is_some_and(|h| h.usage.status == MonitorStatus::Live));
        let mut host = live().unwrap();
        edit(&mut host);
        let store = root.clone();
        let (_, view) = cx.add_window_view(|_, _| Drawn(store, host));
        draw(view);
        check(view);
        core.shutdown();
    }

    #[gpui_kit::test]
    fn pane_header_latency(cx: &mut TestAppContext) {
        let (root, _, cx) = live(cx);
        let shown = |cx: &TestAppContext| -> Vec<String> {
            root.read_with(cx, |s, cx| {
                let sessions = s.sessions().sessions.iter().filter(|v| latency(v, s, cx).is_some());
                sessions.map(|v| v.id.clone()).collect()
            })
        };
        wait_until(cx, |cx| !shown(cx).is_empty());
        let core = root.read_with(cx, |s, _| s.core().clone());
        let old = shown(cx).remove(0);
        let session = core.sessions().state().sessions.into_iter().find(|v| v.id == old).unwrap();
        let rokan_app::sessions::SessionTarget::Ssh { connection, .. } = session.target else {
            panic!()
        };
        assert!(core.mock_move_host(connection.clone(), "new.example".into()));
        let new = core.sessions().connect(connection);
        wait_until(cx, |cx| shown(cx).contains(&new));
        assert!(!shown(cx).contains(&old));
        shutdown(&root, cx);
    }

    #[gpui_kit::test]
    fn local_watch_follows_visibility(cx: &mut TestAppContext) {
        let (root, shell, cx) = open(cx, MockScenario::Showcase);
        let core = root.read_with(cx, |s, _| s.core().clone());
        core.sessions().open_local();
        wait_until(cx, |cx| root.read_with(cx, |s, _| s.boot().page == AppPage::Terminal));
        draw(cx);
        assert!(core.monitor().summary().local_usage.is_some());
        let dock = shell.read_with(cx, |s, _| s.dock().unwrap().clone());
        for (panel, watching) in [("commands", false), ("system", true), ("processes", true), ("monitor", true)] {
            dock.update(cx, |d, cx| d.activate(panel, cx));
            draw(cx);
            assert_eq!(core.monitor().summary().local_usage.is_some(), watching, "{panel}");
        }
        for visible in [false, true] {
            root.update(cx, |s, cx| s.set_visible(visible, cx));
            assert_eq!(core.monitor().summary().local_usage.is_some(), visible);
        }
        core.navigate(AppPage::Overview);
        wait_until(cx, |_| core.monitor().summary().local_usage.is_none());
        shutdown(&root, cx);
    }

    #[gpui_kit::test]
    fn claims_follow_focus_and_release(cx: &mut TestAppContext) {
        let (root, shell, cx) = open(cx, MockScenario::Showcase);
        let core = root.read_with(cx, |s, _| s.core().clone());
        for row in core.hosts().rows(0, 2).rows {
            let tab = core.sessions().connect(row.id.clone());
            wait_until(cx, |cx| root.read_with(cx, |s, _| s.sessions().focused.as_ref() == Some(&tab)));
            draw(cx);
            assert_eq!(core.monitor().summary().dock.as_ref(), Some(&row.id));
            assert_eq!(core.processes().state().connection.as_ref(), Some(&row.id));
        }
        shell.update_in(cx, |s, w, cx| s.show(Some(AppPage::Settings), w, cx));
        draw(cx);
        assert_eq!(core.monitor().summary().dock, None);
        assert_eq!(core.processes().state().connection, None);
        shutdown(&root, cx);
    }

    #[gpui_kit::test]
    fn widgets_follow_settings_and_editor_saves(cx: &mut TestAppContext) {
        let (root, _, cx) = open(cx, MockScenario::Showcase);
        let core = root.read_with(cx, |s, _| s.core().clone());
        let mut items = core.settings().monitor_widgets();
        let mut saved = panel::sections(&items, &[]);
        saved.iter_mut().find(|r| r.id == "cpu").unwrap().collapsed = true;
        widget_editor::move_to(&mut items, "network", "cpu");
        let rows = panel::sections(&items, &saved);
        assert_eq!(rows[0].id, "network");
        assert!(rows.iter().find(|r| r.id == "cpu").unwrap().collapsed);
        assert_eq!(items[0].id, "network");
        items[0].style = WidgetStyle::Ring;
        items.push(MonitorWidget {
            id: "swap".into(),
            style: WidgetStyle::Value,
        });
        let store = root.read_with(cx, |s, _| s.features.monitor.clone());
        store.update(cx, |s, cx| s.save_widgets(Some(items.clone()), cx));
        wait_until(cx, |_| core.settings().monitor_widgets() == items);
        shutdown(&root, cx);
    }

    #[gpui_kit::test]
    fn monitor_settings_limits(cx: &mut TestAppContext) {
        let root = loaded_hosts(cx, MockScenario::Showcase);
        let core = root.read_with(cx, |s, _| s.core().clone());
        for expected in [0, 5, 95, 80] {
            block_on(core.monitor().set_limit(MonitorMetric::Cpu, expected)).unwrap();
            assert_eq!(core.monitor().summary().limits.cpu, expected);
        }
        core.shutdown();
    }

    #[gpui_kit::test]
    fn monitor_redraws_only_on_samples(cx: &mut TestAppContext) {
        let (root, _, cx) = open(cx, MockScenario::Showcase);
        root.read_with(cx, |s, _| s.core().sessions().open_local());
        cx.update(|_, cx| gpui_kit::base::set_reduce_motion_preference(gpui_kit::base::ReduceMotionPreference::Reduce, cx));
        wait_until(cx, |cx| root.read_with(cx, |s, cx| s.features.monitor.read(cx).points.len() >= 2));
        draw(cx);
        cx.executor().advance_clock(Duration::from_secs(2));
        draw(cx);
        cx.update(|w, cx| w.simulate_next_frame(cx));
        cx.executor().advance_clock(Duration::from_millis(200));
        cx.run_until_parked();
        assert_eq!(cx.update(|w, cx| w.simulate_next_frame(cx)), 0);
        shutdown(&root, cx);
    }

    #[gpui_kit::test]
    fn a_chart_that_stands_still_follows_the_language(cx: &mut TestAppContext) {
        use rokan_app::i18n::LanguageChoice::Tag;
        if crate::shot::check_output(&[]) {
            return;
        }
        let (root, shell, cx) = open(cx, MockScenario::Showcase);
        let core = root.read_with(cx, |s, _| s.core().clone());
        let load = MonitorWidget {
            id: "load".into(),
            style: WidgetStyle::Line,
        };
        block_on(core.settings().set_monitor_widgets(Some(vec![load]))).unwrap();
        block_on(core.settings().set_language(Tag { tag: "en".into() })).unwrap();
        core.sessions().open_local();
        wait_until(cx, |cx| root.read_with(cx, |s, cx| s.features.monitor.read(cx).points.len() >= 2));
        draw(cx);
        let panel = shell.read_with(cx, |s, cx| s.dock().unwrap().read(cx).panel_view("monitor"));
        let panel = panel.downcast::<panel::MonitorPanel>().unwrap();
        let ticks = |cx: &mut TestAppContext| panel.read_with(cx, |p, _| p.plots["load"].plot().ticks.clone());
        root.update(cx, |s, cx| s.set_visible(false, cx));
        let before = ticks(cx);
        assert!(before[0].contains('.'), "{before:?}");
        block_on(core.settings().set_language(Tag { tag: "ru".into() })).unwrap();
        cx.run_until_parked();
        draw(cx);
        assert_eq!(ticks(cx), before.iter().map(|v| v.replace('.', ",")).collect::<Vec<_>>());
        shutdown(&root, cx);
    }

    #[gpui_kit::test]
    fn the_delay_from_this_computer_has_the_axis_of_the_other_delays(cx: &mut TestAppContext) {
        let (root, shell, cx) = open(cx, MockScenario::Overview);
        let core = root.read_with(cx, |s, _| s.core().clone());
        let delay = MonitorWidget {
            id: "latency".into(),
            style: WidgetStyle::Line,
        };
        block_on(core.settings().set_monitor_widgets(Some(vec![delay]))).unwrap();
        core.sessions().connect(core.hosts().rows(0, 1).rows[0].id.clone());
        core.navigate(rokan_app::app::AppPage::Terminal);
        wait_until(cx, |cx| root.read_with(cx, |s, cx| s.features.monitor.read(cx).points.len() >= 2));
        draw(cx);
        let panel = shell.read_with(cx, |s, cx| s.dock().unwrap().read(cx).panel_view("monitor"));
        let panel = panel.downcast::<panel::MonitorPanel>().unwrap();
        let ticks = panel.read_with(cx, |p, _| p.plots["latency"].plot().ticks.clone());
        assert_eq!(ticks, ["50 ms", "25 ms"]);
        shutdown(&root, cx);
    }

    #[gpui_kit::test]
    fn chart_steps_leave_the_panel_alone(cx: &mut TestAppContext) {
        let (root, shell, cx) = open(cx, MockScenario::Showcase);
        cx.update(|w, _| w.activate_window());
        root.read_with(cx, |s, _| s.core().sessions().open_local());
        wait_until(cx, |cx| root.read_with(cx, |s, cx| s.features.monitor.read(cx).points.len() >= 2));
        draw(cx);
        let panel = shell.read_with(cx, |s, cx| s.dock().unwrap().read(cx).panel_view("monitor"));
        let panel = panel.downcast::<panel::MonitorPanel>().unwrap();
        let draws = |cx: &mut TestAppContext| panel.read_with(cx, |p, _| p.draws);
        let points = |cx: &mut TestAppContext| root.read_with(cx, |s, cx| s.features.monitor.read(cx).points.len());
        let (before, sampled) = (draws(cx), points(cx));
        cx.executor().advance_clock(Duration::from_secs(1));
        wait_until(cx, |cx| points(cx) > sampled);
        draw(cx);
        assert!(draws(cx) > before);
        let (before, sampled) = (draws(cx), points(cx));
        let chart = panel.read_with(cx, |p, _| p.plots["cpu"].view());
        let built = |cx: &mut TestAppContext| chart.read_with(cx, |c, _| c.draws);
        let (clip, slide, span) = panel.read_with(cx, |p, _| p.plots["cpu"].plot().sliding());
        let (left, width) = line_left(clip.unwrap(), cx);
        let start = left(cx);
        let ratio = slide as f32 / span as f32;
        let steps = slide.div_ceil(50);
        assert!(steps > 1);
        for step in 1..steps {
            let n = built(cx);
            cx.executor().advance_clock(Duration::from_millis(50));
            draw(cx);
            assert_eq!(built(cx), n + 1);
            let moved = start - left(cx);
            let expected = ratio * step as f32 / steps as f32 * width;
            assert!((moved - expected).abs() <= 1.01, "step {step}: moved {moved}, expected {expected}");
        }
        assert_eq!(points(cx), sampled);
        assert_eq!(draws(cx), before);
        shutdown(&root, cx);
    }

    fn line_left(
        clip: gpui_kit::Bounds<gpui_kit::Pixels>,
        cx: &mut gpui_kit::VisualTestContext,
    ) -> (impl Fn(&mut gpui_kit::VisualTestContext) -> f32 + use<>, f32) {
        let clip = clip.scale(cx.update(|w, _| w.scale_factor()));
        let left = move |cx: &mut gpui_kit::VisualTestContext| {
            cx.update(|w, _| {
                w.painted_scene()
                    .paths
                    .iter()
                    .map(|p| p.painted_bounds())
                    .find(|b| b.intersects(&clip))
                    .unwrap()
                    .origin
                    .x
                    .0
            })
        };
        (left, clip.size.width.0)
    }

    struct ChartHost(grid::Chart, Theme);
    impl Render for ChartHost {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let content = div().h(px(400.)).w(px(300.)).child(self.0.draw(56., &self.1, true));
            div()
                .size_full()
                .bg(self.1.color(crate::theme::ThemeColorName::Background))
                .child(crate::ui::scroll("scroll", div().w(px(300.)).h(px(100.)), crate::ui::ScrollAxis::Vertical).child(content))
        }
    }

    fn sliding_chart(
        cx: &mut TestAppContext,
    ) -> (
        std::sync::Arc<rokan_app::app::App>,
        Entity<ChartHost>,
        Entity<grid::ChartView>,
        &mut gpui_kit::VisualTestContext,
    ) {
        let root = loaded_hosts(cx, MockScenario::Showcase);
        let core = root.read_with(cx, |s, _| s.core().clone());
        let (host, cx) = cx.add_window_view(|_, cx| {
            let mut chart = grid::Chart::default();
            chart.show(true, &root, cx);
            chart.plot().sample(1_000, Some(10.), None);
            ChartHost(chart, Theme::new(&core.settings().theme()))
        });
        cx.update(|w, _| w.activate_window());
        draw(cx);
        let chart = host.read_with(cx, |h, _| h.0.view());
        host.update(cx, |h, cx| {
            h.0.plot().sample(2_000, Some(60.), None);
            chart.update(cx, |_, cx| cx.notify());
        });
        draw(cx);
        (core, host, chart, cx)
    }

    #[gpui_kit::test]
    fn chart_steps_after_its_scroll_container_scrolls(cx: &mut TestAppContext) {
        use gpui_kit::{ScrollDelta, ScrollEvent, ScrollSource, TouchPhase, point};
        let (core, _, chart, cx) = sliding_chart(cx);
        let built = |cx: &mut TestAppContext| chart.read_with(cx, |c, _| c.draws);
        cx.update(|w, _| w.reset_layout_stats());
        for _ in 0..8 {
            let frames = cx.update(|w, _| w.layout_stats().frames);
            cx.simulate_event(ScrollEvent {
                position: point(px(150.), px(50.)),
                delta: ScrollDelta::Pixels(point(px(0.), px(-2.))),
                modifiers: Default::default(),
                touch_phase: TouchPhase::Moved,
                source: ScrollSource::Pointer,
            });
            if cx.update(|w, _| w.layout_stats().frames) == frames {
                cx.update(|w, cx| w.draw(cx).clear(cx));
            }
        }
        assert!(cx.update(|w, _| w.layout_stats().layer_frames_repainted) >= 1);
        for _ in 0..4 {
            let n = built(cx);
            cx.executor().advance_clock(Duration::from_millis(50));
            draw(cx);
            assert_eq!(built(cx), n + 1);
        }
        core.shutdown();
    }

    #[gpui_kit::test]
    fn chart_slide_ends_one_sample_over(cx: &mut TestAppContext) {
        let (core, host, chart, cx) = sliding_chart(cx);
        let built = |cx: &mut TestAppContext| chart.read_with(cx, |c, _| c.draws);
        let (clip, slide, span) = host.read_with(cx, |h, _| h.0.plot().sliding());
        let (left, width) = line_left(clip.unwrap(), cx);
        let start = left(cx);
        let ratio = slide as f32 / span as f32;
        let steps = slide.div_ceil(50);
        for step in 1..=steps {
            let n = built(cx);
            cx.executor().advance_clock(Duration::from_millis(50));
            draw(cx);
            assert_eq!(built(cx), n + 1);
            let (moved, expected) = (start - left(cx), ratio * step as f32 / steps as f32 * width);
            assert!((moved - expected).abs() <= 1.01, "step {step}: moved {moved}, expected {expected}");
        }
        let (n, end) = (built(cx), left(cx));
        cx.executor().advance_clock(Duration::from_millis(500));
        draw(cx);
        assert_eq!((built(cx), left(cx)), (n, end));
        core.shutdown();
    }

    #[gpui_kit::test]
    fn charts_follow_samples_and_scale(cx: &mut TestAppContext) {
        let (root, _, cx) = open(cx, MockScenario::Showcase);
        let core = root.read_with(cx, |s, _| s.core().clone());
        core.sessions().open_local();
        cx.update(|_, cx| gpui_kit::base::set_reduce_motion_preference(gpui_kit::base::ReduceMotionPreference::Reduce, cx));
        let points = |cx: &mut TestAppContext| root.read_with(cx, |s, cx| s.features.monitor.read(cx).points.len());
        wait_until(cx, |cx| points(cx) >= 2);
        draw(cx);
        let paths = |cx: &mut gpui_kit::VisualTestContext| cx.update(|w, _| format!("{:?}", w.painted_scene().paths));
        for change in ["sample", "scale"] {
            let before = paths(cx);
            match change {
                "sample" => {
                    let sampled = points(cx);
                    cx.executor().advance_clock(Duration::from_secs(1));
                    wait_until(cx, |cx| points(cx) > sampled);
                }
                _ => {
                    block_on(core.settings().set_ui_scale(110)).unwrap();
                    wait_until(cx, |cx| root.read_with(cx, |s, _| s.theme().metrics.scale == 1.1));
                }
            }
            draw(cx);
            let shown = paths(cx);
            cx.update(|w, _| w.refresh());
            draw(cx);
            assert_ne!(shown, before, "{change}");
            assert_eq!(shown, paths(cx), "{change}");
        }
        shutdown(&root, cx);
    }
}
