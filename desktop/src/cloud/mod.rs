//! Sheet-local secrets and timers live only while the corresponding core presentation is visible.
//! A copied login link or pairing code is cleared with them, as in CloudStore.reset(): on lock, when the sheet or the
//! live link changes, when the Form goes away, and by its own timer at expiry, which still fires while the window is
//! hidden and not drawing.
pub mod account;
mod add_device;
pub(crate) mod cloud_restore;
mod login;
mod reminder;
pub mod shot;
pub mod store;
#[cfg(test)]
mod tests;

use crate::{
    backup::{button, now},
    bridge::Store,
    lock,
    overview::arg,
    theme::{Theme, ThemeColorName::*},
    ui::{self, ButtonKind::*, ControlSize::Regular},
};
use gpui_kit::{AnyElement, App, Context, Div, Entity, Window, base::input::InputState, div, prelude::*, px};
use rokan_app::{
    cloud::*,
    format::{DateStyle, display_date, file_bytes},
    i18n::{label_args, t},
};
use std::{sync::Arc, time::Duration};

pub(crate) fn time(at: u64) -> String {
    display_date(at as i64, DateStyle::Modified, None)
}
#[cfg(any(not(target_os = "macos"), test))]
pub(crate) fn callback(args: Vec<String>, model: &CloudModel) -> Option<Arc<CloudRequest>> {
    if args.len() != 1 {
        return None;
    }
    model.accept_callback(args.into_iter().next()?)
}
struct Form {
    life: ui::SheetLife,
    store: Entity<Store>,
    model: Arc<CloudModel>,
    password: Entity<InputState>,
    login: Option<u64>,
    pairing: Option<DevicePairing>,
    qr: Option<ui::qr::Qr>,
    choice: Option<CloudBackup>,
    timer: Option<gpui_kit::Task<()>>,
    copy: Option<(ui::clipboard::SensitiveCopy, gpui_kit::Task<()>)>,
    copy_failed: bool,
}
pub(crate) fn form(key: &'static str, store: Entity<Store>, w: &mut Window, cx: &mut App) -> AnyElement {
    let epoch = store.read(cx).lock_epoch as usize;
    w.use_keyed_state((key, epoch), cx, |w, cx| new_form(key, store, w, cx)).into_any_element()
}
fn new_form(key: &str, store: Entity<Store>, w: &mut Window, cx: &mut Context<Form>) -> Form {
    lock::on_lock(&store, w, cx, |f, w, cx| {
        lock::take(&f.password, w, cx);
        f.timer = None;
        f.pairing = None;
        f.login = None;
        f.qr = None;
        f.choice = None;
        f.clear_copy(cx);
        f.life.close(cx);
    });
    cx.on_release(|f, cx| f.clear_copy(cx)).detach();
    let cloud = store.read(cx).features.cloud.clone();
    cx.observe(&cloud, |f: &mut Form, _, cx| {
        if f.copy_expiry(cx).is_none() {
            f.clear_copy(cx)
        }
    })
    .detach();
    let s = store.read(cx);
    let cloud = s.features.cloud.read(cx);
    let model = s.core().cloud();
    let preview = cloud.preview;
    let auto = !s.boot().lock.password;
    let choice = cloud.snapshot.backups.iter().chain(&cloud.snapshot.other_vaults).next().cloned();
    let password = ui::input_state(t("ui-lock-password"), t("ui-lock-password"), true, w, cx);
    cx.observe(&password, |_: &mut Form, _, cx| cx.notify()).detach();
    let mut f = Form {
        store,
        model,
        password,
        choice,
        login: None,
        pairing: None,
        qr: None,
        life: Default::default(),
        timer: None,
        copy: None,
        copy_failed: false,
    };
    if preview {
        if key == "pair" {
            f.paired(device_pairing(shot::CODE.into(), 0, now() + 582), shot::CODE)
        }
    } else {
        match key {
            "login" | "pair" if auto => f.start(key == "login", w, cx),
            "cloud-selection" => {
                f.model.refresh();
            }
            _ => {}
        }
    }
    f
}
impl Form {
    fn start(&mut self, login: bool, w: &mut Window, cx: &mut Context<Self>) {
        let required = self.store.read(cx).boot().lock.password;
        if required && ui::input_is_empty(&self.password, cx) {
            return;
        }
        let password = required.then(|| std::mem::take(&mut *lock::take(&self.password, w, cx)));
        let Some(request) = (if login {
            self.model.begin_login(password)
        } else {
            self.model.pair_device(password)
        }) else {
            return;
        };
        cx.spawn(async move |weak, cx| {
            let Ok(result) = request.wait().await else { return };
            let _ = weak.update(cx, |f, cx| {
                if f.life.closing() {
                    return;
                }
                match result {
                    CloudResult::Login { ticket, .. } => {
                        f.login = Some(ticket);
                        f.open(ticket, cx)
                    }
                    CloudResult::Paired { pairing } => {
                        if let Some(text) = f.model.pairing_text(pairing.ticket) {
                            f.paired(pairing, &text)
                        } else {
                            f.model.expire_pairing(pairing.ticket)
                        }
                    }
                    _ => {}
                }
                cx.notify()
            });
        })
        .detach()
    }
    fn reply(&mut self, ok: &bool, w: &mut Window, cx: &mut Context<Self>) {
        let s = self.store.read(cx);
        let cloud = s.features.cloud.read(cx);
        if self.life.closing() || cloud.snapshot.finishing_login || cloud.snapshot.signing_out {
            return;
        }
        if (!ok || self.pairing.is_some()) && !cloud.preview {
            lock::take(&self.password, w, cx);
            self.life.close(cx);
            return;
        }
        if cloud.preview {
            let target = s.features.cloud.clone();
            let reminder = cloud.snapshot.show_recovery_reminder;
            target.update(cx, |c, cx| {
                c.snapshot.sheet = None;
                c.snapshot.show_recovery_reminder = false;
                cx.notify()
            });
            if reminder && *ok {
                reminder::show(w, cx)
            }
            return;
        }
        let snap = self.model.snapshot();
        if snap.sheet.is_none() && snap.show_recovery_reminder {
            self.dismiss_reminder(*ok, snap.recovery_reminder, w, cx);
        } else if !snap.working {
            match snap.sheet {
                Some(CloudSheet::Login) if snap.timed_out => {
                    self.login = None;
                    self.model.retry_login();
                    if !s.boot().lock.password {
                        self.start(true, w, cx)
                    }
                }
                Some(CloudSheet::Login) => {
                    if let Some(ticket) = self.login.filter(|_| snap.login_expires_at.is_some()) {
                        self.open(ticket, cx)
                    } else {
                        self.start(true, w, cx)
                    }
                }
                Some(CloudSheet::AddDevice) => self.start(false, w, cx),
                Some(CloudSheet::Delete { backup }) => {
                    self.model.delete(backup);
                }
                Some(CloudSheet::Restore) if snap.restore_action == RestoreAction::RetrySignOut => {
                    self.model.sign_out();
                }
                Some(CloudSheet::Restore) if snap.restore_action == RestoreAction::Login => self.model.open_sheet(CloudSheet::Login, true),
                Some(CloudSheet::Restore) => {
                    if let Some(choice) = self.choice.as_ref().filter(|b| snap.backups.contains(b) || snap.other_vaults.contains(b)) {
                        let core = s.core().clone();
                        self.model.close_sheet();
                        core.inspect_cloud(choice.clone())
                    }
                }
                None => {}
            }
        }
    }
    fn copy_expiry(&self, cx: &App) -> Option<u64> {
        let snapshot = &self.store.read(cx).features.cloud.read(cx).snapshot;
        match snapshot.sheet {
            Some(CloudSheet::Login) => snapshot.login_expires_at,
            Some(CloudSheet::AddDevice) => self.pairing.as_ref().map(|p| p.expires),
            _ => None,
        }
    }
    fn copy(&mut self, text: Option<String>, cx: &mut Context<Self>) {
        let (Some(text), Some(expiry)) = (text, self.copy_expiry(cx)) else { return };
        self.clear_copy(cx);
        match ui::clipboard::copy_sensitive(text, cx) {
            Ok(copy) => {
                let wait = Duration::from_secs(expiry.saturating_sub(now()));
                let expire = cx.spawn(async move |weak, cx| {
                    cx.background_executor().timer(wait).await;
                    let _ = weak.update(cx, |f, cx| f.clear_copy(cx));
                });
                self.copy = Some((copy, expire))
            }
            Err(_) => self.copy_failed = true,
        }
        cx.notify()
    }
    fn clear_copy(&mut self, cx: &App) {
        self.copy_failed = false;
        if let Some((copy, _)) = self.copy.take() {
            copy.clear(cx)
        }
    }
    fn tick(&mut self, cx: &mut Context<Self>) {
        if self.timer.is_none() {
            self.timer = Some(cx.spawn(async move |weak, cx| {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let _ = weak.update(cx, |f, cx| {
                    f.timer = None;
                    cx.notify()
                });
            }));
        }
    }
}
impl Form {
    fn exit(cx: &Context<Self>) -> impl Fn(&(), &mut Window, &mut App) + 'static {
        cx.listener(|f, _, w, cx| {
            let snapshot = &f.store.read(cx).features.cloud.read(cx).snapshot;
            if snapshot.sheet.is_none() {
                let reminder = snapshot.recovery_reminder.clone();
                f.dismiss_reminder(false, reminder, w, cx)
            } else {
                f.model.close_sheet()
            }
        })
    }
}
impl Render for Form {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let store = self.store.clone();
        let s = store.read(cx);
        let cloud = s.features.cloud.read(cx);
        let snapshot = &cloud.snapshot;
        let life = self.life;
        let expiry = self.pairing.as_ref().map(|p| p.expires).or(snapshot.login_expires_at);
        if let Some(at) = expiry
            && !cloud.preview
        {
            if at <= now() {
                if let Some(p) = self.pairing.take() {
                    self.qr = None;
                    self.model.expire_pairing(p.ticket)
                } else {
                    self.model.expire_login();
                    self.tick(cx)
                }
                return div().into_any_element();
            }
            self.tick(cx)
        }
        let s = store.read(cx);
        let snap = &s.features.cloud.read(cx).snapshot;
        let theme = s.theme();
        let required = s.boot().lock.password;
        let (title, mut fields, action, blocked) = match &snap.sheet {
            Some(CloudSheet::Delete { backup }) if !snap.working => {
                let note = label_args(
                    "ui-cloud-delete-note".into(),
                    [("time".into(), time(backup.created)), ("device".into(), backup.device.clone())].into(),
                );
                return ui::confirm_dialog(t("ui-cloud-delete-title"), note, t("ui-delete"), true)
                    .detail(ui::vstack(theme.metrics.spacing[2]).children(snap.problem.as_deref().map(|e| account::error(e, snap.problem_action, theme))))
                    .life(life)
                    .on_exit(Self::exit(cx))
                    .build(theme, cx.listener(Self::reply))
                    .into_any_element();
            }
            Some(CloudSheet::Delete { .. }) => (
                "ui-cloud-delete-title",
                ui::vstack(theme.metrics.spacing[2]).child(t("ui-cloud-delete")),
                "ui-delete",
                true,
            ),
            Some(CloudSheet::Login) => self.login_fields(snap, required, theme, cx),
            Some(CloudSheet::AddDevice) => self.device_fields(w, required, theme, cx),
            Some(CloudSheet::Restore) => self.restore_fields(snap, theme, cx),
            None => (
                "ui-recovery-reminder",
                ui::vstack(theme.metrics.spacing[2]).child(t("ui-recovery-reminder-note")),
                "ui-recovery-reminder-show",
                false,
            ),
        };
        let copy_failed = self.copy_failed.then(|| t("ui-cloud-copy-failed"));
        fields = fields.children(
            snap.problem
                .as_deref()
                .or(copy_failed.as_deref())
                .map(|e| account::error(e, snap.problem_action, theme)),
        );
        let actions = ui::actions_row(theme)
            .when(snap.sheet.is_some(), |d| d.gap(px(theme.metrics.spacing[2])))
            .when_some(self.pairing.as_ref(), |e, p| {
                let ticket = p.ticket;
                e.child(
                    ui::button(t("ui-cloud-copy"), ui::ButtonKind::Text, Regular)
                        .id("cloud-copy")
                        .icon(rokan_app::icons::Icon::Copy)
                        .on_click(cx.listener(move |s, _, _, cx| s.copy(s.model.pairing_text(ticket), cx)))
                        .build(theme),
                )
                .child(div().flex_1())
            })
            .when(self.pairing.is_none(), |e| {
                e.child(
                    button("cloud-cancel", if snap.sheet.is_none() { "ui-sec-later" } else { "ui-cancel" })
                        .disabled(snap.finishing_login || snap.signing_out)
                        .on_click(cx.listener(|s, _, w, cx| s.reply(&false, w, cx)))
                        .build(theme),
                )
            })
            .child(
                ui::button(t(action), if self.pairing.is_some() { Accent } else { Primary }, Regular)
                    .id(if snap.sheet.is_none() { "reminder-show" } else { "cloud-submit" })
                    .disabled(blocked || snap.working || snap.signing_out)
                    .on_click(cx.listener(|s, _, w, cx| s.reply(&true, w, cx)))
                    .build(theme),
            );
        let fields = ui::scroll(
            "cloud-fields",
            div().max_h(crate::frame::inner_size(w).height * 0.62).child(fields),
            ui::ScrollAxis::Vertical,
        );
        if matches!(snap.sheet, None | Some(CloudSheet::AddDevice | CloudSheet::Restore)) {
            return ui::compact_dialog(t(title), fields, actions, snap.sheet.is_none(), theme, cx.listener(Self::reply))
                .life(life)
                .on_exit(Self::exit(cx))
                .into_any_element();
        }
        ui::form_dialog(t(title), None, fields, actions, theme, cx.listener(Self::reply))
            .life(life)
            .on_exit(Self::exit(cx))
            .into_any_element()
    }
}
type Fields = (&'static str, Div, &'static str, bool);
