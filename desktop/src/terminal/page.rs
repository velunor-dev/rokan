//! Window-local state mirrors WindowState.expanded and Watching. Bind frame wakers only
//! for mounted leaves. Search visibility changes independently of frame notifications.
//! Keep the scrollable inputs and the focused view read outside the pane tree so GPUI
//! can reuse tabs and pane headers while rebuilding just the dirty terminal inside it.
//! Cached sections invalidate on page notifications, not on sibling renders borrowing
//! the same page mutably to build listeners.
//! Expanding a pane also focuses it, so take the new snapshot before the sync: the old one names another pane, and
//! dropping the expanded pane's view would lose its search and composition.
//! The page draws its own sheets (sync input, host key, login), because the last two open and go by themselves with the
//! state of the focused session. They open only while no dialog covers the page, or once the last one is gone
//! (Shell::uncovered). They close when the page stops being shown (another page, lock, a maximised dock panel) and when the
//! window is closed or hidden to the tray (shell::hide), but not while the window is only minimised: a hidden window that
//! still shows the page keeps them, untouched, until it is visible again.
use super::banners::Sheet;
use super::{search::SearchChanged, view::TerminalView};
pub(super) use crate::{
    bridge::Store,
    shortcuts::*,
    theme::{Theme, ThemeColorName::*},
    ui::{self, motion},
};
pub(super) use gpui_kit::{AnyElement, App, Context, Div, Entity, Window, base, div, prelude::*, px};
pub(super) use rokan_app::{
    i18n::{label_count, t},
    icons::Icon as Glyph,
    sessions::*,
};
use std::collections::{HashMap, HashSet};

pub(crate) struct ShowHistory;
impl gpui_kit::EventEmitter<ShowHistory> for Store {}

struct Section {
    #[cfg(test)]
    draws: u64,
    page: gpui_kit::WeakEntity<TerminalPage>,
    build: fn(&mut TerminalPage, &mut Window, &mut Context<TerminalPage>) -> Div,
}
impl Render for Section {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(test)]
        {
            self.draws += 1;
        }
        self.page.update(cx, |p, cx| (self.build)(p, w, cx)).unwrap_or_else(|_| div())
    }
}

pub struct TerminalPage {
    tabs: Entity<Section>,
    panes: Entity<Section>,
    row: Entity<Section>,
    pub(super) bar: super::command_bar::Bar,
    pub view: Option<Entity<TerminalView>>,
    pub(super) store: Entity<Store>,
    pub(crate) views: HashMap<String, Entity<TerminalView>>,
    drops: HashMap<String, Entity<super::drops::Drops>>,
    pub(super) expanded: HashSet<String>,
    pub(super) preview: Option<(String, Vec<u32>, f32)>,
    pub(super) size: (f32, f32),
    pub(super) error: Option<String>,
    pub(crate) shot: Option<crate::shot::ShotPage>,
    pub(super) sheet: Option<Sheet>,
    pub(super) life: ui::SheetLife,
    pub(super) reviewed: HashMap<String, u64>,
    pub(super) logins: HashMap<String, u64>,
    pub(super) dismissed: HashMap<String, SessionStatus>,
    pub(super) resolving: HashSet<String>,
    pub(super) installs: HashMap<String, String>,
    watched: bool,
}
#[derive(Clone, Copy)]
pub(super) enum Op {
    Split(Axis, bool),
    Move(Axis, bool),
    NewTab,
    Expand,
    Close,
    CloseTab,
    Duplicate,
    Find,
    Adjacent(bool),
    CommandBar,
    SyncInput,
    ToggleBar,
    End,
}

impl gpui_kit::EventEmitter<Op> for Store {}

pub(super) fn active(snapshot: &SessionsSnapshot) -> Option<&TabView> {
    snapshot.tabs.iter().find(|tab| Some(&tab.id) == snapshot.active.as_ref())
}
pub(super) fn session<'a>(snapshot: &'a SessionsSnapshot, id: &str) -> Option<&'a SessionView> {
    snapshot.sessions.iter().find(|v| v.id == id)
}
impl TerminalPage {
    pub(crate) fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        crate::lock::on_lock(&store, window, cx, |p, _, cx| {
            for drops in p.drops.values() {
                drops.update(cx, |d, _| *d = Default::default())
            }
            p.drops.clear();
        });
        cx.subscribe_in(&store, window, |p, store, op: &Op, w, cx| {
            let id = store.read(cx).sessions().focused.clone();
            if let Some(id) = id {
                p.op(&id, *op, w, cx)
            }
        })
        .detach();
        cx.subscribe_in(&store, window, |p, _, apply: &super::command_bar::Apply, w, cx| p.apply(apply, w, cx))
            .detach();
        cx.on_release(|p, cx| {
            if p.watched {
                p.store.read(cx).core().sessions().set_watched(false)
            }
            // The platform window can hold a view longer than the page, past the next window that shows its terminal.
            for view in p.views.values() {
                view.update(cx, |v, _| v.unbind())
            }
        })
        .detach();
        let page = cx.entity();
        let mut section = |build| {
            cx.new(|cx| {
                cx.observe(&page, |_, _, cx| cx.notify()).detach();
                Section {
                    #[cfg(test)]
                    draws: 0,
                    page: page.downgrade(),
                    build,
                }
            })
        };
        let tabs = section(|p, w, cx| p.tabs(w, cx));
        let panes = section(|p, w, cx| p.tree(w, cx));
        let row = section(Self::command_bar);
        let monitor = store.read(cx).features.monitor.clone();
        panes.update(cx, |_, cx| cx.observe(&monitor, |_, _, cx| cx.notify()).detach());
        Self {
            tabs,
            panes,
            row,
            bar: super::command_bar::Bar::new(window, cx),
            view: None,
            store,
            views: HashMap::new(),
            drops: HashMap::new(),
            expanded: HashSet::new(),
            preview: None,
            size: (0., 0.),
            error: None,
            shot: None,
            sheet: None,
            life: Default::default(),
            reviewed: HashMap::new(),
            logins: HashMap::new(),
            dismissed: HashMap::new(),
            resolving: HashSet::new(),
            installs: HashMap::new(),
            watched: false,
        }
    }
    pub fn sync(&mut self, visible: bool, shown: bool, covered: bool, store: &Entity<Store>, w: &mut Window, cx: &mut Context<Self>) {
        let watched = visible && w.is_window_active();
        if watched != self.watched {
            self.watched = watched;
            store.read(cx).core().sessions().set_watched(watched);
        }
        if store.read(cx).boot().screen == rokan_app::app::BootScreen::Locked {
            self.forget_bar(w, cx)
        }
        if visible || !shown {
            self.sync_sheets(visible, covered, cx)
        }
        let snapshot = store.read(cx).sessions();
        self.drops.retain(|id, _| session(snapshot, id).is_some());
        self.expanded.retain(|id| snapshot.tabs.iter().any(|tab| &tab.id == id && tab.leaves.len() > 1));
        let tab = active(snapshot).filter(|_| visible);
        let ids = tab.map_or(&[][..], |tab| {
            if self.expanded.contains(&tab.id) {
                std::slice::from_ref(&tab.focused)
            } else {
                &tab.leaves
            }
        });
        let shown = ids
            .iter()
            .filter_map(|id| session(snapshot, id))
            .map(|s| {
                (
                    s.id.clone(),
                    (!self.views.contains_key(&s.id)).then(|| s.clone()),
                    matches!(s.target, SessionTarget::Ssh { .. })
                        && matches!(
                            s.status,
                            SessionStatus::Disconnected { .. } | SessionStatus::Reconnecting { .. } | SessionStatus::Failed { .. }
                        ),
                )
            })
            .collect::<Vec<_>>();
        let focus = tab.map(|t| t.focused.clone());
        if self.preview.as_ref().is_some_and(|(id, ..)| !tab.is_some_and(|t| &t.id == id)) {
            self.preview = None
        }
        self.views.retain(|id, v| {
            if !shown.iter().any(|(sid, ..)| sid == id) {
                v.update(cx, |v, _| v.unbind());
                false
            } else {
                true
            }
        });
        for (id, s, dim) in shown {
            if let Some(s) = s {
                let drops = self.drops.entry(id.clone()).or_insert_with(|| cx.new(|_| Default::default())).clone();
                let view = cx.new(|cx| {
                    let mut v = TerminalView::new(store.clone(), &s, drops, w, cx);
                    v.page_search = true;
                    v
                });
                cx.subscribe(&view, |_, _, _: &SearchChanged, cx| cx.notify()).detach();
                self.views.insert(s.id, view);
            }
            self.views[&id].update(cx, |v, cx| v.set_dimmed(dim, cx));
        }
        let next = focus.and_then(|id| self.views.get(&id).cloned());
        let changed = self.view != next;
        self.view = next;
        if visible || changed {
            cx.notify()
        }
    }
    pub(super) fn op(&mut self, id: &str, op: Op, w: &mut Window, cx: &mut Context<Self>) {
        let store = self.store.read(cx);
        let s = store.core().sessions();
        let Some(tab) = active(store.sessions()).filter(|t| t.leaves.iter().any(|v| v == id)) else {
            return;
        };
        let tab = tab.id.clone();
        let id = id.to_owned();
        let result = match op {
            Op::Expand => {
                if !self.expanded.remove(&tab) && s.expand_pane(id.clone()) {
                    self.expanded.insert(tab);
                }
                let store = self.store.clone();
                store.update(cx, |s, cx| {
                    if s.refresh(rokan_app::app::ModelId::Sessions) {
                        cx.notify()
                    }
                });
                self.sync(true, true, true, &store, w, cx);
                return;
            }
            Op::CommandBar => {
                if crate::files::focus_path(store.features.files.clone(), w, cx) {
                    return;
                }
                if self.view.is_none() {
                    w.dispatch_action(Box::new(ToggleBottomPanel), cx)
                }
                return self.fill_bar(None, w, cx);
            }
            Op::SyncInput => return self.sync_input(false, cx),
            Op::ToggleBar => return self.toggle_bar(!self.bar_visible(cx), w, cx),
            Op::End => return self.end(id, w, cx),
            Op::Close => return s.close_session(id),
            Op::CloseTab => return s.close_tab(tab),
            Op::Adjacent(forward) => return s.focus(s.neighbour(id, forward)),
            Op::Find => {
                if let Some(view) = self.views.get(&id) {
                    view.update(cx, |v, cx| v.open_search(w, cx))
                }
                return;
            }
            Op::Split(axis, before) => s.split(id, axis, before).map(drop),
            Op::Move(axis, before) => s.move_pane(id, axis, before),
            Op::NewTab => s.move_to_new_tab(id),
            Op::Duplicate => s.duplicate(id).map(drop),
        };
        match result {
            Err(e) => self.error = Some(e.to_string()),
            Ok(()) => {
                if !matches!(op, Op::Duplicate) {
                    self.expanded.remove(&tab);
                }
            }
        }
        cx.notify();
    }
}
impl Render for TerminalPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let sheet = self.sheet_view(cx);
        let store = self.store.read(cx);
        let t = store.theme();
        self.bar.growth = ui::command_growth(&self.bar.input, t, cx);
        let fixed = |height| gpui_kit::StyleRefinement::default().flex_none().h(px(height)).w_full();
        let search = self.view.as_ref().and_then(|v| v.read(cx).search_bar());
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(t.color(Terminal))
            .child(self.tabs.clone().cached(fixed(t.metrics.h32)))
            .children(search)
            .when_some(self.error.clone(), |e, error| {
                e.child(
                    ui::control("terminal-error", error.clone(), t)
                        .line_height(gpui_kit::relative(1.))
                        .text_color(t.color(TextAlert))
                        .child(error)
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.error = None;
                            cx.notify()
                        })),
                )
            })
            .child(self.panes.clone().cached(gpui_kit::StyleRefinement::default().flex_1().min_h_0().w_full()))
            .when(self.bar_visible(cx), |d| {
                d.child(self.row.clone().cached(fixed(t.metrics.h36 + self.bar.growth)))
            })
            .children(sheet)
    }
}
pub fn actions(mut root: Div, store: Entity<Store>) -> Div {
    use Axis::*;
    macro_rules! bind {
        ($($key:ty => $op:expr),*) => {
            $({
                let store = store.clone();
                root = root.on_action(move |_: &$key, _, cx| store.update(cx, |_, cx| cx.emit($op)));
            })*
        }
    }
    bind!(
        FocusCommandBar => Op::CommandBar,
        SplitRight => Op::Split(Horizontal, false),
        SplitDown => Op::Split(Vertical, false),
        ClosePane => Op::Close,
        CloseTab => Op::CloseTab,
        Find => Op::Find,
        ExpandPane => Op::Expand,
        MovePaneLeft => Op::Move(Horizontal, true),
        MovePaneRight => Op::Move(Horizontal, false),
        MovePaneUp => Op::Move(Vertical, true),
        MovePaneDown => Op::Move(Vertical, false),
        MovePaneToNewTab => Op::NewTab,
        FocusNextPane => Op::Adjacent(true),
        FocusPreviousPane => Op::Adjacent(false)
    );
    root
}
pub fn panel(id: &'static str, store: Entity<Store>, cx: &mut App) -> gpui_kit::AnyView {
    match id {
        "commands" => cx.new(|cx| super::commands::Commands::new(store, cx)).into(),
        "command-history" => cx.new(|cx| super::history::History::new(store, cx)).into(),
        _ => cx.new(|_| gpui_kit::Empty).into(),
    }
}
#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::{
        bridge::{draw, wait_until},
        shell::tests::{open, shutdown},
    };
    use gpui_kit::{TestAppContext, VisualTestContext};
    use rokan_app::{
        app::AppPage,
        backend::mock::{MockKeeping, MockKnownSource, MockScenario, SHOWCASE_HOSTS},
    };
    pub fn fixture(cx: &mut TestAppContext) -> (Entity<Store>, Entity<TerminalPage>, std::sync::Arc<rokan_app::app::App>, &mut VisualTestContext) {
        let (store, shell, cx) = open(cx, MockScenario::Showcase);
        let page = shell.read_with(cx, |s, _| s.terminal_page.clone());
        let core = store.read_with(cx, |s, _| s.core().clone());
        cx.update(|w, _| w.activate_window());
        (store, page, core, cx)
    }
    pub fn ready(page: &Entity<TerminalPage>, id: &str, cx: &mut VisualTestContext) {
        wait_until(cx, |cx| page.read_with(cx, |p, cx| p.view.as_ref().is_some_and(|v| v.read(cx).session() == id)));
        draw(cx);
    }
    #[gpui_kit::test]
    fn pane_tree_layout_and_resize(cx: &mut TestAppContext) {
        use super::super::pane_tree::divide;
        let (store, page, core, cx) = fixture(cx);
        let s = core.sessions();
        let a = s.open_local();
        let b = s.split(a, Axis::Horizontal, false).unwrap();
        let c = s.split(b, Axis::Vertical, false).unwrap();
        ready(&page, &c, cx);
        use gpui_kit::{
            MouseButton, point,
            test::{TestEventExt, TestWindowExt},
        };
        assert_eq!(divide(100., 1., 0.25, 2.), (25., 74.));
        let label = format!("{} 3", t("ui-splitter"));
        for (delta, target) in [(-1000., 0.1), (1000., 0.9)] {
            draw(cx);
            let end = cx.update(|w, cx| {
                let root = w.find(gpui_kit::SharedString::from(format!("{} 1", t("ui-splitter")))).bounds();
                let nested = w.find(gpui_kit::SharedString::from(label.clone())).bounds();
                assert!(root.size.height > px(100.) && nested.size.width > px(100.));
                assert!(nested.center().x > root.center().x);
                let start = nested.center();
                let end = start + point(px(0.), px(delta));
                w.pointer_down(start, MouseButton::Left, cx);
                w.pointer_move(end, Some(MouseButton::Left), cx);
                end
            });
            draw(cx);
            assert_eq!(
                page.read_with(cx, |p, _| p.preview.as_ref().map(|(_, path, r)| (path.clone(), *r))),
                Some((vec![1], target))
            );
            let ratio = || match &s.state().tabs.last().unwrap().layout {
                Pane::Split { second, .. } => match **second {
                    Pane::Split { ratio, .. } => ratio,
                    _ => panic!(),
                },
                _ => panic!(),
            };
            assert_ne!(ratio(), target);
            cx.update(|w, cx| w.pointer_up(end, MouseButton::Left, cx));
            assert_eq!(ratio(), target);
        }
        shutdown(&store, cx);
    }
    #[gpui_kit::test]
    fn expand_toggles_and_clears_on_split(cx: &mut TestAppContext) {
        let (store, page, core, cx) = fixture(cx);
        let a = core.sessions().open_local();
        ready(&page, &a, cx);
        cx.dispatch_action(SplitRight);
        wait_until(cx, |cx| page.read_with(cx, |p, _| p.views.len() == 2));
        for count in [1, 2, 1] {
            draw(cx);
            cx.dispatch_action(ExpandPane);
            assert_eq!(page.read_with(cx, |p, _| p.views.len()), count);
        }
        draw(cx);
        cx.dispatch_action(SplitDown);
        wait_until(cx, |cx| page.read_with(cx, |p, _| p.views.len() == 3 && p.expanded.is_empty()));
        shutdown(&store, cx);
    }
    #[gpui_kit::test]
    fn expanding_another_pane_keeps_its_view_and_takes_the_input(cx: &mut TestAppContext) {
        let (store, page, core, cx) = fixture(cx);
        let a = core.sessions().open_local();
        let b = core.sessions().split(a.clone(), Axis::Horizontal, false).unwrap();
        ready(&page, &b, cx);
        let view = page.read_with(cx, |p, _| p.views[&a].clone());
        page.update_in(cx, |p, w, cx| p.op(&a, Op::Expand, w, cx));
        page.read_with(cx, |p, _| assert_eq!((p.views.get(&a), p.views.len()), (Some(&view), 1)));
        ready(&page, &a, cx);
        page.read_with(cx, |p, _| assert_eq!(p.view.as_ref(), Some(&view)));
        core.mock_outbound(a.clone());
        cx.simulate_input("ls");
        cx.run_until_parked();
        assert_eq!(core.mock_outbound(a), b"ls");
        shutdown(&store, cx);
    }
    #[gpui_kit::test]
    fn keep_banner_wraps_and_shows_its_own_install_failure(cx: &mut TestAppContext) {
        use gpui_kit::test::TestWindowExt;
        let (store, page, core, cx) = fixture(cx);
        let host = SHOWCASE_HOSTS[8].to_string();
        assert!(core.mock_keep(host.clone(), true));
        assert!(core.mock_keeping(host.clone(), MockKeeping::NoAgent));
        assert!(core.mock_agent(host.clone(), rokan_app::backend::mock::MockAgentMode::AbsentFails));
        let s = core.sessions();
        let a = s.connect(host.clone());
        ready(&page, &a, cx);
        let b = s.split(a.clone(), Axis::Horizontal, false).unwrap();
        ready(&page, &b, cx);
        let absent = || {
            s.keep_agent(b.clone())
                .is_some_and(|agent| agent.state == rokan_app::monitor::MonitorAgentState::Absent)
        };
        wait_until(cx, |_| absent());
        let (width, line) = store.read_with(cx, |s, _| (s.theme().metrics.min_window_width, s.theme().metrics.caption * 2.));
        cx.simulate_resize(gpui_kit::size(px(width), px(700.)));
        draw(cx);
        let mut bounds = |id: &str| cx.debug_bounds(format!("{id}-{b}").leak()).unwrap();
        let (text, root) = (bounds("keep-text"), bounds("keep-root"));
        assert!(root.top() >= text.bottom() && text.size.height > px(line), "{text:?} {root:?}");

        core.mock_hold("agent_install".into());
        cx.update(|w, cx| {
            let position = w.find(gpui_kit::SharedString::from(format!("ui-agent-install-{b}"))).bounds().center();
            let click = gpui_kit::MouseDownEvent {
                position,
                click_count: 1,
                ..Default::default()
            };
            let release = gpui_kit::MouseUpEvent {
                position,
                click_count: 1,
                ..Default::default()
            };
            w.dispatch_event(gpui_kit::PlatformInput::MouseDown(click), cx);
            futures::executor::block_on(core.monitor().install_agent(host.clone())).unwrap();
            w.dispatch_event(gpui_kit::PlatformInput::MouseUp(release), cx);
        });
        wait_until(cx, |cx| page.read_with(cx, |p, _| p.installs.contains_key(&b)));
        draw(cx);
        let error = cx.debug_bounds(format!("keep-error-{b}").leak()).unwrap();
        assert!(error.top() >= root.bottom(), "{error:?} {root:?}");
        assert_eq!(
            page.read_with(cx, |p, _| p.installs.clone()),
            HashMap::from([(b.clone(), t("monitor-agent-busy"))])
        );
        core.mock_release("agent_install".into());
        assert!(core.mock_move_host(host, "new.example".into()));
        s.split(b.clone(), Axis::Horizontal, false).unwrap();
        wait_until(cx, |_| s.keep_agent(b.clone()).is_none());
        draw(cx);
        assert!(cx.debug_bounds(format!("keep-text-{b}").leak()).is_some());
        assert!(cx.debug_bounds(format!("keep-error-{b}").leak()).is_none());
        shutdown(&store, cx);
    }
    #[gpui_kit::test]
    fn tab_in_a_terminal_goes_to_the_shell(cx: &mut TestAppContext) {
        use gpui_kit::Focusable as _;
        let (store, page, core, cx) = fixture(cx);
        let a = core.sessions().open_local();
        ready(&page, &a, cx);
        let focus = page.read_with(cx, |p, cx| p.view.as_ref().unwrap().read(cx).focus_handle(cx));
        cx.update(|w, cx| w.focus(&focus, cx));
        draw(cx);
        core.mock_outbound(a.clone());
        cx.simulate_keystrokes("l tab shift-tab ctrl-c");
        assert_eq!(core.mock_outbound(a), b"l\t\x1b[Z\x03");
        assert!(cx.update(|w, _| focus.is_focused(w) && !crate::ui::keyboard_focus()));
        shutdown(&store, cx);
    }
    #[gpui_kit::test]
    fn a_lost_session_can_be_closed(cx: &mut TestAppContext) {
        use gpui_kit::test::TestWindowExt;
        let (store, page, core, cx) = fixture(cx);
        let s = core.sessions();
        let a = s.connect(SHOWCASE_HOSTS[8].to_string());
        ready(&page, &a, cx);
        let status = |done: fn(&SessionStatus) -> bool| s.state().sessions.iter().any(|v| v.id == a && done(&v.status));
        wait_until(cx, |_| status(|s| *s == SessionStatus::Connected));
        assert!(core.mock_disconnect(a.clone()));
        let close = gpui_kit::SharedString::from(format!("ui-close-{a}"));
        wait_until(cx, |cx| {
            store.read_with(cx, |s, _| {
                session(s.sessions(), &a).is_some_and(|v| matches!(v.status, SessionStatus::Disconnected { .. }))
            })
        });
        draw(cx);
        cx.update(|w, cx| w.click(close.clone(), cx));
        draw(cx);
        assert!(cx.update(|w, _| w.try_find(close.clone()).is_none()));
        shutdown(&store, cx);
    }
    #[gpui_kit::test]
    fn tab_reaches_toolbar_and_tab_with_ring(cx: &mut TestAppContext) {
        use gpui_kit::{ElementId, SharedString, test::TestWindowExt};
        let (store, page, core, cx) = fixture(cx);
        let a = core.sessions().open_local();
        ready(&page, &a, cx);
        cx.update(|w, cx| w.blur(cx));
        let duplicate = ElementId::from(SharedString::from(t("ui-duplicate-session")));
        for target in [ElementId::from(("select-tab", 0usize)), duplicate] {
            let mut presses = 0;
            while cx.update(|w, _| w.find(target.clone()).focused()) != Some(true) {
                assert!(presses < 200, "{target:?} is not reachable by Tab");
                cx.update(|w, cx| w.press("tab", cx));
                draw(cx);
                presses += 1;
            }
            crate::shot::finish_frames(cx);
            cx.update(|w, cx| {
                let bounds = w.find(target.clone()).bounds();
                assert!(crate::ui::ringed(w, bounds, store.read(cx).theme()), "no focus ring on {target:?}");
            });
        }
        shutdown(&store, cx);
    }
    #[gpui_kit::test]
    fn error_bar_keeps_one_line_of_its_text(cx: &mut TestAppContext) {
        use gpui_kit::test::TestWindowExt;
        let (store, page, core, cx) = fixture(cx);
        let a = core.sessions().open_local();
        ready(&page, &a, cx);
        page.update(cx, |p, cx| {
            p.error = Some("boom".into());
            cx.notify()
        });
        draw(cx);
        cx.update(|w, cx| {
            let bar = w.find("terminal-error").bounds();
            assert_eq!(bar.size.height, px(store.read(cx).theme().metrics.body));
        });
        shutdown(&store, cx);
    }
    #[gpui_kit::test]
    fn focus_next_previous_pane(cx: &mut TestAppContext) {
        let (store, page, core, cx) = fixture(cx);
        let s = core.sessions();
        let a = s.open_local();
        let b = s.split(a.clone(), Axis::Horizontal, false).unwrap();
        ready(&page, &b, cx);
        cx.dispatch_action(FocusPreviousPane);
        ready(&page, &a, cx);
        cx.dispatch_action(FocusNextPane);
        ready(&page, &b, cx);
        shutdown(&store, cx);
    }
    #[gpui_kit::test]
    fn move_pane_and_to_new_tab(cx: &mut TestAppContext) {
        let (store, page, core, cx) = fixture(cx);
        let s = core.sessions();
        let a = s.open_local();
        let b = s.split(a.clone(), Axis::Horizontal, false).unwrap();
        ready(&page, &b, cx);
        cx.dispatch_action(MovePaneUp);
        assert_eq!(s.state().tabs.last().unwrap().leaves, [b.clone(), a]);
        draw(cx);
        cx.dispatch_action(MovePaneToNewTab);
        assert_eq!(s.state().tabs.last().unwrap().leaves, [b]);
        shutdown(&store, cx);
    }
    #[gpui_kit::test]
    fn output_echo_and_blink_reuse_pane_layout(cx: &mut TestAppContext) {
        use std::time::Duration;
        let (store, page, core, cx) = fixture(cx);
        let s = core.sessions();
        let a = s.open_local();
        let b = s.split(a.clone(), Axis::Horizontal, false).unwrap();
        ready(&page, &b, cx);
        let view = page.read_with(cx, |p, _| p.views[&b].clone());
        assert!(core.mock_feed(b.clone(), b"warmup\x1b[1 q".to_vec()));
        wait_until(cx, |cx| view.read_with(cx, |v, _| v.blinking() && v.text().contains("warmup")));
        cx.simulate_input("y");
        wait_until(cx, |cx| view.read_with(cx, |v, _| v.text().contains("warmupy")));
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.update(|w, cx| w.simulate_next_frame(cx));
        draw(cx);
        let draws = |cx: &mut VisualTestContext| {
            page.read_with(cx, |p, cx| {
                [
                    p.tabs.read(cx).draws,
                    p.panes.read(cx).draws,
                    p.row.read(cx).draws,
                    p.views[&a].read(cx).draws(),
                ]
            })
        };
        page.update(cx, |_, cx| cx.notify());
        cx.run_until_parked();
        let before = draws(cx);
        assert!(core.mock_feed(b, b"output".to_vec()));
        wait_until(cx, |cx| view.read_with(cx, |v, _| v.text().contains("output")));
        cx.simulate_input("x");
        wait_until(cx, |cx| view.read_with(cx, |v, _| v.text().contains("outputx")));
        let frames = view.read_with(cx, |v, _| v.draws());
        cx.executor().advance_clock(Duration::from_millis(600));
        wait_until(cx, |cx| view.read_with(cx, |v, _| v.draws() > frames));
        assert_eq!(draws(cx), before);
        shutdown(&store, cx);
    }
    #[gpui_kit::test]
    fn the_age_of_a_bell_keeps_counting_while_it_is_seen(cx: &mut TestAppContext) {
        use gpui_kit::WindowVisibility::{Hidden, Visible};
        let (store, page, core, cx) = fixture(cx);
        let s = core.sessions();
        let a = s.open_local();
        let b = s.split(a.clone(), Axis::Horizontal, false).unwrap();
        ready(&page, &b, cx);
        let drawn = |cx: &mut VisualTestContext| {
            let draws = |cx: &mut VisualTestContext| page.read_with(cx, |p, cx| p.panes.read(cx).draws);
            draw(cx);
            let before = draws(cx);
            cx.executor().advance_clock(std::time::Duration::from_secs(60));
            draw(cx);
            draws(cx) - before
        };
        assert_eq!(drawn(cx), 0);
        assert!(core.mock_feed(a.clone(), b"\x07".to_vec()));
        wait_until(cx, |cx| {
            store.read_with(cx, |store, _| session(store.sessions(), &a).is_some_and(|v| v.notice.is_some()))
        });
        assert_eq!([drawn(cx), drawn(cx)], [1, 1]);
        cx.simulate_visibility_change(Hidden);
        assert_eq!(drawn(cx), 0);
        cx.simulate_visibility_change(Visible);
        assert_eq!(drawn(cx), 1);
        shutdown(&store, cx);
    }
    #[gpui_kit::test]
    fn hidden_panes_do_not_redraw(cx: &mut TestAppContext) {
        let (store, page, core, cx) = fixture(cx);
        let s = core.sessions();
        let a = s.open_local();
        ready(&page, &a, cx);
        let old = page.read_with(cx, |p, _| p.view.clone().unwrap());
        let b = s.open_local();
        let c = s.split(b.clone(), Axis::Horizontal, false).unwrap();
        ready(&page, &c, cx);
        let other = page.read_with(cx, |p, _| p.views[&b].clone());
        cx.dispatch_action(ExpandPane);
        draw(cx);
        for (id, v) in [(a, old), (b, other)] {
            let before = v.read_with(cx, |v, _| v.draws());
            assert!(core.mock_feed(id, b"hidden".to_vec()));
            draw(cx);
            assert_eq!(before, v.read_with(cx, |v, _| v.draws()));
        }
        shutdown(&store, cx);
    }
    #[gpui_kit::test]
    fn watched_follows_window_and_page(cx: &mut TestAppContext) {
        let (store, page, core, cx) = fixture(cx);
        let a = core.sessions().open_local();
        ready(&page, &a, cx);
        assert!(page.read_with(cx, |p, _| p.watched));
        core.navigate(AppPage::Overview);
        wait_until(cx, |cx| page.read_with(cx, |p, _| !p.watched));
        shutdown(&store, cx);
    }
    #[gpui_kit::test]
    fn status_and_host_key_banners(cx: &mut TestAppContext) {
        let (store, page, core, cx) = fixture(cx);
        let s = core.sessions();
        let a = s.connect(SHOWCASE_HOSTS[8].to_string());
        ready(&page, &a, cx);
        wait_until(cx, |_| s.state().sessions.iter().any(|v| v.id == a && v.status == SessionStatus::Connected));
        assert!(core.mock_disconnect(a.clone()));
        wait_until(cx, |_| s.state().sessions.iter().any(|v| v.id == a && v.status != SessionStatus::Connected));
        assert!(core.mock_reconnected(a.clone()));
        assert!(core.mock_host_key_issue(HostKeyKind::Mismatch, MockKnownSource::Rokan, Some(a)));
        wait_until(cx, |cx| page.read_with(cx, |p, _| matches!(p.sheet, Some(Sheet::Key(..)))));
        wait_until(cx, |cx| {
            page.read_with(cx, |p, cx| {
                let Some(Sheet::Key(_, k)) = &p.sheet else { return false };
                let known = &k.known[0];
                crate::terminal::banners::known_detail(k, known, &store.read(cx).keys().known_hosts) != known.source
            })
        });
        shutdown(&store, cx);
    }
    #[gpui_kit::test]
    fn a_jump_banner_shows_in_the_dialing_pane_only(cx: &mut TestAppContext) {
        use gpui_kit::test::TestWindowExt;
        let (store, page, core, cx) = fixture(cx);
        let s = core.sessions();
        let (jump, host) = (SHOWCASE_HOSTS[0].to_string(), SHOWCASE_HOSTS[3].to_string());
        let own = s.connect(jump.clone());
        ready(&page, &own, cx);
        core.mock_prompt_next(rokan_app::backend::mock::MockPrompt::Banner {
            text: "Authorized use only".into(),
        });
        let through = s.connect(host);
        ready(&page, &through, cx);
        wait_until(cx, |cx| store.read_with(cx, |s, _| !s.prompts().banners.is_empty()));
        let dismiss = |id: &str| gpui_kit::SharedString::from(format!("auth-dismiss-{id}-{jump}"));
        for (id, shown) in [(&own, false), (&through, true)] {
            s.focus(id.clone());
            ready(&page, id, cx);
            draw(cx);
            assert_eq!(cx.update(|w, _| w.try_find(dismiss(id)).is_some()), shown);
        }
        crate::shell::tests::click(cx, dismiss(&through));
        wait_until(cx, |cx| store.read_with(cx, |s, _| s.prompts().banners.is_empty()));
        shutdown(&store, cx);
    }
    #[gpui_kit::test]
    fn end_session_confirm(cx: &mut TestAppContext) {
        let (store, page, core, cx) = fixture(cx);
        let s = core.sessions();
        let host = SHOWCASE_HOSTS[8].to_string();
        assert!(core.mock_keep(host.clone(), true));
        assert!(core.mock_keeping(host.clone(), MockKeeping::On));
        let a = s.connect(host);
        ready(&page, &a, cx);
        wait_until(cx, |_| s.state().sessions.iter().any(|v| v.id == a && v.keeping));
        page.update_in(cx, |p, w, cx| p.end(a.clone(), w, cx));
        assert_eq!(s.state().ending.as_ref(), Some(&a));
        crate::shell::tests::click(cx, "dialog-cancel");
        wait_until(cx, |_| s.state().ending.is_none());
        assert!(s.terminal(&a).is_some());
        crate::shot::finish_frames(cx);
        s.open_local();
        s.focus(a.clone());
        ready(&page, &a, cx);
        page.update_in(cx, |p, w, cx| p.end(a.clone(), w, cx));
        s.close_session(a);
        let shell = cx.update(|w, cx| crate::sheet::root(w, cx).unwrap());
        wait_until(cx, |cx| shell.read_with(cx, |s, _| s.sheet.is_none()));
        shutdown(&store, cx);
    }
    #[cfg(not(windows))]
    #[gpui_kit::test]
    fn closing_the_window_answers_the_question_about_ending_with_no(cx: &mut TestAppContext) {
        let (store, page, core, cx) = fixture(cx);
        crate::main_window::tests::own(&store, cx);
        let s = core.sessions();
        let host = SHOWCASE_HOSTS[8].to_string();
        assert!(core.mock_keep(host.clone(), true) && core.mock_keeping(host.clone(), MockKeeping::On));
        let a = s.connect(host);
        ready(&page, &a, cx);
        wait_until(cx, |_| s.state().sessions.iter().any(|v| v.id == a && v.keeping));
        page.update_in(cx, |p, w, cx| p.end(a.clone(), w, cx));
        assert_eq!(s.state().ending.as_ref(), Some(&a));
        cx.update(|w, cx| crate::shell::close_with_tray(true, w, cx));
        cx.run_until_parked();
        assert!(cx.windows().is_empty());
        wait_until(cx, |_| s.state().ending.is_none());
        assert!(s.terminal(&a).is_some());
        core.shutdown()
    }
    #[gpui_kit::test]
    fn a_prompt_over_a_question_hands_focus_back_to_it(cx: &mut TestAppContext) {
        let (store, page, core, cx) = fixture(cx);
        let s = core.sessions();
        let host = SHOWCASE_HOSTS[8].to_string();
        assert!(core.mock_keep(host.clone(), true) && core.mock_keeping(host.clone(), MockKeeping::On));
        let kept = s.connect(host);
        ready(&page, &kept, cx);
        wait_until(cx, |_| s.state().sessions.iter().any(|v| v.id == kept && v.keeping));
        let focused = |cx: &mut VisualTestContext| cx.update(|w, cx| w.focused(cx));
        let typed = s.terminal(&kept).unwrap().typed();
        for questions in [1, 2] {
            page.update_in(cx, |p, w, cx| p.end(kept.clone(), w, cx));
            if questions == 2 {
                cx.update(|w, cx| crate::sheet::ask(|_| ui::confirm_dialog("Second", "", "OK", false), |_| true, |_, _, _| {}, w, cx));
            }
            crate::shot::finish_frames(cx);
            let inside = focused(cx);
            core.mock_prompt_next(rokan_app::backend::mock::MockPrompt::Password);
            s.connect(SHOWCASE_HOSTS[7].to_string());
            s.focus(kept.clone());
            wait_until(cx, |cx| store.read_with(cx, |s, _| !s.prompts().pending.is_empty()));
            crate::shot::finish_frames(cx);
            assert_ne!(focused(cx), inside);
            crate::shell::tests::click(cx, "ui-cancel");
            wait_until(cx, |cx| store.read_with(cx, |s, _| s.prompts().pending.is_empty()));
            crate::shot::finish_frames(cx);
            assert_eq!(focused(cx), inside, "{questions}");
            for _ in 0..questions {
                assert!(s.state().ending.is_some());
                cx.simulate_keystrokes("enter");
                crate::shot::finish_frames(cx);
            }
            wait_until(cx, |_| s.state().ending.is_none());
            assert_eq!(s.terminal(&kept).unwrap().typed(), typed);
        }
        shutdown(&store, cx);
    }
    #[gpui_kit::test]
    fn a_host_key_sheet_waits_for_the_open_dialog(cx: &mut TestAppContext) {
        let (store, page, core, cx) = fixture(cx);
        let s = core.sessions();
        let a = s.connect(SHOWCASE_HOSTS[8].to_string());
        ready(&page, &a, cx);
        wait_until(cx, |_| s.state().sessions.iter().any(|v| v.id == a && v.status == SessionStatus::Connected));
        cx.update(|w, cx| crate::sheet::ask(|_| ui::confirm_dialog("Question", "", "OK", false), |_| true, |_, _, _| {}, w, cx));
        crate::shot::finish_frames(cx);
        let inside = cx.update(|w, cx| w.focused(cx));
        assert!(core.mock_disconnect(a.clone()));
        wait_until(cx, |_| s.state().sessions.iter().any(|v| v.id == a && v.status != SessionStatus::Connected));
        assert!(core.mock_reconnected(a.clone()));
        assert!(core.mock_host_key_issue(HostKeyKind::Mismatch, MockKnownSource::Rokan, Some(a.clone())));
        wait_until(cx, |cx| store.read_with(cx, |s, _| session(s.sessions(), &a).unwrap().host_key.is_some()));
        crate::shot::finish_frames(cx);
        assert!(page.read_with(cx, |p, _| p.sheet.is_none()));
        assert_eq!(cx.update(|w, cx| w.focused(cx)), inside);
        crate::shell::tests::click(cx, "dialog-cancel");
        crate::shot::finish_frames(cx);
        assert!(page.read_with(cx, |p, _| matches!(p.sheet, Some(Sheet::Key(..)))));
        shutdown(&store, cx);
    }
}
