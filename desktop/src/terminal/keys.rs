//! Map GPUI named keys and Control combinations to core events. Leave Command to shortcuts and
//! printable input to the text handler. Supply named-key text as in KeyEncoding.swift.
//!
//! shortcut: printable keys are sent as text, so the kitty protocol sees no key events for them
//! or releases. Route them through Terminal::key if full key reporting is needed.
//! shortcut: every key is reported at the standard location (GPUI does not tell the keypad apart)
//! until GPUI reports keypad locations.

use gpui_kit::{Keystroke, Modifiers};
use rokan_term::input::{Key, KeyEvent, KeyLocation, KeyState, Mods, NamedKey};

const FUNCTION: [NamedKey; 35] = {
    use NamedKey::*;
    [
        F1, F2, F3, F4, F5, F6, F7, F8, F9, F10, F11, F12, F13, F14, F15, F16, F17, F18, F19, F20, F21, F22, F23, F24, F25, F26, F27, F28, F29, F30, F31, F32,
        F33, F34, F35,
    ]
};

pub(super) fn mods(modifiers: Modifiers) -> Mods {
    let mut mods = Mods::empty();
    mods.set(Mods::SHIFT, modifiers.shift);
    mods.set(Mods::CTRL, modifiers.control);
    mods.set(Mods::ALT, modifiers.alt);
    mods.set(Mods::SUPER, modifiers.platform);
    mods
}

pub fn key_event(keystroke: &Keystroke, held: bool, meta: bool) -> Option<KeyEvent> {
    let modifiers = keystroke.modifiers;
    if modifiers.platform || (modifiers.control && modifiers.alt && keystroke.key_char.is_some()) {
        return None;
    }
    let function = |name: &str| FUNCTION.get(name.strip_prefix('f')?.parse::<usize>().ok()?.checked_sub(1)?).copied();
    let (key, text) = match keystroke.key.as_str() {
        "enter" => (Key::Named(NamedKey::Enter), Some("\r".to_owned())),
        "tab" => (Key::Named(NamedKey::Tab), Some("\t".to_owned())),
        "escape" => (Key::Named(NamedKey::Escape), Some("\u{1b}".to_owned())),
        "backspace" => (Key::Named(NamedKey::Backspace), Some("\u{8}".to_owned())),
        "delete" => (Key::Named(NamedKey::Delete), None),
        "up" => (Key::Named(NamedKey::ArrowUp), None),
        "down" => (Key::Named(NamedKey::ArrowDown), None),
        "left" => (Key::Named(NamedKey::ArrowLeft), None),
        "right" => (Key::Named(NamedKey::ArrowRight), None),
        "home" => (Key::Named(NamedKey::Home), None),
        "end" => (Key::Named(NamedKey::End), None),
        "pageup" => (Key::Named(NamedKey::PageUp), None),
        "pagedown" => (Key::Named(NamedKey::PageDown), None),
        "insert" => (Key::Named(NamedKey::Insert), None),
        name => match function(name) {
            Some(key) => (Key::Named(key), None),
            None if modifiers.alt && meta && !modifiers.control => {
                let ch = match name {
                    "space" => ' ',
                    _ => name.chars().next().filter(|c| name.len() == c.len_utf8())?,
                };
                let text = if modifiers.shift { ch.to_ascii_uppercase() } else { ch };
                (Key::Character(ch.into()), Some(text.into()))
            }
            None if modifiers.control => {
                let ch = if name == "space" {
                    ' '
                } else {
                    name.chars().next().filter(|_| name.len() == 1)?
                };
                let control = match ch.to_ascii_uppercase() {
                    ' ' => Some('\0'),
                    upper @ '@'..='_' => Some(char::from(upper as u8 & 0x1f)),
                    _ => None,
                };
                (Key::Character(ch.into()), control.map(String::from))
            }
            None => return None,
        },
    };
    Some(KeyEvent {
        key_without_mods: key.clone(),
        key,
        location: KeyLocation::Standard,
        mods: mods(modifiers),
        state: KeyState::Pressed,
        repeat: held,
        text,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rokan_term::palette::Palette;
    use rokan_term::session::{Outbound, TermSize, Terminal, TryRecv, outbound_channel};

    #[test]
    fn key_bytes() {
        let (tx, rx) = outbound_channel(64);
        let size = TermSize {
            cols: 20,
            rows: 2,
            cell_width: 8,
            cell_height: 16,
        };
        let terminal = Terminal::new(size, Palette::default(), 0, tx, Box::new(|_| {}));
        let sent = |keystroke: &'static str| {
            let event = key_event(&Keystroke::parse(keystroke).unwrap(), false, true).unwrap();
            assert!(terminal.key(&event), "{keystroke}");
            match rx.try_recv() {
                TryRecv::Msg(Outbound::Bytes(bytes) | Outbound::Text(bytes)) => bytes,
                other => panic!("{keystroke}: {other:?}"),
            }
        };
        assert_eq!(sent("alt-a"), b"\x1ba");
        assert_eq!(key_event(&Keystroke::parse("alt-a").unwrap(), false, false), None);
        let mut altgr = Keystroke::parse("ctrl-alt-q").unwrap();
        altgr.key_char = Some("@".into());
        assert_eq!(key_event(&altgr, false, true), None);
        assert_eq!(sent("ctrl-c"), [0x03]);
        assert_eq!(sent("enter"), b"\r");
        assert_eq!(sent("tab"), b"\t");
        assert_eq!(sent("backspace"), [0x7f]);
        assert_eq!(sent("escape"), [0x1b]);
        assert_eq!(sent("up"), b"\x1b[A");
        assert_eq!(sent("f5"), b"\x1b[15~");
        terminal.feed(b"\x1b[?1h");
        terminal.flush_pending();
        assert_eq!(sent("up"), b"\x1bOA");
        assert_eq!(key_event(&Keystroke::parse("cmd-c").unwrap(), false, true), None);
        assert_eq!(key_event(&Keystroke::parse("a").unwrap(), false, true), None);
        assert_eq!(key_event(&Keystroke::parse("shift-a").unwrap(), false, true), None);
        assert!(key_event(&Keystroke::parse("left").unwrap(), true, true).unwrap().repeat);
    }
}
