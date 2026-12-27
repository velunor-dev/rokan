//! TrayPanel.swift and PinPanel.swift share a seven-unit floating panel. Shots mount
//! the same view over the shell. Only native popups own a separate window.
pub(crate) mod icons;
#[cfg(any(target_os = "linux", test))]
pub(crate) mod menu;
mod panel;
pub(crate) mod pins;
#[cfg(any(windows, test))]
pub(crate) mod placement;
use crate::{
    bridge::{Models, Store},
    theme::{Theme, ThemeColorName, ThemeColorName::*},
    ui::{self, ButtonKind, ButtonState, ControlSize},
};
use gpui_kit::{App, Context, Div, Entity, FocusHandle, FontWeight, Window, div, prelude::*, px};
use rokan_app::{
    app::{AppError, AppPage, ModelId},
    i18n::{label_count, t},
    monitor::MonitorSlot,
    tray::TrayIcon,
};
use std::{
    collections::HashMap,
    sync::atomic::{AtomicU64, Ordering},
};

#[cfg(any(not(target_os = "macos"), test))]
pub(crate) fn icon_update(store: &Store, models: &Models) -> Option<TrayIcon> {
    models
        .0
        .iter()
        .any(|m| matches!(m, ModelId::Tray | ModelId::Pins | ModelId::App | ModelId::Settings | ModelId::Monitor))
        .then(|| store.core().tray().icon())
}

#[cfg(any(not(target_os = "macos"), test))]
pub(crate) fn label(icon: TrayIcon) -> &'static str {
    match icon {
        TrayIcon::Normal => "ui-tray-label",
        TrayIcon::Attention => "ui-tray-label-attention",
        TrayIcon::Locked => "ui-tray-label-locked",
    }
}

#[cfg(test)]
#[gpui_kit::test]
fn monitor_event_with_panel_closed_skips_full_snapshot(cx: &mut gpui_kit::TestAppContext) {
    let store = crate::bridge::loaded_hosts(cx, rokan_app::backend::mock::MockScenario::Showcase);
    store.read_with(cx, |s, _| {
        let tray = s.core().tray();
        let expected = tray.state().icon;
        let before = tray.mock_snapshot_count();
        for events in [vec![ModelId::Monitor], vec![ModelId::Monitor, ModelId::Tray]] {
            assert_eq!(icon_update(s, &Models(events.into_iter().collect())), Some(expected));
        }
        assert_eq!(tray.mock_snapshot_count(), before);
        s.core().shutdown();
    });
}

pub(crate) static DRAWS: AtomicU64 = AtomicU64::new(0);
pub(crate) fn draws() -> u64 {
    DRAWS.load(Ordering::Relaxed)
}
pub(crate) fn readings(store: &Store, cx: &App, count: usize) -> bool {
    let pins = store.core().pins().state();
    let usage = &store.features.monitor.read(cx).usage;
    pins.rows.len() >= count
        && pins
            .rows
            .iter()
            .take(count)
            .all(|r| usage.get(&r.connection).is_some_and(|u| u.cpu.is_some() && u.memory.is_some()))
}
#[cfg(any(windows, test))]
pub(crate) fn show_pins(locked: bool, hide: bool) -> bool {
    !locked || !hide
}
pub(crate) fn state(disabled: bool) -> ButtonState {
    if disabled { ButtonState::Disabled } else { ButtonState::Normal }
}

pub(crate) struct Panel {
    store: Entity<Store>,
    pin: Option<String>,
    popup: bool,
    #[cfg(windows)]
    pub anchor: Option<tray_icon::Rect>,
    focus: FocusHandle,
    pending: HashMap<String, bool>,
    error: Option<String>,
}
impl Panel {
    pub(crate) fn new(store: Entity<Store>, popup: bool, pin: Option<String>, w: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        let core = store.read(cx).core().clone();
        if let Some(id) = &pin {
            let monitor = core.monitor();
            let owner = cx.entity_id().to_string();
            monitor.claim(MonitorSlot::Pin, owner.clone(), Some(id.clone()));
            cx.on_release(move |_, _| monitor.release(MonitorSlot::Pin, owner)).detach();
        } else if popup && core.tray().icon() != TrayIcon::Locked {
            let request = core.ai().refresh_history();
            cx.spawn(async move |_, _| {
                let _ = request.wait().await;
            })
            .detach();
        }
        if popup {
            focus.focus(w, cx);
            let navigating = ui::pause(w, cx);
            cx.on_release(move |_, _| ui::resume(navigating)).detach();
            cx.observe_window_activation(w, |_, w, _| {
                if !w.is_window_active() {
                    w.remove_window()
                }
            })
            .detach();
        }
        let guard = crate::lock::Guard::new(store.read(cx));
        cx.subscribe_in(&store, w, move |s, _, models: &Models, w, cx| {
            let dirty = &models.0;
            if !guard.valid()
                || (dirty.contains(&ModelId::Pins) && s.pin.as_ref().is_some_and(|id| !core.pins().state().rows.iter().any(|r| r.connection == *id)))
            {
                s.dismiss(w);
            } else if dirty.iter().any(|m| {
                matches!(m, ModelId::Settings | ModelId::App | ModelId::Tray | ModelId::Pins | ModelId::Ai) || (*m == ModelId::Monitor && s.pin.is_some())
            }) {
                cx.notify()
            }
        })
        .detach();
        Self {
            store,
            pin,
            popup,
            focus,
            #[cfg(windows)]
            anchor: None,
            pending: HashMap::new(),
            error: None,
        }
    }
    fn allowed(&self, cx: &App) -> bool {
        let tray = self.store.read(cx).core().tray();
        !tray.quit_pending() && tray.icon() != TrayIcon::Locked
    }
    fn dismiss(&self, w: &mut Window) {
        if self.popup {
            w.remove_window()
        }
    }
    fn dispatch(&self, w: &mut Window, cx: &mut App, f: impl FnOnce(&mut Window, &mut App) + 'static) {
        self.dismiss(w);
        cx.defer(move |cx| crate::main_window::with(cx, f));
    }
    fn open(&self, page: Option<AppPage>, w: &mut Window, cx: &mut App) {
        let tray = self.store.read(cx).core().tray();
        if !tray.quit_pending() && (page.is_none() || tray.icon() != TrayIcon::Locked) {
            self.dispatch(w, cx, move |w, cx| crate::shell::raise(page, w, cx))
        }
    }
    fn run(&mut self, key: String, on: bool, work: impl Future<Output = Result<(), AppError>> + 'static, cx: &mut Context<Self>) {
        if !self.allowed(cx) || self.pending.contains_key(&key) {
            return;
        }
        self.pending.insert(key.clone(), on);
        self.error = None;
        cx.notify();
        cx.spawn(async move |weak, cx| {
            let error = work.await.err().map(|e| e.to_string());
            let _ = weak.update(cx, |s, cx| {
                s.pending.remove(&key);
                s.error = error;
                cx.notify()
            });
        })
        .detach()
    }
}

impl Render for Panel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let store = self.store.read(cx);
        let theme = store.theme();
        let m = &theme.metrics;
        let mut body = ui::floating(theme)
            .flex()
            .flex_col()
            .w(px(m.h40 * 7.))
            .max_h_full()
            .text_size(px(m.body))
            .text_color(theme.color(Text))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|s, event: &gpui_kit::KeyDownEvent, w, _| {
                if event.keystroke.key == "escape" {
                    s.dismiss(w)
                }
            }));
        if let Some(id) = &self.pin {
            if store.core().tray().icon() == TrayIcon::Locked {
                return div();
            }
            if let Some(r) = store.core().pins().state().rows.into_iter().find(|r| r.connection == *id) {
                body = body.child(self.pin_panel(r, cx));
            }
        } else {
            body = body.child(self.contents(store.core().tray().state(), cx));
        }
        body = body.child(ui::presses());
        #[cfg(windows)]
        if let Some(placement) = self.anchor.and_then(crate::os::tray::placement) {
            let (width, height) = placement.limit(m.h40 * 7., m.h40 * 20.);
            return div()
                .child(body.w(px(width)).max_h(px(height)).flex_none().rounded_none().border_0().shadow_none())
                .on_children_prepainted(move |bounds, w, cx| {
                    let size = bounds[0].size;
                    let target = placement.bounds(size.width.into(), size.height.into());
                    w.defer(cx, move |w, _| crate::os::tray::place(w, target));
                });
        }
        body
    }
}
#[test]
fn locked_hides_pins_when_configured() {
    for locked in [false, true] {
        assert!(show_pins(locked, false));
        assert_eq!(show_pins(locked, true), !locked);
    }
}
