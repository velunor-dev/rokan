//! Mirrors RokanViews/Sidebar/Sidebar.swift and WindowState. Group expansion is per window.
//! A new or cancelled field invalidates outstanding saves. Never publish marked input.
mod lines;
mod rows;
use crate::{
    bridge::Store,
    icons::icon,
    overview::{self, actions::Question},
    theme::ThemeColorName::*,
    ui,
};
use gpui_kit::{
    AnyElement, AnyView, App, Context, Entity, Focusable as _, Window,
    base::{self, input::InputState},
    div,
    prelude::*,
    px,
};
use lines::{Groups, Line};
use rokan_app::{
    app::AppPage,
    hosts::{GroupNode, Scope},
    i18n::t,
    icons::Icon as Glyph,
};
use std::rc::Rc;

pub fn panel(page: AppPage, store: Entity<Store>, cx: &mut App) -> AnyView {
    cx.new(|cx| {
        cx.observe(&store.read(cx).features.monitor.clone(), |_, _, cx| cx.notify()).detach();
        cx.observe(&store.read(cx).features.forwards.clone(), |_: &mut Sidebar, _, cx| cx.notify())
            .detach();
        cx.observe(&store, |s: &mut Sidebar, store, cx| {
            if store.read(cx).boot().lock.locked {
                s.naming = None;
                s.error = None;
            }
            s.groups
                .expanded
                .retain(|id| store.read(cx).hosts().groups.iter().any(|g| Some(&g.id) == id.as_ref()));
            cx.notify()
        })
        .detach();
        Sidebar {
            page,
            store,
            groups: Groups::default(),
            naming: None,
            error: None,
            scroll: base::VirtualListScrollHandle::new(),
            animation: None,
            menu_anchor: None,
        }
    })
    .into()
}
struct Naming {
    id: String,
    input: Entity<InputState>,
    saving: bool,
}
struct Sidebar {
    page: AppPage,
    store: Entity<Store>,
    groups: Groups,
    naming: Option<Naming>,
    error: Option<String>,
    scroll: base::VirtualListScrollHandle,
    animation: Option<(Option<String>, bool)>,
    menu_anchor: Option<String>,
}
impl Sidebar {
    fn start(&mut self, group: Option<&GroupNode>, w: &mut Window, cx: &mut Context<Self>) {
        let input = ui::input_state(t("ui-group-new"), t("ui-group-new"), false, w, cx);
        if let Some(g) = group {
            ui::fill_input(&input, g.name.clone(), w, cx)
        }
        input.focus_handle(cx).focus(w, cx);
        ui::on_enter(&input, w, cx, |s, _, _, _, cx| s.save(cx));
        self.naming = Some(Naming {
            id: group.map(|g| g.id.clone()).unwrap_or_default(),
            input,
            saving: false,
        });
        self.error = None;
        cx.notify()
    }
    fn save(&mut self, cx: &mut Context<Self>) {
        let Some(n) = &mut self.naming else { return };
        if n.saving {
            return;
        }
        n.saving = true;
        let input = n.input.clone();
        let name = ui::input_value(&input, cx).to_string();
        input.update(cx, |i, cx| i.set_disabled(true, cx));
        let id = n.id.clone();
        let hosts = self.store.read(cx).core().hosts();
        cx.spawn(async move |weak, cx| {
            let result = if id.is_empty() {
                hosts.create_group(None, name).await.map(drop)
            } else {
                hosts.rename_group(id, name).await
            };
            let _ = weak.update(cx, |s, cx| {
                let Some(n) = &mut s.naming else { return };
                if n.input != input {
                    return;
                }
                if let Err(error) = result {
                    s.error = Some(error.to_string());
                    n.saving = false;
                    input.update(cx, |i, cx| i.set_disabled(false, cx))
                } else {
                    s.naming = None;
                    s.error = None
                }
                cx.notify()
            });
        })
        .detach()
    }
    fn toggle(&mut self, id: Option<String>, open: bool, cx: &mut Context<Self>) {
        self.groups.set(self.page, &id, open);
        self.animation = Some((id, open));
        cx.notify()
    }
    fn filter(&self, w: &mut Window, cx: &mut Context<Self>) -> Entity<InputState> {
        let a = self.store.read(cx).overview.clone();
        if let Some(input) = &a.read(cx).filter {
            return input.clone();
        }
        let input = ui::input_state(t("ui-sidebar-filter"), t("ui-sidebar-filter"), false, w, cx);
        let query = self.store.read(cx).hosts().query.clone();
        if !query.is_empty() {
            ui::fill_input(&input, query, w, cx)
        }
        a.update(cx, |a, cx| {
            let mut last = a.core.hosts().state().query;
            cx.observe(&input, move |a, i, cx| {
                if !i.read(cx).is_composing() && ui::input_value(&i, cx).as_ref() != last {
                    last = ui::input_value(&i, cx).to_string();
                    a.core.hosts().set_query(last.clone())
                }
            })
            .detach();
            a.filter = Some(input.clone());
        });
        input
    }
}
impl Render for Sidebar {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let input = self.filter(w, cx);
        let motion = self.store.read(cx).theme().motion;
        let opening = self.animation.as_ref().is_some_and(|(_, open)| *open);
        let animate = ui::motion::enabled(w, cx);
        let progress = base::motion::Presence::new("sidebar-expand", self.animation.is_some())
            .transition(ui::motion::fold(opening, motion, w, cx))
            .sample(w, cx)
            .progress;
        if progress == 1. {
            self.animation = None;
        }
        let s = self.store.read(cx);
        let theme = s.theme();
        let m = &theme.metrics;
        let mut during = None;
        if let Some((id, false)) = &self.animation {
            let mut previous = self.groups.clone();
            previous.set(self.page, id, true);
            during = Some(previous)
        }
        let model = lines::build(
            self.page,
            s,
            during.as_ref().unwrap_or(&self.groups),
            self.naming.as_ref().map(|n| n.id.as_str()),
            cx,
        );
        let fold = self.animation.as_ref().map(|(id, open)| lines::Fold {
            range: lines::descendants(&model, id),
            progress: if *open { progress } else { 1. - progress },
            open: *open,
            stagger: *open && animate,
        });
        let mut sizes = vec![];
        for l in &model {
            let height = match l {
                Line::Title(_) => m.h40,
                Line::Tags => m.h28 * (s.hosts().tag_counts.len().div_ceil(3) as f32),
                Line::Name(_) => m.h40,
                _ => m.h32,
            };
            let height = match &fold {
                Some(f) if animate && f.range.len() <= ui::motion::HEIGHT_LIMIT && f.range.contains(&sizes.len()) => (height * f.progress).max(m.separator),
                _ => height,
            };
            sizes.extend(std::iter::repeat_n(gpui_kit::size(px(0.), w.pixel_snap(px(height))), l.rows()));
        }
        let scroll = base::v_virtual_list(cx.entity(), "sidebar-list", Rc::new(sizes), move |this, range, w, cx| {
            this.rows(&model, range, fold.as_ref(), w, cx)
        })
        .track_scroll(&self.scroll)
        .flex_1();
        let scroll = ui::viewport("sidebar-list", scroll, self.scroll.clone(), ui::ScrollAxis::Vertical).edge_fade(Background, theme);
        div()
            .flex()
            .flex_col()
            .size_full()
            .p(px(m.spacing[1]))
            .gap(px(m.spacing[3]))
            .child(
                div().debug_selector(|| "sidebar-filter".into()).child(
                    ui::text_input(s.overview.read(cx).filter.as_ref().unwrap(), theme)
                        .icon(Glyph::MagnifyingGlass)
                        .on_escape(move |_, w, cx| {
                            ui::fill_input(&input, "", w, cx);
                            cx.stop_propagation()
                        })
                        .build(),
                ),
            )
            .when_some(self.error.clone(), |e, error| e.child(ui::error_text_small("sidebar-error", error, theme)))
            .child(scroll)
            .when(self.page == AppPage::Terminal, |e| {
                e.children(crate::transfers::sidebar_footer(s, w, cx)).child(
                    ui::button(t("ui-host-new"), ui::ButtonKind::Secondary, ui::ControlSize::Regular)
                        .id("sidebar-host-new")
                        .icon(Glyph::Plus)
                        .on_click(|_, w, cx| w.dispatch_action(Box::new(crate::shortcuts::OpenEditor::default()), cx))
                        .build(theme),
                )
            })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        bridge::{draw, wait_until},
        shell::tests::{open, shutdown},
    };
    use gpui_kit::{
        ElementInputHandler, Modifiers, TestAppContext, VisualTestContext,
        test::{TestInput, TestQueryExt, TestWindowExt},
    };
    use rokan_app::{backend::mock::MockScenario, hosts::HostAction};

    #[gpui_kit::test]
    fn sidebar_lines_match_mac(cx: &mut TestAppContext) {
        let (store, _, cx) = open(cx, MockScenario::Overview);
        store.read_with(cx, |s, cx| {
            let lines = |page| lines::build(page, s, &Default::default(), None, cx).iter().map(Line::kind).collect::<Vec<_>>();
            assert_eq!(
                lines(AppPage::Overview),
                [
                    "scope",
                    "scope",
                    "scope",
                    "ui-sidebar-groups",
                    "Production",
                    "Staging",
                    "ui-nav-forwards",
                    "ui-sidebar-tags",
                    "chips"
                ]
            );
            assert_eq!(
                lines(AppPage::Terminal),
                ["Production", "5", "Databases", "5", "Staging", "5", "ungrouped", "5", "ui-nav-forwards"]
            );
        });
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn group_keys_and_rename(cx: &mut TestAppContext) {
        let (store, _, cx) = open(cx, MockScenario::Overview);
        cx.update(|w, cx| {
            use gpui_kit::SharedString;
            for group in store.read(cx).hosts().groups.iter().filter(|g| g.parent.is_none()) {
                let arrow = w.find(SharedString::from(format!("expand-{}", group.id))).bounds();
                let row = w.find(SharedString::from(group.id.clone())).bounds();
                assert_eq!(arrow.center().y, row.center().y, "{}", group.name);
            }
        });
        let point = cx.debug_bounds("group-Production").unwrap().center();
        cx.simulate_click(point, Modifiers::none());
        wait_until(cx, |cx| store.read_with(cx, |s, _| matches!(s.hosts().scope, Scope::Group { .. })));
        draw(cx);
        cx.simulate_keystrokes("right");
        draw(cx);
        assert!(cx.debug_bounds("group-Databases").is_some());
        cx.simulate_keystrokes("left");
        draw(cx);
        assert!(cx.debug_bounds("group-Databases").is_none());
        cx.simulate_keystrokes("space");
        draw(cx);
        assert!(cx.debug_bounds("group-Databases").is_some());
        cx.simulate_keystrokes("enter");
        draw(cx);
        assert!(cx.debug_bounds("group-naming").is_some());
        cx.simulate_keystrokes("x enter");
        wait_until(cx, |cx| store.read_with(cx, |s, _| s.hosts().groups.iter().all(|g| g.name != "Production")));
        assert!(store.read_with(cx, |s, _| s.hosts().groups.iter().any(|g| g.name == "Productionx")));
        draw(cx);
        let point = cx.debug_bounds("group-Productionx").unwrap().center();
        cx.simulate_click(point, Modifiers::none());
        cx.simulate_keystrokes("delete");
        draw(cx);
        cx.update(|w, _| assert!(w.try_find("dialog-cancel").is_some()));
        cx.simulate_keystrokes("escape");
        assert_eq!(store.read_with(cx, |s, _| s.hosts().groups.len()), 3);
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn a_name_that_ends_leaves_the_focus_in_the_panel(cx: &mut TestAppContext) {
        let (store, shell, cx) = open(cx, MockScenario::Overview);
        for (end, name) in [("escape", "Production"), ("x enter", "Productionx")] {
            let at = cx.debug_bounds("group-Production").unwrap().center();
            cx.simulate_click(at, Modifiers::none());
            wait_until(cx, |cx| store.read_with(cx, |s, _| matches!(s.hosts().scope, Scope::Group { .. })));
            draw(cx);
            cx.simulate_keystrokes("enter");
            draw(cx);
            assert!(cx.debug_bounds("group-naming").is_some());
            cx.simulate_keystrokes(end);
            crate::bridge::poll_until(|| {
                draw(cx);
                cx.debug_bounds("group-naming").is_none() && store.read_with(cx, |s, _| s.hosts().groups.iter().any(|g| g.name == name))
            });
            crate::shot::finish_frames(cx);
            cx.update(|w, cx| {
                assert!(w.focused(cx).is_some_and(|f| f.is_rendered(w)), "{end}");
                assert!(!shell.read(cx).hosts().focus_handle(cx).contains_focused(w, cx), "{end}")
            });
        }
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn filter_composes_with_ime(cx: &mut TestAppContext) {
        let (store, _, cx) = open(cx, MockScenario::Overview);
        cx.update(|w, cx| {
            let input = store.read(cx).overview.read(cx).filter.clone().unwrap();
            input.focus_handle(cx).focus(w, cx);
            let mut handler = TestInput::new(ElementInputHandler::new(w.find_by_label(&t("ui-sidebar-filter")).bounds(), input), w);
            handler.compose_text(None, "zhong", None, cx);
            handler.commit_text("中", cx);
        });
        wait_until(cx, |cx| store.read_with(cx, |s, _| s.hosts().query == "中"));
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn right_clicking_a_host_paints_its_menu_below_the_pointer(cx: &mut TestAppContext) {
        let (store, _, cx) = open(cx, MockScenario::Overview);
        cx.update(|w, cx| {
            w.activate_window();
            store.read(cx).core().navigate(AppPage::Terminal)
        });
        let host = store.read_with(cx, |s, _| {
            let group = s.hosts().groups.iter().find(|g| g.parent.is_none() && g.members > 0).unwrap().id.clone();
            s.core().hosts().group_hosts(Some(group), 0, 1).hosts.pop().unwrap().id
        });
        let row: &str = format!("sidebar-host-{host}").leak();
        crate::bridge::poll_until(|| {
            cx.executor().advance_clock(std::time::Duration::from_millis(16));
            draw(cx);
            cx.debug_bounds(row).is_some()
        });
        let at = cx.debug_bounds(row).unwrap().center();
        cx.update(|w, cx| {
            let id = (0..100usize)
                .map(|n| gpui_kit::ElementId::from(("sidebar-host", n)))
                .find(|id| w.try_find(id.clone()).is_some_and(|e| e.bounds().contains(&at)));
            w.right_click(id.unwrap(), cx)
        });
        draw(cx);
        let surface = |cx: &mut VisualTestContext| {
            cx.update(|w, cx| {
                let fill = store.read(cx).theme().color(crate::theme::ThemeColorName::PanelRaised);
                let edit = w.try_find("ui-host-action-edit")?.bounds().scale(w.scale_factor());
                w.painted_scene()
                    .quads
                    .iter()
                    .filter(|q| q.bounds.contains(&edit.center()))
                    .filter_map(|q| Some((q.bounds, q.background.as_solid()?)))
                    .find(|(_, c)| (c.h, c.s, c.l) == (fill.h, fill.s, fill.l))
                    .map(|(bounds, c)| (bounds, c.a / fill.a))
            })
        };
        let mut seen = vec![];
        for _ in 0..40 {
            cx.executor().advance_clock(std::time::Duration::from_millis(16));
            cx.update(|w, cx| w.simulate_next_frame(cx));
            draw(cx);
            seen.extend(surface(cx));
        }
        let (rest, opacity) = *seen.last().expect("the menu was never painted");
        assert_eq!(opacity, 1.);
        assert!(rest.size.width.0 > 0. && rest.size.height.0 > 0.);
        let scale = cx.update(|w, _| w.scale_factor());
        assert!(rest.top() >= at.y.scale(scale), "opens below the pointer");
        assert!(seen.iter().all(|(b, _)| b.top() <= rest.top()), "slides down into place: {seen:?}");
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn sidebar_shows_all_single_host_actions(cx: &mut TestAppContext) {
        let (store, _, cx) = open(cx, MockScenario::Showcase);
        store.read_with(cx, |s, _| {
            let hosts = s.core().hosts();
            for target in hosts.command_targets() {
                let actions = crate::overview::actions::available(s, std::slice::from_ref(&target.id));
                assert!(actions.iter().any(|a| a.action == HostAction::Connect));
                assert_eq!(actions, hosts.menu(vec![target.id]));
            }
        });
        shutdown(&store, cx);
    }
}
