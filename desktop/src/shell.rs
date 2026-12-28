//! Root routing follows the core snapshot. Keep focus on a painted element for action dispatch.
//! Shortcut changes replace only the rokan namespace so GPUI inputs and popovers retain their bindings.
//! Report readiness after the first presentation, including problem and welcome screens.
//! Nothing moves keyboard focus to content behind a modal: while a sheet, the importer, the quit confirmation, a pending
//! prompt or any shared dialog is open, `refocus` and the screen-change focus leave focus where it is, so showing the
//! window again or a page or terminal change behind the modal never hands keystrokes to the content underneath.
//! GPUI sends the keys and actions of an element that is not drawn to the root of the window, above the shell that answers
//! them. So when an element of a page goes with the focus, the nearest one around it that is left takes the focus, once
//! the lists and menus that move their own focus after a frame have done so. An open panel keeps it (`DockArea::keeps`),
//! as the keys that follow a field that went must not reach the shell of the terminal; the page takes it only when the
//! panel is gone. While a maximized bottom dock covers the page, and from the moment it starts to grow over it, the area
//! itself holds it, unless a control in there has it, and gives it to the page when that is back. The terminal is built
//! again when the window is shown or uncovered, which leaves the focus in a panel that has it (`DockArea::holds_focus`).
//!
//! The tests draw no text, so `ink` adds up the alpha of what is filled or framed in an area, and `assert_fades_in` checks
//! that an area shows its new content faintly and then in full while the rest stays as it is.
use crate::{
    bridge::Store,
    dock::{DockArea, panels},
    gallery::Gallery,
    overview::HostsView,
    shortcuts::*,
    status_bar::StatusBar,
    terminal::{page::TerminalPage, view::TerminalView},
    theme::ThemeColorName,
    titlebar::TitleBar,
    top_bar::TopBar,
    ui,
};
use gpui_kit::{AnyView, Context, Entity, FocusHandle, Focusable as _, Task, Window, base, div, prelude::*, px};
use rokan_app::{
    app::{AppError, AppPage, BootScreen, ModelId},
    i18n::t,
    layout::Dock,
    settings::{ReduceMotion, SettingsModel},
    shortcuts::Shortcut,
};
use std::{sync::Arc, time::Duration};
pub fn raise(page: Option<AppPage>, w: &mut Window, cx: &mut gpui_kit::App) {
    #[cfg(windows)]
    crate::os::tray::show(w, true);
    w.activate_window();
    let Some(root) = crate::sheet::root(w, cx) else { return };
    let manage = root.read(cx).store.read(cx).features.manage.clone();
    if manage.read(cx).sheets_hidden {
        manage.update(cx, |m, cx| {
            m.sheets_hidden = false;
            cx.notify()
        })
    }
    if let Some(page) = page
        && !manage.read(cx).has_editor()
        && !root.read(cx).store.read(cx).core().state().lock.locked
    {
        root.update(cx, |s, cx| s.show(Some(page), w, cx))
    }
}

#[derive(Debug, PartialEq)]
enum Close {
    Refuse,
    Hide,
    Quit,
}
fn closing(importing: bool, pending: bool, busy: bool) -> Close {
    if importing || pending {
        Close::Refuse
    } else if busy {
        Close::Hide
    } else {
        Close::Quit
    }
}

pub(crate) fn close(w: &mut Window, cx: &mut gpui_kit::App) {
    close_after(false, w, cx);
}

#[cfg(test)]
struct TestTray(bool);
#[cfg(test)]
impl gpui_kit::Global for TestTray {}
#[cfg(test)]
pub(crate) fn set_tray(available: bool, cx: &mut gpui_kit::App) {
    cx.set_global(TestTray(available))
}
#[cfg(test)]
pub(crate) fn close_with_tray(available: bool, w: &mut Window, cx: &mut gpui_kit::App) {
    set_tray(available, cx);
    close(w, cx)
}

fn tray_available(_cx: &gpui_kit::App) -> bool {
    #[cfg(test)]
    if let Some(tray) = _cx.try_global::<TestTray>() {
        return tray.0;
    }
    #[cfg(not(target_os = "macos"))]
    return crate::os::tray::available(_cx);
    #[cfg(target_os = "macos")]
    false
}

/// The tray and the work may change while a question is up, so each answer starts over. `discard` is the yes to drop drafts.
#[cfg_attr(windows, allow(clippy::only_used_in_recursion, reason = "a hidden window keeps its drafts there"))]
fn close_after(discard: bool, w: &mut Window, cx: &mut gpui_kit::App) {
    let Some(root) = crate::sheet::root(w, cx) else { return };
    let core = root.read(cx).store.read(cx).core().clone();
    let tray = core.tray().state();
    let hides = tray.busy && tray_available(cx);
    let writing = crate::latency::writing(&core) || crate::tunnels::running(&core);
    match closing(core.import().busy() || hides && writing, tray.quit_pending, hides) {
        Close::Refuse => {}
        _ if crate::sheet::unsaved(std::rc::Rc::new(move |w, cx| close_after(discard, w, cx)), w, cx) => {}
        Close::Quit => crate::quit::request(w, cx),
        #[cfg(not(windows))]
        Close::Hide if crate::main_window::leaves(cx) => {
            let s = root.read(cx);
            let draft = s.store.read(cx).features.manage.read(cx).has_editor() || s.settings.read(cx).unsaved_command(cx);
            if discard || !draft {
                crate::sheet::decline(w, cx);
                hide(w, cx);
                crate::main_window::leave(w, cx)
            } else if !crate::sheet::asking(w, cx) {
                let question = |_: &_| ui::confirm_dialog(t("ui-discard-confirm"), "", t("ui-discard"), false);
                let answer = |yes, w: &mut Window, cx: &mut gpui_kit::App| {
                    if yes {
                        w.defer(cx, |w, cx| close_after(true, w, cx))
                    }
                };
                crate::sheet::ask(question, |_| true, answer, w, cx)
            }
        }
        Close::Hide => hide(w, cx),
    }
}

#[allow(clippy::disallowed_methods)]
pub(crate) fn hide(w: &mut Window, cx: &mut gpui_kit::App) {
    let Some(root) = crate::sheet::root(w, cx) else { return };
    root.read(cx).store.read(cx).core().prompts().cancel_all();
    let manage = root.read(cx).store.read(cx).features.manage.clone();
    crate::manage::sheets::hide(manage, cx);
    let plugins = root.read(cx).store.read(cx).features.plugins.clone();
    crate::plugins::hide(&plugins, cx);
    crate::sheet::dismiss(w, cx);
    ui::clear_toast(cx);
    root.update(cx, |s, cx| {
        if let Some(view) = s.importer.take() {
            view.update(cx, |s, cx| s.dismiss(w, cx));
        }
        s.terminal_page.update(cx, |p, cx| p.sync_sheets(false, true, cx));
        s.store.read(cx).overview.clone().update(cx, |a, cx| a.reset(cx));
        s.settings.update(cx, |s, _| s.hide(false));
        cx.notify();
    });
    #[cfg(windows)]
    crate::os::tray::show(w, false);
}

fn font() -> gpui_kit::Font {
    #[cfg(windows)]
    return gpui_kit::Font {
        fallbacks: Some(gpui_kit::FontFallbacks::from_fonts(vec!["Microsoft YaHei UI".into()])),
        ..gpui_kit::font("Segoe UI")
    };
    #[cfg(target_os = "linux")]
    return gpui_kit::Font {
        fallbacks: Some(gpui_kit::FontFallbacks::from_fonts(crate::os::han_fonts(&rokan_app::i18n::current()))),
        ..crate::os::ui_font().map_or_else(Default::default, gpui_kit::font)
    };
    #[cfg(target_os = "macos")]
    gpui_kit::Font::default()
}

pub(crate) fn frame(store: &Store) -> gpui_kit::Div {
    let theme = store.theme();
    div()
        .size_full()
        .flex()
        .flex_col()
        .font(font())
        .when(!store.settings().ui_font.is_empty(), |root| root.font_family(store.settings().ui_font.clone()))
        .bg(theme.color(ThemeColorName::Background))
        .text_color(theme.color(ThemeColorName::Text))
        .text_size(px(theme.metrics.body))
        .line_height(gpui_kit::relative(ui::ROW_LINE))
        .child(ui::presses())
}

/// Keys and the watch on Tab belong to the app, not to a window.
fn bind(cx: &mut gpui_kit::App) {
    cx.bind_keys(
        [
            ("enter", "CommandBar > Input"),
            ("shift-enter", "CommandBar > Input"),
            ("escape", "CommandBar > Input"),
            ("up", "CommandHistory > CommandBar > Input"),
            ("down", "CommandHistory > CommandBar > Input"),
            // The root moves the focus with Tab and copies with Ctrl+C; both belong to the shell here.
            ("tab", "Terminal"),
            ("shift-tab", "Terminal"),
            ("ctrl-c", "Terminal"),
        ]
        .map(|(key, context)| gpui_kit::KeyBinding::new(key, gpui_kit::NoAction, Some(context))),
    );
    ui::leave_on_tab("CommandBar > Input", cx);
    ui::leave_on_tab("TextArea > Input", cx);
    cx.bind_keys([gpui_kit::KeyBinding::new(
        "alt-enter",
        base::input::Enter { secondary: false, shift: true },
        Some("CommandBar > Input"),
    )]);
    cx.bind_keys(["enter", "shift-enter", "escape"].map(|key| gpui_kit::KeyBinding::new(key, gpui_kit::NoAction, Some("TerminalSearch > Input"))));
    ui::track(cx)
}

type Ready = Box<dyn FnOnce(&'static str, &mut Window, &mut gpui_kit::App)>;
pub struct Shell {
    pub(crate) store: Entity<Store>,
    hosts: Entity<HostsView>,
    prompts: Entity<crate::prompts::Prompts>,
    gallery: Option<Entity<Gallery>>,
    focus: FocusHandle,
    pub(crate) terminal_page: Entity<TerminalPage>,
    terminal: Option<Entity<TerminalView>>,
    overview: Entity<DockArea>,
    pub(crate) terminal_area: Entity<DockArea>,
    transfers: Entity<DockArea>,
    containers: Entity<DockArea>,
    manage: Entity<DockArea>,
    forwards: Entity<DockArea>,
    ai: Entity<DockArea>,
    costs: Entity<DockArea>,
    plugins: Entity<DockArea>,
    pub(crate) underlays: Vec<AnyView>,
    pub(crate) leaving: Vec<gpui_kit::EntityId>,
    pub(crate) sheet: Option<AnyView>,
    pub(crate) quit: Option<(rokan_app::sessions::ConfirmText, ui::SheetLife)>,
    pub(crate) settings: Entity<crate::settings::SettingsView>,
    pub(crate) top: Entity<TopBar>,
    status: Entity<StatusBar>,
    page: AppPage,
    lock_epoch: u64,
    screen: BootScreen,
    screen_view: Option<AnyView>,
    tabs: usize,
    table: Vec<Shortcut>,
    motion: Option<ReduceMotion>,
    scrollbars: Option<(f32, gpui_kit::Hsla, bool)>,
    spinner: bool,
    pub(crate) backup_error: Option<(String, ui::SheetLife)>,
    zoom_error: Option<String>,
    starting: bool,
    starting_timer: Option<Task<()>>,
    ready: Option<Ready>,
    pub(crate) tooltip: bool,
    tray_panel: Option<Entity<crate::tray::Panel>>,
    toast: Entity<ui::Toast>,
    pub(crate) importer: Option<Entity<crate::import::Importer>>,
}
impl Shell {
    pub fn new(store: Entity<Store>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let left = crate::main_window::adopt(window, cx);
        if left.is_none() {
            bind(cx)
        }
        #[cfg(windows)]
        {
            let settings = store.read(cx).core().settings();
            crate::shortcuts::map_symbols(&settings, None, true, cx);
            store.update(cx, |s, _| s.refresh(rokan_app::app::ModelId::Settings));
            let weak = cx.weak_entity();
            cx.on_keyboard_layout_change(move |cx| {
                crate::shortcuts::map_symbols(&settings, None, true, cx);
                let _ = weak.update(cx, |shell, cx| {
                    shell.table.clear();
                    shell.store.update(cx, |s, cx| {
                        s.refresh(rokan_app::app::ModelId::Settings);
                        cx.notify();
                    });
                });
            })
            .detach();
        }
        crate::terminal::clipboard::subscribe(&store, window, cx);
        let hosts = cx.new(|cx| HostsView::new(store.clone(), window, cx));
        let terminal_page = cx.new(|cx| TerminalPage::new(store.clone(), window, cx));
        window.on_window_should_close(cx, |w, cx| {
            close(w, cx);
            false
        });
        let container_page = crate::containers::page(store.clone(), window, cx);
        let manage_page = crate::manage::page(store.clone(), window, cx);
        let mut area = |page, name, center, cx: &mut Context<Self>| {
            let panels = panels::catalogue(page, store.clone(), cx);
            let dock = cx.new(|cx| DockArea::new(name, panels, center, panels::pulses(page), store.clone(), cx));
            cx.observe_in(&dock, window, move |s, _, w, cx| {
                if s.page != page {
                    return;
                }
                let area = s.dock().unwrap().read(cx);
                let back = !area.covers_center(w, cx) && w.focused(cx).is_some_and(|f| !area.keeps(&f));
                let held = area.holds_focus(w, cx);
                if s.sync_terminal(w, cx) && !held || back {
                    s.refocus(w, cx)
                }
                cx.notify()
            })
            .detach();
            dock
        };
        let overview = area(AppPage::Overview, "overview", hosts.clone().into(), cx);
        let terminal_area = area(AppPage::Terminal, "terminal", terminal_page.clone().into(), cx);
        let transfers = area(AppPage::Transfers, "transfers", crate::transfers::page(store.clone(), cx), cx);
        let containers = area(AppPage::Containers, "containers", container_page, cx);
        let manage = area(AppPage::Manage, "manage", manage_page, cx);
        let forwards = area(AppPage::Forwards, "forwards", crate::forwards::page(store.clone(), cx), cx);
        let ai = area(AppPage::Ai, "ai", crate::ai::page(store.clone(), cx), cx);
        let costs = area(AppPage::Costs, "costs", crate::costs::page(store.clone(), cx), cx);
        let plugins = area(AppPage::Plugins, "plugins", crate::plugins::page(store.clone(), cx), cx);

        crate::manage::sheets::observe(&store, window, cx);
        crate::plugins::observe(&store, window, cx);
        hosts.update(cx, |view, _| view.dock = Some(overview.downgrade()));
        cx.subscribe(&store, |shell, _, _: &crate::terminal::page::ShowHistory, cx| {
            shell.terminal_area.update(cx, |area, cx| area.activate("command-history", cx))
        })
        .detach();
        cx.observe(&store.read(cx).features.cloud.clone(), |_, _, cx| cx.notify()).detach();
        let settings = crate::main_window::settings(cx).unwrap_or_else(|| crate::settings::SettingsView::build(&store, cx));
        let owner = cx.entity().downgrade();
        let top = cx.new(|cx| TopBar::new(owner, store.clone(), settings.clone(), window, cx));
        crate::editor::watch(&store, window, cx);
        cx.observe_in(&store, window, |this, _, w, cx| this.sync(w, cx)).detach();
        cx.on_focus_lost(window, |s, w, cx| {
            let Some(left) = w.focus_lost_restore_target(cx).filter(|left| *left != s.focus) else {
                return;
            };
            cx.defer_in(w, move |s, w, cx| {
                if w.focused(cx).is_some_and(|f| f.is_rendered(w)) {
                    return;
                }
                if s.dock().is_some_and(|dock| dock.read(cx).keeps(&left)) {
                    left.focus(w, cx)
                } else {
                    s.uncovered(w, cx)
                }
            })
        })
        .detach();
        crate::frame::follow(window, cx);
        cx.observe_window_activation(window, |s, w, cx| {
            s.style_base(w, cx);
            s.sync_terminal(w, cx);
            cx.notify()
        })
        .detach();
        store.update(cx, |s, cx| {
            s.set_visible(window.visibility().is_visible(), cx);
            if left.is_some() {
                cx.notify() // the feature stores are new and take the hosts from it
            }
        });
        cx.observe_window_visibility(window, |s, _, w, cx| {
            s.store.update(cx, |s, cx| s.set_visible(w.visibility().is_visible(), cx));
            let held = s.dock().is_some_and(|dock| dock.read(cx).holds_focus(w, cx));
            if s.sync_terminal(w, cx) && !held {
                s.refocus(w, cx)
            }
            s.tell_failure(w, cx);
            cx.notify()
        })
        .detach();
        let desktops = store.read(cx).pulse(ModelId::Desktops).clone();
        cx.observe_in(&desktops, window, |s, _, w, cx| s.tell_failure(w, cx)).detach();
        let mut shell = Self {
            status: cx.new(|cx| StatusBar::new(store.clone(), cx)),
            prompts: cx.new(|cx| crate::prompts::Prompts::new(store.clone(), cx)),
            toast: cx.new(|cx| ui::Toast::new(store.clone(), cx)),
            store,
            hosts,
            gallery: None,
            focus: cx.focus_handle(),
            terminal_page,
            terminal: None,
            overview,
            terminal_area,
            transfers,
            containers,
            manage,
            forwards,
            ai,
            costs,
            plugins,
            underlays: vec![],
            leaving: vec![],
            sheet: None,
            quit: None,
            settings,
            top,
            page: AppPage::Overview,
            lock_epoch: 0,
            screen: BootScreen::Starting,
            screen_view: None,
            tabs: left.map_or(0, |left| left.tabs),
            table: vec![],
            motion: None,
            scrollbars: None,
            spinner: false,
            backup_error: None,
            zoom_error: None,
            starting: false,
            starting_timer: Some(Self::time_start(cx)),
            ready: None,
            tooltip: false,
            tray_panel: None,
            importer: None,
        };
        shell.sync(window, cx);
        shell
    }
    /// "Starting" shows only when it takes long enough to notice.
    fn time_start(cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |weak, cx| {
            cx.background_executor().timer(Duration::from_millis(300)).await;
            let _ = weak.update(cx, |s, cx| {
                s.starting = true;
                cx.notify();
            });
        })
    }
    fn sync(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let s = self.store.read(cx);
        if self.lock_epoch != s.lock_epoch {
            self.lock_epoch = s.lock_epoch;
            self.backup_error = None;
            self.underlays.clear();
            self.sheet = None;
            ui::clear_toast(cx);
        }
        let s = self.store.read(cx);
        let screen = s.boot().screen.clone();
        let page = s.boot().page;
        let tabs = s.sessions().tabs.len();
        let motion = s.settings().reduce_motion;
        if self.table != s.shortcuts() {
            self.table = s.shortcuts().to_vec();
            let mut keys: Vec<_> = cx
                .key_bindings()
                .borrow()
                .bindings()
                .filter(|key| !key.action().name().starts_with("rokan::"))
                .cloned()
                .collect();
            keys.extend(bindings(&self.table, std::env::consts::OS, cx));
            cx.clear_key_bindings();
            cx.bind_keys(keys);
        }
        if self.motion != Some(motion) {
            self.motion = Some(motion);
            let software = w.gpu_specs().is_some_and(|gpu| gpu.is_software_emulated);
            base::set_reduce_motion_preference(ui::motion::preference(motion, software), cx)
        }
        self.style_base(w, cx);
        let changed = self.screen != screen;
        if (changed && screen != BootScreen::Shell) || (self.page == AppPage::Settings && page != self.page) {
            self.settings.update(cx, |settings, _| settings.hide(screen != BootScreen::Shell));
        }
        if changed {
            self.underlays.clear();
            self.sheet = None;
            if !matches!(screen, BootScreen::Shell | BootScreen::Welcome)
                && let Some((_, life)) = self.quit.take()
                && !life.closing()
            {
                self.store.read(cx).core().tray().answer_quit(false);
            }
            if !matches!(screen, BootScreen::Welcome | BootScreen::Shell)
                && let Some(view) = self.importer.take()
            {
                view.update(cx, |s, cx| s.dismiss(w, cx));
            }
            self.screen_view = match screen {
                BootScreen::Welcome => Some(cx.new(|cx| crate::welcome::WelcomeView::new(self.store.clone(), cx)).into()),
                BootScreen::Locked => Some(cx.new(|cx| crate::lock::LockView::new(self.store.clone(), w, cx)).into()),
                BootScreen::SetPassword => Some(cx.new(|cx| crate::lock::CreateView::new(self.store.clone(), w, cx)).into()),
                BootScreen::Problem(_) | BootScreen::KeyStoreWaiting => Some(cx.new(|_| crate::boot::BootView(self.store.clone())).into()),
                _ => None,
            };
            self.screen = screen;
            self.starting = false;
            self.starting_timer = (self.screen == BootScreen::Starting).then(|| Self::time_start(cx));
        }
        if changed && self.screen == BootScreen::Locked {
            self.store.read(cx).overview.clone().update(cx, |s, cx| s.reset(cx));
        }
        if self.screen == BootScreen::Shell && self.gallery.is_none() {
            if tabs > self.tabs
                && page != AppPage::Terminal
                && !(page == AppPage::Manage
                    && matches!(
                        crate::monitor::store::focused(self.store.read(cx)),
                        Some(rokan_app::sessions::SessionTarget::Ssh { .. })
                    ))
            {
                self.store.read(cx).core().navigate(AppPage::Terminal)
            }
            if tabs == 0 && self.tabs > 0 && page == AppPage::Terminal {
                self.store.read(cx).core().navigate(AppPage::Overview)
            }
            let switched = page != self.page;
            self.page = page;
            let moved = self.sync_terminal(w, cx);
            let refocus = changed || switched || moved && page == AppPage::Terminal;
            self.tabs = tabs;
            if refocus {
                self.refocus(w, cx)
            }
        } else if changed {
            self.sync_terminal(w, cx);
            if !matches!(self.screen, BootScreen::Locked | BootScreen::SetPassword) && !self.covered(w, cx) {
                self.focus.focus(w, cx)
            }
        }
        cx.notify();
    }
    fn tell_failure(&self, w: &Window, cx: &mut Context<Self>) {
        let failure = w.visibility().is_visible().then(|| self.store.read(cx).core().desktops().take_failure());
        if let Some(failure) = failure.flatten() {
            ui::show_failure(failure, cx)
        }
    }
    fn style_base(&mut self, w: &Window, cx: &mut Context<Self>) {
        let store = self.store.clone();
        store.update(cx, |s, cx| {
            let theme = s.theme();
            let style = (theme.metrics.scale, theme.color(crate::theme::ThemeColorName::Track), ui::motion::active(w));
            if self.scrollbars.replace(style) != Some(style) {
                ui::style_base(theme, style.2, cx);
            }
        })
    }
    pub(crate) fn show_gallery(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.gallery = Some(cx.new(|_| Gallery::new(self.store.clone())));
        self.focus.focus(window, cx);
        cx.notify();
    }

    pub(crate) fn panel(&mut self, id: Option<String>, w: &mut Window, cx: &mut Context<Self>) {
        self.tray_panel = Some(cx.new(|cx| crate::tray::Panel::new(self.store.clone(), false, id, w, cx)));
        cx.notify()
    }

    pub fn on_ready(&mut self, ready: impl FnOnce(&'static str, &mut Window, &mut gpui_kit::App) + 'static) {
        self.ready = Some(Box::new(ready));
    }

    pub fn page(&self) -> AppPage {
        self.page
    }
    pub fn show(&mut self, page: Option<AppPage>, w: &mut Window, cx: &mut Context<Self>) {
        let page = page.unwrap_or(if self.tabs > 0 { AppPage::Terminal } else { AppPage::Overview });
        if self.page == AppPage::Settings && page != self.page {
            self.settings.update(cx, |settings, _| settings.hide(false));
        }
        self.store.read(cx).core().navigate(page);
        self.page = self.store.read(cx).core().state().page;
        self.sync_terminal(w, cx);
        self.refocus(w, cx);
        cx.notify();
    }
    fn sync_terminal(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let shown = self.page == AppPage::Terminal && self.screen == BootScreen::Shell && self.terminal_area.read(cx).center_visible(w, cx);
        let visible = shown && w.visibility().is_visible();
        let covered = self.covered(w, cx);
        self.terminal_page.update(cx, |p, cx| p.sync(visible, shown, covered, &self.store, w, cx));
        let view = self.terminal_page.read(cx).view.clone();
        let changed = self.terminal != view;
        self.terminal = view;
        changed
    }
    fn covered(&self, w: &Window, cx: &gpui_kit::App) -> bool {
        !self.underlays.is_empty()
            || self.sheet.is_some()
            || self.importer.is_some()
            || self.quit.is_some()
            || self.screen == BootScreen::Shell && !self.store.read(cx).prompts().pending.is_empty()
            || ui::any_dialog(w.window_handle().window_id(), cx)
    }
    pub(crate) fn uncovered(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.screen == BootScreen::Shell && self.gallery.is_none() {
            self.sync_terminal(w, cx);
            if w.focused(cx).is_none_or(|f| !f.is_rendered(w)) {
                self.refocus(w, cx)
            }
        }
    }
    fn refocus(&self, w: &mut Window, cx: &mut Context<Self>) {
        if self.covered(w, cx) {
            return;
        }
        let covering = self.dock().map(|dock| dock.read(cx)).filter(|dock| dock.covers_center(w, cx));
        let area = covering.map(|dock| dock.focus.clone());
        if let Some(area) = area {
            if !area.contains_focused(w, cx) {
                area.focus(w, cx)
            }
            return;
        }
        let focus = match (self.page, self.terminal()) {
            (AppPage::Overview, _) => self.hosts.focus_handle(cx),
            (AppPage::Terminal, Some(view)) => view.focus_handle(cx),
            _ => self.dock().map(|d| d.read(cx).center_focus.clone()).unwrap_or_else(|| self.focus.clone()),
        };
        focus.focus(w, cx);
    }
    pub fn spin(&mut self, visible: bool, cx: &mut Context<Shell>) {
        self.spinner = visible;
        cx.notify();
    }

    pub fn hosts(&self) -> &Entity<HostsView> {
        &self.hosts
    }

    pub fn terminal(&self) -> Option<&Entity<TerminalView>> {
        self.terminal.as_ref()
    }
    pub(crate) fn dock(&self) -> Option<&Entity<DockArea>> {
        match self.page {
            AppPage::Overview => Some(&self.overview),
            AppPage::Terminal => Some(&self.terminal_area),
            AppPage::Transfers => Some(&self.transfers),
            AppPage::Containers => Some(&self.containers),
            AppPage::Manage => Some(&self.manage),
            AppPage::Forwards => Some(&self.forwards),
            AppPage::Ai => Some(&self.ai),
            AppPage::Costs => Some(&self.costs),
            AppPage::Plugins => Some(&self.plugins),
            _ => None,
        }
    }
    fn toggle(&self, d: Dock, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(area) = self.dock() {
            area.update(cx, |s, cx| s.toggle(d, w, cx));
        }
    }
    fn setting<F>(&self, cx: &mut Context<Shell>, change: impl FnOnce(Arc<SettingsModel>) -> F + 'static)
    where
        F: Future<Output = Result<(), AppError>>,
    {
        let settings = self.store.read(cx).core().settings();
        cx.spawn(async move |shell, cx| {
            let error = change(settings).await.err().map(|e| e.to_string());
            let _ = shell.update(cx, |s, cx| {
                if s.zoom_error != error {
                    s.zoom_error = error;
                    cx.notify();
                }
            });
        })
        .detach();
    }
}
impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(windows)]
        crate::os::ime::follow_focus(window, cx);
        let shell = self.screen == BootScreen::Shell && self.gallery.is_none();
        let name = match self.screen {
            BootScreen::Starting => "",
            BootScreen::Welcome => "welcome",
            BootScreen::Locked => "locked",
            BootScreen::Shell if shell => "shell",
            BootScreen::Shell => "gallery",
            _ => "problem",
        };
        if !name.is_empty()
            && let Some(ready) = self.ready.take()
        {
            window.on_next_frame(move |w, cx| ready(name, w, cx))
        }
        let bar = if shell {
            self.top.clone().into_any_element()
        } else {
            let s = self.store.read(cx);
            TitleBar::render(
                s.theme(),
                crate::titlebar::captions(window, cx),
                window,
                div(),
                div().when(
                    matches!(self.screen, BootScreen::Shell | BootScreen::RestorePending | BootScreen::NeedsRestart),
                    |e| e.child(TitleBar::menu(s.theme(), self.store.clone())),
                ),
            )
            .into_any_element()
        };
        let backup = crate::backup::store::overlay(self, window, cx);
        let store = self.store.read(cx);
        let theme = store.theme();
        let m = &theme.metrics;
        let mut root = frame(store)
            .track_focus(&self.focus)
            .child(bar)
            .when_some(self.zoom_error.as_ref().filter(|_| shell), |root, error| {
                root.child(ui::error_text_small("zoom-error", error.clone(), theme).debug_selector(|| "zoom-error".into()))
            });
        if self.screen != BootScreen::NeedsRestart && store.boot().lock.password {
            root = root.on_action(cx.listener(|s, _: &Lock, _, cx| {
                let core = s.store.read(cx).core().clone();
                cx.spawn(async move |_, _| core.lock().await).detach();
            }));
        }
        if shell || self.screen == BootScreen::Welcome {
            root = root.on_action(crate::import::open)
        }
        root = root.on_action(|_: &Quit, w, cx| crate::quit::request(w, cx));
        if shell && backup.is_none() && self.importer.is_none() && self.quit.is_none() {
            root = root.on_action(crate::editor::open);
        }
        if shell && backup.is_none() && self.importer.is_none() && self.sheet.is_none() && self.quit.is_none() {
            root = root
                .on_action(crate::forwards::new)
                .on_action(crate::forwards::show)
                .on_action(crate::files::show)
                .on_action(crate::files::reveal)
                .on_action(crate::containers::show)
                .on_action(crate::bench::open)
                .on_action(crate::route::open)
                .on_action(crate::monitor::install_agent)
                .on_action(cx.listener(|this, _: &ZoomIn, _, cx| this.setting(cx, async |settings| settings.zoom_in().await)))
                .on_action(cx.listener(|this, _: &ZoomOut, _, cx| this.setting(cx, async |settings| settings.zoom_out().await)))
                .on_action(cx.listener(|this, _: &ZoomReset, _, cx| this.setting(cx, async |settings| settings.zoom_reset().await)))
                .on_action(cx.listener(|this, _: &TerminalZoomIn, _, cx| this.setting(cx, async |settings| settings.terminal_zoom_in().await)))
                .on_action(cx.listener(|this, _: &TerminalZoomOut, _, cx| this.setting(cx, async |settings| settings.terminal_zoom_out().await)))
                .on_action(cx.listener(|this, _: &TerminalZoomReset, _, cx| this.setting(cx, async |settings| settings.terminal_zoom_reset().await)))
                .on_action(cx.listener(|this, action: &FillCommandBar, w, cx| {
                    if this.page != AppPage::Terminal {
                        this.show(Some(AppPage::Terminal), w, cx)
                    }
                    if !this.terminal_area.read(cx).center_visible(w, cx) {
                        this.toggle(Dock::Bottom, w, cx)
                    }
                    this.terminal_page.update(cx, |page, cx| page.fill_bar(Some(action.line.clone()), w, cx))
                }))
                .on_action(cx.listener(|this, _: &NewLocalTerminal, _, cx| {
                    this.store.read(cx).core().sessions().open_local();
                }))
                .on_action(cx.listener(|s, _: &ToggleSidebar, w, cx| s.toggle(Dock::Leading, w, cx)))
                .on_action(cx.listener(|s, _: &ToggleBottomPanel, w, cx| s.toggle(Dock::Bottom, w, cx)))
                .on_action(cx.listener(|s, _: &ToggleRightPanel, w, cx| s.toggle(Dock::Trailing, w, cx)))
                .on_action(cx.listener(|s, _: &NextTab, _, cx| s.store.read(cx).core().sessions().next_tab()))
                .on_action(cx.listener(|s, _: &PreviousTab, _, cx| s.store.read(cx).core().sessions().previous_tab()))
                .on_action(cx.listener(|s, action: &OpenSettings, w, cx| {
                    s.show(Some(AppPage::Settings), w, cx);
                    if let Some(category) = &action.category {
                        s.settings.update(cx, |view, cx| view.select(category, cx));
                    }
                }))
                .on_action(cx.listener(|s, _: &Settings, w, cx| s.show(Some(AppPage::Settings), w, cx)))
                .on_action(cx.listener(|s, _: &GlobalSearch, w, cx| crate::global_search::focus(&s.top.read(cx).field.clone(), w, cx)));
        }
        let mut body = div().flex_1().min_h_0().relative();
        if shell {
            body = body.debug_selector(|| "shell-body".into());
            body = match self.page {
                AppPage::Overview => body.child(self.overview.clone()),
                AppPage::Terminal => crate::terminal::page::actions(body, self.store.clone()).child(self.terminal_area.clone()),
                AppPage::Settings => body.child(self.settings.clone()),
                _ => body.child(self.dock().unwrap().clone()),
            };
            if self.spinner && ui::motion::active(window) {
                body = body.child(div().absolute().top(px(m.spacing[1])).right(px(m.spacing[1])).child(ui::spinner(theme)))
            }
        } else if name == "gallery" {
            body = body.children(self.gallery.clone())
        } else {
            body = body
                .flex()
                .flex_col()
                .gap(px(m.spacing[2]))
                .items_center()
                .justify_center()
                .debug_selector(move || name.into())
                .children(self.screen_view.clone());
            match self.screen {
                BootScreen::Starting if self.starting => {
                    body = body
                        .when(ui::motion::active(window), |e| e.child(ui::spinner(theme)))
                        .child(div().debug_selector(|| "ui-boot-starting".into()).child(t("ui-boot-starting")))
                }
                BootScreen::RestorePending => body = body.child(crate::backup::pending(store, window, cx)),
                BootScreen::NeedsRestart => body = body.child(t("ui-boot-restart-note")).child(crate::boot::exit(theme)),
                _ => {}
            }
        }
        let viewport = crate::frame::inner_size(window);
        if viewport.width < px(m.min_window_width) || viewport.height < px(m.min_window_height) {
            body = div().flex_1().min_h_0().flex().child(
                ui::scroll("shell-scroll", div().flex_1(), ui::ScrollAxis::Both).child(
                    body.flex_none()
                        .size_full()
                        .min_w(px(m.min_window_width))
                        .min_h(px(m.min_window_height - m.h44 - if shell { m.h24 } else { 0. })),
                ),
            );
        }
        let root = root
            .child(body)
            .when(shell, |e| e.child(self.status.clone()).child(store.overview.clone()))
            .children(self.importer.clone())
            .when(backup.is_none(), |e| {
                e.children(self.underlays.iter().chain(&self.sheet).map(|view| {
                    div()
                        .id(gpui_kit::ElementId::View(view.entity_id()))
                        .absolute()
                        .inset_0()
                        .occlude()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(view.clone())
                }))
            })
            .children(backup)
            .when(shell, |e| e.children(crate::transfers::conflict(store, window, cx)).child(self.prompts.clone()))
            .when_some(self.tray_panel.as_ref().filter(|_| shell), |e, p| {
                let pins = store.core().pins().state();
                e.child(
                    div()
                        .absolute()
                        .top(px(m.h40))
                        .right(px(m.spacing[4]))
                        .flex()
                        .flex_col()
                        .items_end()
                        .gap(px(m.spacing[2]))
                        .when(!pins.rows.is_empty(), |e| {
                            e.child(
                                ui::floating(theme).p(px(m.spacing[2])).flex().flex_col().gap(px(m.spacing[1])).children(
                                    [
                                        rokan_app::pins::PinStyle::Bars,
                                        rokan_app::pins::PinStyle::Rings,
                                        rokan_app::pins::PinStyle::Number,
                                    ]
                                    .map(|style| crate::tray::pins::preview(store, &pins, style, 3, window, cx)),
                                ),
                            )
                        })
                        .child(p.clone()),
                )
            })
            .when_some(self.quit.as_ref(), |e, (text, life)| e.child(crate::quit::dialog(text, *life, theme, cx)))
            .child(gpui_kit::deferred(self.toast.clone()).with_priority(base::TOP_PRIORITY));
        crate::frame::draw(root, theme, window)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::bridge::{attach, draw, system, wait_until};

    use gpui_kit::{Modifiers, TestAppContext, VisualTestContext, size};
    use rokan_app::backend::mock::MockScenario;

    const POPULATED: MockScenario = MockScenario::Populated { connections: 3, groups: 1 };

    pub(crate) fn open(cx: &mut TestAppContext, scenario: MockScenario) -> (Entity<Store>, Entity<Shell>, &mut VisualTestContext) {
        let empty = matches!(scenario, MockScenario::Populated { connections: 0, .. });
        cx.executor().allow_parking();
        let store = cx.update(|cx| {
            gpui_kit::base::init(cx);

            attach(crate::bridge::Source::Mock(scenario), system(), cx)
        });
        let root = store.clone();
        let (_, cx) = cx.add_window_view(|window, cx| {
            let shell = cx.new(|cx| Shell::new(root, window, cx));
            base::Root::new(shell, window, cx)
        });
        let shell = cx.update(|w, cx| crate::sheet::root(w, cx).unwrap());
        cx.simulate_resize(size(px(1440.0), px(900.0)));
        wait_until(cx, |cx| {
            store.read_with(cx, |store, _| match store.boot().screen {
                BootScreen::Starting => false,
                BootScreen::Shell => (empty || store.hosts().total > 0) && !store.hosts().loading,
                _ => true,
            })
        });

        draw(cx);
        (store, shell, cx)
    }

    fn rendered(shell: &Entity<Shell>, cx: &mut VisualTestContext) -> Vec<String> {
        shell.read_with(cx, |shell, cx| shell.hosts().read(cx).rendered().to_vec())
    }

    pub(crate) fn shutdown(store: &Entity<Store>, cx: &mut VisualTestContext) {
        store.read_with(cx, |store, _| store.core().shutdown());
    }

    #[gpui_kit::test]
    fn focus_follows_shown_terminal_and_page(cx: &mut TestAppContext) {
        let (store, shell, cx) = open(cx, POPULATED);
        let core = store.read_with(cx, |store, _| store.core().clone());
        let shown = |shell: &Entity<Shell>, cx: &mut VisualTestContext| {
            shell.read_with(cx, |shell, cx| shell.terminal().map(|view| view.read(cx).session().to_owned()))
        };
        let focused = |shell: &Entity<Shell>, cx: &mut VisualTestContext| {
            let shell = shell.clone();
            cx.update(|window, cx| {
                let shell = shell.read(cx);
                (
                    shell.hosts().focus_handle(cx).is_focused(window),
                    shell.terminal().is_some_and(|view| view.focus_handle(cx).is_focused(window)),
                )
            })
        };
        cx.update(|window, _| window.activate_window());
        let first = core.sessions().open_local();
        wait_until(cx, |cx| shell.read_with(cx, |shell, _| shell.terminal().is_some()));
        let view = shell.read_with(cx, |shell, _| shell.terminal().cloned().unwrap());
        assert!(core.mock_feed(first.clone(), b"\x1b[1 q".into()));
        wait_until(cx, |cx| view.read_with(cx, |view, _| view.blinking()));
        let second = core.sessions().open_local();
        wait_until(cx, |cx| {
            shell.read_with(cx, |shell, cx| shell.terminal().is_some_and(|view| view.read(cx).session() == second))
        });
        assert!(!view.read_with(cx, |view, _| view.blinking()));
        let tab = store.read_with(cx, |store, _| store.sessions().active.clone().unwrap());
        core.sessions().close_tab(tab);
        wait_until(cx, |cx| {
            shell.read_with(cx, |shell, cx| shell.terminal().is_some_and(|view| view.read(cx).session() == first))
        });
        draw(cx);
        assert_eq!(shown(&shell, cx), Some(first));
        assert_eq!(focused(&shell, cx), (false, true));
        shell.update_in(cx, |shell, window, cx| shell.show(Some(AppPage::Overview), window, cx));
        draw(cx);
        assert_eq!(focused(&shell, cx), (true, false));
        shell.update_in(cx, |shell, window, cx| shell.show(None, window, cx));
        draw(cx);
        assert_eq!(focused(&shell, cx), (false, true));
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn small_window_keeps_scaled_content_reachable(cx: &mut TestAppContext) {
        let (store, _, cx) = open(cx, POPULATED);
        cx.simulate_resize(size(px(960.), px(600.)));
        let core = store.read_with(cx, |s, _| s.core().clone());
        for scale in [150, 100] {
            futures::executor::block_on(core.settings().set_ui_scale(scale)).unwrap();
            wait_until(cx, |cx| store.read_with(cx, |s, _| s.theme().metrics.scale == scale as f32 / 100.));
            draw(cx);
            let bounds = cx.debug_bounds("shell-body").unwrap();
            let m = store.read_with(cx, |s, _| s.theme().metrics.clone());
            assert!(
                bounds.size.width >= px(m.min_window_width) && bounds.size.height >= px(m.min_window_height - m.h44 - m.h24),
                "{bounds:?}"
            );
            if scale == 150 {
                let pos = gpui_kit::point(px(100.), px(70.));
                crate::bridge::scroll(cx, pos, -600., 0.);
                crate::bridge::scroll(cx, pos, 0., -400.);
                let moved = cx.debug_bounds("shell-body").unwrap();
                assert!(moved.right() <= px(960.) && moved.bottom() <= px(600.), "{moved:?}");
            }
        }
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn list_shows_rows(cx: &mut TestAppContext) {
        let (store, shell, cx) = open(cx, POPULATED);
        let ids: Vec<String> = store.read_with(cx, |store, _| store.core().hosts().rows(0, 10).rows.into_iter().map(|row| row.id).collect());
        let rendered = rendered(&shell, cx);
        assert_eq!(ids.len(), 3);
        assert!(ids.iter().all(|id| rendered.contains(id)), "{rendered:?}");
        assert!(rendered.iter().any(|item| item.starts_with("section:")), "{rendered:?}");
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn typing_filters(cx: &mut TestAppContext) {
        let (store, _shell, cx) = open(cx, POPULATED);
        let point = cx.debug_bounds("sidebar-filter").unwrap().center();
        cx.simulate_click(point, Modifiers::none());
        draw(cx);
        cx.simulate_keystrokes("w e b");
        wait_until(cx, |cx| {
            store.read_with(cx, |store, _| store.hosts().query == "web" && store.hosts().shown == 1)
        });
        cx.simulate_keystrokes("backspace");
        wait_until(cx, |cx| store.read_with(cx, |store, _| store.hosts().query == "we"));
        cx.simulate_keystrokes("escape");
        wait_until(cx, |cx| {
            store.read_with(cx, |store, _| store.hosts().query.is_empty() && store.hosts().shown == 3)
        });
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn header_click_sorts(cx: &mut TestAppContext) {
        let (store, _shell, cx) = open(cx, POPULATED);
        for ascending in [true, false] {
            let header = cx.debug_bounds("hosts-header-host").unwrap();
            cx.simulate_click(header.center(), Modifiers::none());
            wait_until(cx, |cx| {
                store.read_with(cx, |store, _| store.hosts().sort.column == "host" && store.hosts().sort.ascending == ascending)
            });
            draw(cx);
        }
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn enter_connects(cx: &mut TestAppContext) {
        let (store, shell, cx) = open(cx, POPULATED);
        wait_until(cx, |cx| shell.read_with(cx, |s, _| s.page() == AppPage::Overview));
        cx.simulate_keystrokes("down enter");
        wait_until(cx, |cx| store.read_with(cx, |store, _| store.sessions().tabs.len() == 1));
        wait_until(cx, |cx| shell.read_with(cx, |s, _| s.page() == AppPage::Terminal));
        draw(cx);
        cx.simulate_keystrokes(if cfg!(target_os = "macos") { "cmd-w" } else { "ctrl-shift-w" });
        wait_until(cx, |cx| store.read_with(cx, |store, _| store.sessions().tabs.is_empty()));
        wait_until(cx, |cx| shell.read_with(cx, |s, _| s.page() == AppPage::Overview));
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn title_menu_dispatches_zoom(cx: &mut TestAppContext) {
        let (store, _, cx) = open(cx, POPULATED);
        use gpui_kit::test::TestWindowExt as _;
        for id in [gpui_kit::ElementId::from("title-menu"), ("menu-item", 5usize).into()] {
            let bounds = cx.update(|w, _| w.find(id).bounds());
            cx.simulate_click(bounds.center(), Modifiers::none());
            draw(cx);
        }
        wait_until(cx, |cx| store.read_with(cx, |store, _| store.settings().ui_scale == 110));
        draw(cx);
        cx.update(|w, _| assert!(w.try_find(("menu-item", 5usize)).is_none()));
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn zoom_failure_is_visible(cx: &mut TestAppContext) {
        let (store, _, cx) = open(cx, POPULATED);
        use rokan_app::backend::mock::method::SAVE_SETTINGS;
        let core = store.read_with(cx, |s, _| s.core().clone());
        let before = core.mock_calls(SAVE_SETTINGS.into());
        core.mock_fail_next(SAVE_SETTINGS.into());
        cx.dispatch_action(crate::shortcuts::ZoomIn);
        crate::bridge::poll_until(|| {
            draw(cx);
            cx.debug_bounds("zoom-error").is_some()
        });
        assert_eq!(core.mock_calls(SAVE_SETTINGS.into()), before + 1);
        assert_eq!(core.settings().state().ui_scale, 110);
        shutdown(&store, cx)
    }
    #[gpui_kit::test]
    fn zoom_scales_metrics(cx: &mut TestAppContext) {
        let (store, _shell, cx) = open(cx, POPULATED);
        let row_height = store.read_with(cx, |store, _| store.theme().metrics.h32);
        cx.simulate_keystrokes(if cfg!(target_os = "macos") { "cmd-=" } else { "ctrl-=" });
        wait_until(cx, |cx| store.read_with(cx, |store, _| store.settings().ui_scale == 110));
        assert!(store.read_with(cx, |store, _| store.theme().metrics.h32) > row_height);
        cx.simulate_keystrokes(if cfg!(target_os = "macos") { "cmd-0" } else { "ctrl-0" });
        wait_until(cx, |cx| store.read_with(cx, |store, _| store.settings().ui_scale == 100));
        assert_eq!(store.read_with(cx, |store, _| store.theme().metrics.h32), row_height);
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn shell_drops_view_with_session(cx: &mut TestAppContext) {
        let (store, shell, cx) = open(cx, POPULATED);
        let session = store.read_with(cx, |store, _| store.core().sessions().open_local());
        wait_until(cx, |cx| shell.read_with(cx, |shell, _| shell.terminal().is_some()));
        assert_eq!(
            shell.read_with(cx, |shell, cx| shell.terminal().unwrap().read(cx).session().to_owned()),
            session
        );
        let tab = store.read_with(cx, |store, _| store.sessions().active.clone().unwrap());
        store.read_with(cx, |store, _| store.core().sessions().close_tab(tab));
        wait_until(cx, |cx| shell.read_with(cx, |shell, _| shell.terminal().is_none()));
        wait_until(cx, |cx| shell.read_with(cx, |s, _| s.page() == AppPage::Overview));
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn root_follows_boot_screen(cx: &mut TestAppContext) {
        for (scenario, selector) in [
            (MockScenario::FirstRun, "welcome"),
            (MockScenario::Locked, "locked"),
            (MockScenario::KeyStoreUnavailable, "problem"),
            (POPULATED, "shell-body"),
        ] {
            let (store, _, window) = open(cx, scenario);
            assert!(window.debug_bounds(selector).is_some(), "{selector}");
            shutdown(&store, window);
        }
    }
    #[gpui_kit::test]
    fn welcome_finishes(cx: &mut TestAppContext) {
        let (store, _, cx) = open(cx, MockScenario::FirstRun);
        let pt = cx.debug_bounds("welcome-continue").unwrap().center();
        cx.simulate_click(pt, Modifiers::none());
        wait_until(cx, |cx| store.read_with(cx, |s, _| s.boot().screen == BootScreen::Shell));
        shutdown(&store, cx);
    }
    #[gpui_kit::test]
    fn top_bar_navigates_and_counts(cx: &mut TestAppContext) {
        use gpui_kit::test::TestWindowExt as _;
        let (store, _, cx) = open(cx, POPULATED);
        let pt = cx.update(|w, _| w.find(("nav", 1usize)).bounds().center());
        cx.simulate_click(pt, Modifiers::none());
        wait_until(cx, |cx| store.read_with(cx, |s, _| s.boot().page == AppPage::Terminal));
        for _ in 0..2 {
            cx.dispatch_action(NewLocalTerminal);
        }
        wait_until(cx, |cx| store.read_with(cx, |s, _| s.sessions().tabs.len() == 2));
        draw(cx);
        assert!(cx.debug_bounds("nav-badge").is_some());
        shutdown(&store, cx);
    }
    pub(crate) fn ink(area: gpui_kit::Bounds<gpui_kit::Pixels>, cx: &mut VisualTestContext) -> f32 {
        cx.update(|w, _| {
            let area = area.scale(w.scale_factor());
            let quads = w.painted_scene().quads.iter().filter(|q| area.contains(&q.bounds.center()));
            quads.map(|q| q.background.as_solid().map_or(0., |c| c.a) + q.border_color.a).sum()
        })
    }
    pub(crate) fn assert_fades_in(area: gpui_kit::Bounds<gpui_kit::Pixels>, rest: gpui_kit::Bounds<gpui_kit::Pixels>, cx: &mut VisualTestContext) {
        draw(cx);
        let mut seen = vec![ink(area, cx)];
        let still = ink(rest, cx);
        for _ in 0..20 {
            assert_eq!(ink(rest, cx), still, "the rest fades too");
            cx.executor().advance_clock(Duration::from_millis(16));
            cx.update(|w, cx| w.simulate_next_frame(cx));
            draw(cx);
            seen.push(ink(area, cx));
        }
        let full = *seen.last().unwrap();
        assert!(still > 0. && full > 0. && seen.is_sorted() && seen[0] < full, "{seen:?}, the rest {still}");
        assert!((5..=14).contains(&seen.iter().filter(|a| **a < full).count()), "{seen:?}");
    }
    #[gpui_kit::test]
    fn a_page_comes_in_beside_its_sidebar(cx: &mut TestAppContext) {
        use gpui_kit::{Bounds, point};
        let (store, shell, cx) = open(cx, MockScenario::Showcase);
        cx.update(|w, _| w.activate_window());
        store.read_with(cx, |s, _| s.core().sessions().open_local());
        wait_until(cx, |cx| shell.read_with(cx, |s, _| s.terminal.is_some()));
        for (page, rise) in [
            (AppPage::Transfers, 4.),
            (AppPage::Overview, 4.),
            (AppPage::Terminal, 0.),
            (AppPage::Forwards, 4.),
        ] {
            crate::shot::finish_frames(cx);
            shell.update_in(cx, |s, w, cx| s.show(Some(page), w, cx));
            draw(cx);
            let first = cx.debug_bounds("dock-center").unwrap();
            let sidebar = Bounds::from_corners(point(px(0.), px(44.)), point(first.left(), px(870.)));
            assert_fades_in(first, sidebar, cx);
            let center = cx.debug_bounds("dock-center").unwrap();
            assert_eq!((first.top() - center.top(), first.size), (px(rise), center.size), "{page:?}");
            assert_static(cx);
        }
        store.read_with(cx, |s, _| s.entered.set(false));
        shell.update_in(cx, |s, w, cx| s.show(Some(AppPage::Transfers), w, cx));
        draw(cx);
        let center = cx.debug_bounds("dock-center").unwrap();
        let first = ink(center, cx);
        crate::shot::finish_frames(cx);
        assert_eq!(ink(center, cx), first, "the first page is there at once");
        shell.update_in(cx, |s, w, cx| s.show(Some(AppPage::Settings), w, cx));
        let sidebar = Bounds::from_corners(
            point(px(0.), px(44.)),
            point(px(store.read_with(cx, |s, _| s.theme().metrics.sidebar_width)), px(870.)),
        );
        assert_fades_in(Bounds::from_corners(sidebar.top_right(), point(px(1440.), px(870.))), sidebar, cx);
        shutdown(&store, cx);
    }
    pub(crate) fn assert_static(cx: &mut VisualTestContext) {
        cx.executor().advance_clock(Duration::from_secs(2));
        draw(cx);
        cx.update(|w, cx| {
            w.simulate_next_frame(cx);
        });
        cx.executor().advance_clock(Duration::from_secs(2));
        cx.run_until_parked();
        cx.update(|w, cx| {
            let page = crate::sheet::root(w, cx).map(|shell| shell.read(cx).page());
            assert_eq!(w.simulate_next_frame(cx), 0, "Unexpected frame callbacks on {page:?}");
        });
    }
    #[gpui_kit::test]
    fn title_menu_lists_mac_commands(cx: &mut TestAppContext) {
        use rokan_app::shortcuts::{ShortcutAction as A, shortcut_label_id};
        for scenario in [POPULATED, MockScenario::Locked] {
            let (store, _, window) = open(cx, scenario);
            assert_eq!(window.debug_bounds("title-menu").is_none(), scenario == MockScenario::Locked);
            store.read_with(window, |s, _| {
                let items = menu(s);
                let view = &items[2..items.len() - 1];
                let list = s.core().settings().listed_shortcuts(
                    s.shortcuts().iter().map(|v| v.action).filter(|a| !matches!(a, A::Settings | A::Lock)).collect(),
                    true,
                );
                assert_eq!(view.len(), list.len());
                for (item, entry) in view.iter().zip(list) {
                    assert_eq!(item.label.as_ref(), t(&shortcut_label_id(entry.action)));
                    assert_eq!(item.disabled, scenario == MockScenario::Locked);
                }
                assert_eq!(items[1].disabled, !s.boot().lock.password);
            });
            shutdown(&store, window);
        }
    }
    #[gpui_kit::test]
    fn status_bar_counts(cx: &mut TestAppContext) {
        let (store, _, cx) = open(cx, POPULATED);
        let core = store.read_with(cx, |s, _| s.core().clone());
        let id = core.hosts().rows(0, 1).rows[0].id.clone();
        core.sessions().open_local();
        core.sessions().connect(id.clone());
        core.sessions().connect(id);
        wait_until(cx, |cx| store.read_with(cx, |s, _| StatusBar::counts(s) == (1, 3)));
        shutdown(&store, cx);
    }

    const NEW_PAGES: [AppPage; 7] = [
        AppPage::Transfers,
        AppPage::Containers,
        AppPage::Manage,
        AppPage::Forwards,
        AppPage::Ai,
        AppPage::Costs,
        AppPage::Plugins,
    ];
    #[gpui_kit::test]
    fn pages_route_and_refocus(cx: &mut TestAppContext) {
        let (store, shell, cx) = open(cx, POPULATED);
        for page in NEW_PAGES {
            store.read_with(cx, |s, _| s.core().navigate(page));
            wait_until(cx, |cx| shell.read_with(cx, |s, _| s.page == page));
            draw(cx);
            cx.update(|w, cx| assert!(shell.read(cx).dock().unwrap().read(cx).center_focus.is_focused(w)));
            assert!(cx.debug_bounds("dock-center").is_some());
        }
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn showing_the_window_again_keeps_focus_in_an_open_sheet(cx: &mut TestAppContext) {
        let (store, shell, cx) = open(cx, POPULATED);
        cx.update(|w, _| w.activate_window());
        cx.dispatch_action(NewLocalTerminal);
        wait_until(cx, |cx| shell.read_with(cx, |s, _| s.page == AppPage::Terminal && s.terminal.is_some()));
        draw(cx);
        let core = store.read_with(cx, |s, _| s.core().clone());
        let session = store.read_with(cx, |s, _| s.sessions().sessions[0].id.clone());
        let term = core.sessions().terminal(&session).unwrap();
        cx.dispatch_action(crate::shortcuts::OpenEditor::default());
        crate::bridge::poll_until(|| {
            draw(cx);
            shell.read_with(cx, |s, _| s.sheet.is_some())
        });
        crate::shot::finish_frames(cx);
        let field = cx.update(|w, cx| w.focused(cx)).unwrap();
        let typed = term.typed();
        for visibility in [gpui_kit::WindowVisibility::Hidden, gpui_kit::WindowVisibility::Visible] {
            cx.simulate_visibility_change(visibility);
            draw(cx);
        }
        assert_eq!(cx.update(|w, cx| w.focused(cx)), Some(field), "the sheet's field keeps focus");
        cx.simulate_keystrokes("x");
        draw(cx);
        assert_eq!(term.typed(), typed, "the terminal behind the sheet received input");
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn static_pages_request_no_frames(cx: &mut TestAppContext) {
        let (store, shell, cx) = open(cx, POPULATED);
        assert_static(cx);
        for page in NEW_PAGES {
            shell.update_in(cx, |s, w, cx| s.show(Some(page), w, cx));
            wait_until(cx, |cx| {
                store.read_with(cx, |s, cx| {
                    s.boot().page == page && (page != AppPage::Containers || s.features.containers.read(cx).snapshot.details.is_some())
                })
            });
            draw(cx);
            assert_static(cx);
        }
        shutdown(&store, cx);
    }

    pub(crate) fn live(cx: &mut TestAppContext) -> (Entity<Store>, Entity<Shell>, &mut VisualTestContext) {
        let (store, shell, cx) = open(cx, MockScenario::Overview);
        let core = store.read_with(cx, |s, _| s.core().clone());
        assert!(futures::executor::block_on(core.mock_overview()));
        draw(cx);
        shell.update_in(cx, |s, w, cx| s.show(Some(AppPage::Overview), w, cx));
        draw(cx);
        (store, shell, cx)
    }

    #[gpui_kit::test]
    fn every_page_builds_an_accessibility_tree(cx: &mut TestAppContext) {
        let (store, shell, cx) = open(cx, MockScenario::Showcase);
        cx.simulate_accessibility_activation();
        for page in [
            AppPage::Overview,
            AppPage::Terminal,
            AppPage::Transfers,
            AppPage::Containers,
            AppPage::Manage,
            AppPage::Forwards,
            AppPage::Ai,
            AppPage::Costs,
            AppPage::Plugins,
            AppPage::Settings,
        ] {
            shell.update_in(cx, |s, w, cx| s.show(Some(page), w, cx));
            crate::shot::finish_frames(cx);
        }
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn nav_lists_six_pages_and_overflows(cx: &mut TestAppContext) {
        use gpui_kit::test::TestWindowExt as _;
        let (store, shell, cx) = live(cx);
        for (i, page) in [
            AppPage::Overview,
            AppPage::Terminal,
            AppPage::Containers,
            AppPage::Manage,
            AppPage::Forwards,
            AppPage::Costs,
        ]
        .into_iter()
        .enumerate()
        {
            let pt = cx.update(|w, _| {
                if page == AppPage::Manage {
                    w.find("nav-manage").bounds().center()
                } else {
                    w.find(("nav", i)).bounds().center()
                }
            });
            cx.simulate_click(pt, Modifiers::none());
            draw(cx);
            assert_eq!(shell.read_with(cx, |s, _| s.page), page);
        }
        assert!(cx.debug_bounds("nav-badge-4").is_some() && cx.debug_bounds("nav-badge-5").is_some());
        assert!(cx.update(|w, _| w.try_find(("nav", 6usize)).is_none()));
        cx.update(|w, _| w.activate_window());
        cx.simulate_resize(size(px(800.), px(640.)));
        crate::shot::finish_frames(cx);
        let more = cx.debug_bounds("nav-more-selected").unwrap();
        cx.update(|w, cx| {
            let icons = ["nav-more", "nav-transfers", "nav-ai", "nav-plugins", "notifications", "nav-settings"].map(|id| w.find(id).bounds());
            assert!(icons.windows(2).all(|pair| pair[0].right() <= pair[1].left()), "{icons:?}");
            let captions = crate::titlebar::captions_width(crate::titlebar::captions(w, cx).right);
            assert!(icons[5].right() <= w.viewport_size().width - px(captions), "{icons:?}");
        });
        shell.update_in(cx, |s, w, cx| s.show(Some(AppPage::Ai), w, cx));
        crate::shot::finish_frames(cx);
        assert!(cx.debug_bounds("nav-more-selected").is_none() && cx.debug_bounds("selection-slide").is_none());
        shell.update_in(cx, |s, w, cx| s.show(Some(AppPage::Costs), w, cx));
        crate::shot::finish_frames(cx);
        assert_eq!(cx.debug_bounds("nav-more-selected"), Some(more));
        shell.update_in(cx, |s, w, cx| s.show(Some(AppPage::Overview), w, cx));
        draw(cx);
        assert_eq!(cx.debug_bounds("selection-slide"), Some(more));
        cx.simulate_accessibility_activation();
        click(cx, "nav-more");
        crate::shot::finish_frames(cx);
        let todo = store.read_with(cx, |s, cx| s.features.costs.read(cx).snapshot.todo);
        let count = rokan_app::i18n::label_count("ui-costs-todo-count".into(), todo);
        let name = format!("{} {count}", rokan_app::i18n::t("ui-nav-costs"));
        cx.update(|w, _| crate::ui::aria(w, &name));
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn a_page_change_closes_the_popovers_of_the_top_bar(cx: &mut TestAppContext) {
        use gpui_kit::test::TestWindowExt as _;
        let (store, shell, cx) = live(cx);
        for (icon, popover) in [("nav-transfers", "transfers-popover"), ("notifications", "bell-activity")] {
            for page in [AppPage::Settings, AppPage::Overview] {
                cx.update(|w, cx| w.click(icon, cx));
                crate::shot::finish_frames(cx);
                assert!(cx.debug_bounds(popover).is_some());
                shell.update_in(cx, |s, w, cx| s.show(Some(page), w, cx));
                crate::shot::finish_frames(cx);
                assert!(cx.debug_bounds(popover).is_none(), "{icon} {page:?}");
                assert!(cx.update(|w, cx| w.focused(cx).is_some_and(|f| f.is_rendered(w))));
            }
        }
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn the_ai_icon_opens_its_page_and_is_selected_there(cx: &mut TestAppContext) {
        use gpui_kit::test::TestWindowExt as _;
        let (store, shell, cx) = live(cx);
        cx.simulate_accessibility_activation();
        let selected = |cx: &mut VisualTestContext| {
            draw(cx);
            cx.update(|w, _| {
                ["ui-nav-transfers", "ui-nav-ai", "ui-nav-settings"].map(|name| crate::ui::aria(w, &rokan_app::i18n::t(name))["selected"].as_bool())
            })
        };
        assert_eq!(selected(cx), [Some(false); 3]);
        cx.update(|w, cx| w.click("nav-ai", cx));
        wait_until(cx, |cx| shell.read_with(cx, |s, _| s.page == AppPage::Ai));
        assert_eq!(selected(cx), [Some(false), Some(true), Some(false)]);
        shell.update_in(cx, |s, w, cx| s.show(Some(AppPage::Settings), w, cx));
        assert_eq!(selected(cx), [Some(false), Some(false), Some(true)]);
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn notifications_keep_their_name_and_report_unread_and_open(cx: &mut TestAppContext) {
        use gpui_kit::test::TestWindowExt as _;
        let (store, shell, cx) = live(cx);
        shell.update_in(cx, |s, w, cx| s.show(Some(AppPage::Transfers), w, cx));
        let core = store.read_with(cx, |s, _| s.core().clone());
        core.mock_fail_next("open_ssh_terminal".into());
        core.sessions().connect(core.hosts().rows(0, 1).rows[0].id.clone());
        wait_until(cx, |cx| store.read_with(cx, |s, _| s.activity().unread_alerts > 0));
        cx.simulate_accessibility_activation();
        draw(cx);
        let unread = store.read_with(cx, |s, _| s.activity().unread_alerts);
        let name = rokan_app::i18n::t("ui-notifications");
        let value = rokan_app::i18n::label_count("ui-notifications-unread".into(), unread);
        cx.update(|w, _| {
            let node = crate::ui::aria(w, &name);
            assert_eq!(node["value"].as_str(), Some(value.as_str()));
            assert_eq!(node["expanded"].as_bool(), Some(false));
        });
        cx.update(|w, cx| w.click("notifications", cx));
        draw(cx);
        cx.update(|w, _| assert_eq!(crate::ui::aria(w, &name)["expanded"].as_bool(), Some(true)));
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn status_items_match_mac(cx: &mut TestAppContext) {
        let (store, shell, cx) = live(cx);
        for id in ["status-forwards", "status-transfers"] {
            assert!(cx.debug_bounds(id).is_some())
        }
        assert!(cx.debug_bounds("ai-status").is_none());
        shell.update_in(cx, |s, w, cx| s.show(Some(AppPage::Ai), w, cx));
        draw(cx);
        assert!(cx.debug_bounds("ai-status").is_some());
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn quit_cancel_plays_the_exit(cx: &mut TestAppContext) {
        use gpui_kit::test::TestWindowExt as _;
        let (store, shell, cx) = live(cx);
        cx.dispatch_action(Quit);
        draw(cx);
        ui::assert_exit_plays(
            cx,
            |cx| shell.read_with(cx, |s, _| s.quit.is_some()),
            |cx| cx.update(|w, cx| w.click("dialog-cancel", cx)),
        );
        assert!(!cx.windows().is_empty());
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn a_dialog_opens_without_a_focus_ring_and_gives_it_back(cx: &mut TestAppContext) {
        use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
        let (store, _, cx) = live(cx);
        cx.update(|w, _| w.activate_window());
        let page = |cx: &mut VisualTestContext| {
            crate::shot::finish_frames(cx);
            cx.update(|w, cx| {
                let focused = w.elements().into_iter().rev().find(|e| e.try_focused() == Ok(Some(true)));
                focused.is_some_and(|e| ui::ringed(w, e.bounds(), store.read(cx).theme()))
            })
        };
        let buttons = |cx: &mut VisualTestContext| {
            crate::shot::finish_frames(cx);
            cx.update(|w, cx| ["dialog-cancel", "dialog-confirm"].map(|b| ui::ringed(w, w.find(b).bounds(), store.read(cx).theme())))
        };
        cx.simulate_keystrokes("tab tab");
        assert!(page(cx));
        cx.dispatch_action(Quit);
        assert_eq!(buttons(cx), [false, false], "a dialog that just opened");
        assert!(!page(cx), "the page behind it");
        cx.simulate_keystrokes("tab");
        assert_eq!(buttons(cx), [true, false]);
        cx.simulate_keystrokes("shift-tab");
        assert_eq!(buttons(cx), [false, true], "the default button once the keyboard is back on it");
        cx.simulate_keystrokes("escape");
        assert!(page(cx), "the control that had it before");
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn quit_asks_with_running_transfers(cx: &mut TestAppContext) {
        use gpui_kit::test::TestWindowExt as _;
        let (store, shell, cx) = live(cx);
        cx.update(|w, cx| crate::sheet::present(cx.new(|_| gpui_kit::Empty).into(), w, cx));
        draw(cx);
        for button in ["dialog-cancel", "dialog-confirm"] {
            cx.dispatch_action(Quit);
            draw(cx);
            let pt = cx.update(|w, _| w.find(button).bounds().center());
            cx.simulate_click(pt, Modifiers::none());
            cx.run_until_parked();
            assert_eq!(cx.windows().is_empty(), button == "dialog-confirm");
            assert_eq!(shell.read_with(cx, |s, _| s.sheet.is_none()), button == "dialog-confirm");
        }
        shutdown(&store, cx);
    }

    pub(crate) fn click(cx: &mut VisualTestContext, id: impl Into<gpui_kit::ElementId>) {
        use gpui_kit::test::TestWindowExt as _;
        draw(cx);
        let point = cx.update(|w, _| w.find(id.into()).bounds().center());
        cx.simulate_click(point, Modifiers::none());
        draw(cx);
    }

    pub(crate) fn exists(id: impl Into<gpui_kit::ElementId>, cx: &mut VisualTestContext) -> bool {
        use gpui_kit::test::TestWindowExt as _;
        let id = id.into();
        cx.update(|w, _| w.try_find(id).is_some())
    }

    pub(crate) fn appears(cx: &mut VisualTestContext, shown: impl Fn(&mut VisualTestContext) -> bool) {
        crate::bridge::poll_until(|| {
            draw(cx);
            shown(cx)
        })
    }

    #[gpui_kit::test]
    fn entry_actions_dispatch(cx: &mut TestAppContext) {
        use gpui_kit::test::TestWindowExt as _;
        let (store, shell, cx) = live(cx);
        let (actions, core) = store.read_with(cx, |s, _| (s.overview.clone(), s.core().clone()));
        let id = store.read_with(cx, |s, _| {
            s.sessions()
                .sessions
                .iter()
                .find_map(|r| match &r.target {
                    rokan_app::sessions::SessionTarget::Ssh { connection, .. } => Some(connection.clone()),
                    _ => None,
                })
                .unwrap()
        });
        core.hosts().select_host(Some(id.clone()));
        wait_until(cx, |cx| store.read_with(cx, |s, _| s.hosts().selected.as_ref().is_some_and(|r| r.id == id)));
        let close_editor = |cx: &mut VisualTestContext, editing: bool, address: Option<&str>| {
            wait_until(cx, |cx| shell.read_with(cx, |s, _| s.sheet.is_some()));
            draw(cx);
            assert!(cx.debug_bounds("sheet-scrim").is_some());
            let state = core.editor().state();
            assert!(state.open);
            assert_eq!(state.id.as_ref(), editing.then_some(&id));
            if let Some(host) = address {
                assert_eq!(state.host, host)
            }
            click(cx, "editor-cancel");
            if core.editor().state().open {
                click(cx, "dialog-confirm")
            }
            draw(cx);
            assert!(!core.editor().state().open);
        };
        for key in ["ui-host-action-edit", "ui-host-action-duplicate"] {
            actions.update(cx, |a, cx| a.menu(vec![id.clone()], gpui_kit::point(px(200.), px(100.)), cx));
            click(cx, key);
            close_editor(cx, key == "ui-host-action-edit", None);
        }
        let close_forward = |cx: &mut VisualTestContext, connection: &str| {
            assert_eq!(shell.read_with(cx, |s, _| s.page()), AppPage::Forwards);
            assert_eq!(core.forwards().presentation().editing.unwrap().input.connection, connection);
            cx.simulate_keystrokes("escape");
            draw(cx);
            assert!(core.forwards().presentation().editing.is_none());
            shell.update_in(cx, |s, w, cx| s.show(Some(AppPage::Overview), w, cx));
            draw(cx);
        };
        click(cx, "host-detail-files");
        assert_eq!(shell.read_with(cx, |s, _| s.page()), AppPage::Terminal);
        shell.update_in(cx, |s, w, cx| s.show(Some(AppPage::Overview), w, cx));

        click(cx, "host-detail-forward");
        close_forward(cx, &id);
        click(cx, "detail-more");
        click(cx, "host-detail-bench");
        assert!(shell.read_with(cx, |s, _| s.page() == AppPage::Terminal && s.sheet.is_some()));
        #[allow(clippy::disallowed_methods)]
        cx.update(crate::sheet::dismiss);
        click(cx, "sidebar-host-new");
        close_editor(cx, false, Some(""));
        shell.update_in(cx, |s, w, cx| s.show(Some(AppPage::Overview), w, cx));
        for key in ["search-create", "search-forward"] {
            cx.dispatch_action(GlobalSearch);
            draw(cx);
            let pt = cx.debug_bounds(key).unwrap().center();
            cx.simulate_click(pt, Modifiers::none());
            draw(cx);
            if key == "search-create" {
                close_editor(cx, false, Some(""))
            }
        }
        close_forward(cx, "");
        cx.dispatch_action(GlobalSearch);
        draw(cx);
        cx.update(|w, cx| w.input("newhost.invalid", cx));
        cx.simulate_keystrokes("enter");
        draw(cx);
        close_editor(cx, false, Some("newhost.invalid"));
        cx.dispatch_action(GlobalSearch);
        draw(cx);
        cx.update(|w, cx| w.input("web", cx));
        cx.simulate_keystrokes(if cfg!(target_os = "macos") { "cmd-n" } else { "ctrl-shift-n" });
        draw(cx);
        close_editor(cx, false, Some("web"));
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn sheet_replaced_by_another_view_restores_the_first_trigger(cx: &mut TestAppContext) {
        use crate::shot::{ShotPage, finish_frames, prepare, wait_ready};
        use gpui_kit::test::TestWindowExt;
        struct Confirm(Entity<Store>, ui::SheetLife);
        impl Render for Confirm {
            fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                let close = cx.listener(|s, _: &bool, _, cx| {
                    s.1.close(cx);
                });
                ui::confirm_dialog("Confirm", "", "OK", false)
                    .life(self.1)
                    .build(self.0.read(cx).theme(), close)
            }
        }
        let (store, shell, cx) = open(cx, MockScenario::Showcase);
        cx.update(|w, cx| prepare(ShotPage::SettingsSecurity, shell.clone(), w, cx));
        wait_ready(cx);
        cx.update(|w, cx| w.click("security-password-set", cx));
        finish_frames(cx);
        cx.simulate_keystrokes("escape");
        finish_frames(cx);
        let trigger = |cx: &mut VisualTestContext| {
            cx.update(|w, _| w.refresh());
            draw(cx);
            cx.update(|w, _| w.find("security-password-set").focused())
        };
        assert_eq!(trigger(cx), Some(true));
        cx.update(|w, cx| assert!(crate::sheet::present(cx.new(|_| Confirm(store.clone(), Default::default())).into(), w, cx)));
        finish_frames(cx);
        assert_eq!(trigger(cx), Some(false));
        let next = cx.update(|_, cx| cx.new(|_| Confirm(store.clone(), Default::default())));
        shell.update(cx, |s, cx| {
            s.sheet = Some(next.into());
            cx.notify()
        });
        finish_frames(cx);
        cx.update(|w, cx| w.click("dialog-cancel", cx));
        finish_frames(cx);
        assert!(shell.read_with(cx, |s, _| s.sheet.is_none()));
        assert_eq!(trigger(cx), Some(true));
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn a_question_of_a_page_keeps_shortcuts_from_what_is_behind_it(cx: &mut TestAppContext) {
        use gpui_kit::test::TestWindowExt;
        let (store, shell, cx) = open(cx, POPULATED);
        let row = cx.debug_bounds("host-row-0").unwrap().center();
        cx.simulate_click(row, Modifiers::none());
        cx.simulate_keystrokes("delete");
        draw(cx);
        assert!(cx.update(|w, _| w.try_find("dialog-confirm").is_some()));
        cx.dispatch_action(Settings);
        draw(cx);
        assert!(shell.read_with(cx, |s, _| s.page == AppPage::Overview));
        cx.simulate_keystrokes("escape");
        crate::shot::finish_frames(cx);
        cx.dispatch_action(Settings);
        draw(cx);
        assert!(shell.read_with(cx, |s, _| s.page == AppPage::Settings));
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn a_question_is_answered_once_and_no_when_it_goes_without_an_answer(cx: &mut TestAppContext) {
        let (store, shell, cx) = open(cx, MockScenario::Showcase);
        let core = store.read_with(cx, |s, _| s.core().clone());
        futures::executor::block_on(core.set_password(None, "temporary-password".into())).unwrap();
        type End = fn(&Arc<rokan_app::app::App>, &mut VisualTestContext);
        let ends: [(&str, End, bool); 6] = [
            ("the button", |_, cx| click(cx, "dialog-confirm"), true),
            ("escape", |_, cx| cx.simulate_keystrokes("escape"), false),
            ("the window hides", |_, cx| cx.update(hide), false),
            ("its page goes", |core, _| core.navigate(AppPage::Settings), false),
            (
                "the importer is up",
                |_, cx| cx.update(|w, cx| crate::import::open(&crate::shortcuts::OpenImporter { kind: None }, w, cx)),
                false,
            ),
            ("a lock", |core, _| futures::executor::block_on(core.lock()), false),
        ];
        for (name, end, expected) in ends {
            core.navigate(AppPage::Overview);
            wait_until(cx, |cx| shell.read_with(cx, |s, _| s.page == AppPage::Overview));
            let answers = std::rc::Rc::new(std::cell::RefCell::new(vec![]));
            let refused = name == "the importer is up";
            if refused {
                end(&core, cx)
            }
            let below = cx.update(|w, cx| {
                let below = cx.new(|_| gpui_kit::Empty);
                assert_eq!(crate::sheet::present(below.clone().into(), w, cx), !refused, "{name}");
                let answers = answers.clone();
                crate::sheet::ask(
                    |_| ui::confirm_dialog("Question", "", "OK", false),
                    |s| s.boot().page == AppPage::Overview,
                    move |yes, _, _| answers.borrow_mut().push(yes),
                    w,
                    cx,
                );
                below.entity_id()
            });
            if !refused {
                crate::shot::finish_frames(cx);
                assert!(answers.borrow().is_empty() && shell.read_with(cx, |s, _| s.underlays.len() == 1), "{name}");
                end(&core, cx)
            }
            wait_until(cx, |_| !answers.borrow().is_empty());
            crate::shot::finish_frames(cx);
            assert_eq!(*answers.borrow(), [expected], "{name}");
            assert!(shell.read_with(cx, |s, _| s.underlays.is_empty()), "{name}");
            cx.update(|w, cx| {
                crate::sheet::close(below, w, cx);
                shell.update(cx, |s, _| s.importer = None)
            });
        }
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    #[allow(clippy::disallowed_methods)]
    fn a_sheet_opens_over_a_leaving_question_and_takes_over_its_trigger(cx: &mut TestAppContext) {
        use gpui_kit::test::TestWindowExt;
        let (store, shell, cx) = open(cx, POPULATED);
        let row = cx.debug_bounds("host-row-0").unwrap().center();
        cx.simulate_click(row, Modifiers::none());
        draw(cx);
        cx.update(|w, _| w.activate_window());
        let list = cx.update(|w, cx| w.focused(cx)).unwrap();
        let question = || ui::confirm_dialog("Question", "", "OK", false);
        for motion in [base::ReduceMotionPreference::Allow, base::ReduceMotionPreference::Reduce] {
            cx.update(|w, cx| {
                base::set_reduce_motion_preference(motion, cx);
                let next = move |_, w: &mut Window, cx: &mut gpui_kit::App| crate::sheet::ask(move |_| question(), |_| true, |_, _, _| {}, w, cx);
                crate::sheet::ask(move |_| question(), |_| true, next, w, cx)
            });
            crate::shot::finish_frames(cx);
            cx.update(|w, cx| w.click("dialog-confirm", cx));
            assert!(shell.read_with(cx, |s, _| s.sheet.is_some()), "{motion:?}");
            crate::shot::finish_frames(cx);
            cx.update(|w, cx| w.click("dialog-cancel", cx));
            crate::shot::finish_frames(cx);
            assert_eq!(cx.update(|w, cx| w.focused(cx)), Some(list.clone()), "{motion:?}");
        }
        cx.update(|w, cx| {
            base::set_reduce_motion_preference(base::ReduceMotionPreference::Allow, cx);
            crate::sheet::ask(move |_| question(), |_| true, |_, _, _| {}, w, cx)
        });
        crate::shot::finish_frames(cx);
        cx.update(|w, cx| w.click("dialog-cancel", cx));
        assert!(shell.read_with(cx, |s, _| s.leaving.len() == 1));
        assert!(cx.update(|w, cx| crate::sheet::present(cx.new(|_| gpui_kit::Empty).into(), w, cx)));
        cx.update(|w, cx| crate::sheet::close_now(shell.read(cx).leaving[0], w, cx));
        assert!(shell.read_with(cx, |s, _| s.sheet.is_none() && s.leaving.is_empty()));
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn the_page_takes_focus_when_the_control_that_opened_the_dialog_is_gone(cx: &mut TestAppContext) {
        use gpui_kit::WindowVisibility::{Hidden, Visible};
        let (store, page, core, cx) = crate::terminal::page::tests::fixture(cx);
        let id = core.sessions().open_local();
        crate::terminal::page::tests::ready(&page, &id, cx);
        for minimise in [true, false] {
            cx.update(|w, cx| crate::sheet::ask(|_| ui::confirm_dialog("Question", "", "OK", false), |_| true, |_, _, _| {}, w, cx));
            crate::shot::finish_frames(cx);
            if minimise {
                cx.simulate_visibility_change(Hidden);
                cx.simulate_visibility_change(Visible)
            } else {
                core.navigate(AppPage::Overview);
                wait_until(cx, |cx| store.read_with(cx, |s, _| s.boot().page == AppPage::Overview))
            }
            crate::shot::finish_frames(cx);
            click(cx, "dialog-cancel");
            crate::shot::finish_frames(cx);
            cx.update(|w, cx| {
                let focused = w.focused(cx).filter(|f| f.is_rendered(w));
                assert!(focused.is_some(), "{minimise}");
                if minimise {
                    assert_eq!(focused, page.read(cx).view.as_ref().map(|v| v.focus_handle(cx)))
                }
            });
        }
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn sheet_stack_push_close_and_lock(cx: &mut TestAppContext) {
        let (store, shell, cx) = open(cx, MockScenario::Showcase);
        let core = store.read_with(cx, |s, _| s.core().clone());
        futures::executor::block_on(core.set_password(None, "temporary-password".into())).unwrap();
        let weak = cx.update(|w, cx| {
            let view = cx.new(|_| gpui_kit::Empty);
            let weak = view.downgrade();
            let id = view.entity_id();
            assert!(crate::sheet::present(view.clone().into(), w, cx));
            assert!(!crate::sheet::present(cx.new(|_| gpui_kit::Empty).into(), w, cx));
            for _ in 0..2 {
                crate::sheet::push(cx.new(|_| gpui_kit::Empty).into(), w, cx);
            }
            assert_eq!(shell.read(cx).underlays.len(), 2);
            crate::sheet::close(id, w, cx);
            assert!(shell.read(cx).sheet.is_none() && shell.read(cx).underlays.is_empty());
            crate::sheet::push(view.into(), w, cx);
            struct Popup(Entity<Store>, ui::SheetLife);
            impl Render for Popup {
                fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                    let close = cx.listener(|s, _: &bool, _, cx| {
                        s.1.close(cx);
                    });
                    ui::form_popup("Confirm".into(), div(), std::rc::Rc::new(close), self.0.read(cx).theme()).life(self.1)
                }
            }
            crate::sheet::push(cx.new(|_| Popup(store.clone(), Default::default())).into(), w, cx);
            weak
        });
        draw(cx);
        use gpui_kit::test::TestWindowExt as _;
        cx.update(|w, cx| w.press("escape", cx));
        draw(cx);
        assert!(shell.read_with(cx, |s, _| s.sheet.is_some() && s.underlays.is_empty()));
        assert!(weak.upgrade().is_some());
        futures::executor::block_on(core.lock());
        wait_until(cx, |cx| shell.read_with(cx, |s, _| s.screen == BootScreen::Locked && s.sheet.is_none()));
        draw(cx);
        assert!(weak.upgrade().is_none());
        shutdown(&store, cx);
    }
}

#[test]
fn close_hides_when_tray_busy_else_requests_quit() {
    for busy in [true, false] {
        assert_eq!(closing(true, false, busy), Close::Refuse);
        assert_eq!(closing(false, true, busy), Close::Refuse);
    }
    assert_eq!(closing(false, false, true), Close::Hide);
    assert_eq!(closing(false, false, false), Close::Quit);
}
