//! Clicks, scrolling and text as messages to a window, which may be covered and is not brought to the front. Whether the
//! program heeds them cannot be seen from here.
//!
//! A program that does not know about the scale of the monitor counts in its own pixels, so positions are turned into
//! those of the receiver first. Not every edit control knows Ctrl+A, so all is selected with a message.
//!
//! A new line within text is a character, because a key would only become one after the rest of the text. The Enter at
//! the end is a key, since programs wait for that. Programs that draw their own interface take a new line only from the
//! key as well. In Chromium the characters that already wait overtake that key, and an answer to a sent message does not
//! say that it was handled, since those go before the posted ones. So the next line waits until the field has the new
//! line, or less than before when Enter sent it away. It waits as long as the field still changes, and a second more.
//! When Enter then did nothing to a field of one line, the rest would only be added to it. A queue holds 10,000
//! messages, so long text goes in parts.
//!
//! shortcut: a field that does not show what was just typed, or not the new line, only gets a pause after the key from
//! then on, and behind some thousand characters a new line may end up after the next text. Use the real keyboard if that
//! matters.
//!
//! The calls take addresses of locals.

use std::ptr::{null, null_mut};
use std::thread::sleep;
use std::time::{Duration, Instant};

use rokan_collect::desktop::{Button, Direction, Reason};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::ScreenToClient;
use windows_sys::Win32::System::SystemServices::{MK_LBUTTON, MK_MBUTTON, MK_RBUTTON};
use windows_sys::Win32::UI::Controls::EM_SETSEL;
use windows_sys::Win32::UI::HiDpi::{GetWindowDpiAwarenessContext, PhysicalToLogicalPointForPerMonitorDPI, SetThreadDpiAwarenessContext};
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::w;

use super::windows::{Top, at, part_of, threads};
use super::{Fault, Unwanted, wanted};
use crate::desk::keys::ENTER;

const GAP: Duration = Duration::from_millis(60);
const PART: usize = 500;
const REST: Duration = Duration::from_millis(10);
const ANSWER: u32 = 2000;
const STILL: Duration = Duration::from_secs(1);
const NOTCH: i32 = 120;
const ENTER_DOWN: isize = 0x1c_0001;
const ENTER_UP: isize = 0xc01c_0001;

fn post(window: HWND, message: u32, first: usize, second: isize) -> Result<(), Fault> {
    if unsafe { PostMessageW(window, message, first, second) } != 0 {
        return Ok(());
    }
    Err(match unsafe { GetLastError() } {
        ERROR_INVALID_WINDOW_HANDLE => Reason::WindowGone.into(),
        _ => Fault::BUSY,
    })
}

fn pack(at: POINT) -> isize {
    (((at.y as u16 as u32) << 16) | at.x as u16 as u32) as isize
}

pub(super) fn receiver(top: &Top, spot: (i32, i32)) -> HWND {
    let (window, root) = at(spot);
    if part_of(root, top) {
        return window;
    }
    let (screen, _) = own_pixels(top.handle, spot);
    let before = unsafe { SetThreadDpiAwarenessContext(GetWindowDpiAwarenessContext(top.handle)) };
    let mut window = top.handle;
    loop {
        let mut inside = screen;
        let next = unsafe {
            ScreenToClient(window, &mut inside);
            ChildWindowFromPointEx(window, inside, CWP_SKIPINVISIBLE | CWP_SKIPDISABLED | CWP_SKIPTRANSPARENT)
        };
        if next.is_null() || next == window {
            break;
        }
        window = next;
    }
    unsafe { SetThreadDpiAwarenessContext(before) };
    window
}

pub(super) fn focused(top: &Top) -> Option<HWND> {
    let focus = threads(top.handle).map(|info| info.hwndFocus).filter(|focus| !focus.is_null());
    unsafe {
        if let Some(focus) = focus
            && GetAncestor(focus, GA_ROOT) == top.handle
        {
            return Some(focus);
        }
        let page = FindWindowExW(top.handle, null_mut(), w!("Chrome_RenderWidgetHostHWND"), null());
        (!page.is_null()).then_some(page)
    }
}

fn own_pixels(window: HWND, (x, y): (i32, i32)) -> (POINT, POINT) {
    let mut screen = POINT { x, y };
    unsafe {
        PhysicalToLogicalPointForPerMonitorDPI(window, &mut screen);
        let before = SetThreadDpiAwarenessContext(GetWindowDpiAwarenessContext(window));
        let mut inside = screen;
        ScreenToClient(window, &mut inside);
        SetThreadDpiAwarenessContext(before);
        (screen, inside)
    }
}

pub(super) fn click(window: HWND, spot: (i32, i32), button: Button, count: u8) -> Result<(), Fault> {
    let (down, twice, up, held) = match button {
        Button::Left => (WM_LBUTTONDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONUP, MK_LBUTTON),
        Button::Right => (WM_RBUTTONDOWN, WM_RBUTTONDBLCLK, WM_RBUTTONUP, MK_RBUTTON),
        Button::Middle => (WM_MBUTTONDOWN, WM_MBUTTONDBLCLK, WM_MBUTTONUP, MK_MBUTTON),
    };
    let at = pack(own_pixels(window, spot).1);
    let doubles = unsafe { GetClassLongW(window, GCL_STYLE) } & CS_DBLCLKS != 0;
    post(window, WM_MOUSEMOVE, 0, at)?;
    for turn in 1..=count {
        sleep(GAP);
        post(window, if turn == 2 && doubles { twice } else { down }, held as usize, at)?;
        sleep(GAP);
        post(window, up, 0, at)?;
    }
    Ok(())
}

pub(super) fn scroll(window: HWND, spot: (i32, i32), direction: Direction, amount: u8) -> Result<(), Fault> {
    let at = pack(own_pixels(window, spot).0);
    let (message, way) = match direction {
        Direction::Up => (WM_MOUSEWHEEL, NOTCH),
        Direction::Down => (WM_MOUSEWHEEL, -NOTCH),
        Direction::Left => (WM_MOUSEHWHEEL, -NOTCH),
        Direction::Right => (WM_MOUSEHWHEEL, NOTCH),
    };
    for _ in 0..amount {
        post(window, message, ((way as u16 as u32) << 16) as usize, at)?;
    }
    Ok(())
}

pub(super) fn lines(window: HWND, text: &[char], typed: &mut u32, one_line: bool, read: impl Fn() -> Option<String>, unwanted: Unwanted) -> Result<(), Fault> {
    let breaks = |value: &str| value.matches('\n').count();
    let mut lines = text.split(|&character| character == '\n').peekable();
    let mut held = read();
    while let Some(line) = lines.next() {
        self::text(window, line, typed, unwanted)?;
        if lines.peek().is_none() {
            break;
        }
        if let Some(value) = held.as_ref().filter(|_| !line.is_empty()) {
            held = turns(&read, value, |now, _| now != value, unwanted)?;
        }
        wanted(unwanted)?;
        enter(window)?;
        *typed += 1;
        if let Some(value) = held {
            let handled = |now: &str, longest| breaks(now) > breaks(&value) || now.len() < longest;
            held = turns(&read, &value, handled, unwanted)?;
            if held.is_none() && one_line && !value.is_empty() {
                return Err(Reason::NotResponding.into());
            }
        } else {
            answers(window)?;
            sleep(REST);
            answers(window)?;
        }
    }
    Ok(())
}

fn turns(read: impl Fn() -> Option<String>, value: &str, done: impl Fn(&str, usize) -> bool, unwanted: Unwanted) -> Result<Option<String>, Fault> {
    let (mut last, mut longest) = (value.to_owned(), value.len());
    let mut end = Instant::now() + STILL;
    loop {
        wanted(unwanted)?;
        let now = read().unwrap_or_default();
        if done(&now, longest) {
            return Ok(Some(now));
        }
        if now != last {
            longest = longest.max(now.len());
            last = now;
            end = Instant::now() + STILL;
        } else if Instant::now() >= end {
            return Ok(None);
        }
        sleep(REST);
    }
}

fn answers(window: HWND) -> Result<(), Fault> {
    let mut unused = 0;
    match unsafe { SendMessageTimeoutW(window, WM_NULL, 0, 0, SMTO_ABORTIFHUNG, ANSWER, &mut unused) } {
        0 => Err(Reason::NotResponding.into()),
        _ => Ok(()),
    }
}

pub(super) fn text(window: HWND, text: &[char], typed: &mut u32, unwanted: Unwanted) -> Result<(), Fault> {
    for part in text.chunks(PART) {
        answers(window)?;
        wanted(unwanted)?;
        for &character in part {
            let character = if character == '\n' { '\r' } else { character };
            for &unit in character.encode_utf16(&mut [0; 2]).iter() {
                post(window, WM_CHAR, unit.into(), 1)?;
            }
            *typed += 1;
        }
        sleep(REST);
    }
    Ok(())
}

pub(super) fn enter(window: HWND) -> Result<(), Fault> {
    post(window, WM_KEYDOWN, ENTER.into(), ENTER_DOWN)?;
    post(window, WM_KEYUP, ENTER.into(), ENTER_UP)
}

pub(super) fn go_to_end(window: HWND) -> Result<(), Fault> {
    select_all(window)?;
    post(window, EM_SETSEL, usize::MAX, -1)
}

pub(super) fn is_fixed(window: HWND) -> bool {
    let style = unsafe { GetWindowLongW(window, GWL_STYLE) } as u32;
    style & (ES_READONLY as u32 | WS_DISABLED) != 0
}

pub(super) fn select_all(window: HWND) -> Result<(), Fault> {
    post(window, EM_SETSEL, 0, -1)
}

pub(super) fn clear(window: HWND) -> Result<(), Fault> {
    select_all(window)?;
    post(window, WM_CLEAR, 0, 0)
}
