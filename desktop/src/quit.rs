//! Mirrors RokanKit/QuitGate.swift. Finish pending import writes before counting interrupted work.
//! Normal quit reserves the tray gate while imports settle. Relaunch snapshots work
//! immediately, so reserve the request in the window until imports have settled.
//! A sheet with unsaved changes asks first, as it does for the window's close; the quit starts over once it is discarded.
//! The answer goes to the tray at once; a declined dialog stays until its exit ends, and a new request meanwhile
//! replaces it. So does the next question: other windows can still be edited under the dialog, so a yes counts for what
//! it was asked about and the tray decides once more.
use crate::{sheet, shell::Shell, theme::Theme, ui};
use gpui_kit::{App, Context, IntoElement, Window};
use rokan_app::{sessions::ConfirmText, tray::QuitStep};

pub fn request(w: &mut Window, cx: &mut App) {
    begin(false, w, cx)
}

pub fn relaunch(w: &mut Window, cx: &mut App) {
    begin(true, w, cx)
}

/// For the tray, `--quit` and the editor windows: without a main window one opens only to ask or to show a failure.
pub(crate) fn exit(cx: &mut App) {
    let Some((store, settings)) = crate::main_window::closed(cx) else {
        return crate::main_window::with(cx, request);
    };
    let core = store.read(cx).core().clone();
    if !core.import().busy() {
        match core.tray().request_quit(false) {
            QuitStep::Go if install(&settings, false, cx) => return crate::quit(&store, cx),
            QuitStep::Go => {
                return crate::main_window::with(cx, move |w, cx| {
                    crate::shell::raise(None, w, cx);
                    if settings.read(cx).updates.explained() {
                        crate::update::show(w, cx);
                    }
                });
            }
            QuitStep::Ask(_) => core.tray().answer_quit(false),
            QuitStep::Refuse | QuitStep::Wait => {}
        }
    }
    crate::main_window::with(cx, request)
}

fn begin(relaunch: bool, w: &mut Window, cx: &mut App) {
    let Some(root) = sheet::root(w, cx) else { return };
    let shell = root.read(cx);
    if shell.quit.as_ref().is_some_and(|(_, life)| !life.closing()) || shell.settings.read(cx).updates.waiting_for_import {
        return;
    }
    if sheet::unsaved(std::rc::Rc::new(move |w, cx| begin(relaunch, w, cx)), w, cx) {
        return;
    }
    let shell = root.read(cx);
    let core = shell.store.read(cx).core();
    let tray = core.tray();
    let import = core.import();
    let step = match (relaunch, import.busy()) {
        (false, busy) => tray.request_quit(busy),
        (true, true) => QuitStep::Wait,
        (true, false) => tray.request_relaunch(),
    };
    match step {
        QuitStep::Wait => {
            let settings = shell.settings.clone();
            let waiting = move |busy, cx: &mut App| {
                settings.update(cx, |s, cx| {
                    s.updates.waiting_for_import = busy;
                    cx.notify();
                });
            };
            waiting(true, cx);
            w.spawn(cx, async move |cx| {
                import.settled().await;
                let _ = cx.update(|w, cx| {
                    waiting(false, cx);
                    if relaunch {
                        begin(true, w, cx);
                    } else {
                        finish(tray.after_settle(), false, w, cx);
                    }
                });
            })
            .detach();
        }
        QuitStep::Ask(_) if relaunch => finish(tray.after_settle(), true, w, cx),
        step => finish(step, relaunch, w, cx),
    }
}

fn finish(step: QuitStep, relaunch: bool, w: &mut Window, cx: &mut App) {
    match step {
        QuitStep::Go => {
            if let Some(root) = sheet::root(w, cx) {
                let settings = root.read(cx).settings.clone();
                if install(&settings, relaunch, cx) {
                    close(w, cx);
                } else if settings.read(cx).updates.explained() {
                    crate::update::show(w, cx);
                }
            }
        }
        QuitStep::Ask(text) => {
            crate::shell::raise(None, w, cx);
            if let Some(root) = sheet::root(w, cx) {
                root.update(cx, |s, cx| {
                    s.settings.update(cx, |s, _| s.updates.relaunch = relaunch);
                    s.quit = Some((text, ui::SheetLife::default()));
                    cx.notify()
                })
            }
        }
        QuitStep::Refuse | QuitStep::Wait => {}
    }
}

fn install(settings: &gpui_kit::Entity<crate::settings::SettingsView>, relaunch: bool, cx: &mut App) -> bool {
    settings.update(cx, |s, cx| {
        let ok = s.updates.install(relaunch);
        if !ok {
            s.store.read(cx).core().tray().abandon_quit();
            cx.notify();
        }
        ok
    })
}

#[allow(clippy::disallowed_methods)]
fn close(w: &mut Window, cx: &mut App) {
    sheet::dismiss(w, cx);
    w.remove_window()
}
pub fn dialog(text: &ConfirmText, life: ui::SheetLife, t: &Theme, cx: &Context<Shell>) -> impl IntoElement {
    ui::confirm_dialog(text.title.clone(), text.message.clone(), text.action.clone(), false)
        .life(life)
        .on_exit(cx.listener(|s, _, _, cx| {
            if s.quit.as_ref().is_some_and(|(_, life)| life.closing()) {
                s.quit = None;
                let manage = s.store.read(cx).features.manage.clone();
                manage.update(cx, |_, cx| cx.notify());
                cx.notify()
            }
        }))
        .build(t, |yes, w, cx| {
            if let Some(root) = sheet::root(w, cx) {
                let answered = root.update(cx, |s, cx| {
                    cx.notify();
                    s.quit.as_mut().is_some_and(|(_, life)| life.close(cx))
                });
                if !answered {
                    return;
                }
                let shell = root.read(cx);
                let (tray, relaunch) = (shell.store.read(cx).core().tray(), shell.settings.read(cx).updates.relaunch);
                tray.answer_quit(*yes);
                if *yes {
                    let step = match tray.request_quit(false) {
                        QuitStep::Ask(_) if relaunch => {
                            tray.answer_quit(false);
                            tray.request_relaunch()
                        }
                        step => step,
                    };
                    finish(step, relaunch, w, cx)
                }
            }
        })
        .above(2)
}
