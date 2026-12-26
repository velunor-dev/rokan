//! Keeps the person's window in front while AI works behind it, and the person's mouse and keyboard first when AI has
//! to use them.
//!
//! `guarded` first gets the right to change the window in front, and then locks it. Neither works while the taskbar is
//! in front, and then there is only the watch. A few programs come to the front all the same, for some 10 milliseconds,
//! until the watch puts the person's window back. It does that a few times in one request and then lets the program have
//! it. It gives up when the person changes the window, which takes a mouse button, Alt or Windows. A person who only
//! types keeps the window, so that the keys do not end up elsewhere. It also gives up when the window in front closes, is
//! minimized or opens another of its own. What the work started may take until `settle` to come to the front. Whether a
//! key was pressed since the last look is asked for every key each time, as the answer forgets the press.
//!
//! `step` sends real input, one small batch at a time, and looks for the person before each (desk/person.rs). Only
//! letting go of what is still down (`let_go`) does not wait for the person. Batches are far enough apart for Windows'
//! clock of 16 milliseconds to tell them from a person. Strips of the notice on the way of the mouse stay open to it
//! for a moment after the input (`through`), because Windows looks once more for the window under the mouse when the
//! program gets to it.
//!
//! Where Windows does not let a window come to the front (`bring`), nothing that is sent arrives either. But a window
//! that is restored comes to the front, and a maximized one is still that afterwards. A person may be at work in an
//! administrator's window in front, unless it does not show: security programs have one that ends up there when another
//! window closes.

use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, sleep};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use rokan_collect::desktop::Reason;

use super::notice::Way;
use super::presence::{cursor, watched};
use super::windows::{Top, at, elevated, part_of, process};
use super::{Fault, Unwanted, input, wanted};
use crate::windows::tray::Icon;

const BATCH: Duration = Duration::from_millis(20);
const LOOK: Duration = Duration::from_millis(5);
const RETURNS: u32 = 5;
const RETURNED: Duration = Duration::from_millis(20);
const CHANGE: Duration = Duration::from_millis(500);
const PASSED: Duration = Duration::from_millis(50);
const MINIMIZED: Duration = Duration::from_millis(50);
pub(super) const FRONT: Duration = Duration::from_millis(500);

pub(super) struct Hands {
    last: Option<Instant>,
    returns: u32,
    icon: Icon,
}

impl Hands {
    pub(super) fn new(icon: Icon) -> Self {
        Self {
            last: None,
            returns: RETURNS,
            icon,
        }
    }

    pub(super) fn begin(&mut self) {
        self.returns = RETURNS;
    }

    pub(super) fn through<T>(&mut self, way: Way, work: impl FnOnce(&mut Self) -> T) -> T {
        let any = self.icon.pass(Some(way));
        let result = work(self);
        if any {
            sleep(PASSED);
            self.icon.pass(None);
        }
        result
    }

    fn nudge(&mut self) {
        let mut watched = watched();
        watched.person();
        input::nudge();
        watched.sent();
    }

    pub(super) fn guarded<T>(&mut self, top: Option<&Top>, settle: Duration, work: impl FnOnce() -> T) -> T {
        let front = unsafe { GetForegroundWindow() };
        if front.is_null() || top.is_some_and(|top| part_of(front, top)) {
            let result = work();
            sleep(settle);
            return result;
        }
        self.nudge();
        changes_windows();
        unsafe { LockSetForegroundWindow(LSFW_LOCK) };
        let (front, done) = (front as usize, AtomicBool::new(false));
        let result = thread::scope(|scope| {
            scope.spawn(|| self.watch(front as HWND, &done));
            let result = work();
            sleep(settle);
            done.store(true, Ordering::Release);
            result
        });
        unsafe { LockSetForegroundWindow(LSFW_UNLOCK) };
        result
    }

    fn watch(&mut self, front: HWND, done: &AtomicBool) {
        let own = Top::new(front);
        let mut changing: Option<Instant> = None;
        while !done.load(Ordering::Acquire) {
            if changes_windows() {
                changing = Some(Instant::now());
            }
            let now = unsafe { GetForegroundWindow() };
            if !now.is_null() && now != front {
                let gone = unsafe { IsWindowVisible(front) == 0 || IsIconic(front) != 0 };
                if gone || part_of(now, &own) || changing.is_some_and(|at| at.elapsed() < CHANGE) {
                    return;
                }
                let Some(left) = self.returns.checked_sub(1) else { return };
                self.returns = left;
                if unsafe { SetForegroundWindow(front) } == 0 {
                    self.nudge();
                    unsafe { SetForegroundWindow(front) };
                }
                sleep(RETURNED);
            }
            sleep(LOOK);
        }
    }

    pub(super) fn step(&mut self, unwanted: Unwanted, work: impl FnOnce() -> Result<(), Fault>) -> Result<(), Fault> {
        self.paced(unwanted, || {
            input::catch_up()?;
            work()
        })
    }

    fn paced<T>(&mut self, unwanted: Unwanted, work: impl FnOnce() -> Result<T, Fault>) -> Result<T, Fault> {
        if let Some(last) = self.last {
            sleep(BATCH.saturating_sub(last.elapsed()));
        }
        wanted(unwanted)?;
        let mut watched = watched();
        if let Some(seconds) = watched.person() {
            return Err(Fault::person(seconds));
        }
        let done = work();
        watched.sent();
        self.last = Some(Instant::now());
        done
    }

    pub(super) fn move_to(&mut self, spot: (i32, i32), unwanted: Unwanted) -> Result<(), Fault> {
        self.step(unwanted, || input::send(&input::moved(spot)))?;
        watched().placed();
        Ok(())
    }

    pub(super) fn let_go(&mut self) -> Result<(), Fault> {
        let mut watched = watched();
        watched.person();
        let done = input::cancel();
        watched.sent();
        done
    }

    pub(super) fn bring(&mut self, top: &Top, unwanted: Unwanted) -> Result<(), Fault> {
        if part_of(unsafe { GetForegroundWindow() }, top) {
            return Ok(());
        }
        let brought = self.paced(unwanted, || {
            input::nudge();
            Ok(unsafe { SetForegroundWindow(top.handle) } != 0)
        })?;
        if !brought {
            if unsafe { IsWindowVisible(GetForegroundWindow()) } != 0 {
                no_admin()?;
            }
            if top.hung() {
                return Err(Reason::NotResponding.into());
            }
            unsafe { ShowWindow(top.handle, SW_SHOWMINNOACTIVE) };
            sleep(MINIMIZED);
            unsafe { ShowWindow(top.handle, SW_RESTORE) };
        }
        let end = Instant::now() + FRONT;
        loop {
            match in_front(top) {
                Err(_) if Instant::now() < end => sleep(LOOK),
                result => return result,
            }
        }
    }
}

fn changes_windows() -> bool {
    let keys = [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON, VK_MENU, VK_LWIN, VK_RWIN];
    keys.map(|key| unsafe { GetAsyncKeyState(key.into()) } != 0).contains(&true)
}

pub(super) fn in_front(top: &Top) -> Result<(), Fault> {
    let front = unsafe { GetForegroundWindow() };
    if part_of(front, top) {
        return Ok(());
    }
    no_admin()?;
    Err(Reason::NotInFront.into())
}

pub(super) fn no_admin() -> Result<(), Fault> {
    let front = unsafe { GetForegroundWindow() };
    if !front.is_null() && elevated(process(front)) {
        return Err(Fault::admin(&Top::new(front)));
    }
    Ok(())
}

pub(super) fn reaches(top: &Top, spot: (i32, i32)) -> Result<(), Fault> {
    if part_of(at(spot).1, top) { Ok(()) } else { Err(Reason::NotInFront.into()) }
}

pub(super) fn lands(top: &Top) -> Result<(), Fault> {
    in_front(top)?;
    reaches(top, cursor())
}
