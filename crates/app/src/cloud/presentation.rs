//! Claim the sheet synchronously. The runtime owns completion even when a waiter leaves.
//! Keep the browser challenge and pairing text out of published snapshots. The transport
//! groups the entire code by five, but the displayed number is eight digits.
//! `account_active` is the one value for whether the account can act. An expired account keeps its
//! address for display and offers only a new sign-in and signing out, which removes the address.
//! The welcome countdown waits for the first list after a sign-in, because backups of other devices
//! are unknown until then.

use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum CloudStatus {
    Uploading,
    Expired,
    Upgrade,
    Quota,
    Failed,
    Done,
    Off,
    Never,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum CloudSheet {
    Login,
    AddDevice,
    Restore,
    Delete { backup: CloudBackup },
}

#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct DevicePairing {
    pub ticket: u64,
    pub number: String,
    pub key: String,
    pub expires: u64,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn device_pairing(code: String, ticket: u64, expires: u64) -> DevicePairing {
    let code = Zeroizing::new(code);
    let mut chars = code.chars().filter(|c| !c.is_whitespace() && *c != '-');
    let mut number = String::new();
    for i in 0..8 {
        if i == 4 {
            number.push(' ');
        }
        if let Some(c) = chars.next() {
            number.push(c);
        }
    }
    let mut key = String::new();
    for (i, c) in chars.enumerate() {
        if i > 0 && i % 5 == 0 {
            key.push('-');
        }
        key.push(c);
    }
    DevicePairing { ticket, number, key, expires }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum CloudAction {
    CheckUpdate,
    Account,
}

impl CloudAction {
    pub(crate) fn for_error(id: &str) -> Option<Self> {
        match id {
            "error-cloud-upgrade" => Some(Self::CheckUpdate),
            "error-cloud-plan" => Some(Self::Account),
            _ => None,
        }
    }
}
impl AppError {
    pub(crate) fn cloud_action(&self) -> Option<CloudAction> {
        if let Self::Cloud { action, .. } = self { Some(*action) } else { None }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum RestoreAction {
    RetrySignOut,
    Login,
    Choose,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn cloud_remaining(expiry: u64, at: u64) -> String {
    let seconds = expiry.saturating_sub(at);
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn export_allowed(required: bool, empty: bool) -> bool {
    !required || !empty
}

impl CloudSnapshot {
    pub(super) fn derive_status(&mut self) {
        self.expired |= self.lost_account;
        self.account_active = self.signed_in.is_some() && !self.expired;
        self.restore_action = if self.switch_failed {
            RestoreAction::RetrySignOut
        } else if self.account_active {
            RestoreAction::Choose
        } else {
            RestoreAction::Login
        };
        self.can_add_device &= self.account_active;
        self.history_disabled = self.working || self.busy != CloudBusy::Idle || !self.account_active;
        self.backup_disabled = self.history_disabled || self.upgrade_required || self.quota_retry_at.is_some();
        self.last_backup = if let Some(f) = &self.upload_failure {
            let id = if self.upgrade_required {
                "ui-cloud-paused"
            } else if f.too_large || self.quota_retry_at.is_some() {
                "ui-cloud-skipped"
            } else {
                "ui-cloud-failed"
            };
            Some((id, f.at))
        } else {
            self.last_success.map(|at| ("ui-cloud-success", at))
        }
        .map_or_else(
            || i18n::t("ui-cloud-never"),
            |(id, at)| {
                i18n::tf(
                    id,
                    &[(
                        "time",
                        i18n::Arg::Str(crate::format::display_date(at as i64, crate::format::DateStyle::Modified, None)),
                    )],
                )
            },
        );
        self.retry_note = self.upload_failure.as_ref().and_then(|f| {
            if let Some(n) = f.retry_number.filter(|_| !f.too_large) {
                let at = f.retry_at as i64;
                let time = crate::format::display_date(at, crate::format::DateStyle::LogFile, Some(at));
                Some(i18n::tf(
                    "ui-cloud-retry-at",
                    &[("time", i18n::Arg::Str(time)), ("n", i18n::Arg::Str(n.to_string()))],
                ))
            } else {
                self.auto.then(|| i18n::t("ui-cloud-on-change"))
            }
        });
        self.status = if self.busy == CloudBusy::Uploading {
            CloudStatus::Uploading
        } else if self.expired {
            CloudStatus::Expired
        } else if self.upgrade_required {
            CloudStatus::Upgrade
        } else if self.quota_retry_at.is_some() {
            CloudStatus::Quota
        } else if self.upload_failure.is_some() {
            CloudStatus::Failed
        } else if self.last_success.is_some() {
            CloudStatus::Done
        } else if self.auto {
            CloudStatus::Never
        } else {
            CloudStatus::Off
        };
        self.welcome_seconds = self.welcome_seconds.filter(|_| self.just_signed_in && self.account_active && !self.other_data);
        self.status_icon = match self.status {
            CloudStatus::Expired | CloudStatus::Upgrade | CloudStatus::Quota | CloudStatus::Failed => Some(crate::icons::Icon::Warning),
            CloudStatus::Uploading => None,
            _ if self.up_to_date || self.last_success.is_some() => Some(crate::icons::Icon::Check),
            _ => None,
        };
        self.sidebar_alert = self.expired || self.upgrade_required || self.quota_retry_at.is_some() || self.failure_streak >= 3;
    }
}

#[cfg(any(test, feature = "mock"))]
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn preview_cloud(mut snapshot: CloudSnapshot) -> CloudSnapshot {
    snapshot.derive_status();
    snapshot
}

#[derive(Default)]
pub(super) struct Presentation {
    pub ticket: u64,
    pub sheet: Option<CloudSheet>,
    pub account_problem: Option<AppError>,
    pub sheet_problem: Option<AppError>,
    pub working: bool,
    pub finishing_login: bool,
    pub signing_out: bool,
    pub switch_failed: bool,
    pub timed_out: bool,
    pub just_signed_in: bool,
    pub show_reminder: bool,
    pub up_to_date: bool,
    pub pending_auto: Option<bool>,
    pub lost_account: bool,
    pub restore_after_login: bool,
    presented_root: Option<String>,
    pairing: Option<(u64, Zeroizing<String>)>,
}

impl Pending {
    fn expired(&self) -> bool {
        now() >= self.deadline || Instant::now() >= self.expires
    }
}

impl State {
    fn reset(&mut self, sheet: Option<CloudSheet>) {
        self.pending = None;
        self.ui = Presentation {
            ticket: self.ui.ticket + 1,
            sheet,
            account_problem: self.ui.account_problem.take(),
            just_signed_in: self.ui.just_signed_in,
            show_reminder: self.ui.show_reminder,
            presented_root: self.ui.presented_root.take(),
            lost_account: self.ui.lost_account,
            up_to_date: self.ui.up_to_date,
            ..Default::default()
        };
    }

    pub(super) fn clear_sheet(&mut self) {
        self.reset(None);
        self.ui.account_problem = None;
        self.ui.just_signed_in = false;
        self.ui.show_reminder = false;
    }

    fn problem(&mut self) -> &mut Option<AppError> {
        if self.ui.sheet.is_some() {
            &mut self.ui.sheet_problem
        } else {
            &mut self.ui.account_problem
        }
    }

    fn expire(&mut self) {
        self.pending = None;
        self.ui.timed_out = true;
        self.ui.sheet_problem = None;
    }
}

impl Inner {
    pub(super) fn notify(self: &Arc<Self>) {
        let mut state = self.state.lock().unwrap();
        let mut view = self.snapshot(&state);
        let previous = state.published.as_ref();
        if previous == Some(&view) {
            return;
        }
        let quota = view.quota_retry_at.filter(|at| previous.and_then(|p| p.quota_retry_at) != Some(*at));
        let lost = previous.is_some_and(|old| (!old.expired && view.expired) || (old.signed_in.is_some() && view.signed_in.is_none()));
        let dismissed = (lost || state.ui.signing_out) && self.core.discard_cloud_check();
        if lost && !state.ui.signing_out && self.core.unlocked().is_some() {
            let resume = dismissed || state.ui.sheet == Some(CloudSheet::Restore);
            state.clear_sheet();
            state.ui.lost_account = view.signed_in.is_none();
            if resume {
                state.ui.sheet = Some(CloudSheet::Restore);
            }
            view = self.snapshot(&state);
        }
        if view.signed_in.is_some() || view.signing_out {
            state.ui.lost_account = false;
            view.lost_account = false;
        }
        if !view.signing_out && view.recovery_reminder.is_some() && view.recovery_reminder != state.ui.presented_root {
            state.ui.show_reminder = true;
            view.show_recovery_reminder = true;
        }
        if state.ui.up_to_date
            && state.published.as_ref().is_some_and(|p| {
                p.up_to_date
                    && (p.signed_in != view.signed_in
                        || p.recovery_reminder != view.recovery_reminder
                        || p.expired != view.expired
                        || p.upgrade_required != view.upgrade_required
                        || p.quota_retry_at != view.quota_retry_at
                        || p.failure_streak != view.failure_streak
                        || p.failure_code != view.failure_code
                        || p.other_data != view.other_data
                        || p.auto != view.auto
                        || p.last_success != view.last_success
                        || p.last_error != view.last_error
                        || p.upload_failure != view.upload_failure
                        || p.busy != view.busy
                        || p.backups != view.backups
                        || p.other_vaults != view.other_vaults)
            })
        {
            state.ui.up_to_date = false;
            view.up_to_date = false;
        }
        if state.published.as_ref() == Some(&view) {
            return;
        }
        state.published = Some(view);
        drop(state);
        if let Some(deadline) = quota {
            let weak = Arc::downgrade(self);
            let when = Instant::now().checked_add(Duration::from_secs(deadline.saturating_sub(now())));
            self.core.runtime.spawn(async move {
                let Some(when) = when else { return };
                tokio::time::sleep_until(when).await;
                if let Some(inner) = weak.upgrade()
                    && inner.state.lock().unwrap().saved.quota_retry_at == Some(deadline)
                {
                    inner.notify();
                }
            });
        }
        if dismissed {
            self.core.notify_only(ModelId::App);
        }
        self.core.notify_only(ModelId::Cloud);
    }
}

#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum CloudResult {
    Done,
    Login { ticket: u64, url: String },
    Paired { pairing: DevicePairing },
    Backup { outcome: BackupNow },
}

#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct CloudRequest {
    result: Mutex<Option<tokio::task::JoinHandle<Result<CloudResult, AppError>>>>,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl CloudRequest {
    pub async fn wait(&self) -> Result<CloudResult, AppError> {
        let task = self.result.lock().unwrap().take().ok_or_else(invalid)?;
        task.await.map_err(|_| failed(&BackendError::Unavailable))?
    }
}

enum Action {
    Login(Option<Zeroizing<String>>),
    Exchange(Pending, Zeroizing<String>),
    Pair(Zeroizing<String>, u64),
    SignOut,
    Auto(bool),
    Backup,
    Refresh,
    Delete(String),
}

impl CloudModel {
    fn edit(&self, edit: impl FnOnce(&mut State)) {
        let mut state = self.inner.state.lock().unwrap();
        edit(&mut state);
        drop(state);
        self.inner.notify();
    }

    fn start(&self, prepare: impl FnOnce(&mut State) -> Option<Action>) -> Option<Arc<CloudRequest>> {
        let inner = self.inner.clone();
        let mut s = inner.state.lock().unwrap();
        inner.core.admit().ok()?;
        inner.core.unlocked()?;
        if s.ui.signing_out {
            return None;
        }
        let Some(action) = prepare(&mut s) else {
            drop(s);
            inner.notify();
            return None;
        };
        let sign_in = matches!(action, Action::Login(_) | Action::Exchange(..) | Action::SignOut);
        if !sign_in && !s.saved.active() {
            return None;
        }
        if matches!(action, Action::SignOut) {
            if s.ui.sheet.is_none() {
                s.clear_sheet();
            }
            s.ui.signing_out = true;
        } else if s.ui.working {
            return None;
        }
        if let Action::Auto(on) = action {
            s.ui.pending_auto = Some(on);
        }
        s.ui.working = true;
        s.ui.up_to_date = false;
        *s.problem() = None;
        let ticket = s.ui.ticket;
        let epoch = s.epoch;
        drop(s);
        inner.notify();
        let task = self.inner.core.spawn(async move {
            let result = inner.perform(epoch, ticket, action).await;
            let refresh = {
                let mut s = inner.state.lock().unwrap();
                if s.ui.ticket != ticket || inner.core.unlocked().is_none() {
                    return Err(locked());
                }
                s.ui.working = false;
                s.ui.pending_auto = None;
                let logged_in = s.ui.finishing_login && !s.ui.timed_out && result.is_ok();
                let refresh = logged_in && !s.ui.restore_after_login;
                if logged_in {
                    s.ui.sheet = s.ui.restore_after_login.then_some(CloudSheet::Restore);
                    s.ui.restore_after_login = false;
                    s.ui.just_signed_in = s.saved.active();
                }
                s.ui.finishing_login = false;
                if s.ui.signing_out {
                    s.ui.signing_out = false;
                    if s.ui.sheet == Some(CloudSheet::Restore) {
                        s.ui.switch_failed = result.is_err();
                        if result.is_ok() && s.saved.signed_in.is_none() {
                            s.clear_sheet();
                            s.ui.sheet = Some(CloudSheet::Login);
                            s.ui.restore_after_login = true;
                        }
                    }
                }
                match &result {
                    Ok(CloudResult::Paired { pairing }) => {
                        s.ui.pairing = Some((pairing.expires, Zeroizing::new(format!("{} {}", pairing.number, pairing.key))))
                    }
                    Ok(CloudResult::Backup { outcome }) => s.ui.up_to_date = *outcome == BackupNow::UpToDate,
                    Ok(CloudResult::Done) if matches!(s.ui.sheet, Some(CloudSheet::Delete { .. })) => s.reset(None),
                    Err(e) => *s.problem() = Some(e.clone()),
                    _ => {}
                }
                refresh
            };
            inner.notify();
            if refresh {
                let result = inner.run_at(epoch, |inner| async move { inner.refresh().await }).await;
                let mut s = inner.state.lock().unwrap();
                if s.epoch != epoch || inner.core.unlocked().is_none() {
                    return Err(locked());
                }
                if !s.ui.working && s.saved.active() {
                    s.ui.account_problem = result.err();
                }
                drop(s);
                inner.notify();
            }
            result
        });
        Some(Arc::new(CloudRequest {
            result: Mutex::new(Some(task)),
        }))
    }
}

impl Inner {
    async fn perform(self: &Arc<Self>, mut epoch: u64, ticket: u64, action: Action) -> Result<CloudResult, AppError> {
        if matches!(action, Action::SignOut) {
            let _guard = self.core.root_commit().await;
            self.check(epoch)?;
            let mut s = self.state.lock().unwrap();
            if s.ui.ticket != ticket {
                return Err(locked());
            }
            s.stop();
            epoch = s.epoch;
        }
        self.run_at(epoch, move |inner| async move {
            if inner.state.lock().unwrap().ui.ticket != ticket {
                return Err(locked());
            }
            match action {
                Action::Login(password) => {
                    let url = inner.begin_login(ticket, password).await?;
                    return Ok(CloudResult::Login { ticket, url });
                }
                Action::Exchange(pending, code) => {
                    if pending.expired() {
                        let mut state = inner.state.lock().unwrap();
                        if state.ui.ticket == ticket {
                            state.expire();
                        }
                        return Ok(CloudResult::Done);
                    }
                    inner.finish_login(pending, code).await?;
                }
                Action::Pair(password, expires) => {
                    let code = inner.add_device(password).await?;
                    return Ok(CloudResult::Paired {
                        pairing: device_pairing(code, ticket, expires),
                    });
                }
                Action::SignOut => inner.sign_out().await?,
                Action::Auto(on) => inner.set_auto(on).await?,
                Action::Backup => {
                    return Ok(CloudResult::Backup {
                        outcome: inner.backup(false).await?,
                    });
                }
                Action::Refresh => inner.refresh().await?,
                Action::Delete(id) => inner.delete(id).await?,
            }
            Ok(CloudResult::Done)
        })
        .await
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl CloudModel {
    pub fn open_sheet(&self, sheet: CloudSheet, restore: bool) {
        self.edit(|s| {
            let refused = match sheet {
                CloudSheet::AddDevice => s.busy != CloudBusy::Idle || !s.saved.active(),
                CloudSheet::Delete { .. } => !s.saved.active(),
                _ => false,
            };
            if refused || self.inner.core.unlocked().is_none() || s.ui.working || s.ui.signing_out {
                return;
            }
            s.reset(Some(sheet));
            s.ui.restore_after_login = restore;
        });
    }

    pub fn close_sheet(&self) {
        self.edit(|s| {
            if s.ui.sheet.is_some() && !s.ui.finishing_login && !s.ui.signing_out {
                s.reset(None)
            }
        });
    }

    pub fn clear_sheet(&self) {
        self.edit(State::clear_sheet)
    }

    pub fn hide_welcome(&self) {
        self.edit(|s| s.ui.just_signed_in = false)
    }

    pub fn hide_recovery_reminder(&self) {
        self.edit(|s| s.ui.show_reminder = false)
    }

    pub fn recovery_reminder_shown(&self, root: String) {
        let inner = self.inner.clone();
        let mut s = inner.state.lock().unwrap();
        if !s.ui.show_reminder || inner.snapshot(&s).recovery_reminder.as_ref() != Some(&root) {
            return;
        }
        s.ui.presented_root = Some(root.clone());
        let (ticket, epoch) = (s.ui.ticket, s.epoch);
        drop(s);
        self.inner.core.spawn(async move {
            if let Err(e) = inner.run_at(epoch, |i| async move { i.acknowledge(root).await }).await {
                let mut s = inner.state.lock().unwrap();
                if s.ui.ticket == ticket {
                    s.ui.account_problem = Some(e.clone());
                }
                drop(s);
                inner.notify();
            }
        });
    }

    pub fn retry_login(&self) {
        self.edit(|s| s.ui.timed_out = false)
    }

    pub fn expire_login(&self) {
        self.edit(|s| {
            if s.pending.as_ref().is_some_and(Pending::expired) {
                s.expire()
            }
        });
    }

    pub fn begin_login(&self, password: Option<String>) -> Option<Arc<CloudRequest>> {
        self.start(|s| (s.ui.sheet == Some(CloudSheet::Login) && s.pending.is_none() && !s.ui.timed_out).then(|| Action::Login(password.map(Zeroizing::new))))
    }

    pub fn login_url(&self, ticket: u64) -> Option<String> {
        let s = self.inner.state.lock().unwrap();
        self.inner.core.unlocked()?;
        let p = s.pending.as_ref()?;
        (s.ui.ticket == ticket && !p.expired()).then(|| p.url.to_string())
    }

    pub fn login_opened(&self, ticket: u64, ok: bool) {
        self.edit(|s| {
            if s.ui.ticket == ticket && s.pending.is_some() {
                s.ui.sheet_problem = (!ok).then(|| error("ui-cloud-open-failed"))
            }
        });
    }

    pub fn accept_callback(&self, url: String) -> Option<Arc<CloudRequest>> {
        let (state, code) = Inner::parse_callback(&url).ok()?;
        self.start(|s| {
            if s.ui.working || s.ui.sheet != Some(CloudSheet::Login) || s.pending.as_ref()?.state != state {
                return None;
            }
            if s.pending.as_ref()?.expired() {
                s.expire();
                return None;
            }
            s.ui.finishing_login = true;
            Some(Action::Exchange(s.pending.take()?, code))
        })
    }

    pub fn pair_device(&self, password: Option<String>) -> Option<Arc<CloudRequest>> {
        self.start(|s| {
            (s.ui.sheet == Some(CloudSheet::AddDevice) && s.ui.pairing.is_none())
                .then(|| Action::Pair(Zeroizing::new(password.unwrap_or_default()), now() + 600))
        })
    }

    pub fn pairing_text(&self, ticket: u64) -> Option<String> {
        let s = self.inner.state.lock().unwrap();
        self.inner.core.unlocked()?;
        let (expires, text) = s.ui.pairing.as_ref()?;
        (ticket == s.ui.ticket && now() < *expires).then(|| text.to_string())
    }

    pub fn expire_pairing(&self, ticket: u64) {
        self.edit(|s| {
            if s.ui.ticket == ticket && s.ui.pairing.is_some() {
                s.reset(None)
            }
        });
    }

    pub fn sign_out(&self) -> Option<Arc<CloudRequest>> {
        self.start(|s| {
            ((s.saved.signed_in.is_some() || s.ui.switch_failed) && (s.ui.sheet.is_none() || (s.ui.sheet == Some(CloudSheet::Restore) && !s.ui.working)))
                .then_some(Action::SignOut)
        })
    }

    pub fn refresh(&self) -> Option<Arc<CloudRequest>> {
        self.start(|s| matches!(s.ui.sheet, None | Some(CloudSheet::Restore)).then_some(Action::Refresh))
    }

    pub fn set_auto(&self, on: bool) -> Option<Arc<CloudRequest>> {
        self.start(|s| s.ui.sheet.is_none().then_some(Action::Auto(on)))
    }

    pub fn backup_now(&self) -> Option<Arc<CloudRequest>> {
        self.start(|s| s.ui.sheet.is_none().then_some(Action::Backup))
    }

    pub fn delete(&self, backup: CloudBackup) -> Option<Arc<CloudRequest>> {
        self.start(|s| matches!(&s.ui.sheet,Some(CloudSheet::Delete{backup:row}) if row==&backup).then_some(Action::Delete(backup.id)))
    }
}

#[cfg(feature = "mock")]
#[cfg_attr(feature = "uniffi", uniffi::export)]
impl CloudModel {
    pub fn mock_expire_login(&self) {
        if let Some(pending) = &mut self.inner.state.lock().unwrap().pending {
            pending.deadline = 0;
        }
    }
}
