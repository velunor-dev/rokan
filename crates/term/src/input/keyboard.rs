//! Key event encoding: text, legacy escape sequences and the kitty keyboard protocol.
//!
//! Adapted from the Alacritty application, `alacritty` 0.17.0, git commit
//! `94e7c8874e526b1e67b349d9ba30ddf81669119e` (Apache-2.0): `Processor::key_input`,
//! `key_release`, `alt_send_esc`, `is_modifier_key`, `should_build_sequence`, `build_sequence`,
//! `SequenceBuilder` and `is_control_character` from `alacritty/src/input/keyboard.rs`, the
//! `Action::Esc` entries of `default_key_bindings` and the macOS `platform_key_bindings` from
//! `alacritty/src/config/bindings.rs`, and winit 0.30's `NamedKey::to_text`.
//!
//! Use KeyEvent and only escape bindings here. Super+K belongs to the view with other
//! shortcuts. The view removes ALT when Option composes text. Preserve the Text/Bytes
//! distinction from session.rs so transcoding never changes control sequences.

use std::borrow::Cow;

use super::{Key, KeyEvent, KeyLocation, KeyState, Mods, NamedKey};
use crate::session::Outbound;
use crate::term::TermMode;

struct Binding {
    key: NamedKey,
    numpad: bool,
    mods: Mods,
    mode: TermMode,
    notmode: TermMode,
    esc: &'static str,
}

const LEGACY: TermMode = TermMode::REPORT_ALL_KEYS_AS_ESC.union(TermMode::DISAMBIGUATE_ESC_CODES);

const fn bind(key: NamedKey, mods: Mods, mode: TermMode, notmode: TermMode, esc: &'static str) -> Binding {
    Binding {
        key,
        numpad: false,
        mods,
        mode,
        notmode,
        esc,
    }
}

const BINDINGS: &[Binding] = &[
    bind(NamedKey::Home, Mods::empty(), TermMode::APP_CURSOR, TermMode::empty(), "\x1bOH"),
    bind(NamedKey::End, Mods::empty(), TermMode::APP_CURSOR, TermMode::empty(), "\x1bOF"),
    bind(NamedKey::ArrowUp, Mods::empty(), TermMode::APP_CURSOR, TermMode::empty(), "\x1bOA"),
    bind(NamedKey::ArrowDown, Mods::empty(), TermMode::APP_CURSOR, TermMode::empty(), "\x1bOB"),
    bind(NamedKey::ArrowRight, Mods::empty(), TermMode::APP_CURSOR, TermMode::empty(), "\x1bOC"),
    bind(NamedKey::ArrowLeft, Mods::empty(), TermMode::APP_CURSOR, TermMode::empty(), "\x1bOD"),
    bind(NamedKey::F1, Mods::empty(), TermMode::empty(), LEGACY, "\x1bOP"),
    bind(NamedKey::F2, Mods::empty(), TermMode::empty(), LEGACY, "\x1bOQ"),
    bind(NamedKey::F3, Mods::empty(), TermMode::empty(), LEGACY, "\x1bOR"),
    bind(NamedKey::F4, Mods::empty(), TermMode::empty(), LEGACY, "\x1bOS"),
    bind(NamedKey::Tab, Mods::SHIFT, TermMode::empty(), LEGACY, "\x1b[Z"),
    bind(NamedKey::Tab, Mods::SHIFT.union(Mods::ALT), TermMode::empty(), LEGACY, "\x1b\x1b[Z"),
    bind(NamedKey::Backspace, Mods::empty(), TermMode::empty(), TermMode::REPORT_ALL_KEYS_AS_ESC, "\x7f"),
    bind(NamedKey::Backspace, Mods::ALT, TermMode::empty(), LEGACY, "\x1b\x7f"),
    bind(NamedKey::Backspace, Mods::SHIFT, TermMode::empty(), LEGACY, "\x7f"),
    Binding {
        numpad: true,
        ..bind(NamedKey::Enter, Mods::empty(), TermMode::empty(), LEGACY, "\n")
    },
    bind(NamedKey::Insert, Mods::SHIFT, TermMode::empty(), TermMode::empty(), "\x1b[2;2~"),
];

impl NamedKey {
    fn to_text(self) -> Option<&'static str> {
        match self {
            NamedKey::Enter => Some("\r"),
            NamedKey::Backspace => Some("\x08"),
            NamedKey::Tab => Some("\t"),
            NamedKey::Space => Some(" "),
            NamedKey::Escape => Some("\x1b"),
            _ => None,
        }
    }
}

pub(super) fn encode(key: &KeyEvent, mode: TermMode) -> (Outbound, bool) {
    let text = key.text.as_deref().unwrap_or_default();

    if key.state == KeyState::Released {
        return (Outbound::Bytes(key_release(key, text, mode)), false);
    }

    if let Some(binding) = binding(key, mode) {
        return (Outbound::Bytes(binding.esc.as_bytes().to_vec()), true);
    }

    let mods = if alt_send_esc(key, text) { key.mods } else { key.mods - Mods::ALT };

    let msg = if should_build_sequence(key, text, mode, mods) {
        Outbound::Bytes(build_sequence(key, mods, mode))
    } else {
        let mut bytes = Vec::with_capacity(text.len() + 1);
        if mods.contains(Mods::ALT) {
            bytes.push(b'\x1b');
        }

        bytes.extend_from_slice(text.as_bytes());
        if text.is_empty() || is_control_character(text) {
            Outbound::Bytes(bytes)
        } else {
            Outbound::Text(bytes)
        }
    };

    (msg, !is_modifier_key(key))
}

fn binding(key: &KeyEvent, mode: TermMode) -> Option<&'static Binding> {
    let Key::Named(named) = key.key else {
        return None;
    };
    BINDINGS.iter().find(|binding| {
        binding.key == named
            && (!binding.numpad || key.location == KeyLocation::Numpad)
            && binding.mods == key.mods
            && mode.contains(binding.mode)
            && !mode.intersects(binding.notmode)
    })
}

fn key_release(key: &KeyEvent, text: &str, mode: TermMode) -> Vec<u8> {
    if !mode.contains(TermMode::REPORT_EVENT_TYPES) {
        return Vec::new();
    }

    let mods = if alt_send_esc(key, text) { key.mods } else { key.mods - Mods::ALT };

    match key.key {
        Key::Named(NamedKey::Enter | NamedKey::Tab | NamedKey::Backspace) if !mode.contains(TermMode::REPORT_ALL_KEYS_AS_ESC) => Vec::new(),
        _ => build_sequence(key, mods, mode),
    }
}

fn alt_send_esc(key: &KeyEvent, text: &str) -> bool {
    let alt = key.mods.contains(Mods::ALT);
    match key.key {
        Key::Named(_) => alt,
        Key::Character(_) => alt && text.chars().count() == 1,
    }
}

fn is_modifier_key(key: &KeyEvent) -> bool {
    matches!(key.key, Key::Named(NamedKey::Shift | NamedKey::Control | NamedKey::Alt | NamedKey::Super))
}

fn should_build_sequence(key: &KeyEvent, text: &str, mode: TermMode, mods: Mods) -> bool {
    if mode.contains(TermMode::REPORT_ALL_KEYS_AS_ESC) {
        return true;
    }

    let disambiguate = mode.contains(TermMode::DISAMBIGUATE_ESC_CODES)
        && (key.key == Key::Named(NamedKey::Escape)
            || key.location == KeyLocation::Numpad
            || (!mods.is_empty() && (mods != Mods::SHIFT || matches!(key.key, Key::Named(NamedKey::Tab | NamedKey::Enter | NamedKey::Backspace)))));

    match key.key {
        _ if disambiguate => true,
        Key::Named(named) => named.to_text().is_none(),
        _ => text.is_empty(),
    }
}

fn build_sequence(key: &KeyEvent, mods: Mods, mode: TermMode) -> Vec<u8> {
    let mut modifiers = mods.into();

    let kitty_seq = mode.intersects(TermMode::REPORT_ALL_KEYS_AS_ESC | TermMode::DISAMBIGUATE_ESC_CODES | TermMode::REPORT_EVENT_TYPES);

    let kitty_encode_all = mode.contains(TermMode::REPORT_ALL_KEYS_AS_ESC);
    let kitty_event_type = mode.contains(TermMode::REPORT_EVENT_TYPES) && (key.repeat || key.state == KeyState::Released);

    let context = SequenceBuilder {
        mode,
        modifiers,
        kitty_seq,
        kitty_encode_all,
        kitty_event_type,
    };

    let associated_text = key
        .text
        .as_deref()
        .filter(|text| mode.contains(TermMode::REPORT_ASSOCIATED_TEXT) && key.state != KeyState::Released && !text.is_empty() && !is_control_character(text));

    let sequence_base = context
        .try_build_numpad(key)
        .or_else(|| context.try_build_named_kitty(key))
        .or_else(|| context.try_build_named_normal(key, associated_text.is_some()))
        .or_else(|| context.try_build_control_char_or_mod(key, &mut modifiers))
        .or_else(|| context.try_build_textual(key, associated_text));

    let (payload, terminator) = match sequence_base {
        Some(SequenceBase { payload, terminator }) => (payload, terminator),
        _ => return Vec::new(),
    };

    let mut payload = format!("\x1b[{payload}");

    if kitty_event_type || !modifiers.is_empty() || associated_text.is_some() {
        payload.push_str(&format!(";{}", modifiers.encode_esc_sequence()));
    }

    if kitty_event_type {
        payload.push(':');
        let event_type = match key.state {
            _ if key.repeat => '2',
            KeyState::Pressed => '1',
            KeyState::Released => '3',
        };
        payload.push(event_type);
    }

    if let Some(text) = associated_text {
        let mut codepoints = text.chars().map(u32::from);
        if let Some(codepoint) = codepoints.next() {
            payload.push_str(&format!(";{codepoint}"));
        }
        for codepoint in codepoints {
            payload.push_str(&format!(":{codepoint}"));
        }
    }

    payload.push(terminator.encode_esc_sequence());

    payload.into_bytes()
}

struct SequenceBuilder {
    mode: TermMode,
    kitty_seq: bool,
    kitty_encode_all: bool,
    kitty_event_type: bool,
    modifiers: SequenceModifiers,
}

impl SequenceBuilder {
    fn try_build_textual(&self, key: &KeyEvent, associated_text: Option<&str>) -> Option<SequenceBase> {
        let character = match &key.key {
            Key::Character(character) if self.kitty_seq => character,
            _ => return None,
        };

        if character.chars().count() == 1 {
            let shift = self.modifiers.contains(SequenceModifiers::SHIFT);

            let ch = character.chars().next().unwrap();
            let unshifted_ch = if shift { ch.to_lowercase().next().unwrap() } else { ch };

            let alternate_key_code = u32::from(ch);
            let mut unicode_key_code = u32::from(unshifted_ch);

            if shift
                && alternate_key_code == unicode_key_code
                && let Key::Character(unmodded) = &key.key_without_mods
            {
                unicode_key_code = u32::from(unmodded.chars().next().unwrap_or(unshifted_ch));
            }

            let payload = if self.mode.contains(TermMode::REPORT_ALTERNATE_KEYS) && alternate_key_code != unicode_key_code {
                format!("{unicode_key_code}:{alternate_key_code}")
            } else {
                unicode_key_code.to_string()
            };

            Some(SequenceBase::new(payload.into(), SequenceTerminator::Kitty))
        } else if self.kitty_encode_all && associated_text.is_some() {
            Some(SequenceBase::new("0".into(), SequenceTerminator::Kitty))
        } else {
            None
        }
    }

    fn try_build_numpad(&self, key: &KeyEvent) -> Option<SequenceBase> {
        if !self.kitty_seq || key.location != KeyLocation::Numpad {
            return None;
        }

        let base = match &key.key {
            Key::Character(character) => match character.as_str() {
                "0" => "57399",
                "1" => "57400",
                "2" => "57401",
                "3" => "57402",
                "4" => "57403",
                "5" => "57404",
                "6" => "57405",
                "7" => "57406",
                "8" => "57407",
                "9" => "57408",
                "." => "57409",
                "/" => "57410",
                "*" => "57411",
                "-" => "57412",
                "+" => "57413",
                "=" => "57415",
                _ => return None,
            },
            Key::Named(named) => match named {
                NamedKey::Enter => "57414",
                NamedKey::ArrowLeft => "57417",
                NamedKey::ArrowRight => "57418",
                NamedKey::ArrowUp => "57419",
                NamedKey::ArrowDown => "57420",
                NamedKey::PageUp => "57421",
                NamedKey::PageDown => "57422",
                NamedKey::Home => "57423",
                NamedKey::End => "57424",
                NamedKey::Insert => "57425",
                NamedKey::Delete => "57426",
                _ => return None,
            },
        };

        Some(SequenceBase::new(base.into(), SequenceTerminator::Kitty))
    }

    fn try_build_named_kitty(&self, key: &KeyEvent) -> Option<SequenceBase> {
        let named = match key.key {
            Key::Named(named) if self.kitty_seq => named,
            _ => return None,
        };

        let (base, terminator) = match named {
            NamedKey::F3 => ("13", SequenceTerminator::Normal('~')),
            NamedKey::F13 => ("57376", SequenceTerminator::Kitty),
            NamedKey::F14 => ("57377", SequenceTerminator::Kitty),
            NamedKey::F15 => ("57378", SequenceTerminator::Kitty),
            NamedKey::F16 => ("57379", SequenceTerminator::Kitty),
            NamedKey::F17 => ("57380", SequenceTerminator::Kitty),
            NamedKey::F18 => ("57381", SequenceTerminator::Kitty),
            NamedKey::F19 => ("57382", SequenceTerminator::Kitty),
            NamedKey::F20 => ("57383", SequenceTerminator::Kitty),
            NamedKey::F21 => ("57384", SequenceTerminator::Kitty),
            NamedKey::F22 => ("57385", SequenceTerminator::Kitty),
            NamedKey::F23 => ("57386", SequenceTerminator::Kitty),
            NamedKey::F24 => ("57387", SequenceTerminator::Kitty),
            NamedKey::F25 => ("57388", SequenceTerminator::Kitty),
            NamedKey::F26 => ("57389", SequenceTerminator::Kitty),
            NamedKey::F27 => ("57390", SequenceTerminator::Kitty),
            NamedKey::F28 => ("57391", SequenceTerminator::Kitty),
            NamedKey::F29 => ("57392", SequenceTerminator::Kitty),
            NamedKey::F30 => ("57393", SequenceTerminator::Kitty),
            NamedKey::F31 => ("57394", SequenceTerminator::Kitty),
            NamedKey::F32 => ("57395", SequenceTerminator::Kitty),
            NamedKey::F33 => ("57396", SequenceTerminator::Kitty),
            NamedKey::F34 => ("57397", SequenceTerminator::Kitty),
            NamedKey::F35 => ("57398", SequenceTerminator::Kitty),
            NamedKey::ScrollLock => ("57359", SequenceTerminator::Kitty),
            NamedKey::PrintScreen => ("57361", SequenceTerminator::Kitty),
            NamedKey::Pause => ("57362", SequenceTerminator::Kitty),
            NamedKey::ContextMenu => ("57363", SequenceTerminator::Kitty),
            NamedKey::MediaPlay => ("57428", SequenceTerminator::Kitty),
            NamedKey::MediaPause => ("57429", SequenceTerminator::Kitty),
            NamedKey::MediaPlayPause => ("57430", SequenceTerminator::Kitty),
            NamedKey::MediaStop => ("57432", SequenceTerminator::Kitty),
            NamedKey::MediaFastForward => ("57433", SequenceTerminator::Kitty),
            NamedKey::MediaRewind => ("57434", SequenceTerminator::Kitty),
            NamedKey::MediaTrackNext => ("57435", SequenceTerminator::Kitty),
            NamedKey::MediaTrackPrevious => ("57436", SequenceTerminator::Kitty),
            NamedKey::MediaRecord => ("57437", SequenceTerminator::Kitty),
            NamedKey::AudioVolumeDown => ("57438", SequenceTerminator::Kitty),
            NamedKey::AudioVolumeUp => ("57439", SequenceTerminator::Kitty),
            NamedKey::AudioVolumeMute => ("57440", SequenceTerminator::Kitty),
            _ => return None,
        };

        Some(SequenceBase::new(base.into(), terminator))
    }

    fn try_build_named_normal(&self, key: &KeyEvent, has_associated_text: bool) -> Option<SequenceBase> {
        let named = match key.key {
            Key::Named(named) => named,
            _ => return None,
        };

        let one_based = if self.modifiers.is_empty() && !self.kitty_event_type && !has_associated_text {
            ""
        } else {
            "1"
        };
        let (base, terminator) = match named {
            NamedKey::PageUp => ("5", SequenceTerminator::Normal('~')),
            NamedKey::PageDown => ("6", SequenceTerminator::Normal('~')),
            NamedKey::Insert => ("2", SequenceTerminator::Normal('~')),
            NamedKey::Delete => ("3", SequenceTerminator::Normal('~')),
            NamedKey::Home => (one_based, SequenceTerminator::Normal('H')),
            NamedKey::End => (one_based, SequenceTerminator::Normal('F')),
            NamedKey::ArrowLeft => (one_based, SequenceTerminator::Normal('D')),
            NamedKey::ArrowRight => (one_based, SequenceTerminator::Normal('C')),
            NamedKey::ArrowUp => (one_based, SequenceTerminator::Normal('A')),
            NamedKey::ArrowDown => (one_based, SequenceTerminator::Normal('B')),
            NamedKey::F1 => (one_based, SequenceTerminator::Normal('P')),
            NamedKey::F2 => (one_based, SequenceTerminator::Normal('Q')),
            NamedKey::F3 => (one_based, SequenceTerminator::Normal('R')),
            NamedKey::F4 => (one_based, SequenceTerminator::Normal('S')),
            NamedKey::F5 => ("15", SequenceTerminator::Normal('~')),
            NamedKey::F6 => ("17", SequenceTerminator::Normal('~')),
            NamedKey::F7 => ("18", SequenceTerminator::Normal('~')),
            NamedKey::F8 => ("19", SequenceTerminator::Normal('~')),
            NamedKey::F9 => ("20", SequenceTerminator::Normal('~')),
            NamedKey::F10 => ("21", SequenceTerminator::Normal('~')),
            NamedKey::F11 => ("23", SequenceTerminator::Normal('~')),
            NamedKey::F12 => ("24", SequenceTerminator::Normal('~')),
            NamedKey::F13 => ("25", SequenceTerminator::Normal('~')),
            NamedKey::F14 => ("26", SequenceTerminator::Normal('~')),
            NamedKey::F15 => ("28", SequenceTerminator::Normal('~')),
            NamedKey::F16 => ("29", SequenceTerminator::Normal('~')),
            NamedKey::F17 => ("31", SequenceTerminator::Normal('~')),
            NamedKey::F18 => ("32", SequenceTerminator::Normal('~')),
            NamedKey::F19 => ("33", SequenceTerminator::Normal('~')),
            NamedKey::F20 => ("34", SequenceTerminator::Normal('~')),
            _ => return None,
        };

        Some(SequenceBase::new(base.into(), terminator))
    }

    fn try_build_control_char_or_mod(&self, key: &KeyEvent, mods: &mut SequenceModifiers) -> Option<SequenceBase> {
        if !self.kitty_encode_all && !self.kitty_seq {
            return None;
        }

        let named = match key.key {
            Key::Named(named) => named,
            _ => return None,
        };

        let base = match named {
            NamedKey::Tab => "9",
            NamedKey::Enter => "13",
            NamedKey::Escape => "27",
            NamedKey::Space => "32",
            NamedKey::Backspace => "127",
            _ => "",
        };

        if !self.kitty_encode_all && base.is_empty() {
            return None;
        }

        let base = match (named, key.location) {
            (NamedKey::Shift, KeyLocation::Left) => "57441",
            (NamedKey::Control, KeyLocation::Left) => "57442",
            (NamedKey::Alt, KeyLocation::Left) => "57443",
            (NamedKey::Super, KeyLocation::Left) => "57444",
            (NamedKey::Hyper, KeyLocation::Left) => "57445",
            (NamedKey::Meta, KeyLocation::Left) => "57446",
            (NamedKey::Shift, _) => "57447",
            (NamedKey::Control, _) => "57448",
            (NamedKey::Alt, _) => "57449",
            (NamedKey::Super, _) => "57450",
            (NamedKey::Hyper, _) => "57451",
            (NamedKey::Meta, _) => "57452",
            (NamedKey::CapsLock, _) => "57358",
            (NamedKey::NumLock, _) => "57360",
            _ => base,
        };

        let press = key.state == KeyState::Pressed;
        match named {
            NamedKey::Shift => mods.set(SequenceModifiers::SHIFT, press),
            NamedKey::Control => mods.set(SequenceModifiers::CONTROL, press),
            NamedKey::Alt => mods.set(SequenceModifiers::ALT, press),
            NamedKey::Super => mods.set(SequenceModifiers::SUPER, press),
            _ => (),
        }

        if base.is_empty() {
            None
        } else {
            Some(SequenceBase::new(base.into(), SequenceTerminator::Kitty))
        }
    }
}

struct SequenceBase {
    payload: Cow<'static, str>,
    terminator: SequenceTerminator,
}

impl SequenceBase {
    fn new(payload: Cow<'static, str>, terminator: SequenceTerminator) -> Self {
        Self { payload, terminator }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SequenceTerminator {
    Normal(char),
    Kitty,
}

impl SequenceTerminator {
    fn encode_esc_sequence(self) -> char {
        match self {
            SequenceTerminator::Normal(char) => char,
            SequenceTerminator::Kitty => 'u',
        }
    }
}

bitflags::bitflags! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    struct SequenceModifiers : u8 {
        const SHIFT   = 0b0000_0001;
        const ALT     = 0b0000_0010;
        const CONTROL = 0b0000_0100;
        const SUPER   = 0b0000_1000;
    }
}

impl SequenceModifiers {
    fn encode_esc_sequence(self) -> u8 {
        self.bits() + 1
    }
}

impl From<Mods> for SequenceModifiers {
    fn from(mods: Mods) -> Self {
        let mut modifiers = Self::empty();
        modifiers.set(Self::SHIFT, mods.contains(Mods::SHIFT));
        modifiers.set(Self::ALT, mods.contains(Mods::ALT));
        modifiers.set(Self::CONTROL, mods.contains(Mods::CTRL));
        modifiers.set(Self::SUPER, mods.contains(Mods::SUPER));
        modifiers
    }
}

fn is_control_character(text: &str) -> bool {
    let codepoint = text.bytes().next().unwrap();
    text.len() == 1 && (codepoint < 0x20 || (0x7f..=0x9f).contains(&codepoint))
}
