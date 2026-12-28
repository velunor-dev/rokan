//! Consume each source independently before checking batch visibility. Only an explicit
//! click withdraws the last completed batch. A language change does not change identity.
//! The main actor submits synchronously and rechecks delivery after authorization. Clearing
//! wanted deliveries must not reset the source cursors or unlock would replay hidden text.
//! Asking for the route of the notice of costs also shows on their page what it is about.

use super::{App, AppPage};
use crate::costs;
use crate::i18n::{self, Arg};
use crate::layout::{Dock, LayoutEdit, PanelSlot};
use crate::monitor::monitor_sections;
use crate::sessions::{SessionStatus, SessionTarget};
use crate::transfers::TransferBatch;
use std::collections::{BTreeMap, HashMap};

#[derive(Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum NoticeRoute {
    Raise,
    Account,
    Session,
    Transfer,
    Batch,
    Certificates { connection: String },
    Cost,
    Monitor,
}
const CLOUD: &str = "rokan-cloud-backup";
const BATCH: &str = "transfers-done";

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct SystemNotice {
    pub id: String,
    pub serial: u64,
    pub title: String,
    pub subtitle: String,
    pub body: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum NoticeSource {
    Session,
    Transfer,
    Cert,
    Monitor,
    Cost,
    Batch,
}

#[derive(Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct NoticeDiff {
    pub post: Vec<SystemNotice>,
    pub withdraw: Vec<String>,
}

#[derive(Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum CloudNoticeChange {
    Keep,
    Clear { withdraw: bool },
    Post { code: String, notice: SystemNotice },
}

#[derive(Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum Delivery {
    Skip,
    Placeholder,
    Show,
}

#[derive(Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum MonitorRoute {
    Unknown,
    Raise,
    Terminal { focus: Option<String> },
    Connect { connection: String },
}

#[derive(Default)]
pub(super) struct Notices {
    posted: HashMap<NoticeSource, BTreeMap<String, u64>>,
    batch: Option<u64>,
    cloud_serial: u64,
    wanted: HashMap<String, u64>,
}

impl SystemNotice {
    fn alert(id: String, serial: u64, title: String, body: String) -> Self {
        Self {
            id,
            serial,
            title,
            subtitle: String::new(),
            body,
        }
    }

    fn batch(batch: TransferBatch) -> Self {
        let done = ("done", Arg::Str(batch.completed.to_string()));
        let body = if batch.failed == 0 {
            i18n::tf("ui-notice-transfers-done", &[done])
        } else {
            i18n::tf("ui-notice-transfers-done-failed", &[done, ("failed", Arg::Str(batch.failed.to_string()))])
        };
        Self::alert(BATCH.into(), batch.serial, i18n::t("ui-nav-transfers"), body)
    }
}

impl Notices {
    fn diff(&mut self, source: NoticeSource, notices: impl Iterator<Item = SystemNotice>) -> NoticeDiff {
        let posted = self.posted.entry(source).or_default();
        let mut stale = std::mem::take(posted);
        let mut diff = NoticeDiff::default();
        for notice in notices {
            let previous = stale.remove(&notice.id);
            posted.insert(notice.id.clone(), notice.serial);
            if previous != Some(notice.serial) {
                diff.post.push(notice);
            }
        }
        diff.withdraw = stale.into_keys().collect();
        diff
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl App {
    pub fn notice_diff(&self, source: NoticeSource, shown: bool) -> NoticeDiff {
        let mut notices = self.notices.lock().unwrap();
        match source {
            NoticeSource::Session => notices.diff(
                source,
                self.sessions.notices().into_iter().map(|(id, notice)| SystemNotice {
                    id,
                    serial: notice.serial,
                    title: notice.source,
                    subtitle: notice.title.unwrap_or_default(),
                    body: notice.body,
                }),
            ),
            NoticeSource::Cert => notices.diff(
                source,
                self.cert_alerts().into_iter().map(|a| SystemNotice::alert(a.id, a.serial, a.title, a.body)),
            ),
            NoticeSource::Monitor => notices.diff(
                source,
                self.monitor
                    .current_alerts()
                    .into_iter()
                    .map(|a| SystemNotice::alert(a.id, a.serial, a.title, a.body)),
            ),
            NoticeSource::Cost => notices.diff(source, self.costs.notice(i18n::current_tag()).into_iter()),
            NoticeSource::Transfer => notices.diff(
                source,
                self.transfers
                    .edit_alerts()
                    .into_iter()
                    .map(|a| SystemNotice::alert(a.id, a.serial, a.title, a.body)),
            ),
            NoticeSource::Batch => {
                let Some(batch) = self.transfers.finished_batch() else {
                    return NoticeDiff::default();
                };
                if notices.batch.replace(batch.serial) == Some(batch.serial) || shown || !self.core.settings.transfer_notice() {
                    return NoticeDiff::default();
                }
                NoticeDiff {
                    post: vec![SystemNotice::batch(batch)],
                    withdraw: vec![],
                }
            }
        }
    }

    pub fn cloud_notice(&self, sent: Vec<String>) -> CloudNoticeChange {
        let Some(generation) = self.core.unlocked() else {
            return CloudNoticeChange::Keep;
        };
        let cloud = self.cloud.snapshot();
        let mut notices = self.notices.lock().unwrap();
        if self.core.unlocked() != Some(generation) {
            return CloudNoticeChange::Keep;
        }
        if cloud.failure_streak == 0 {
            return CloudNoticeChange::Clear {
                withdraw: notices.wanted.contains_key(CLOUD),
            };
        }
        let (Some(code), Some(reason)) = (cloud.failure_code, cloud.last_error) else {
            return CloudNoticeChange::Keep;
        };
        if cloud.failure_streak < 3 || sent.contains(&code) {
            return CloudNoticeChange::Keep;
        }
        notices.cloud_serial += 1;
        let body = i18n::tf("ui-cloud-notice-note", &[("reason", Arg::Str(reason))]);
        let notice = SystemNotice::alert(CLOUD.into(), notices.cloud_serial, i18n::t("ui-cloud-notice"), body);
        CloudNoticeChange::Post { code, notice }
    }

    pub fn submit_notice(&self, id: String, serial: u64) -> bool {
        self.notices.lock().unwrap().wanted.insert(id, serial);
        self.core.unlocked().is_none()
    }

    pub fn notice_delivery(&self, id: String, serial: u64, hidden_at_submit: bool) -> Delivery {
        if self.notices.lock().unwrap().wanted.get(&id) != Some(&serial) {
            Delivery::Skip
        } else if hidden_at_submit || self.core.unlocked().is_none() {
            Delivery::Placeholder
        } else {
            Delivery::Show
        }
    }

    pub fn withdraw_notices(&self, ids: Vec<String>) -> bool {
        let mut notices = self.notices.lock().unwrap();
        for id in ids {
            notices.wanted.remove(&id);
        }
        notices.wanted.is_empty()
    }

    pub fn has_notices(&self) -> bool {
        !self.notices.lock().unwrap().wanted.is_empty()
    }

    pub fn clear_notices(&self) {
        self.notices.lock().unwrap().wanted.clear();
    }

    pub fn notice_route(&self, id: String) -> NoticeRoute {
        if self.core.unlocked().is_none() || id == "rokan-locked" {
            return NoticeRoute::Raise;
        }
        if id == CLOUD {
            return NoticeRoute::Account;
        }
        if self.sessions.state().sessions.iter().any(|s| s.id == id) {
            return NoticeRoute::Session;
        }
        if self.transfers().header().alerts.iter().any(|a| a.id == id) {
            return NoticeRoute::Transfer;
        }
        if id.starts_with("cert-") {
            return self
                .cert_alerts()
                .into_iter()
                .find(|a| a.id == id)
                .map_or(NoticeRoute::Raise, |a| NoticeRoute::Certificates { connection: a.connection });
        }
        if id == costs::NOTICE {
            self.costs.show_notice();
            return NoticeRoute::Cost;
        }
        if id == BATCH { NoticeRoute::Batch } else { NoticeRoute::Monitor }
    }

    pub fn monitor_route(&self, id: String) -> MonitorRoute {
        let Some(alert) = self.monitor.current_alerts().into_iter().find(|a| a.id == id) else {
            return if ["cpu-", "memory-", "disk-", "latency-"].iter().any(|prefix| id.starts_with(prefix)) {
                MonitorRoute::Raise
            } else {
                MonitorRoute::Unknown
            };
        };
        let sessions = self.sessions.state();
        let mut first = None;
        for session in sessions.sessions {
            if session.status != SessionStatus::Connected || !matches!(session.target, SessionTarget::Ssh { connection, .. } if connection == alert.connection)
            {
                continue;
            }
            if sessions.focused.as_ref() == Some(&session.id) {
                return MonitorRoute::Terminal { focus: None };
            }
            first.get_or_insert(session.id);
        }
        if first.is_none() && uuid::Uuid::parse_str(&alert.connection).is_ok_and(|id| self.background.holds(id)) {
            return MonitorRoute::Connect { connection: alert.connection };
        }
        MonitorRoute::Terminal { focus: first }
    }

    pub fn open_monitor_notice(&self, id: String) -> MonitorRoute {
        if self.core.unlocked().is_none() {
            return MonitorRoute::Raise;
        }
        let route = self.monitor_route(id.clone());
        match &route {
            MonitorRoute::Unknown | MonitorRoute::Raise => return route,
            MonitorRoute::Terminal { focus } => {
                if let Some(session) = focus {
                    self.sessions.focus(session.clone());
                }
            }
            MonitorRoute::Connect { connection } => {
                self.sessions.connect(connection.clone());
            }
        }
        if self.latency.show_alert(&id) {
            let unfold = LayoutEdit::CollapseDetail {
                defaults: monitor_sections(&self.settings.monitor_widgets()),
                id: "targets".into(),
                on: false,
            };
            for edit in [unfold, LayoutEdit::Activate { panel: "monitor".into() }] {
                let monitor = PanelSlot {
                    id: "monitor".into(),
                    dock: Dock::Trailing,
                };
                self.settings.edit_layout("terminal".into(), vec![monitor], edit);
            }
        }
        self.navigate(AppPage::Terminal);
        route
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diff_is_per_source_and_forgets_withdrawn_ids() {
        let mut notices = Notices::default();
        let alert = |id: &str, serial, body: &str| SystemNotice::alert(id.into(), serial, "host".into(), body.into());
        let diff = |notices: &mut Notices, rows: Vec<SystemNotice>| notices.diff(NoticeSource::Monitor, rows.into_iter());
        let first = vec![alert("b", 1, "old"), alert("a", 2, "old")];
        assert_eq!(diff(&mut notices, first.clone()).post, first);
        assert_eq!(notices.diff(NoticeSource::Cert, first.clone().into_iter()).post, first);
        let next = alert("a", 3, "new");
        assert_eq!(diff(&mut notices, vec![alert("b", 1, "translated"), next.clone()]).post, [next]);
        assert_eq!(diff(&mut notices, vec![]).withdraw, ["a", "b"]);
        assert_eq!(diff(&mut notices, vec![]), NoticeDiff::default());
        assert_eq!(diff(&mut notices, first.clone()).post, first);
    }
}
