//! tray-icon restores its own entries on TaskbarCreated. All handle updates stay
//! on GPUI's message thread. The main HWND receives theme changes even when hidden.
//! Popup coordinates and the monitor work area are both physical pixels.
//! The popup fills its window, which has an invisible frame at three sides. The edge, the shadow and the round corners of
//! Windows 11 are the system's: a panel with its own would show the window behind its corners.
use crate::{
    bridge::{Models, Store},
    tray::{
        self, Panel,
        icons::{Cache, Image},
        pins,
        placement::Placement,
    },
};
use futures::{StreamExt, channel::mpsc};
use gpui_kit::{AnyWindowHandle, App, AppContext as _, BorrowAppContext as _, Entity, Window, WindowBounds, WindowKind, WindowOptions, px, size};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use rokan_app::{
    i18n::{label_count, t},
    pins::PinState,
    tray::TrayIcon,
};
use std::sync::{OnceLock, atomic::Ordering};
use tray_icon::{MouseButton, MouseButtonState, Rect, TrayIconBuilder, TrayIconEvent};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::{Dwm::*, Gdi::*},
    UI::{
        HiDpi::*,
        Shell::{DefSubclassProc, SetWindowSubclass},
        WindowsAndMessaging::*,
    },
};

pub(super) fn hwnd(w: &Window) -> Option<HWND> {
    match HasWindowHandle::window_handle(w).ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get() as HWND),
        _ => None,
    }
}
pub(crate) fn hidden(w: &Window) -> bool {
    hwnd(w).is_some_and(|h| unsafe { IsWindowVisible(h) == 0 })
}

pub fn show(w: &Window, visible: bool) {
    if let Some(hwnd) = hwnd(w) {
        unsafe {
            ShowWindowAsync(hwnd, if visible { SW_SHOW } else { SW_HIDE });
        }
    }
}

enum Event {
    Theme,
    Click(String, Rect),
}
static EVENTS: OnceLock<mpsc::UnboundedSender<Event>> = OnceLock::new();
unsafe extern "system" fn settings(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM, _: usize, _: usize) -> LRESULT {
    if matches!(msg, WM_SETTINGCHANGE | WM_DPICHANGED | WM_DISPLAYCHANGE)
        && let Some(tx) = EVENTS.get()
    {
        let _ = tx.unbounded_send(Event::Theme);
    }
    unsafe { DefSubclassProc(hwnd, msg, w, l) }
}

fn light() -> bool {
    windows_registry::CURRENT_USER
        .open(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize")
        .and_then(|k| k.get_u32("SystemUsesLightTheme"))
        .is_ok_and(|n| n != 0)
}
fn monitor(rect: Rect) -> HMONITOR {
    unsafe {
        MonitorFromPoint(
            POINT {
                x: rect.position.x as i32,
                y: rect.position.y as i32,
            },
            MONITOR_DEFAULTTONEAREST,
        )
    }
}
fn dpi(m: HMONITOR) -> u32 {
    let (mut x, mut y) = (0, 0);
    unsafe {
        if GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut x, &mut y) == 0 {
            x
        } else {
            GetDpiForSystem()
        }
    }
}

#[derive(Default)]
struct Slot {
    handle: Option<tray_icon::TrayIcon>,
    cache: Cache,
    caption: String,
    size: u32,
}
impl Slot {
    fn update(&mut self, id: &str, key: Image, light: bool, label: String) -> Result<(), tray_icon::Error> {
        if self.size == 0 {
            let dpi = self
                .handle
                .as_ref()
                .and_then(|h| h.rect())
                .map_or_else(|| unsafe { GetDpiForSystem() }, |r| dpi(monitor(r)));
            self.size = unsafe { GetSystemMetricsForDpi(SM_CXSMICON, dpi) } as u32;
        }
        let size = self.size;
        if let Some(pixels) = self.cache.update(key, size, light) {
            let icon = tray_icon::Icon::from_rgba(pixels, size, size).expect("square RGBA raster");
            if let Some(handle) = &self.handle {
                handle.set_icon(Some(icon))?;
            } else {
                self.handle = Some(
                    TrayIconBuilder::new()
                        .with_id(id)
                        .with_icon(icon)
                        .with_tooltip(&label)
                        .with_menu_on_left_click(false)
                        .with_menu_on_right_click(false)
                        .build()?,
                );
                self.caption = label;
                self.size = 0;
                return Ok(());
            }
            if !id.is_empty() {
                tray::DRAWS.fetch_add(1, Ordering::Relaxed);
            }
        }
        if self.caption != label
            && let Some(handle) = &self.handle
        {
            handle.set_tooltip(Some(&label))?;
            self.caption = label;
        }
        Ok(())
    }
}

#[derive(Default)]
struct Icons {
    light: bool,
    main: Slot,
    pins: Vec<(String, Slot)>,
}
impl gpui_kit::Global for Icons {}
pub(crate) fn available(cx: &App) -> bool {
    cx.try_global::<Icons>().is_some_and(|icons| icons.main.handle.is_some())
}
impl Icons {
    fn refresh_theme(&mut self, store: &Store, cx: &App) {
        self.light = light();
        self.main.size = 0;
        for (_, slot) in &mut self.pins {
            slot.size = 0
        }
        self.refresh(store, cx, store.core().tray().icon());
    }

    fn refresh(&mut self, store: &Store, cx: &App, state: TrayIcon) {
        let locked = state == TrayIcon::Locked;
        let title = t(match state {
            TrayIcon::Normal => "ui-tray-label",
            TrayIcon::Attention => "ui-tray-label-attention",
            TrayIcon::Locked => "ui-tray-label-locked",
        });
        if let Err(e) = self.main.update("", Image::Main(state), self.light, title) {
            self.main.cache = Cache::default();
            eprintln!("tray icon: {e}");
        }
        let snapshot = &store.pins;
        if !tray::show_pins(locked, snapshot.hide_when_locked) {
            self.pins.clear();
            return;
        }
        let usage = &store.features.monitor.read(cx).usage;
        for (idx, r) in snapshot.rows.iter().enumerate() {
            if self.pins.get(idx).is_none_or(|(id, _)| *id != r.connection) {
                self.pins.truncate(idx);
                self.pins.push((r.connection.clone(), Slot::default()));
            }
            let live = r.state == PinState::Live;
            let u = usage.get(&r.connection).filter(|_| live);
            let key = pins::image(snapshot.style, &snapshot.metrics, live, u).themed(store.theme());
            let name = if locked {
                label_count("ui-pin-ordinal".into(), idx as u32 + 1)
            } else {
                r.name.clone()
            };
            let caption = pins::caption(name, r.state, snapshot.metrics.iter().map(|&m| (m, pins::sample(m, u).0)));
            let (id, slot) = &mut self.pins[idx];
            if let Err(e) = slot.update(id, key, self.light, caption) {
                slot.cache = Cache::default();
                eprintln!("pin icon: {e}");
            }
        }
        self.pins.truncate(snapshot.rows.len())
    }
}

pub(crate) fn placement(rect: Rect) -> Option<Placement> {
    let monitor = monitor(rect);
    let mut info: MONITORINFO = unsafe { std::mem::zeroed() };
    info.cbSize = size_of::<MONITORINFO>() as u32;
    if unsafe { GetMonitorInfoW(monitor, &mut info) } == 0 {
        return None;
    }
    let work = info.rcWork;
    Some(Placement {
        work: [work.left, work.top, work.right, work.bottom],
        icon: [rect.position.x as i32, rect.position.y as i32, rect.size.width as i32, rect.size.height as i32],
        scale: dpi(monitor) as f32 / 96.,
    })
}

pub(crate) fn place(w: &Window, [left, top, width, height]: [i32; 4]) {
    let Some(hwnd) = hwnd(w) else { return };
    unsafe {
        let (mut old, mut inner, mut origin): (RECT, RECT, POINT) = std::mem::zeroed();
        if GetWindowRect(hwnd, &mut old) == 0 || GetClientRect(hwnd, &mut inner) == 0 || ClientToScreen(hwnd, &mut origin) == 0 {
            return;
        }
        if [origin.x, origin.y, inner.right, inner.bottom] != [left, top, width, height] {
            let (x, y) = (left - origin.x + old.left, top - origin.y + old.top);
            let (wide, high) = (old.right - old.left - inner.right, old.bottom - old.top - inner.bottom);
            SetWindowPos(hwnd, HWND_TOPMOST, x, y, width + wide, height + high, SWP_NOACTIVATE);
        }
    }
}

fn dress(w: &Window) {
    let Some(hwnd) = hwnd(w) else { return };
    for (attribute, value) in [(DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND as u32), (DWMWA_BORDER_COLOR, DWMWA_COLOR_DEFAULT)] {
        unsafe { DwmSetWindowAttribute(hwnd, attribute as u32, (&raw const value).cast(), size_of::<u32>() as u32) };
    }
}

pub(crate) fn install(main: AnyWindowHandle, store: Entity<Store>, cx: &mut App) {
    let (tx, mut rx) = mpsc::unbounded();
    let _ = EVENTS.set(tx.clone());
    TrayIconEvent::set_event_handler(Some(move |event| {
        if let TrayIconEvent::Click {
            id,
            rect,
            button: MouseButton::Left | MouseButton::Right,
            button_state: MouseButtonState::Up,
            ..
        } = event
        {
            let _ = tx.unbounded_send(Event::Click(id.0, rect));
        }
    }));
    let _ = main.update(cx, |_, w, _| {
        if let Some(handle) = hwnd(w) {
            unsafe {
                SetWindowSubclass(handle, Some(settings), 1, 0);
            }
        }
    });
    let mut icons = Icons::default();
    icons.refresh_theme(store.read(cx), cx);
    cx.set_global(icons);
    if !available(cx) {
        let _ = main.update(cx, |_, w, cx| crate::shell::raise(None, w, cx));
    }
    cx.subscribe(&store, move |store, models: &Models, cx| {
        if let Some(icon) = tray::icon_update(store.read(cx), models) {
            cx.update_global(|icons: &mut Icons, cx| icons.refresh(store.read(cx), cx, icon));
        }
    })
    .detach();
    cx.spawn(async move |cx| {
        let mut popup: Option<(String, AnyWindowHandle)> = None;
        while let Some(event) = rx.next().await {
            let Event::Click(id, rect) = event else {
                cx.update(|cx| cx.update_global(|icons: &mut Icons, cx| icons.refresh_theme(store.read(cx), cx)));
                continue;
            };
            if let Some((shown, window)) = popup.take()
                && window.update(cx, |_, w, _| w.remove_window()).is_ok()
                && shown == id
            {
                continue;
            }
            let core = cx.update(|cx| store.read(cx).core().clone());
            let tray = core.tray();
            if tray.quit_pending() {
                continue;
            }
            if !id.is_empty() && tray.icon() == TrayIcon::Locked {
                let _ = main.update(cx, |_, w, cx| crate::shell::raise(None, w, cx));
                continue;
            }
            let guard = cx.update(|cx| crate::lock::Guard::new(store.read(cx)));
            let opened = cx.update(|cx| {
                let m = &store.read(cx).theme().metrics;
                let options = WindowOptions {
                    kind: WindowKind::PopUp,
                    titlebar: None,
                    show: false,
                    is_movable: false,
                    is_minimizable: false,
                    is_resizable: false,
                    window_bounds: Some(WindowBounds::centered(None, size(px(m.h40 * 7.), px(m.h40 * 8.)), cx)),
                    ..Default::default()
                };
                let store = store.clone();
                let pin = (!id.is_empty()).then(|| id.clone());
                gpui_kit::open_window(options, cx, move |w, cx| {
                    cx.new(|cx| {
                        let mut panel = Panel::new(store, main, pin, w, cx);
                        panel.anchor = Some(rect);
                        panel
                    })
                })
            });
            match opened.await {
                Ok((window, _)) => {
                    let _ = window.update(cx, |_, w, _| {
                        if !guard.valid() || (!id.is_empty() && !core.pins().state().rows.iter().any(|r| r.connection == id)) {
                            w.remove_window();
                            return;
                        }
                        dress(w);
                        w.activate_window()
                    });
                    popup = Some((id, window))
                }
                Err(error) => eprintln!("tray popup: {error}"),
            }
        }
    })
    .detach()
}
