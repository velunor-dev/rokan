//! Mirrors Rokan/LockTriggers.swift. Even a second lock invalidates a pending unlock.
//! WTS sends window messages, so the worker owns a hidden top-level window and pumps messages.
//! LASTINPUTINFO holds only the low 32 bits of the system tick count.
//! Linux asks D-Bus, and holds a connection only while the setting that needs it is on. The app may run as a systemd user
//! service, outside every session: logind calls its graphical session `auto`, but emits signals only from the real path.
//! Mutter and KDE (`KIdleTime`) both count in milliseconds. The freedesktop draft says seconds, so only the name KDE
//! alone owns is asked. KDE knows the time on X11 only: on Wayland it answers 0 or, since Plasma 6, an error.
//! After three quick attempts Linux goes on asking at the normal pace, as the bus or the desktop may come back.
use crate::bridge::Store;
use gpui_kit::{App, Entity, Task};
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
    #[cfg(target_os = "linux")]
    let mut session = None;
    let mut watch = move |store: Entity<Store>, cx: &mut App| {
        let s = store.read(cx);
        #[cfg(target_os = "linux")]
        if !s.boot().lock.password || !s.settings().lock_on_sleep {
            session = None;
        } else if session.is_none() {
            session = Some(linux::listen(store.clone(), linux::session_locks, cx));
        }
        if !s.boot().lock.password || s.settings().lock_idle_minutes == 0 {
            timer = None;
        } else if timer.is_none() {
            #[cfg(target_os = "linux")]
            let idle = linux::idle_ms;
            #[cfg(not(target_os = "linux"))]
            let idle = async || idle_ms();
            timer = Some(watch_idle(store.clone(), idle, cx));
        }
    };
    watch(store.clone(), cx);
    cx.observe(store, watch).detach();
    #[cfg(windows)]
    windows::listen(store.clone(), cx);
}

fn watch_idle<E>(store: Entity<Store>, mut idle: impl AsyncFnMut() -> Result<u64, E> + 'static, cx: &App) -> Task<()> {
    cx.spawn(async move |cx| {
        let mut failures = 0;
        while cfg!(target_os = "linux") || failures < ATTEMPTS {
            let result = idle().await;
            cx.update(|cx| {
                report(&store, Trigger::Idle, result.is_err(), cx);
                if let Ok(ms) = result {
                    failures = 0;
                    fire(store.read(cx), Trigger::Idle, ms / 1000, cx);
                } else {
                    failures += 1;
                }
            });
            cx.background_executor().timer(retry_after(failures)).await;
        }
    })
}

fn retry_after(failures: usize) -> Duration {
    Duration::from_secs(if (1..ATTEMPTS).contains(&failures) { 2 } else { lock_poll_seconds() })
}

#[cfg(target_os = "macos")]
fn idle_ms() -> std::io::Result<u64> {
    Ok(0)
}
#[cfg(windows)]
pub(crate) use windows::{idle_ms, smoke};

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use futures::{Stream, StreamExt as _, future::ready, stream::select};
    use zbus::{Connection, OwnedObjectPath, Proxy, Result, connection::Builder, fdo::PropertiesProxy};

    const REPLY: Duration = Duration::from_secs(5);
    const LOGIND: &str = "org.freedesktop.login1";
    const SESSION: &str = "org.freedesktop.login1.Session";
    const MUTTER: &str = "org.gnome.Mutter.IdleMonitor";
    const KDE: &str = "org.kde.screensaver";

    pub(super) async fn idle_ms() -> Result<u64> {
        idle(&Builder::session().method_timeout(REPLY).build().await?).await
    }

    async fn idle(bus: &Connection) -> Result<u64> {
        let mutter = Proxy::new(bus, MUTTER, "/org/gnome/Mutter/IdleMonitor/Core", MUTTER).await?;
        if let Ok(ms) = mutter.call("GetIdletime", &()).await {
            return Ok(ms);
        }
        let kde = Proxy::new(bus, KDE, "/ScreenSaver", "org.freedesktop.ScreenSaver").await?;
        match kde.call::<_, _, u32>("GetSessionIdleTime", &()).await? {
            0 => Err(zbus::Error::Unsupported),
            ms => Ok(ms.into()),
        }
    }

    async fn locks(bus: &Connection) -> Result<impl Stream<Item = ()> + use<>> {
        let manager = Proxy::new(bus, LOGIND, "/org/freedesktop/login1", "org.freedesktop.login1.Manager").await?;
        let path: OwnedObjectPath = manager.call("GetSession", &("auto",)).await?;
        let session = Proxy::new(bus, LOGIND, path.clone(), SESSION).await?;
        let properties = PropertiesProxy::builder(bus).destination(LOGIND).path(path).build().await?;
        let asked = session.receive_signal("Lock").await?.map(drop);
        let locked = properties.receive_properties_changed().await?.filter_map(|change| {
            let hint = change
                .args()
                .ok()
                .and_then(|args| args.changed_properties().get("LockedHint").and_then(|hint| bool::try_from(hint).ok()));
            ready((hint == Some(true)).then_some(()))
        });
        Ok(select(asked, locked))
    }

    pub(super) async fn session_locks() -> Result<impl Stream<Item = ()> + use<>> {
        locks(&Builder::system().method_timeout(REPLY).build().await?).await
    }

    pub(super) fn listen<S: Stream<Item = ()> + Unpin>(store: Entity<Store>, mut connect: impl AsyncFnMut() -> Result<S> + 'static, cx: &App) -> Task<()> {
        cx.spawn(async move |cx| {
            let mut failures = 0;
            loop {
                if let Ok(mut locks) = connect().await {
                    failures = 0;
                    cx.update(|cx| report(&store, Trigger::ScreenLocked, false, cx));
                    while locks.next().await.is_some() {
                        cx.update(|cx| fire(store.read(cx), Trigger::ScreenLocked, 0, cx));
                    }
                }
                failures += 1;
                cx.update(|cx| report(&store, Trigger::ScreenLocked, true, cx));
                cx.background_executor().timer(retry_after(failures)).await;
            }
        })
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use futures::FutureExt as _;
        use std::{
            io::{BufRead as _, BufReader},
            process::{Child, Command, Stdio},
        };
        use zbus::{block_on, interface, object_server::SignalEmitter};

        struct Bus(Child, String);

        impl Bus {
            fn new() -> Self {
                let mut daemon = Command::new("dbus-daemon")
                    .args(["--session", "--nofork", "--print-address"])
                    .stdout(Stdio::piped())
                    .spawn()
                    .unwrap();
                let mut address = String::new();
                BufReader::new(daemon.stdout.take().unwrap()).read_line(&mut address).unwrap();
                Self(daemon, address.trim().to_owned())
            }

            fn connect(&self) -> Builder<'_> {
                Builder::address(self.1.as_str())
            }
        }

        impl Drop for Bus {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }

        struct Mutter;
        #[interface(name = "org.gnome.Mutter.IdleMonitor")]
        impl Mutter {
            fn get_idletime(&self) -> u64 {
                90_000
            }
        }

        struct Kde(u32);
        #[interface(name = "org.freedesktop.ScreenSaver")]
        impl Kde {
            fn get_session_idle_time(&self) -> u32 {
                self.0
            }
        }

        struct Manager;
        #[interface(name = "org.freedesktop.login1.Manager")]
        impl Manager {
            fn get_session(&self, id: &str) -> OwnedObjectPath {
                OwnedObjectPath::try_from(if id == "auto" { "/session/_32" } else { "/none" }).unwrap()
            }
        }

        struct Session(bool);
        #[interface(name = "org.freedesktop.login1.Session")]
        impl Session {
            #[zbus(property)]
            fn locked_hint(&self) -> bool {
                self.0
            }
            #[zbus(signal)]
            async fn lock(emitter: &SignalEmitter<'_>) -> Result<()>;
        }

        #[gpui_kit::test]
        fn failed_queries_go_on_until_one_succeeds(cx: &mut gpui_kit::TestAppContext) {
            let (store, _, cx) = crate::shell::tests::open(cx, rokan_app::backend::mock::MockScenario::Showcase);
            let unavailable = |cx: &mut gpui_kit::VisualTestContext| store.read_with(cx, |s, _| (s.idle_unavailable, s.session_lock_unavailable));
            let (mut queries, mut connections) = (0, 0);
            let idle = async move || {
                queries += 1;
                if queries == 6 { Ok(0) } else { Err(()) }
            };
            let connect = async move || {
                connections += 1;
                if connections == 6 {
                    Ok(futures::stream::pending())
                } else {
                    Err(zbus::Error::Unsupported)
                }
            };
            let _tasks = cx.update(|_, cx| (watch_idle(store.clone(), idle, cx), listen(store.clone(), connect, cx)));
            for (seconds, expected) in [
                (0, (true, true)),
                (2, (true, true)),
                (2, (true, true)),
                (30, (true, true)),
                (30, (true, true)),
                (30, (false, false)),
            ] {
                cx.executor().advance_clock(Duration::from_secs(seconds));
                cx.run_until_parked();
                assert_eq!(unavailable(cx), expected);
            }
            cx.executor().advance_clock(Duration::from_secs(30));
            cx.run_until_parked();
            assert_eq!(unavailable(cx), (true, false));
            store.read_with(cx, |s, _| s.core().shutdown());
        }

        #[test]
        fn idle_time_comes_from_the_desktop_that_knows_it() {
            let bus = Bus::new();
            block_on(async {
                let client = bus.connect().build().await.unwrap();
                assert!(idle(&client).await.is_err());
                let kde = bus.connect().name(KDE).serve_at("/ScreenSaver", Kde(0)).build().await.unwrap();
                assert!(idle(&client).await.is_err());
                kde.object_server().interface::<_, Kde>("/ScreenSaver").await.unwrap().get_mut().await.0 = 61_000;
                assert_eq!(idle(&client).await.unwrap(), 61_000);
                let path = "/org/gnome/Mutter/IdleMonitor/Core";
                let _mutter = bus.connect().name(MUTTER).serve_at(path, Mutter).build().await.unwrap();
                assert_eq!(idle(&client).await.unwrap(), 90_000);
            });
        }

        #[test]
        fn the_graphical_session_tells_of_locks() {
            let bus = Bus::new();
            block_on(async {
                assert!(locks(&bus.connect().build().await.unwrap()).await.is_err());
                let logind = bus.connect().name(LOGIND).serve_at("/org/freedesktop/login1", Manager);
                let logind = logind.serve_at("/session/_32", Session(false)).build().await.unwrap();
                let session = logind.object_server().interface::<_, Session>("/session/_32").await.unwrap();
                let mut locks = locks(&bus.connect().build().await.unwrap()).await.unwrap();
                for locked in [true, false] {
                    session.get_mut().await.0 = locked;
                    session.get().await.locked_hint_changed(session.signal_emitter()).await.unwrap();
                    if locked {
                        locks.next().await.unwrap();
                    }
                }
                Session::lock(session.signal_emitter()).await.unwrap();
                locks.next().await.unwrap();
                assert_eq!(locks.next().now_or_never(), None);
                drop(bus);
                assert_eq!(locks.next().await, None);
            });
        }
    }
}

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
