//! Mirrors RokanViews/GlobalSearch.swift HostSearch. A pick captures its result before navigation.
//! Commands only fill the bar.
//! Enter and the primary-modifier Enter (Cmd on macOS, Ctrl elsewhere: gpui-base's secondary Enter) both reach
//! ui::on_enter. The primary-modifier Enter acts only on a file, which it reveals in the Files panel as Enter does; Swift
//! registers ⌘↵ only while a file is selected.
//! Rows follow the hosts, their readings and the recent files while the panel is open. A refresh keeps the selected row
//! by kind and identifier and the scroll position; one that moves rows drops a click already under way.
use crate::{
    bridge::Store,
    overview::arg,
    shortcuts::{FillCommandBar, NewForward, OpenEditor, OpenImporter, RevealFile, ShowContainer, display},
    theme::ThemeColorName::*,
    ui,
};
use gpui_kit::{
    AnyView, App, Context, Entity, FocusHandle, Focusable as _, ScrollHandle, Window,
    base::input::{InputEvent, InputState},
    div,
    prelude::*,
    px,
};
use rokan_app::{
    app::{AppPage, BootScreen, ModelId},
    backend::SourceKind,
    hosts::{SearchKind, SearchResult},
    i18n::t,
    icons::Icon as Glyph,
    sessions::SessionTarget,
    shortcuts::ShortcutAction,
};

pub fn field(store: Entity<Store>, w: &mut Window, cx: &mut App) -> AnyView {
    cx.new(|cx| {
        let input = ui::input_state(t("ui-global-search-placeholder"), t("ui-global-search-placeholder"), false, w, cx);
        cx.subscribe(&input, |s: &mut Field, input, event: &InputEvent, cx| {
            if s.open && matches!(event, InputEvent::Change) && !input.read(cx).is_composing() {
                s.update(cx)
            }
        })
        .detach();
        ui::on_enter(&input, w, cx, |s: &mut Field, _, enter, w, cx| {
            if !enter.secondary || s.results.get(s.selected).is_some_and(|r| r.kind == SearchKind::File) {
                s.activate(s.selected, w, cx)
            }
        });
        cx.observe_in(&store, w, |s: &mut Field, store, w, cx| {
            if s.open && store.read(cx).boot().screen != BootScreen::Shell {
                s.clear(w, cx)
            } else {
                s.refresh(cx)
            }
        })
        .detach();
        for model in [ModelId::Files, ModelId::Monitor] {
            cx.observe(&store.read(cx).pulse(model).clone(), |s: &mut Field, _, cx| s.refresh(cx)).detach();
        }
        Field {
            store,
            input,
            open: false,
            previous: None,
            generation: 0,
            selected: 0,
            results: vec![],
            scroll: Default::default(),
        }
    })
    .into()
}
struct Field {
    store: Entity<Store>,
    input: Entity<InputState>,
    open: bool,
    previous: Option<FocusHandle>,
    generation: u64,
    selected: usize,
    results: Vec<SearchResult>,
    scroll: ScrollHandle,
}
pub fn focus(field: &AnyView, w: &mut Window, cx: &mut App) {
    if let Ok(view) = field.clone().downcast::<Field>() {
        view.update(cx, |v, cx| v.show(w, cx))
    }
}
pub(crate) fn shot_query(w: &mut Window, cx: &mut App) {
    let Some(root) = crate::sheet::root(w, cx) else { return };
    let field = root.read(cx).top.read(cx).field.clone().downcast::<Field>().ok().unwrap();
    field.update(cx, |s, cx| {
        s.show(w, cx);
        ui::fill_input(&s.input, "/home/mock/", w, cx);
        s.update(cx)
    })
}
fn group(r: &SearchResult) -> &'static str {
    match r.kind {
        SearchKind::Host if r.current => "ui-search-current",
        SearchKind::Host => "ui-search-hosts",
        SearchKind::Command => "ui-search-commands",
        SearchKind::QuickCommand => "ui-quick",
        SearchKind::File | SearchKind::Folder => "ui-search-files",
        SearchKind::Container => "ui-nav-containers",
    }
}
fn file_detail(detail: &str, name: &str) -> String {
    let Some(parent) = detail.strip_suffix(name).filter(|p| p.ends_with('/')) else {
        return detail.into();
    };
    if let Some((host, path)) = parent.split_once(" · /") {
        let mut dirs = path.split_terminator('/');
        if let (Some(first), Some(last), Some(prev), Some(_)) = (dirs.next(), dirs.next_back(), dirs.next_back(), dirs.next()) {
            return format!("{host} · /{first}/…/{prev}/{last}/");
        }
    }
    parent.into()
}
fn search(s: &Store, query: String) -> Vec<SearchResult> {
    let sessions = s.sessions();
    let active = sessions
        .sessions
        .iter()
        .find(|v| Some(&v.id) == sessions.focused.as_ref())
        .and_then(|v| match &v.target {
            SessionTarget::Ssh { connection, .. } => Some(connection.clone()),
            _ => None,
        });
    let current = if s.boot().page == AppPage::Overview {
        s.hosts().selected.as_ref().map(|h| h.id.clone()).or(active)
    } else {
        active
    };
    s.core().global_search(query, current)
}
#[derive(Clone, Copy)]
enum ActionRow {
    Terminal,
    Create,
    Forward,
    Import,
}
fn actions(empty: bool, results: usize) -> &'static [ActionRow] {
    use ActionRow::*;
    if empty {
        &[Terminal, Create, Forward]
    } else if results == 0 {
        &[Create, Import]
    } else {
        &[]
    }
}
impl Field {
    fn show(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.open {
            self.previous = w.focused(cx);
            self.open = true;
            self.update(cx)
        }
        self.input.focus_handle(cx).focus(w, cx)
    }
    fn update(&mut self, cx: &mut Context<Self>) {
        self.generation += 1;
        self.results = search(self.store.read(cx), ui::input_value(&self.input, cx).to_string());
        self.selected = 0;
        self.scroll.scroll_to_item(0);
        cx.notify()
    }
    fn refresh(&mut self, cx: &mut Context<Self>) {
        if !self.open || self.input.read(cx).is_composing() {
            return;
        }
        let query = ui::input_value(&self.input, cx).to_string();
        let empty = query.trim().is_empty();
        let next = search(self.store.read(cx), query);
        if next == self.results {
            return;
        }
        let same = |a: &SearchResult, b: &SearchResult| a.kind == b.kind && a.id == b.id;
        if next.len() != self.results.len() || !next.iter().zip(&self.results).all(|(a, b)| same(a, b)) {
            self.generation += 1;
        }
        let last = (next.len() + actions(empty, next.len()).len()).saturating_sub(1);
        self.selected = match self.results.get(self.selected) {
            Some(picked) => next.iter().position(|r| same(r, picked)).unwrap_or(self.selected),
            None if actions(empty, next.len()).is_empty() => 0,
            None => next.len() + self.selected - self.results.len(),
        }
        .min(last);
        self.results = next;
        cx.notify()
    }
    fn clear(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.open = false;
        self.results.clear();
        self.selected = 0;
        ui::fill_input(&self.input, "", w, cx);
        if let Some(focus) = self.previous.take()
            && self.store.read(cx).boot().screen == BootScreen::Shell
        {
            focus.focus(w, cx)
        }
        cx.notify()
    }
    fn activate(&mut self, i: usize, w: &mut Window, cx: &mut Context<Self>) {
        if !self.open || self.input.read(cx).is_composing() {
            return;
        }
        let s = self.store.read(cx);
        let core = s.core().clone();
        let a = s.overview.clone();
        let guard = crate::lock::Guard::new(s);
        let query = ui::input_value(&self.input, cx);
        let address = query.trim();
        let pick = self.results.get(i).cloned();
        let action = actions(address.is_empty(), self.results.len())
            .get(i.saturating_sub(self.results.len()))
            .copied();
        let address = (!address.is_empty()).then(|| address.to_string());
        self.clear(w, cx);
        if !guard.valid() || core.state().lock.locked {
            return;
        }
        match pick {
            Some(r) if r.kind == SearchKind::Host => a.update(cx, |a, cx| a.open(r.id, w, cx)),
            Some(r) if matches!(r.kind, SearchKind::File | SearchKind::Folder) => w.dispatch_action(Box::new(RevealFile { id: r.id }), cx),
            Some(r) if r.kind == SearchKind::Container => {
                if let Some((connection, id)) = r.id.split_once(':') {
                    w.dispatch_action(
                        Box::new(ShowContainer {
                            connection: connection.into(),
                            id: id.into(),
                        }),
                        cx,
                    )
                }
            }
            Some(r) => {
                core.navigate(AppPage::Terminal);
                w.on_next_frame(move |w, cx| {
                    let state = core.state();
                    if guard.valid() && state.screen == BootScreen::Shell && state.page == AppPage::Terminal {
                        w.dispatch_action(Box::new(FillCommandBar { line: r.name }), cx)
                    }
                })
            }
            None if matches!(action, Some(ActionRow::Create)) => w.dispatch_action(Box::new(OpenEditor { address, ..Default::default() }), cx),
            None if matches!(action, Some(ActionRow::Forward)) => w.dispatch_action(Box::new(NewForward { connection: None }), cx),
            None if matches!(action, Some(ActionRow::Terminal)) => {
                core.sessions().open_local();
            }
            None => w.dispatch_action(
                Box::new(OpenImporter {
                    kind: Some(SourceKind::SshConfig),
                }),
                cx,
            ),
        }
    }
    fn navigate(&mut self, e: &gpui_kit::KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        if !self.open || self.input.read(cx).is_composing() {
            return;
        }
        let empty = ui::input_value(&self.input, cx).trim().is_empty();
        let n = self.results.len() + actions(empty, self.results.len()).len();
        let arrow = ui::arrows(Some(self.selected), n).key(e, w, cx);
        match e.keystroke.key.as_str() {
            _ if let Some(i) = arrow => self.selected = i,
            "escape" => self.clear(w, cx),
            _ => return,
        }
        if !self.open {
            cx.stop_propagation();
            return;
        }
        let headers = self
            .results
            .iter()
            .take(self.selected + 1)
            .enumerate()
            .filter(|(i, r)| *i == 0 || group(&self.results[*i - 1]) != group(r))
            .count();
        self.scroll
            .scroll_to_item(self.selected + headers + usize::from(self.selected >= self.results.len()));
        w.prevent_default();
        cx.stop_propagation();
        cx.notify()
    }
}
impl Render for Field {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let motion = self.store.read(cx).theme().motion;
        let p = ui::motion::popover(&"search-panel".into(), self.open, motion, w, cx);
        let s = self.store.read(cx);
        let theme = s.theme();
        let m = &theme.metrics;
        let shortcut = |action| s.shortcuts().iter().find(|s| s.action == action).map(|s| display(s, std::env::consts::OS));
        let trigger = ui::control("global-search", t("ui-global-search-placeholder"), theme)
            .gap(px(m.spacing[1]))
            .w_full()
            .h(px(m.h32))
            .rounded(px(m.radius))
            .px(px(m.spacing[2]))
            .bg(theme.color(crate::theme::ThemeColorName::Field))
            .border(px(m.separator))
            .border_color(theme.color(Border))
            .text_color(theme.color(TextTertiary))
            .child(crate::icons::icon(Glyph::MagnifyingGlass, px(m.icon_small), theme.color(Icon)))
            .child(div().flex_1().truncate().child(t("ui-global-search-placeholder")))
            .child(div().text_size(px(m.caption)).children(shortcut(ShortcutAction::GlobalSearch)))
            .on_click(cx.listener(|s, _, w, cx| s.show(w, cx)));
        let root = div().w_full().child(trigger);
        if !self.open && (p.opacity == 0. || s.boot().screen != BootScreen::Shell) {
            return root;
        }
        let query = ui::input_value(&self.input, cx);
        let empty = query.trim().is_empty();
        let mut rows = ui::scroll("results", div(), ui::ScrollAxis::Vertical)
            .handle(&self.scroll)
            .px(px(m.spacing[1]))
            .max_h(px(m.h40 * 10.).min(crate::frame::inner_size(w).height - px(m.h44 * 5.)));
        let header = |key: &'static str, count: usize| {
            div()
                .debug_selector(|| key.to_string())
                .px(px(m.spacing[2]))
                .flex()
                .items_center()
                .h(px(m.h28))
                .text_size(px(m.caption))
                .text_color(theme.color(TextTertiary))
                .child(format!("{}  {count}", t(key)))
        };
        let generation = self.generation;
        let row = |i: usize, name: String| {
            let row = ui::control(("search-result", i), name.clone(), theme)
                .tab_stop(false)
                .w_full()
                .h(px(m.h40))
                .px(px(m.spacing[2]))
                .gap(px(m.spacing[2]))
                .rounded(px(m.radius_panel))
                .text_size(px(m.search_result));
            ui::selectable(row, i == self.selected, ui::RowKind::Table, theme)
                .child(match self.results.get(i) {
                    Some(r) if r.kind == SearchKind::Host => div()
                        .size(px(m.spacing[1]))
                        .rounded_full()
                        .bg(theme.color(if r.connected { StatusOk } else { TextTertiary }))
                        .into_any_element(),
                    other => {
                        let glyph = match other {
                            Some(r) if r.kind == SearchKind::Command => Glyph::ClockCounterClockwise,
                            Some(r) if r.kind == SearchKind::Container => Glyph::Package,
                            Some(r) if r.kind == SearchKind::Folder => Glyph::Folder,
                            Some(r) if r.kind == SearchKind::File => Glyph::File,
                            Some(_) => Glyph::Lightning,
                            None => match actions(empty, self.results.len())[i - self.results.len()] {
                                ActionRow::Terminal => Glyph::TerminalWindow,
                                ActionRow::Create => Glyph::Plus,
                                ActionRow::Import => Glyph::DownloadSimple,
                                ActionRow::Forward => Glyph::ArrowsLeftRight,
                            },
                        };
                        crate::icons::icon(glyph, px(m.icon), theme.color(Icon)).into_any_element()
                    }
                })
                .child(div().truncate().text_color(theme.color(TextEmphasis)).child(name))
                .disabled(!self.open)
                .on_hover(cx.listener(move |s, over: &bool, _, cx| {
                    if *over && s.selected != i && s.open {
                        s.selected = i;
                        cx.notify()
                    }
                }))
                .on_click(cx.listener(move |s, _, w, cx| {
                    if s.generation == generation {
                        s.activate(i, w, cx)
                    }
                }))
        };
        let mut i = 0;
        for chunk in self.results.chunk_by(|a, b| group(a) == group(b)) {
            rows = rows.child(header(group(&chunk[0]), chunk.len()));
            for r in chunk {
                let detail = if matches!(r.kind, SearchKind::File | SearchKind::Folder) {
                    file_detail(&r.detail, &r.name)
                } else {
                    r.detail.clone()
                };
                let meta = if r.kind == SearchKind::Host && !r.connected {
                    if r.last_used.is_empty() {
                        t("ui-host-never")
                    } else {
                        arg("ui-host-last-connected", "when", r.last_used.clone())
                    }
                } else {
                    r.size.clone()
                };
                rows = rows.child(
                    row(i, r.name.clone())
                        .child(div().flex_1().min_w_0().truncate().text_color(theme.color(TextSecondary)).child(detail))
                        .when(!meta.is_empty(), |e| {
                            e.child(div().flex_none().text_color(theme.color(TextSecondary)).child(meta))
                        }),
                );
                i += 1;
            }
        }
        if empty || i == 0 {
            if !empty {
                rows = rows.child(div().h(px(m.h40)).child(arg("ui-search-nothing", "query", query.to_string())))
            }
            let actions = actions(empty, i);
            rows = rows.child(header("ui-search-actions", actions.len()));
            for (offset, action) in actions.iter().enumerate() {
                let (name, id, key) = match action {
                    ActionRow::Terminal => (t("ui-search-terminal"), "search-terminal", Some(ShortcutAction::NewLocalTerminal)),
                    ActionRow::Create => (
                        if empty {
                            t("ui-host-new")
                        } else {
                            format!("{} {}", t("ui-host-new"), query.trim())
                        },
                        "search-create",
                        Some(ShortcutAction::NewConnection),
                    ),
                    ActionRow::Forward => (t("ui-forward-new"), "search-forward", None),
                    ActionRow::Import => (t("ui-import-title"), "search-import", None),
                };
                rows = rows.child(
                    row(i + offset, name)
                        .debug_selector(move || id.into())
                        .child(div().flex_1())
                        .children(key.and_then(shortcut)),
                );
            }
        }
        let (enter, reveal) = if cfg!(target_os = "macos") {
            ("↩", "⌘↩")
        } else {
            ("Enter", "Ctrl+Enter")
        };
        let hint = match self.results.get(self.selected) {
            Some(r) if r.kind == SearchKind::Host => arg(
                if r.connected { "ui-search-host-terminal" } else { "ui-search-connect" },
                "name",
                r.name.clone(),
            ),
            Some(r) if matches!(r.kind, SearchKind::File | SearchKind::Folder) => format!("{} {}", t("ui-search-open"), r.name),
            Some(r) if r.kind == SearchKind::Container => t("ui-nav-containers"),
            Some(_) => t("ui-search-fill"),
            None if !empty && self.selected == i => arg("ui-search-create", "address", query.trim().into()),
            None => t("ui-search-open"),
        };
        let size = crate::frame::inner_size(w);
        let key = |text: &'static str| {
            div()
                .flex_none()
                .rounded(px(m.radius_mark))
                .bg(theme.color(Control))
                .px(px(m.spacing[0]))
                .child(text)
        };
        let popup = ui::floating(theme)
            .debug_selector(|| "search-panel".into())
            .when(self.open, |e| e.occlude())
            .flex()
            .flex_col()
            .w(px(m.spacing[6] * 20. * p.scale).min(size.width))
            .opacity(p.opacity)
            .child(
                div()
                    .border_b(px(m.separator / w.scale_factor()))
                    .border_color(theme.color(Separator))
                    .when(self.open, |e| e.child(ui::text_input(&self.input, theme).global_search()))
                    .when(!self.open, |e| e.h(px(m.h48))),
            )
            .child(rows)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(m.spacing[2]))
                    .px(px(m.spacing[3]))
                    .h(px(m.h40))
                    .border_t(px(m.separator / w.scale_factor()))
                    .border_color(theme.color(Separator))
                    .text_size(px(m.caption))
                    .text_color(theme.color(TextSecondary))
                    .child(key(enter))
                    .child(div().min_w_0().truncate().child(hint))
                    .when(self.results.get(self.selected).is_some_and(|r| r.kind == SearchKind::File), |e| {
                        e.child(
                            ui::control("search-reveal", t("ui-search-reveal"), theme)
                                .gap(px(m.spacing[0]))
                                .child(key(reveal))
                                .child(t("ui-search-reveal"))
                                .on_click(cx.listener(|s, _, w, cx| s.activate(s.selected, w, cx))),
                        )
                    })
                    .child(div().flex_1())
                    .child(key("↑"))
                    .child(key("↓"))
                    .child(t("ui-search-select"))
                    .child(key("Esc"))
                    .child(t("ui-close")),
            );
        let insets = crate::frame::insets(w);
        let surface = crate::frame::round(div(), crate::frame::corners(w))
            .size_full()
            .flex()
            .justify_center()
            .items_start()
            .pt(px(m.h44 + m.h56 + p.offset))
            .bg(theme.color(Terminal).opacity(theme.elevation.scrim as f32 * p.opacity))
            .when(self.open || p.opacity > 0., |e| e.occlude())
            .when(self.open, |e| {
                e.on_mouse_down(gpui_kit::MouseButton::Left, cx.listener(|s, _, w, cx| s.clear(w, cx)))
                    .on_action(cx.listener(|s, _: &OpenEditor, w, cx| {
                        if !s.input.read(cx).is_composing() {
                            let text = ui::input_value(&s.input, cx);
                            let address = (!text.trim().is_empty()).then(|| text.trim().to_owned());
                            s.clear(w, cx);
                            w.dispatch_action(Box::new(OpenEditor { address, ..Default::default() }), cx)
                        }
                    }))
                    .capture_key_down(cx.listener(Self::navigate))
            })
            .child(popup.when(self.open, |e| e.on_mouse_down(gpui_kit::MouseButton::Left, |_, _, cx| cx.stop_propagation())));
        root.child(gpui_kit::deferred(
            gpui_kit::anchored()
                .position(gpui_kit::point(insets.left, insets.top))
                .child(surface.w(size.width).h(size.height)),
        ))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        bridge::{draw, wait_until},
        shell::tests::{open, shutdown},
    };
    use gpui_kit::{TestAppContext, test::TestWindowExt};
    use rokan_app::backend::mock::MockScenario;
    #[gpui_kit::test]
    fn global_search_ranks_and_activates(cx: &mut TestAppContext) {
        let (store, _, cx) = open(cx, MockScenario::Overview);
        let core = store.read_with(cx, |s, _| s.core().clone());
        futures::executor::block_on(core.settings().save_quick_command(
            None,
            "web".into(),
            "echo web".into(),
            String::new(),
            rokan_app::settings::QuickClick::Fill,
        ))
        .unwrap();
        let first = core
            .global_search("web".into(), None)
            .into_iter()
            .find(|r| r.kind == SearchKind::Host && !core.hosts().requires_edit(r.id.clone()))
            .unwrap();
        core.hosts().select_host(Some(first.id.clone()));
        wait_until(cx, |cx| store.read_with(cx, |s, _| s.hosts().selected.is_some()));
        store.read_with(cx, |s, _| {
            let hits = search(s, "web".into());
            assert_eq!(group(&hits[0]), "ui-search-current");
            assert_eq!(group(&hits[1]), "ui-search-hosts");
            assert_eq!(group(hits.last().unwrap()), "ui-quick");
            assert_eq!(search(s, String::new()).len(), 1);
        });
        let key = if cfg!(target_os = "macos") { "cmd-k" } else { "ctrl-shift-k" };
        cx.simulate_keystrokes(key);
        draw(cx);
        assert!(cx.debug_bounds("search-terminal").is_some());
        cx.update(|w, cx| w.input("web", cx));
        draw(cx);
        assert!(cx.debug_bounds("ui-search-hosts").is_some());
        cx.simulate_keystrokes("escape");
        draw(cx);
        assert!(store.read_with(cx, |s, _| s.sessions().tabs.is_empty()));
        cx.simulate_keystrokes(key);
        draw(cx);
        assert!(cx.debug_bounds("search-terminal").is_some());
        cx.update(|w, cx| w.input("web", cx));
        draw(cx);
        cx.simulate_keystrokes(if cfg!(target_os = "macos") {
            "down up cmd-enter"
        } else {
            "down up ctrl-enter"
        });
        draw(cx);
        assert!(cx.debug_bounds("ui-search-hosts").is_some(), "the primary-modifier Enter reveals files only");
        cx.simulate_keystrokes("enter");
        wait_until(cx, |cx| store.read_with(cx, |s, _| !s.sessions().tabs.is_empty()));
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn shown_rows_follow_hosts_and_readings_and_keep_the_selection(cx: &mut TestAppContext) {
        let (store, shell, cx) = open(cx, MockScenario::Showcase);
        let core = store.read_with(cx, |s, _| s.core().clone());
        let field = shell.read_with(cx, |s, cx| s.top.read(cx).field.clone().downcast::<Field>().ok().unwrap());
        cx.dispatch_action(crate::shortcuts::GlobalSearch);
        draw(cx);
        cx.update(|w, cx| w.input("db", cx));
        cx.simulate_keystrokes("down down");
        draw(cx);
        let picked = |cx: &mut TestAppContext| field.read_with(cx, |f, _| f.results[f.selected].clone());
        let (before, offset) = (picked(cx), field.read_with(cx, |f, _| (f.selected, f.scroll.offset())));
        assert_eq!((before.kind, before.connected, offset.0), (SearchKind::Host, false, 2));
        core.sessions().connect(before.id.clone());
        wait_until(cx, |cx| picked(cx).connected);
        let after = picked(cx);
        assert_eq!(after.id, before.id);
        assert!(field.read_with(cx, |f, _| f.selected) < 2, "a connected host ranks first");
        wait_until(cx, |cx| picked(cx).latency.is_some());
        assert_eq!(picked(cx).id, before.id);
        assert_eq!(field.read_with(cx, |f, _| f.scroll.offset()), offset.1);
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn the_scrim_blocks_clicks_until_it_has_faded_out(cx: &mut TestAppContext) {
        let (store, _, cx) = open(cx, MockScenario::Overview);
        cx.update(|w, _| w.activate_window());
        let field = cx.update(|w, _| w.find("global-search").bounds().center());
        let settle = |cx: &mut gpui_kit::VisualTestContext| {
            for _ in 0..60 {
                cx.executor().advance_clock(std::time::Duration::from_millis(16));
                cx.update(|w, cx| w.simulate_next_frame(cx));
                draw(cx);
            }
        };
        cx.dispatch_action(crate::shortcuts::GlobalSearch);
        settle(cx);
        cx.simulate_keystrokes("escape");
        draw(cx);
        cx.simulate_click(field, gpui_kit::Modifiers::none());
        settle(cx);
        assert!(cx.debug_bounds("search-terminal").is_none(), "a click on the fading scrim reached the field");
        cx.simulate_click(field, gpui_kit::Modifiers::none());
        settle(cx);
        assert!(cx.debug_bounds("search-terminal").is_some());
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn global_search_groups_and_rows_reveal_from_search_files(cx: &mut TestAppContext) {
        let (store, _, cx) = open(cx, MockScenario::Showcase);
        let core = store.read_with(cx, |s, _| s.core().clone());
        let session = core.sessions().connect(rokan_app::backend::mock::SHOWCASE_HOSTS[0].into());
        wait_until(cx, |cx| {
            store.read_with(cx, |s, _| {
                s.sessions()
                    .sessions
                    .iter()
                    .any(|r| r.id == session && r.status == rokan_app::sessions::SessionStatus::Connected)
            })
        });
        futures::executor::block_on(crate::files::shot::seed_recent(&core, session)).unwrap();
        cx.dispatch_action(crate::shortcuts::GlobalSearch);
        draw(cx);
        for id in ["search-terminal", "search-create", "search-forward"] {
            assert!(cx.debug_bounds(id).is_some(), "{id}");
        }
        cx.update(|w, cx| w.input("/home/mock/", cx));
        wait_until(cx, |cx| {
            store.read_with(cx, |s, _| {
                search(s, "/home/mock/".into())
                    .iter()
                    .filter(|r| r.kind == SearchKind::File && !r.size.is_empty())
                    .count()
                    == 2
            })
        });
        draw(cx);
        assert!(cx.debug_bounds("ui-search-files").is_some());
        store.read_with(cx, |s, _| {
            let results = search(s, "/home/mock/".into());
            for (name, size) in [("backup.tar.gz", "700 MB"), ("notes.txt", "12 B")] {
                let row = results.iter().find(|r| r.name == name).unwrap();
                assert_eq!(row.size, size);
                assert!(file_detail(&row.detail, name).ends_with(" · /home/mock/"));
            }
        });
        cx.update(|w, _| {
            w.find("search-reveal");
        });
        if cfg!(target_os = "macos") {
            cx.simulate_keystrokes("ctrl-enter");
            draw(cx);
            assert!(cx.debug_bounds("ui-search-files").is_some(), "Ctrl+Enter is not the primary modifier on macOS");
        }
        cx.simulate_keystrokes(if cfg!(target_os = "macos") { "cmd-enter" } else { "ctrl-enter" });
        wait_until(cx, |cx| {
            store.read_with(cx, |s, cx| {
                let b = &s.features.files.read(cx).browser;
                b.snapshot.path == "/home/mock" && b.selection.len() == 1
            })
        });
        shutdown(&store, cx);
    }
}
