//! Non-interactive reconnect rounds for terminals, forwards, transfers and pins.
//!
//! Subscribe before Disconnected and discard stale requests before ReconnectFailed
//! so a retry from either callback survives. Manual retry restarts at zero without
//! delay. Locked opens spend no attempts. Count a failed channel switch even when
//! the open succeeded. A pin's silent initial open leaves attempt zero available
//! and its delay index saturates to allow continued retries.

use std::sync::Arc;
use std::time::Duration;

use rokan_ssh::channel::ChannelError;
use rokan_ssh::transport::Disconnect;
use tokio::sync::watch;

use super::terminal::SessionEvent;
use super::{ConnectionManager, ManagerError, Mode, ReconnectPolicy};
use crate::connections::ConnectionError;

pub(super) trait Link: Send + Sync + 'static {
    type Live: Send;
    const LAST_DELAY_INDEX: u32 = u32::MAX;

    fn policy(&self) -> ReconnectPolicy {
        self.manager().settings.reconnect
    }

    fn gives_up(&self, error: &ManagerError) -> bool {
        matches!(
            error,
            ManagerError::Profile(ConnectionError::Incomplete { .. }) | ManagerError::HostKeyUnexpected { .. }
        )
    }

    fn connection(&self) -> uuid::Uuid;
    fn manager(&self) -> &Arc<ConnectionManager>;
    fn control(&self) -> &watch::Sender<()>;
    fn emit(&self, event: SessionEvent);
    fn open(self: &Arc<Self>, mode: Mode) -> impl Future<Output = Result<Self::Live, ManagerError>> + Send;
}

pub(super) struct Round {
    control: watch::Receiver<()>,
    locked: watch::Receiver<bool>,
    attempt: u32,
    immediate: bool,
    first: bool,
    last: Option<ManagerError>,
}

pub(super) async fn lost(mut closed: watch::Receiver<Option<Disconnect>>) -> Disconnect {
    let reason = match closed.wait_for(Option::is_some).await {
        Ok(reason) => reason.clone(),
        Err(_) => None,
    };
    reason.unwrap_or(Disconnect::Io("connection lost".to_owned()))
}

impl Round {
    pub(super) fn start(link: &impl Link, reason: Disconnect) -> Round {
        let round = Self {
            first: false,
            ..Self::first(link)
        };
        link.emit(SessionEvent::Disconnected(reason));
        round
    }

    pub(super) fn first(link: &impl Link) -> Round {
        Round {
            control: link.control().subscribe(),
            locked: link.manager().lock_changes(),
            attempt: 0,
            immediate: false,
            first: true,
            last: None,
        }
    }

    pub(super) async fn next<L: Link>(&mut self, link: &Arc<L>) -> L::Live {
        let policy = link.policy();
        loop {
            let _ = self.locked.wait_for(|locked| !locked).await;
            if self.control.has_changed().unwrap_or(false) {
                self.control.mark_unchanged();
                self.restart();
            }
            if !self.first {
                let delay = if self.immediate {
                    Some(Duration::ZERO)
                } else {
                    policy.delay(self.attempt.min(L::LAST_DELAY_INDEX))
                };
                let Some(delay) = delay else {
                    let error = self.last.take().unwrap_or(ManagerError::Channel(ChannelError::TransportLost));
                    self.give_up(&**link, error).await;
                    continue;
                };
                log::warn!(target: "ssh.connect", "reconnect scheduled conn={} attempt={} delay_ms={}", link.connection(), self.attempt, delay.as_millis());
                link.emit(SessionEvent::Reconnecting { attempt: self.attempt, delay });
                tokio::select! {
                    () = tokio::time::sleep(delay) => {}
                    _ = self.control.changed() => {
                        self.restart();
                        continue;
                    }
                }
            }
            self.immediate = false;
            match link.open(Mode::NonInteractive).await {
                Ok(live) => {
                    if !self.first {
                        log::info!(target: "ssh.connect", "reconnected conn={} attempt={}", link.connection(), self.attempt);
                    }
                    return live;
                }
                Err(ManagerError::Locked) => {}
                Err(error) if link.gives_up(&error) => {
                    self.first = false;
                    self.give_up(&**link, error).await;
                }
                Err(_) if self.first => self.first = false,
                Err(error) => self.failed(error),
            }
        }
    }

    pub(super) fn failed(&mut self, error: ManagerError) {
        self.last = Some(error);
        self.attempt = self.attempt.saturating_add(1);
    }

    async fn give_up(&mut self, link: &impl Link, error: ManagerError) {
        self.control.mark_unchanged();
        log::error!(target: "ssh.connect", "reconnect stopped conn={} attempt={}", link.connection(), self.attempt);
        link.emit(SessionEvent::ReconnectFailed(error));
        let _ = self.control.changed().await;
        self.restart();
    }

    fn restart(&mut self) {
        (self.attempt, self.immediate) = (0, true);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex, mpsc};
    use std::time::Duration;

    use rokan_import::Incomplete;
    use rokan_ssh_testkit::ServerConfig;
    use rokan_term::palette::Palette;
    use rokan_term::session::{TermEvent, Terminal, outbound_channel};
    use tokio::sync::watch;
    use uuid::Uuid;

    use crate::connections::ConnectionError;
    use crate::ssh::terminal::SessionEvent;
    use crate::ssh::terminal::tests::{SIZE, Slot, rest, screen, terminal};
    use crate::ssh::{ManagerError, ReconnectPolicy};
    use crate::testing::{Fixture, WAIT, draft_of, fast, fixture};

    #[test]
    fn policy_delays() {
        let policy = ReconnectPolicy::default();
        let delays: Vec<_> = (0..=8).map(|a| policy.delay(a).map(|d| d.as_secs())).collect();
        assert_eq!(delays, [Some(1), Some(2), Some(4), Some(8), Some(16), Some(30), Some(30), Some(30), None]);
        let fine = ReconnectPolicy {
            initial: Duration::from_nanos(1),
            max: Duration::from_secs(10),
            attempts: 40,
        };
        assert_eq!(fine.delay(33), Some(Duration::from_nanos(1 << 33)));
        assert_eq!(fine.delay(34), Some(Duration::from_secs(10)));
        assert_eq!(fine.delay(39), Some(Duration::from_secs(10)));
        let long = ReconnectPolicy { attempts: u32::MAX, ..fine };
        assert_eq!(long.delay(u32::MAX - 1), Some(long.max));
        assert_eq!(long.delay(u32::MAX), None);
        let zero = ReconnectPolicy {
            initial: Duration::ZERO,
            ..long
        };
        assert_eq!(zero.delay(u32::MAX - 1), Some(Duration::ZERO));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn cut_reconnects_without_replay() {
        let env = fixture(ServerConfig::default(), true, fast()).await;
        let mut session = env.open().await;
        assert!(session.terminal.text("before\r"));
        env.input(0, |input| input == b"before\r").await;
        env.relay().cut();
        session.bound().await;
        assert!(matches!(session.event().await, SessionEvent::Disconnected(_)));
        assert!(session.terminal.text("lost\r"));
        env.relay().restore();
        session.until(|event| matches!(event, SessionEvent::Reconnected)).await;
        assert!(session.terminal.text("after\r"));
        assert_eq!(env.input(1, |input| input.len() >= 6).await, b"after\r");
        session.screen("after").await;
        assert_eq!(env.server.inputs()[0], b"before\r");
        session.ssh.close();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn paste_cut_midway() {
        let (gate, data_gate) = watch::channel(false);
        let config = ServerConfig {
            data_gate: Some(data_gate),
            ..ServerConfig::default()
        };
        let env = fixture(config, true, fast()).await;
        let mut session = env.open().await;
        let paste = "x".repeat(8 * 1024 * 1024);
        assert!(session.terminal.paste(&paste));
        env.input(0, |input| !input.is_empty()).await;
        env.relay().cut();
        session.bound().await;
        assert!(matches!(session.event().await, SessionEvent::Disconnected(_)));
        gate.send_replace(true);
        env.relay().restore();
        session.until(|event| matches!(event, SessionEvent::Reconnected)).await;
        assert!(session.terminal.text("ok\r"));
        assert_eq!(env.input(1, |input| input.len() >= 3).await, b"ok\r");
        assert!(env.server.inputs()[0].len() < paste.len());
        session.ssh.close();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn locked_pauses_reconnect() {
        let env = fixture(ServerConfig::default(), false, fast()).await;
        let manager = env.manager.clone();
        let (terminal, outbound) = terminal();
        let mut session = env
            .open_with(terminal, outbound, move |event| {
                if matches!(event, SessionEvent::Disconnected(_)) {
                    manager.set_locked(true);
                }
            })
            .await;
        env.server.disconnect_all("bye").await;
        session.bound().await;
        assert!(matches!(session.event().await, SessionEvent::Disconnected(_)));
        session.quiet(Duration::from_secs(2)).await;
        assert_eq!(env.server.session_opens(), 1);
        env.manager.set_locked(false);
        assert!(matches!(session.event().await, SessionEvent::Reconnecting { attempt: 0, .. }));
        session.bound().await;
        assert!(matches!(session.event().await, SessionEvent::Reconnected));
        session.ssh.close();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn gives_up_after_attempts() {
        let policy = ReconnectPolicy {
            initial: Duration::from_millis(10),
            max: Duration::from_millis(40),
            attempts: 3,
        };
        let env = fixture(ServerConfig::default(), true, policy).await;
        let mut session = env.open().await;
        env.relay().cut();
        let events = session.until(|event| matches!(event, SessionEvent::ReconnectFailed(_))).await;
        let attempts: Vec<_> = events
            .iter()
            .filter_map(|event| match event {
                SessionEvent::Reconnecting { attempt, delay } => Some((*attempt, delay.as_millis())),
                _ => None,
            })
            .collect();
        assert_eq!(attempts, [(0, 10), (1, 20), (2, 40)]);
        assert!(matches!(events[..2], [SessionEvent::Bound(_), SessionEvent::Disconnected(_)]), "{events:?}");
        session.ssh.reconnect_now();
        assert!(matches!(session.event().await, SessionEvent::Reconnecting { attempt: 0, .. }));
        session.until(|event| matches!(event, SessionEvent::ReconnectFailed(_))).await;
        session.ssh.close();
    }

    fn mark_incomplete(env: &Fixture) {
        let vault = env.manager.vault.lock().unwrap();
        let mut draft = draft_of(&vault.get_connection(env.id).unwrap().unwrap());
        draft.incomplete = vec![Incomplete::MissingUser];
        vault.update_connection(env.id, draft).unwrap();
    }

    fn assert_incomplete_failure(event: &SessionEvent, id: Uuid) {
        assert!(
            matches!(event, SessionEvent::ReconnectFailed(ManagerError::Profile(ConnectionError::Incomplete { connection })) if *connection == id),
            "{event:?}"
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn incomplete_profile_stops_automatic_and_manual_reconnects() {
        for manual in [false, true] {
            let policy = fast();
            let env = fixture(ServerConfig::default(), true, policy).await;
            let mut session = env.open().await;
            mark_incomplete(&env);
            if manual {
                let (held, release) = (mpsc::channel(), mpsc::channel::<()>());
                let vault = env.manager.vault.clone();
                let holder = std::thread::spawn(move || {
                    let _guard = vault.lock().unwrap();
                    held.0.send(()).unwrap();
                    release.1.recv().unwrap();
                });
                held.1.recv().unwrap();
                env.relay().cut();
                session.bound().await;
                assert!(matches!(session.event().await, SessionEvent::Disconnected(_)));
                assert!(matches!(session.event().await, SessionEvent::Reconnecting { attempt: 0, .. }));
                std::thread::sleep(policy.initial * 6);
                session.ssh.reconnect_now();
                release.0.send(()).unwrap();
                holder.join().unwrap();
                assert_incomplete_failure(&session.event().await, env.id);
                session.quiet(policy.initial * 3).await;
                session.ssh.reconnect_now();
                assert!(matches!(session.event().await, SessionEvent::Reconnecting { attempt: 0, .. }));
                assert_incomplete_failure(&session.event().await, env.id);
            } else {
                env.relay().cut();
                let events = session.until(|event| matches!(event, SessionEvent::ReconnectFailed(_))).await;
                let attempts = events.iter().filter(|event| matches!(event, SessionEvent::Reconnecting { .. })).count();
                assert_eq!(attempts, 1, "{events:?}");
                assert_incomplete_failure(events.last().unwrap(), env.id);
                session.quiet(policy.initial * 3).await;
                assert_eq!(env.server.session_opens(), 1);
            }
            session.ssh.close();
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn stop_during_backoff_preserves_manual_reconnect() {
        let policy = ReconnectPolicy {
            initial: Duration::from_millis(300),
            ..ReconnectPolicy::default()
        };
        let env = fixture(ServerConfig::default(), true, policy).await;
        let mut session = env.open().await;
        env.relay().cut();
        session.until(|event| matches!(event, SessionEvent::Reconnecting { .. })).await;
        session.ssh.stop_reconnecting();
        env.relay().restore();
        session.quiet(policy.initial * 2).await;
        assert_eq!(env.server.session_opens(), 1);
        session.ssh.reconnect_now();
        session.until(|event| matches!(event, SessionEvent::Reconnected)).await;
        session.ssh.close();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn close_during_backoff() {
        let policy = ReconnectPolicy {
            initial: Duration::from_secs(10),
            ..ReconnectPolicy::default()
        };
        let env = fixture(ServerConfig::default(), true, policy).await;
        let mut session = env.open().await;
        env.relay().cut();
        session.bound().await;
        assert!(matches!(session.event().await, SessionEvent::Disconnected(_)));
        assert!(matches!(session.event().await, SessionEvent::Reconnecting { attempt: 0, .. }));
        env.relay().restore();
        session.ssh.close();
        assert!(!session.terminal.text("x"));
        drop(session.ssh);
        let ended = tokio::time::timeout(WAIT, session.events.recv()).await.expect("task kept running");
        assert!(ended.is_none(), "{ended:?}");
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(env.server.session_opens(), 1);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn reconnect_handshake_drops_early_input_and_honors_close() {
        for close in [false, true] {
            let (gate, request_gate) = watch::channel(true);
            let config = ServerConfig {
                request_gate: Some(request_gate),

                ..if close {
                    ServerConfig {
                        shell: "echo banner".to_owned(),
                        ..ServerConfig::default()
                    }
                } else {
                    ServerConfig::default()
                }
            };
            let env = fixture(config, true, fast()).await;
            let mut session = env.open().await;
            if close {
                session.screen("banner").await;
            }
            env.relay().cut();
            session.bound().await;
            assert!(matches!(session.event().await, SessionEvent::Disconnected(_)));
            gate.send_replace(false);
            env.relay().restore();
            env.shells(2).await;
            if close {
                session.ssh.close();
                while session.events.try_recv().is_ok() {}
                gate.send_replace(true);
                let deadline = tokio::time::Instant::now() + WAIT;
                while env.server.client_closes().is_empty() {
                    assert!(tokio::time::Instant::now() < deadline, "late channel never closed");
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
                drop(session.ssh);
                assert!(rest(&mut session.events).await.is_empty());
                assert_eq!(screen(&session.terminal).matches("banner").count(), 1);
            } else {
                assert!(session.terminal.text("racing\r"));
                tokio::time::sleep(Duration::from_millis(50)).await;
                gate.send_replace(true);
                session.until(|event| matches!(event, SessionEvent::Reconnected)).await;
                assert!(session.terminal.text("ok\r"));
                assert_eq!(env.input(1, |input| input.len() >= 3).await, b"ok\r");
                session.ssh.close();
            }
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn lock_and_unlock_during_backoff() {
        let policy = ReconnectPolicy {
            initial: Duration::from_millis(300),
            ..ReconnectPolicy::default()
        };
        let env = fixture(ServerConfig::default(), false, policy).await;
        let mut session = env.open().await;
        env.server.disconnect_all("bye").await;
        session.bound().await;
        assert!(matches!(session.event().await, SessionEvent::Disconnected(_)));
        assert!(matches!(session.event().await, SessionEvent::Reconnecting { attempt: 0, .. }));
        env.manager.set_locked(true);
        session.quiet(Duration::from_millis(600)).await;
        env.manager.set_locked(false);
        let resumed = tokio::time::timeout(Duration::from_secs(2), session.event()).await.unwrap();
        assert!(matches!(resumed, SessionEvent::Reconnecting { attempt: 0, .. }), "{resumed:?}");
        session.bound().await;
        let done = tokio::time::timeout(Duration::from_secs(2), session.event()).await.unwrap();
        assert!(matches!(done, SessionEvent::Reconnected), "{done:?}");
        assert_eq!(env.server.session_opens(), 2);
        session.ssh.close();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn reconnect_now_inside_disconnected_callback() {
        let policy = ReconnectPolicy {
            initial: Duration::from_secs(10),
            ..ReconnectPolicy::default()
        };
        let env = fixture(ServerConfig::default(), false, policy).await;
        let (slot, _terminal, mut events) = env
            .open_slot(|event, slot| {
                if matches!(event, SessionEvent::Disconnected(_)) {
                    slot.lock().unwrap().as_ref().unwrap().reconnect_now();
                }
            })
            .await;
        env.server.disconnect_all("bye").await;
        let mut next = async || tokio::time::timeout(WAIT, events.recv()).await.unwrap().unwrap();
        assert!(matches!(next().await, SessionEvent::Bound(_)));
        assert!(matches!(next().await, SessionEvent::Disconnected(_)));
        let retry = next().await;
        assert!(
            matches!(
                retry,
                SessionEvent::Reconnecting {
                    attempt: 0,
                    delay: Duration::ZERO
                }
            ),
            "{retry:?}"
        );
        assert!(matches!(next().await, SessionEvent::Bound(_)));
        let done = next().await;
        assert!(matches!(done, SessionEvent::Reconnected), "{done:?}");
        drop(slot.lock().unwrap().take());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn old_channel_reply_never_reaches_new_shell() {
        let config = ServerConfig {
            shell: "query".to_owned(),
            ..ServerConfig::default()
        };
        let env = fixture(config, true, fast()).await;
        let (held, held_rx) = mpsc::channel();
        let (release, release_rx) = mpsc::channel::<()>();
        let (fed, fed_rx) = mpsc::channel();
        let gates = Mutex::new((held, release_rx, fed));
        let first = AtomicBool::new(true);
        *env.manager.feed_hook.lock().unwrap() = Some(Arc::new(move |generation, feed: &dyn Fn()| {
            if generation != 1 {
                return;
            }
            if !first.swap(false, Ordering::SeqCst) {
                return feed();
            }
            let gates = gates.lock().unwrap();
            gates.0.send(()).unwrap();
            gates.1.recv().unwrap();
            feed();
            gates.2.send(()).unwrap();
        }));
        let mut session = env.open().await;
        held_rx.recv_timeout(WAIT).unwrap();
        env.relay().cut();
        session.bound().await;
        assert!(matches!(session.event().await, SessionEvent::Disconnected(_)));
        env.relay().restore();
        session.until(|event| matches!(event, SessionEvent::Reconnected)).await;
        release.send(()).unwrap();
        fed_rx.recv_timeout(WAIT).unwrap();
        assert!(session.terminal.text("x"));
        assert_eq!(env.input(1, |input| !input.is_empty()).await, b"x");
        session.ssh.close();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn close_from_a_feed_callback_during_switch_returns() {
        let config = ServerConfig {
            shell: "echo \x07".to_owned(),
            ..ServerConfig::default()
        };
        let env = fixture(config, true, fast()).await;
        let (held, held_rx) = mpsc::channel();
        let (release, release_rx) = mpsc::channel::<()>();
        let (locking, locking_rx) = mpsc::channel();
        let old = Mutex::new((held, release_rx, locking));
        let first = AtomicBool::new(true);
        *env.manager.feed_hook.lock().unwrap() = Some(Arc::new(move |generation, feed: &dyn Fn()| {
            if generation == 1 && first.swap(false, Ordering::SeqCst) {
                let old = old.lock().unwrap();
                old.0.send(()).unwrap();
                old.1.recv().unwrap();
                old.2.send(()).unwrap();
            }
            feed();
        }));
        let slot = Slot::default();
        let (rang, rang_rx) = mpsc::channel();
        let (closed, closed_rx) = mpsc::channel();
        let bell = Mutex::new((rang, locking_rx, closed));
        let hooked = slot.clone();
        let (tx, outbound) = outbound_channel(1024);
        let callback = Box::new(move |event| {
            if event != TermEvent::Bell {
                return;
            }
            let bell = bell.lock().unwrap();
            bell.0.send(()).unwrap();
            bell.1.recv().unwrap();
            std::thread::sleep(Duration::from_millis(50));
            hooked.lock().unwrap().as_ref().unwrap().close();
            bell.2.send(()).unwrap();
        });
        let terminal = Terminal::new(SIZE, Palette::default(), 100, tx, callback);
        let (events_tx, mut events) = tokio::sync::mpsc::unbounded_channel();
        let sink = Box::new(move |event| {
            let _ = events_tx.send(event);
        });
        let ssh = env
            .manager
            .open_terminal(env.id, Uuid::from_u128(7), terminal.clone(), outbound, sink)
            .await
            .unwrap();
        *slot.lock().unwrap() = Some(ssh);
        held_rx.recv_timeout(WAIT).unwrap();
        let bound = tokio::time::timeout(WAIT, events.recv()).await.unwrap();
        assert!(matches!(bound, Some(SessionEvent::Bound(_))), "{bound:?}");
        env.relay().cut();
        let next = tokio::time::timeout(WAIT, events.recv()).await.unwrap();
        assert!(matches!(next, Some(SessionEvent::Disconnected(_))), "{next:?}");
        env.relay().restore();
        loop {
            match tokio::time::timeout(WAIT, events.recv()).await.unwrap() {
                Some(SessionEvent::Reconnected) => break,
                Some(SessionEvent::Reconnecting { .. } | SessionEvent::Bound(_)) => {}
                other => panic!("unexpected {other:?}"),
            }
        }
        rang_rx.recv_timeout(WAIT).unwrap();
        release.send(()).unwrap();
        closed_rx.recv_timeout(WAIT).expect("close from the feed callback deadlocked");
        drop(slot.lock().unwrap().take());
        assert!(rest(&mut events).await.is_empty());
    }
}
