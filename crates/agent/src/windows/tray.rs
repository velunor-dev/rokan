//! The icon that shows a preview is going on, its menu and its notification, on a hidden window. The window belongs to
//! the thread that opened the tray, which then stays in `run`. An open menu keeps that thread busy but still hands
//! messages to the window, so `Icon` can ask it at any time. The strips about AI belong to it too (desk/notice.rs) and
//! go a minute after the last call. A call announces its notice before it is known what it will be about, and a notice
//! that already names the key stays as it is.
//!
//! The process ends from here, with the icon gone first: when somebody chooses to stop, when this session is locked,
//! disconnected or signed out, when Windows shuts down, and when the pipe thread asks for it with WM_CLOSE. What AI
//! does is stopped before that, and what it holds is let go.
//!
//! The icon is added at the start and again when the Explorer starts anew (TaskbarCreated). Nothing says that it is
//! gone, so before each picture it is changed to what it is, and added again when that fails. The notification comes with the first icon.
//!
//! The window keeps a pointer to State, which is never freed. Only that window's thread uses it, and through shared
//! references, since its messages can nest. The structures handed to the shell are locals. Their text fields start
//! empty and keep the 0 at their end.

use std::cell::Cell;
use std::io;
use std::process::exit;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Globalization::GetUserDefaultUILanguage;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::RemoteDesktop::{NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification};
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::w;

use super::desk::notice::{Board, Kind, Notice, PRESSED, Way};
use super::desk::{let_go, presence};
use super::text::{Text, text};
use super::{AI_ALLOWED, AI_STOPPED, STOPPED, wide};

const ICON_MESSAGE: u32 = WM_APP;
const SHOWN: u32 = WM_APP + 1;
const NOTICE: u32 = WM_APP + 2;
const PASS: u32 = WM_APP + 3;
const NOTIFY: u32 = WM_APP + 5;
const LISTEN: u32 = WM_APP + 6;
const NIN_KEYSELECT: u32 = NIN_SELECT | NINF_KEY;
const CONTENT: NOTIFY_ICON_DATA_FLAGS = NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP;
const STOP: usize = 1;
const STOP_AI: usize = 2;
const TIMER: usize = 1;
const NOTICE_TIME: u32 = 60_000;
const LANGUAGE: u16 = 0x3ff;
const RESOURCE: usize = 1;

struct State {
    icon: HICON,
    text: &'static Text,
    restarted: u32,
    notify: Cell<bool>,
    board: Board,
}

pub(super) struct Tray(HWND);

#[derive(Clone, Copy)]
pub(super) struct Icon(usize);

impl Tray {
    pub(super) fn open(notify: bool) -> io::Result<Self> {
        unsafe {
            let module = GetModuleHandleW(null());
            let size = GetSystemMetrics(SM_CXSMICON);
            let text = text(GetUserDefaultUILanguage() & LANGUAGE);
            let state: &State = Box::leak(Box::new(State {
                icon: LoadImageW(module, RESOURCE as _, IMAGE_ICON, size, size, LR_DEFAULTCOLOR),
                text,
                restarted: RegisterWindowMessageW(w!("TaskbarCreated")),
                notify: Cell::new(notify),
                board: Board::new(text),
            }));
            let class = WNDCLASSW {
                lpfnWndProc: Some(handle),
                hInstance: module,
                lpszClassName: w!("RokanAgent"),
                ..std::mem::zeroed()
            };
            RegisterClassW(&class);
            let window = CreateWindowExW(
                0,
                class.lpszClassName,
                w!("Rokan"),
                WS_POPUP,
                0,
                0,
                0,
                0,
                null_mut(),
                null_mut(),
                module,
                null(),
            );
            if window.is_null() {
                return Err(io::Error::last_os_error());
            }
            SetWindowLongPtrW(window, GWLP_USERDATA, (&raw const *state) as isize);
            if WTSRegisterSessionNotification(window, NOTIFY_FOR_THIS_SESSION) == 0 {
                return Err(io::Error::last_os_error());
            }
            state.show(window);
            Ok(Self(window))
        }
    }

    pub(super) fn icon(&self) -> Icon {
        Icon(self.0 as usize)
    }

    pub(super) fn run(self) -> io::Result<()> {
        let mut message: MSG = unsafe { std::mem::zeroed() };
        while unsafe { GetMessageW(&mut message, null_mut(), 0, 0) } > 0 {
            unsafe {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        Err(io::Error::last_os_error())
    }
}

impl Icon {
    pub(super) fn shown(self) -> bool {
        unsafe { SendMessageW(self.0 as HWND, SHOWN, 0, 0) != 0 }
    }

    pub(super) fn notice(self, notice: &Notice) -> bool {
        unsafe { SendMessageW(self.0 as HWND, NOTICE, 0, (&raw const *notice) as LPARAM) != 0 }
    }

    pub(super) fn announce(self, notice: &Notice) -> bool {
        unsafe { SendMessageW(self.0 as HWND, NOTICE, 1, (&raw const *notice) as LPARAM) != 0 }
    }

    pub(super) fn notify(self, title: &str, text: &str) -> bool {
        let words = (title, text);
        unsafe { SendMessageW(self.0 as HWND, NOTIFY, 0, (&raw const words) as LPARAM) != 0 }
    }

    pub(super) fn pass(self, way: Option<Way>) -> bool {
        unsafe { SendMessageW(self.0 as HWND, PASS, 0, (&raw const way) as LPARAM) != 0 }
    }

    pub(super) fn listen(self) {
        unsafe { SendMessageW(self.0 as HWND, LISTEN, 0, 0) };
    }

    pub(super) fn close(self) {
        unsafe { PostMessageW(self.0 as HWND, WM_CLOSE, 0, 0) };
    }
}

impl State {
    fn data(&self, window: HWND, flags: NOTIFY_ICON_DATA_FLAGS) -> NOTIFYICONDATAW {
        let mut data = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: window,
            uID: 1,
            uFlags: flags,
            uCallbackMessage: ICON_MESSAGE,
            hIcon: self.icon,
            ..unsafe { std::mem::zeroed() }
        };
        put(&mut data.szTip, self.text.shown);
        data
    }

    fn show(&self, window: HWND) -> bool {
        let mut data = self.data(window, CONTENT);
        if unsafe { Shell_NotifyIconW(NIM_ADD, &data) } == 0 {
            return false;
        }
        data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        unsafe { Shell_NotifyIconW(NIM_SETVERSION, &data) };
        if self.notify.replace(false) {
            self.inform(window, NIIF_NOSOUND, "Rokan", self.text.shown);
        }
        true
    }

    fn inform(&self, window: HWND, flags: NOTIFY_ICON_INFOTIP_FLAGS, title: &str, text: &str) -> bool {
        let mut data = self.data(window, NIF_INFO);
        data.dwInfoFlags = NIIF_USER | flags;
        data.hBalloonIcon = self.icon;
        put(&mut data.szInfoTitle, title);
        put(&mut data.szInfo, text);
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) != 0 }
    }

    fn shown(&self, window: HWND) -> bool {
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &self.data(window, CONTENT)) != 0 }
    }

    fn menu(&self, window: HWND, x: i32, y: i32) -> Option<i32> {
        unsafe {
            let menu = CreatePopupMenu();
            AppendMenuW(menu, MF_STRING, STOP, wide(self.text.stop).as_ptr());
            if self.board.kind().is_some_and(|kind| kind != Kind::Stopped) {
                AppendMenuW(menu, MF_STRING, STOP_AI, wide(self.text.stop_ai).as_ptr());
            }
            SetForegroundWindow(window);
            let chosen = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON, x, y, 0, window, null());
            PostMessageW(window, WM_NULL, 0, 0);
            DestroyMenu(menu);
            match chosen as usize {
                STOP => Some(STOPPED),
                STOP_AI => Some(AI_STOPPED),
                _ => None,
            }
        }
    }

    fn notice(&self, window: HWND, notice: Notice) -> bool {
        unsafe { SetTimer(window, TIMER, NOTICE_TIME, None) };
        self.board.show(window, notice)
    }

    fn leave(&self, window: HWND, code: i32) -> ! {
        let_go();
        unsafe { Shell_NotifyIconW(NIM_DELETE, &self.data(window, 0)) };
        exit(code)
    }
}

fn put(field: &mut [u16], text: &str) {
    let (mut at, room) = (0, field.len() - 1);
    for character in text.chars().take_while(|&character| character != '\0') {
        let next = at + character.len_utf16();
        if next > room {
            break;
        }
        character.encode_utf16(&mut field[at..next]);
        at = next;
    }
}

unsafe extern "system" fn handle(window: HWND, message: u32, first: WPARAM, second: LPARAM) -> LRESULT {
    let Some(state) = (unsafe { (GetWindowLongPtrW(window, GWLP_USERDATA) as *const State).as_ref() }) else {
        return unsafe { DefWindowProcW(window, message, first, second) };
    };
    match (message, first as u32) {
        (SHOWN, _) => return LRESULT::from(state.shown(window) || state.show(window)),
        (ICON_MESSAGE, _) if matches!(second as u32 & 0xffff, WM_CONTEXTMENU | NIN_SELECT | NIN_KEYSELECT) => {
            let (x, y) = (first as i16, (first >> 16) as i16);
            if let Some(code) = state.menu(window, x.into(), y.into()) {
                state.leave(window, code);
            }
        }
        (NOTICE, early) => {
            let notice = unsafe { &*(second as *const Notice) };
            let there = if early == 0 { None } else { state.board.names(&notice.key) };
            return LRESULT::from(state.notice(window, there.unwrap_or_else(|| notice.clone())));
        }
        (NOTIFY, _) => {
            let (title, text) = unsafe { *(second as *const (&str, &str)) };
            let text = if text.is_empty() { " " } else { text };
            return LRESULT::from((state.shown(window) || state.show(window)) && state.inform(window, 0, title, text));
        }
        (PASS, _) => return LRESULT::from(state.board.pass(unsafe { *(second as *const Option<Way>) })),
        (PRESSED, stopped) => state.leave(window, if stopped == 0 { AI_STOPPED } else { AI_ALLOWED }),
        (LISTEN, _) => presence::listen(window),
        (WM_INPUT, _) => {
            presence::heard(second);
            return unsafe { DefWindowProcW(window, message, first, second) };
        }
        (WM_TIMER, _) if first == presence::TIMER => presence::look_around(window),
        (WM_TIMER, _) => {
            unsafe { KillTimer(window, TIMER) };
            state.board.hide();
        }
        (WM_DISPLAYCHANGE, _) => {
            state.board.build(window);
        }
        (WM_CLOSE, _)
        | (WM_WTSSESSION_CHANGE, WTS_SESSION_LOCK | WTS_CONSOLE_DISCONNECT | WTS_REMOTE_DISCONNECT | WTS_SESSION_LOGOFF)
        | (WM_ENDSESSION, 1..) => state.leave(window, 0),
        _ if message == state.restarted => {
            state.show(window);
        }
        _ => return unsafe { DefWindowProcW(window, message, first, second) },
    }
    0
}

#[cfg(test)]
#[test]
fn long_words_are_cut_to_the_field() {
    let cut = |text: &str| {
        let mut field = [0; 5];
        put(&mut field, text);
        assert_eq!(field[4], 0);
        String::from_utf16_lossy(&field).trim_end_matches('\0').to_owned()
    };
    assert_eq!(cut("ab"), "ab");
    assert_eq!(cut("abcdef"), "abcd");
    assert_eq!(cut("abc😀"), "abc");
    assert_eq!(cut("a\0b"), "a");
}
