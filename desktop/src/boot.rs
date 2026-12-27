//! Mirrors RokanViews/BootView.swift. begin_reset reserves the boot action while confirming.
use crate::{bridge::Store, icons::icon, theme::ThemeColorName::*, ui::*};
use gpui_kit::{Context, Entity, Window, base::SelectableText, div, prelude::*, px};
use rokan_app::{
    app::{BootAction, BootScreen, BootState::*},
    i18n::t,
    icons::Icon,
};
pub struct BootView(pub Entity<Store>);
impl Render for BootView {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let reset = w.use_keyed_state("boot-reset-confirm", cx, |_, _| (None::<String>, SheetLife::default()));
        let form = matches!(self.0.read(cx).boot().screen, BootScreen::Problem(RootMissing { recoverable: true, .. }))
            .then(|| w.use_keyed_state("boot-recover-form", cx, |w, cx| crate::lock::LockView::new(self.0.clone(), w, cx)));
        let password = (reset.read(cx).0.is_some() && self.0.read(cx).boot().lock.password_only)
            .then(|| w.use_keyed_state("boot-reset-password", cx, crate::lock::NewPassword::new));
        let store = self.0.read(cx);
        let theme = store.theme();
        let m = &theme.metrics;
        let core = store.core().clone();
        let snapshot = store.boot();
        let problem = match &snapshot.screen {
            BootScreen::Problem(problem) => Some(problem),
            BootScreen::KeyStoreWaiting => None,
            _ => return div(),
        };
        let pending = snapshot.pending.is_some();
        let (glyph, title, note, steps): (_, _, _, &[&str]) = match problem {
            // Windows never asks for access.
            None => (
                Icon::Key,
                "ui-boot-denied-title",
                "ui-boot-waiting-note",
                if cfg!(windows) { &[] } else { &["ui-boot-denied-allow"] },
            ),
            Some(KeyStoreDenied { .. }) => (
                Icon::Key,
                "ui-boot-denied-title",
                "ui-boot-denied-note",
                &["ui-boot-denied-retry", "ui-boot-denied-allow"],
            ),
            Some(KeyStoreUnavailable { .. }) => (
                Icon::Warning,
                "ui-boot-unavailable-title",
                "ui-boot-unavailable-note",
                &["ui-boot-unavailable-unlock", "ui-boot-unavailable-restart"],
            ),
            Some(DataDirInUse) => (Icon::AppWindow, "ui-boot-running-title", "ui-boot-running-note", &[]),
            Some(NeedsRestart) => (Icon::ArrowClockwise, "ui-root-change-restart-title", "ui-boot-restart-note", &[]),
            Some(RootMissing { recoverable: true, .. }) => (Icon::Key, "ui-boot-missing-title", "ui-boot-recover-note", &[]),
            Some(RootMissing { .. }) => (
                Icon::Warning,
                "ui-boot-missing-title",
                "ui-boot-missing-note",
                &["ui-boot-missing-restore", "ui-boot-missing-reset"],
            ),
            Some(Failed { .. }) => (Icon::Warning, "ui-boot-failed-title", "", &["ui-boot-failed-retry", "ui-boot-failed-contact"]),
            Some(Starting | Ready | PasswordNeeded) => return div(),
        };
        let mut body = div()
            .flex()
            .flex_col()
            .gap(px(m.spacing[3]))
            .w(px(420. * m.scale))
            .pb(px(m.h48))
            .text_color(theme.color(TextSecondary))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .text_center()
                    .gap(px(m.spacing[2]))
                    .text_size(px(m.dialog_title))
                    .font_weight(SEMIBOLD)
                    .text_color(theme.color(TextEmphasis))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .h(px(m.h40))
                            .child(icon(glyph, px(m.icon * 2.), theme.color(TextSecondary))),
                    )
                    .child(div().id("boot-title").role(gpui_kit::Role::Heading).child(t(title))),
            );
        if let Some(Failed { message }) = problem {
            body = body.child(SelectableText::new("boot-error", message.clone()));
        } else {
            body = body.child(div().debug_selector(|| note.into()).child(t(note)))
        }
        if !steps.is_empty() {
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(m.spacing[0]))
                    .children(steps.iter().enumerate().map(|(i, step)| {
                        div()
                            .flex()
                            .gap(px(m.spacing[0]))
                            .when(steps.len() > 1, |e| e.child(format!("{}.", i + 1)))
                            .child(div().debug_selector(|| (*step).into()).flex_1().min_w_0().child(t(step)))
                    })),
            );
        }
        let Some(problem) = problem else { return body };
        if let KeyStoreUnavailable { message, code } = problem {
            if let Some(code) = code {
                body = body.child(div().text_size(px(m.caption)).text_color(theme.color(TextTertiary)).child(crate::overview::arg(
                    "ui-boot-system-code",
                    "code",
                    code.clone(),
                )))
            } else if *message == t("error-keystore-unconfirmed") {
                body = body.child(message.clone())
            }
        }
        let mut actions = actions_row(theme);
        if let RootMissing { recoverable, .. } = problem {
            let dialog = reset.clone();
            let start = core.clone();
            actions = actions
                .child(
                    button(
                        t("ui-boot-reset"),
                        if *recoverable { ButtonKind::Text } else { ButtonKind::Danger },
                        ControlSize::Regular,
                    )
                    .id("boot-reset")
                    .disabled(pending)
                    .on_click(move |_, _, cx| {
                        if let Some(message) = start.begin_reset() {
                            dialog.update(cx, |v, cx| {
                                *v = (Some(message), SheetLife::default());
                                cx.notify()
                            })
                        }
                    })
                    .build(theme),
                )
                .child(div().flex_1());
            if !recoverable {
                actions = actions.child(exit(theme))
            }
            body = body.child(actions).children(crate::backup::boot_buttons(self.0.read(cx), w, cx));
            body = body.children(form);
        } else {
            actions = actions.child(exit(theme));
            if !matches!(problem, NeedsRestart) {
                let retry = core.clone();
                actions = actions.child(
                    button(t("ui-retry"), ButtonKind::Primary, ControlSize::Regular)
                        .id("boot-retry")
                        .disabled(pending)
                        .on_click(move |_, _, cx| {
                            if retry.begin_boot(BootAction::Retry) {
                                let core = retry.clone();
                                cx.spawn(async move |_| {
                                    let _ = core.retry().await;
                                })
                                .detach()
                            }
                        })
                        .build(theme),
                );
            }
            body = body.child(actions);
        }
        body = body.when_some(snapshot.failure.as_ref(), |e, v| e.child(error_text("boot-error", v.message.clone(), theme)));
        if let Some(message) = reset.read(cx).0.clone() {
            let mut dialog = confirm_dialog(t("ui-reset-confirm-title"), message, t("ui-reset"), true);
            if let Some(password) = password.as_ref().map(|p| p.read(cx)) {
                dialog = dialog.disabled(!password.ready(cx)).detail(password.fields(theme, cx));
            }
            body = body.child(
                dialog
                    .life(reset.read(cx).1)
                    .on_exit({
                        let reset = reset.clone();
                        move |_, _, cx| reset.update(cx, |state, _| *state = (None, SheetLife::default()))
                    })
                    .build(theme, move |yes, w, cx| {
                        if !reset.update(cx, |v, cx| v.1.close(cx)) {
                            return;
                        }
                        if *yes {
                            let core = core.clone();
                            let password = password.as_ref().map(|p| std::mem::take(&mut *p.update(cx, |p, cx| p.take(w, cx))));
                            cx.spawn(async move |_| {
                                let _ = core.confirm_reset(password).await;
                            })
                            .detach()
                        } else {
                            core.cancel_reset()
                        }
                    }),
            );
        }
        div().child(scroll("boot-page", div().max_h(crate::frame::inner_size(w).height - px(m.h44)), ScrollAxis::Vertical).child(body))
    }
}
pub fn exit(theme: &crate::theme::Theme) -> impl IntoElement + use<> {
    button(t("ui-quit"), ButtonKind::Text, ControlSize::Regular)
        .on_click(|_, w, _| w.remove_window())
        .build(theme)
}
#[cfg(test)]
mod tests {
    use crate::{
        bridge::draw,
        shell::tests::{open, shutdown},
    };
    use gpui_kit::{Modifiers, TestAppContext, test::TestWindowExt};
    use rokan_app::{
        app::{BootAction, BootScreen},
        backend::mock::MockScenario::*,
    };
    #[gpui_kit::test]
    fn boot_states_render(cx: &mut TestAppContext) {
        for (scenario, id) in [
            (RootMissing, "boot-reset"),
            (RootMissingRecoverable, "boot-recover"),
            (KeyStoreUnavailable, "boot-retry"),
        ] {
            let (s, _, cx) = open(cx, scenario);
            cx.update(|w, _| assert!(w.try_find(id).is_some()));
            assert_eq!(cx.debug_bounds("ui-boot-missing-restore").is_some(), id == "boot-reset");
            shutdown(&s, cx);
        }
    }
    #[gpui_kit::test]
    fn a_long_step_wraps(cx: &mut TestAppContext) {
        let (s, _, cx) = open(cx, KeyStoreUnavailable);
        let [note, step] = ["ui-boot-unavailable-note", "ui-boot-unavailable-restart"].map(|id| cx.debug_bounds(id).unwrap());
        assert!(step.right() <= note.right(), "{step:?} below {note:?}");
        shutdown(&s, cx);
    }
    #[gpui_kit::test]
    fn reset_confirms_first(cx: &mut TestAppContext) {
        let (s, _, cx) = open(cx, RootMissing);
        let core = s.read_with(cx, |s, _| s.core().clone());
        for (id, pending) in [("boot-reset", Some(BootAction::Reset)), ("dialog-cancel", None)] {
            let pos = cx.update(|w, _| w.find(id).bounds().center());
            cx.simulate_click(pos, Modifiers::none());
            draw(cx);
            assert_eq!(core.state().pending, pending);
            assert!(matches!(core.state().boot, rokan_app::app::BootState::RootMissing { .. }));
        }
        shutdown(&s, cx);
    }
    #[gpui_kit::test]
    fn waiting_for_the_key_says_so(cx: &mut TestAppContext) {
        let (s, _, cx) = open(cx, KeyStoreWaiting);
        cx.update(|w, _| assert!(w.try_find("boot-retry").is_none()));
        assert!(cx.debug_bounds("ui-boot-waiting-note").is_some());
        assert_eq!(cx.debug_bounds("ui-boot-denied-allow").is_some(), !cfg!(windows));
        shutdown(&s, cx);
    }
    #[gpui_kit::test]
    fn a_slow_start_says_so_every_time(cx: &mut TestAppContext) {
        let (s, _, cx) = open(cx, KeyStoreUnavailable);
        let later = |cx: &mut gpui_kit::VisualTestContext| {
            cx.executor().advance_clock(std::time::Duration::from_millis(300));
            draw(cx);
        };
        later(cx);
        s.update(cx, |s, cx| s.show_screen(BootScreen::Starting, cx));
        draw(cx);
        assert!(cx.debug_bounds("ui-boot-starting").is_none());
        later(cx);
        assert!(cx.debug_bounds("ui-boot-starting").is_some());
        shutdown(&s, cx);
    }
}
