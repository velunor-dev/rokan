//! Mirrors SettingsPage.swift. Unregistered categories have no navigation or search entry.
pub(crate) mod about;
mod appearance;
pub(crate) mod controls;
pub(crate) use controls::PickStatus;
mod general;
pub mod key_detail;
pub mod keys;
mod quick_commands;
pub mod root_change;
mod search;
pub mod security;
mod shortcuts;
mod terminal;
mod tray;

use crate::{
    bridge::Store,
    theme::{Theme, ThemeColorName::*},
    ui::{self, ButtonKind, ButtonState, ControlSize},
};
use gpui_kit::{
    AnyElement, App, Context, Div, Entity, FocusHandle, Focusable as _, FontWeight, ScrollAnchor, ScrollHandle, Window, base,
    base::input::{InputEvent, InputState},
    div,
    prelude::*,
    px,
};
use rokan_app::{
    app::AppError,
    i18n::{label_args, t},
    icons::Icon as Glyph,
    settings::{QuickCommand, SettingsModel},
    shortcuts::ShortcutAction,
};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

pub struct Section {
    pub(crate) id: &'static str,
    pub(crate) title: &'static str,
    pub(crate) view: fn(&mut SettingsView, &mut Window, &mut Context<SettingsView>) -> Div,
}
const SECTIONS: &[Section] = &[
    general::SECTION,
    appearance::SECTION,
    terminal::SECTION,
    crate::monitor::settings::SECTION,
    crate::costs::SECTION,
    tray::SECTION,
    security::SECTION,
    keys::SECTION,
    crate::ai::settings::SECTION,
    shortcuts::SECTION,
    quick_commands::SECTION,
    crate::backup::settings::SECTION,
    crate::cloud::account::SECTION,
    about::SECTION,
];

pub struct SettingsView {
    pub(crate) updates: crate::update::Updates,
    pub(crate) store: Entity<Store>,
    shot: bool,
    pub(crate) theme_menu: Option<std::rc::Rc<ui::MenuSample>>,
    vault: Option<gpui_kit::WeakEntity<security::Vault>>,
    recovery: bool,
    category: usize,
    catalog: tray::Catalog,
    search: Option<Entity<InputState>>,
    language: String,
    scroll: ScrollHandle,
    target: Option<(String, ScrollAnchor)>,
    known_hosts: Option<bool>,
    picks: HashMap<&'static str, controls::PickStatus>,
    fonts: std::rc::Rc<Vec<String>>,
    mono: std::rc::Rc<Vec<String>>,
    redact: bool,
    exporting: bool,
    export_error: Option<String>,
    editor: Option<quick_commands::Editor>,
    folded: HashSet<String>,
    quick_busy: bool,
    quick_error: Option<String>,
    recording: Option<(ShortcutAction, FocusHandle, [gpui_kit::Subscription; 2])>,
    refusal: Option<String>,
    conflict: Option<shortcuts::Conflict>,
    shortcut_busy: bool,
    shortcut_error: Option<(Option<ShortcutAction>, String)>,
}

impl SettingsView {
    pub fn new(store: Entity<Store>) -> Self {
        Self {
            updates: Default::default(),
            store,
            shot: false,
            theme_menu: None,
            vault: None,
            recovery: false,
            category: 0,
            catalog: Default::default(),
            search: None,
            language: String::new(),
            scroll: ScrollHandle::new(),
            target: None,
            known_hosts: None,
            picks: HashMap::new(),
            fonts: Default::default(),
            mono: Default::default(),
            redact: true,
            exporting: false,
            export_error: None,
            editor: None,
            folded: HashSet::new(),
            quick_busy: false,
            quick_error: None,
            recording: None,
            refusal: None,
            conflict: None,
            shortcut_busy: false,
            shortcut_error: None,
        }
    }

    pub(crate) fn build(store: &Entity<Store>, cx: &mut App) -> Entity<Self> {
        let store = store.clone();
        cx.new(|cx| {
            let view = Self::new(store);
            view.observe_tray(cx);
            view
        })
    }

    fn observe_tray(&self, cx: &mut Context<Self>) {
        cx.subscribe(&self.store, |s, _, models: &crate::bridge::Models, cx| {
            use rokan_app::app::ModelId;
            if models.0.contains(&ModelId::Pins) {
                s.catalog = Default::default()
            }
            if SECTIONS[s.category].id == tray::SECTION.id
                && s.store.read(cx).boot().page == rokan_app::app::AppPage::Settings
                && models.0.iter().any(|m| matches!(m, ModelId::Pins | ModelId::Hosts | ModelId::Monitor))
            {
                cx.notify()
            }
        })
        .detach();
    }
    pub(crate) fn security_open(&self, cx: &App) -> bool {
        self.recovery || self.vault.as_ref().and_then(|v| v.upgrade()).is_some_and(|v| v.read(cx).sheet.is_some())
    }
    pub(crate) fn recovery(&mut self, cx: &mut Context<Self>) {
        self.select(security::SECTION.id, cx);
        self.recovery = true;
        cx.notify()
    }
    pub fn select(&mut self, category: &str, cx: &mut Context<Self>) {
        if let Some(index) = SECTIONS
            .iter()
            .position(|s| s.id == category || s.id.strip_prefix("settings-") == Some(category))
        {
            self.change(index, cx);
            self.search = None;
        }
    }

    fn change(&mut self, index: usize, cx: &mut Context<Self>) {
        self.cancel_recording();
        self.category = index;
        self.target = None;
        self.known_hosts = None;
        self.scroll.set_offset(Default::default());
        cx.notify();
    }

    pub(crate) fn prepare_shot(&mut self, page: crate::shot::ShotPage, w: &mut Window, cx: &mut Context<Self>) -> bool {
        use crate::shot::ShotPage;
        match page {
            ShotPage::Settings => self.select(appearance::SECTION.id, cx),
            ShotPage::SettingsTray => self.select(tray::SECTION.id, cx),
            ShotPage::SettingsTerminal => self.select(terminal::SECTION.id, cx),
            ShotPage::SettingsSecurity => self.select(security::SECTION.id, cx),
            ShotPage::SettingsKeys | ShotPage::SettingsKnownHosts => {
                self.select(keys::SECTION.id, cx);
                self.known_hosts = Some(page == ShotPage::SettingsKnownHosts);
            }
            ShotPage::QuickCommands => {
                let Some(item) = self
                    .store
                    .read(cx)
                    .quick_groups()
                    .iter()
                    .flat_map(|group| &group.items)
                    .find(|item| item.command.starts_with("tail "))
                    .cloned()
                else {
                    return false;
                };
                self.select(quick_commands::SECTION.id, cx);
                self.edit(Some(item), w, cx);
            }
            ShotPage::SettingsShortcuts => {
                let Some(key) = self.model(cx).shortcut(ShortcutAction::GlobalSearch) else {
                    return false;
                };
                self.select(shortcuts::SECTION.id, cx);
                self.record(ShortcutAction::Find, w, cx);
                self.check_key(
                    ShortcutAction::Find,
                    rokan_app::shortcuts::ShortcutKey {
                        key: key.key,
                        modifiers: key.modifiers,
                    },
                    cx,
                );
                return self.conflict.is_some();
            }
            _ => return false,
        }
        true
    }

    pub(crate) fn hide(&mut self, locked: bool) {
        self.catalog = Default::default();
        self.recovery = false;
        self.cancel_recording();
        if locked {
            self.editor = None;
            self.search = None;
            self.redact = true;
        }
    }

    fn theme<'a>(&self, cx: &'a App) -> &'a Theme {
        self.store.read(cx).theme()
    }
    fn model(&self, cx: &App) -> Arc<SettingsModel> {
        self.store.read(cx).core().settings()
    }
}

impl Render for SettingsView {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let section = &SECTIONS[self.category];
        let motion = self.theme(cx).motion;
        let (entered, rise) = ui::motion::entrance(motion, w, cx);
        let opacity = entered * ui::motion::swap("settings-page", self.category, motion, w, cx);
        let sidebar = self.sidebar(w, cx);
        let page = (section.view)(self, w, cx);
        if let Some((_, anchor)) = self.target.take() {
            anchor.scroll_to(w, cx);
        }
        let m = &self.theme(cx).metrics;
        div().relative().size_full().flex().tab_group().child(sidebar).child({
            let (page, content) = (page.opacity(opacity).top(px(rise)), div().flex_1().min_w_0().h_full());
            if section.id == keys::SECTION.id {
                content.id("settings-content").child(page.size_full()).into_any_element()
            } else {
                ui::scroll("settings-content", content, ui::ScrollAxis::Vertical)
                    .handle(&self.scroll)
                    .child(div().p(px(m.spacing[6])).child(page.w_full().max_w(px(m.spacing[6] * 25.))))
                    .into_any_element()
            }
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        bridge::{draw, wait_until},
        shell::tests::{open, shutdown},
        shortcuts::OpenSettings,
    };
    use gpui_kit::{TestAppContext, VisualTestContext, size, test::TestWindowExt};
    use rokan_app::{backend::mock::MockScenario, settings::ReduceMotion, shortcuts::ShortcutAction as Action, theme::Density};

    fn fixture<'a>(cx: &'a mut TestAppContext, scenario: MockScenario, category: &str) -> (Entity<Store>, Entity<SettingsView>, &'a mut VisualTestContext) {
        let (store, shell, cx) = open(cx, scenario);
        cx.update(|w, cx| {
            w.dispatch_action(
                Box::new(OpenSettings {
                    category: Some(category.into()),
                }),
                cx,
            )
        });
        draw(cx);
        (store, shell.read_with(cx, |s, _| s.settings.clone()), cx)
    }

    fn isolated(name: &str) -> bool {
        if std::env::var_os("ROKAN_SETTINGS_CHILD").is_some() {
            return false;
        }
        assert!(
            std::process::Command::new(std::env::current_exe().unwrap())
                .arg("--exact")
                .arg(format!("settings::tests::{name}"))
                .env("ROKAN_SETTINGS_CHILD", "1")
                .status()
                .unwrap()
                .success()
        );
        true
    }

    #[gpui_kit::test]
    fn pin_entries_shown_on_windows(cx: &mut TestAppContext) {
        use rokan_app::hosts::HostAction::{PinToMenuBar, UnpinFromMenuBar};
        let store = crate::bridge::loaded_hosts(cx, MockScenario::Populated { connections: 5, groups: 1 });
        store.read_with(cx, |s, _| {
            let pins = s.core().pins();
            let rows = s.core().hosts().rows(0, 5).rows;
            let enabled = |index: usize, action| {
                crate::overview::actions::available(s, std::slice::from_ref(&rows[index].id))
                    .into_iter()
                    .find(|item| item.action == action)
                    .unwrap()
                    .enabled
            };
            for (index, row) in rows.iter().enumerate().take(4) {
                assert!(enabled(index, PinToMenuBar));
                futures::executor::block_on(pins.pin(row.id.clone())).unwrap();
                assert!(enabled(index, UnpinFromMenuBar));
            }
            assert!(!enabled(4, PinToMenuBar));
            s.core().shutdown();
        });
        assert!(crate::top_bar::PAGES.iter().any(|(page, _)| *page == rokan_app::app::AppPage::Manage));
        assert_eq!(
            SECTIONS.iter().map(|s| s.id).collect::<Vec<_>>(),
            [
                "settings-general",
                "settings-appearance",
                "settings-terminal",
                "settings-monitor",
                "settings-costs",
                "settings-tray",
                "settings-security",
                "settings-keys",
                "settings-ai",
                "settings-shortcuts",
                "settings-quick-commands",
                "settings-backup",
                "settings-account",
                "settings-about"
            ]
        );
    }

    #[gpui_kit::test]
    fn tray_settings_omit_show_names(cx: &mut TestAppContext) {
        let (store, view, cx) = fixture(cx, MockScenario::Showcase, "tray");
        view.read_with(cx, |s, cx| {
            for (id, shown) in [
                ("ui-pin-show-names", false),
                ("ui-pin-hide-default", false),
                ("ui-pin-hide-when-locked", cfg!(windows)),
            ] {
                assert_eq!(s.matches(&t(id), cx).iter().any(|hit| hit.row.as_deref() == Some(id)), shown, "{id}");
            }
        });
        shutdown(&store, cx);
    }

    #[cfg(not(target_os = "linux"))] // no icons there
    #[gpui_kit::test]
    fn tray_metrics_reorder_by_drag_and_keyboard(cx: &mut TestAppContext) {
        let (store, _, cx) = fixture(cx, MockScenario::Showcase, "tray");
        let pins = store.read_with(cx, |s, _| s.core().pins());
        let [a, b, c]: [_; 3] = pins.state().metric_order.try_into().unwrap();
        let grip = |m: rokan_app::pins::PinMetric| ("pin-grip", m as usize);
        cx.update(|w, cx| w.drag_to(grip(a), grip(c), cx));
        wait_until(cx, |_| pins.state().metric_order == [b, c, a]);
        crate::shot::finish_frames(cx);
        cx.update(|w, cx| {
            w.click(grip(a), cx);
            w.press("alt-up", cx)
        });
        wait_until(cx, |_| pins.state().metric_order == [b, a, c]);
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn editor_app_row(cx: &mut TestAppContext) {
        let (store, _, cx) = fixture(cx, MockScenario::Showcase, "general");
        cx.update(|w, _| {
            use gpui_kit::test::TestQueryExt as _;
            w.find("editor-choose");
            w.find("editor-reset");
            assert_eq!(w.find_all_by_label(&t("ui-settings-file-opener")).len(), 1);
        });
        shutdown(&store, cx)
    }
    #[gpui_kit::test]
    fn automatic_connections_are_switched_off(cx: &mut TestAppContext) {
        let (store, _, cx) = fixture(cx, MockScenario::Showcase, "general");
        let settings = store.read_with(cx, |s, _| s.core().settings());
        assert!(settings.state().auto_connect);
        let at = cx.update(|w, _| {
            use gpui_kit::test::TestQueryExt as _;
            w.find_by_label(&t("ui-settings-auto-connect")).bounds().center()
        });
        cx.simulate_click(at, gpui_kit::Modifiers::none());
        wait_until(cx, |_| !settings.state().auto_connect);
        shutdown(&store, cx)
    }
    #[gpui_kit::test]
    fn search_leaves_out_rows_that_are_not_shown(cx: &mut TestAppContext) {
        let (store, view, cx) = fixture(cx, MockScenario::Showcase, "general");
        view.read_with(cx, |s, cx| {
            for (id, shown) in [("ui-cloud-auto", false), ("ui-update-auto-download", false), ("ui-cloud-method", true)] {
                assert_eq!(s.matches(&t(id), cx).iter().any(|hit| hit.row.as_deref() == Some(id)), shown, "{id}");
            }
        });
        shutdown(&store, cx);
    }
    #[gpui_kit::test]
    fn open_settings_action_selects_category(cx: &mut TestAppContext) {
        let (store, view, cx) = fixture(cx, MockScenario::Showcase, "settings-terminal");
        view.read_with(cx, |s, _| assert_eq!(SECTIONS[s.category].id, "settings-terminal"));
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn search_finds_rows_and_scrolls(cx: &mut TestAppContext) {
        let (store, view, cx) = fixture(cx, MockScenario::Showcase, "general");
        cx.simulate_resize(size(px(940.), px(430.)));
        for (id, query, category, tab) in [
            ("ui-scrollback", "ui-scrollback", "settings-terminal", None),
            ("ui-action-focus-previous-pane", "ui-action-focus-previous-pane", "settings-shortcuts", None),
            ("ui-security-locked-work", "ui-security-locked-work-hint", "settings-security", None),
            ("ui-known-hosts", "ui-known-hosts", "settings-keys", Some("known-hosts-tab")),
            ("ui-root-change-title", "ui-root-change-note", "settings-keys", Some("keys-tab")),
        ] {
            cx.update(|w, cx| {
                view.update(cx, |s, cx| {
                    let hits = s.matches(&format!(" {} ", t(query).to_uppercase()), cx);
                    let hit = hits.into_iter().find(|h| h.row.as_deref() == Some(id)).unwrap();
                    s.open_match(hit, w, cx);
                })
            });
            draw(cx);
            cx.update(|w, cx| w.simulate_next_frame(cx));
            draw(cx);
            view.read_with(cx, |s, _| {
                assert_eq!(SECTIONS[s.category].id, category);
                if matches!(category, "settings-shortcuts" | "settings-security") {
                    assert!(s.scroll.offset().y < px(0.), "{id}");
                }
            });
            if let Some(tab) = tab {
                assert!(cx.debug_bounds(tab).is_some(), "{id}");
            }
        }
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn pick_status_shows_pending_and_error(cx: &mut TestAppContext) {
        let (store, view, cx) = fixture(cx, MockScenario::ThemesUnreadable, "appearance");
        view.update(cx, |s, cx| {
            assert!(s.store.read(cx).settings().themes_error.is_some());
            s.set_theme("missing".into(), cx);
            assert_eq!(s.pending::<String>("ui-theme").unwrap(), "missing");
        });
        wait_until(cx, |cx| {
            view.read_with(cx, |s, _| s.error("ui-theme").is_some() && s.pending::<String>("ui-theme").is_none())
        });
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn language_switch_relabels(cx: &mut TestAppContext) {
        if isolated("language_switch_relabels") {
            return;
        }
        let (store, view, cx) = fixture(cx, MockScenario::Showcase, "general");
        let before = t(SECTIONS[0].title);
        let tag = if rokan_app::i18n::current_language() == "en" { "ja" } else { "en" };
        view.update(cx, |s, cx| s.language(rokan_app::i18n::LanguageChoice::Tag { tag: tag.into() }, cx));
        wait_until(cx, |cx| {
            store.read_with(
                cx,
                |s, _| matches!(&s.settings().language,rokan_app::i18n::LanguageChoice::Tag{tag:current} if current==tag),
            )
        });
        assert_ne!(before, t(SECTIONS[0].title));
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn selected_category_rounds_like_native_nav_rows(cx: &mut TestAppContext) {
        let (store, _, cx) = fixture(cx, MockScenario::Showcase, "appearance");
        let (fill, radius) = store.read_with(cx, |s, _| (s.theme().color(SelectionNav), s.theme().metrics.radius));
        let corners: Vec<_> = cx.update(|w, _| {
            let row = w.find("settings-appearance").bounds().scale(w.scale_factor());
            w.painted_scene()
                .quads
                .iter()
                .filter(|q| q.background.as_solid() == Some(fill) && row.contains(&q.bounds.origin) && q.corner_radii.top_left.0 > 0.)
                .map(|q| q.corner_radii.top_left.0 / w.scale_factor())
                .collect()
        });
        assert!(!corners.is_empty() && corners.iter().all(|r| *r == radius), "{corners:?}");
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    #[allow(clippy::disallowed_methods)]
    fn scale_density_and_reduce_motion(cx: &mut TestAppContext) {
        let (store, _, cx) = fixture(cx, MockScenario::Showcase, "appearance");
        let interface = cx.debug_bounds("ui-settings-interface").unwrap();
        let layout = cx.debug_bounds("ui-settings-layout").unwrap();
        let heading = cx.debug_bounds("ui-settings-interface-heading").unwrap();
        assert_eq!(heading.origin, interface.origin);
        assert_eq!(heading.size, size(interface.size.width, px(32.)));
        assert_eq!(interface.size.width, px(800.));
        assert_eq!(layout.top() - interface.bottom(), px(20.));
        cx.update(|w, cx| w.click_at("slider-bar-container", gpui_kit::point(px(2.), px(8.)), cx));
        wait_until(cx, |cx| store.read_with(cx, |s, _| s.settings().ui_scale == 80));
        for (key, scale) in [
            ("right", 90),
            ("up", 100),
            ("end", 150),
            ("home", 80),
            ("right", 90),
            ("right", 100),
            ("right", 110),
        ] {
            draw(cx);
            cx.simulate_keystrokes(key);
            wait_until(cx, |cx| store.read_with(cx, |s, _| s.settings().ui_scale == scale));
        }
        draw(cx);
        for id in [("ui-density", 0usize), ("ui-reduce-motion", 1)] {
            cx.update(|w, cx| w.click(id, cx));
            draw(cx);
        }
        wait_until(cx, |cx| {
            store.read_with(cx, |s, cx| {
                let p = s.settings();
                p.ui_scale == 110 && p.density == Density::Compact && p.reduce_motion == ReduceMotion::On && cx.reduce_motion()
            })
        });
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn terminal_rows_bounds(cx: &mut TestAppContext) {
        let (store, view, cx) = fixture(cx, MockScenario::Showcase, "terminal");
        view.update(cx, |s, cx| {
            for (id, invalid) in [("ui-terminal-font-size", [7, 33]), ("ui-scrollback", [999, 100001])] {
                for value in invalid {
                    s.set_number(id, value, cx);
                    assert!(s.pending::<u32>(id).is_none())
                }
            }
            s.set_number("ui-terminal-font-size", 32, cx);
            s.set_number("ui-scrollback", 1000, cx);
        });
        wait_until(cx, |cx| {
            store.read_with(cx, |s, _| s.settings().terminal_font_size == 32 && s.settings().scrollback == 1000)
        });
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn quick_command_showcase_fits_above_status_bar(cx: &mut TestAppContext) {
        if isolated("quick_command_showcase_fits_above_status_bar") {
            return;
        }
        let (store, shell, cx) = open(cx, MockScenario::Showcase);
        let view = shell.read_with(cx, |s, _| s.settings.clone());
        view.update(cx, |s, cx| s.language(rokan_app::i18n::LanguageChoice::Tag { tag: "zh-Hans".into() }, cx));
        wait_until(cx, |_| rokan_app::i18n::current_language() == "zh-Hans");
        cx.update(|w, cx| crate::shot::prepare(crate::shot::ShotPage::QuickCommands, shell, w, cx));
        crate::bridge::poll_until(|| {
            cx.executor().advance_clock(std::time::Duration::from_millis(16));
            draw(cx);
            cx.update(|w, _| w.try_find("quick-save").is_some())
        });
        cx.executor().advance_clock(std::time::Duration::from_secs(1));
        draw(cx);
        cx.update(|w, cx| {
            let button = w.find("quick-save").bounds();
            assert!(
                button.bottom() <= w.viewport_size().height - px(store.read(cx).theme().metrics.h24),
                "{button:?}"
            );
        });
        shutdown(&store, cx);
    }

    #[cfg(not(windows))]
    #[gpui_kit::test]
    fn an_unsaved_command_is_asked_about_before_its_window_closes(cx: &mut TestAppContext) {
        let (store, view, cx) = fixture(cx, MockScenario::Showcase, "quick-commands");
        crate::main_window::tests::own(&store, cx);
        let core = store.read_with(cx, |s, _| s.core().clone());
        core.sessions().open_local();
        wait_until(cx, |_| core.tray().state().busy);
        view.update_in(cx, |s, w, cx| s.edit(None, w, cx));
        let command = view.read_with(cx, |s, _| s.editor.as_ref().unwrap().command.clone());
        let close = |text: &str, cx: &mut VisualTestContext| {
            cx.update(|w, cx| {
                ui::fill_input(&command, text.to_owned(), w, cx);
                crate::shell::close_with_tray(true, w, cx)
            });
            cx.run_until_parked();
        };
        close("uptime", cx);
        assert_eq!(cx.windows().len(), 1);
        draw(cx);
        cx.update(|w, cx| w.click("dialog-cancel", cx));
        crate::shot::finish_frames(cx);
        assert!(view.read_with(cx, |s, cx| s.unsaved_command(cx)));
        close("", cx);
        assert!(cx.windows().is_empty(), "an empty form is no draft");
        core.shutdown()
    }

    #[gpui_kit::test]
    fn quick_command_edit_delete_reorder(cx: &mut TestAppContext) {
        let (store, view, cx) = fixture(cx, MockScenario::Showcase, "quick-commands");
        let model = store.read_with(cx, |s, _| s.core().settings());
        for name in ["one", "two", "updated"] {
            let item = (name == "updated").then(|| model.quick_commands().into_iter().find(|i| i.name == "two").unwrap());
            let editing = item.is_some();
            cx.update(|w, cx| view.update(cx, |s, cx| s.edit(item, w, cx)));
            if editing {
                let group = view.read_with(cx, |s, _| s.editor.as_ref().unwrap().group.clone());
                for (value, disabled) in [("test-group", true), ("ops", false), ("test-group", true)] {
                    cx.update(|w, cx| ui::fill_input(&group, value, w, cx));
                    draw(cx);
                    cx.update(|w, _| assert_eq!(w.find("quick-save").disabled() == Some(true), disabled));
                }
            }
            cx.update(|w, cx| {
                view.update(cx, |s, cx| {
                    let form = s.editor.as_ref().unwrap();
                    ui::fill_input(&form.command, "ls", w, cx);
                    for (field, value) in [(&form.name, name), (&form.group, "test-group")] {
                        ui::fill_input(field, value, w, cx);
                    }
                    s.save(cx);
                })
            });
            wait_until(cx, |cx| {
                view.read_with(cx, |s, _| s.editor.is_none()) && model.quick_commands().iter().any(|q| q.name == name)
            });
        }
        let group = || model.quick_commands().into_iter().filter(|i| i.group == "test-group").collect::<Vec<_>>();
        let items = group();
        assert_eq!(items.len(), 2);
        view.update(cx, |s, cx| s.reorder(items[1].id.clone(), items[0].id.clone(), cx));
        wait_until(cx, |cx| view.read_with(cx, |s, _| !s.quick_busy) && group()[0].id == items[1].id);
        view.update(cx, |s, cx| s.delete(items[0].id.clone(), cx));
        wait_until(cx, |_| group().len() == 1);
        shutdown(&store, cx);
    }

    #[gpui_kit::test]
    fn shortcut_recorder_records_checks_and_resets(cx: &mut TestAppContext) {
        let (store, view, cx) = fixture(cx, MockScenario::Showcase, "shortcuts");
        let model = store.read_with(cx, |s, _| s.core().settings());
        let action = Action::ToggleSidebar;
        let original = model.shortcut(action).unwrap();
        cx.update(|w, cx| view.update(cx, |s, cx| s.record(action, w, cx)));
        draw(cx);
        cx.simulate_keystrokes("a");
        draw(cx);
        view.read_with(cx, |s, _| assert!(s.refusal.is_some()));
        cx.simulate_keystrokes(if cfg!(target_os = "macos") { "cmd-k" } else { "ctrl-shift-k" });
        draw(cx);
        view.read_with(cx, |s, _| assert!(s.conflict.is_some()));
        cx.simulate_keystrokes("escape");
        draw(cx);
        cx.update(|w, cx| view.update(cx, |s, cx| s.record(action, w, cx)));
        draw(cx);
        cx.simulate_keystrokes("f8");
        wait_until(cx, |cx| {
            view.read_with(cx, |s, _| !s.shortcut_busy) && model.shortcut(action).unwrap().key == "F8"
        });
        view.update(cx, |s, cx| s.reset_all(cx));
        wait_until(cx, |cx| {
            view.read_with(cx, |s, _| !s.shortcut_busy) && model.shortcut(action).unwrap() == original
        });
        store.read_with(cx, |s, _| s.core().mock_fail_next(rokan_app::backend::mock::method::SAVE_SETTINGS.into()));
        cx.update(|w, cx| view.update(cx, |s, cx| s.record(action, w, cx)));
        draw(cx);
        cx.simulate_keystrokes("f8");
        wait_until(cx, |cx| view.read_with(cx, |s, _| !s.shortcut_busy));
        draw(cx);
        let error = cx.debug_bounds("shortcut-error").unwrap();
        let key = cx.update(|w, _| w.find(("shortcut", action as usize)).bounds());
        assert!((error.center().y - key.center().y).abs() < key.size.height, "{error:?} {key:?}");
        view.update(cx, |s, cx| s.reset_all(cx));
        wait_until(cx, |cx| view.read_with(cx, |s, _| !s.shortcut_busy));
        view.read_with(cx, |s, _| assert!(s.shortcut_error.is_none()));
        shutdown(&store, cx);
    }

    #[test]
    fn log_export_writes_file() {
        if isolated("log_export_writes_file") {
            return;
        }
        let root = std::env::temp_dir().join(format!("rokan-log-test-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        rokan_app::diag::log_install(root.join("logs").display().to_string(), "test".into()).unwrap();
        let mut app = TestAppContext::single();
        let (store, view, cx) = fixture(&mut app, MockScenario::Showcase, "general");
        let out = root.join("out.log");
        cx.update(|w, cx| w.click("log-export", cx));
        cx.simulate_new_path_selection(|_| Some(out.clone()));
        wait_until(cx, |cx| view.read_with(cx, |s, _| !s.exporting));
        assert!(std::fs::metadata(out).unwrap().len() > 0);
        shutdown(&store, cx);
        app.quit();
        std::fs::remove_dir_all(root).unwrap();
    }
}
