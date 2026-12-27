//! What the IME has not committed yet belongs to the element that had the keyboard focus. IMM32 keeps one composition for
//! the whole window, and GPUI ends it only when the next element takes no text, so without this the candidate picked next
//! lands in the newly focused field or terminal. The shell calls follow_focus at every render, as a change of focus draws
//! the window again. The field that was left keeps the letters as typed (gpui-base).
//!
//! The cancelled composition still sends its messages, at once or later. A late one reaches the next element, where an
//! empty text would replace the selection, so a subclass over GPUI's window procedure takes WM_IME_COMPOSITION until that
//! composition ends or another one starts, then removes itself. Cancelling while GPUI draws is safe: it holds no input
//! handler then and passes the other messages of the IME on to the system.
//!
//! The input context is shared by the windows of a thread, so nothing is cancelled unless this window has the focus. A
//! change made without it, such as the lock screen appearing behind another program, is noticed when the window is active
//! again, which draws it.
//!
//! `end` does the same without a change of focus, for what is about to take the text as it is. Cancelling is safe there
//! too, though GPUI holds its input handler while it handles a key: of these messages it only looks at the ones taken.
use gpui_kit::{App, WeakFocusHandle, Window};
use std::{cell::RefCell, ptr};
use windows_sys::Win32::{
    Foundation::*,
    UI::{
        Input::{Ime::*, KeyboardAndMouse::GetFocus},
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::*,
    },
};

const SUBCLASS: usize = 2;
thread_local! {static FOCUSED: RefCell<Option<WeakFocusHandle>> = const { RefCell::new(None) };}

fn focused(w: &Window) -> Option<HWND> {
    super::tray::hwnd(w).filter(|hwnd| unsafe { GetFocus() } == *hwnd)
}

pub(crate) fn end(w: &Window) {
    if let Some(hwnd) = focused(w) {
        cancel(hwnd)
    }
}

pub(crate) fn follow_focus(w: &Window, cx: &App) {
    if let Some(hwnd) = focused(w) {
        let focused = w.focused(cx).map(|f| f.downgrade());
        if FOCUSED.replace(focused.clone()) != focused {
            cancel(hwnd);
        }
    }
}

fn cancel(hwnd: HWND) {
    unsafe {
        let context = ImmGetContext(hwnd);
        if context.is_null() {
            return;
        }
        if ImmGetCompositionStringW(context, GCS_COMPSTR, ptr::null_mut(), 0) > 0 {
            discard(hwnd);
            ImmNotifyIME(context, NI_COMPOSITIONSTR, CPS_CANCEL, 0);
        }
        ImmReleaseContext(hwnd, context);
    }
}

fn discard(hwnd: HWND) {
    unsafe { SetWindowSubclass(hwnd, Some(discarding), SUBCLASS, 0) };
}

unsafe extern "system" fn discarding(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM, id: usize, _: usize) -> LRESULT {
    unsafe {
        match msg {
            WM_IME_COMPOSITION => return 0,
            WM_IME_STARTCOMPOSITION | WM_IME_ENDCOMPOSITION | WM_NCDESTROY => {
                RemoveWindowSubclass(hwnd, Some(discarding), id);
            }
            _ => {}
        }
        DefSubclassProc(hwnd, msg, w, l)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    thread_local! {static RECEIVED: Cell<u32> = const { Cell::new(0) };}

    unsafe extern "system" fn receiver(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM, _: usize, _: usize) -> LRESULT {
        if msg == WM_IME_COMPOSITION {
            RECEIVED.set(RECEIVED.get() + 1);
            return 0;
        }
        unsafe { DefSubclassProc(hwnd, msg, w, l) }
    }

    #[test]
    fn only_the_cancelled_composition_is_discarded() {
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                windows_sys::w!("STATIC"),
                ptr::null(),
                0,
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null(),
            )
        };
        assert!(!hwnd.is_null());
        let send = |msg| {
            unsafe { SendMessageW(hwnd, msg, 0, 0) };
            RECEIVED.get()
        };
        unsafe { SetWindowSubclass(hwnd, Some(receiver), 1, 0) };
        for end in [WM_IME_ENDCOMPOSITION, WM_IME_STARTCOMPOSITION] {
            RECEIVED.set(0);
            discard(hwnd);
            assert_eq!(send(WM_IME_COMPOSITION), 0);
            assert_eq!(send(WM_IME_COMPOSITION), 0);
            assert_eq!(send(end), 0);
            assert_eq!(send(WM_IME_COMPOSITION), 1, "the next composition arrives");
        }
        unsafe { DestroyWindow(hwnd) };
    }
}
