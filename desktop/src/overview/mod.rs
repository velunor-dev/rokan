//! Mirrors RokanViews/Overview/OverviewPage.swift. Views share window-local actions through Store.
pub(crate) mod actions;
pub mod activity;
pub(crate) mod batch;
mod bottom;
pub(crate) mod cells;
mod columns;
mod desktop_detail;
pub(crate) mod desktops;
pub(crate) mod desktops_shot;
#[cfg(test)]
mod desktops_tests;
mod inspector;
mod table;
mod toolbar;
use crate::{
    bridge::Store,
    icons::icon,
    theme::{Theme, ThemeColorName::*},
    ui,
};
use gpui_kit::{AnyElement, AnyView, App, Context, Div, Entity, Window, base, div, prelude::*, px};
use rokan_app::{
    app::ModelId,
    hosts::{HostsContent as Content, HostsSnapshot},
    i18n::{label_args, t},
    icons::Icon as Glyph,
    layout::DetailSection,
};
pub use table::HostsView;

pub fn panel(id: &'static str, store: Entity<Store>, cx: &mut App) -> AnyView {
    match id {
        "batch-results" => cx.new(|cx| batch::Results::new(store, cx)).into(),
        "overview-bottom" => bottom::panel(store, cx),
        "host-detail" => {
            let pulses = [ModelId::Tunnels, ModelId::Desktops].map(|model| store.read(cx).pulse(model).clone());
            let costs = store.read(cx).features.costs.clone();
            cx.new(|cx| {
                for pulse in &pulses {
                    cx.observe(pulse, |_, _, cx| cx.notify()).detach()
                }
                cx.observe(&costs, |_, _, cx| cx.notify()).detach();
                inspector::Inspector::new(store)
            })
            .into()
        }
        _ => unreachable!(),
    }
}
pub(crate) fn detail_defaults(desktop: bool) -> Vec<DetailSection> {
    let ids = ["desktop", "resources", "system", "costs", "processes", "containers"];
    ids[!desktop as usize..]
        .iter()
        .map(|id| DetailSection {
            id: (*id).into(),
            collapsed: *id == "system",
        })
        .collect()
}
pub(crate) fn arg(key: &str, name: &str, value: String) -> String {
    label_args(key.into(), [(name.into(), value)].into())
}
pub(crate) fn note_bar(theme: &Theme) -> Div {
    let m = &theme.metrics;
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_between()
        .gap(px(m.spacing[3]))
        .h(px(m.spacing[6]))
        .px(px(m.spacing[2]))
        .border_b(px(m.separator))
        .border_color(theme.color(Hairline))
        .bg(theme.color(Panel))
        .text_size(px(m.caption))
        .text_color(theme.color(TextTertiary))
}
pub(crate) fn measure(text: gpui_kit::SharedString, size: f32, w: &Window) -> f32 {
    let run = w.text_style().to_run(text.len());
    f32::from(w.text_system().shape_line(text, px(size), &[run], None).width)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        bridge::{draw, wait_until},
        shell::tests::{open, shutdown},
    };
    use gpui_kit::{
        Modifiers, OperatingSystem, PlatformInfo, PlatformTarget, TestAppContext, VisualTestContext,
        test::{TestQueryExt, TestWindowExt},
    };
    use rokan_app::{backend::mock::MockScenario, settings::ColumnsEdit};

    #[gpui_kit::test]
    fn a_column_title_explains_itself_in_place(cx: &mut TestAppContext) {
        let (store, _, cx) = open(cx, MockScenario::Populated { connections: 4, groups: 1 });
        cx.update(|w, _| w.activate_window());
        draw(cx);
        let tip = format!("tooltip: {}", rokan_app::i18n::t("ui-tip-col-latency")).leak();
        let title = cx.debug_bounds("hosts-header-latency").unwrap();
        let host = cx.debug_bounds("hosts-header-host").unwrap();
        assert_eq!((title.top(), title.size.height), (host.top(), host.size.height));
        cx.simulate_mouse_move(title.center(), None, Default::default());
        draw(cx);
        crate::shot::finish_frames(cx);
        assert!(cx.debug_bounds(tip).is_some());
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn table_multi_select_and_keys(cx: &mut TestAppContext) {
        for (os, primary, other) in [
            (OperatingSystem::Mac, Modifiers::command(), Modifiers::control()),
            (OperatingSystem::Windows, Modifiers::control(), Modifiers::command()),
        ] {
            cx.set_platform_info(PlatformInfo {
                os,
                target: PlatformTarget::Native,
            });
            let (store, shell, cx) = open(cx, MockScenario::Populated { connections: 4, groups: 1 });
            let view = shell.read_with(cx, |s, _| s.hosts().clone());
            for (i, mods, n) in [(0, Modifiers::none(), 1), (2, Modifiers::shift(), 3), (1, primary, 2), (2, other, 1)] {
                let point = cx.debug_bounds(["host-row-0", "host-row-1", "host-row-2"][i]).unwrap().center();
                cx.simulate_click(point, mods);
                draw(cx);
                assert_eq!(view.read_with(cx, |v, _| v.selection.len()), n, "{os:?} {i}");
                cx.update(|_, cx| ui::clipboard::copy("unchanged".into(), cx));
                cx.simulate_keystrokes(if cfg!(target_os = "macos") { "cmd-c" } else { "ctrl-c" });
                let expected = if n == 1 {
                    view.read_with(cx, |v, cx| v.store.read(cx).core().hosts().address(v.selected().unwrap().to_owned()))
                } else {
                    "unchanged".into()
                };
                assert_eq!(cx.update(|_, cx| cx.read_from_clipboard().unwrap().text()), Some(expected));
            }
            let first = cx.debug_bounds("host-row-0").unwrap().center();
            cx.simulate_click(first, Modifiers::shift());
            draw(cx);
            assert_eq!(view.read_with(cx, |v, _| v.selection.len()), 3, "{os:?}");
            cx.simulate_keystrokes("up");
            draw(cx);
            assert_eq!(view.read_with(cx, |v, _| v.selection.keys().copied().collect::<Vec<_>>()), [0], "{os:?}");
            cx.simulate_keystrokes("delete");
            draw(cx);
            cx.update(|w, _| assert!(w.try_find("dialog-confirm").is_some()));
            cx.simulate_keystrokes("escape");
            draw(cx);
            assert_eq!(store.read_with(cx, |s, _| s.hosts().total), 4);
            shutdown(&store, cx);
        }
    }

    #[gpui_kit::test]
    fn a_revoke_question_is_cancelled_by_enter_and_by_a_stack_that_refuses_it(cx: &mut TestAppContext) {
        use futures::executor::block_on;
        use rokan_app::deployments::{DeleteTarget, PromptAnswer, RevokeStep};
        let (store, _, cx) = open(cx, MockScenario::Showcase);
        let core = store.read_with(cx, |s, _| s.core().clone());
        let keys = core.keys();
        let id = block_on(keys.generate("temporary".into())).unwrap();
        let ids = [0; 2].map(|_| {
            let target = keys.state().targets.remove(0);
            block_on(keys.deploy(id.clone(), target.connection.clone(), target.target)).unwrap();
            target.connection
        });
        let actions = store.read_with(cx, |s, _| s.overview.clone());
        let total = core.hosts().state().total;
        let RevokeStep::Ask { prompt } = block_on(core.begin_delete(DeleteTarget::Hosts { ids: ids.to_vec() })) else {
            panic!()
        };
        let (ticket, local) = (prompt.ticket, gpui_kit::SharedString::from(prompt.other.clone().unwrap()));
        cx.update(|w, cx| actions.update(cx, |a, cx| a.ask(actions::Question::Revoke(prompt.into()), w, cx)));
        draw(cx);
        crate::shot::tab_to(local, cx);
        crate::shot::press("enter", cx);
        cx.run_until_parked();
        assert_eq!(core.hosts().state().total, total);
        assert_eq!(block_on(core.answer_revoke(ticket, PromptAnswer::Action)), RevokeStep::Cancelled);

        core.mock_alternative(rokan_app::backend::mock::MockAlternative::Confirm);
        let mut step = block_on(core.begin_delete(DeleteTarget::Hosts { ids: ids.to_vec() }));
        for _ in 0..2 {
            let RevokeStep::Ask { prompt } = step else { panic!("{step:?}") };
            step = block_on(core.answer_revoke(prompt.ticket, PromptAnswer::Action));
        }
        let RevokeStep::Ask { prompt } = step else { panic!("{step:?}") };
        let ticket = prompt.ticket;
        cx.update(|w, cx| {
            crate::import::open(&crate::shortcuts::OpenImporter { kind: None }, w, cx);
            actions.update(cx, |a, cx| a.ask(actions::Question::Revoke(prompt.into()), w, cx))
        });
        wait_until(cx, |cx| actions.read_with(cx, |a, _| a.error.text().is_some()));
        assert_eq!(block_on(core.answer_revoke(ticket, PromptAnswer::Action)), RevokeStep::Cancelled);
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn columns_fit_by_priority(cx: &mut TestAppContext) {
        let (store, _, cx) = open(cx, MockScenario::Overview);
        store.read_with(cx, |s, _| {
            let cols = columns::merged(s);
            let visible = |width| ui::table_layout::fit(&cols, width, 1.).into_iter().map(|c| c.id).collect::<Vec<_>>();
            let wide = visible(896.);
            let narrow = visible(1024. - 224. - 320.);
            assert!(narrow.len() < wide.len());
            assert_eq!(narrow, ["name", "cpu", "memory", "actions"]);
            assert_eq!(ui::table_layout::min_width(&cols, 0., 1.), 200.);
            let mut custom = cols.clone();
            custom.iter_mut().find(|c| c.id == "host").unwrap().user_set = true;
            let fitted = ui::table_layout::fit(&custom, 300., 1.);
            assert_eq!(fitted.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["name", "host", "actions"]);
            assert!(fitted.iter().all(|c| c.width >= c.min as f32));
            assert_eq!(visible(896.), wide);
        });
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn column_chooser_edits(cx: &mut TestAppContext) {
        let (store, _, cx) = open(cx, MockScenario::Overview);
        let settings = store.read_with(cx, |s, _| s.core().settings());
        let edit = |e, cx: &mut gpui_kit::VisualTestContext| cx.update(|_, cx| columns::edit(&store, e, cx));
        edit(ColumnsEdit::Visible { id: "port".into(), on: true }, cx);
        wait_until(cx, |_| {
            settings
                .table("hosts".into())
                .is_some_and(|s| s.columns.iter().any(|c| c.id == "port" && c.visible && c.user_set))
        });
        let order = store.read_with(cx, |s, _| columns::arrange(s, "port", "name"));
        edit(order, cx);
        wait_until(cx, |_| settings.table("hosts".into()).unwrap().columns[0].id == "port");
        edit(ColumnsEdit::Reset, cx);
        wait_until(cx, |_| settings.table("hosts".into()).is_none_or(|s| s.columns.is_empty()));
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn inspector_sections_persist(cx: &mut TestAppContext) {
        let (store, _, cx) = open(cx, MockScenario::Showcase);
        cx.simulate_keystrokes("down");
        wait_until(cx, |cx| store.read_with(cx, |s, _| s.hosts().selected.is_some()));
        draw(cx);
        let section = cx.debug_bounds("detail-system").unwrap();
        let first = cx.debug_bounds("detail-resources").unwrap_or(section);
        cx.update(|w, _| {
            let quads = &w.painted_scene().quads;
            let center = section.scale(w.scale_factor()).center();
            let top = first.scale(w.scale_factor()).top();
            let line = px(1.).scale(w.scale_factor());
            let solid = |hex| Some(gpui_kit::rgb(hex).into());
            let rules = || {
                quads
                    .iter()
                    .filter(|q| q.background.as_solid() == solid(0x353636) && q.bounds.contains(&center))
            };
            assert!(rules().any(|q| q.content_mask.bounds.size.width == line));
            assert!(rules().any(|q| q.content_mask.bounds.size.height == line));
            assert!(quads.iter().any(|q| q.background.as_solid() == solid(0x1b1b1c) && q.bounds.bottom() == top));
            assert!(quads.iter().any(|q| q.background.as_solid() == solid(0x222223) && q.bounds.contains(&center)));
        });
        let expanded = |cx: &mut VisualTestContext| cx.update(|w, _| w.find("detail-system").expanded());
        assert_eq!(expanded(cx), Some(false));
        cx.simulate_click(section.center(), Modifiers::none());
        wait_until(cx, |cx| {
            store.read_with(cx, |s, _| {
                s.core()
                    .settings()
                    .layout("overview".into())
                    .is_some_and(|l| l.sections.iter().any(|r| r.id == "system" && !r.collapsed))
            })
        });
        crate::shot::finish_frames(cx);
        assert_eq!(expanded(cx), Some(true));
        assert!(!cx.debug_bounds("value-auth").unwrap().is_empty());
        shutdown(&store, cx);
    }
    #[test]
    fn activity_marks_seen_only_when_visible() {
        for (visible, locked, unread, expected) in [
            (true, false, 1, true),
            (false, false, 1, false),
            (true, true, 1, false),
            (true, false, 0, false),
        ] {
            assert_eq!(activity::readable(visible, locked, unread), expected);
        }
    }
    #[gpui_kit::test]
    fn bell_badge_and_popover(cx: &mut TestAppContext) {
        let (store, _, cx) = open(cx, MockScenario::Overview);
        let core = store.read_with(cx, |s, _| s.core().clone());
        core.sessions().open_local();
        wait_until(cx, |cx| store.read_with(cx, |s, _| s.boot().page == rokan_app::app::AppPage::Terminal));
        draw(cx);
        assert!(futures::executor::block_on(core.mock_overview()));
        wait_until(cx, |cx| store.read_with(cx, |s, _| s.activity().unread_alerts > 0));
        let unread = store.read_with(cx, |s, _| s.activity().unread_alerts);
        draw(cx);
        assert!(unread > 0);
        let pos = cx.update(|w, _| w.find_by_label(&rokan_app::i18n::t("ui-notifications")).bounds().center());
        cx.simulate_click(pos, Modifiers::none());
        draw(cx);
        assert!(cx.debug_bounds("bell-activity").is_some());
        wait_until(cx, |cx| store.read_with(cx, |s, _| s.activity().unread_alerts == 0));
        shutdown(&store, cx);
    }
    #[gpui_kit::test]
    fn large_fetches_visible_blocks_only(cx: &mut TestAppContext) {
        let (store, shell, cx) = open(
            cx,
            MockScenario::Populated {
                connections: 5000,
                groups: 200,
            },
        );
        let view = shell.read_with(cx, |shell, _| shell.hosts().clone());
        view.read_with(cx, |v, _| {
            assert!(!v.fetched().is_empty() && v.fetched().iter().all(|offset| [0, 200].contains(offset)));
        });
        let group = cx.debug_bounds("host-group-0").unwrap();
        let host = cx.debug_bounds("host-row-0").unwrap();
        assert_eq!(group.size.height, px(28.));
        assert_eq!(group.bottom(), host.top());
        assert_eq!(host.size.height, px(32.));
        for index in (0..5000).step_by(400).chain([4999, 0]) {
            let display = store.read_with(cx, |s, _| table::display_for(&s.hosts().sections, index).unwrap());
            let before = view.read_with(cx, |v, _| v.fetched().len());
            cx.update(|_, cx| HostsView::scroll_to(&view, display, cx));
            draw(cx);
            view.read_with(cx, |v, cx| {
                let id = &v.store.read(cx).core().hosts().rows(index, 1).rows[0].id;
                assert!(v.rendered().contains(id), "row {index} at {display} missing from {:?}", v.rendered());
                assert!((1..=60).contains(&v.rendered().len()));
                assert!(v.fetched()[before..].iter().all(|offset| offset.abs_diff(index) <= 200));
            });
        }
        let point = cx.debug_bounds("host-row-0").unwrap().center();
        for index in 1..=8 {
            let display = store.read_with(cx, |s, _| table::display_for(&s.hosts().sections, index).unwrap());
            cx.update(|_, cx| HostsView::scroll_to(&view, display, cx));
            cx.run_until_parked();
        }
        let id = store.read_with(cx, |s, _| s.core().hosts().rows(8, 1).rows.pop().unwrap().id);
        view.read_with(cx, |v, _| assert_eq!(v.rendered().first(), Some(&id)));
        cx.simulate_click(point, Modifiers::none());
        view.read_with(cx, |v, _| assert_eq!(v.selected(), Some(id.as_str())));
        let actions = store.read_with(cx, |s, _| s.overview.clone());
        cx.update(|w, cx| {
            actions.update(cx, |a, cx| {
                a.start_batch("", w, cx);
                let hosts = a.core.hosts();
                let revision = hosts.state().revision;
                assert!(hosts.visible_ids(revision.wrapping_add(1)).is_none());
                let ids = hosts.visible_ids(revision).unwrap();
                assert_eq!(ids.len(), 5000);
                assert_eq!(ids[8], id);
                a.toggle_batch(&ids[..200], cx);
            })
        });
        draw(cx);
        assert!(cx.debug_bounds("selected-row-0").is_some());
        assert!(cx.debug_bounds("selected-row-199").is_none());
        shutdown(&store, cx);
    }
}
