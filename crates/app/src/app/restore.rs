//! Claim presentations and credentials synchronously. Each job waits for the previous
//! inspection or discard, even when the window has gone away. Dismissal never unstages.
//! Cloud can invalidate a presentation while holding its state lock. Do not call into
//! cloud or listeners under the flow lock.

use super::{App, AppError, Boot, Core, Counts, Inspected, ModelId, RestoreRecord};
use crate::{
    cloud::{CloudBackup, CloudModel},
    i18n,
};
use std::{path::Path, sync::Arc};
use zeroize::Zeroizing;

#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct RestorePlan {
    pub review: bool,
    pub info: String,
    pub undo_words: bool,
    pub new_root: bool,
    pub notes: Vec<String>,
}
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn restore_plan(same_root: bool, replaces_data: bool, root_missing: bool, password: bool) -> RestorePlan {
    let review = replaces_data || root_missing || (!same_root && password);
    let info = if !review {
        "ui-cloud-restart"
    } else if root_missing {
        "ui-backup-restore-archive-key"
    } else if !same_root {
        "ui-cloud-different"
    } else {
        "ui-cloud-replace"
    };
    let mut notes = Vec::new();
    if replaces_data {
        notes.push("ui-backup-restore-archive".into());
        if !same_root {
            notes.push("ui-backup-restore-archive-key".into());
        }
    }
    let new_root = !same_root || root_missing;
    if new_root {
        notes.push("ui-backup-restore-no-password".into());
    } else if password {
        notes.push("ui-backup-restore-locked".into());
    }
    RestorePlan {
        review,
        info: info.into(),
        undo_words: replaces_data && !same_root && !root_missing,
        new_root,
        notes,
    }
}

const WEEK: u64 = 7 * 86400;

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn restore_visible(record: RestoreRecord, now: u64) -> bool {
    visible(record.at, now)
}

fn visible(at: u64, now: u64) -> bool {
    now.saturating_sub(at) < WEEK
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn restore_expires(at: u64) -> u64 {
    at.saturating_add(WEEK)
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum RestoreStep {
    Checking,
    Password,
    Words,
    Failed,
    Confirm { created: String, same_root: bool, replaces_data: bool },
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum CountField {
    Hosts,
    Keys,
    Secrets,
    Commands,
    Costs,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct RestorePreview {
    pub device: String,
    pub size: u64,
    pub backup: Counts,
    pub current: Option<Counts>,
    pub changed: Vec<CountField>,
}

impl RestorePreview {
    pub(crate) fn new(device: String, size: u64, backup: Counts, current: Option<Counts>) -> Self {
        let mut changed = Vec::new();
        if let Some(c) = current {
            use CountField::*;
            for (field, a, b) in [
                (Hosts, c.hosts, backup.hosts),
                (Keys, c.keys, backup.keys),
                (Secrets, c.secrets, backup.secrets),
                (Commands, c.commands, backup.commands),
                (Costs, c.costs, backup.costs),
            ] {
                if a != b {
                    changed.push(field);
                }
            }
        }
        Self {
            device,
            size,
            backup,
            current,
            changed,
        }
    }
}

#[derive(Default, Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct RestoreState {
    pub step: Option<RestoreStep>,
    pub busy: bool,
    pub restoring: bool,
    pub problem: Option<String>,
    pub problem_action: Option<crate::cloud::CloudAction>,
    pub root_missing: bool,
    pub file_name: String,
    pub undo_at: Option<u64>,
    pub cloud_backup: Option<CloudBackup>,
    pub preview: Option<RestorePreview>,
    pub presentation: u64,
    pub words_ticket: Option<u64>,
}

#[derive(Default)]
pub(super) struct Flow {
    view: RestoreState,
    next: u64,
    pick: Option<u64>,
    scan: Option<u64>,
    token: Option<u64>,
    path: String,
    tail: Option<tokio::task::JoinHandle<()>>,
}

enum Job {
    Check {
        password: Option<Zeroizing<String>>,
        words: Option<Zeroizing<String>>,
    },
    Cloud(String),
    Claim(Zeroizing<String>),
    Discard,
    Stage(u64, Option<Zeroizing<String>>),
    Cancel,
}

impl Flow {
    fn ticket(&mut self) -> u64 {
        self.next += 1;
        self.next
    }

    fn enqueue(&mut self, core: &Arc<Core>, job: Job) {
        let previous = self.tail.take();
        let ticket = self.view.presentation;
        let owner = core.clone();
        self.tail = Some(core.spawn(async move {
            if let Some(previous) = previous {
                let _ = previous.await;
            }
            owner.restore_job(ticket, job).await;
        }));
    }

    fn close(&mut self, core: &Arc<Core>) {
        self.pick = None;
        self.scan = None;
        self.token = None;
        self.path.clear();
        if self.view.step.is_some() && !self.view.restoring {
            self.enqueue(core, Job::Discard);
        }
        let restoring = self.view.restoring;
        self.view = RestoreState {
            restoring,
            busy: restoring,
            ..Default::default()
        };
    }

    fn start(&mut self, core: &Arc<Core>, path: String, backup: Option<CloudBackup>, undo_at: Option<u64>) {
        self.close(core);
        self.view.presentation = self.ticket();
        self.view.step = Some(RestoreStep::Checking);
        self.view.root_missing = matches!(core.boot.lock().unwrap().state, Boot::RootMissing { .. });
        self.view.undo_at = undo_at;
        self.view.file_name = Path::new(&path).file_name().and_then(|n| n.to_str()).unwrap_or_default().into();
        self.path = path;
        self.view.cloud_backup = backup;
        let job = match &self.view.cloud_backup {
            Some(row) => Job::Cloud(row.id.clone()),
            None => Job::Check { password: None, words: None },
        };
        self.submit(core, job);
    }

    fn submit(&mut self, core: &Arc<Core>, job: Job) {
        self.scan = None;
        self.view.busy = true;
        self.view.problem = None;
        self.view.problem_action = None;
        self.view.words_ticket = None;
        self.enqueue(core, job);
    }

    fn can_pair(&self) -> bool {
        self.view.words_ticket.is_some() && self.view.cloud_backup.is_some()
    }

    fn apply(&mut self, result: Result<Inspected, AppError>) {
        use RestoreStep::*;
        self.view.busy = false;
        match result {
            Ok(Inspected::NeedsPassword) => self.view.step = Some(Password),
            Ok(Inspected::NeedsWords) => self.view.step = Some(Words),
            Ok(Inspected::Ready {
                created,
                device,
                size,
                backup,
                current,
                same_root,
                replaces_data,
                token,
            }) => {
                self.view.preview = self
                    .view
                    .cloud_backup
                    .as_ref()
                    .map(|row| RestorePreview::new(device.unwrap_or_else(|| row.device.clone()), size, backup, current));
                self.token = Some(token);
                self.view.step = Some(Confirm {
                    created,
                    same_root,
                    replaces_data,
                });
            }
            Err(e) => {
                self.view.problem_action = e.cloud_action();
                self.view.problem = Some(e.to_string());
                if self.view.step == Some(Checking) {
                    self.view.step = Some(Failed);
                }
            }
        }
        if self.view.step == Some(Words) {
            self.view.words_ticket = Some(self.ticket());
        }
    }
}

impl Core {
    fn edit_restore<T>(self: &Arc<Self>, edit: impl FnOnce(&mut Flow) -> T) -> T {
        let mut flow = self.flow.lock().unwrap();
        let old = flow.view.clone();
        let result = edit(&mut flow);
        let changed = flow.view != old;
        drop(flow);
        if changed {
            self.notify_only(ModelId::App);
        }
        result
    }

    pub(crate) fn discard_cloud_check(self: &Arc<Self>) -> bool {
        let mut flow = self.flow.lock().unwrap();
        if flow.view.cloud_backup.is_none() || flow.view.restoring {
            return false;
        }
        flow.close(self);
        true
    }

    fn current_restore(&self, ticket: u64) -> bool {
        self.flow.lock().unwrap().view.presentation == ticket && self.admit_unlocked().is_ok()
    }

    async fn restore_job(self: &Arc<Self>, ticket: u64, job: Job) {
        let Some(cloud) = self.app.get().and_then(|a| a.upgrade()).map(|a| a.cloud()) else {
            return;
        };
        match job {
            Job::Discard => {
                self.forget_check();
                cloud.discard_download();
            }
            Job::Stage(token, password) => {
                let result = self.restore_backup(token, password).await;
                let pending = self.restore_pending();
                self.edit_restore(|f| {
                    f.view.busy = false;
                    f.view.restoring = false;
                    if f.view.presentation == ticket {
                        f.view = RestoreState {
                            step: (!pending).then_some(RestoreStep::Failed),
                            problem: result.err().map(|e| e.to_string()),
                            ..Default::default()
                        };
                    }
                });
                if pending {
                    cloud.hide_recovery_reminder();
                }
            }
            Job::Cancel => {
                let result = self.cancel_restore().await;
                self.edit_restore(|f| {
                    if f.view.presentation == ticket {
                        f.view.busy = false;
                        f.view.problem = result.err().map(|e| e.to_string());
                    }
                });
            }
            _ => {
                if !self.current_restore(ticket) {
                    return;
                }
                let download = matches!(job, Job::Cloud(_));
                let result = self.inspect_job(ticket, &cloud, job).await;
                let path = download.then(|| cloud.restore_path()).flatten();
                self.edit_restore(|f| {
                    if f.view.presentation == ticket && self.unlocked().is_some() {
                        if let Some(path) = path {
                            f.path = path;
                        }
                        f.apply(result);
                    }
                });
            }
        }
    }

    async fn inspect_job(self: &Arc<Self>, ticket: u64, cloud: &CloudModel, job: Job) -> Result<Inspected, AppError> {
        let (password, words) = match job {
            Job::Cloud(id) => return cloud.restore(id).await,
            Job::Check { password, words } => (password, words),
            Job::Claim(code) => {
                let words = cloud.claim(code).await?;
                if !self.current_restore(ticket) {
                    return Err(super::locked());
                }
                (None, Some(words))
            }
            _ => unreachable!(),
        };
        let path = self.flow.lock().unwrap().path.clone();
        self.inspect_backup(path, password, words).await
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl App {
    pub fn restore_state(&self) -> RestoreState {
        let f = self.core.flow.lock().unwrap();
        if self.core.unlocked().is_none() {
            return RestoreState::default();
        }
        f.view.clone()
    }

    pub fn begin_pick(&self) -> Option<u64> {
        self.core.edit_restore(|f| {
            self.core.admit_unlocked().ok()?;
            if f.view.restoring || self.core.restore_pending() {
                return None;
            }
            f.close(&self.core);
            f.pick = Some(f.ticket());
            f.pick
        })
    }

    pub fn inspect_file(&self, ticket: u64, path: String) {
        self.core.edit_restore(|f| {
            if f.pick == Some(ticket) && self.core.admit_unlocked().is_ok() && !self.core.restore_pending() {
                f.start(&self.core, path, None, None);
            }
        });
    }

    pub fn inspect_cloud(&self, backup: CloudBackup) {
        let started = self.cloud.with_account(|| {
            let mut f = self.core.flow.lock().unwrap();
            if self.core.admit_unlocked().is_err() || self.core.restore_pending() || f.view.restoring {
                return false;
            }
            f.start(&self.core, String::new(), Some(backup), None);
            true
        });
        if started {
            self.core.notify_only(ModelId::App);
        }
    }

    pub fn inspect_undo(&self) {
        let Some(record) = self.restore_record() else { return };
        self.core.edit_restore(|f| {
            if !f.view.busy
                && f.view.step.is_none()
                && self.core.admit_unlocked().is_ok()
                && !self.core.restore_pending()
                && visible(record.at, crate::monitor::now() / 1000)
                && let Some(path) = record.undo
            {
                f.start(&self.core, path, None, Some(record.at));
            }
        });
    }

    pub fn begin_scan(&self) -> Option<u64> {
        let mut f = self.core.flow.lock().unwrap();
        self.core.admit_unlocked().ok()?;
        if !f.can_pair() {
            return None;
        }
        f.scan = Some(f.ticket());
        f.scan
    }

    pub fn finish_scan(&self, ticket: u64, code: Option<String>) -> bool {
        self.core.edit_restore(|f| {
            if f.scan != Some(ticket) || !f.can_pair() || self.core.admit_unlocked().is_err() {
                return false;
            }
            f.scan = None;
            f.view.problem_action = None;
            f.view.problem = code.is_none().then(|| i18n::t("ui-cloud-invalid-pair"));
            true
        })
    }

    pub fn pairing_edited(&self) -> bool {
        let mut f = self.core.flow.lock().unwrap();
        if !f.can_pair() || self.core.admit_unlocked().is_err() {
            return false;
        }
        f.scan = None;
        f.view.problem_action = None;
        let changed = f.view.problem.take().is_some();
        drop(f);
        if changed {
            self.core.notify_only(ModelId::App);
        }
        true
    }

    pub fn reset_restore_input(&self) {
        self.core.edit_restore(|f| {
            f.scan = None;
            f.view.problem = None;
            f.view.problem_action = None;
            if f.view.words_ticket.is_some() {
                f.view.words_ticket = Some(f.ticket());
            }
        });
    }

    pub fn claim_pairing(&self, code: String) {
        self.core.edit_restore(|f| {
            if f.can_pair() && self.core.admit_unlocked().is_ok() {
                f.submit(&self.core, Job::Claim(Zeroizing::new(code)));
            }
        });
    }

    pub fn submit_restore(&self, ticket: u64, password: Option<String>, words: Option<String>) {
        self.core.edit_restore(|f| {
            if f.view.presentation != ticket || f.view.busy || self.core.admit_unlocked().is_err() {
                return;
            }
            let check = match f.view.step {
                Some(RestoreStep::Words) => Job::Check {
                    password: None,
                    words: Some(Zeroizing::new(words.unwrap_or_default())),
                },
                Some(RestoreStep::Password) => {
                    let Some(password) = password.filter(|p| !p.is_empty()) else {
                        f.view.problem = Some(i18n::t("ui-security-password-empty"));
                        return;
                    };
                    Job::Check {
                        password: Some(Zeroizing::new(password)),
                        words: None,
                    }
                }
                _ => return,
            };
            f.submit(&self.core, check);
        });
    }

    pub fn confirm_restore(&self, ticket: u64, password: Option<String>) {
        let password = password.map(Zeroizing::new);
        self.core.edit_restore(|f| {
            if f.view.presentation != ticket || self.core.admit_unlocked().is_err() || f.view.busy {
                return;
            }
            let new_root = f.view.root_missing || matches!(f.view.step, Some(RestoreStep::Confirm { same_root: false, .. }));
            if new_root && let Err(e) = self.core.check_new_password(password.as_ref()) {
                f.view.problem = Some(e.to_string());
                return;
            }
            if let Some(token) = f.token.take() {
                f.view.restoring = true;
                f.submit(&self.core, Job::Stage(token, password));
            }
        });
    }

    pub fn close_restore(&self) {
        self.core.edit_restore(|f| f.close(&self.core));
    }

    pub fn cancel_pending(&self) {
        self.core.edit_restore(|f| {
            if !f.view.busy && self.core.admit_unlocked().is_ok() && self.core.restore_pending() {
                f.view.presentation = f.ticket();
                f.submit(&self.core, Job::Cancel);
            }
        });
    }
}
