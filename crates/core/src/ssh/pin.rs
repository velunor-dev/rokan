//! A pin keeps a trusted, pooled transport alive with a Hold and opens no session channels.
//! Each successful attachment announces its Line before any Reconnected event.
//! reconnect_now on an attached line asks the server for an answer. Without one the pin takes
//! the transport out of the pool and dials again, but never closes it: a terminal on it may
//! still recover once the network is back. The limit leaves Wi-Fi time to return after sleep.

use std::sync::Arc;
use std::time::Duration;

use rokan_ssh::auth::AuthError;
use rokan_ssh::channel::{ChannelOwner, Hold};
use rokan_ssh::transport::{ConnectError, Disconnect};
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tokio::time::timeout;
use uuid::Uuid;

use super::manager::Attached;
use super::reconnect::{Link, Round, lost};
use super::{ConnectionManager, Line, ManagerError, Mode, ReconnectPolicy, SessionEvent};
use crate::connections::ConnectionError;

#[cfg(not(test))]
const ANSWER: Duration = Duration::from_secs(10);
#[cfg(test)]
const ANSWER: Duration = Duration::from_millis(500);

pub struct RunningPin {
    control: watch::Sender<()>,
    task: JoinHandle<()>,
}

struct Runner {
    manager: Arc<ConnectionManager>,
    connection: Uuid,
    control: watch::Sender<()>,
    events: Box<dyn Fn(SessionEvent) + Send + Sync>,
}

impl RunningPin {
    pub(super) fn start(manager: &Arc<ConnectionManager>, connection: Uuid, events: Box<dyn Fn(SessionEvent) + Send + Sync>) -> Self {
        let control = watch::Sender::new(());
        let runner = Arc::new(Runner {
            manager: manager.clone(),
            connection,
            control: control.clone(),
            events,
        });
        let first = Round::first(&*runner);
        let task = manager.runtime.spawn(runner.run(first));
        Self { control, task }
    }

    pub fn reconnect_now(&self) {
        self.control.send_replace(());
    }

    pub async fn stop(mut self) {
        self.task.abort();
        if let Err(error) = (&mut self.task).await
            && error.is_panic()
        {
            std::panic::resume_unwind(error.into_panic());
        }
    }
}

impl Drop for RunningPin {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Link for Runner {
    type Live = Attached<Hold>;
    const LAST_DELAY_INDEX: u32 = u32::MAX - 1;

    fn connection(&self) -> Uuid {
        self.connection
    }

    fn manager(&self) -> &Arc<ConnectionManager> {
        &self.manager
    }

    fn control(&self) -> &watch::Sender<()> {
        &self.control
    }

    fn policy(&self) -> ReconnectPolicy {
        ReconnectPolicy {
            attempts: u32::MAX,
            ..self.manager.settings.reconnect
        }
    }

    fn gives_up(&self, error: &ManagerError) -> bool {
        match error {
            ManagerError::Profile(ConnectionError::Incomplete { .. }) | ManagerError::HostKey { .. } | ManagerError::HostKeyUnexpected { .. } => true,
            ManagerError::Connect(ConnectError::Auth { error, .. }) => matches!(error, AuthError::InteractionRequired),
            // More refused logins could lock the account.
            ManagerError::Login(login) => {
                matches!(
                    login.cause,
                    ConnectError::Auth {
                        error: AuthError::Exhausted { .. },
                        ..
                    }
                )
            }
            _ => false,
        }
    }

    fn emit(&self, event: SessionEvent) {
        (self.events)(event);
    }

    async fn open(self: &Arc<Self>, mode: Mode) -> Result<Self::Live, ManagerError> {
        let owner = ChannelOwner::Pin(self.connection);
        self.manager
            .attach(self.connection, None, mode, |entry| async move { entry.transport.hold(owner) })
            .await
    }
}

impl Runner {
    async fn run(self: Arc<Self>, mut round: Round) {
        let mut connected_before = false;
        loop {
            let attached = round.next(&self).await;
            let mut control = self.control.subscribe();
            self.emit(SessionEvent::Bound(Line(attached.entry.id)));
            if connected_before {
                self.emit(SessionEvent::Reconnected);
            }
            connected_before = true;
            let silent = async {
                loop {
                    let _ = control.changed().await;
                    if !matches!(timeout(ANSWER, attached.entry.transport.ping()).await, Ok(Ok(_))) {
                        break;
                    }
                }
            };
            let reason = tokio::select! {
                reason = lost(attached.closed) => reason,
                () = silent => {
                    self.manager.evict(&attached.key, &attached.entry);
                    Disconnect::KeepaliveTimeout
                }
            };
            drop(attached.held);
            round = Round::start(&*self, reason);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use rokan_import::Incomplete;
    use rokan_ssh::Endpoint;
    use rokan_ssh::auth::AuthError;
    use rokan_ssh::transport::{ConnectError, Disconnect, Timeouts};
    use rokan_ssh::trust::TrustState;
    use rokan_ssh_testkit::{ExecAnswers, ServerConfig, SftpConfig, TestServer, ed25519_key};
    use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
    use tokio::time::timeout;
    use uuid::Uuid;

    use super::ANSWER;
    use crate::connections::{ConnectionDraft, ConnectionError};
    use crate::forwards::{Forward, ForwardDraft, ForwardKind};
    use crate::ssh::forward::tests::until;
    use crate::ssh::manager_tests::{Prompts, interrupt_root_change};
    use crate::ssh::sftp::tests::served_with;
    use crate::ssh::{
        CollectError, Direction, FileError, Line, ManagerError, Mode, ReconnectPolicy, RunningPin, SessionEvent, Settings, Source, TransferEvent,
        TransferRequest,
    };
    use crate::testing::{Fixture, WAIT, draft_of, fast, fixture, fixture_with, server_key};

    const IDLE: Duration = Duration::from_millis(200);

    fn start(env: &Fixture) -> (RunningPin, UnboundedReceiver<SessionEvent>) {
        let (tx, events) = unbounded_channel();
        let pin = env.manager.start_pin(
            env.id,
            Box::new(move |event| {
                let _ = tx.send(event);
            }),
        );
        (pin, events)
    }

    async fn event(events: &mut UnboundedReceiver<SessionEvent>) -> SessionEvent {
        timeout(WAIT, events.recv()).await.expect("no pin event").expect("pin ended")
    }

    async fn bound(events: &mut UnboundedReceiver<SessionEvent>) -> Line {
        match event(events).await {
            SessionEvent::Bound(line) => line,
            other => panic!("expected Bound, got {other:?}"),
        }
    }

    async fn quiet(events: &mut UnboundedReceiver<SessionEvent>, period: Duration) {
        assert!(timeout(period, events.recv()).await.is_err(), "unexpected pin event or closure");
    }

    async fn idle_fixture(config: ServerConfig) -> Fixture {
        fixture_with(
            config,
            false,
            Settings {
                timeouts: Timeouts {
                    idle: IDLE,
                    ..Default::default()
                },
                reconnect: fast(),
            },
        )
        .await
    }

    fn edit(env: &Fixture, change: impl FnOnce(&mut ConnectionDraft)) {
        let vault = env.manager.vault.lock().unwrap();
        let mut draft = draft_of(&vault.get_connection(env.id).unwrap().unwrap());
        change(&mut draft);
        vault.update_connection(env.id, draft).unwrap();
    }

    async fn retry(events: &mut UnboundedReceiver<SessionEvent>, index: u32, expected: Duration) {
        let next = event(events).await;
        assert!(
            matches!(next, SessionEvent::Reconnecting { attempt, delay } if attempt == index && delay == expected),
            "{next:?}"
        );
    }

    #[tokio::test]
    async fn pin_binds_once_and_announces_a_new_line_after_reconnect() {
        let env = fixture(ServerConfig::default(), true, fast()).await;
        env.manager.set_locked(true);
        let (pin, mut events) = start(&env);
        quiet(&mut events, fast().initial * 2).await;
        assert_eq!(env.relay().connections(), 0);
        env.manager.set_locked(false);
        let line = bound(&mut events).await;
        assert_eq!(env.manager.held(line).await.unwrap().transport.channel_count(), 1);
        quiet(&mut events, fast().initial).await;
        assert_eq!(env.server.session_opens(), 0);

        env.server.disconnect_all("cut").await;
        assert!(matches!(event(&mut events).await, SessionEvent::Disconnected(_)));
        retry(&mut events, 0, fast().initial).await;
        assert_ne!(bound(&mut events).await, line);
        assert!(matches!(event(&mut events).await, SessionEvent::Reconnected));

        pin.stop().await;
        assert!(events.recv().await.is_none());
    }

    #[tokio::test]
    async fn a_silent_line_is_replaced_on_request_and_left_to_its_terminal() {
        let env = fixture(ServerConfig::default(), true, fast()).await;
        let mut terminal = env.open().await;
        let line = terminal.bound().await;
        let (pin, mut events) = start(&env);
        assert_eq!(bound(&mut events).await, line);
        pin.reconnect_now();
        quiet(&mut events, ANSWER * 2).await;

        env.relay().hold_upstream();
        pin.reconnect_now();
        assert!(matches!(event(&mut events).await, SessionEvent::Disconnected(Disconnect::KeepaliveTimeout)));
        env.relay().release();
        retry(&mut events, 0, fast().initial).await;
        assert_ne!(bound(&mut events).await, line);
        assert!(matches!(event(&mut events).await, SessionEvent::Reconnected));
        terminal.quiet(ANSWER).await;
        assert!(env.manager.held(line).await.is_ok());
        pin.stop().await;
        terminal.ssh.close();
    }

    #[tokio::test]
    async fn idle_pin_survives_lock_until_stopped_or_dropped() {
        let env = idle_fixture(ServerConfig::default()).await;
        for stop in [true, false] {
            let (pin, mut events) = start(&env);
            let line = bound(&mut events).await;
            quiet(&mut events, IDLE * 2).await;

            env.manager.set_locked(true);
            quiet(&mut events, IDLE * 2).await;
            env.manager.set_locked(false);
            assert_eq!(env.manager.held(line).await.unwrap().transport.channel_count(), 1);

            let entry = env.manager.held(line).await.unwrap();
            assert_eq!(env.server.session_opens(), 0);
            if stop {
                pin.stop().await;
                assert_eq!(entry.transport.channel_count(), 0);
            } else {
                drop(pin);
            }
            until(|| entry.transport.is_closed(), "pin prevented idle close").await;
            assert!(events.recv().await.is_none());
        }
    }

    #[tokio::test]
    async fn pin_survives_an_exec_collector_stepping_aside() {
        let answers = ExecAnswers::new();
        let reading = "\n==> uptime <==\n123.00 456.00\n==> end <==\n";
        answers.push(reading);
        let release = answers.hold(reading);
        let env = idle_fixture(ServerConfig {
            exec_answers: Some(answers.clone()),
            max_sessions: Some(1),
            ..Default::default()
        })
        .await;
        let (pin, mut events) = start(&env);
        let line = bound(&mut events).await;
        let collector = env.manager.collector(line).await.unwrap();
        assert_eq!(collector.source(), Source::Exec);
        let sample = tokio::spawn(async move { collector.sample().await });
        until(|| answers.requests().len() == 2, "collector did not start sampling").await;
        let entry = env.manager.held(line).await.unwrap();
        let mut session = env.open().await;
        assert_eq!(session.bound().await, line);
        assert!(matches!(timeout(WAIT, sample).await.unwrap().unwrap(), Err(CollectError::Paused)));
        release();
        session.ssh.close();
        until(|| entry.transport.channel_count() == 1, "session channels stayed open").await;
        quiet(&mut events, IDLE * 2).await;
        assert!(matches!(env.manager.collector(line).await, Err(CollectError::Paused)));
        assert_eq!(env.manager.held(line).await.unwrap().transport.channel_count(), 1);
        pin.stop().await;
    }

    #[tokio::test]
    async fn pin_reuses_the_pooled_transport() {
        for terminal_first in [true, false] {
            let env = fixture(ServerConfig::default(), true, fast()).await;
            let terminal = if terminal_first { Some(env.open().await) } else { None };
            let (pin, mut events) = start(&env);
            let line = bound(&mut events).await;
            let mut terminal = match terminal {
                Some(session) => session,
                None => env.open().await,
            };
            assert_eq!(terminal.bound().await, line);
            assert_eq!(env.relay().connections(), 1);
            pin.stop().await;
            terminal.ssh.close();
        }
    }

    #[tokio::test]
    async fn pin_retries_beyond_eight_attempts_with_a_flat_cap() {
        let policy = ReconnectPolicy {
            initial: Duration::from_millis(1),
            max: Duration::from_millis(30),
            ..Default::default()
        };
        let env = fixture(ServerConfig::default(), true, policy).await;
        env.relay().cut();
        let (pin, mut events) = start(&env);
        for (attempt, ms) in [1, 2, 4, 8, 16, 30, 30, 30, 30, 30].into_iter().enumerate() {
            retry(&mut events, attempt as u32, Duration::from_millis(ms)).await;
        }
        assert_eq!(env.relay().connections(), 10);
        env.relay().restore();
        pin.reconnect_now();
        retry(&mut events, 0, Duration::ZERO).await;
        bound(&mut events).await;
        quiet(&mut events, policy.max * 2).await;
        pin.stop().await;
    }

    #[tokio::test]
    async fn pin_host_key_unknown_changed_or_undeterminable_gives_up_without_prompt() {
        for case in ["unknown", "changed", "undeterminable"] {
            let mut env = fixture(ServerConfig::default(), true, fast()).await;
            let prompts = Arc::new(Prompts::default());
            env.prompting(prompts.clone());
            let endpoint = Endpoint {
                host: "127.0.0.1".to_owned(),
                port: env.relay().port(),
            };
            let missing = tempfile::tempdir().unwrap();
            {
                let vault = env.manager.vault.lock().unwrap();
                vault.remove_host_key(&endpoint, &server_key()).unwrap();
                if case == "changed" {
                    vault.trust_host_key_if_unknown(&endpoint, ed25519_key(0xb1).public_key()).unwrap();
                }
            }
            if case == "undeterminable" {
                edit(&env, |draft| draft.known_hosts = Some(vec![missing.path().join("missing")]));
            }
            let (pin, mut events) = start(&env);
            for dial in 1..=2 {
                let next = event(&mut events).await;
                let SessionEvent::ReconnectFailed(ManagerError::HostKey { state, .. }) = next else {
                    panic!("{next:?}")
                };
                assert!(matches!(
                    (case, state),
                    ("unknown", TrustState::Unknown) | ("changed", TrustState::Mismatch { .. }) | ("undeterminable", TrustState::Undecidable(_))
                ));
                quiet(&mut events, fast().initial * 2).await;
                assert_eq!(env.relay().connections(), dial);
                if dial == 1 {
                    pin.reconnect_now();
                    retry(&mut events, 0, Duration::ZERO).await;
                }
            }
            assert!(prompts.prompted("confirm").is_empty());
            pin.stop().await;
        }
    }

    #[tokio::test]
    async fn pin_untrusted_jump_hop_gives_up() {
        let mut env = fixture(ServerConfig::default(), false, fast()).await;
        let prompts = Arc::new(Prompts::default());
        env.prompting(prompts.clone());
        let jump = TestServer::start(ServerConfig::default()).await;
        let hop = {
            let vault = env.manager.vault.lock().unwrap();
            let mut draft = draft_of(&vault.get_connection(env.id).unwrap().unwrap());
            draft.port = jump.port();
            vault.create_connection(draft).unwrap().id
        };
        edit(&env, |target| target.jump.push(hop));
        let (pin, mut events) = start(&env);
        assert!(
            matches!(event(&mut events).await, SessionEvent::ReconnectFailed(ManagerError::HostKey { connection, state: TrustState::Unknown, .. }) if connection == hop)
        );
        quiet(&mut events, fast().initial * 2).await;
        assert!(prompts.prompted("confirm").is_empty());
        assert!(env.server.attempts().is_empty());
        pin.stop().await;
    }

    #[tokio::test]
    async fn incomplete_and_unattended_profiles_give_up_without_prompting() {
        let mut env = fixture(ServerConfig::default(), true, fast()).await;
        edit(&env, |draft| draft.incomplete.push(Incomplete::MissingUser));
        let (pin, mut events) = start(&env);
        assert!(
            matches!(event(&mut events).await, SessionEvent::ReconnectFailed(ManagerError::Profile(ConnectionError::Incomplete { connection })) if connection == env.id)
        );
        quiet(&mut events, fast().initial * 2).await;
        assert_eq!(env.relay().connections(), 0);
        pin.stop().await;

        edit(&env, |draft| draft.incomplete.clear());

        let prompts = Arc::new(Prompts::default());
        env.prompting(prompts.clone());
        let (pin, mut events) = start(&env);
        assert!(matches!(
            event(&mut events).await,
            SessionEvent::ReconnectFailed(ManagerError::Connect(ConnectError::Auth {
                error: AuthError::InteractionRequired,
                ..
            }))
        ));
        quiet(&mut events, fast().initial * 2).await;
        assert!(prompts.prompted("password").is_empty());
        assert_eq!(env.relay().connections(), 1);
        pin.stop().await;
    }

    #[tokio::test]
    async fn a_refused_login_is_tried_once() {
        let env = fixture(ServerConfig::default(), true, fast()).await;
        env.manager.vault.lock().unwrap().set_connection_password(env.id, Some("wrong")).unwrap();
        let (pin, mut events) = start(&env);
        let next = event(&mut events).await;
        assert!(matches!(&next, SessionEvent::ReconnectFailed(ManagerError::Login(_))), "{next:?}");
        quiet(&mut events, fast().initial * 4).await;
        assert_eq!(env.relay().connections(), 1);
        pin.stop().await;
    }

    #[tokio::test]
    async fn pin_disconnect_while_locked_waits_for_unlock() {
        let env = fixture(ServerConfig::default(), true, fast()).await;
        let (pin, mut events) = start(&env);
        let first = bound(&mut events).await;
        env.manager.set_locked(true);
        env.server.disconnect_all("cut").await;
        assert!(matches!(event(&mut events).await, SessionEvent::Disconnected(_)));
        quiet(&mut events, fast().initial * 2).await;
        assert_eq!(env.relay().connections(), 1);
        env.manager.set_locked(false);
        retry(&mut events, 0, fast().initial).await;
        assert_ne!(bound(&mut events).await, first);
        assert!(matches!(event(&mut events).await, SessionEvent::Reconnected));
        pin.stop().await;
    }

    #[tokio::test]
    async fn pin_lock_during_backoff_pauses() {
        let policy = ReconnectPolicy {
            initial: Duration::from_millis(200),
            ..fast()
        };
        let env = fixture(ServerConfig::default(), true, policy).await;
        env.relay().cut();
        let (pin, mut events) = start(&env);
        retry(&mut events, 0, policy.initial).await;
        env.manager.set_locked(true);
        env.relay().restore();
        quiet(&mut events, policy.initial * 2).await;
        assert_eq!(env.relay().connections(), 1);
        env.manager.set_locked(false);
        retry(&mut events, 0, policy.initial).await;
        bound(&mut events).await;
        pin.stop().await;
    }

    #[tokio::test]
    async fn pin_after_needs_restart_stops_dialing() {
        let env = fixture(ServerConfig::default(), true, fast()).await;
        let (pin, mut events) = start(&env);
        let entry = env.manager.held(bound(&mut events).await).await.unwrap();
        interrupt_root_change(&mut env.manager.vault.lock().unwrap());
        env.manager.lock_vault();
        assert!(matches!(event(&mut events).await, SessionEvent::Disconnected(_)));
        pin.reconnect_now();
        quiet(&mut events, fast().initial * 3).await;
        assert!(entry.transport.is_closed());
        assert_eq!(env.relay().connections(), 1);
        pin.stop().await;
    }

    #[tokio::test]
    async fn pin_stop_cancels_first_dial_backoff_and_wait() {
        for state in ["dial", "backoff", "locked", "failed"] {
            let env = fixture(ServerConfig::default(), true, ReconnectPolicy { initial: WAIT, ..fast() }).await;
            match state {
                "dial" => env.relay().hold_upstream(),
                "backoff" => env.relay().cut(),
                "locked" => env.manager.set_locked(true),
                "failed" => edit(&env, |draft| draft.incomplete.push(Incomplete::MissingUser)),
                _ => unreachable!(),
            }
            let (pin, mut events) = start(&env);
            match state {
                "dial" => timeout(WAIT, env.relay().holding(1)).await.unwrap(),
                "backoff" => retry(&mut events, 0, WAIT).await,
                "locked" => quiet(&mut events, fast().initial).await,
                "failed" => assert!(matches!(event(&mut events).await, SessionEvent::ReconnectFailed(_))),
                _ => unreachable!(),
            }
            timeout(Duration::from_secs(2), pin.stop()).await.expect("stop blocked");
            env.manager.set_locked(false);
            env.relay().release();
            env.relay().restore();
            assert!(timeout(WAIT, events.recv()).await.unwrap().is_none());
            until(|| env.server.open_connections() == 0, "abandoned dial still open").await;
        }
    }

    #[tokio::test]
    async fn existing_links_keep_their_policy() {
        let policy = ReconnectPolicy {
            initial: Duration::from_millis(5),
            max: Duration::from_millis(20),
            ..Default::default()
        };
        let (env, root, base) = served_with(
            ServerConfig {
                reject_exec: true,
                ..Default::default()
            },
            true,
            policy,
            SftpConfig::new,
        )
        .await;
        let mut terminal = env.open().await;
        terminal.bound().await;
        let bind = "127.0.0.1";
        let port = std::net::TcpListener::bind((bind, 0)).unwrap().local_addr().unwrap().port();
        let fwd = Forward {
            id: Uuid::from_u128(9),
            created_at: 0,
            updated_at: 0,
            draft: ForwardDraft {
                connection: env.id,
                name: "forward".into(),
                kind: ForwardKind::Local,
                bind: bind.into(),
                port,
                target_host: bind.into(),
                target_port: env.server.port(),
                auto_start: false,
            },
        };
        let (tx, mut forwarding) = unbounded_channel();
        let forward = env
            .manager
            .start_forward(
                &fwd,
                Mode::NonInteractive,
                Box::new(move |e| {
                    let _ = tx.send(e);
                }),
            )
            .await
            .unwrap();
        let gate = env.server.sftp().hold_after(16384);
        let local = root.path().join("upload");
        std::fs::write(&local, vec![1; 1024 * 1024]).unwrap();
        let request = TransferRequest {
            id: Uuid::from_u128(5),
            connection: env.id,
            direction: Direction::Upload,
            local,
            remote: format!("{base}/received"),
            overwrite: false,
            route: None,
            expect: None,
        };
        let (tx, mut transferring) = unbounded_channel();
        let transfer = env.manager.start_transfer(
            request,
            Mode::NonInteractive,
            Box::new(move |e| {
                let _ = tx.send(e);
            }),
        );
        until(|| env.server.sftp().moved() >= 16384, "transfer did not start").await;
        env.relay().cut();
        gate.send_replace(true);
        for events in [&mut terminal.events, &mut forwarding] {
            assert!(matches!(event(events).await, SessionEvent::Disconnected(_)));
            for attempt in 0..8 {
                retry(events, attempt, policy.delay(attempt).unwrap()).await;
            }
            assert!(matches!(event(events).await, SessionEvent::ReconnectFailed(_)));
        }
        let mut attempts = Vec::new();
        loop {
            match timeout(WAIT, transferring.recv()).await.unwrap().unwrap() {
                TransferEvent::Session(SessionEvent::Reconnecting { attempt, .. }) => attempts.push(attempt),
                TransferEvent::Finished(outcome) => {
                    assert!(matches!(outcome, Err(FileError::Connection(_))));
                    break;
                }
                _ => {}
            }
        }
        assert_eq!(attempts, (0..8).collect::<Vec<_>>());
        transfer.stop().await;
        forward.stop().await;
        terminal.ssh.close();
    }
}
