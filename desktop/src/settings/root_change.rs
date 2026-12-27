//! Mirrors Settings/RootChangeSheet.swift. A failed backup marker can be retried
//! without repeating the master-key change. Read words only after the picker returns.
use super::security::*;
use crate::{
    bridge::Store,
    lock::{self, recovery},
    theme::ThemeColorName::*,
    ui::*,
};
use gpui_kit::{AnyElement, App, Context, Div, Entity, Window, div, prelude::*, px};
use rokan_app::{app::RootChangeOutcome, i18n::t};

pub fn section(store: &Entity<Store>, window: &mut Window, cx: &mut App) -> AnyElement {
    mount(Page::Root, store, window, cx).into_any_element()
}
impl Vault {
    pub(super) fn root_card(&self, cx: &Context<Self>) -> Div {
        let store = self.store.read(cx);
        let theme = store.theme();
        let m = &theme.metrics;
        let lock = &store.boot().lock;
        let note = if lock.password_unknown {
            lock.password_note.clone().unwrap_or_default()
        } else {
            t(if lock.password {
                "ui-keys-root-protected"
            } else {
                "ui-keys-root-unprotected"
            })
        };
        let card = |title, note: String, action: Button| {
            hstack(theme.metrics.spacing[1])
                .flex_1()
                .min_w_0()
                .flex_wrap()
                .p(px(m.spacing[2]))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w(px(m.h40 * 3.))
                        .text_size(px(m.caption))
                        .child(div().text_color(theme.color(TextTertiary)).child(t(title)))
                        .child(div().truncate().child(note)),
                )
                .child(action.disabled(lock.password_unknown || self.busy).build(theme))
        };
        let saved = if store.settings().recovery_saved {
            "ui-security-recovery-saved"
        } else {
            "ui-security-recovery-unsaved"
        };
        div()
            .flex()
            .bg(theme.color(Panel))
            .rounded(px(m.radius_panel))
            .border(px(m.separator))
            .border_color(theme.color(Separator))
            .child(card(
                "ui-keys-root",
                if lock.password_only {
                    note
                } else {
                    format!("{} · {note}", t("ui-keys-root-stored"))
                },
                self.opener(Sheet::Root, "keys-change-root", "ui-root-change-title", cx),
            ))
            .child(div().w(px(m.separator)).bg(theme.color(Separator)))
            .child(card(
                "ui-security-recovery",
                t(saved),
                self.opener(Sheet::Recovery, "keys-recovery-show", "ui-security-recovery-show", cx),
            ))
    }
    pub(super) fn submit_recovery(&mut self, sheet: Sheet, w: &mut Window, cx: &mut Context<Self>) {
        let root = sheet == Sheet::Root;
        if sheet == Sheet::Complete {
            self.dismiss(cx)
        } else if let Some(id) = self.retry.clone() {
            self.run(w, cx, async move |core| {
                core.settings().set_recovery_saved(id).await?;
                Ok(Next::Root(RootChangeOutcome::Complete))
            });
        } else if let Some(recovery) = &self.recovery {
            let id = recovery.root_id.clone();
            self.run(w, cx, async move |core| {
                if root {
                    return core.keys().change_root_confirm().await.map(Next::Root);
                }
                core.settings().set_recovery_saved(id).await?;
                Ok(Next::Close)
            })
        } else {
            let pass = lock::take(&self.current, w, cx);
            let password = self.store.read(cx).core().state().lock.password.then_some(pass);
            if password.as_ref().is_some_and(|p| p.is_empty()) {
                self.error = Some(t("ui-security-password-empty"));
                cx.notify();
                return;
            }
            self.run(w, cx, async move |core| {
                let password = password.map(|mut p| std::mem::take(&mut *p));
                if root {
                    core.keys().change_root_start(password).await
                } else {
                    core.recovery_words(password).await
                }
                .map(Next::Reveal)
            });
        }
    }
    fn save_file(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.error = None;
        let guard = self.tickets.guard(self.store.read(cx));
        let picker = cx.prompt_for_new_path(&crate::os::home(), Some("Rokan Recovery Key.txt"));
        cx.notify();
        cx.spawn_in(w, async move |weak, cx| {
            let path = picker.await.map_err(|e| e.to_string()).and_then(|v| v.map_err(|e| e.to_string()));
            let result = match path {
                Ok(Some(path)) => {
                    let Some(words) = guard.apply(&weak, cx, |s, _| s.recovery.as_ref().map(|r| r.words.clone())).flatten() else {
                        return;
                    };
                    cx.background_executor()
                        .spawn(async move { recovery::save(&path, &words).map_err(|e| e.to_string()) })
                        .await
                }
                Ok(None) => Ok(()),
                Err(e) => Err(e),
            };
            guard.apply(&weak, cx, |s, cx| {
                s.busy = false;
                s.error = result.err();
                cx.notify()
            });
        })
        .detach()
    }
    pub(super) fn recovery_view(&self, sheet: Sheet, w: &Window, cx: &Context<Self>) -> (Div, Div, &'static str, &'static str) {
        let theme = self.store.read(cx).theme();
        let mut fields = vstack(theme.metrics.spacing[2]);
        let mut buttons = hstack(theme.metrics.spacing[1]);
        let title = if sheet == Sheet::Recovery {
            "ui-recovery-title"
        } else {
            "ui-root-change-title"
        };
        let action = if sheet == Sheet::Complete {
            fields = fields.child(t("ui-root-change-complete"));
            "ui-recovery-close"
        } else if sheet == Sheet::Retry {
            fields = fields.child(t("ui-root-change-mark-failed"));
            "ui-root-change-retry"
        } else if let Some(recovery) = &self.recovery {
            let root = sheet == Sheet::Root;
            fields = fields
                .child(t(if root { "ui-root-change-note" } else { "ui-recovery-intro" }))
                .child(recovery.view(theme, w))
                .child(div().text_color(theme.color(TextSecondary)).child(t("ui-recovery-not-wallet")));
            buttons = buttons.child(
                button(t("ui-recovery-save"), ButtonKind::Secondary, ControlSize::Regular)
                    .id("security-recovery-save")
                    .disabled(self.busy)
                    .on_click(cx.listener(|s, _, w, cx| s.save_file(w, cx)))
                    .build(theme),
            );
            if root && self.busy && self.store.read(cx).keys().busy {
                "ui-root-change-progress"
            } else if root {
                "ui-root-change-confirm"
            } else {
                "ui-recovery-saved"
            }
        } else {
            if self.store.read(cx).boot().lock.password {
                fields = fields
                    .child(t("ui-recovery-password"))
                    .child(text_input(&self.current, theme).label(t("ui-security-current-password")).build())
            }
            "ui-recovery-reveal"
        };
        (fields, buttons, title, action)
    }
}
