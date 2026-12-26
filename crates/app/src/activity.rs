//! Activity history. Append under the source lock and notify after unlocking. Preserve the
//! name at the transition, filling unresolved IDs from the first catalog that knows them.
//! Filtering and lock redaction neither discard history nor acknowledge alerts. For
//! acknowledgement take the app lock slot before history and release both before notifying.

use crate::app::{Core, ModelId};
use crate::i18n::{self, Arg, Text};
use crate::monitor::MonitorMetric;
use rokan_core::ssh::{Direction, OpensshRemoval};
use std::collections::VecDeque;
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use uuid::Uuid;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum ActivityKind {
    Connected,
    Disconnected,
    Failed,
    Bell,
    AlertRaised,
    AlertCleared,
    TransferDone,
    TransferFailed,
    ManagementStarted,
    ManagementDone,
    ManagementFailed,
    ManagementInterrupted,
}

#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ActivityEntry {
    pub id: u64,
    pub at: i64,
    pub kind: ActivityKind,
    pub alert: bool,
    pub text: String,
    pub detail: String,
    pub connection: Option<String>,
    pub session: Option<String>,
}

#[derive(PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ActivityLogSnapshot {
    pub entries: Vec<ActivityEntry>,
    pub alerts_only: bool,
    pub unread_alerts: u32,
    pub latest: Option<ActivityEntry>,
}

impl fmt::Debug for ActivityEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ActivityEntry")
            .field("id", &self.id)
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for ActivityLogSnapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ActivityLogSnapshot")
            .field("entries", &self.entries.len())
            .field("unread_alerts", &self.unread_alerts)
            .finish_non_exhaustive()
    }
}

impl ActivityLogSnapshot {
    pub(crate) fn redact(&mut self) {
        self.entries.clear();
        self.latest = None;
    }
}

pub(crate) enum Event {
    Connected,
    Disconnected,
    Failed,
    Bell,
    Raised(MonitorMetric),
    Cleared(MonitorMetric),
    Latency { delay: bool, raised: bool, target: String },
    Uploaded(String),
    Downloaded,
    DiskUsage { path: String, percent: String },
    TransferFailed(Direction),
    ManagementInterrupted { action: &'static str, target: String },
    ManagementStarted { action: &'static str, target: String },
    Management { action: &'static str, target: String, failed: bool },
    Openssh(OpensshRemoval),
}

impl Event {
    fn message(&self) -> (ActivityKind, &'static str) {
        use ActivityKind as Kind;
        use Direction::{Download, Upload};
        use MonitorMetric::{Cpu, Disk, Memory};
        match self {
            Self::ManagementInterrupted { .. } => (Kind::ManagementInterrupted, "activity-management-interrupted"),
            Self::ManagementStarted { .. } => (Kind::ManagementStarted, "activity-management-started"),
            Self::Management { failed: false, .. } => (Kind::ManagementDone, "activity-management-done"),
            Self::Management { failed: true, .. } => (Kind::ManagementFailed, "activity-management-failed"),
            Self::Openssh(removal) => (
                match removal {
                    OpensshRemoval::Removed => Kind::ManagementDone,
                    OpensshRemoval::Failed => Kind::ManagementFailed,
                    OpensshRemoval::Unconfirmed => Kind::ManagementInterrupted,
                },
                crate::monitor::openssh_key(*removal),
            ),
            Self::Connected => (Kind::Connected, "activity-connected"),
            Self::Disconnected => (Kind::Disconnected, "activity-disconnected"),
            Self::Failed => (Kind::Failed, "activity-failed"),
            Self::Bell => (Kind::Bell, "activity-bell"),
            Self::Raised(Cpu) => (Kind::AlertRaised, "activity-cpu-raised"),
            Self::Raised(Memory) => (Kind::AlertRaised, "activity-memory-raised"),
            Self::DiskUsage { .. } => (Kind::AlertRaised, "activity-disk-usage"),
            Self::Raised(Disk) => (Kind::AlertRaised, "activity-disk-raised"),
            Self::Cleared(Cpu) => (Kind::AlertCleared, "activity-cpu-cleared"),
            Self::Cleared(Memory) => (Kind::AlertCleared, "activity-memory-cleared"),
            Self::Cleared(Disk) => (Kind::AlertCleared, "activity-disk-cleared"),
            Self::Latency {
                delay: false, raised: true, ..
            } => (Kind::AlertRaised, "activity-latency-loss-raised"),
            Self::Latency {
                delay: false, raised: false, ..
            } => (Kind::AlertCleared, "activity-latency-loss-cleared"),
            Self::Latency { delay: true, raised: true, .. } => (Kind::AlertRaised, "activity-latency-delay-raised"),
            Self::Latency {
                delay: true, raised: false, ..
            } => (Kind::AlertCleared, "activity-latency-delay-cleared"),
            Self::Uploaded(_) => (Kind::TransferDone, "activity-upload-done"),
            Self::Downloaded => (Kind::TransferDone, "activity-download-done"),
            Self::TransferFailed(Upload) => (Kind::TransferFailed, "activity-upload-failed"),
            Self::TransferFailed(Download) => (Kind::TransferFailed, "activity-download-failed"),
        }
    }
}

impl ActivityKind {
    fn alert(self) -> bool {
        matches!(self, Self::Failed | Self::AlertRaised | Self::TransferFailed | Self::ManagementFailed)
    }
}

#[derive(Default)]
pub(crate) struct History {
    entries: VecDeque<Record>,
    alerts_only: bool,
    unread_alerts: u32,
}

struct Record {
    id: u64,
    at: i64,
    kind: ActivityKind,
    event: Event,
    host: Option<(Uuid, String)>,
    session: Option<Uuid>,
    detail: Option<Text>,
}

impl Record {
    fn text(&self, lang: &str) -> String {
        let name = self
            .host
            .as_ref()
            .map_or_else(|| Text::new("session-local").render(lang), |(_, name)| name.clone());
        let mut text = Text::new(self.event.message().1).arg("name", Arg::Str(name.clone()));
        if let Event::Openssh(_) = &self.event {
            text = text.arg("host", Arg::Str(name));
        }
        if let Event::Uploaded(file) = &self.event {
            text = text.arg("file", Arg::Str(file.clone()));
        }
        if let Event::Latency { target, .. } = &self.event {
            text = text.arg("target", Arg::Str(target.clone()));
        }
        if let Event::DiskUsage { path, percent } = &self.event {
            text = text.arg("path", Arg::Str(path.clone())).arg("percent", Arg::Str(percent.clone()));
        }
        if let Event::ManagementInterrupted { action, target } | Event::ManagementStarted { action, target } | Event::Management { action, target, .. } =
            &self.event
        {
            text = text
                .arg("action", Arg::Str(Text::new(action).render(lang)))
                .arg("target", Arg::Str(target.clone()));
        }
        text.render(lang)
    }
}

impl Core {
    pub(crate) fn record(&self, event: Event, host: Option<(Uuid, String)>, session: Option<Uuid>, detail: Option<Text>) -> bool {
        let mut history = self.history.lock().unwrap();
        if self.closed.load(Ordering::SeqCst) {
            return false;
        }
        let (kind, _) = event.message();
        let id = history.entries.front().map_or(1, |entry| entry.id + 1);
        if history.entries.len() == 500 {
            history.entries.pop_back();
        }
        if kind.alert() {
            history.unread_alerts = history.unread_alerts.saturating_add(1);
        }
        history.entries.push_front(Record {
            id,
            at: (crate::monitor::now() / 1000) as i64,
            kind,
            event,
            host,
            session,
            detail,
        });
        true
    }

    pub(crate) fn name_records(&self, name: impl Fn(Uuid) -> Option<String>) -> bool {
        let mut history = self.history.lock().unwrap();
        let mut named = false;
        for (id, shown) in history.entries.iter_mut().filter_map(|record| record.host.as_mut()) {
            if *shown == id.to_string()
                && let Some(name) = name(*id)
            {
                *shown = name;
                named = true;
            }
        }
        named
    }
}

#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct ActivityLog {
    pub(crate) core: Arc<Core>,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl ActivityLog {
    pub fn state(&self) -> ActivityLogSnapshot {
        self.core.snapshot(
            || {
                let lang = i18n::current();
                let history = self.core.history.lock().unwrap();
                let entry = |r: &Record| ActivityEntry {
                    id: r.id,
                    at: r.at,
                    kind: r.kind,
                    alert: r.kind.alert(),
                    text: r.text(&lang),
                    detail: r.detail.as_ref().map(|detail| detail.render(&lang)).unwrap_or_default(),
                    connection: r.host.as_ref().map(|(id, _)| id.to_string()),
                    session: r.session.map(|id| id.to_string()),
                };
                let entries = history.entries.iter().filter(|r| !history.alerts_only || r.kind.alert()).map(entry).collect();
                ActivityLogSnapshot {
                    entries,
                    alerts_only: history.alerts_only,
                    unread_alerts: history.unread_alerts,
                    latest: history.entries.front().map(entry),
                }
            },
            ActivityLogSnapshot::redact,
        )
    }

    pub fn set_alerts_only(&self, alerts_only: bool) {
        {
            let mut history = self.core.history.lock().unwrap();
            if history.alerts_only == alerts_only {
                return;
            }
            history.alerts_only = alerts_only;
        }
        self.core.notify(ModelId::Activity);
    }

    pub fn seen(&self) {
        let cleared = self
            .core
            .while_unlocked(|| std::mem::take(&mut self.core.history.lock().unwrap().unread_alerts));
        if cleared.unwrap_or_default() != 0 {
            self.core.notify(ModelId::Activity);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::App;
    use crate::backend::BackendError;
    use crate::backend::mock::{MockMonitor, method};
    use crate::monitor::tests as monitor;
    use crate::sessions::tests::{Env, env, pass_the_gap};
    use crate::transfers::tests as transfer;
    use ActivityKind::*;
    use rokan_core::ssh::Disconnect;
    use rokan_core::ssh::{FileError, ManagerError, SessionEvent, SftpError, Tree};
    use rokan_term::session::TermEvent;
    use std::time::Duration;

    fn kinds(app: &App) -> Vec<ActivityKind> {
        app.activity().state().entries.into_iter().rev().map(|entry| entry.kind).collect()
    }

    async fn connected(env: &Env) -> String {
        let id = env.connect(0);
        env.settle().await;
        assert_eq!(kinds(&env.app), [Connected]);
        id
    }

    #[tokio::test]
    async fn only_explicit_close_records_disconnect() {
        for (action, expected) in [("close", &[Connected, Disconnected][..]), ("shutdown", &[Connected][..])] {
            let env = env().await;
            connected(&env).await;
            if action == "close" {
                env.sessions.close_tab(env.sessions.state().active.unwrap());
            } else {
                let app = env.app.clone();
                tokio::task::spawn_blocking(move || app.shutdown()).await.unwrap();
            }
            assert_eq!(kinds(&env.app), expected, "{action}");
        }
    }

    #[tokio::test]
    async fn fast_remote_exit_and_disconnect_record_each_successful_open_first() {
        let env = env().await;
        let mock = env.mock.clone();
        env.mock.set_open_hook(Box::new(move |_| mock.emit_session(0, SessionEvent::Exited(Some(0)))));
        let id = env.connect(0);
        env.settle().await;
        assert_eq!(kinds(&env.app), [Connected, Disconnected]);

        let mock = env.mock.clone();
        env.mock
            .set_open_hook(Box::new(move |_| mock.emit_session(1, SessionEvent::Disconnected(Disconnect::Local))));
        env.sessions.reconnect(id.clone()).unwrap();
        env.settle().await;
        assert_eq!(kinds(&env.app), [Connected, Disconnected, Connected, Disconnected]);
        env.sessions.close_session(id);
        assert_eq!(kinds(&env.app), [Connected, Disconnected, Connected, Disconnected]);
    }

    #[tokio::test]
    async fn a_record_made_before_the_host_list_loaded_takes_its_name_from_it() {
        let mock = crate::backend::mock::MockBackend::new(crate::backend::mock::MockScenario::Populated { connections: 2, groups: 0 });
        let (app, _rec) = crate::testing::start(mock.clone(), "en-US").await;
        let profile = crate::backend::Backend::connections(&*mock).await.unwrap().remove(0);
        app.sessions().connect(profile.id.to_string());
        crate::testing::settle(&app).await;
        app.hosts().reload().await.unwrap();
        assert_eq!(app.activity().state().entries[0].text, format!("Connected to {}", profile.name));
    }

    async fn fail_open(env: &Env) {
        env.mock.fail_next(method::OPEN_SSH_TERMINAL, BackendError::Manager(ManagerError::Locked));
        env.connect(0);
        env.settle().await;
    }

    #[tokio::test]
    async fn exhausted_reconnect_and_first_dial_failure_are_alerts() {
        let env = env().await;
        connected(&env).await;
        env.mock.emit_session(
            0,
            SessionEvent::Reconnecting {
                attempt: 0,
                delay: Duration::ZERO,
            },
        );
        env.mock.emit_session(0, SessionEvent::ReconnectFailed(ManagerError::Locked));
        env.settle().await;
        fail_open(&env).await;
        assert_eq!(kinds(&env.app), [Connected, Disconnected, Failed, Failed]);
        assert_eq!(env.app.activity().state().unread_alerts, 2);
    }

    #[tokio::test]
    async fn late_events_from_an_old_generation_are_ignored() {
        let env = env().await;
        let id = connected(&env).await;
        env.mock.emit_session(0, SessionEvent::Exited(None));
        env.settle().await;
        env.sessions.reconnect(id.clone()).unwrap();
        env.settle().await;
        env.mock.emit_session(0, SessionEvent::Disconnected(Disconnect::Local));
        env.sessions.set_watched(false);
        env.post(&id, 1, TermEvent::Bell);
        env.settle().await;
        assert_eq!(kinds(&env.app), [Connected, Disconnected, Connected]);
    }

    #[tokio::test]
    async fn only_published_notices_record_local_activity() {
        let env = env().await;
        let local = env.sessions.open_local();
        env.settle().await;
        env.sessions.set_watched(false);
        env.post(&local, 1, TermEvent::Title("untrusted title".into()));
        env.post(&local, 1, TermEvent::Bell);
        env.post(&local, 1, TermEvent::Bell);
        env.post(
            &local,
            1,
            TermEvent::Notify {
                title: None,
                body: "untrusted body".into(),
            },
        );
        env.settle().await;
        assert_eq!(env.sessions.state().sessions[0].notice.as_ref().unwrap().serial, 2);
        let snapshot = env.app.activity().state();
        assert_eq!(snapshot.entries.len(), 2);
        for entry in snapshot.entries {
            assert_eq!(entry.kind, Bell);
            assert_eq!(entry.session.as_ref(), Some(&local));
            assert_eq!(entry.connection, None);
            assert_eq!(entry.text, "Local · Terminal bell");
        }
        env.sessions.close_session(local);
        env.mock.fail_next(method::OPEN_LOCAL_TERMINAL, BackendError::Unavailable);
        env.sessions.open_local();
        env.settle().await;
        assert_eq!(kinds(&env.app), [Bell, Bell]);
    }

    #[tokio::test(start_paused = true)]
    async fn bell_recorded_per_published_notice() {
        let env = env().await;
        let id = connected(&env).await;
        env.post(&id, 1, TermEvent::Bell);
        env.settle().await;
        env.sessions.set_watched(false);
        let osc = || TermEvent::Notify {
            title: None,
            body: "remote content".into(),
        };
        for event in [TermEvent::Bell, TermEvent::Bell, osc(), osc(), osc()] {
            env.post(&id, 1, event);
        }
        env.settle().await;
        assert_eq!(kinds(&env.app), [Connected, Bell, Bell]);
        pass_the_gap(&env).await;
        env.post(&id, 1, osc());
        env.settle().await;
        env.sessions.set_watched(true);
        pass_the_gap(&env).await;
        assert_eq!(kinds(&env.app), [Connected, Bell, Bell, Bell]);
    }

    #[tokio::test(start_paused = true)]
    async fn disk_alert_records_the_mount_once_per_crossing() {
        let env = monitor::env().await;
        monitor::kept_disk_alert(&env).await;

        assert_eq!(details(&env.app), [(AlertRaised, "Alert".to_owned())]);
        assert!(env.app.activity().state().entries[0].text.contains("/data"));

        env.ticks(60).await;
        assert_eq!(kinds(&env.app), [AlertRaised]);
        env.mock.set_filesystems(monitor::A, Some(vec![monitor::filesystem("/data", 100, 50, 50)]));

        env.ticks(60).await;
        assert_eq!(details(&env.app)[1], (AlertCleared, String::new()));
        env.ticks(60).await;
        assert_eq!(kinds(&env.app), [AlertRaised, AlertCleared]);
        assert_eq!(env.app.activity().state().unread_alerts, 1);
    }

    #[tokio::test(start_paused = true)]
    async fn missing_or_unreadable_full_mount_does_not_record_recovery() {
        for missing in [
            Vec::new(),
            vec![monitor::filesystem("/data", 0, 0, 0)],
            vec![monitor::filesystem("/da\u{7}ta", 100, 50, 50)],
        ] {
            let env = monitor::env().await;
            monitor::kept_disk_alert(&env).await;
            let mut readings = missing;
            readings.push(monitor::filesystem("/", 100, 50, 50));
            env.mock.set_filesystems(monitor::A, Some(readings));
            env.ticks(60).await;
            assert!(env.monitor.state().alerts.is_empty());
            assert_eq!(kinds(&env.app), [AlertRaised]);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn paused_or_stale_alert_does_not_record_clear() {
        let env = monitor::env().await;
        monitor::kept_disk_alert(&env).await;
        env.mock.set_monitor(monitor::A, MockMonitor::Paused);
        env.ticks(182).await;
        assert!(env.monitor.state().alerts.is_empty());
        assert_eq!(kinds(&env.app), [AlertRaised]);
    }

    #[tokio::test]
    async fn transfer_done_failed_and_retry_recorded() {
        let env = transfer::env().await;
        let id = env.download_to("b.txt", "/l/dropped/b.txt").await.unwrap();
        transfer::finish(&transfer::links(&env)[0], Err(FileError::Remote(SftpError::PermissionDenied)));
        env.settle().await;

        let rows = env.transfers.state().rows;
        let reason = rows
            .iter()
            .find(|row| row.state == crate::transfers::TransferState::Failed)
            .unwrap()
            .status
            .clone();
        let entries = details(&env.app);
        assert_eq!(entries[1].0, TransferFailed);
        assert!(!entries[1].1.is_empty() && reason.contains(&entries[1].1), "{reason} {:?}", entries[1]);
        env.transfers.retry(id).unwrap();
        env.settle().await;
        transfer::finish(&transfer::links(&env)[1], Ok(()));
        env.settle().await;
        assert_eq!(details(&env.app)[2], (TransferDone, crate::format::bytes(20)));
        env.set_conflict(crate::transfers::ConflictPolicy::Skip).await;
        env.download_to("b.txt", "/l/b.txt").await.unwrap();
        transfer::finish(&transfer::links(&env)[2], Err(FileError::Exists));
        env.settle().await;
        transfer::put_folder(&env, "/l/empty", Tree::default());
        env.upload(&["/l/empty"], None).await.unwrap();
        env.mock.fail_next(method::LOCAL_TREE, BackendError::File(FileError::TooMany));
        env.upload(&["/l/empty"], None).await.unwrap();
        assert_eq!(kinds(&env.app), [Connected, TransferFailed, TransferDone, TransferDone, TransferFailed]);
        assert_eq!(env.app.activity().state().unread_alerts, 2);
    }

    fn details(app: &App) -> Vec<(ActivityKind, String)> {
        app.activity()
            .state()
            .entries
            .into_iter()
            .rev()
            .map(|entry| (entry.kind, entry.detail))
            .collect()
    }

    #[tokio::test]
    async fn session_entries_carry_the_reason_or_exit_code() {
        let env = env().await;
        connected(&env).await;
        env.mock.emit_session(0, SessionEvent::Disconnected(Disconnect::KeepaliveTimeout));

        for attempt in 0..3 {
            env.mock.emit_session(
                0,
                SessionEvent::Reconnecting {
                    attempt,
                    delay: Duration::ZERO,
                },
            );
        }
        for _ in 0..2 {
            env.mock.emit_session(0, SessionEvent::Reconnected);
        }

        env.mock.emit_session(0, SessionEvent::Exited(Some(3)));
        env.settle().await;
        fail_open(&env).await;
        let failed = env.sessions.state().sessions.into_iter().find_map(|view| match view.status {
            crate::sessions::SessionStatus::Failed { message } => Some(message),
            _ => None,
        });
        let failed = failed.unwrap();
        assert!(!failed.is_empty());
        let expected = [
            (Connected, ""),
            (Disconnected, "Keepalive timeout"),
            (Connected, ""),
            (Disconnected, "Exit code 3"),
            (Failed, failed.as_str()),
        ];
        assert_eq!(details(&env.app), expected.map(|(kind, detail)| (kind, detail.to_owned())));
    }

    #[tokio::test]
    async fn transfer_text_respects_direction() {
        for direction in ["upload", "download"] {
            let env = transfer::env().await;
            if direction == "upload" {
                env.upload(&["/l/a.bin"], None).await.unwrap();
            } else {
                env.download_to("b.txt", "/l/remote-name.txt").await.unwrap();
            }
            transfer::finish(&transfer::links(&env)[0], Ok(()));
            env.settle().await;
            let entry = env.app.activity().state().entries.remove(0);
            assert_eq!(entry.kind, TransferDone, "{direction}");
            if direction == "upload" {
                assert_eq!(entry.text, "Uploaded a.bin to db-1");
            } else {
                assert!(entry.text.contains("db-1"));
                assert!(!entry.text.contains(".txt"));
                assert!(!format!("{entry:?}").contains("db-1"));
            }
        }
    }

    #[tokio::test]
    async fn alert_filter_and_read_status_across_lock() {
        let env = env().await;
        env.app.set_password(None, "pw".into()).await.unwrap();
        fail_open(&env).await;

        env.connect(0);
        env.settle().await;
        let log = env.app.activity();
        let latest = log.state().entries[0].text.clone();
        log.set_alerts_only(true);
        assert!(log.state().alerts_only);
        assert_eq!(kinds(&env.app), [Failed]);
        assert_eq!(log.state().latest.map(|e| e.text), Some(latest));
        assert!(log.state().entries[0].alert);
        assert_eq!(log.state().unread_alerts, 1);

        assert!(!env.app.state().lock.locked);

        env.app.lock().await;
        assert!(env.app.state().lock.locked);
        log.seen();
        assert_eq!(log.state().unread_alerts, 1, "locked seen");

        env.app.unlock("pw".into()).await;
        assert!(!env.app.state().lock.locked);
        assert_eq!(log.state().unread_alerts, 1);
        log.seen();
        assert_eq!(log.state().unread_alerts, 0);
        assert_eq!(kinds(&env.app), [Failed], "read alerts remain visible");
    }

    #[tokio::test]
    async fn same_second_entries_keep_order_when_capped() {
        crate::testing::set_clock(1_800_000_000_000);

        let env = env().await;
        connected(&env).await;
        for _ in 0..251 {
            env.mock.emit_session(0, SessionEvent::Disconnected(Disconnect::Local));
            env.mock.emit_session(0, SessionEvent::Reconnected);
        }
        env.settle().await;
        let entries = env.app.activity().state().entries;
        assert_eq!(entries.len(), 500);
        assert_eq!(entries[0].id - entries[499].id, 499);
        assert_eq!(entries[499].kind, Disconnected);
        assert_eq!((entries[0].at, entries[1].at), (1_800_000_000, 1_800_000_000));
        assert!(entries[0].id > entries[1].id);
    }

    #[tokio::test]
    async fn locking_redacts_in_flight_and_current_snapshots_but_keeps_alerts() {
        let env = env().await;
        connected(&env).await;
        env.app.set_password(None, "pw".into()).await.unwrap();
        let (reading, started) = tokio::sync::oneshot::channel();
        let (release, resume) = std::sync::mpsc::channel();
        let app = env.app.clone();
        let read = tokio::task::spawn_blocking(move || {
            crate::testing::AFTER_SNAPSHOT_READ.set(Some(Box::new(move || {
                reading.send(()).unwrap();
                resume.recv_timeout(Duration::from_secs(10)).unwrap();
            })));
            app.activity().state()
        });
        tokio::time::timeout(Duration::from_secs(5), started).await.unwrap().unwrap();

        env.app.lock().await;
        env.mock.emit_session(0, SessionEvent::ReconnectFailed(ManagerError::Locked));
        env.settle().await;
        let locked = env.app.activity().state();
        assert!(locked.entries.is_empty() && locked.latest.is_none());
        assert_eq!(locked.unread_alerts, 1);
        env.app.unlock("pw".into()).await;
        assert_eq!(kinds(&env.app), [Connected, Failed]);
        release.send(()).unwrap();
        let snapshot = read.await.unwrap();
        assert!(snapshot.entries.is_empty() && snapshot.latest.is_none(), "snapshot started before lock");
    }

    #[tokio::test]
    async fn entry_text_uses_local_names_only() {
        let env = env().await;
        let id = connected(&env).await;
        env.sessions.set_watched(false);
        env.post(&id, 1, TermEvent::Title("remote-title".into()));
        env.post(
            &id,
            1,
            TermEvent::Notify {
                title: None,
                body: "remote-body".into(),
            },
        );
        env.mock.emit_session(0, SessionEvent::Disconnected(Disconnect::Io("remote-error".into())));
        env.settle().await;
        let snapshot = env.app.activity().state();
        assert_eq!(snapshot.entries.len(), 3);
        for entry in &snapshot.entries {
            assert_eq!(entry.session.as_ref(), Some(&id));
            assert_eq!(entry.connection, Some(env.ids[0].to_string()));
            assert!(entry.text.contains("db-1") && !entry.text.contains("remote-"));
        }
        assert!(!format!("{snapshot:?}").contains("db-1"));
    }

    #[test]
    fn every_text_exists() {
        let messages = crate::i18n::tests::source_messages();
        for key in [
            "connected",
            "disconnected",
            "failed",
            "bell",
            "cpu-raised",
            "cpu-cleared",
            "memory-raised",
            "memory-cleared",
            "disk-raised",
            "disk-cleared",
            "upload-done",
            "upload-failed",
            "download-done",
            "download-failed",
            "detail-exit",
            "detail-usage",
            "detail-done",
        ] {
            assert!(messages.contains_key(&format!("activity-{key}")), "{key}");
        }
    }
}
