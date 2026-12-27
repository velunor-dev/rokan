//! The cloud restore method is a system segmented Picker in CloudRestoreSheet.swift, not a SegControl, so it stays still.
use super::*;
use crate::{cloud::cloud_restore, overview::arg};
use gpui_kit::base::input::InputEvent;
use rokan_app::app::RestoreStep::*;

struct Restore {
    life: ui::SheetLife,
    store: Entity<Store>,
    input: Entity<InputState>,
    code: Entity<InputState>,
    password: Entity<lock::NewPassword>,
    use_code: bool,
    reviewed: bool,
}
pub(super) fn view(ticket: u64, store: Entity<Store>, w: &mut Window, cx: &mut App) -> AnyElement {
    let key = if matches!(store.read(cx).restore.step, Some(Password)) {
        "restore-password"
    } else {
        "restore"
    };
    w.use_keyed_state((key, ticket as usize), cx, |w, cx| new_form(key, store, w, cx))
        .into_any_element()
}
fn new_form(key: &str, store: Entity<Store>, w: &mut Window, cx: &mut Context<Restore>) -> Restore {
    lock::on_lock(&store, w, cx, |f, w, cx| {
        lock::take(&f.input, w, cx);
        lock::take(&f.code, w, cx);
        f.password.update(cx, |p, cx| p.take(w, cx));
        f.use_code = false;
        f.reviewed = false;
        f.life.close(cx);
    });
    let s = store.read(cx);
    let core = s.core().clone();
    let label = t(if key == "restore-password" {
        "ui-lock-password"
    } else {
        "ui-lock-recovery-words"
    });
    let input = ui::input_state(label.clone(), label, true, w, cx);
    let code = ui::input_state(t("ui-cloud-code"), t("ui-cloud-code"), true, w, cx);
    let password = cx.new(|cx| lock::NewPassword::new(w, cx));
    cx.observe(&password, |_, _, cx| cx.notify()).detach();
    cx.observe(&input, |_: &mut Restore, _, cx| cx.notify()).detach();
    cx.subscribe(&code, move |_: &mut Restore, _, event: &InputEvent, cx| {
        cx.notify();
        if matches!(event, InputEvent::Change) {
            core.pairing_edited();
        }
    })
    .detach();
    Restore {
        store,
        input,
        code,
        password,
        use_code: false,
        life: Default::default(),
        reviewed: false,
    }
}

use rokan_app::app::restore_plan;
impl Restore {
    fn reply(&mut self, ok: &bool, w: &mut Window, cx: &mut Context<Self>) {
        let s = self.store.read(cx);
        let core = s.core().clone();
        let r = &s.restore;
        if r.restoring || self.life.closing() {
            return;
        }
        if !ok {
            lock::take(&self.input, w, cx);
            lock::take(&self.code, w, cx);
            self.password.update(cx, |p, cx| p.take(w, cx));
            self.life.close(cx);
            return;
        }
        if r.busy {
            return;
        }
        if matches!(r.step, Some(Words | Password)) && ui::input_is_empty(self.field(), cx) {
            return;
        }
        let ticket = r.presentation;
        match &r.step {
            Some(step @ (Password | Words)) => {
                let password = matches!(step, Password);
                let value = std::mem::take(&mut *lock::take(self.field(), w, cx));
                if password {
                    core.submit_restore(ticket, Some(value), None)
                } else if self.use_code {
                    core.claim_pairing(value)
                } else {
                    core.submit_restore(ticket, None, Some(value))
                }
            }
            Some(Confirm { replaces_data, same_root, .. }) => {
                let plan = restore_plan(*same_root, *replaces_data, r.root_missing, s.boot().lock.password);
                if r.preview.is_some() && !self.reviewed && plan.review {
                    self.reviewed = true;
                    cx.notify()
                } else {
                    let asked = plan.new_root && s.boot().lock.password_only;
                    let password = asked.then(|| std::mem::take(&mut *self.password.update(cx, |p, cx| p.take(w, cx))));
                    core.confirm_restore(ticket, password)
                }
            }
            Some(Failed) => core.close_restore(),
            _ => {}
        }
    }
    fn field(&self) -> &Entity<InputState> {
        if self.use_code { &self.code } else { &self.input }
    }
    fn switch(&mut self, index: &usize, w: &mut Window, cx: &mut Context<Self>) {
        self.use_code = *index == 1;
        self.store.read(cx).core().reset_restore_input();
        lock::take(&self.input, w, cx);
        lock::take(&self.code, w, cx);
        cx.notify();
    }
    fn scan(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let core = self.store.read(cx).core().clone();
        let Some(ticket) = core.begin_scan() else { return };
        let picker = lock::choose_file(cx);
        let renderer = cx.svg_renderer().clone();
        cx.spawn_in(w, async move |weak, cx| {
            let path = match picker.await {
                Ok(Some(p)) => p,
                Ok(None) => return,
                Err(_) => {
                    core.finish_scan(ticket, None);
                    return;
                }
            };
            let code = cx.background_executor().spawn(async move { cloud_restore::scan(&path, renderer) }).await;
            let _ = weak.update_in(cx, |s, w, cx| {
                if core.finish_scan(ticket, code.clone())
                    && let Some(text) = code
                {
                    ui::fill_input(&s.code, text, w, cx);
                }
            });
        })
        .detach()
    }
}
impl Render for Restore {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let busy = self.store.read(cx).restore.busy;
        for input in [&self.input, &self.code] {
            if input.read(cx).is_editable() == busy {
                input.update(cx, |i, cx| i.set_disabled(busy, cx))
            }
        }
        let s = self.store.read(cx);
        let theme = s.theme();
        let r = &s.restore;
        let life = self.life;
        let exit = || cx.listener(|s: &mut Self, _: &(), _, cx| s.store.read(cx).core().close_restore());
        let cloud = r.cloud_backup.is_some();
        let mut fields = ui::vstack(theme.metrics.spacing[2]);
        let mut label = "ui-continue";
        let mut danger = false;
        match &r.step {
            Some(Checking) => {
                fields = fields.child(
                    r.cloud_backup
                        .as_ref()
                        .map(|b| arg("ui-cloud-downloading", "size", rokan_app::format::file_bytes(b.size)))
                        .unwrap_or_else(|| t("ui-backup-checking")),
                )
            }
            Some(Password) => {
                fields = fields
                    .child(t(if cloud { "ui-cloud-restore-password" } else { "ui-backup-restore-password" }))
                    .child(ui::text_input(&self.input, theme).build())
            }
            Some(Words) => {
                if cloud {
                    fields = fields.child(t("ui-cloud-no-key")).child(
                        ui::seg_control(
                            "restore-method",
                            ["ui-cloud-enter-words", "ui-cloud-use-code"]
                                .map(|id| ui::Choice::new(t(id)).disabled(r.busy))
                                .into(),
                            self.use_code as usize,
                            Regular,
                            theme,
                            cx.listener(Self::switch),
                        )
                        .sliding(false),
                    );
                }
                fields = if self.use_code {
                    fields.child(t("ui-cloud-code-note")).child(ui::text_input(&self.code, theme).build()).child(
                        button("restore-scan", "ui-cloud-scan")
                            .disabled(r.busy)
                            .on_click(cx.listener(|s, _, w, cx| s.scan(w, cx)))
                            .build(theme),
                    )
                } else {
                    fields.child(t("ui-backup-restore-words")).child(ui::text_input(&self.input, theme).build())
                };
            }
            Some(Confirm {
                created,
                same_root,
                replaces_data,
            }) => {
                let plan = restore_plan(*same_root, *replaces_data, r.root_missing, s.boot().lock.password);
                if let Some(preview) = r.preview.as_ref().filter(|_| !self.reviewed) {
                    fields = fields.child(cloud_restore::preview(preview, s, &plan, cx));
                    danger = true;
                    label = if plan.review { "ui-cloud-restart-more" } else { "ui-cloud-restart-confirm" };
                } else if !r.busy {
                    let (title, note, action) = if let Some(at) = r.undo_at {
                        (
                            "ui-cloud-undo-title",
                            arg("ui-cloud-undo-note", "time", crate::cloud::time(at)),
                            "ui-cloud-undo-confirm",
                        )
                    } else {
                        (
                            "ui-backup-restore-question",
                            arg("ui-backup-created", "time", created.clone()),
                            if cloud { "ui-cloud-restart-confirm" } else { "ui-backup-restore-confirm" },
                        )
                    };
                    let asked = (plan.new_root && s.boot().lock.password_only).then(|| self.password.read(cx));
                    fields = fields.children(cloud_restore::notice(s, &plan, cx)).children(plan.notes.iter().map(|id| {
                        t(match id.as_str() {
                            "ui-backup-restore-no-password" if asked.is_some() => "ui-boot-password-required",
                            id => id,
                        })
                    }));
                    fields = fields
                        .children(asked.map(|p| p.fields(theme, cx)))
                        .children(r.problem.as_ref().map(|e| ui::error_text("restore-problem", e.clone(), theme)));
                    return ui::confirm_dialog(t(title), note, t(action), true)
                        .detail(fields)
                        .disabled(asked.is_some_and(|p| !p.ready(cx)))
                        .life(life)
                        .on_exit(exit())
                        .build(theme, cx.listener(Self::reply))
                        .into_any_element();
                } else {
                    fields = fields.child(t("ui-backup-checking"))
                }
            }
            Some(Failed) => label = "ui-close",
            None => return div().into_any_element(),
        }
        fields = fields.children(r.problem.as_ref().map(|e| crate::cloud::account::error(e, r.problem_action, theme)));
        let actions = ui::hstack(theme.metrics.spacing[2])
            .child(
                button("restore-cancel", "ui-cancel")
                    .disabled(r.restoring)
                    .on_click(cx.listener(|s, _, w, cx| s.reply(&false, w, cx)))
                    .build(theme),
            )
            .when(!matches!(r.step, Some(Failed | Checking)), |a| {
                a.child(
                    ui::button(t(label), if danger { Danger } else { Primary }, Regular)
                        .id("restore-submit")
                        .disabled(r.busy || (matches!(r.step, Some(Words | Password)) && ui::input_is_empty(self.field(), cx)))
                        .on_click(cx.listener(|s, _, w, cx| s.reply(&true, w, cx)))
                        .build(theme),
                )
            });
        let fields = ui::scroll(
            "restore-fields",
            div().max_h(crate::frame::inner_size(w).height * 0.62).child(fields),
            ui::ScrollAxis::Vertical,
        );
        if cloud {
            return ui::compact_dialog(t("ui-cloud-restore"), fields, actions, false, theme, cx.listener(Self::reply))
                .life(life)
                .on_exit(exit())
                .into_any_element();
        }
        ui::form_dialog(
            t("ui-backup-restore-title"),
            (!r.file_name.is_empty()).then(|| r.file_name.clone().into()),
            fields,
            actions,
            theme,
            cx.listener(Self::reply),
        )
        .life(life)
        .on_exit(exit())
        .into_any_element()
    }
}

#[gpui_kit::test]
fn hidden_lock_clears_restore(cx: &mut gpui_kit::TestAppContext) {
    let (store, _, cx) = crate::shell::tests::open(cx, rokan_app::backend::mock::MockScenario::Showcase);
    let core = store.read_with(cx, |s, _| s.core().clone());
    futures::executor::block_on(core.set_password(None, "temporary-password".into())).unwrap();
    let form = cx.update(|w, cx| {
        let form = cx.new(|cx| new_form("restore", store.clone(), w, cx));
        form.update(cx, |f, cx| {
            for input in [&f.input, &f.code] {
                ui::fill_input(input, "fixture", w, cx)
            }
            f.reviewed = true;
        });
        form
    });
    crate::bridge::lock_hidden(&store, cx);
    form.read_with(cx, |s, cx| {
        assert!(ui::input_value(&s.input, cx).is_empty() && ui::input_value(&s.code, cx).is_empty());
        assert!(!s.reviewed);
    });
    crate::shell::tests::shutdown(&store, cx)
}
