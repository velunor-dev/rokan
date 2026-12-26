//! Who made the last input (desk/person.rs), for the thread that works and the one with the window.
//!
//! Some programs send mouse events that do nothing, to keep the screen on, and Windows gives those a time like any
//! other input. Raw input tells them apart. The window of the tray gets it, only for the mouse: no keys are read here.
//! A mouse can send thousands of events a second, so it is on from a request that needs the real mouse or keyboard until
//! two minutes after the last one. The last input from before it was on is a person's, unless it was sent here. A raw
//! event has the time of the last input, and comes up to a few milliseconds later.
//!
//! An event that does nothing also hides what a person did shortly before it. So meanwhile a timer looks four times a
//! second who made the last input.
//!
//! While an administrator's window is in front, Windows gives raw input to administrators only, so there such an event
//! counts as a person's. AI hears about that window first then, as nothing it sends would arrive.
//!
//! PERSON is held from the look at a person until the own input after it is noted, so that the timer does not take that
//! for a person's. The window's thread never waits for it while it has messages to answer. LISTENING is only held for a
//! moment.
//!
//! The calls take addresses of locals.

use std::ptr::null_mut;
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::thread::sleep;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{HWND, LPARAM, POINT};
use windows_sys::Win32::System::SystemInformation::GetTickCount;
use windows_sys::Win32::UI::Input::*;
use windows_sys::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetMessageTime, KillTimer, SetTimer};

use super::input;
use crate::desk::person::{Event, Events, Person};
use crate::wire::lock;

pub(in crate::windows) const TIMER: usize = 2;
const EVERY: u32 = 250;
const LISTEN: Duration = Duration::from_secs(120);
const LATE: Duration = Duration::from_millis(30);
const LOOK: Duration = Duration::from_millis(2);
const DESKTOP_CONTROLS: u16 = 1;
const MOUSE: u16 = 2;

static PERSON: LazyLock<Mutex<Person>> = LazyLock::new(Mutex::default);
static LISTENING: Mutex<Option<Listening>> = Mutex::new(None);

struct Listening {
    until: Instant,
    events: Events,
}

pub(super) struct Watched(MutexGuard<'static, Person>);

pub(super) fn watched() -> Watched {
    Watched(lock(&PERSON))
}

impl Watched {
    pub(super) fn person(&mut self) -> Option<u32> {
        let end = Instant::now() + LATE;
        loop {
            let (tick, at) = (input::last(), cursor());
            let told = lock(&LISTENING).as_ref().is_none_or(|listening| listening.events.nothing(tick).is_some());
            if !told && self.0.is_new(tick, at) && Instant::now() < end {
                sleep(LOOK);
                continue;
            }
            return self.look(tick, at);
        }
    }

    fn look(&mut self, tick: u32, at: (i32, i32)) -> Option<u32> {
        let listening = lock(&LISTENING);
        let now = unsafe { GetTickCount() };
        match listening.as_ref() {
            Some(listening) => self.0.heard(now, tick, at, &listening.events),
            None => self.0.seen(now, tick, at),
        }
    }

    pub(super) fn idle(&mut self) -> u32 {
        self.person();
        let last = self.0.last().unwrap_or_default();
        unsafe { GetTickCount() }.wrapping_sub(last) / 1000
    }

    pub(super) fn sent(&mut self) {
        self.0.sent(input::last(), cursor());
    }

    pub(super) fn placed(&mut self) {
        self.0.placed(cursor());
    }
}

pub(in crate::windows) fn listen(window: HWND) {
    let until = Instant::now() + LISTEN;
    if let Some(listening) = lock(&LISTENING).as_mut() {
        listening.until = until;
        return;
    }
    watched().look(input::last(), cursor());
    if !register(RIDEV_INPUTSINK, window) {
        return;
    }
    if unsafe { SetTimer(window, TIMER, EVERY, None) } == 0 {
        register(RIDEV_REMOVE, null_mut());
        return;
    }
    *lock(&LISTENING) = Some(Listening {
        until,
        events: Events::default(),
    });
}

pub(in crate::windows) fn look_around(window: HWND) {
    if lock(&LISTENING).as_ref().is_none_or(|listening| Instant::now() >= listening.until) {
        unsafe { KillTimer(window, TIMER) };
        register(RIDEV_REMOVE, null_mut());
        *lock(&LISTENING) = None;
        return;
    }
    let Ok(person) = PERSON.try_lock() else { return };
    let (tick, at) = (input::last(), cursor());
    if unsafe { GetTickCount() }.wrapping_sub(tick) >= LATE.as_millis() as u32 {
        Watched(person).look(tick, at);
    }
}

pub(in crate::windows) fn heard(input: LPARAM) {
    let mut raw: RAWINPUT = unsafe { std::mem::zeroed() };
    let mut size = size_of::<RAWINPUT>() as u32;
    let head = size_of::<RAWINPUTHEADER>() as u32;
    let told = unsafe { GetRawInputData(input as HRAWINPUT, RID_INPUT, (&raw mut raw).cast(), &mut size, head) };
    if told == u32::MAX || raw.header.dwType != RIM_TYPEMOUSE {
        return;
    }
    let mouse = unsafe { raw.data.mouse };
    if raw.header.hDevice.is_null() && mouse.ulExtraInformation as usize == input::MARK {
        return;
    }
    let event = Event {
        sent: raw.header.hDevice.is_null(),
        absolute: mouse.usFlags & MOUSE_MOVE_ABSOLUTE != 0,
        buttons: unsafe { mouse.Anonymous.ulButtons },
        by: (mouse.lLastX, mouse.lLastY),
    };
    if let Some(listening) = lock(&LISTENING).as_mut() {
        listening.events.add(unsafe { GetMessageTime() } as u32, event);
    }
}

fn register(flags: RAWINPUTDEVICE_FLAGS, window: HWND) -> bool {
    let mouse = RAWINPUTDEVICE {
        usUsagePage: DESKTOP_CONTROLS,
        usUsage: MOUSE,
        dwFlags: flags,
        hwndTarget: window,
    };
    unsafe { RegisterRawInputDevices(&mouse, 1, size_of::<RAWINPUTDEVICE>() as u32) != 0 }
}

pub(super) fn cursor() -> (i32, i32) {
    let mut at = POINT { x: 0, y: 0 };
    unsafe { GetCursorPos(&mut at) };
    (at.x, at.y)
}
