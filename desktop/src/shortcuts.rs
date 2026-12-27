//! Mirrors Rokan/Menus.swift. Terminal bindings take precedence over global zoom.
use crate::{bridge::Store, ui::MenuItem};
use gpui_kit::{Action, KeyBinding, KeyBindingContextPredicate, actions};
use rokan_app::{
    app::BootScreen,
    backend::SourceKind,
    i18n::t,
    icons::Icon as Glyph,
    shortcuts::{Modifier, Shortcut, ShortcutAction, ShortcutContext, shifted_symbol, shortcut_label_id},
};
use std::rc::Rc;

actions!(
    rokan,
    [
        Quit,
        ToggleSidebar,
        ToggleBottomPanel,
        ToggleRightPanel,
        ZoomIn,
        ZoomOut,
        ZoomReset,
        TerminalZoomIn,
        TerminalZoomOut,
        TerminalZoomReset,
        PreviousPrompt,
        NextPrompt,
        NewLocalTerminal,
        ClosePane,
        CloseTab,
        NextTab,
        PreviousTab,
        Find,
        GlobalSearch,
        SplitRight,
        SplitDown,
        ExpandPane,
        MovePaneLeft,
        MovePaneRight,
        MovePaneUp,
        MovePaneDown,
        MovePaneToNewTab,
        FocusNextPane,
        FocusPreviousPane,
        FocusCommandBar,
        Settings,
        Lock
    ]
);

#[derive(Clone, PartialEq, Action)]
#[action(namespace=rokan,no_json)]
pub struct OpenImporter {
    pub kind: Option<SourceKind>,
}
#[derive(Clone, PartialEq, Action)]
#[action(namespace=rokan,no_json)]
pub struct OpenSettings {
    pub category: Option<String>,
}
#[derive(Clone, PartialEq, Action)]
#[action(namespace=rokan,no_json)]
pub struct FillCommandBar {
    pub line: String,
}

#[derive(Clone, PartialEq, Action, Default)]
#[action(namespace=rokan,no_json)]
pub struct OpenEditor {
    pub id: Option<String>,
    pub group: Option<String>,
    pub address: Option<String>,
    pub duplicate: bool,
}
#[derive(Clone, PartialEq, Action)]
#[action(namespace=rokan,no_json)]
pub struct NewForward {
    pub connection: Option<String>,
}
#[derive(Clone, PartialEq, Action)]
#[action(namespace=rokan,no_json)]
pub struct ShowForward {
    pub id: String,
}
#[derive(Clone, PartialEq, Action)]
#[action(namespace=rokan,no_json)]
pub struct ShowFiles {
    pub connection: String,
}
#[derive(Clone, PartialEq, Action)]
#[action(namespace=rokan,no_json)]
pub struct RevealFile {
    pub id: String,
}
#[derive(Clone, PartialEq, Action)]
#[action(namespace=rokan,no_json)]
pub struct ShowContainer {
    pub connection: String,
    pub id: String,
}
#[derive(Clone, PartialEq, Action)]
#[action(namespace=rokan,no_json)]
pub struct OpenBench {
    pub connection: String,
}
#[derive(Clone, PartialEq, Action)]
#[action(namespace=rokan,no_json)]
pub struct OpenRoute {
    pub entry: rokan_app::route::RouteEntry,
}
#[derive(Clone, PartialEq, Action)]
#[action(namespace=rokan,no_json)]
pub struct InstallAgent {
    pub connection: String,
}
pub(crate) fn action(a: ShortcutAction) -> Box<dyn Action> {
    match a {
        ShortcutAction::ToggleSidebar => Box::new(ToggleSidebar),
        ShortcutAction::ToggleBottomPanel => Box::new(ToggleBottomPanel),
        ShortcutAction::ToggleRightPanel => Box::new(ToggleRightPanel),
        ShortcutAction::ZoomIn => Box::new(ZoomIn),
        ShortcutAction::ZoomOut => Box::new(ZoomOut),
        ShortcutAction::ZoomReset => Box::new(ZoomReset),
        ShortcutAction::TerminalZoomIn => Box::new(TerminalZoomIn),
        ShortcutAction::TerminalZoomOut => Box::new(TerminalZoomOut),
        ShortcutAction::TerminalZoomReset => Box::new(TerminalZoomReset),
        ShortcutAction::PreviousPrompt => Box::new(PreviousPrompt),
        ShortcutAction::NextPrompt => Box::new(NextPrompt),
        ShortcutAction::NewConnection => Box::new(OpenEditor::default()),
        ShortcutAction::NewLocalTerminal => Box::new(NewLocalTerminal),
        ShortcutAction::ClosePane => Box::new(ClosePane),
        ShortcutAction::CloseTab => Box::new(CloseTab),
        ShortcutAction::NextTab => Box::new(NextTab),
        ShortcutAction::PreviousTab => Box::new(PreviousTab),
        ShortcutAction::Find => Box::new(Find),
        ShortcutAction::GlobalSearch => Box::new(GlobalSearch),
        ShortcutAction::SplitRight => Box::new(SplitRight),
        ShortcutAction::SplitDown => Box::new(SplitDown),
        ShortcutAction::ExpandPane => Box::new(ExpandPane),
        ShortcutAction::MovePaneLeft => Box::new(MovePaneLeft),
        ShortcutAction::MovePaneRight => Box::new(MovePaneRight),
        ShortcutAction::MovePaneUp => Box::new(MovePaneUp),
        ShortcutAction::MovePaneDown => Box::new(MovePaneDown),
        ShortcutAction::MovePaneToNewTab => Box::new(MovePaneToNewTab),
        ShortcutAction::FocusNextPane => Box::new(FocusNextPane),
        ShortcutAction::FocusPreviousPane => Box::new(FocusPreviousPane),
        ShortcutAction::FocusCommandBar => Box::new(FocusCommandBar),
        ShortcutAction::Settings => Box::new(Settings),
        ShortcutAction::Lock => Box::new(Lock),
    }
}

fn glyph(a: ShortcutAction) -> Glyph {
    use ShortcutAction::*;
    match a {
        ToggleSidebar => Glyph::Sidebar,
        ToggleBottomPanel => Glyph::SquareHalfBottom,
        ToggleRightPanel => Glyph::SidebarMirror,
        ZoomIn | TerminalZoomIn | NewConnection => Glyph::Plus,
        ZoomOut | TerminalZoomOut => Glyph::Minus,
        ZoomReset | TerminalZoomReset => Glyph::ArrowCounterClockwise,
        PreviousPrompt => Glyph::ArrowUp,
        NextPrompt => Glyph::ArrowDown,
        NewLocalTerminal => Glyph::TerminalWindow,
        ClosePane | CloseTab => Glyph::X,
        NextTab | FocusNextPane => Glyph::ArrowRight,
        PreviousTab | FocusPreviousPane => Glyph::ArrowLeft,
        Find | GlobalSearch => Glyph::MagnifyingGlass,
        SplitRight | MovePaneRight => Glyph::SquareHalf,
        SplitDown | MovePaneDown => Glyph::SquareHalfBottom,
        MovePaneLeft => Glyph::SquareHalfMirror,
        MovePaneUp => Glyph::SquareHalfBottomFlip,
        ExpandPane => Glyph::ArrowsOut,
        MovePaneToNewTab => Glyph::AppWindow,
        FocusCommandBar => Glyph::CursorText,
        Settings => Glyph::Gear,
        Lock => Glyph::Lock,
    }
}

fn keys(s: &Shortcut, os: &str) -> String {
    let mut result = String::new();
    let typed = shifted_symbol(&s.key).filter(|_| os == "linux" && s.modifiers.contains(&Modifier::Shift));
    for m in s.modifiers.iter().filter(|m| typed.is_none() || **m != Modifier::Shift) {
        result.push_str(match m {
            Modifier::Primary if os == "macos" => "cmd-",
            Modifier::Primary | Modifier::Control => "ctrl-",
            Modifier::Shift => "shift-",
            Modifier::Alt => "alt-",
        });
    }
    if let Some(typed) = typed {
        result.push(typed)
    } else if s.key == "Return" {
        result.push_str("enter")
    } else {
        result.push_str(&s.key.to_lowercase())
    }
    result
}

pub fn display(s: &Shortcut, os: &str) -> String {
    if s.key.is_empty() {
        return String::new();
    }
    let mut result = String::new();
    let mac = os == "macos";
    let modifiers = if mac {
        [(Modifier::Control, "⌃"), (Modifier::Alt, "⌥"), (Modifier::Shift, "⇧"), (Modifier::Primary, "⌘")]
    } else {
        [
            (Modifier::Primary, "Ctrl+"),
            (Modifier::Control, "Ctrl+"),
            (Modifier::Shift, "Shift+"),
            (Modifier::Alt, "Alt+"),
        ]
    };
    for (m, label) in modifiers {
        if s.modifiers.contains(&m) {
            result.push_str(label)
        }
    }
    result.push_str(match s.key.as_str() {
        "Return" if mac => "↩",
        "Return" => "Enter",
        "Tab" if mac => "⇥",
        "Up" => "↑",
        "Down" => "↓",
        "Left" => "←",
        "Right" => "→",
        key => key,
    });
    result
}

#[cfg(windows)]
pub(crate) fn map_symbols(settings: &rokan_app::settings::SettingsModel, candidate: Option<&str>, reset: bool, cx: &gpui_kit::App) {
    let mapper = cx.keyboard_mapper();
    settings.map_shifted_symbols(candidate, reset, |key| {
        let mut stroke = gpui_kit::Keystroke {
            key: key.to_owned(),
            ..Default::default()
        };
        let mut mapped = mapper.map_key_equivalent(stroke.clone(), false);
        if !mapped.modifiers().shift {
            stroke.modifiers.shift = true;
            mapped = mapper.map_key_equivalent(stroke, false);
        }
        (!mapped.inner().modifiers.shift).then(|| mapped.inner().key.clone())
    });
}

pub fn bindings(table: &[Shortcut], os: &str, cx: &gpui_kit::App) -> Vec<KeyBinding> {
    let terminal = Rc::new(KeyBindingContextPredicate::parse("Terminal").expect("a bare identifier is a valid context"));
    table
        .iter()
        .filter(|s| !s.key.is_empty())
        .filter_map(|s| {
            let context = (s.context == ShortcutContext::Terminal).then(|| terminal.clone());
            KeyBinding::load(&keys(s, os), action(s.action), context, false, None, cx)
                .inspect_err(|e| eprintln!("{e:?}"))
                .ok()
        })
        .collect()
}

pub fn menu(store: &Store) -> Vec<MenuItem> {
    use ShortcutAction as A;
    let registered = store
        .shortcuts()
        .iter()
        .map(|s| s.action)
        .filter(|a| !matches!(a, A::Settings | A::Lock))
        .collect();
    let view = store.core().settings().listed_shortcuts(registered, true);
    let boot = store.boot();
    let restart = boot.screen == BootScreen::NeedsRestart;
    let blocked = restart || boot.lock.locked || boot.restore_pending;
    let mut items = Vec::new();
    for s in [A::Settings, A::Lock]
        .into_iter()
        .filter_map(|a| store.shortcuts().iter().find(|s| s.action == a))
        .chain(&view)
    {
        let id = s.action;
        let mut item = MenuItem::new(t(&shortcut_label_id(id)), glyph(id), move |w, cx| w.dispatch_action(action(id), cx)).disabled(if id == A::Lock {
            restart || !boot.lock.password
        } else {
            blocked
        });
        item.shortcut = (!s.key.is_empty()).then(|| display(s, std::env::consts::OS));
        items.push(item);
    }
    items.push(MenuItem::new(t("ui-menu-app-quit"), Glyph::Power, crate::quit::request).disabled(blocked));
    items
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::TestAppContext;
    use rokan_app::shortcuts::shortcuts;
    #[gpui_kit::test]
    fn bindings_cover_all_actions(cx: &mut TestAppContext) {
        let mut table = shortcuts();
        assert_eq!(table.len(), 32);
        table[0].modifiers = vec![Modifier::Primary, Modifier::Shift];
        let found = cx.update(|cx| bindings(&table, "windows", cx));
        assert_eq!(keys(&table[0], "windows"), "ctrl-shift-b");
        for s in table.iter().filter(|s| !s.key.is_empty()) {
            assert!(
                found
                    .iter()
                    .any(|b| b.action().partial_eq(&*action(s.action)) && b.predicate().is_some() == (s.context == ShortcutContext::Terminal)),
                "{:?}",
                s.action
            );
        }
    }
    #[test]
    fn shifted_symbols_bind_as_typed_on_linux() {
        let table = rokan_app::shortcuts::shortcuts_for("linux");
        let bound = |action, os| keys(table.iter().find(|s| s.action == action).unwrap(), os);
        for (action, windows, linux) in [
            (ShortcutAction::FocusNextPane, "ctrl-shift-]", "ctrl-}"),
            (ShortcutAction::FocusPreviousPane, "ctrl-shift-[", "ctrl-{"),
            (ShortcutAction::ZoomIn, "ctrl-=", "ctrl-="),
            (ShortcutAction::ToggleSidebar, "ctrl-shift-b", "ctrl-shift-b"),
            (ShortcutAction::ExpandPane, "ctrl-shift-enter", "ctrl-shift-enter"),
        ] {
            assert_eq!((bound(action, "windows").as_str(), bound(action, "linux").as_str()), (windows, linux));
        }
    }
    #[test]
    fn display_per_platform() {
        let mut s = shortcuts().remove(0);
        s.modifiers = vec![Modifier::Primary];
        assert_eq!(display(&s, "macos"), "⌘B");
        s.modifiers.push(Modifier::Shift);
        assert_eq!(display(&s, "windows"), "Ctrl+Shift+B");
    }
    #[gpui_kit::test]
    fn rebinds_after_shortcut_change(cx: &mut TestAppContext) {
        use crate::{
            bridge::wait_until,
            shell::tests::{open, shutdown},
        };
        let (store, _, cx) = open(cx, rokan_app::backend::mock::MockScenario::Populated { connections: 3, groups: 1 });
        let settings = store.read_with(cx, |s, _| s.core().settings());
        futures::executor::block_on(settings.set_shortcut(ShortcutAction::ZoomIn, "F8".into(), vec![])).unwrap();
        wait_until(cx, |cx| store.read_with(cx, |s, _| s.shortcuts().iter().any(|s| s.key == "F8")));
        cx.simulate_keystrokes(if cfg!(target_os = "macos") { "cmd-=" } else { "ctrl-=" });
        cx.run_until_parked();
        assert_eq!(settings.state().ui_scale, 100);
        cx.simulate_keystrokes("f8");
        wait_until(cx, |_| settings.state().ui_scale == 110);
        shutdown(&store, cx);
    }
}
