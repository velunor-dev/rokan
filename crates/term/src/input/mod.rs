//! Encode terminal input for the outbound channel.
//!
//! Adapted from the Alacritty application, `alacritty` 0.17.0, git commit
//! `94e7c8874e526b1e67b349d9ba30ddf81669119e` (Apache-2.0). `keyboard.rs` and `mouse.rs` name their
//! upstream sources. Here, `paste_bytes` follows `ActionContext::paste` and `start_input` follows
//! `on_terminal_input_start` in `alacritty/src/event.rs`; `text` follows the `Ime::Commit` handler
//! there, which uses bracketed paste only for more than one character; `focus` follows
//! `Processor::on_focus_change` in `alacritty/src/input/mod.rs`.
//!
//! Encode under the terminal lock and send after unlocking (session.rs). Call from one view
//! thread since concurrent sends can reorder. Keep paste wrappers and command lines including
//! Return atomic so the queue cannot accept a prefix. User input counts toward typed even on
//! queue rejection or an unencoded non-modifier press. Programmatic insert does not count.
//!
//! Keep NamedKey numbering and Mods bits synchronized with the C header. The view resolves
//! Option as Alt or composed text and supplies modified text even for textual named keys.

mod keyboard;
mod mouse;

pub(crate) use mouse::Mouse;

use std::sync::atomic::Ordering;

use crate::grid::Scroll;
use crate::session::{Inner, Outbound, Terminal};
use crate::term::TermMode;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyEvent {
    pub key: Key,
    pub location: KeyLocation,
    pub mods: Mods,
    pub state: KeyState,
    pub repeat: bool,
    pub text: Option<String>,
    pub key_without_mods: Key,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Key {
    Named(NamedKey),
    Character(String),
}

macro_rules! named_keys {
    ($($name:ident = $value:literal,)*) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        #[repr(u32)]
        pub enum NamedKey {
            $($name = $value,)*
        }

        impl NamedKey {
            pub const ALL: &[NamedKey] = &[$(NamedKey::$name,)*];
        }
    };
}

named_keys! {
    Alt = 1,
    ArrowDown = 2,
    ArrowLeft = 3,
    ArrowRight = 4,
    ArrowUp = 5,
    AudioVolumeDown = 6,
    AudioVolumeMute = 7,
    AudioVolumeUp = 8,
    Backspace = 9,
    CapsLock = 10,
    ContextMenu = 11,
    Control = 12,
    Copy = 13,
    Delete = 14,
    End = 15,
    Enter = 16,
    Escape = 17,
    F1 = 18,
    F10 = 19,
    F11 = 20,
    F12 = 21,
    F13 = 22,
    F14 = 23,
    F15 = 24,
    F16 = 25,
    F17 = 26,
    F18 = 27,
    F19 = 28,
    F2 = 29,
    F20 = 30,
    F21 = 31,
    F22 = 32,
    F23 = 33,
    F24 = 34,
    F25 = 35,
    F26 = 36,
    F27 = 37,
    F28 = 38,
    F29 = 39,
    F3 = 40,
    F30 = 41,
    F31 = 42,
    F32 = 43,
    F33 = 44,
    F34 = 45,
    F35 = 46,
    F4 = 47,
    F5 = 48,
    F6 = 49,
    F7 = 50,
    F8 = 51,
    F9 = 52,
    Home = 53,
    Hyper = 54,
    Insert = 55,
    MediaFastForward = 56,
    MediaPause = 57,
    MediaPlay = 58,
    MediaPlayPause = 59,
    MediaRecord = 60,
    MediaRewind = 61,
    MediaStop = 62,
    MediaTrackNext = 63,
    MediaTrackPrevious = 64,
    Meta = 65,
    NumLock = 66,
    PageDown = 67,
    PageUp = 68,
    Paste = 69,
    Pause = 70,
    PrintScreen = 71,
    ScrollLock = 72,
    Shift = 73,
    Space = 74,
    Super = 75,
    Tab = 76,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyLocation {
    Standard,
    Left,
    Right,
    Numpad,
}

bitflags::bitflags! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct Mods: u8 {
        const SHIFT = 1;
        const CTRL = 2;
        const ALT = 4;
        const SUPER = 8;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyState {
    Pressed,
    Released,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MouseEvent {
    pub button: MouseButton,
    pub action: MouseAction,
    pub col: u16,
    pub row: u16,
    pub mods: Mods,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Middle,
    Right,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseAction {
    Press,
    Release,
    Move,
}

impl Terminal {
    pub fn key(&self, event: &KeyEvent) -> bool {
        self.write(|inner| {
            let (msg, starts_input) = keyboard::encode(event, *inner.term.mode());
            if starts_input {
                self.user_input(inner);
            }
            msg
        })
    }

    pub fn text(&self, text: &str) -> bool {
        self.write_paste(text, text.chars().count() > 1)
    }

    pub fn paste(&self, text: &str) -> bool {
        self.write_paste(text, true)
    }

    pub fn insert(&self, text: &str) -> bool {
        self.write(|inner| {
            self.start_input(inner);
            Outbound::Text(paste_bytes(text, true, *inner.term.mode()))
        })
    }

    pub fn typed(&self) -> u64 {
        self.typed.load(Ordering::Relaxed)
    }

    pub fn line(&self, text: &str) -> bool {
        let enter = KeyEvent {
            key: Key::Named(NamedKey::Enter),
            location: KeyLocation::Standard,
            mods: Mods::empty(),
            state: KeyState::Pressed,
            repeat: false,
            text: Some("\r".into()),
            key_without_mods: Key::Named(NamedKey::Enter),
        };
        self.write(|inner| {
            self.user_input(inner);
            let mode = *inner.term.mode();
            let mut bytes = if text.is_empty() { Vec::new() } else { paste_bytes(text, true, mode) };
            if let (Outbound::Bytes(enter) | Outbound::Text(enter), _) = keyboard::encode(&enter, mode) {
                bytes.extend(enter);
            }
            Outbound::Text(bytes)
        })
    }

    pub fn focus(&self, focused: bool) {
        self.write(|inner| {
            if !inner.term.mode().contains(TermMode::FOCUS_IN_OUT) {
                return Outbound::Bytes(Vec::new());
            }
            let msg: &[u8] = if focused { b"\x1b[I" } else { b"\x1b[O" };
            Outbound::Bytes(msg.to_vec())
        });
    }

    pub fn mouse(&self, event: &MouseEvent) -> bool {
        self.write(|inner| {
            if inner.replaying {
                return Outbound::Bytes(Vec::new());
            }
            let Inner { term, mouse, .. } = inner;
            Outbound::Bytes(mouse.input(term, event).unwrap_or_default())
        })
    }

    pub fn wheel(&self, lines: i32, col: u16, row: u16, mods: Mods) {
        self.write(|inner| {
            if inner.replaying {
                return Outbound::Bytes(Vec::new());
            }
            let offset = inner.term.grid().display_offset();
            let Inner { term, mouse, .. } = &mut *inner;
            let bytes = mouse.wheel(term, lines, col, row, mods);
            if inner.term.grid().display_offset() != offset {
                self.publish(inner);
            }
            Outbound::Bytes(bytes)
        });
    }

    fn write_paste(&self, text: &str, bracketed: bool) -> bool {
        self.write(|inner| {
            self.user_input(inner);
            Outbound::Text(paste_bytes(text, bracketed, *inner.term.mode()))
        })
    }

    fn user_input(&self, inner: &mut Inner) {
        self.typed.fetch_add(1, Ordering::Relaxed);
        self.start_input(inner);
    }

    fn start_input(&self, inner: &mut Inner) {
        let selected = inner.term.selection.take().is_some();
        let scrolled = inner.term.grid().display_offset() != 0;
        if scrolled {
            inner.term.scroll_display(Scroll::Bottom);
        }
        if selected || scrolled {
            self.publish(inner);
        }
    }

    fn write(&self, encode: impl FnOnce(&mut Inner) -> Outbound) -> bool {
        let (msg, actions) = {
            let mut inner = self.inner.lock();
            if self.is_closed() {
                return false;
            }
            let msg = encode(&mut inner);
            (msg, inner.actions())
        };
        let sent = matches!(&msg, Outbound::Bytes(bytes) | Outbound::Text(bytes) if !bytes.is_empty()) && self.send(msg).is_ok();
        self.dispatch(actions);
        sent
    }
}

fn paste_bytes(text: &str, bracketed: bool, mode: TermMode) -> Vec<u8> {
    if bracketed && mode.contains(TermMode::BRACKETED_PASTE) {
        let filtered = text.replace(['\x1b', '\x03'], "");
        [&b"\x1b[200~"[..], filtered.as_bytes(), b"\x1b[201~"].concat()
    } else if bracketed {
        text.replace("\r\n", "\r").replace('\n', "\r").into_bytes()
    } else {
        text.as_bytes().to_vec()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::grid::Dimensions;
    use crate::interact::{SelectionKind, Side};
    use crate::palette::Palette;
    use crate::session::{OutboundRx, TermSize, TryRecv, outbound_channel};

    const STD: KeyLocation = KeyLocation::Standard;
    const NUMPAD: KeyLocation = KeyLocation::Numpad;
    const NONE: Mods = Mods::empty();
    const SHIFT: Mods = Mods::SHIFT;
    const CTRL: Mods = Mods::CTRL;
    const ALT: Mods = Mods::ALT;
    const DOWN: KeyState = KeyState::Pressed;
    const UP: KeyState = KeyState::Released;

    fn setup(cols: u16, modes: &[u8]) -> (Arc<Terminal>, OutboundRx) {
        setup_queue(64, cols, modes)
    }

    fn setup_queue(capacity: usize, cols: u16, modes: &[u8]) -> (Arc<Terminal>, OutboundRx) {
        let (tx, rx) = outbound_channel(capacity);
        let size = TermSize {
            cols,
            rows: 24,
            cell_width: 8,
            cell_height: 16,
        };
        let terminal = Terminal::new(size, Palette::default(), 100, tx, Box::new(|_| {}));
        terminal.feed(modes);
        written(&rx);
        (terminal, rx)
    }

    fn written(rx: &OutboundRx) -> String {
        let mut out = Vec::new();
        while let TryRecv::Msg(msg) = rx.try_recv() {
            if let Outbound::Bytes(bytes) | Outbound::Text(bytes) = msg {
                out.extend(bytes);
            }
        }
        out.escape_ascii().to_string()
    }

    fn esc(bytes: &[u8]) -> String {
        bytes.escape_ascii().to_string()
    }

    fn named(key: NamedKey) -> Key {
        Key::Named(key)
    }

    fn ch(key: &str) -> Key {
        Key::Character(key.into())
    }

    fn event(key: Key, text: Option<&str>, mods: Mods, location: KeyLocation, state: KeyState) -> KeyEvent {
        KeyEvent {
            key_without_mods: key.clone(),
            key,
            location,
            mods,
            state,
            repeat: false,
            text: text.map(str::to_owned),
        }
    }

    fn check_keys(modes: &[u8], cases: &[(KeyEvent, &[u8])]) {
        for (event, expected) in cases {
            let (terminal, rx) = setup(80, modes);
            assert_eq!(terminal.key(event), !expected.is_empty(), "{event:?}");
            assert_eq!(written(&rx), esc(expected), "{event:?}");
        }
    }

    fn mouse(button: MouseButton, action: MouseAction, col: u16, row: u16) -> MouseEvent {
        MouseEvent {
            button,
            action,
            col,
            row,
            mods: NONE,
        }
    }

    fn scroll_back(terminal: &Terminal, lines: i32) {
        for i in 0..40 {
            terminal.feed(format!("line {i}\r\n").as_bytes());
        }
        terminal.scroll_display(lines);
    }

    fn display_offset(terminal: &Terminal) -> usize {
        terminal.inner.lock().term.grid().display_offset()
    }

    #[test]
    fn input_keys_normal() {
        use NamedKey::*;
        check_keys(
            b"",
            &[
                (event(ch("a"), Some("a"), NONE, STD, DOWN), b"a"),
                (event(named(Enter), Some("\r"), NONE, STD, DOWN), b"\r"),
                (event(named(Enter), Some("\r"), NONE, NUMPAD, DOWN), b"\n"),
                (event(named(Backspace), Some("\x08"), NONE, STD, DOWN), b"\x7f"),
                (event(named(Backspace), Some("\x08"), ALT, STD, DOWN), b"\x1b\x7f"),
                (event(ch("c"), Some("\x03"), CTRL, STD, DOWN), b"\x03"),
                (event(ch("x"), Some("x"), ALT, STD, DOWN), b"\x1bx"),
                (event(named(ArrowUp), None, NONE, STD, DOWN), b"\x1b[A"),
                (event(named(ArrowUp), None, SHIFT, STD, DOWN), b"\x1b[1;2A"),
                (event(named(ArrowLeft), None, CTRL, STD, DOWN), b"\x1b[1;5D"),
                (event(named(Home), None, NONE, STD, DOWN), b"\x1b[H"),
                (event(named(F1), None, NONE, STD, DOWN), b"\x1bOP"),
                (event(named(F5), None, NONE, STD, DOWN), b"\x1b[15~"),
                (event(named(Delete), None, NONE, STD, DOWN), b"\x1b[3~"),
                (event(named(PageUp), None, NONE, STD, DOWN), b"\x1b[5~"),
                (event(named(Tab), Some("\t"), SHIFT, STD, DOWN), b"\x1b[Z"),
                (event(named(Insert), None, SHIFT, STD, DOWN), b"\x1b[2;2~"),
                (event(named(Shift), None, SHIFT, KeyLocation::Left, DOWN), b""),
                (event(ch("a"), Some("a"), NONE, STD, UP), b""),
            ],
        );
    }

    #[test]
    fn input_keys_app_cursor() {
        check_keys(
            b"\x1b[?1h",
            &[
                (event(named(NamedKey::ArrowUp), None, NONE, STD, DOWN), b"\x1bOA"),
                (event(named(NamedKey::Home), None, NONE, STD, DOWN), b"\x1bOH"),
            ],
        );
    }

    #[test]
    fn input_keys_kitty_disambiguate() {
        check_keys(
            b"\x1b[>1u",
            &[
                (event(named(NamedKey::Escape), Some("\x1b"), NONE, STD, DOWN), b"\x1b[27u"),
                (event(ch("c"), Some("\x03"), CTRL, STD, DOWN), b"\x1b[99;5u"),
                (event(ch("a"), Some("a"), NONE, STD, DOWN), b"a"),
                (event(ch("a"), Some("a"), NONE, STD, UP), b""),
            ],
        );
    }

    #[test]
    fn input_keys_kitty_event_types() {
        let repeat = KeyEvent {
            repeat: true,
            ..event(ch("a"), Some("a"), NONE, STD, DOWN)
        };
        check_keys(b"\x1b[>3u", &[(repeat, b"a"), (event(ch("a"), Some("a"), NONE, STD, UP), b"\x1b[97;1:3u")]);
    }

    #[test]
    fn input_keys_kitty_alternate_and_all_as_escapes() {
        let letter = KeyEvent {
            key_without_mods: ch("a"),
            ..event(ch("A"), Some("A"), SHIFT, STD, DOWN)
        };
        let digit = KeyEvent {
            key_without_mods: ch("1"),
            ..event(ch("!"), Some("!"), SHIFT.union(ALT), STD, DOWN)
        };
        check_keys(b"\x1b[>13u", &[(letter, b"\x1b[97:65;2u"), (digit, b"\x1b[49:33;4u")]);
    }

    #[test]
    fn input_keys_kitty_associated_text() {
        check_keys(b"\x1b[>25u", &[(event(ch("a"), Some("a"), NONE, STD, DOWN), b"\x1b[97;1;97u")]);
    }

    #[test]
    fn input_keys_kitty_event_types_all_as_escapes() {
        use NamedKey::Shift;
        check_keys(
            b"\x1b[>11u",
            &[
                (event(ch("c"), Some("\x03"), CTRL, STD, DOWN), b"\x1b[99;5u"),
                (event(ch("c"), Some("\x03"), CTRL, STD, UP), b"\x1b[99;5:3u"),
                (event(named(Shift), None, SHIFT, KeyLocation::Left, DOWN), b"\x1b[57441;2u"),
                (event(named(Shift), None, NONE, KeyLocation::Left, UP), b"\x1b[57441;1:3u"),
            ],
        );
    }

    #[test]
    fn input_text_writes_committed_text() {
        let (terminal, rx) = setup(80, b"\x1b[?2004h");
        assert!(terminal.text("é"));
        assert_eq!(written(&rx), esc("é".as_bytes()));
        assert!(terminal.text("中文"));
        assert_eq!(written(&rx), esc("\x1b[200~中文\x1b[201~".as_bytes()));
    }

    #[test]
    fn input_paste_normal_rewrites_newlines() {
        let (terminal, rx) = setup(80, b"");
        assert!(terminal.paste("a\r\nb\nc"));
        assert_eq!(written(&rx), esc(b"a\rb\rc"));
    }

    #[test]
    fn input_paste_bracketed_strips_terminators() {
        let (terminal, rx) = setup(80, b"\x1b[?2004h");
        assert!(terminal.paste("x\x1b[201~y\x03"));
        assert_eq!(rx.try_recv(), TryRecv::Msg(Outbound::Text(b"\x1b[200~x[201~y\x1b[201~".to_vec())));
        assert_eq!(rx.try_recv(), TryRecv::Empty);
    }

    #[test]
    fn input_paste_clears_selection_and_scrolls_to_bottom() {
        let (terminal, rx) = setup(80, b"");
        scroll_back(&terminal, 3);
        terminal.select_start(SelectionKind::Simple, 0, 0, Side::Left);
        terminal.select_update(3, 0, Side::Right);
        assert!(terminal.selection_text().is_some());
        written(&rx);
        assert!(terminal.paste("x"));
        assert!(terminal.selection_text().is_none());
        assert_eq!(display_offset(&terminal), 0);
        assert_eq!(terminal.acquire().unwrap().header().display_offset, 0);
    }

    #[test]
    fn input_key_without_bytes_still_starts_input() {
        let (terminal, rx) = setup(80, b"");
        scroll_back(&terminal, 3);
        terminal.select_start(SelectionKind::Simple, 0, 0, Side::Left);
        terminal.select_update(3, 0, Side::Right);
        written(&rx);
        assert!(!terminal.key(&event(named(NamedKey::PrintScreen), None, NONE, STD, DOWN)));
        assert_eq!(written(&rx), "");
        assert!(terminal.selection_text().is_none());
        assert_eq!(display_offset(&terminal), 0);
        assert_eq!(terminal.acquire().unwrap().header().display_offset, 0);
    }

    #[test]
    fn input_modifier_key_does_not_start_input() {
        let (terminal, _rx) = setup(80, b"");
        scroll_back(&terminal, 3);
        assert!(!terminal.key(&event(named(NamedKey::Shift), None, SHIFT, KeyLocation::Left, DOWN)));
        assert_eq!(display_offset(&terminal), 3);
    }

    #[test]
    fn input_focus_reports() {
        let (terminal, rx) = setup(80, b"");
        terminal.focus(true);
        assert_eq!(written(&rx), "");
        terminal.feed(b"\x1b[?1004h");
        terminal.focus(true);
        assert_eq!(written(&rx), esc(b"\x1b[I"));
        terminal.focus(false);
        assert_eq!(written(&rx), esc(b"\x1b[O"));
    }

    #[test]
    fn input_mouse_sgr_press_release() {
        let (terminal, rx) = setup(80, b"\x1b[?1000h\x1b[?1006h");
        assert!(terminal.mouse(&mouse(MouseButton::Left, MouseAction::Press, 4, 2)));
        assert_eq!(written(&rx), esc(b"\x1b[<0;5;3M"));
        assert!(!terminal.mouse(&mouse(MouseButton::None, MouseAction::Move, 5, 2)));
        assert_eq!(written(&rx), "");
        assert!(terminal.mouse(&mouse(MouseButton::Left, MouseAction::Release, 4, 2)));
        assert_eq!(written(&rx), esc(b"\x1b[<0;5;3m"));
    }

    #[test]
    fn input_mouse_drag_reports_held_button_once_per_cell() {
        let (terminal, rx) = setup(80, b"\x1b[?1002h\x1b[?1006h");
        assert!(!terminal.mouse(&mouse(MouseButton::None, MouseAction::Move, 3, 2)));
        assert!(terminal.mouse(&mouse(MouseButton::Left, MouseAction::Press, 4, 2)));
        written(&rx);
        assert!(terminal.mouse(&mouse(MouseButton::None, MouseAction::Move, 5, 2)));
        assert_eq!(written(&rx), esc(b"\x1b[<32;6;3M"));
        assert!(!terminal.mouse(&mouse(MouseButton::Right, MouseAction::Move, 5, 2)));
        assert_eq!(written(&rx), "");
    }

    #[test]
    fn input_mouse_reported_drag_stays_reported_under_shift() {
        let (terminal, rx) = setup(80, b"\x1b[?1002h\x1b[?1006h");
        assert!(terminal.mouse(&mouse(MouseButton::Left, MouseAction::Press, 4, 2)));
        assert_eq!(written(&rx), esc(b"\x1b[<0;5;3M"));
        let shifted = |button, action, col| MouseEvent {
            mods: SHIFT,
            ..mouse(button, action, col, 2)
        };
        assert!(terminal.mouse(&shifted(MouseButton::None, MouseAction::Move, 5)));
        assert_eq!(written(&rx), esc(b"\x1b[<36;6;3M"));
        assert!(terminal.mouse(&shifted(MouseButton::Left, MouseAction::Release, 5)));
        assert_eq!(written(&rx), esc(b"\x1b[<4;6;3m"));
        assert!(!terminal.mouse(&shifted(MouseButton::Left, MouseAction::Press, 6)));
        assert_eq!(written(&rx), "");
    }

    #[test]
    fn input_mouse_view_drag_stays_local_after_shift() {
        let (terminal, rx) = setup(80, b"\x1b[?1002h\x1b[?1006h");
        let press = MouseEvent {
            mods: SHIFT,
            ..mouse(MouseButton::Left, MouseAction::Press, 4, 2)
        };
        assert!(!terminal.mouse(&press));
        assert!(!terminal.mouse(&mouse(MouseButton::None, MouseAction::Move, 5, 2)));
        assert!(!terminal.mouse(&mouse(MouseButton::Left, MouseAction::Release, 5, 2)));
        assert_eq!(written(&rx), "");
        assert!(terminal.mouse(&mouse(MouseButton::Left, MouseAction::Press, 6, 2)));
        assert_eq!(written(&rx), esc(b"\x1b[<0;7;3M"));
    }

    #[test]
    fn input_mouse_motion_reports_without_button() {
        let (terminal, rx) = setup(80, b"\x1b[?1003h\x1b[?1006h");
        assert!(terminal.mouse(&mouse(MouseButton::None, MouseAction::Move, 5, 2)));
        assert_eq!(written(&rx), esc(b"\x1b[<35;6;3M"));
    }

    #[test]
    fn input_mouse_legacy_encoding() {
        let (terminal, rx) = setup(400, b"\x1b[?1000h");
        assert!(terminal.mouse(&mouse(MouseButton::Left, MouseAction::Press, 4, 2)));
        assert_eq!(written(&rx), esc(b"\x1b[M %#"));
        assert!(terminal.mouse(&mouse(MouseButton::Left, MouseAction::Release, 4, 2)));
        assert_eq!(written(&rx), esc(b"\x1b[M#%#"));
        assert!(terminal.mouse(&mouse(MouseButton::Left, MouseAction::Press, 222, 2)));
        assert_eq!(written(&rx), esc(b"\x1b[M \xff#"));
        assert!(!terminal.mouse(&mouse(MouseButton::Left, MouseAction::Press, 223, 2)));
        assert_eq!(written(&rx), "");
    }

    #[test]
    fn input_mouse_legacy_limit_uses_event_position() {
        let (terminal, rx) = setup(80, b"\x1b[?1000h");
        assert!(!terminal.mouse(&mouse(MouseButton::Left, MouseAction::Press, 223, 2)));
        assert!(!terminal.mouse(&mouse(MouseButton::Left, MouseAction::Press, 4, 223)));
        terminal.wheel(1, 223, 2, NONE);
        assert_eq!(written(&rx), "");
        assert!(terminal.mouse(&mouse(MouseButton::Left, MouseAction::Press, 79, 2)));
        assert_eq!(written(&rx), esc(b"\x1b[M p#"));
    }

    #[test]
    fn input_mouse_first_motion_to_origin_is_reported() {
        let (terminal, rx) = setup(80, b"\x1b[?1003h\x1b[?1006h");
        assert!(terminal.mouse(&mouse(MouseButton::None, MouseAction::Move, 0, 0)));
        assert_eq!(written(&rx), esc(b"\x1b[<35;1;1M"));
        assert!(!terminal.mouse(&mouse(MouseButton::None, MouseAction::Move, 0, 0)));
    }

    #[test]
    fn input_mouse_utf8_encoding() {
        let (terminal, rx) = setup(400, b"\x1b[?1000h\x1b[?1005h");
        assert!(terminal.mouse(&mouse(MouseButton::Left, MouseAction::Press, 300, 2)));
        assert_eq!(written(&rx), esc(b"\x1b[M \xc5\x8d#"));
    }

    #[test]
    fn input_mouse_not_reported() {
        let (terminal, rx) = setup(80, b"");
        assert!(!terminal.mouse(&mouse(MouseButton::Left, MouseAction::Press, 4, 2)));
        assert_eq!(written(&rx), "");
        terminal.feed(b"\x1b[?1000h\x1b[?1006h");
        let shifted = MouseEvent {
            mods: SHIFT,
            ..mouse(MouseButton::Left, MouseAction::Press, 4, 2)
        };
        assert!(!terminal.mouse(&shifted));
        assert_eq!(written(&rx), "");
    }

    #[test]
    fn input_mouse_not_reported_in_scrollback() {
        let (terminal, rx) = setup(80, b"\x1b[?1000h\x1b[?1006h");
        scroll_back(&terminal, 3);
        written(&rx);
        assert!(!terminal.mouse(&mouse(MouseButton::Left, MouseAction::Press, 4, 20)));
        assert_eq!(written(&rx), "");
    }

    #[test]
    fn input_wheel_reports_in_mouse_mode() {
        let (terminal, rx) = setup(80, b"\x1b[?1000h\x1b[?1006h");
        terminal.wheel(1, 4, 2, NONE);
        assert_eq!(written(&rx), esc(b"\x1b[<64;5;3M"));
        terminal.wheel(-2, 4, 2, NONE);
        assert_eq!(written(&rx), esc(b"\x1b[<65;5;3M\x1b[<65;5;3M"));
    }

    #[test]
    fn input_wheel_alternate_scroll() {
        let (terminal, rx) = setup(80, b"\x1b[?1049h");
        terminal.wheel(1, 4, 2, NONE);
        assert_eq!(written(&rx), esc(b"\x1bOA"));
        terminal.wheel(-1, 4, 2, NONE);
        assert_eq!(written(&rx), esc(b"\x1bOB"));
        terminal.feed(b"\x1b[?1h");
        terminal.wheel(1, 4, 2, NONE);
        assert_eq!(written(&rx), esc(b"\x1bOA"));
    }

    #[test]
    fn input_wheel_extremes_in_scrollback() {
        let (terminal, rx) = setup(80, b"");
        scroll_back(&terminal, 3);
        let history = terminal.inner.lock().term.grid().history_size();
        terminal.wheel(i32::MAX, 4, 2, NONE);
        assert_eq!(display_offset(&terminal), history);
        terminal.wheel(i32::MIN, 4, 2, NONE);
        assert_eq!(display_offset(&terminal), 0);
        terminal.scroll_display(3);
        terminal.wheel(i32::MIN, 4, 2, NONE);
        assert_eq!(display_offset(&terminal), 0);
        assert_eq!(written(&rx), "");
    }

    #[test]
    fn input_wheel_repeats_at_most_one_screen() {
        let (terminal, rx) = setup(80, b"\x1b[?1049h");
        terminal.wheel(i32::MAX, 4, 2, NONE);
        assert_eq!(written(&rx), esc(&b"\x1bOA".repeat(24)));
        terminal.feed(b"\x1b[?1000h\x1b[?1006h");
        terminal.wheel(i32::MIN, 4, 2, NONE);
        assert_eq!(written(&rx), esc(&b"\x1b[<65;5;3M".repeat(24)));
    }

    fn messages(rx: &OutboundRx) -> Vec<Outbound> {
        let mut out = Vec::new();
        while let TryRecv::Msg(msg) = rx.try_recv() {
            out.push(msg);
        }
        out
    }

    #[test]
    fn typed_characters_and_paste_are_text() {
        let (terminal, rx) = setup(80, b"\x1b[?2004h");
        assert!(terminal.key(&event(ch("é"), Some("é"), NONE, STD, DOWN)));
        assert!(terminal.key(&event(ch("x"), Some("x"), ALT, STD, DOWN)));
        assert!(terminal.text("中"));
        assert!(terminal.text("中文"));
        assert!(terminal.paste("ab"));
        assert_eq!(
            messages(&rx),
            [
                Outbound::Text("é".into()),
                Outbound::Text(b"\x1bx".to_vec()),
                Outbound::Text("中".into()),
                Outbound::Text("\x1b[200~中文\x1b[201~".into()),
                Outbound::Text(b"\x1b[200~ab\x1b[201~".to_vec()),
            ]
        );
    }

    #[test]
    fn control_keys_mouse_focus_and_replies_are_bytes() {
        let (terminal, rx) = setup(80, b"\x1b[?1000h\x1b[?1006h\x1b[?1004h");
        assert!(terminal.key(&event(named(NamedKey::ArrowUp), None, NONE, STD, DOWN)));
        assert!(terminal.key(&event(named(NamedKey::Escape), Some("\x1b"), NONE, STD, DOWN)));
        assert!(terminal.key(&event(ch("c"), Some("\x03"), CTRL, STD, DOWN)));
        assert!(terminal.mouse(&mouse(MouseButton::Left, MouseAction::Press, 4, 2)));
        terminal.wheel(1, 4, 2, NONE);
        terminal.focus(true);
        terminal.feed(b"\x1b[c\x1b[>1u");
        assert!(terminal.key(&event(ch("a"), Some("a"), CTRL, STD, DOWN)));
        assert_eq!(
            messages(&rx),
            [
                Outbound::Bytes(b"\x1b[A".to_vec()),
                Outbound::Bytes(b"\x1b".to_vec()),
                Outbound::Bytes(b"\x03".to_vec()),
                Outbound::Bytes(b"\x1b[<0;5;3M".to_vec()),
                Outbound::Bytes(b"\x1b[<64;5;3M".to_vec()),
                Outbound::Bytes(b"\x1b[I".to_vec()),
                Outbound::Bytes(b"\x1b[?6c".to_vec()),
                Outbound::Bytes(b"\x1b[97;5u".to_vec()),
            ]
        );
    }

    #[test]
    fn text_and_bytes_keep_their_order() {
        let (terminal, rx) = setup(80, b"");
        for _ in 0..3 {
            assert!(terminal.text("a"));
            assert!(terminal.key(&event(named(NamedKey::ArrowLeft), None, NONE, STD, DOWN)));
        }
        let expected: Vec<_> = (0..3)
            .flat_map(|_| [Outbound::Text(b"a".to_vec()), Outbound::Bytes(b"\x1b[D".to_vec())])
            .collect();
        assert_eq!(messages(&rx), expected);
    }

    #[test]
    fn line_is_one_write_in_the_terminals_own_mode() {
        let (terminal, rx) = setup(80, b"");
        assert!(terminal.line("uname -a"));
        assert_eq!(messages(&rx), [Outbound::Text(b"uname -a\r".to_vec())]);
        terminal.feed(b"\x1b[?2004h");
        assert!(terminal.line("uname -a"));
        assert_eq!(messages(&rx), [Outbound::Text(b"\x1b[200~uname -a\x1b[201~\r".to_vec())]);

        let (terminal, rx) = setup(80, b"\x1b[>11u");
        assert!(terminal.key(&event(named(NamedKey::Enter), Some("\r"), NONE, STD, DOWN)));
        let [Outbound::Bytes(enter)] = &messages(&rx)[..] else {
            panic!("Return is not one Bytes message")
        };
        assert_ne!(enter, b"\r");
        assert!(terminal.line("uname -a"));
        assert_eq!(messages(&rx), [Outbound::Text([&b"uname -a"[..], enter].concat())]);

        let (terminal, rx) = setup(80, b"");
        assert!(terminal.line(""));
        assert_eq!(messages(&rx), [Outbound::Text(b"\r".to_vec())]);
    }

    #[test]
    fn line_is_all_or_nothing_when_the_queue_is_full() {
        let (terminal, rx) = setup_queue(1, 80, b"");
        assert!(terminal.text("x"));
        assert!(!terminal.line("ls"));
        assert_eq!(messages(&rx), [Outbound::Text(b"x".to_vec())]);
        assert!(terminal.line("ls"));
        assert_eq!(messages(&rx), [Outbound::Text(b"ls\r".to_vec())]);
    }

    #[test]
    fn line_on_a_closed_terminal_is_refused() {
        let (terminal, rx) = setup(80, b"");
        terminal.close();
        assert!(!terminal.line("ls"));
        assert_eq!(rx.try_recv(), TryRecv::Closed);
    }

    #[test]
    fn typed_counts_user_input_only() {
        let (terminal, rx) = setup(80, b"\x1b[?1000h\x1b[?1006h\x1b[?1004h\x1b[?2004h");
        assert!(terminal.key(&event(ch("a"), Some("a"), NONE, STD, DOWN)));
        assert_eq!(terminal.typed(), 1);
        assert!(terminal.text("b"));
        assert!(terminal.paste("c"));
        assert!(terminal.line("d"));
        assert_eq!(terminal.typed(), 4);
        assert!(!terminal.key(&event(named(NamedKey::Shift), None, SHIFT, KeyLocation::Left, DOWN)));
        assert!(terminal.mouse(&mouse(MouseButton::Left, MouseAction::Press, 4, 2)));
        terminal.wheel(1, 4, 2, NONE);
        terminal.focus(true);
        terminal.feed(b"\x1b[c");
        written(&rx);
        assert!(terminal.insert("/tmp/a b"));
        assert_eq!(terminal.typed(), 4);
        let inserted = written(&rx);
        assert!(terminal.paste("/tmp/a b"));
        assert_eq!(written(&rx), inserted);
    }

    #[test]
    fn input_wheel_scrolls_primary_screen() {
        let (terminal, rx) = setup(80, b"");
        scroll_back(&terminal, 0);
        terminal.wheel(3, 4, 2, NONE);
        assert_eq!(display_offset(&terminal), 3);
        assert_eq!(terminal.acquire().unwrap().header().display_offset, 3);
        assert_eq!(written(&rx), "");
    }
}
