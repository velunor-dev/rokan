//! Shortcut defaults and overrides. In settings, null unbinds and absence inherits.
//! The effective table uses an empty key for unbound actions. Compare Windows symbols
//! using the active GPUI layout but retain the physical chord for display and rebinding.
//!
//! Global and terminal contexts overlap. Only the shared zoom pairs may reuse a combination.
//! Valid overrides win in table order, then defaults fill unclaimed combinations. Protect
//! ordinary terminal input and shortcuts reserved by the system and fixed menu items.
//!
//! shortcut: the screenshot keys are reserved as the US layout types them (`#`, `$`, `%` with ⌘, Shift dropped as
//! the view reads a press) and as digits with Shift; another layout's shifted digits pass the check, and the system
//! takes those presses before the app; ⌃⇧⏏, ⌥⌘Esc and user-set system shortcuts cannot be named here. Read the
//! system's symbolic hotkeys if they must be refused exactly.
use crate::i18n::Text;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum ShortcutAction {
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
    NewConnection,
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
    Lock,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum Modifier {
    Primary,
    Shift,
    Alt,
    Control,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum ShortcutContext {
    Global,
    Terminal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum ShortcutGroup {
    Window,
    Zoom,
    Terminal,
    Panes,
}

impl ShortcutAction {
    fn group(self) -> ShortcutGroup {
        use ShortcutAction::*;
        match self {
            ToggleSidebar | ToggleBottomPanel | ToggleRightPanel | GlobalSearch | Settings | Lock | NewConnection => ShortcutGroup::Window,
            ZoomIn | ZoomOut | ZoomReset | TerminalZoomIn | TerminalZoomOut | TerminalZoomReset => ShortcutGroup::Zoom,
            NewLocalTerminal | PreviousPrompt | NextPrompt | Find | FocusCommandBar => ShortcutGroup::Terminal,
            ClosePane | CloseTab | NextTab | PreviousTab | SplitRight | SplitDown | ExpandPane | MovePaneLeft | MovePaneRight | MovePaneUp | MovePaneDown
            | MovePaneToNewTab | FocusNextPane | FocusPreviousPane => ShortcutGroup::Panes,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct Shortcut {
    pub group: ShortcutGroup,
    pub action: ShortcutAction,
    pub key: String,
    pub modifiers: Vec<Modifier>,
    pub context: ShortcutContext,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum ShortcutCheck {
    Allowed,
    Refused { reason: String },
    Conflict { actions: Vec<ShortcutAction> },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ShortcutKey {
    pub key: String,
    pub modifiers: Vec<Modifier>,
}

pub(crate) type Keys = ShortcutKey;
pub(crate) type Overrides = BTreeMap<ShortcutAction, Option<Keys>>;

const NAMED: [&str; 11] = ["Up", "Down", "Left", "Right", "Tab", "Return", "Space", "Home", "End", "PageUp", "PageDown"];
fn reserved(os: &str) -> &'static [(&'static str, &'static [Modifier])] {
    use Modifier::{Alt, Control, Primary, Shift};
    if os != "macos" {
        return &[
            ("F4", &[Alt]),
            ("Tab", &[Alt]),
            ("Space", &[Alt]),
            ("C", &[Primary, Shift]),
            ("V", &[Primary, Shift]),
        ];
    }
    &[
        ("Q", &[Primary]),
        ("H", &[Primary]),
        ("H", &[Primary, Alt]),
        ("M", &[Primary]),
        ("Tab", &[Primary]),
        ("Space", &[Primary]),
        ("`", &[Primary]),
        ("Z", &[Primary]),
        ("Z", &[Primary, Shift]),
        ("X", &[Primary]),
        ("C", &[Primary]),
        ("V", &[Primary]),
        ("A", &[Primary]),
        (",", &[Primary]),
        ("Q", &[Primary, Control]),
        ("Q", &[Primary, Shift]),
        ("Q", &[Primary, Shift, Alt]),
        ("F", &[Primary, Control]),
        ("Space", &[Primary, Control]),
        ("Space", &[Primary, Alt]),
        ("D", &[Primary, Alt]),
        ("#", &[Primary]),
        ("$", &[Primary]),
        ("%", &[Primary]),
        ("#", &[Primary, Control]),
        ("$", &[Primary, Control]),
        ("3", &[Primary, Shift]),
        ("4", &[Primary, Shift]),
        ("5", &[Primary, Shift]),
        ("3", &[Primary, Shift, Control]),
        ("4", &[Primary, Shift, Control]),
    ]
}
const SHARED: [(ShortcutAction, ShortcutAction); 3] = [
    (ShortcutAction::ZoomIn, ShortcutAction::TerminalZoomIn),
    (ShortcutAction::ZoomOut, ShortcutAction::TerminalZoomOut),
    (ShortcutAction::ZoomReset, ShortcutAction::TerminalZoomReset),
];

impl ShortcutKey {
    pub(crate) fn new(key: String, mut modifiers: Vec<Modifier>) -> Keys {
        modifiers.sort_unstable();
        modifiers.dedup();
        let key = if cfg!(target_os = "macos") && key == "+" { "=".to_owned() } else { key };
        Keys { key, modifiers }
    }

    fn for_os(&self, os: &str) -> std::borrow::Cow<'_, Self> {
        if os == "macos" || !self.modifiers.contains(&Modifier::Control) {
            return std::borrow::Cow::Borrowed(self);
        }
        let mods = self
            .modifiers
            .iter()
            .map(|&m| if m == Modifier::Control { Modifier::Primary } else { m })
            .collect();
        std::borrow::Cow::Owned(Keys::new(self.key.clone(), mods))
    }

    fn mapped(&self, os: &str, shifted: &Shifted) -> Keys {
        let mut keys = self.for_os(os).into_owned();
        let symbol = match os {
            "windows" => shifted.get(&keys.key).cloned(),
            "linux" => shifted_symbol(&keys.key).map(String::from),
            _ => None,
        };
        if keys.modifiers.contains(&Modifier::Shift)
            && let Some(symbol) = symbol
        {
            keys.key = symbol;
            keys.modifiers.retain(|m| *m != Modifier::Shift);
        }
        keys
    }

    fn of(shortcut: &Shortcut) -> Keys {
        Keys::new(shortcut.key.clone(), shortcut.modifiers.clone())
    }
}

// GPUI on Linux reports a shifted symbol as the character typed, without Shift.
const SYMBOLS: [&str; 2] = [r"`1234567890-=[]\;',./", r#"~!@#$%^&*()_+{}|:"<>?"#];

pub fn shifted_symbol(key: &str) -> Option<char> {
    counterpart(key, SYMBOLS)
}

pub fn unshifted_symbol(key: &str) -> Option<char> {
    let [plain, shifted] = SYMBOLS;
    counterpart(key, [shifted, plain])
}

fn counterpart(key: &str, [from, to]: [&str; 2]) -> Option<char> {
    to[from.find(key).filter(|_| key.len() == 1)?..].chars().next()
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn shortcut_label_id(action: ShortcutAction) -> String {
    use ShortcutAction::*;
    match action {
        ToggleSidebar => "ui-action-toggle-sidebar",
        ToggleBottomPanel => "ui-action-toggle-bottom-panel",
        ToggleRightPanel => "ui-action-toggle-right-panel",
        ZoomIn => "ui-action-zoom-in",
        ZoomOut => "ui-action-zoom-out",
        ZoomReset => "ui-action-zoom-reset",
        TerminalZoomIn => "ui-action-terminal-zoom-in",
        TerminalZoomOut => "ui-action-terminal-zoom-out",
        TerminalZoomReset => "ui-action-terminal-zoom-reset",
        PreviousPrompt => "ui-action-previous-prompt",
        NextPrompt => "ui-action-next-prompt",
        NewConnection => "ui-host-new",
        NewLocalTerminal => "ui-action-new-local-terminal",
        ClosePane => "ui-action-close-pane",
        CloseTab => "ui-action-close-tab",
        NextTab => "ui-action-next-tab",
        PreviousTab => "ui-action-previous-tab",
        Find => "ui-action-find",
        GlobalSearch => "ui-action-global-search",
        SplitRight => "ui-action-split-right",
        SplitDown => "ui-action-split-down",
        ExpandPane => "ui-action-expand-pane",
        MovePaneLeft => "ui-action-move-pane-left",
        MovePaneRight => "ui-action-move-pane-right",
        MovePaneUp => "ui-action-move-pane-up",
        MovePaneDown => "ui-action-move-pane-down",
        MovePaneToNewTab => "ui-action-move-pane-to-new-tab",
        FocusNextPane => "ui-action-focus-next-pane",
        FocusPreviousPane => "ui-action-focus-previous-pane",
        FocusCommandBar => "ui-action-focus-command-bar",
        Settings => "ui-action-settings",
        Lock => "ui-action-lock",
    }
    .into()
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn normalize_key(mut key: String, named: bool, mut modifiers: Vec<Modifier>) -> ShortcutKey {
    if !named {
        let mut chars = key.chars();
        match (chars.next(), chars.next()) {
            (Some(c), None) if c.to_uppercase().ne(c.to_lowercase()) => {
                key.clear();
                key.extend(c.to_uppercase());
            }
            _ => modifiers.retain(|m| *m != Modifier::Shift),
        }
    }
    Keys::new(key, modifiers)
}

type DefaultShortcut = (ShortcutAction, &'static str, &'static [Modifier], ShortcutContext);

fn defaults(os: &str) -> &'static [DefaultShortcut] {
    use Modifier::{Alt, Control, Primary, Shift};
    use ShortcutAction::*;
    use ShortcutContext::{Global, Terminal};
    if os == "macos" {
        &[
            (ToggleSidebar, "B", &[Primary], Global),
            (ToggleBottomPanel, "J", &[Primary], Global),
            (ToggleRightPanel, "B", &[Primary, Alt], Global),
            (ZoomIn, "=", &[Primary], Global),
            (ZoomOut, "-", &[Primary], Global),
            (ZoomReset, "0", &[Primary], Global),
            (TerminalZoomIn, "=", &[Primary], Terminal),
            (TerminalZoomOut, "-", &[Primary], Terminal),
            (TerminalZoomReset, "0", &[Primary], Terminal),
            (PreviousPrompt, "Up", &[Primary], Terminal),
            (NextPrompt, "Down", &[Primary], Terminal),
            (NewConnection, "N", &[Primary], Global),
            #[cfg(feature = "local-terminal")]
            (NewLocalTerminal, "T", &[Primary], Global),
            (ClosePane, "W", &[Primary], Global),
            (CloseTab, "W", &[Primary, Alt], Global),
            (NextTab, "Tab", &[Control], Global),
            (PreviousTab, "Tab", &[Control, Shift], Global),
            (Find, "F", &[Primary], Global),
            (GlobalSearch, "K", &[Primary], Global),
            (SplitRight, "D", &[Primary], Global),
            (SplitDown, "D", &[Primary, Shift], Global),
            (ExpandPane, "Return", &[Primary, Shift], Global),
            (MovePaneLeft, "", &[], Global),
            (MovePaneRight, "", &[], Global),
            (MovePaneUp, "", &[], Global),
            (MovePaneDown, "", &[], Global),
            (MovePaneToNewTab, "", &[], Global),
            (FocusNextPane, "]", &[Primary], Global),
            (FocusPreviousPane, "[", &[Primary], Global),
            (FocusCommandBar, "L", &[Primary], Global),
            (Settings, ",", &[Primary], Global),
            (Lock, "L", &[Control, Primary], Global),
        ]
    } else {
        &[
            (ToggleSidebar, "B", &[Primary, Shift], Global),
            (ToggleBottomPanel, "J", &[Primary, Shift], Global),
            (ToggleRightPanel, "B", &[Primary, Shift, Alt], Global),
            (ZoomIn, "=", &[Primary], Global),
            (ZoomOut, "-", &[Primary], Global),
            (ZoomReset, "0", &[Primary], Global),
            (TerminalZoomIn, "=", &[Primary], Terminal),
            (TerminalZoomOut, "-", &[Primary], Terminal),
            (TerminalZoomReset, "0", &[Primary], Terminal),
            (PreviousPrompt, "Up", &[Primary, Shift], Terminal),
            (NextPrompt, "Down", &[Primary, Shift], Terminal),
            (NewConnection, "N", &[Primary, Shift], Global),
            #[cfg(feature = "local-terminal")]
            (NewLocalTerminal, "T", &[Primary, Shift], Global),
            (ClosePane, "W", &[Primary, Shift], Global),
            (CloseTab, "W", &[Primary, Shift, Alt], Global),
            (NextTab, "Tab", &[Primary], Global),
            (PreviousTab, "Tab", &[Primary, Shift], Global),
            (Find, "F", &[Primary, Shift], Global),
            (GlobalSearch, "K", &[Primary, Shift], Global),
            (SplitRight, "D", &[Primary, Shift], Global),
            (SplitDown, "D", &[Primary, Shift, Alt], Global),
            (ExpandPane, "Return", &[Primary, Shift], Global),
            (MovePaneLeft, "", &[], Global),
            (MovePaneRight, "", &[], Global),
            (MovePaneUp, "", &[], Global),
            (MovePaneDown, "", &[], Global),
            (MovePaneToNewTab, "", &[], Global),
            (FocusNextPane, "]", &[Primary, Shift], Global),
            (FocusPreviousPane, "[", &[Primary, Shift], Global),
            (FocusCommandBar, "L", &[Primary, Shift], Global),
            (Settings, ",", &[Primary], Global),
            (Lock, "L", &[Primary, Shift, Alt], Global),
        ]
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn shortcuts() -> Vec<Shortcut> {
    shortcuts_for(std::env::consts::OS)
}

pub fn shortcuts_for(os: &str) -> Vec<Shortcut> {
    defaults(os)
        .iter()
        .map(|&(action, key, modifiers, context)| Shortcut {
            group: action.group(),
            action,
            key: key.to_owned(),
            modifiers: modifiers.to_vec(),
            context,
        })
        .collect()
}

pub(crate) type Shifted = std::collections::HashMap<String, String>;

pub(crate) fn effective(overrides: &Overrides, os: &str, shifted: &Shifted) -> Vec<Shortcut> {
    let mut table = shortcuts_for(os);
    let mut taken: Vec<(ShortcutAction, Keys)> = Vec::new();
    let mut changed = Vec::new();
    for shortcut in &mut table {
        let action = shortcut.action;

        let keys = overrides.get(&action).map(|item| item.as_ref().map(|k| k.for_os(os)));
        match keys.as_ref().map(Option::as_deref) {
            Some(Some(keys)) => {
                let chord = keys.mapped(os, shifted);
                if refusal(action, &chord, os).is_some() {
                    continue;
                }
                if taken.iter().any(|(other, held)| *held == chord && !shared(action, *other)) {
                    shortcut.key.clear();
                } else {
                    (shortcut.key, shortcut.modifiers) = (keys.key.clone(), keys.modifiers.clone());
                    taken.push((action, chord));
                }
            }
            Some(None) => shortcut.key.clear(),
            _ => continue,
        }
        changed.push(action);
    }
    for shortcut in table.iter_mut().filter(|s| !changed.contains(&s.action)) {
        let action = shortcut.action;
        let chord = Keys::of(shortcut).mapped(os, shifted);
        if !shortcut.key.is_empty() && (refusal(action, &chord, os).is_some() || taken.iter().any(|(other, held)| *held == chord && !shared(action, *other))) {
            shortcut.key.clear();
        } else if !shortcut.key.is_empty() {
            taken.push((action, chord));
        }
    }
    for shortcut in table.iter_mut().filter(|s| s.key.is_empty()) {
        shortcut.modifiers.clear();
    }
    table
}

fn shared(action: ShortcutAction, other: ShortcutAction) -> bool {
    SHARED.contains(&(action, other)) || SHARED.contains(&(other, action))
}

pub(crate) fn check(table: &[Shortcut], action: ShortcutAction, keys: &Keys, os: &str, shifted: &Shifted) -> Result<Vec<ShortcutAction>, Text> {
    if keys.key.is_empty() {
        return Ok(Vec::new());
    }
    let keys = keys.mapped(os, shifted);
    if let Some(reason) = refusal(action, &keys, os) {
        return Err(reason);
    }
    Ok(table
        .iter()
        .filter(|s| s.action != action && !shared(action, s.action) && Keys::of(s).mapped(os, shifted) == keys)
        .map(|s| s.action)
        .collect())
}

pub(crate) fn assign(overrides: &mut Overrides, action: ShortcutAction, keys: Option<Keys>) {
    let default = shortcuts().iter().find(|s| s.action == action).map(Keys::of);
    if keys.is_some() && keys == default {
        overrides.remove(&action);
    } else {
        overrides.insert(action, keys);
    }
}

fn refusal(action: ShortcutAction, keys: &Keys, os: &str) -> Option<Text> {
    let function = (1..=20).any(|n| keys.key == format!("F{n}"));
    let mut chars = keys.key.chars();
    let single = matches!((chars.next(), chars.next()), (Some(c), None)
        if !c.is_control() && !c.is_whitespace() && !c.is_lowercase() && !('\u{E000}'..='\u{F8FF}').contains(&c));
    if !function && !single && !NAMED.contains(&keys.key.as_str()) {
        return Some(Text::new("settings-shortcut-key"));
    }
    let keys = keys.for_os(os);
    let control_symbol = matches!(keys.key.as_str(), "Space" | "@" | "^" | "_");
    if os != "macos"
        && match keys.modifiers.as_slice() {
            [Modifier::Primary] => control_symbol || single && keys.key.starts_with(char::is_alphabetic) || matches!(keys.key.as_str(), "[" | "]" | "\\" | "/"),
            [Modifier::Primary, Modifier::Shift] => control_symbol,
            _ => false,
        }
    {
        return Some(Text::new("settings-shortcut-terminal"));
    }
    let settings = action == ShortcutAction::Settings && keys.key == ",";
    if !settings && reserved(os).iter().any(|&(key, modifiers)| key == keys.key && modifiers == keys.modifiers) {
        return Some(Text::new("settings-shortcut-reserved"));
    }
    let held = keys.modifiers.iter().any(|m| matches!(m, Modifier::Primary | Modifier::Control));
    (!function && !held).then(|| Text::new("settings-shortcut-modifier"))
}

#[derive(Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum RecordKey {
    Cancel,
    Ignore,
    Clear,
    Check,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn record_key(key: &str, bare: bool, conflict: bool) -> RecordKey {
    if bare && key == "escape" {
        RecordKey::Cancel
    } else if conflict {
        RecordKey::Ignore
    } else if bare && matches!(key, "delete" | "backspace") {
        RecordKey::Clear
    } else {
        RecordKey::Check
    }
}

#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ShortcutSection {
    pub id: ShortcutGroup,
    pub title: String,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn shortcut_sections() -> Vec<ShortcutSection> {
    SHORTCUT_SECTIONS
        .into_iter()
        .map(|(id, title)| ShortcutSection { id, title: title.into() })
        .collect()
}
pub const SHORTCUT_SECTIONS: [(ShortcutGroup, &str); 4] = [
    (ShortcutGroup::Window, "ui-shortcut-window"),
    (ShortcutGroup::Zoom, "ui-shortcut-zoom"),
    (ShortcutGroup::Terminal, "ui-settings-terminal"),
    (ShortcutGroup::Panes, "ui-shortcut-panes"),
];
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn shortcuts_changed(table: &[Shortcut], defaults: &[Shortcut]) -> bool {
    table.iter().any(|key| !defaults.contains(key))
}

#[cfg(test)]
mod tests {
    use super::*;
    use Modifier::{Alt, Control, Primary, Shift};
    use ShortcutAction::*;
    use std::collections::HashSet;

    #[test]
    fn mac_defaults_unchanged() {
        use ShortcutContext::{Global, Terminal};
        let expected: &[(ShortcutAction, &str, &[Modifier], ShortcutContext)] = &[
            (ToggleSidebar, "B", &[Primary], Global),
            (ToggleBottomPanel, "J", &[Primary], Global),
            (ToggleRightPanel, "B", &[Primary, Alt], Global),
            (ZoomIn, "=", &[Primary], Global),
            (ZoomOut, "-", &[Primary], Global),
            (ZoomReset, "0", &[Primary], Global),
            (TerminalZoomIn, "=", &[Primary], Terminal),
            (TerminalZoomOut, "-", &[Primary], Terminal),
            (TerminalZoomReset, "0", &[Primary], Terminal),
            (PreviousPrompt, "Up", &[Primary], Terminal),
            (NextPrompt, "Down", &[Primary], Terminal),
            (NewConnection, "N", &[Primary], Global),
            #[cfg(feature = "local-terminal")]
            (NewLocalTerminal, "T", &[Primary], Global),
            (ClosePane, "W", &[Primary], Global),
            (CloseTab, "W", &[Primary, Alt], Global),
            (NextTab, "Tab", &[Control], Global),
            (PreviousTab, "Tab", &[Control, Shift], Global),
            (Find, "F", &[Primary], Global),
            (GlobalSearch, "K", &[Primary], Global),
            (SplitRight, "D", &[Primary], Global),
            (SplitDown, "D", &[Primary, Shift], Global),
            (ExpandPane, "Return", &[Primary, Shift], Global),
            (MovePaneLeft, "", &[], Global),
            (MovePaneRight, "", &[], Global),
            (MovePaneUp, "", &[], Global),
            (MovePaneDown, "", &[], Global),
            (MovePaneToNewTab, "", &[], Global),
            (FocusNextPane, "]", &[Primary], Global),
            (FocusPreviousPane, "[", &[Primary], Global),
            (FocusCommandBar, "L", &[Primary], Global),
            (Settings, ",", &[Primary], Global),
            (Lock, "L", &[Control, Primary], Global),
        ];
        assert_eq!(defaults("macos"), expected);
    }

    #[test]
    fn windows_defaults_leave_terminal_keys() {
        let table = defaults("windows");
        let mut seen = std::collections::HashMap::new();
        let mut aliases = 0;
        for &(action, key, mods, context) in table {
            if key.is_empty() {
                continue;
            }
            if context == ShortcutContext::Global && (key.len() == 1 && key.chars().next().unwrap().is_alphabetic() || matches!(key, "[" | "]" | "\\" | "/")) {
                assert!(mods.contains(&Shift) || mods.contains(&Alt));
            }
            if action == Lock {
                assert_eq!(mods, &[Primary, Shift, Alt]);
            }
            assert_eq!(refusal(action, &keys(key, mods), "windows"), None);
            if let Some(other) = seen.insert((key, mods), action) {
                assert!(shared(action, other));
                aliases += 1;
            }
        }
        assert_eq!(aliases, 3);
    }

    #[test]
    fn windows_symbols_and_control_keys() {
        for action in [PreviousPrompt, TerminalZoomOut, Find] {
            for key in ["C", "D", "W", "V"] {
                assert_eq!(
                    refusal(action, &keys(key, &[Control]), "windows"),
                    Some(Text::new("settings-shortcut-terminal"))
                );
            }
        }
    }

    #[test]
    fn windows_registered_control_inputs() {
        let map = [("2", "@"), ("6", "^"), ("-", "_"), ("§", "\\"), ("Ø", "]"), ("£", "["), ("¤", "!")]
            .map(|(a, b)| (a.into(), b.into()))
            .into();
        let overrides = Overrides::from([(CloseTab, Some(keys("¤", &[Primary, Shift]))), (Find, Some(keys("!", &[Primary])))]);
        let table = super::effective(&overrides, "windows", &map);
        assert!(table.iter().find(|s| s.action == Find).unwrap().key.is_empty());
        assert_eq!(super::check(&table, Find, &keys("!", &[Primary]), "windows", &map), Ok(vec![CloseTab]));
        assert_eq!(
            super::check(&table, Find, &keys("Space", &[Primary, Shift]), "windows", &map),
            refused("terminal")
        );
        for action in [Find, PreviousPrompt] {
            for key in ["Space", "@", "[", "\\", "]", "^", "_", "2", "6", "-", "§", "Ø", "£"] {
                let mods = if matches!(key, "2" | "6" | "-" | "§" | "Ø" | "£") {
                    vec![Control, Shift]
                } else {
                    vec![Primary]
                };
                let chord = keys(key, &mods);
                let defaults = shortcuts_for("windows");
                assert_eq!(super::check(&defaults, action, &chord, "windows", &map), refused("terminal"), "{key}");
                assert_eq!(super::effective(&Overrides::from([(action, Some(chord))]), "windows", &map), defaults);
            }
        }
    }

    #[test]
    fn windows_shifted_symbols() {
        let map = [("[", "{"), ("]", "}"), ("1", "!"), ("/", "?")].map(|(a, b)| (a.into(), b.into())).into();
        let overrides = Overrides::from([
            (Find, Some(keys("{", &[Control]))),
            (CloseTab, Some(keys("[", &[Primary, Shift]))),
            (PreviousPrompt, Some(keys("C", &[Primary]))),
        ]);
        let table = super::effective(&overrides, "windows", &map);
        let key = |a| table.iter().find(|s| s.action == a).unwrap().key.as_str();
        assert_eq!((key(CloseTab), key(Find), key(FocusPreviousPane), key(PreviousPrompt)), ("[", "", "", "Up"));
        assert_eq!(
            super::check(&shortcuts_for("windows"), Find, &keys("}", &[Primary]), "windows", &map),
            Ok(vec![FocusNextPane])
        );
        for (key, shifted) in [("[", "{"), ("]", "}"), ("1", "!"), ("/", "?")] {
            assert_eq!(
                keys(key, &[Primary, Shift]).mapped("windows", &map),
                keys(shifted, &[Control]).mapped("windows", &map)
            );
        }
    }

    #[test]
    fn linux_checks_symbols_as_typed() {
        let table = shortcuts_for("linux");
        let check = |key, mods: &[Modifier]| super::check(&table, Find, &keys(key, mods), "linux", &Default::default());
        for (key, mods) in [("]", &[Primary, Shift][..]), ("}", &[Primary])] {
            assert_eq!(check(key, mods), Ok(vec![FocusNextPane]));
        }
        for key in ["2", "6", "-"] {
            assert_eq!(check(key, &[Primary, Shift]), refused("terminal"));
        }
        for (plain, typed) in SYMBOLS[0].chars().zip(SYMBOLS[1].chars()) {
            assert_eq!(shifted_symbol(&plain.to_string()), Some(typed));
            assert_eq!(unshifted_symbol(&typed.to_string()), Some(plain));
        }
        assert_eq!((shifted_symbol("B"), shifted_symbol(""), unshifted_symbol("]")), (None, None, None));
    }

    #[test]
    fn terminal_keys_refused_off_macos() {
        for modifier in [Primary, Control] {
            for key in ["W", "[", "]", "\\", "/"] {
                assert_eq!(refusal(Find, &keys(key, &[modifier]), "windows"), Some(Text::new("settings-shortcut-terminal")));
                assert_eq!(refusal(Find, &keys(key, &[modifier, Shift]), "windows"), None);
                assert_eq!(refusal(Find, &keys(key, &[modifier]), "macos"), None);
            }
        }
        for (key, mods) in [
            ("F4", &[Alt][..]),
            ("Tab", &[Alt]),
            ("Space", &[Alt]),
            ("C", &[Primary, Shift]),
            ("V", &[Control, Shift]),
        ] {
            assert_eq!(refusal(Find, &keys(key, mods), "windows"), Some(Text::new("settings-shortcut-reserved")));
        }
    }

    fn effective(overrides: &Overrides) -> Vec<Shortcut> {
        super::effective(overrides, std::env::consts::OS, &Shifted::new())
    }
    fn check(table: &[Shortcut], action: ShortcutAction, keys: &Keys) -> Result<Vec<ShortcutAction>, Text> {
        super::check(table, action, keys, std::env::consts::OS, &Shifted::new())
    }

    fn keys(key: &str, modifiers: &[Modifier]) -> Keys {
        Keys::new(key.into(), modifiers.to_vec())
    }

    fn refused(id: &'static str) -> Result<Vec<ShortcutAction>, Text> {
        Err(Text::new(match id {
            "key" => "settings-shortcut-key",
            "reserved" => "settings-shortcut-reserved",
            "terminal" => "settings-shortcut-terminal",
            _ => "settings-shortcut-modifier",
        }))
    }

    #[test]
    fn recording_normalizes_symbols_letters_and_named_keys() {
        for (key, named, expected, shifted) in [
            ("k", false, "K", true),
            ("D", false, "D", true),
            ("+", false, if cfg!(target_os = "macos") { "=" } else { "+" }, false),
            ("}", false, "}", false),
            ("я", false, "Я", true),
            ("Tab", true, "Tab", true),
            ("F5", true, "F5", true),
            ("", false, "", false),
        ] {
            let actual = normalize_key(key.into(), named, vec![Shift, Primary, Shift]);
            assert_eq!(actual.key, expected);
            assert_eq!(actual.modifiers, if shifted { vec![Primary, Shift] } else { vec![Primary] });
        }
    }

    #[test]
    fn default_shortcuts_are_unique_and_valid() {
        let all = shortcuts();
        assert_eq!(all.iter().map(|s| s.action).collect::<HashSet<_>>().len(), all.len());
        assert_eq!(shortcut_label_id(NewConnection), "ui-host-new");
        for s in &all {
            let id = shortcut_label_id(s.action);
            assert_ne!(crate::i18n::t(&id), id);
            assert_eq!(check(&all, s.action, &Keys::of(s)), Ok(Vec::new()), "{:?}", s.action);
        }
        assert_eq!(effective(&Overrides::new()), all);
        let mac = cfg!(target_os = "macos");
        let primary = if mac { &[Primary][..] } else { &[Primary, Shift][..] };
        let alt = if mac { &[Primary, Alt][..] } else { &[Primary, Shift, Alt][..] };
        for (action, key, modifiers) in [
            (SplitDown, "D", if mac { &[Primary, Shift][..] } else { alt }),
            (FocusNextPane, "]", primary),
            (ToggleBottomPanel, "J", primary),
            (ToggleRightPanel, "B", alt),
        ] {
            assert!(all.iter().any(|s| s.action == action && s.key == key && s.modifiers == modifiers), "{action:?}");
        }
        let prompt = |action| {
            all.iter()
                .find(|s| s.action == action)
                .map(|s| (s.key.as_str(), s.modifiers.as_slice(), s.context))
        };
        for (action, key, modifiers, context) in [
            (PreviousPrompt, "Up", primary, ShortcutContext::Terminal),
            (NextPrompt, "Down", primary, ShortcutContext::Terminal),
            (FocusCommandBar, "L", primary, ShortcutContext::Global),
            (ExpandPane, "Return", &[Primary, Shift], ShortcutContext::Global),
            (ClosePane, "W", primary, ShortcutContext::Global),
            (CloseTab, "W", alt, ShortcutContext::Global),
            (Lock, "L", if mac { &[Control, Primary][..] } else { alt }, ShortcutContext::Global),
            (MovePaneToNewTab, "", &[], ShortcutContext::Global),
        ] {
            assert_eq!(prompt(action), Some((key, modifiers, context)), "{action:?}");
        }
    }

    #[test]
    fn shortcut_validation_checks_reserved_combinations_conflicts_and_zoom_aliases() {
        let all = shortcuts();
        let checked = |action, key, modifiers: &[Modifier]| check(&all, action, &keys(key, modifiers));
        assert_eq!(checked(Find, "K", &[]), refused("modifier"));
        assert_eq!(checked(Find, "K", &[Shift, Alt]), refused("modifier"));
        assert_eq!(checked(Find, "Return", &[Shift]), refused("modifier"));
        assert_eq!(checked(Find, "F5", &[]), Ok(Vec::new()));
        assert_eq!(checked(Find, "F20", &[Shift]), Ok(Vec::new()));
        assert_eq!(checked(Find, "F21", &[]), refused("key"));
        assert_eq!(checked(Find, "k", &[Primary]), refused("key"));
        assert_eq!(checked(Find, "Escape", &[Primary]), refused("key"));
        assert_eq!(checked(Find, "\u{F704}", &[Primary]), refused("key"));
        assert_eq!(checked(Find, " ", &[Primary]), refused("key"));
        assert_eq!(checked(ToggleSidebar, "=", &[Primary]), Ok(vec![ZoomIn, TerminalZoomIn]));
        assert_eq!(checked(ZoomIn, "-", &[Primary]), Ok(vec![ZoomOut, TerminalZoomOut]));
        assert_eq!(checked(TerminalZoomIn, "=", &[Primary]), Ok(Vec::new()));
        if !cfg!(target_os = "macos") {
            assert_ne!(keys("+", &[Primary]), keys("=", &[Primary]));
            assert_eq!(checked(ToggleSidebar, "+", &[Primary]), Ok(Vec::new()));
            assert_eq!(checked(ToggleSidebar, "J", &[Primary, Shift]), Ok(vec![ToggleBottomPanel]));
            assert_eq!(checked(ToggleSidebar, "L", &[Primary, Shift, Alt]), Ok(vec![Lock]));
            assert_eq!(checked(Find, "Up", &[Primary, Shift]), Ok(vec![PreviousPrompt]));
            return;
        }
        for (key, modifiers) in [("Q", &[Primary][..]), ("H", &[Alt, Primary]), ("Tab", &[Primary]), ("Space", &[Primary])] {
            assert_eq!(checked(Find, key, modifiers), refused("reserved"), "{key}");
        }
        assert_eq!(checked(Find, ",", &[Primary]), refused("reserved"));
        assert_eq!(checked(Settings, ",", &[Primary]), Ok(Vec::new()));
        for (key, modifiers) in [
            ("Q", &[Control, Primary][..]),
            ("Q", &[Shift, Primary]),
            ("Q", &[Alt, Shift, Primary]),
            ("#", &[Primary]),
            ("$", &[Primary]),
            ("%", &[Primary]),
            ("4", &[Shift, Primary]),
            ("$", &[Control, Primary]),
            ("F", &[Control, Primary]),
            ("Space", &[Control, Primary]),
            ("Space", &[Alt, Primary]),
            ("D", &[Alt, Primary]),
        ] {
            assert_eq!(checked(Find, key, modifiers), refused("reserved"), "{key} {modifiers:?}");
        }
        assert_eq!(checked(Find, "Q", &[Control, Shift, Primary]), Ok(Vec::new()));
        assert_eq!(checked(Find, "G", &[Control]), Ok(Vec::new()));
        assert_eq!(checked(Find, "", &[Primary]), Ok(Vec::new()));
        assert_eq!(checked(ToggleSidebar, "J", &[Primary]), Ok(vec![ToggleBottomPanel]));
        assert_eq!(checked(ToggleSidebar, "L", &[Primary, Control]), Ok(vec![Lock]));
        assert_eq!(checked(Find, "Up", &[Primary]), Ok(vec![PreviousPrompt]));
        assert_eq!(checked(Lock, "L", &[Control, Primary]), Ok(Vec::new()));
        let mut overrides = Overrides::new();
        assign(&mut overrides, ToggleBottomPanel, None);
        assert_eq!(check(&effective(&overrides), ToggleSidebar, &keys("J", &[Primary])), Ok(Vec::new()));
        assert_eq!(keys("+", &[Primary]), keys("=", &[Primary]));

        assert_eq!(checked(ToggleSidebar, "+", &[Primary]), Ok(vec![ZoomIn, TerminalZoomIn]));
        let mut overrides = Overrides::new();
        assign(&mut overrides, ZoomIn, Some(keys("+", &[Primary])));
        assert!(overrides.is_empty());
    }

    #[test]
    fn overrides_ignore_invalid_keys_and_resolve_collisions_in_table_order() {
        let mac = cfg!(target_os = "macos");
        let custom = if mac { &[Primary, Control][..] } else { &[Primary, Shift, Alt][..] };
        let primary = if mac { &[Primary][..] } else { &[Primary, Shift][..] };
        let mut overrides = Overrides::new();
        assign(&mut overrides, ToggleSidebar, Some(keys("S", custom)));
        assign(&mut overrides, Lock, None);
        assign(&mut overrides, Find, Some(keys("F", primary)));

        overrides.insert(GlobalSearch, Some(keys("Q", &[Primary])));
        overrides.insert(SplitDown, Some(keys("d", &[Primary])));
        assert!(!overrides.contains_key(&Find));

        let table = effective(&overrides);
        let find = |action| table.iter().find(|s| s.action == action).map(|s| (s.key.as_str(), s.modifiers.as_slice()));
        assert_eq!(find(ToggleSidebar), Some(("S", custom)));
        assert_eq!(find(Lock), Some(("", &[][..])));
        assert_eq!(find(GlobalSearch), Some(("K", primary)));
        assert_eq!(find(SplitDown), Some(("D", if mac { &[Primary, Shift][..] } else { custom })));

        assign(&mut overrides, ToggleSidebar, Some(keys("B", primary)));
        assert!(!overrides.contains_key(&ToggleSidebar));
        overrides.insert(Find, Some(keys("J", primary)));
        overrides.insert(GlobalSearch, Some(keys("J", primary)));
        overrides.insert(SplitRight, Some(keys("=", &[Primary])));
        overrides.insert(ZoomOut, Some(keys("Y", custom)));
        overrides.insert(TerminalZoomOut, Some(keys("Y", custom)));
        let table = effective(&overrides);
        let find = |action| table.iter().find(|s| s.action == action).map(|s| (s.key.as_str(), s.modifiers.as_slice()));
        assert_eq!(find(Find), Some(("J", primary)));
        assert_eq!(find(GlobalSearch), Some(("", &[][..])));
        assert_eq!(find(ToggleBottomPanel), Some(("", &[][..])));
        assert_eq!(find(SplitRight), Some(("=", &[Primary][..])));
        assert_eq!(find(ZoomIn), Some(("", &[][..])));
        assert_eq!(find(TerminalZoomIn), Some(("", &[][..])));
        assert_eq!(find(ZoomOut), Some(("Y", custom)));
        assert_eq!(find(TerminalZoomOut), Some(("Y", custom)));
        for s in &table {
            assert_eq!(check(&table, s.action, &Keys::of(s)), Ok(Vec::new()), "{:?}", s.action);
        }
    }
}
