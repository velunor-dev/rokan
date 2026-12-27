//! The tray reads one source at a time and rechecks the lock generation after collecting the summary.
//! Display names come from the local connection catalog. Debug output omits names and rendered text.
//! Recheck activity after import settles. Keep the interrupted work from a postponed relaunch
//! until consent, rendering its counts in the current language when presentation is ready.
//! A consent covers the edits made before its question, any later one asks again.

use crate::app::{Core, ModelId};
use crate::documents::Documents;
use crate::forwards::{ForwardState, Forwards};
use crate::i18n::{self, Arg, Text};
use crate::monitor::Monitor;
use crate::sessions::{ConfirmText, Sessions};
use crate::transfers::{TransferDirection, TransferState, Transfers, TransfersSnapshot};
use std::fmt;
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum TrayIcon {
    Normal,
    Attention,
    Locked,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum TrayDot {
    Connecting,
    Connected,
    Reconnecting,
    Disconnected,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum TrayForwardAction {
    Start,
    Stop,
}

#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct TraySession {
    pub id: String,
    pub name: String,
    pub title: Option<String>,
    pub status: TrayDot,
    pub attention: bool,
    pub local: bool,
}

#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct TrayForward {
    pub id: String,
    pub name: String,
    pub state: ForwardState,
    pub action: Option<TrayForwardAction>,
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct TrayCounts {
    pub pinned: u32,
    pub ssh: u32,
    pub local: u32,
    pub batches: u32,
    pub forwards: u32,
    pub transfers: u32,
    pub tunnels: u32,
}

#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct TrayTransfer {
    pub id: String,
    pub name: String,
    pub direction: TransferDirection,
    pub percent: Option<u32>,
    pub speed: String,
}

#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct TraySnapshot {
    pub icon: TrayIcon,
    pub sessions: Vec<TraySession>,
    pub forwards: Vec<TrayForward>,
    pub counts: TrayCounts,
    pub transfers: Vec<TrayTransfer>,
    pub transfers_percent: Option<u8>,
    pub transfers_summary: String,
    pub busy: bool,
    pub quit_summary: Option<String>,
    pub quit_pending: bool,
}

impl fmt::Debug for TraySession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TraySession").field("status", &self.status).finish_non_exhaustive()
    }
}

impl fmt::Debug for TrayForward {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TrayForward").field("state", &self.state).finish_non_exhaustive()
    }
}

impl fmt::Debug for TraySnapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TraySnapshot")
            .field("icon", &self.icon)
            .field("counts", &self.counts)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum QuitStep {
    Go,
    Wait,
    Refuse,
    Ask(ConfirmText),
}

#[derive(Clone, Copy)]
enum Pending {
    Settle,
    Quit,
    Relaunch(TrayCounts),
}

#[derive(Default)]
pub(crate) struct Quit {
    #[cfg(feature = "mock")]
    snapshots: u64,
    pending: Option<Pending>,
    asked: u64,
    confirmed: Option<u64>,
}

impl Quit {
    fn decide(&mut self, request: Pending, message: Option<String>, edits: u64) -> QuitStep {
        self.pending = Some(request);
        self.asked = edits;
        let (title, message, action) = match request {
            Pending::Settle => return QuitStep::Wait,
            Pending::Quit => ("ui-quit-busy-title", message.filter(|_| self.confirmed != Some(edits)), "ui-quit"),
            Pending::Relaunch(_) => {
                if message.is_none() {
                    self.confirmed = Some(edits);
                }
                ("ui-update-relaunch-title", message, "ui-update-relaunch")
            }
        };
        let Some(message) = message else {
            self.pending = None;
            return QuitStep::Go;
        };
        let lang = i18n::current_tag();
        QuitStep::Ask(ConfirmText {
            title: Text::new(title).render(lang),
            message,
            action: Text::new(action).render(lang),
        })
    }
}

#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct Tray {
    pub(crate) quit: Mutex<Quit>,
    pub(crate) core: Arc<Core>,
    pub(crate) batches: Arc<crate::batch::Batches>,
    pub(crate) sessions: Arc<Sessions>,
    pub(crate) forwards: Arc<Forwards>,
    pub(crate) transfers: Arc<Transfers>,
    pub(crate) documents: Arc<Documents>,
    pub(crate) monitor: Arc<Monitor>,
    pub(crate) pins: Arc<crate::pins::Pins>,
    pub(crate) tunnels: Arc<crate::tunnels::Tunnels>,
}

impl Tray {
    pub fn icon(&self) -> TrayIcon {
        self.core.snapshot(
            || self.unlocked_icon(|| self.transfers.tray_attention() || self.sessions.tray_attention()),
            |icon| *icon = TrayIcon::Locked,
        )
    }

    fn unlocked_icon(&self, needs_attention: impl FnOnce() -> bool) -> TrayIcon {
        if self.monitor.has_alerts() || needs_attention() {
            TrayIcon::Attention
        } else {
            TrayIcon::Normal
        }
    }

    pub fn quit_pending(&self) -> bool {
        self.quit.lock().unwrap().pending.is_some()
    }

    #[cfg(feature = "mock")]
    pub fn mock_snapshot_count(&self) -> u64 {
        self.quit.lock().unwrap().snapshots
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Tray {
    pub fn state(&self) -> TraySnapshot {
        #[cfg(feature = "mock")]
        {
            self.quit.lock().unwrap().snapshots += 1;
        }
        self.core.snapshot(
            || {
                let lang = i18n::current();
                let sessions = self.sessions.tray_sessions(&lang);
                let forwards = self.forwards.tray_forwards();
                let transfers = self.transfers.snapshot(&lang);
                let icon = self.unlocked_icon(|| transfers.needs_attention() || sessions.iter().any(|row| row.attention));
                let counts = TrayCounts {
                    batches: self.batches.running(),
                    pinned: self.pins.count(),
                    ssh: sessions
                        .iter()
                        .filter(|row| !row.local && matches!(row.status, TrayDot::Connecting | TrayDot::Connected | TrayDot::Reconnecting))
                        .count() as u32,
                    local: sessions.iter().filter(|row| row.local).count() as u32,
                    forwards: forwards.iter().filter(|row| row.action == Some(TrayForwardAction::Stop)).count() as u32,
                    transfers: transfers.unfinished,
                    tunnels: self.tunnels.running().into(),
                };
                let quit_summary = lines(counts.quit_summary(&lang), self.unsaved(&lang));
                TraySnapshot {
                    icon,
                    sessions,
                    forwards,
                    counts,
                    transfers: transfers
                        .rows
                        .into_iter()
                        .filter(|row| row.state == TransferState::Running)
                        .map(|row| TrayTransfer {
                            id: row.id,
                            name: row.name,
                            direction: row.direction,
                            percent: row.percent,
                            speed: row.speed,
                        })
                        .collect(),
                    transfers_percent: transfers.percent.map(|percent| percent as u8),
                    transfers_summary: transfers.summary,
                    quit_pending: self.quit_pending(),
                    busy: quit_summary.is_some() || self.documents.any(),
                    quit_summary,
                }
            },
            |state| {
                state.icon = TrayIcon::Locked;
                state.sessions.clear();
                state.forwards.clear();
                state.transfers.clear();
                state.transfers_percent = None;
                state.transfers_summary.clear();
                let lang = i18n::current_tag();
                state.quit_summary = lines(state.counts.quit_summary(lang), self.unsaved(lang));
            },
        )
    }

    pub fn request_quit(&self, settling: bool) -> QuitStep {
        if settling {
            self.request(Pending::Settle)
        } else {
            self.request(Pending::Quit)
        }
    }

    pub fn request_relaunch(&self) -> QuitStep {
        self.request(Pending::Relaunch(self.state().counts))
    }

    pub fn after_settle(&self) -> QuitStep {
        let pending = self.quit.lock().unwrap().pending;
        let request = match pending {
            None => return QuitStep::Refuse,
            Some(Pending::Settle) => Pending::Quit,
            Some(request) => request,
        };
        let (edits, message) = self.message(request);
        self.change_quit(|quit| quit.decide(request, message, edits))
    }

    pub fn answer_quit(&self, yes: bool) {
        self.change_quit(|quit| {
            if matches!(quit.pending, Some(Pending::Quit | Pending::Relaunch(_))) {
                quit.pending = None;
                if yes {
                    quit.confirmed = Some(quit.asked);
                }
            }
        });
    }
}

impl Tray {
    pub fn abandon_quit(&self) {
        self.quit.lock().unwrap().confirmed = None;
    }

    fn unsaved(&self, lang: &str) -> Option<String> {
        let names = self.documents.unsaved();
        if names.is_empty() {
            return None;
        }
        let shown = self.core.while_unlocked(|| i18n::list(&names, lang));
        let names = shown.unwrap_or_else(|| names.len().to_string());
        Some(Text::new("tray-quit-unsaved").arg("names", Arg::Str(names)).render(lang))
    }

    fn message(&self, request: Pending) -> (u64, Option<String>) {
        let edits = self.documents.edits();
        let message = match request {
            Pending::Settle => None,
            Pending::Quit => self.state().quit_summary,
            Pending::Relaunch(counts) => {
                let lang = i18n::current_tag();
                lines(counts.relaunch_summary(lang), self.unsaved(lang))
            }
        };
        (edits, message)
    }

    fn request(&self, request: Pending) -> QuitStep {
        let (edits, message) = self.message(request);
        self.change_quit(|quit| {
            if quit.pending.is_some() {
                return QuitStep::Refuse;
            }
            quit.decide(request, message, edits)
        })
    }

    fn change_quit<T>(&self, change: impl FnOnce(&mut Quit) -> T) -> T {
        let mut quit = self.quit.lock().unwrap();
        let pending = quit.pending.is_some();
        let result = change(&mut quit);
        let changed = pending != quit.pending.is_some();
        drop(quit);
        if changed {
            self.core.notify(ModelId::Tray);
        }
        result
    }
}

impl TrayCounts {
    fn relaunch_summary(&self, lang: &str) -> Option<String> {
        if self.transfers == 0 && self.local == 0 && self.batches == 0 && self.tunnels == 0 {
            return None;
        }
        let mut message = Text::new("ui-update-relaunch-busy")
            .arg("transfers", Arg::Str(self.transfers.to_string()))
            .arg("local", Arg::Str(self.local.to_string()))
            .render(lang);
        if self.batches > 0 {
            message.push('\n');
            message.push_str(&Text::new("ui-update-batches").arg("n", Arg::Str(self.batches.to_string())).render(lang));
        }
        if self.tunnels > 0 {
            message.push('\n');
            message.push_str(&Text::new("tunnel-relaunch").render(lang));
        }
        Some(message)
    }

    fn quit_summary(&self, lang: &str) -> Option<String> {
        let summary = [
            (self.ssh, "tray-ssh-count"),
            (self.local, "tray-local-count"),
            (self.batches, "tray-batches-count"),
            (self.forwards, "tray-forwards-count"),
            (self.transfers, "tray-transfers-count"),
            (self.pinned, "tray-pinned-count"),
            (self.tunnels, "tray-tunnels-count"),
        ]
        .into_iter()
        .filter(|(count, _)| *count > 0)
        .map(|(count, key)| Text::new(key).arg("n", Arg::Num(count.into())).render(lang))
        .reduce(|left, right| {
            Text::new("tray-counts-list")
                .arg("left", Arg::Str(left))
                .arg("right", Arg::Str(right))
                .render(lang)
        })?;
        let message = if self.transfers == 0 {
            "tray-quit-message"
        } else {
            "tray-quit-message-transfers"
        };
        Some(Text::new(message).arg("summary", Arg::Str(summary)).render(lang))
    }
}

fn lines(first: Option<String>, second: Option<String>) -> Option<String> {
    first.into_iter().chain(second).reduce(|first, second| format!("{first}\n{second}"))
}

impl TransfersSnapshot {
    fn needs_attention(&self) -> bool {
        self.failed != 0 || !self.conflicts.is_empty() || !self.alerts.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::mock::method;
    use crate::backend::{Backend, BackendError};
    use crate::editor::EditorField;
    use crate::forwards::{ForwardFilter, ForwardScope, tests::input};
    use crate::monitor::{MonitorMetric, tests as monitor};
    use crate::sessions::tests::env;
    use crate::testing;
    use crate::transfers::{TransferAlert, tests as transfer};
    use rokan_core::ssh::{FileError, ManagerError, SessionEvent, SftpError};
    use rokan_term::session::TermEvent;
    use std::time::Duration;

    #[tokio::test]
    async fn unsaved_files_are_named_before_quitting() {
        let env = transfer::env().await;
        let tray = env.app.tray();
        let open = |row: &str| {
            let place = crate::files::FilesPlace {
                session: env.session.clone(),
                dir: transfer::HOME.into(),
                visit: env.visit(),
            };
            env.app.documents().open(place, row.into()).unwrap()
        };
        let documents = [open("b.txt"), open("big.bin")];
        env.app.sessions().close_session(env.session.clone());
        env.settle().await;
        assert!(tray.state().busy);
        assert_eq!(tray.request_quit(false), QuitStep::Go);

        documents.iter().for_each(|document| document.edited(1));
        let unsaved = "Unsaved files: b.txt, big.bin. Their changes will be lost when you quit.";
        assert_eq!(tray.state().quit_summary.as_deref(), Some(unsaved));
        assert!(matches!(tray.request_quit(false), QuitStep::Ask(text) if text.message == unsaved));
        tray.answer_quit(false);
        assert!(matches!(tray.request_relaunch(), QuitStep::Ask(text) if text.message == unsaved));
        tray.answer_quit(false);

        env.app.sessions().open_local();
        let running = tray.state().counts.quit_summary("en").unwrap();
        assert_eq!(tray.state().quit_summary, Some(format!("{running}\n{unsaved}")));
        env.app.set_password(None, "a".into()).await.unwrap();
        env.app.lock().await;
        let hidden = unsaved.replace("b.txt, big.bin", "2");
        assert_eq!(tray.state().quit_summary, Some(format!("{running}\n{hidden}")));

        documents.iter().for_each(|document| document.close());
        assert_eq!(tray.state().quit_summary, Some(running));
    }

    #[tokio::test]
    async fn new_edits_end_an_earlier_consent_and_a_save_settles_a_relaunch() {
        let env = transfer::env().await;
        let tray = env.app.tray();
        env.mock.remote(env.connection).put_content("/home/mock/b.txt", "b", transfer::TIME, 0o644);
        let place = crate::files::FilesPlace {
            session: env.session.clone(),
            dir: transfer::HOME.into(),
            visit: env.visit(),
        };
        let document = env.app.documents().open(place, "b.txt".into()).unwrap();
        env.app.sessions().close_session(env.session.clone());
        env.settle().await;
        assert_eq!(tray.request_relaunch(), QuitStep::Go);
        for change in 1..3 {
            document.edited(change);
            assert!(matches!(tray.request_quit(false), QuitStep::Ask(_)));
            tray.answer_quit(true);
            assert_eq!(tray.request_quit(false), QuitStep::Go);
        }

        document.edited(3);
        assert!(matches!(tray.request_quit(false), QuitStep::Ask(_)));
        document.edited(4);
        tray.answer_quit(true);
        assert!(matches!(tray.request_quit(false), QuitStep::Ask(_)));
        tray.answer_quit(false);
        assert!(matches!(tray.request_relaunch(), QuitStep::Ask(_)));
        assert!(document.save(4, "c".into(), false).await);
        assert_eq!(tray.after_settle(), QuitStep::Go);
        assert!(!tray.quit_pending());
        assert_eq!(tray.request_quit(false), QuitStep::Go);
    }

    #[tokio::test]
    async fn quit_rechecks_activity_and_owns_the_request_until_answered() {
        let env = env().await;
        let tray = env.app.tray();
        assert_eq!(tray.request_quit(false), QuitStep::Go);
        assert_eq!(tray.request_quit(true), QuitStep::Wait);
        assert!(tray.state().quit_pending);
        let local = env.sessions.open_local();
        assert_eq!(tray.request_quit(true), QuitStep::Refuse);
        assert_eq!(tray.request_relaunch(), QuitStep::Refuse);
        tray.answer_quit(true);
        assert_eq!(
            tray.after_settle(),
            QuitStep::Ask(ConfirmText {
                title: i18n::t("ui-quit-busy-title"),
                message: tray.state().quit_summary.unwrap(),
                action: i18n::t("ui-quit"),
            })
        );
        assert!(tray.state().quit_pending);
        assert_eq!(tray.request_quit(false), QuitStep::Refuse);
        assert_eq!(tray.request_relaunch(), QuitStep::Refuse);
        tray.answer_quit(false);
        assert!(!tray.state().quit_pending);
        assert_eq!(env.sessions.state().sessions[0].id, local);
        assert_eq!(tray.request_quit(true), QuitStep::Wait);
        env.sessions.close_session(local);
        assert_eq!(tray.after_settle(), QuitStep::Go);
        assert!(!tray.state().quit_pending);
        assert_eq!(tray.after_settle(), QuitStep::Refuse);

        env.sessions.open_local();
        assert!(matches!(tray.request_quit(false), QuitStep::Ask(_)));
        tray.answer_quit(true);
        assert_eq!(tray.request_quit(false), QuitStep::Go);
        assert_eq!(tray.request_quit(true), QuitStep::Wait);
        assert_eq!(tray.after_settle(), QuitStep::Go);
    }

    #[tokio::test]
    async fn abandoned_relaunch_requires_fresh_quit_consent() {
        let env = env().await;
        let tray = env.app.tray();
        assert_eq!(tray.request_relaunch(), QuitStep::Go);
        tray.abandon_quit();
        env.sessions.open_local();
        assert!(matches!(tray.request_quit(false), QuitStep::Ask(_)));
    }

    #[tokio::test]
    async fn locked_ssh_needs_quit_consent_but_not_relaunch_consent() {
        let env = env().await;
        env.app.set_password(None, "pw".into()).await.unwrap();
        env.connect(0);
        env.settle().await;
        env.app.lock().await;
        let tray = env.app.tray();
        let QuitStep::Ask(text) = tray.request_quit(false) else {
            panic!("expected a quit prompt")
        };
        assert_eq!(text.message, "Currently running: 1 connection. Quitting Rokan will end this activity.");
        tray.answer_quit(false);
        assert_eq!(tray.request_relaunch(), QuitStep::Go);
        assert_eq!(tray.request_quit(false), QuitStep::Go);
    }

    #[tokio::test]
    async fn relaunch_checks_again_at_presentation_and_only_approval_carries_over() {
        let env = env().await;
        let tray = env.app.tray();
        let local = env.sessions.open_local();
        assert!(matches!(tray.request_relaunch(), QuitStep::Ask(_)));
        assert_eq!(tray.request_relaunch(), QuitStep::Refuse);
        assert_eq!(tray.request_quit(false), QuitStep::Refuse);
        let expected = tray.state().counts.relaunch_summary("en").unwrap();
        env.sessions.close_session(local);
        let QuitStep::Ask(text) = tray.after_settle() else {
            panic!("lost the postponed confirmation")
        };
        assert_eq!(text.message, expected);
        assert!(tray.state().quit_pending);
        tray.answer_quit(false);

        env.sessions.open_local();
        for yes in [false, true] {
            assert!(matches!(tray.request_quit(false), QuitStep::Ask(_)));
            tray.answer_quit(false);
            assert_eq!(
                tray.request_relaunch(),
                QuitStep::Ask(ConfirmText {
                    title: i18n::t("ui-update-relaunch-title"),
                    message: tray.state().counts.relaunch_summary("en").unwrap(),
                    action: i18n::t("ui-update-relaunch"),
                })
            );
            tray.answer_quit(yes);
            assert!(!tray.state().quit_pending);
        }
        assert_eq!(tray.request_quit(false), QuitStep::Go);
    }

    #[tokio::test(start_paused = true)]
    async fn pinned_hosts_stay_busy_during_alerts_and_lock() {
        let shown = |tray: TraySnapshot| (tray.counts.pinned, tray.busy, tray.icon);
        let one = env().await;
        one.app.set_password(None, "pw".into()).await.unwrap();

        let id = one.ids[0];
        one.mock.set_filesystems(id, Some(vec![monitor::filesystem("/", 100, 99, 1)]));
        one.app.pins().pin(id.to_string()).await.unwrap();

        let tray = one.app.tray().state();
        for (lang, text) in [("en", "1 pinned host"), ("zh-Hans", "固定主机 1")] {
            assert!(tray.counts.quit_summary(lang).unwrap().contains(text));
        }
        assert_eq!(shown(tray), (1, true, TrayIcon::Normal));

        one.app.monitor().set_limit(MonitorMetric::Disk, 50).await.unwrap();
        for _ in 0..3 {
            tokio::time::advance(Duration::from_secs(1)).await;
            one.settle().await;
        }
        assert_eq!(one.app.tray().state().icon, TrayIcon::Attention);
        one.app.lock().await;
        assert_eq!(shown(one.app.tray().state()), (1, true, TrayIcon::Locked));

        let two = env().await;
        two.mock.arm_pin_interaction();
        two.app.pins().pin(two.ids[0].to_string()).await.unwrap();
        two.mock.arm_pin_host_key(crate::sessions::HostKeyKind::Unknown);
        two.app.pins().pin(two.ids[1].to_string()).await.unwrap();
        assert_eq!(shown(two.app.tray().state()), (2, true, TrayIcon::Normal));
    }

    #[tokio::test(start_paused = true)]
    async fn icon_states_normal_attention_locked() {
        fn check(tray: &Tray) -> TraySnapshot {
            let snapshot = tray.state();
            assert_eq!(tray.icon(), snapshot.icon);
            snapshot
        }
        let env = env().await;
        let tray = env.app.tray();
        let id = env.connect(0);
        env.settle().await;
        assert_eq!(check(&tray).icon, TrayIcon::Normal);
        env.sessions.set_watched(false);
        env.post(&id, 1, TermEvent::Bell);
        env.settle().await;
        assert_eq!(check(&tray).icon, TrayIcon::Attention);
        assert!(check(&tray).sessions[0].attention);
        env.sessions.set_watched(true);
        env.mock.emit_session(
            0,
            SessionEvent::Reconnecting {
                attempt: 1,
                delay: Duration::ZERO,
            },
        );
        env.settle().await;
        let snapshot = check(&tray);
        assert_eq!(
            (snapshot.icon, snapshot.sessions[0].status, snapshot.counts.ssh),
            (TrayIcon::Normal, TrayDot::Reconnecting, 1)
        );
        env.mock.emit_session(0, SessionEvent::ReconnectFailed(ManagerError::Locked));
        env.settle().await;
        let snapshot = check(&tray);
        assert_eq!((snapshot.icon, snapshot.sessions[0].status), (TrayIcon::Attention, TrayDot::Failed));
        assert!(snapshot.sessions[0].attention);
        assert!(!snapshot.busy);
        env.app.set_password(None, "pw".into()).await.unwrap();
        env.app.lock().await;
        assert_eq!(check(&tray).icon, TrayIcon::Locked);

        let monitored = monitor::env().await;
        monitor::kept_disk_alert(&monitored).await;
        assert_eq!(check(&monitored.app.tray()).icon, TrayIcon::Attention);

        let files = transfer::env().await;
        let id = files.download_to("b.txt", "/l/b.txt").await.unwrap();
        transfer::finish(&transfer::links(&files)[0], Err(FileError::Exists));
        files.settle().await;
        let snapshot = check(&files.app.tray());
        assert_eq!(snapshot.icon, TrayIcon::Attention);
        assert!(!snapshot.sessions[0].attention);
        assert!(!files.transfers.state().conflicts.is_empty());
        files.transfers.remove(id);
        files.download_to("b.txt", "/l/new.txt").await.unwrap();
        transfer::finish(&transfer::links(&files)[1], Err(FileError::Remote(SftpError::PermissionDenied)));
        files.settle().await;
        assert_eq!(check(&files.app.tray()).icon, TrayIcon::Attention);
        let mut transfers = files.transfers.state();
        transfers.failed = 0;
        assert!(!transfers.needs_attention());
        transfers.alerts.push(TransferAlert {
            id: "edit-failed-1".into(),
            serial: 1,
            title: "host".into(),
            body: "file".into(),
        });
        assert!(transfers.needs_attention());
    }

    #[tokio::test]
    async fn busy_counts_ssh_local_forwards_and_transfers() {
        let env = env().await;
        let tray = env.app.tray();
        let check = |counts: TrayCounts| {
            let state = tray.state();
            assert_eq!(state.counts, counts);
            assert_eq!(state.busy, counts != TrayCounts::default());
            assert_eq!(state.quit_summary.is_some(), state.busy);
        };
        let id = env.connect(0);
        check(TrayCounts { ssh: 1, ..Default::default() });
        env.settle().await;
        env.sessions.close_session(id);
        let local = env.sessions.open_local();
        env.settle().await;
        check(TrayCounts {
            local: 1,
            ..Default::default()
        });
        assert!(tray.state().sessions[0].local);
        env.post(&local, 1, TermEvent::ChildExit(Some(0)));
        env.settle().await;
        assert!(tray.state().sessions.is_empty());
        let forwards = env.app.forwards();
        let id = forwards.save(None, input(&env.ids[0].to_string(), 8080)).await.unwrap();
        check(TrayCounts::default());
        assert_eq!(tray.state().forwards[0].action, Some(TrayForwardAction::Start));
        let gate = env.mock.gate(method::START_FORWARD, 1);
        let start = tokio::spawn(async move { forwards.start(id).await });
        tokio::time::timeout(Duration::from_secs(5), gate.entered()).await.unwrap();
        let active = TrayCounts {
            forwards: 1,
            ..Default::default()
        };
        check(active);
        assert_eq!(tray.state().forwards[0].state, ForwardState::Starting);
        gate.release();
        start.await.unwrap().unwrap();
        check(active);
        env.mock.forward_links()[0].emit(SessionEvent::Reconnecting {
            attempt: 1,
            delay: Duration::ZERO,
        });
        check(active);
        assert_eq!(tray.state().forwards[0].state, ForwardState::Reconnecting);

        let files = transfer::env().await;
        files.download_to("b.txt", "/l/b.txt").await.unwrap();
        files.app.sessions().close_session(files.app.sessions().state().sessions[0].id.clone());
        files.settle().await;
        let state = files.app.tray().state();
        let transfers = files.transfers.state();
        assert_eq!(
            state.counts,
            TrayCounts {
                transfers: 1,
                ..Default::default()
            }
        );
        assert!(state.busy);
        let QuitStep::Ask(text) = files.app.tray().request_relaunch() else {
            panic!("expected a transfer warning")
        };
        assert_eq!(Some(text.message), state.counts.relaunch_summary("en"));
        assert_eq!(state.transfers_percent.map(u32::from), transfers.percent);
        assert_eq!(state.transfers_summary, transfers.summary);
    }

    #[tokio::test]
    async fn forwards_use_all_rows_and_failed_offers_start() {
        let env = env().await;
        let forwards = env.app.forwards();
        let failed = forwards.save(None, input(&env.ids[0].to_string(), 8080)).await.unwrap();
        env.mock.fail_next(method::START_FORWARD, BackendError::Manager(ManagerError::Locked));
        assert!(forwards.start(failed.clone()).await.is_err());
        let running = forwards.save(None, input(&env.ids[0].to_string(), 8081)).await.unwrap();
        forwards.start(running.clone()).await.unwrap();
        forwards.set_filter(ForwardFilter {
            scope: ForwardScope::Stopped,
            ..Default::default()
        });
        assert!(forwards.state().rows.is_empty());
        let snapshot = env.app.tray().state();
        assert_eq!(snapshot.counts.forwards, 1);
        assert_eq!(snapshot.forwards.len(), 2);
        for (id, state, action) in [
            (failed, ForwardState::Failed, TrayForwardAction::Start),
            (running, ForwardState::Running, TrayForwardAction::Stop),
        ] {
            let row = snapshot.forwards.iter().find(|row| row.id == id).unwrap();
            assert_eq!((row.state, row.action), (state, Some(action)));
            assert!(!format!("{row:?}").contains("fwd-"));
        }
    }

    #[test]
    fn relaunch_only_warns_about_interrupted_work() {
        let idle = TrayCounts::default();
        assert_eq!(idle.relaunch_summary("en"), None);
        assert_eq!(TrayCounts { ssh: 1, ..idle }.relaunch_summary("en"), None);
        assert_eq!(
            TrayCounts {
                pinned: 1,
                forwards: 1,
                ..idle
            }
            .relaunch_summary("en"),
            None
        );
        for (transfers, local, batches) in [(0, 1, 0), (2, 0, 0), (0, 0, 1), (2, 1, 1)] {
            let counts = TrayCounts {
                transfers,
                local,
                batches,
                ..idle
            };
            let mut en =
                format!("Transfers in progress: {transfers}. Local terminals: {local}. Relaunching interrupts the transfers and closes the local terminals.");
            let mut zh = format!("进行中的传输 {transfers} · 本机终端 {local}。重新启动将中断传输并关闭本机终端。");
            if batches == 1 {
                en.push_str("\nRunning batch jobs: 1. Remote commands may keep running.");
                zh.push_str("\n执行中的批量任务 1。命令可能仍在远程主机上运行。");
            }
            assert_eq!(counts.relaunch_summary("en"), Some(en));
            assert_eq!(counts.relaunch_summary("zh-Hans"), Some(zh));
        }
    }

    #[test]
    fn quit_summary_is_a_full_question_in_both_languages() {
        let mut counts = TrayCounts {
            ssh: 2,
            local: 1,
            ..Default::default()
        };
        for (lang, message) in [
            (
                "en",
                "Currently running: 2 connections, 1 local terminal. Quitting Rokan will end this activity.",
            ),
            ("zh-Hans", "连接 2、本机终端 1 正在运行，退出 Rokan 会将其结束。"),
        ] {
            assert_eq!(counts.quit_summary(lang).as_deref(), Some(message));
            assert_eq!(TrayCounts::default().quit_summary(lang), None);
        }
        counts.transfers = 1;
        for (lang, message) in [
            (
                "en",
                "Currently running: 2 connections, 1 local terminal, 1 transfer. Quitting Rokan will end this activity. Unfinished transfers will be canceled.",
            ),
            ("zh-Hans", "连接 2、本机终端 1、传输 1 正在运行，退出 Rokan 会将其结束。未完成的传输会被取消。"),
        ] {
            assert_eq!(counts.quit_summary(lang).as_deref(), Some(message));
        }
        counts.forwards = 1;
        assert!(counts.quit_summary("en").unwrap().contains("1 port forward, 1 transfer"));
    }

    fn assert_redacted(state: TraySnapshot, counts: TrayCounts) {
        assert_eq!(state.icon, TrayIcon::Locked);
        assert_eq!(state.counts, counts);
        assert!(state.sessions.is_empty() && state.forwards.is_empty());
        assert!(state.transfers.is_empty());
        assert_eq!(state.transfers_percent, None);
        assert!(state.transfers_summary.is_empty());
        assert_eq!(state.quit_summary, counts.quit_summary("en"));
        assert_eq!(state.busy, counts != TrayCounts::default());
    }

    #[tokio::test]
    async fn lock_redacts_both_new_and_in_flight_transfer_snapshots() {
        let env = transfer::env().await;
        let connection = env.mock.connections().await.unwrap()[0].id;
        env.app.forwards().save(None, input(&connection.to_string(), 8080)).await.unwrap();
        env.download_to("b.txt", "/l/b.txt").await.unwrap();
        let tray = env.app.tray();
        let open = tray.state();
        assert!(!open.transfers_summary.is_empty());
        assert!(open.transfers_percent.is_some());
        assert!(!format!("{open:?} {:?}", open.sessions).contains("db-1"));
        env.app.set_password(None, "pw".into()).await.unwrap();

        let (reading, started) = tokio::sync::oneshot::channel();
        let (release, resume) = std::sync::mpsc::channel();
        let captured = tray.clone();
        let reader = tokio::task::spawn_blocking(move || {
            testing::AFTER_SNAPSHOT_READ.set(Some(Box::new(move || {
                reading.send(()).unwrap();
                resume.recv_timeout(Duration::from_secs(10)).unwrap();
            })));
            captured.state()
        });
        tokio::time::timeout(Duration::from_secs(5), started).await.unwrap().unwrap();

        env.app.lock().await;
        assert_redacted(tray.state(), open.counts);
        env.app.unlock("pw".into()).await;
        release.send(()).unwrap();
        assert_redacted(reader.await.unwrap(), open.counts);
    }

    #[tokio::test(start_paused = true)]
    async fn tray_tracks_title_rename_and_shared_input_until_lock() {
        let env = env().await;
        env.app.set_password(None, "pw".into()).await.unwrap();
        let id = env.connect(0);
        env.settle().await;

        env.post(&id, 1, TermEvent::Title("remote title".into()));
        env.settle().await;
        assert_eq!(env.app.tray().state().sessions[0].name, "db-1");
        assert_eq!(env.app.tray().state().sessions[0].title.as_deref(), Some("remote title"));
        let editor = env.app.editor();
        editor.open(Some(env.ids[0].to_string()), None).await.unwrap();
        editor.set_text(EditorField::Name, "renamed".into());
        editor.save(None).await.unwrap();
        assert_eq!(env.app.tray().state().sessions[0].name, "renamed");
        let target = env.sessions.state().sessions[0].sync_target();
        assert!(env.sessions.set_sync_targets([(id, target)].into()));
        let sharing = env.sessions.state();
        assert!(sharing.sync_input);

        env.app.lock().await;
        assert_eq!(env.app.tray().state().icon, TrayIcon::Locked);
        let sharing = env.sessions.state();
        assert!(!sharing.sync_input);
    }
}
