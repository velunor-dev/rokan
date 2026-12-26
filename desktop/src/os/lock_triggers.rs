//! Mirrors Rokan/LockTriggers.swift. Even a second lock invalidates a pending unlock.
//! WTS sends window messages, so the worker owns a hidden top-level window and pumps messages.
//! LASTINPUTINFO holds only the low 32 bits of the system tick count.
use crate::bridge::Store;
use gpui_kit::{App, Entity};
use std::time::Duration;

const ATTEMPTS: usize = 3;

pub use rokan_app::app::LockTrigger as Trigger;
use rokan_app::app::{lock_poll_seconds, should_lock};
fn fire(store: &Store, trigger: Trigger, secs: u64, cx: &App) {
    let settings = store.settings();
    if should_lock(trigger, store.boot().lock.password, settings.lock_idle_minutes, settings.lock_on_sleep, secs) {
        let core = store.core().clone();
        cx.spawn(async move |_| core.lock().await).detach();
    }
}
pub(crate) fn report(store: &Entity<Store>, trigger: Trigger, failed: bool, cx: &mut App) {
    store.update(cx, |s, cx| {
        let unavailable = match trigger {
            Trigger::Idle => &mut s.idle_unavailable,
            Trigger::Sleep | Trigger::ScreenLocked => &mut s.session_lock_unavailable,
        };
        if std::mem::replace(unavailable, failed) != failed {
            cx.notify()
        }
    });
}
pub fn install(store: &Entity<Store>, cx: &mut App) {
    let sleep = store.clone();
    cx.on_system_sleep(move |cx| fire(sleep.read(cx), Trigger::Sleep, 0, cx)).detach();
    let mut timer = None;
    let mut watch = move |store: Entity<Store>, cx: &mut App| {
        let s = store.read(cx);
        if !s.boot().lock.password || s.settings().lock_idle_minutes == 0 {
            timer = None;
        } else if timer.is_none() {
            timer = Some(cx.spawn(async move |cx| {
                let mut failures = 0;
                while failures < ATTEMPTS {
                    cx.background_executor()
                        .timer(Duration::from_secs(if failures == 0 { lock_poll_seconds() } else { 2 }))
                        .await;
                    let result = idle_ms();
                    cx.update(|cx| {
                        report(&store, Trigger::Idle, result.is_err(), cx);
                        if let Ok(ms) = result {
                            failures = 0;
                            fire(store.read(cx), Trigger::Idle, ms / 1000, cx);
                        } else {
                            failures += 1;
                        }
                    });
                }
            }));
        }
    };
    watch(store.clone(), cx);
    cx.observe(store, watch).detach();
    #[cfg(windows)]
    windows::listen(store.clone(), cx);
}
#[cfg(not(windows))]
fn idle_ms() -> std::io::Result<u64> {
    Ok(0)
}
#[cfg(windows)]
pub(crate) use windows::{idle_ms, smoke};

#[cfg(windows)]
mod windows {
    use super::*;
    use futures::{StreamExt, channel::mpsc};
    use std::{io, ptr::null_mut, thread};
    use windows_sys::Win32::{
        Foundation::*,
        System::{LibraryLoader::GetModuleHandleW, RemoteDesktop::*, SystemInformation::GetTickCount64},
        UI::{
            Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO},
            WindowsAndMessaging::*,
        },
    };

    pub(crate) fn idle_ms() -> io::Result<u64> {
        let mut last = LASTINPUTINFO {
            cbSize: size_of::<LASTINPUTINFO>() as u32,
            dwTime: 0,
        };
        if unsafe { GetLastInputInfo(&mut last) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let now = unsafe { GetTickCount64() };
        let elapsed = u64::from((now as u32).wrapping_sub(last.dwTime));
        if elapsed > now {
            return Err(io::Error::other("last input precedes system start"));
        }
        Ok(elapsed)
    }

    unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        unsafe {
            match msg {
                WM_WTSSESSION_CHANGE if w == WTS_SESSION_LOCK as usize => {
                    PostMessageW(hwnd, WM_APP, 0, 0);
                    0
                }
                WM_CLOSE => {
                    PostQuitMessage(0);
                    0
                }
                _ => DefWindowProcW(hwnd, msg, w, l),
            }
        }
    }
    fn worker(tx: Option<mpsc::UnboundedSender<()>>, ready: futures::channel::oneshot::Sender<usize>) -> io::Result<()> {
        unsafe {
            let module = GetModuleHandleW(null_mut());
            let class = WNDCLASSW {
                lpfnWndProc: Some(proc),
                hInstance: module,
                lpszClassName: windows_sys::w!("RokanLockObserver"),
                ..std::mem::zeroed()
            };
            if RegisterClassW(&class) == 0 {
                return Err(io::Error::last_os_error());
            }
            let hwnd = CreateWindowExW(
                0,
                class.lpszClassName,
                null_mut(),
                WS_POPUP,
                0,
                0,
                0,
                0,
                null_mut(),
                null_mut(),
                module,
                null_mut(),
            );
            let mut result = Ok(());
            if hwnd.is_null() || WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION) == 0 {
                result = Err(io::Error::last_os_error())
            } else {
                if let Some(tx) = tx
                    && ready.send(hwnd as usize).is_ok()
                {
                    let mut msg = std::mem::zeroed();
                    loop {
                        match GetMessageW(&mut msg, null_mut(), 0, 0) {
                            -1 => {
                                result = Err(io::Error::last_os_error());
                                break;
                            }
                            0 => break,
                            _ if msg.message == WM_APP => {
                                if tx.unbounded_send(()).is_err() {
                                    break;
                                }
                            }
                            _ => {
                                DispatchMessageW(&msg);
                            }
                        }
                    }
                }
                if WTSUnRegisterSessionNotification(hwnd) == 0 {
                    result = Err(io::Error::last_os_error())
                }
            }
            if !hwnd.is_null() {
                DestroyWindow(hwnd);
            }
            UnregisterClassW(class.lpszClassName, module);
            result
        }
    }
    pub(crate) fn smoke() -> io::Result<()> {
        thread::spawn(|| worker(None, futures::channel::oneshot::channel().0))
            .join()
            .map_err(|_| io::Error::other("lock observer panicked"))?
    }
    pub(super) fn listen(store: Entity<Store>, cx: &mut App) {
        cx.spawn(async move |cx| {
            for attempt in 0..ATTEMPTS {
                if attempt > 0 {
                    cx.background_executor().timer(Duration::from_secs(2)).await;
                }
                let (tx, mut rx) = mpsc::unbounded();
                let (ready, handle) = futures::channel::oneshot::channel();
                let started = thread::Builder::new().spawn(move || worker(Some(tx), ready));
                if let Ok(thread) = started
                    && let Ok(hwnd) = handle.await
                {
                    let mut worker = Some(thread);
                    let quit = cx.update(|cx| {
                        report(&store, Trigger::ScreenLocked, false, cx);
                        cx.on_app_quit(move |_| {
                            if let Some(worker) = worker.take()
                                && !worker.is_finished()
                                && unsafe { PostMessageW(hwnd as HWND, WM_CLOSE, 0, 0) } != 0
                            {
                                let _ = worker.join();
                            }
                            async {}
                        })
                    });
                    while rx.next().await.is_some() {
                        cx.update(|cx| fire(store.read(cx), Trigger::ScreenLocked, 0, cx));
                    }
                    drop(quit);
                }
                cx.update(|cx| report(&store, Trigger::ScreenLocked, true, cx));
            }
        })
        .detach();
    }
}
