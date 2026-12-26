//! Input as from the mouse and the keyboard. What is sent carries MARK.
//!
//! What stays down between two calls is noted in HELD, and `release` lets all of it go, whoever calls it first. What
//! Windows did not take then stays noted as late, and nothing else is sent until it could be let go. Nothing goes down
//! any more once the process is about to end. To let go without dropping anything, an Escape ends a drag before the
//! button goes up. The keys go up before that, since some mean something else with Escape. When not all of this could
//! be sent, the Escape is already among what is late.
//!
//! Windows drops input without a word while some windows are in front: an administrator's, and the taskbar as well on
//! the computer this was tried on. Then the time of the last input stays, and that is how it is noticed.
//!
//! Windows lets the process that made the last input change the window in front, and `nudge` gets that right with a
//! mouse event that moves nothing.
//!
//! A person may have swapped the mouse buttons, which is undone here. Text is sent as characters, so no keyboard has to
//! have them, and a new line as the Enter key.

use std::sync::Mutex;

use rokan_collect::desktop::{Button, Direction, Reason};
use windows_sys::Win32::System::SystemInformation::GetTickCount;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::{Fault, halted};
use crate::desk::keys::{ENTER, ESCAPE, absolute, is_extended};
use crate::desk::person::dropped;
use crate::windows::helper::input_is_here;
use crate::wire::lock;

pub(super) const MARK: usize = 0x52_6f6b;
const NOTCH: i32 = 120;

static HELD: Mutex<Held> = Mutex::new(Held {
    down: Vec::new(),
    late: Vec::new(),
});

struct Held {
    down: Vec<INPUT>,
    late: Vec<INPUT>,
}

impl Held {
    fn release(&mut self) {
        self.late.extend(self.down.drain(..).rev());
    }

    fn catch_up(&mut self, deliver: impl FnOnce(&[INPUT]) -> usize) -> Result<(), Fault> {
        if !self.late.is_empty() {
            let taken = deliver(&self.late);
            self.late.drain(..taken);
        }
        if self.late.is_empty() { Ok(()) } else { Err(Fault::BUSY) }
    }
}

fn mouse(flags: MOUSE_EVENT_FLAGS, (dx, dy): (i32, i32), data: i32) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: data as u32,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: MARK,
            },
        },
    }
}

fn key(code: VIRTUAL_KEY, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: code,
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: MARK,
            },
        },
    }
}

pub(super) fn press(code: u16) -> [INPUT; 2] {
    let scan = unsafe { MapVirtualKeyW(code.into(), MAPVK_VK_TO_VSC) } as u16;
    let flags = if is_extended(code) { KEYEVENTF_EXTENDEDKEY } else { 0 };
    [key(code, scan, flags), key(code, scan, flags | KEYEVENTF_KEYUP)]
}

pub(super) fn button(button: Button) -> [INPUT; 2] {
    let swapped = unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0;
    let (down, up) = match (button, swapped) {
        (Button::Left, false) | (Button::Right, true) => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
        (Button::Right, false) | (Button::Left, true) => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
        (Button::Middle, _) => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP),
    };
    [mouse(down, (0, 0), 0), mouse(up, (0, 0), 0)]
}

pub(super) fn wheel(direction: Direction) -> [INPUT; 1] {
    let (flags, amount) = match direction {
        Direction::Up => (MOUSEEVENTF_WHEEL, NOTCH),
        Direction::Down => (MOUSEEVENTF_WHEEL, -NOTCH),
        Direction::Left => (MOUSEEVENTF_HWHEEL, -NOTCH),
        Direction::Right => (MOUSEEVENTF_HWHEEL, NOTCH),
    };
    [mouse(flags, (0, 0), amount)]
}

pub(super) fn moved((x, y): (i32, i32)) -> [INPUT; 1] {
    let metric = |index| unsafe { GetSystemMetrics(index) };
    let across = absolute(x, metric(SM_XVIRTUALSCREEN), metric(SM_CXVIRTUALSCREEN));
    let down = absolute(y, metric(SM_YVIRTUALSCREEN), metric(SM_CYVIRTUALSCREEN));
    [mouse(MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK, (across, down), 0)]
}

pub(super) fn text(characters: &[char]) -> Vec<INPUT> {
    let mut inputs = Vec::new();
    for &character in characters {
        if character == '\n' {
            inputs.extend(press(ENTER));
            continue;
        }
        for &unit in character.encode_utf16(&mut [0; 2]).iter() {
            inputs.push(key(0, unit, KEYEVENTF_UNICODE));
            inputs.push(key(0, unit, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP));
        }
    }
    inputs
}

pub(super) fn last() -> u32 {
    let mut last = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    unsafe { GetLastInputInfo(&mut last) };
    last.dwTime
}

fn deliver(inputs: &[INPUT]) -> Option<usize> {
    let (before, now) = (last(), unsafe { GetTickCount() });
    let taken = unsafe { SendInput(inputs.len() as u32, inputs.as_ptr(), size_of::<INPUT>() as i32) };
    (!dropped(before, last(), now)).then_some(taken as usize)
}

pub(super) fn send(inputs: &[INPUT]) -> Result<(), Fault> {
    match deliver(inputs) {
        Some(taken) if taken == inputs.len() => Ok(()),
        _ if !input_is_here() => Err(Fault::Unreachable),
        Some(_) => Err(Fault::BUSY),
        None => Err(Reason::InputIgnored.into()),
    }
}

fn let_up(ups: &[INPUT]) -> usize {
    deliver(ups).unwrap_or(0)
}

pub(super) fn hold([down, up]: [INPUT; 2]) -> Result<(), Fault> {
    let mut held = lock(&HELD);
    if halted() {
        return Err(Fault::BUSY);
    }
    send(&[down])?;
    held.down.push(up);
    Ok(())
}

pub(super) fn release() -> Result<(), Fault> {
    let mut held = lock(&HELD);
    held.release();
    held.catch_up(let_up)
}

pub(super) fn cancel() -> Result<(), Fault> {
    let mut held = lock(&HELD);
    held.release();
    held.late = without_drop(std::mem::take(&mut held.late));
    held.catch_up(let_up)
}

fn without_drop(ups: Vec<INPUT>) -> Vec<INPUT> {
    let escapes = |up: &INPUT| up.r#type == INPUT_KEYBOARD && unsafe { up.Anonymous.ki.wVk } == ESCAPE;
    if ups.iter().any(escapes) {
        return ups;
    }
    let (keys, buttons): (Vec<_>, Vec<_>) = ups.into_iter().partition(|up| up.r#type == INPUT_KEYBOARD);
    if buttons.is_empty() {
        return keys;
    }
    keys.into_iter().chain(press(ESCAPE)).chain(buttons).collect()
}

pub(super) fn catch_up() -> Result<(), Fault> {
    lock(&HELD).catch_up(let_up)
}

pub(super) fn nudge() {
    let _ = send(&[mouse(MOUSEEVENTF_MOVE, (0, 0), 0)]);
}

pub(in crate::windows) fn unlock() {
    nudge();
    unsafe { LockSetForegroundWindow(LSFW_UNLOCK) };
}

pub(in crate::windows) fn recover() {
    unlock();
    let down = |key: VIRTUAL_KEY| unsafe { GetAsyncKeyState(key.into()) } < 0;
    let keys = [VK_LCONTROL, VK_RCONTROL, VK_LSHIFT, VK_RSHIFT, VK_LMENU, VK_RMENU, VK_LWIN, VK_RWIN];
    let buttons = [
        (VK_LBUTTON, MOUSEEVENTF_LEFTUP),
        (VK_RBUTTON, MOUSEEVENTF_RIGHTUP),
        (VK_MBUTTON, MOUSEEVENTF_MIDDLEUP),
    ];
    let mut inputs: Vec<INPUT> = keys.into_iter().filter(|&key| down(key)).map(|code| press(code)[1]).collect();
    inputs.extend(buttons.into_iter().filter(|&(key, _)| down(key)).map(|(_, flags)| mouse(flags, (0, 0), 0)));
    if !inputs.is_empty() {
        let _ = send(&without_drop(inputs));
    }
}

#[cfg(test)]
#[test]
fn held_keys_are_released_once() {
    let down = vec![press(VK_CONTROL)[1], press(VK_SHIFT)[1], button(Button::Middle)[1]];
    let mut held = Held { down, late: Vec::new() };
    held.release();
    let mut ups = Vec::new();
    for (taken, all) in [(0, false), (1, false), (2, true)] {
        let done = held.catch_up(|late| {
            ups.extend_from_slice(&late[..taken]);
            taken
        });
        assert_eq!(done.is_ok(), all, "{taken}");
    }
    assert_eq!(unsafe { ups[0].Anonymous.mi.dwFlags }, MOUSEEVENTF_MIDDLEUP);
    let keys: Vec<_> = ups[1..].iter().map(|up| unsafe { (up.Anonymous.ki.wVk, up.Anonymous.ki.dwFlags) }).collect();
    assert_eq!(keys, [(VK_SHIFT, KEYEVENTF_KEYUP), (VK_CONTROL, KEYEVENTF_KEYUP)]);
    held.release();
    assert!(held.catch_up(|_| panic!("released twice")).is_ok());
}

#[cfg(test)]
#[test]
fn a_drag_is_ended_before_the_button_goes_up() {
    let codes = |inputs: Vec<INPUT>| -> Vec<u16> {
        let code = |input: &INPUT| match input.r#type {
            INPUT_KEYBOARD => unsafe { input.Anonymous.ki.wVk },
            _ => 0,
        };
        inputs.iter().map(code).collect()
    };
    let (key, mouse) = (press(VK_CONTROL)[1], button(Button::Left)[1]);
    assert_eq!(codes(without_drop(vec![mouse, key])), [VK_CONTROL, ESCAPE, ESCAPE, 0]);
    assert_eq!(codes(without_drop(without_drop(vec![mouse, key]))), [VK_CONTROL, ESCAPE, ESCAPE, 0]);
    assert_eq!(codes(without_drop(vec![key])), [VK_CONTROL]);
}
