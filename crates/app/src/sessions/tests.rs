//! `Sessions` tests on the mock backend.

use super::*;
use crate::activity::ActivityKind;
use crate::backend::mock::{MockBackend, MockScenario, PromptStep, TEST_PASSWORD, method};
use crate::backend::{AgentInfo, Backend, BackendError, Installed, ThemeFile};
use crate::editor::EditorField;
use crate::hosts::HostStatus;
use crate::monitor::MonitorAgentState;
use crate::prompts::PromptKind;
use crate::testing::{start, tick, until};
use rokan_core::connections::SecretChange;
use rokan_core::ssh::{
    ChannelError, CommandLimit, Disconnect, Endpoint, Keeping, Kept, KeySource, KnownKey, Line, ManagerError, Open, RootAccess, Route, SessionEvent, Shell,
    TrustKind, TrustState, Undecidable,
};
use rokan_term::session::{TermEvent, TermSize, outbound_channel};
use ssh_key::public::{Ed25519PublicKey, KeyData};
use ssh_key::{HashAlg, PublicKey};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use uuid::Uuid;

pub(crate) type Env = crate::testing::Env<Fixture>;

pub(crate) struct Fixture {
    pub(crate) sessions: Arc<Sessions>,
    pub(crate) ids: Vec<Uuid>,
}

async fn env_with(mock: Arc<MockBackend>) -> Env {
    let (app, rec) = start(mock.clone(), "en-US").await;
    app.hosts().reload().await.unwrap();
    let ids = mock.connections().await.unwrap().iter().map(|p| p.id).collect();
    Env {
        fixture: Fixture { sessions: app.sessions(), ids },
        app,
        mock,
        rec,
    }
}

pub(crate) async fn env() -> Env {
    env_with(MockBackend::new(MockScenario::Populated { connections: 3, groups: 0 })).await
}

impl Env {
    pub(crate) fn connect(&self, n: usize) -> String {
        self.sessions.connect(self.ids[n].to_string())
    }

    async fn connect_and_wait(&self, n: usize) -> String {
        let id = self.connect(n);
        self.settle().await;
        id
    }

    fn line(&self, id: &str, line: &str) -> usize {
        self.sessions.send_command(id, |terminal| terminal.line(line)).0
    }

    async fn emit(&self, open: u32, event: SessionEvent) {
        self.mock.emit_session(open, event);
        self.settle().await;
    }

    async fn reconnect(&self, id: &str) {
        self.sessions.reconnect(id.to_owned()).unwrap();
        self.settle().await;
    }

    async fn edit(&self, n: usize, fields: &[(EditorField, &str)]) {
        let editor = self.app.editor();
        editor.open(Some(self.ids[n].to_string()), None).await.unwrap();
        for &(field, value) in fields {
            editor.set_text(field, value.into());
        }
        editor.save(None).await.unwrap();
        self.settle().await;
    }

    async fn probed(&self, n: usize, info: AgentInfo) -> String {
        self.mock.set_keep(self.ids[n], true);
        self.mock.set_agent(self.ids[n], crate::monitor::tests::agent(Ok(Some(info))));
        let id = self.connect_and_wait(n).await;
        self.probe(n).await;
        id
    }

    async fn probe(&self, n: usize) {
        let (monitor, host) = (self.app.monitor(), self.ids[n]);
        monitor.probe_management(host);
        until("the agent", || {
            monitor.agent(host.to_string()).is_some_and(|agent| agent.state == MonitorAgentState::Absent)
        })
        .await;
    }

    fn view(&self, id: &str) -> SessionView {
        self.sessions.state().sessions.into_iter().find(|s| s.id == id).unwrap()
    }

    fn terminal(&self, id: &str) -> Arc<Terminal> {
        self.sessions.terminal(id).unwrap()
    }

    pub(crate) fn post(&self, id: &str, generation: u64, event: TermEvent) {
        self.sessions.inner.poster.term(id.parse().unwrap(), generation, event);
    }
}

fn key(n: u8) -> PublicKey {
    PublicKey::new(KeyData::Ed25519(Ed25519PublicKey([n; 32])), "")
}

fn fp(key: &PublicKey) -> String {
    key.fingerprint(HashAlg::Sha256).to_string()
}

fn endpoint() -> Endpoint {
    Endpoint {
        host: "10.0.0.1".into(),
        port: 22,
    }
}

fn host_key_failure(connection: Uuid, state: TrustState) -> ManagerError {
    host_key_failure_at(connection, endpoint(), state)
}

fn host_key_failure_at(connection: Uuid, endpoint: Endpoint, state: TrustState) -> ManagerError {
    ManagerError::HostKey {
        connection,
        endpoint,
        state,
        fingerprint: fp(&key(1)),
        key: Box::new(key(1)),
        revision: 1,
    }
}

fn rokan_mismatch(connection: Uuid) -> ManagerError {
    let known = vec![KnownKey {
        key: key(2),
        source: KeySource::Rokan,
    }];
    host_key_failure(connection, TrustState::Mismatch { known })
}

fn refused_with(result: Result<(), AppError>, id: &'static str) -> bool {
    let Err(AppError::Failed { message }) = result else { return false };
    crate::i18n::languages().iter().any(|lang| Text::new(id).render(&lang.tag) == message)
}

async fn within<T>(what: &str, waited: impl Future<Output = T>) -> T {
    let limit = Duration::from_secs(10);
    tokio::time::timeout(limit, waited)
        .await
        .unwrap_or_else(|_| panic!("{what} not reached within {limit:?}"))
}

fn exit_status(code: Option<i64>) -> SessionStatus {
    SessionStatus::Exited { code, agent_removed: false }
}

fn opens(mock: &MockBackend) -> usize {
    mock.calls().iter().filter(|call| *call == method::OPEN_SSH_TERMINAL).count()
}

fn background(terminal: &Terminal) -> u32 {
    terminal.acquire().unwrap().header().background
}

fn lines(terminal: &Terminal) -> Vec<String> {
    let frame = terminal.acquire().unwrap();
    let rows = frame.cells().chunks(usize::from(frame.header().cols));
    let text = rows.map(|row| row.iter().filter_map(|cell| char::from_u32(cell.ch)).collect::<String>().trim_end().to_owned());
    text.filter(|line| !line.is_empty()).collect()
}

fn leaf(id: &str) -> Pane {
    Pane::Leaf { session: id.into() }
}

fn split(axis: Axis, ratio: f32, first: Pane, second: Pane) -> Pane {
    Pane::Split {
        axis,
        ratio,
        first: Box::new(first),
        second: Box::new(second),
    }
}

#[tokio::test(start_paused = true)]
async fn connect_status_flow() {
    let env = env().await;
    let id = env.connect(0);
    assert_eq!(env.view(&id).status, SessionStatus::Connecting);
    env.settle().await;
    let view = env.view(&id);
    assert_eq!((view.status, view.dot, view.generation), (SessionStatus::Connected, SessionDot::Quiet, 1));
    assert_eq!(
        view.target,
        SessionTarget::Ssh {
            connection: env.ids[0].to_string(),
            name: "db-1".into()
        }
    );
    assert_eq!(view.title, "db-1");
    assert!(!view.can_reconnect && !view.interrupted && view.notice.is_none());
    let state = env.sessions.state();
    assert_eq!(state.tabs.len(), 1);
    assert_eq!(state.active.as_deref(), Some(state.tabs[0].id.as_str()));
    assert_eq!((state.tabs[0].layout.clone(), state.tabs[0].focused.as_str()), (leaf(&id), id.as_str()));

    let terminal = env.terminal(&id);
    terminal.feed(b"hello");
    tick(&env.app).await;
    assert_eq!(env.view(&id).dot, SessionDot::Output);
    tick(&env.app).await;
    tick(&env.app).await;
    assert_eq!(env.view(&id).dot, SessionDot::Output);
    tick(&env.app).await;
    assert_eq!(env.view(&id).dot, SessionDot::Quiet);
    terminal.resize(TermSize {
        cols: 100,
        rows: 30,
        cell_width: 8,
        cell_height: 16,
    });
    tick(&env.app).await;
    assert_eq!(env.view(&id).dot, SessionDot::Quiet);
    terminal.feed(b" again");
    tick(&env.app).await;
    assert_eq!(env.view(&id).dot, SessionDot::Output);

    env.emit(0, SessionEvent::Disconnected(Disconnect::KeepaliveTimeout)).await;
    let view = env.view(&id);
    assert!(
        matches!(view.status, SessionStatus::Disconnected { ref reason } if !reason.is_empty()),
        "{view:?}"
    );
    assert!(view.interrupted && view.can_reconnect);
    env.sessions.reconnect(id.clone()).unwrap();
    assert_eq!(env.mock.links()[0].reconnects(), 1);
    env.mock.emit_session(
        0,
        SessionEvent::Reconnecting {
            attempt: 2,
            delay: Duration::from_secs(4),
        },
    );
    env.settle().await;
    assert_eq!(env.view(&id).status, SessionStatus::Reconnecting { attempt: 3, in_secs: 4 });
    let status = || env.app.hosts().row(env.ids[0].to_string()).unwrap().status;
    assert_eq!(
        status(),
        HostStatus::Reconnecting {
            session: id.clone(),
            attempt: 3,
            in_secs: 4
        }
    );
    env.emit(0, SessionEvent::Reconnected).await;
    let view = env.view(&id);
    assert_eq!(view.status, SessionStatus::Connected);
    assert!(!view.interrupted && !view.can_reconnect);
    env.sessions.cancel_connection(id.clone());
    assert_eq!(status(), HostStatus::Connected { sessions: 1 });

    let row = env.app.hosts().row(env.ids[0].to_string()).unwrap();
    assert!(!row.last_used.is_empty());
}

#[tokio::test]
async fn hosts_show_login_failure_until_a_session_connects() {
    let env = env().await;
    let auth = rokan_core::ssh::ConnectError::Auth {
        hop: 0,
        error: rokan_core::ssh::AuthError::Exhausted {
            attempted: vec!["password".to_owned()],
            remaining: vec!["publickey".to_owned()],
        },
    };
    env.mock.fail_next(
        method::OPEN_SSH_TERMINAL,
        BackendError::Manager(ManagerError::Login(Box::new(rokan_core::ssh::LoginError {
            connection: env.ids[1],
            address: "user@gateway:22".into(),
            banner: None,
            cause: auth,
        }))),
    );
    let id = env.connect_and_wait(0).await;
    let generation = env.view(&id).generation;
    let login = env.sessions.login_failure(id.clone(), generation).unwrap();
    assert_eq!(login.connection, env.ids[1].to_string());
    assert_eq!(login.address, "user@gateway:22");
    assert_eq!(login.banner, None);
    assert_eq!(login.attempted, ["password"]);
    assert_eq!(login.remaining, ["publickey"]);
    assert!(login.raw.contains("publickey"));
    assert!(env.sessions.login_password_missing(id.clone(), generation).await);
    assert!(!env.sessions.login_password_missing(id.clone(), generation + 1).await);
    assert!(env.sessions.login_failure(id, generation + 1).is_none());
    let status = || env.app.hosts().row(env.ids[0].to_string()).unwrap().status;
    assert!(matches!(status(), HostStatus::LoginFailed { reason } if !reason.is_empty()));
    env.connect(0);
    env.connect(0);
    env.settle().await;
    assert_eq!(status(), HostStatus::Connected { sessions: 2 });
    assert_eq!(env.sessions.state().connected_hosts, 1);
}

#[tokio::test]
async fn a_terminal_shows_the_session_that_the_host_has() {
    use crate::app::AppPage;
    let env = env().await;
    let other = env.connect_and_wait(1).await;
    let shown = || {
        env.sessions.focus(other.clone());
        env.app.navigate(AppPage::Overview);
        let count = env.sessions.state().sessions.len();
        let shown = env.app.show_terminal(env.ids[0].to_string());
        let state = env.sessions.state();
        assert_eq!(state.sessions.len(), count);
        assert_eq!(env.app.state().page == AppPage::Terminal, shown);
        state.focused.filter(|_| shown)
    };
    assert_eq!(shown(), None);
    env.mock.fail_next(method::OPEN_SSH_TERMINAL, BackendError::Unavailable);
    let failed = env.connect_and_wait(0).await;
    assert_eq!(shown(), Some(failed.clone()));
    let gate = env.mock.gate(method::OPEN_SSH_TERMINAL, 3);
    let current = env.connect(0);
    gate.entered().await;
    assert_eq!(shown(), Some(current.clone()), "it is being connected");
    gate.release();
    env.settle().await;
    env.sessions.close_session(failed);
    env.mock.fail_next(method::OPEN_SSH_TERMINAL, BackendError::Unavailable);
    let failed = env.connect_and_wait(0).await;
    assert_eq!(shown(), Some(current.clone()), "it is connected");
    env.sessions.close_session(failed);
    env.emit(2, SessionEvent::Exited(Some(1))).await;
    assert_eq!(env.view(&current).status, exit_status(Some(1)));
    assert_eq!(shown(), None, "its shell has ended");
}

#[tokio::test(start_paused = true)]
async fn hosts_stop_only_the_reconnecting_session() {
    let (env, id) = connected().await;
    env.mock.emit_session(
        0,
        SessionEvent::Reconnecting {
            attempt: 0,
            delay: Duration::from_secs(2),
        },
    );
    env.settle().await;
    assert_eq!(
        env.app.hosts().row(env.ids[0].to_string()).unwrap().status,
        HostStatus::Reconnecting {
            session: id.clone(),
            attempt: 1,
            in_secs: 2
        }
    );
    tick(&env.app).await;
    assert_eq!(env.view(&id).status, SessionStatus::Reconnecting { attempt: 1, in_secs: 1 });
    let terminal = env.terminal(&id);
    terminal.feed(b"before");
    env.sessions.cancel_connection(id.clone());
    env.sessions.stop_reconnecting(id.clone());
    assert!(matches!(env.view(&id).status, SessionStatus::Disconnected { .. }));
    assert!(env.view(&id).can_reconnect);
    assert_eq!(env.sessions.state().tabs.len(), 1);
    env.sessions.system_woke();
    assert_eq!(env.mock.links()[0].reconnects(), 0);
    env.sessions.reconnect(id.clone()).unwrap();
    assert_eq!(env.mock.links()[0].reconnects(), 1);
    assert!(Arc::ptr_eq(&terminal, &env.terminal(&id)));
}

#[tokio::test]
async fn close_while_connecting_cancels_prompt() {
    let env = env().await;
    let prompts = env.app.prompts();
    env.mock.prompt_on_open(PromptStep::Password);
    let id = env.connect(0);
    env.rec.until_named("the password prompt", |_| prompts.state().pending.len() == 1).await;
    assert_eq!(env.view(&id).status, SessionStatus::Connecting);
    let status = || env.app.hosts().row(env.ids[0].to_string()).unwrap().status;
    env.rec.until_named("visible authentication", |_| !env.view(&id).hidden()).await;
    assert_eq!(status(), HostStatus::Connecting { session: id.clone() });
    assert_eq!(
        env.app.hosts().row(env.ids[0].to_string()).unwrap().status_text,
        crate::i18n::t("ui-host-authenticating")
    );
    env.sessions.cancel_connection(id.clone());
    assert_eq!(status(), HostStatus::Idle);
    assert!(env.sessions.state().sessions.is_empty());
    assert!(env.sessions.state().tabs.is_empty());
    env.settle().await;
    assert!(prompts.state().pending.is_empty());
    assert_eq!(env.mock.dropped(method::OPEN_SSH_TERMINAL), 1);
    assert!(env.sessions.terminal(&id).is_none());
}

#[tokio::test]
async fn open_result_does_not_clobber() {
    let env = env().await;
    let gate = env.mock.gate(method::OPEN_SSH_TERMINAL, 1);
    let id = env.connect(0);
    gate.entered().await;
    let local = env.sessions.open_local();
    let (sessions, ringing) = (env.sessions.clone(), id.clone());
    env.mock.set_open_hook(Box::new(move |_| sessions.terminal(&ringing).unwrap().feed(b"\x07")));
    gate.release();
    env.settle().await;
    let view = env.view(&id);
    assert_eq!(view.status, SessionStatus::Connected);
    assert!(view.notice.is_some());
    assert!(env.view(&local).notice.is_none());

    let mock = env.mock.clone();
    env.mock.set_open_hook(Box::new(move |_| mock.emit_session(1, SessionEvent::Exited(Some(0)))));
    let exited = env.connect_and_wait(1).await;
    assert_eq!(env.view(&exited).status, exit_status(Some(0)));
    assert!(env.view(&exited).can_reconnect);
    env.sessions.close_session(exited);
    env.settle().await;
    assert_eq!(env.mock.links().last().unwrap().closes(), 1);
    let sessions = env.sessions.clone();
    env.mock.set_open_hook(Box::new(move |session| sessions.close_session(session.to_string())));
    let closed = env.connect_and_wait(0).await;
    assert!(env.sessions.terminal(&closed).is_none());
    assert_eq!(env.mock.links().last().unwrap().closes(), 1);
}

#[tokio::test]
async fn reopening_replaces_the_terminal_and_ignores_stale_events() {
    for code in [0, 1] {
        let env = env().await;
        let id = env.connect_and_wait(0).await;
        let old = env.terminal(&id);
        assert!(env.sessions.reconnect(id.clone()).is_err(), "exit {code}");
        env.emit(0, SessionEvent::Exited(Some(code))).await;
        assert_eq!(env.view(&id).status, exit_status(Some(i64::from(code))), "exit {code}");
        env.sessions.reconnect(id.clone()).unwrap();
        let new = env.terminal(&id);
        assert!(!Arc::ptr_eq(&old, &new), "exit {code}");
        assert!(old.acquire().is_none(), "exit {code}");
        env.settle().await;
        let view = env.view(&id);
        assert_eq!((view.status, view.generation), (SessionStatus::Connected, 2), "exit {code}");
        assert_eq!(env.mock.links()[0].closes(), 1, "exit {code}");
        assert_eq!(env.mock.links().len(), 2, "exit {code}");
        env.mock.emit_session(0, SessionEvent::Exited(Some(2)));
        env.post(&id, 1, TermEvent::Title("stale".into()));
        env.settle().await;
        let view = env.view(&id);
        assert_eq!((view.status, view.title.as_str()), (SessionStatus::Connected, "db-1"), "exit {code}");
    }
}

fn notice(env: &Env, id: &str) -> Option<(u64, Option<String>, String)> {
    env.view(id).notice.map(|n| (n.serial, n.title, n.body))
}

fn notify(body: &str) -> TermEvent {
    TermEvent::Notify {
        title: None,
        body: body.into(),
    }
}

async fn connected() -> (Env, String) {
    let env = env().await;
    let id = env.connect_and_wait(0).await;
    (env, id)
}

async fn two_sessions_a_focused() -> (Env, String, String) {
    let env = env().await;
    let (a, b) = (env.connect(0), env.connect(1));
    env.settle().await;
    env.sessions.focus(a.clone());
    (env, a, b)
}

pub(crate) async fn pass_the_gap(env: &Env) {
    tokio::time::advance(NOTICE_GAP).await;
    within("a sample after the notice gap", tick(&env.app)).await;
}

#[tokio::test]
async fn a_bell_alerts_once_until_seen() {
    let (env, a, b) = two_sessions_a_focused().await;
    let diff = || env.app.notice_diff(crate::app::NoticeSource::Session, false);
    assert!(diff().post.is_empty());
    for event in [TermEvent::Replay(true), TermEvent::Bell, notify("old"), TermEvent::Replay(false)] {
        env.post(&b, 1, event);
    }
    env.settle().await;
    assert_eq!(notice(&env, &b), None);
    env.post(&b, 1, TermEvent::Bell);
    env.settle().await;
    assert_eq!(notice(&env, &b), Some((1, None, "Bell".into())));
    let bell = &diff().post[0];
    assert_eq!((&bell.id, bell.serial, bell.subtitle.as_str(), bell.body.as_str()), (&b, 1, "", "Bell"));
    assert!(diff().post.is_empty());
    env.post(&b, 1, TermEvent::Bell);
    env.settle().await;
    assert_eq!(notice(&env, &b), Some((1, None, "Bell".into())));
    env.post(&a, 1, TermEvent::Bell);
    env.settle().await;
    assert_eq!(notice(&env, &a), None);
    env.sessions.focus(b.clone());
    assert_eq!(diff().withdraw, std::slice::from_ref(&b));
    assert!(diff().withdraw.is_empty());
    assert_eq!(notice(&env, &b), None);
    env.sessions.focus(a.clone());
    env.post(&b, 1, TermEvent::Bell);
    env.settle().await;
    assert_eq!(notice(&env, &b), Some((2, None, "Bell".into())));
    env.post(&b, 1, TermEvent::Title("vim".into()));
    env.post(
        &b,
        1,
        TermEvent::Notify {
            title: Some("build".into()),
            body: "done".into(),
        },
    );
    env.settle().await;
    let view = env.view(&b).notice.unwrap();
    let next = &diff().post[0];
    assert_eq!((next.title.as_str(), next.subtitle.as_str(), next.body.as_str()), ("cache-2", "build", "done"));
    assert_eq!((view.source.as_str(), view.title.as_deref()), ("cache-2", Some("build")));
    let local = env.sessions.open_local();
    env.settle().await;
    env.sessions.focus(a);
    env.post(&local, 1, TermEvent::Bell);
    env.settle().await;
    let view = env.view(&local).notice.unwrap();
    assert_eq!(view.source, Text::new("session-notice-local").render(&crate::i18n::current()));
}

#[tokio::test]
async fn a_text_notice_replaces_a_bell_with_its_own_timestamp() {
    for (name, later, at) in [("immediate", false, 1_800_000_000), ("later", true, 1_800_000_120)] {
        let (env, a, b) = two_sessions_a_focused().await;
        crate::testing::set_clock(1_800_000_000_000);
        if !later {
            env.post(&b, 1, TermEvent::Bell);
        } else {
            env.terminal(&b).feed(b"\x07");
        }
        env.settle().await;
        assert_eq!(notice(&env, &b), Some((1, None, "Bell".into())), "{name}");
        assert_eq!(env.view(&b).notice.map(|n| n.at), Some(1_800_000_000), "{name}");
        if later {
            crate::testing::set_clock(1_800_000_120_000);
        }
        env.terminal(&b).feed(b"\x1b]9;build done\x07");
        env.settle().await;
        assert_eq!(notice(&env, &b), Some((2, None, "build done".into())), "{name}");
        assert_eq!(env.view(&b).notice.map(|n| n.at), Some(at), "{name}");
        env.terminal(&a).feed(b"\x1b]777;notify;CI;passed\x07");
        env.settle().await;
        assert_eq!(notice(&env, &a), None, "{name}");
    }
}

#[tokio::test(start_paused = true)]
async fn notices_inside_the_gap_wait_and_the_latest_one_alerts() {
    let (env, _, b) = two_sessions_a_focused().await;
    env.post(&b, 1, notify("one"));
    env.settle().await;
    assert_eq!(notice(&env, &b), Some((1, None, "one".into())));
    env.post(&b, 1, notify("two"));
    env.post(&b, 1, notify("three"));
    env.post(&b, 1, TermEvent::Bell);
    env.settle().await;
    assert_eq!(notice(&env, &b), Some((1, None, "one".into())));
    pass_the_gap(&env).await;
    assert_eq!(notice(&env, &b), Some((2, None, "three".into())));
    pass_the_gap(&env).await;
    assert_eq!(notice(&env, &b), Some((2, None, "three".into())));
    env.post(&b, 1, notify("four"));
    env.settle().await;
    assert_eq!(notice(&env, &b), Some((3, None, "four".into())));
    env.post(&b, 1, notify("pending"));
    env.settle().await;
    env.sessions.focus(b.clone());
    pass_the_gap(&env).await;
    assert_eq!(notice(&env, &b), None);
}

#[tokio::test]
async fn notice_text_is_sanitized_and_bounded() {
    for (name, title, body, previous, want) in [
        (
            "truncated",
            Some("  \u{7}\n"),
            format!("{}x{}\n", " ".repeat(300), "y".repeat(1000)),
            None,
            Some(format!("x{}", "y".repeat(255))),
        ),
        ("title only", Some("CI"), " \t".into(), None, Some("CI".into())),
        ("empty", None, "\u{1b}".into(), None, None),
        (
            "empty replacement",
            Some("\u{7}"),
            " \u{1b} ".into(),
            Some("build done"),
            Some("build done".into()),
        ),
    ] {
        let (env, _, b) = two_sessions_a_focused().await;
        if let Some(previous) = previous {
            env.post(&b, 1, notify(previous));
        }
        env.post(
            &b,
            1,
            TermEvent::Notify {
                title: title.map(str::to_owned),
                body,
            },
        );
        env.settle().await;
        assert_eq!(env.view(&b).notice.map(|n| (n.title, n.body)), want.map(|body| (None, body)), "{name}");
    }
}

#[tokio::test]
async fn an_unwatched_app_notices_the_focused_session() {
    let env = env().await;
    let a = env.connect_and_wait(0).await;
    env.sessions.set_watched(false);
    env.post(&a, 1, TermEvent::Bell);
    env.settle().await;
    assert!(notice(&env, &a).is_some());
    env.sessions.focus(a.clone());
    assert!(notice(&env, &a).is_some());
    for _ in 0..2 {
        env.sessions.set_watched(true);
        assert_eq!(notice(&env, &a), None);
    }
}

#[tokio::test]
async fn reopening_clears_results_and_rejects_late_notices() {
    let (env, _, b) = two_sessions_a_focused().await;
    env.post(&b, 1, notify("done"));
    env.terminal(&b).feed(b"\x1b]133;C\x07\x1b]133;D;1\x07");
    env.settle().await;
    let view = env.view(&b);
    assert_eq!((view.dot, view.status_text.as_deref()), (SessionDot::Alert, Some("done")));
    env.emit(1, SessionEvent::Exited(Some(0))).await;
    env.reconnect(&b).await;
    let view = env.view(&b);
    assert_eq!((view.generation, view.result(), view.notice), (2, None, None));
    env.post(&b, 1, notify("late"));
    env.post(&b, 2, TermEvent::Title("current".into()));
    env.settle().await;
    assert_eq!(env.view(&b).title, "current");
    assert_eq!(notice(&env, &b), None);
}

async fn finished_after(env: &Env, id: &str, bytes: &[u8]) -> Option<SessionDot> {
    env.terminal(id).feed(bytes);
    env.settle().await;
    env.view(id).result()
}

#[tokio::test]
async fn command_end_counts_only_after_a_start() {
    let (env, id) = connected().await;
    assert_eq!(finished_after(&env, &id, b"\x1b]133;D;0\x07").await, None);
    assert_eq!(finished_after(&env, &id, b"\x1b]133;C\x07").await, None);
    assert_eq!(finished_after(&env, &id, b"\x1b]133;D;0\x07").await, Some(SessionDot::Succeeded));
    assert_eq!(finished_after(&env, &id, b"\x1b]133;C\x07").await, None);
    assert_eq!(finished_after(&env, &id, b"\x1b]133;D;2\x07").await, Some(SessionDot::Failed));
    assert_eq!(finished_after(&env, &id, b"\x1b]133;C\x07\x1b]133;D\x07").await, Some(SessionDot::Finished));
    assert_eq!(finished_after(&env, &id, b"\x1b]133;D;0\x07").await, Some(SessionDot::Finished));
    env.emit(0, SessionEvent::Disconnected(Disconnect::KeepaliveTimeout)).await;
    assert_eq!(env.view(&id).result(), None);
}

async fn cwd_after(env: &Env, id: &str, url: &str) -> Option<String> {
    env.terminal(id).feed(format!("\x1b]7;{url}\x07").as_bytes());
    env.settle().await;
    env.view(id).cwd
}

#[tokio::test]
async fn the_directory_is_validated_and_decoded() {
    let (env, id) = connected().await;
    for (url, expect) in [
        ("file://host/home/a", Some("/home/a")),
        ("file:///tmp", Some("/tmp")),
        ("file://host/a%20b/%E4%B8%AD", Some("/a b/中")),
        ("file://host/100%25", Some("/100%")),
        ("file://host/raw 中", Some("/raw 中")),
        ("http://host/x", None),
        ("file://host", None),
        ("/tmp", None),
        ("file://host/a%0Ab", None),
        ("file://host/%FF", None),
        ("file://host/a%2", None),
        ("file://host/a%zz", None),
    ] {
        assert_eq!(cwd_after(&env, &id, "file://h/seed").await.as_deref(), Some("/seed"));
        assert_eq!(cwd_after(&env, &id, url).await.as_deref(), expect, "{url}");
    }
}

#[tokio::test]
async fn a_reconnected_terminal_says_where_the_new_shell_begins() {
    crate::testing::set_clock(1_800_000_000_000);
    let (env, id) = connected().await;
    let terminal = env.terminal(&id);
    terminal.feed(b"root@localhost:~# ");
    env.emit(0, SessionEvent::Disconnected(Disconnect::KeepaliveTimeout)).await;
    terminal.feed(b"ls");
    crate::testing::set_clock(1_800_000_090_000);
    terminal.reset_parser();
    terminal.feed(b"Linux localhost\r\n");
    env.emit(0, SessionEvent::Reconnected).await;
    let at = |seconds| crate::format::display_date(seconds, crate::format::DateStyle::LogFile, None);
    let note = crate::i18n::tf(
        "session-reconnected-note",
        &[("lost", Arg::Str(at(1_800_000_000))), ("back", Arg::Str(at(1_800_000_090)))],
    );
    until("the note", || lines(&terminal) == ["root@localhost:~# ls", note.as_str(), "Linux localhost"]).await;
}

#[tokio::test]
async fn a_disconnect_forgets_the_directory() {
    crate::testing::set_clock(1_800_000_000_000);
    let (env, id) = connected().await;
    crate::testing::set_clock(1_800_000_090_000);
    env.terminal(&id).feed(b"\x1b]7;file://h/a\x07\x1b]7;file://h/a\x07");
    env.settle().await;
    assert_eq!(env.view(&id).cwd.as_deref(), Some("/a"));
    env.emit(0, SessionEvent::Disconnected(Disconnect::KeepaliveTimeout)).await;
    assert_eq!(env.view(&id).cwd, None);
    assert!(env.view(&id).disconnected_at > 0);
    env.emit(0, SessionEvent::Reconnected).await;
    assert_eq!(cwd_after(&env, &id, "file://h/b").await.as_deref(), Some("/b"));
    env.emit(0, SessionEvent::Exited(Some(0))).await;
    assert_eq!(env.view(&id).cwd, None);
    assert_eq!(cwd_after(&env, &id, "file://h/c").await.as_deref(), Some("/c"));
    env.reconnect(&id).await;
    let view = env.view(&id);
    assert_eq!((view.generation, view.cwd), (2, None));
}

#[tokio::test]
async fn a_discarded_or_failed_attempt_leaves_no_directory() {
    use rokan_core::ssh::AuthError;
    use rokan_core::ssh::ConnectError;
    let (env, id) = connected().await;
    env.emit(0, SessionEvent::Disconnected(Disconnect::KeepaliveTimeout)).await;
    assert_eq!(cwd_after(&env, &id, "file://h/a").await.as_deref(), Some("/a"));
    env.mock.emit_session(
        0,
        SessionEvent::Reconnecting {
            attempt: 1,
            delay: Duration::from_secs(1),
        },
    );
    env.settle().await;
    assert_eq!(env.view(&id).cwd, None);
    assert_eq!(cwd_after(&env, &id, "file://h/b").await.as_deref(), Some("/b"));
    let auth = ManagerError::Connect(ConnectError::Auth {
        hop: 0,
        error: AuthError::Cancelled,
    });
    env.emit(0, SessionEvent::ReconnectFailed(auth)).await;
    assert_eq!(env.view(&id).cwd, None);
}

#[tokio::test]
async fn host_key_issue_actions() {
    let env = env_with(MockBackend::new(MockScenario::Populated { connections: 5, groups: 0 })).await;
    let at = |n: usize| Endpoint {
        host: format!("10.0.0.{}", n + 1),
        port: 22,
    };
    let other = key(2);
    let file = std::path::PathBuf::from("/home/u/.ssh/known_hosts");
    let rokan = || KnownKey {
        key: other.clone(),
        source: KeySource::Rokan,
    };
    let external = KnownKey {
        key: key(3),
        source: KeySource::OpenSsh(file.clone()),
    };
    let cases = [
        (TrustState::Unknown, Some(HostKeyAction::Trust)),
        (TrustState::Undecidable(Undecidable::CertAuthorityOnly), Some(HostKeyAction::Trust)),
        (TrustState::Mismatch { known: vec![rokan()] }, Some(HostKeyAction::Replace)),
        (
            TrustState::Mismatch {
                known: vec![rokan(), external],
            },
            None,
        ),
        (TrustState::Revoked, None),
    ];
    let mut ids = Vec::new();
    for (n, (state, action)) in cases.into_iter().enumerate() {
        let changed = matches!(state, TrustState::Mismatch { .. });
        let failure = host_key_failure_at(env.ids[n], at(n), state);
        env.mock.fail_next(method::OPEN_SSH_TERMINAL, BackendError::Manager(failure));
        let id = env.connect_and_wait(n).await;
        let view = env.view(&id);
        assert!(matches!(view.status, SessionStatus::Failed { .. }), "{view:?}");
        assert!(view.can_reconnect);
        let issue = view.host_key.unwrap();
        assert_eq!(issue.action, action);
        assert_eq!(
            env.app.hosts().row(env.ids[n].to_string()).unwrap().status,
            HostStatus::HostKey { session: id.clone(), changed }
        );
        let hop = format!("{}-{}", ["web", "db", "cache"][(n + 1) % 3], n + 1);
        assert_eq!(
            (issue.hop.clone(), issue.host.clone(), issue.port, issue.fingerprint.clone()),
            (hop, at(n).host, 22, fp(&key(1)))
        );
        assert!(!issue.state.is_empty());
        ids.push((id, issue));
    }
    assert_eq!(
        ids[3].1.known[0],
        KnownKeyView {
            fingerprint: fp(&other),
            source: "Rokan".into(),
        }
    );
    assert_eq!(ids[3].1.known[1].source, file.display().to_string());
    assert!(ids.iter().map(|(_, issue)| issue.issue).collect::<std::collections::BTreeSet<_>>().len() == 5);

    let calls = || calls_of(&env, method::RESOLVE_HOST_KEY);
    assert!(env.sessions.resolve_host_key(ids[4].0.clone(), ids[4].1.issue).await.is_err());
    assert_eq!(calls(), 0);

    let (id, issue) = ids[2].clone();
    env.mock.add_host_key(at(2), key(4));
    assert!(env.sessions.resolve_host_key(id.clone(), issue.issue).await.is_err());
    assert_eq!(calls(), 1);
    let recorded = env.mock.host_key_calls().pop().unwrap();
    assert_eq!((recorded.connection, recorded.revision, recorded.endpoint), (env.ids[2], 1, at(2)));
    assert_eq!((recorded.key, recorded.seen, recorded.shown), (key(1), TrustKind::Mismatch, vec![fp(&other)]));
    let refreshed = env.view(&id).host_key.unwrap();
    assert_ne!(refreshed.issue, issue.issue);
    assert_eq!(refreshed.action, Some(HostKeyAction::Replace));
    assert_eq!(refreshed.known.iter().map(|k| k.fingerprint.clone()).collect::<Vec<_>>(), [fp(&key(4))]);
    assert!(env.sessions.resolve_host_key(id.clone(), issue.issue).await.is_err());
    assert_eq!(calls(), 1);

    env.sessions.resolve_host_key(id.clone(), refreshed.issue).await.unwrap();
    env.settle().await;
    let view = env.view(&id);
    assert_eq!((view.status, view.generation, view.host_key), (SessionStatus::Connected, 2, None));
    assert_eq!(env.mock.trusted_host_keys(at(2)).await.unwrap(), [key(1)]);

    let (trust, issue) = ids[1].clone();
    env.sessions.resolve_host_key(trust.clone(), issue.issue).await.unwrap();
    assert_eq!(env.mock.host_key_calls().pop().unwrap().seen, TrustKind::CertAuthorityOnly);
    let (unknown, issue) = ids[0].clone();
    env.sessions.resolve_host_key(unknown, issue.issue).await.unwrap();
    let recorded = env.mock.host_key_calls().pop().unwrap();
    assert_eq!((recorded.seen, recorded.shown), (TrustKind::Unknown, vec![]));
    env.settle().await;

    let opens = opens(&env.mock) as u32;
    let failure = host_key_failure_at(env.ids[2], at(2), TrustState::Unknown);
    env.mock.emit_session(opens - 3, SessionEvent::ReconnectFailed(failure));
    env.settle().await;
    let view = env.view(&id);
    assert!(matches!(view.status, SessionStatus::Failed { .. }), "{view:?}");
    assert!(view.can_reconnect);
    assert_eq!(view.host_key.unwrap().action, None);
    env.reconnect(&id).await;
    assert!(env.mock.links().iter().all(|link| link.reconnects() == 0));
    assert_eq!((env.view(&id).generation, env.view(&id).status), (3, SessionStatus::Connected));
}

#[tokio::test]
async fn host_key_issue_lifecycle() {
    use rokan_core::connections::ConnectionError;
    use rokan_core::ssh::AuthError;
    use rokan_core::ssh::ConnectError;
    let env = env().await;
    let hop = env.ids[0];
    let mismatch = || SessionEvent::ReconnectFailed(rokan_mismatch(hop));
    let id = env.connect_and_wait(0).await;
    let emit = |event| {
        env.mock.emit_session(0, event);
    };
    let action = |env: &Env| env.view(&id).host_key.map(|issue| issue.action);

    emit(mismatch());
    env.settle().await;
    assert_eq!(action(&env), Some(Some(HostKeyAction::Replace)));
    emit(SessionEvent::Reconnecting {
        attempt: 0,
        delay: Duration::ZERO,
    });
    env.settle().await;
    assert_eq!(action(&env), None);

    emit(mismatch());
    env.settle().await;
    assert_eq!(action(&env), Some(Some(HostKeyAction::Replace)));
    let auth = ManagerError::Connect(ConnectError::Auth {
        hop: 0,
        error: AuthError::Cancelled,
    });
    emit(SessionEvent::ReconnectFailed(auth));
    env.settle().await;
    assert_eq!(action(&env), None);

    emit(SessionEvent::ReconnectFailed(host_key_failure(hop, TrustState::Unknown)));
    env.settle().await;
    let view = env.view(&id);
    assert_eq!(view.host_key.unwrap().action, None);
    assert!(view.can_reconnect);
    let issue = env.view(&id).host_key.unwrap().issue;
    assert!(env.sessions.resolve_host_key(id.clone(), issue).await.is_err());
    let failure = rokan_mismatch(hop);
    env.mock.fail_next(method::OPEN_SSH_TERMINAL, BackendError::Manager(failure));
    env.reconnect(&id).await;
    assert_eq!(env.mock.links()[0].reconnects(), 0);
    let view = env.view(&id);
    assert_eq!(view.generation, 2);
    let issue = view.host_key.unwrap();
    assert_eq!(issue.action, Some(HostKeyAction::Replace));

    let changed = BackendError::Manager(ManagerError::Profile(ConnectionError::RouteChanged));
    env.mock.fail_next(method::RESOLVE_HOST_KEY, changed);
    assert!(env.sessions.resolve_host_key(id.clone(), issue.issue).await.is_err());
    assert_eq!(env.view(&id).host_key, None);
}

#[tokio::test]
async fn a_moved_pane_takes_the_side_of_its_tab_and_keeps_its_session() {
    let env = env().await;
    let a = env.connect(0);
    let b = env.sessions.split(a.clone(), Axis::Horizontal, true).unwrap();
    let c = env.sessions.split(b.clone(), Axis::Vertical, true).unwrap();
    env.settle().await;
    let terminal = env.terminal(&c);
    let h = |first, second| split(Axis::Horizontal, 0.5, first, second);
    let v = |first, second| split(Axis::Vertical, 0.5, first, second);
    let layout = || env.sessions.state().tabs[0].layout.clone();

    assert_eq!(layout(), h(v(leaf(&c), leaf(&b)), leaf(&a)));
    env.sessions.focus(a.clone());
    env.sessions.move_pane(c.clone(), Axis::Horizontal, true).unwrap();
    assert_eq!(layout(), h(leaf(&c), h(leaf(&b), leaf(&a))));
    assert_eq!(env.sessions.state().tabs[0].focused, c);
    env.sessions.move_pane(a.clone(), Axis::Vertical, false).unwrap();
    assert_eq!(layout(), v(h(leaf(&c), leaf(&b)), leaf(&a)));
    env.sessions.set_ratio(env.sessions.state().tabs[0].id.clone(), vec![], 0.7).unwrap();
    env.sessions.move_pane(a.clone(), Axis::Vertical, false).unwrap();
    assert_eq!(layout(), split(Axis::Vertical, 0.7, h(leaf(&c), leaf(&b)), leaf(&a)));
    env.sessions.move_pane(b.clone(), Axis::Horizontal, false).unwrap();
    assert_eq!(layout(), h(split(Axis::Vertical, 0.7, leaf(&c), leaf(&a)), leaf(&b)));
    assert!(env.sessions.move_pane("nope".into(), Axis::Vertical, true).is_err());

    let single = env.sessions.open_local();
    env.sessions.move_pane(single.clone(), Axis::Vertical, true).unwrap();
    assert_eq!(env.sessions.state().tabs[1].layout, leaf(&single));

    env.settle().await;
    assert!(Arc::ptr_eq(&terminal, &env.terminal(&c)));
    assert_eq!(env.view(&c).generation, 1);
    assert_eq!(opens(&env.mock), 3);
    assert!(env.mock.links().iter().all(|link| link.closes() == 0));
}

#[tokio::test]
async fn a_pane_moved_to_a_new_tab_opens_beside_its_tab_and_keeps_its_session() {
    let env = env().await;
    let a = env.connect(0);
    let b = env.sessions.split(a.clone(), Axis::Horizontal, false).unwrap();
    let other = env.sessions.open_local();
    env.settle().await;
    let terminal = env.terminal(&b);

    env.sessions.move_to_new_tab(b.clone()).unwrap();
    let state = env.sessions.state();
    assert_eq!(state.tabs.len(), 3);
    assert_eq!((state.tabs[0].layout.clone(), state.tabs[0].focused.clone()), (leaf(&a), a.clone()));
    assert_eq!((state.tabs[1].layout.clone(), state.tabs[1].focused.clone()), (leaf(&b), b.clone()));
    assert_eq!(state.tabs[2].layout, leaf(&other));
    assert_eq!(state.active.as_ref(), Some(&state.tabs[1].id));

    env.sessions.move_to_new_tab(b.clone()).unwrap();
    assert_eq!(env.sessions.state().tabs.len(), 3);
    assert!(env.sessions.move_to_new_tab("nope".into()).is_err());

    env.settle().await;
    assert!(Arc::ptr_eq(&terminal, &env.terminal(&b)));
    assert_eq!(env.view(&b).generation, 1);
    assert_eq!(opens(&env.mock), 2);
    assert!(env.mock.links().iter().all(|link| link.closes() == 0));
}

#[tokio::test]
async fn split_and_close() {
    let env = env().await;
    let a = env.connect(0);
    let b = env.sessions.split(a.clone(), Axis::Horizontal, false).unwrap();
    let c = env.sessions.split(b.clone(), Axis::Vertical, false).unwrap();
    assert!(env.sessions.split("nope".into(), Axis::Vertical, false).is_err());
    env.settle().await;
    let tab = env.sessions.state().tabs[0].clone();
    assert_eq!(
        tab.layout,
        split(Axis::Horizontal, 0.5, leaf(&a), split(Axis::Vertical, 0.5, leaf(&b), leaf(&c)))
    );
    assert_eq!(tab.focused, c);
    assert_eq!(env.sessions.state().focused.as_ref(), Some(&c));
    assert_eq!(tab.leaves, [&a, &b, &c].map(String::as_str));
    for (from, forward, to) in [(&a, true, &b), (&b, true, &c), (&c, true, &a), (&a, false, &c), (&c, false, &b)] {
        assert_eq!(&env.sessions.neighbour(from.clone(), forward), to);
    }
    assert_eq!(env.sessions.neighbour("missing".into(), false), "missing");
    assert_eq!(env.sessions.state().sessions.len(), 3);

    assert!(env.sessions.set_ratio(tab.id.clone(), vec![], f32::NAN).is_err());
    assert!(env.sessions.set_ratio(tab.id.clone(), vec![0], 0.5).is_err());
    assert!(env.sessions.set_ratio("nope".into(), vec![], 0.5).is_err());
    env.sessions.set_ratio(tab.id.clone(), vec![], 1.5).unwrap();
    env.sessions.set_ratio(tab.id.clone(), vec![1], 0.01).unwrap();
    assert_eq!(
        env.sessions.state().tabs[0].layout,
        split(Axis::Horizontal, 0.9, leaf(&a), split(Axis::Vertical, 0.1, leaf(&b), leaf(&c)))
    );

    env.sessions.close_session(b.clone());
    assert_eq!(env.sessions.state().tabs[0].layout, split(Axis::Horizontal, 0.9, leaf(&a), leaf(&c)));
    assert!(env.sessions.terminal(&b).is_none());
    env.settle().await;
    let links = env.mock.links();
    assert_eq!(links.iter().map(|link| link.closes()).collect::<Vec<_>>(), [0, 1, 0]);
    env.post(&a, 1, TermEvent::Bell);
    env.settle().await;
    assert!(env.view(&a).notice.is_some());
    env.sessions.close_session(c.clone());
    assert!(env.view(&a).notice.is_none());
    assert_eq!(env.sessions.state().tabs[0].layout, leaf(&a));
    assert_eq!(env.sessions.state().tabs[0].focused, a);
    env.sessions.close_session(a.clone());
    let state = env.sessions.state();
    assert!(state.tabs.is_empty() && state.sessions.is_empty() && state.active.is_none());
    env.settle().await;
    assert_eq!(links.iter().map(|link| link.closes()).collect::<Vec<_>>(), [1, 1, 1]);
}

#[tokio::test]
async fn tabs_cycle_and_close() {
    let env = env().await;
    let a = env.connect(0);
    let local = env.sessions.open_local();
    let copy = env.sessions.duplicate(a.clone()).unwrap();
    env.settle().await;
    let state = env.sessions.state();
    let tabs: Vec<String> = state.tabs.iter().map(|tab| tab.focused.clone()).collect();
    assert_eq!(tabs, [a.clone(), copy.clone(), local.clone()]);
    assert_eq!(env.view(&copy).target, env.view(&a).target);
    assert_eq!(env.view(&local).target, SessionTarget::Local);
    assert_eq!(env.view(&local).title, "Local");
    let ids: Vec<String> = state.tabs.iter().map(|tab| tab.id.clone()).collect();
    assert_eq!(state.active.as_ref(), Some(&ids[1]));

    for (action, index) in [("next", 2), ("wrap", 0), ("previous", 2), ("select", 1)] {
        let id = &tabs[index];
        env.terminal(id).feed(b"\x07");
        env.settle().await;
        assert!(env.view(id).notice.is_some(), "{action}");
        match action {
            "select" => env.sessions.select_tab(ids[index].clone()),
            "previous" => env.sessions.previous_tab(),
            _ => env.sessions.next_tab(),
        }
        assert_eq!(env.sessions.state().active.as_ref(), Some(&ids[index]), "{action}");
        assert!(env.view(id).notice.is_none(), "{action}");
    }
    env.post(&local, 1, TermEvent::Bell);
    env.settle().await;
    env.sessions.close_tab(ids[1].clone());
    assert!(env.view(&local).notice.is_none());
    let state = env.sessions.state();
    assert_eq!(state.active.as_ref(), Some(&ids[2]));
    assert_eq!(state.sessions.len(), 2);
    assert!(env.sessions.duplicate("nope".into()).is_err());
}

#[tokio::test]
async fn clipboard_respects_setting_and_session() {
    let (env, id) = connected().await;
    let osc52 = b"\x1b]52;c;aGVsbG8=\x07";
    env.terminal(&id).feed(osc52);
    env.settle().await;
    assert_eq!(env.rec.clipboard(), [(id.clone(), 1, "hello".to_owned())]);
    assert!(env.sessions.accept_clipboard(id.clone(), 1));
    assert!(!env.sessions.accept_clipboard(id.clone(), 2));
    env.app.settings().set_osc52_write(false).await.unwrap();
    assert!(!env.sessions.accept_clipboard(id.clone(), 1));
    env.terminal(&id).feed(osc52);
    env.settle().await;
    assert_eq!(env.rec.clipboard().len(), 1);
    env.app.settings().set_osc52_write(true).await.unwrap();

    let terminal = env.terminal(&id);
    terminal.feed(osc52);
    env.sessions.close_session(id.clone());
    env.settle().await;
    assert_eq!(env.rec.clipboard().len(), 1);
    assert!(!env.sessions.accept_clipboard(id, 1));

    let id = env.connect_and_wait(1).await;
    env.emit(1, SessionEvent::Exited(None)).await;
    env.reconnect(&id).await;
    assert!(!env.sessions.accept_clipboard(id.clone(), 1));
    assert!(env.sessions.accept_clipboard(id, 2));
}

#[tokio::test]
async fn the_last_clipboard_write_wins_across_sessions() {
    let (env, a, b) = two_sessions_a_focused().await;
    for (id, text) in [(&a, "a1"), (&b, "b1"), (&a, "a2")] {
        env.post(id, 1, TermEvent::ClipboardStore(text.into()));
    }
    env.settle().await;
    assert_eq!(env.rec.clipboard().last(), Some(&(a.clone(), 1, "a2".to_owned())));
    env.post(&b, 1, TermEvent::ClipboardStore("b2".into()));
    env.settle().await;
    assert_eq!(env.rec.clipboard().last(), Some(&(b, 1, "b2".to_owned())));
}

#[tokio::test]
async fn theme_palette_paths() {
    let mock = MockBackend::new(MockScenario::Populated { connections: 1, groups: 0 });
    mock.set_user_themes(vec![ThemeFile {
        name: "ocean".into(),
        bytes: Some(br##"{"format":1,"name":"Ocean","terminal":{"background":"#102030"}}"##.to_vec()),
    }]);
    let env = env_with(mock).await;
    let open = env.connect_and_wait(0).await;
    assert_ne!(background(&env.terminal(&open)), 0x102030);
    env.app.settings().set_theme("ocean".into()).await.unwrap();
    let local = env.sessions.open_local();
    env.settle().await;
    assert_eq!(background(&env.terminal(&local)), 0x102030);
    assert_eq!(background(&env.terminal(&open)), 0x102030);
    env.emit(0, SessionEvent::Exited(Some(0))).await;
    env.reconnect(&open).await;
    assert_eq!(env.view(&open).generation, 2);
    assert_eq!(background(&env.terminal(&open)), 0x102030);
}

#[tokio::test]
async fn title_overrides_tab_name() {
    let env = env().await;
    let id = env.sessions.connect_with(env.ids[0].to_string(), None, Some("web @ db-1".into()));
    assert_eq!(env.sessions.state().tabs[0].title, "web @ db-1");
    env.settle().await;
    env.terminal(&id).feed(b"\x1b]0;vim\x07");
    env.settle().await;
    assert_eq!(env.sessions.state().tabs[0].title, "web @ db-1");
    assert_eq!(env.view(&id).title, "vim");
    let ssh = env.sessions.duplicate(id).unwrap();
    let local = env.sessions.open_local();
    env.settle().await;
    env.terminal(&ssh).feed(b"\x1b]0;vim\x07");
    env.terminal(&local).feed(b"\x1b]0;top\x07");
    env.settle().await;
    assert_eq!((env.view(&ssh).title.as_str(), env.view(&local).title.as_str()), ("vim", "top"));
    let titles: Vec<_> = env.sessions.state().tabs.into_iter().map(|tab| tab.title).collect();
    assert_eq!(titles, ["web @ db-1", "db-1", "Local · top"]);
}

#[tokio::test]
async fn a_local_tab_leaves_out_its_user_and_computer() {
    let home = ["/Users/me".to_owned()];
    for (title, want) in [
        ("me@Mac-mini:~", "~"),
        ("me@mac-mini.local: ~/Desktop", "~/Desktop"),
        ("me@Mac-mini:/Users/me/src", "~/src"),
        ("me@Mac-mini:~/Desktop/work/rokan", "…/rokan"),
        ("me@Mac-mini:~/Desktop/work/", "~/Desktop/work/"),
        ("me@Mac-mini:vim notes/a-long-name.txt", "vim notes/a-long-name.txt"),
        (r"C:\Windows\System32\cmd.exe", r"…\cmd.exe"),
        ("/usr/bin/python3 /tmp/build.py", "/usr/bin/python3 /tmp/build.py"),
        ("vim", "vim"),
        ("me@Mac-mini:", "me@Mac-mini:"),
        ("me@server:~", "me@server:~"),
        ("root@Mac-mini:~", "root@Mac-mini:~"),
    ] {
        assert_eq!(local_title(title, "me", "Mac-mini.lan", &home), want, "{title}");
    }

    let env = env().await;
    let id = env.sessions.open_local();
    env.settle().await;
    let tab = || env.sessions.state().tabs.remove(0);
    assert_eq!((tab().title, tab().help), ("Local".to_owned(), "Local".to_owned()));
    env.post(&id, 1, TermEvent::Title("me@server:~".into()));
    env.settle().await;
    assert_eq!((tab().title, tab().help), ("Local · me@server:~".to_owned(), "me@server:~".to_owned()));
}

#[tokio::test]
async fn connect_with_rejects_invalid_startup_before_opening() {
    let env = env().await;
    for line in ["first\rsecond".into(), "x".repeat(1025)] {
        assert!(env.sessions.connect_with(env.ids[0].to_string(), Some(line), None).is_empty());
    }
    assert!(env.sessions.state().tabs.is_empty());
    assert_eq!(opens(&env.mock), 0);
}

#[tokio::test]
async fn startup_once_opens_a_fresh_shell_and_is_not_replayed_on_reopen() {
    let env = keeping_env(1).await;
    let id = env.sessions.connect_with(env.ids[0].to_string(), Some("second".into()), None);
    env.settle().await;
    assert_eq!(news(&env).len(), 1);
    assert_eq!(sent(&env, &id), b"second\r");
    env.emit(0, SessionEvent::Exited(Some(0))).await;
    env.reconnect(&id).await;
    assert_eq!(env.view(&id).generation, 2);
    assert!(sent(&env, &id).is_empty());
}

#[tokio::test]
async fn osc_titles_and_notifications_filter_hidden_characters() {
    let (env, id, b) = two_sessions_a_focused().await;
    let terminal = env.terminal(&id);
    terminal.feed("\x1b]2;a\u{202e}b\u{2028}c\x07".as_bytes());
    env.settle().await;
    assert_eq!(env.view(&id).title, "abc");
    terminal.feed("\x1b]2;\u{202e}\u{2028}\x07".as_bytes());
    env.settle().await;
    assert_eq!(env.view(&id).title, "db-1");
    env.post(&id, 1, TermEvent::Title("a\u{1b}[31mb".into()));
    env.settle().await;
    assert_eq!(env.view(&id).title, "a[31mb");
    env.post(&id, 1, TermEvent::Title("x".repeat(300)));
    env.settle().await;
    assert_eq!(env.view(&id).title.chars().count(), 256);
    env.post(&id, 1, TermEvent::ResetTitle);
    env.settle().await;
    assert_eq!(env.view(&id).title, "db-1");
    env.post(&id, 1, TermEvent::Title("t".into()));
    env.post(&id, 1, TermEvent::Title("\u{7}".into()));
    env.settle().await;
    assert_eq!(env.view(&id).title, "db-1");
    env.terminal(&id).feed(b"\x1b]0;remote\x07");
    env.settle().await;
    assert_eq!(env.view(&id).title, "remote");
    env.terminal(&b).feed("\x1b]777;notify; C\u{2066}I ; a\u{202e}b\u{2028}c \x07".as_bytes());
    env.settle().await;
    let notice = env.view(&b).notice.unwrap();
    assert_eq!(notice.body, "abc");
    assert_eq!(notice.title.as_deref(), Some("CI"));
}

#[tokio::test]
async fn system_woke_reconnects() {
    let env = env().await;
    let a = env.connect(0);
    let b = env.connect(1);
    let local = env.sessions.open_local();
    let c = env.connect_and_wait(2).await;
    env.mock.emit_session(0, SessionEvent::Disconnected(Disconnect::Local));
    env.emit(1, SessionEvent::Disconnected(Disconnect::Io("reset".into()))).await;
    env.sessions.system_woke();
    let reconnects: Vec<u32> = env.mock.links().iter().map(|link| link.reconnects()).collect();
    assert_eq!(reconnects, [1, 1, 0, 0]);
    assert_eq!(env.view(&c).status, SessionStatus::Connected);
    assert_eq!(env.view(&local).status, SessionStatus::Connected);
    assert!(matches!(env.view(&a).status, SessionStatus::Disconnected { .. }));
    assert!(matches!(env.view(&b).status, SessionStatus::Disconnected { .. }));
}

#[test]
fn link_policy_cases() {
    let open = |url: &str| LinkPolicy::Open { url: url.into() };
    for url in [
        "https://a",
        "HTTP://a",
        "https://u@[::1]:8443/x",
        "http://a.b-c.d:80/p?q#f",
        "https://u:p@x@host",
    ] {
        assert_eq!(link_policy(url.into()), open(url), "{url}");
    }
    for url in [
        "http://",
        "http://exa mple.com",
        "https://a\u{7}b",
        "https://@",
        "https://[bad",
        "https://[::1",
        "https://[nothex]",
        "https://a:0",
        "https://a:99999",
        "https://a:",
        "https://a_b",
        "https:a",
        "not a url",
        "1http://a",
        "nocolon",
        ":x",
    ] {
        assert_eq!(link_policy(url.into()), LinkPolicy::Refuse, "{url}");
    }
    assert_eq!(
        link_policy("SSH://a".into()),
        LinkPolicy::Confirm {
            url: "SSH://a".into(),
            scheme: "ssh".into()
        }
    );
    assert_eq!(
        link_policy("file:///etc/passwd".into()),
        LinkPolicy::Confirm {
            url: "file:///etc/passwd".into(),
            scheme: "file".into()
        }
    );
}

#[test]
fn status_text_cases() {
    let cases = [
        (SessionStatus::Connecting, "Connecting"),
        (SessionStatus::Connected, "Connected"),
        (
            SessionStatus::Disconnected {
                reason: "Network error".into(),
            },
            "Disconnected · Network error",
        ),
        (SessionStatus::Reconnecting { attempt: 3, in_secs: 5 }, "Reconnecting in 5 s · attempt 3"),
        (SessionStatus::Failed { message: "Refused".into() }, "Failed · Refused"),
        (exit_status(Some(0)), "Exited · code 0"),
        (exit_status(None), "Exited"),
        (
            SessionStatus::Exited {
                code: Some(1),
                agent_removed: true,
            },
            "Session ended: agent uninstalled",
        ),
    ];
    for (status, english) in cases {
        let text = status_text(&status);
        crate::i18n::tests::assert_complete(&text);
        assert_eq!(text.render("en"), english);
    }
}

#[test]
fn the_dot_and_its_text_follow_one_order() {
    use SessionDot::*;
    let connected = SessionStatus::Connected;
    let failed = SessionStatus::Failed { message: "x".into() };
    let retrying = SessionStatus::Reconnecting { attempt: 1, in_secs: 2 };
    for (status, hidden, notice, result, dot, text) in [
        (SessionStatus::Connecting, true, false, Quiet, Hidden, None),
        (SessionStatus::Connecting, false, true, Quiet, Busy, Some("Connecting")),
        (retrying, false, true, Failed, Busy, Some("Reconnecting in 2 s · attempt 1")),
        (failed, false, true, Quiet, Alert, Some("Failed · x")),
        (connected.clone(), false, true, Succeeded, Alert, Some("ding")),
        (exit_status(Some(0)), false, true, Quiet, Alert, Some("ding")),
        (exit_status(Some(0)), false, false, Failed, Ended, Some("Exited · code 0")),
        (connected.clone(), false, false, Succeeded, Succeeded, Some("Command succeeded")),
        (connected.clone(), false, false, Failed, Failed, Some("Command failed")),
        (connected.clone(), false, false, Finished, Finished, Some("Command ended")),
        (connected.clone(), false, false, Output, Output, None),
        (connected, false, false, Quiet, Quiet, None),
    ] {
        let shown = view::shown(&status, hidden, notice.then_some("ding"), result, "en");
        assert_eq!((shown.0, shown.1.as_deref()), (dot, text), "{status:?} {hidden} {notice} {result:?}");
    }
}

#[test]
fn a_folder_shows_the_home_as_a_tilde() {
    let local = |home: &str| vec![home.to_owned()];
    for (path, homes, windows, want) in [
        ("/root/app", homes("root"), false, "~/app"),
        ("/home/deploy", homes("deploy"), false, "~"),
        ("/Users/deploy/src", homes("deploy"), false, "~/src"),
        ("/home/deployer/x", homes("deploy"), false, "/home/deployer/x"),
        ("/root/app", homes(""), false, "/root/app"),
        ("/root/app", local(""), false, "/root/app"),
        (r"c:\Users\Me\x", local(r"C:\Users\me"), true, r"~\x"),
        (r"C:\Users\Media", local(r"C:\Users\me"), true, r"C:\Users\Media"),
    ] {
        assert_eq!(folder(path, &homes, windows), want, "{path}");
    }
}

#[test]
fn a_bell_tells_its_age_in_one_unit() {
    const NOW: i64 = 1_800_000_000;
    crate::testing::set_clock(1_800_000_000_000);
    for (ago, want) in [(10, "1 min"), (150, "2 min"), (3_600, "1 h"), (7_300, "2 h"), (86_400, "1 d")] {
        assert_eq!(bell_age(NOW - ago), format!("Bell · {want} ago"));
    }
}

#[tokio::test]
async fn a_tab_shows_its_most_urgent_pane() {
    let (env, a, b) = two_sessions_a_focused().await;
    let c = env.sessions.split(a.clone(), Axis::Horizontal, false).unwrap();
    env.settle().await;
    env.sessions.focus(a.clone());
    let tab = || env.sessions.state().tabs.into_iter().find(|tab| tab.leaves.contains(&a)).unwrap();
    env.post(&a, 1, TermEvent::Title("vim".into()));
    env.settle().await;
    assert_eq!((tab().dot, tab().status_text, tab().help), (Some(SessionDot::Quiet), None, "db-1\nvim".into()));
    env.post(&c, 1, notify("done"));
    env.settle().await;
    assert_eq!((tab().dot, tab().help), (Some(SessionDot::Alert), "db-1\nvim\ndone".into()));
    env.emit(0, SessionEvent::Exited(Some(0))).await;
    assert_eq!(tab().status_text.as_deref(), Some("done"));
    env.emit(2, SessionEvent::Disconnected(Disconnect::KeepaliveTimeout)).await;
    assert_eq!(tab().status_text, env.view(&c).status_text);
    assert!(tab().status_text.unwrap().starts_with("Disconnected"));
    assert_eq!((env.view(&a).panes, env.view(&b).panes), (Some(2), None));
    env.sessions.open_local();
    env.settle().await;
    let local = env.sessions.state().tabs.pop().unwrap();
    assert_eq!((local.dot, local.status_text), (None, None));
}

#[tokio::test]
async fn shared_input_offers_connected_sessions_by_server_and_place() {
    let env = env().await;
    let (a, b, c) = (env.connect(0), env.connect(0), env.connect(1));
    let local = env.sessions.open_local();
    env.settle().await;
    env.sessions
        .connect_with(env.ids[2].to_string(), Some("docker exec -it web sh".into()), Some("web".into()));
    env.settle().await;
    env.emit(3, SessionEvent::Disconnected(Disconnect::KeepaliveTimeout)).await;
    env.post(&a, 1, TermEvent::Title("vim".into()));
    env.settle().await;
    let choices = || env.sessions.state().sync_choices;
    let rows: Vec<_> = choices()
        .into_iter()
        .map(|row| (row.session, row.name, row.detail, row.local, row.chosen))
        .collect();
    let title = env.view(&local).title;
    let row = |id: &String, name: &str, detail: &str, remote: bool| (id.clone(), name.to_owned(), detail.to_owned(), !remote, remote);
    assert_eq!(
        rows,
        [
            row(&a, "db-1 · Tab 1, pane 1", "root@10.0.0.1:22", true),
            row(&b, "db-1 · Tab 2, pane 1", "root@10.0.0.1:22", true),
            row(&c, "cache-2", "root@10.0.0.2:22", true),
            row(&local, "Local", &title, false),
        ]
    );
    assert!(env.sessions.set_sync_targets([(local.clone(), env.view(&local).sync_target())].into()));
    let chosen: Vec<_> = choices().into_iter().filter(|row| row.chosen).map(|row| (row.session, row.target)).collect();
    assert_eq!(chosen, [(local.clone(), env.view(&local).sync_target())]);
    let tabs: Vec<bool> = env.sessions.state().tabs.iter().map(|tab| tab.receiving).collect();
    assert_eq!(tabs, [false, false, false, true, false]);
}

#[tokio::test]
async fn terminal_handle_round_trip() {
    let env = env().await;
    let id = env.sessions.open_local();
    env.settle().await;
    let terminal = env.terminal(&id);
    let before = Arc::strong_count(&terminal);
    let handle = env.sessions.terminal_handle(id.clone()).unwrap();
    assert_eq!(Arc::strong_count(&terminal), before + 1);
    let t = handle as usize as *mut rokan_term::ffi::RokanTerm;
    assert_eq!(t.cast_const(), Arc::as_ptr(&terminal));
    let frame = unsafe { rokan_term::ffi::rokan_term_acquire(t) };
    assert!(!frame.is_null());
    unsafe { rokan_term::ffi::rokan_frame_release(frame) };
    unsafe { rokan_term::ffi::rokan_term_release(t) };
    assert_eq!(Arc::strong_count(&terminal), before);
    assert_eq!(env.sessions.terminal_handle(Uuid::from_u128(u128::MAX).to_string()), None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn duplicate_races_close() {
    let env = env().await;
    for _ in 0..16 {
        env.sessions.open_local();
    }
    let source = env.sessions.open_local();
    env.settle().await;
    let sessions = env.sessions.clone();
    let keep = source.clone();
    let closer = std::thread::spawn(move || {
        for _ in 0..16 {
            let state = sessions.state();
            if let Some(tab) = state.tabs.iter().find(|tab| tab.focused != keep) {
                sessions.close_tab(tab.id.clone());
            }
        }
    });
    for _ in 0..16 {
        env.sessions.duplicate(source.clone()).unwrap();
    }
    closer.join().unwrap();
    let state = env.sessions.state();
    assert!(state.tabs.iter().any(|tab| tab.focused == source));
}

#[tokio::test]
async fn one_resolution_per_issue() {
    let env = env().await;
    let fail_open = || {
        env.mock.fail_next(
            method::OPEN_SSH_TERMINAL,
            BackendError::Manager(host_key_failure(env.ids[0], TrustState::Unknown)),
        )
    };
    fail_open();
    let id = env.connect_and_wait(0).await;
    let issue = env.view(&id).host_key.unwrap().issue;
    let gate = env.mock.gate(method::RESOLVE_HOST_KEY, 1);
    let first = tokio::spawn({
        let (sessions, id) = (env.sessions.clone(), id.clone());
        async move { sessions.resolve_host_key(id, issue).await }
    });
    gate.entered().await;
    assert!(env.sessions.resolve_host_key(id.clone(), issue).await.is_err());
    assert_eq!(env.mock.host_key_calls().len(), 1);
    gate.release();
    first.await.unwrap().unwrap();
    env.settle().await;
    let view = env.view(&id);
    assert_eq!((view.status, view.generation), (SessionStatus::Connected, 2));

    let second = Endpoint {
        host: "10.0.0.2".into(),
        port: 22,
    };
    let failure = host_key_failure_at(env.ids[1], second, TrustState::Unknown);
    env.mock.fail_next(method::OPEN_SSH_TERMINAL, BackendError::Manager(failure));
    let other = env.connect_and_wait(1).await;
    let issue = env.view(&other).host_key.unwrap().issue;
    env.mock.fail_next(method::RESOLVE_HOST_KEY, BackendError::Unavailable);
    assert!(env.sessions.resolve_host_key(other.clone(), issue).await.is_err());
    env.sessions.resolve_host_key(other, issue).await.unwrap();
    assert_eq!(env.mock.host_key_calls().len(), 3);
}

#[tokio::test]
async fn reconnect_retires_the_host_key_issue() {
    let (env, id) = connected().await;
    env.emit(0, SessionEvent::ReconnectFailed(rokan_mismatch(env.ids[0]))).await;
    let issue = env.view(&id).host_key.unwrap();
    assert_eq!(issue.action, Some(HostKeyAction::Replace));
    env.sessions.reconnect(id.clone()).unwrap();
    assert_eq!(env.view(&id).host_key, None);
    assert_eq!(env.mock.links()[0].reconnects(), 1);
    let stale = env.sessions.resolve_host_key(id.clone(), issue.issue).await;
    assert!(env.mock.host_key_calls().is_empty(), "{stale:?}");
    assert!(refused_with(stale.clone(), "host-key-issue-stale"), "{stale:?}");
}

#[tokio::test]
async fn reconnect_during_a_claimed_resolution() {
    let (env, id) = connected().await;
    env.mock.add_host_key(endpoint(), key(2));
    env.emit(0, SessionEvent::ReconnectFailed(rokan_mismatch(env.ids[0]))).await;
    let issue = env.view(&id).host_key.unwrap().issue;
    let gate = env.mock.gate(method::RESOLVE_HOST_KEY, 1);
    let resolving = tokio::spawn({
        let (sessions, id) = (env.sessions.clone(), id.clone());
        async move { sessions.resolve_host_key(id, issue).await }
    });
    within("resolve_host_key entering the backend", gate.entered()).await;
    env.sessions.reconnect(id.clone()).unwrap();
    gate.release();
    within("the claimed resolution finishing", resolving).await.unwrap().unwrap();
    env.settle().await;
    assert_eq!(env.mock.host_key_calls().len(), 1);
    assert_eq!(env.mock.trusted_host_keys(endpoint()).await.unwrap(), [key(1)]);
    assert_eq!(opens(&env.mock), 1);
    let view = env.view(&id);
    assert_eq!((view.generation, view.host_key), (1, None));
}

#[tokio::test]
async fn a_mismatch_refreshed_to_unknown_requires_a_new_prompt() {
    for (name, live) in [("open", false), ("reconnect", true)] {
        let env = env().await;
        if !live {
            env.mock.fail_next(method::OPEN_SSH_TERMINAL, BackendError::Manager(rokan_mismatch(env.ids[0])));
        }
        let id = env.connect_and_wait(0).await;
        if live {
            env.emit(0, SessionEvent::ReconnectFailed(rokan_mismatch(env.ids[0]))).await;
        }
        let issue = env.view(&id).host_key.unwrap();
        assert_eq!(issue.action, Some(HostKeyAction::Replace), "{name}");
        assert!(env.sessions.resolve_host_key(id.clone(), issue.issue).await.is_err(), "{name}");
        let refreshed = env.view(&id).host_key.unwrap();
        assert_eq!(refreshed.kind, HostKeyKind::Unknown, "{name}");
        if live {
            env.reconnect(&id).await;
            assert_eq!(env.mock.links()[0].reconnects(), 0, "{name}");
            assert_eq!(opens(&env.mock), 2, "{name}");
            assert_eq!(env.view(&id).generation, 2, "{name}");
        } else {
            assert_eq!(refreshed.action, None, "{name}");
            let refused = env.sessions.resolve_host_key(id.clone(), refreshed.issue).await;
            assert!(refused_with(refused.clone(), "host-key-no-action"), "{name}: {refused:?}");
            assert_eq!(env.mock.host_key_calls().len(), 1, "{name}");
        }
    }
}

#[tokio::test]
async fn declined_unknown_still_offers_trust() {
    let env = env().await;
    let prompts = env.app.prompts();
    env.mock.prompt_on_open(PromptStep::HostKey);
    let id = env.connect(0);
    within("the host key prompt", env.rec.until(|_| prompts.state().pending.len() == 1)).await;
    prompts.answer_host_key(prompts.state().pending[0].id, false).unwrap();
    env.settle().await;
    let issue = env.view(&id).host_key.unwrap();
    assert_eq!((issue.kind, issue.action), (HostKeyKind::Unknown, Some(HostKeyAction::Trust)));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn shutdown_waits_for_close_not_yet_scheduled() {
    let env = env().await;
    env.mock.set_close_delay(Duration::from_millis(300));
    let id = env.connect_and_wait(0).await;
    let link = env.mock.links()[0].clone();
    let (app, shutdown) = (env.app.clone(), Arc::new(Mutex::new(None)));
    let slot = shutdown.clone();
    let (entered, blocked) = std::sync::mpsc::channel();
    *env.sessions.inner.busy.waiting.lock().unwrap() = Some(entered.clone());
    let blocked = Mutex::new(blocked);
    *env.sessions.inner.pause.lock().unwrap() = Some(Arc::new(move || {
        let (app, link, returned) = (app.clone(), link.clone(), entered.clone());
        *slot.lock().unwrap() = Some(std::thread::spawn(move || {
            app.shutdown();
            let closes = link.closes();
            let _ = returned.send(());
            closes
        }));
        blocked
            .lock()
            .unwrap()
            .recv_timeout(Duration::from_secs(10))
            .expect("waiting for shutdown to reach the pending close or return");
    }));
    env.sessions.close_session(id);
    let closes_at_return = shutdown.lock().unwrap().take().unwrap().join().unwrap();
    assert_eq!(closes_at_return, 1);
}

fn targets(env: &Env, id: &str) -> Vec<String> {
    let terminals = env.sessions.inner.lock().sync_targets(id);
    let ids: Vec<String> = env.sessions.state().sessions.into_iter().map(|s| s.id).collect();
    terminals
        .iter()
        .map(|t| ids.iter().find(|id| Arc::ptr_eq(t, &env.terminal(id))).unwrap().clone())
        .collect()
}

impl SessionView {
    fn hidden(&self) -> bool {
        self.dot == SessionDot::Hidden
    }

    fn result(&self) -> Option<SessionDot> {
        Some(self.dot).filter(|dot| matches!(dot, SessionDot::Succeeded | SessionDot::Failed | SessionDot::Finished))
    }

    pub(crate) fn sync_target(&self) -> SyncTarget {
        SyncTarget {
            generation: self.generation,
            epoch: self.epoch,
        }
    }
}

fn broadcast(env: &Env, ids: &[&String]) {
    let targets = ids.iter().map(|id| ((*id).clone(), env.view(id).sync_target())).collect();
    assert!(env.sessions.set_sync_targets(targets));
}

fn receiving(env: &Env, id: &str) -> bool {
    env.view(id).receiving
}

fn disconnect(env: &Env, open: u32) {
    env.mock.emit_session(open, SessionEvent::Disconnected(Disconnect::KeepaliveTimeout));
}

async fn three_connected() -> (Env, String, String, String) {
    let env = env().await;
    let (a, b, c) = (env.connect(0), env.connect(1), env.connect(2));
    env.settle().await;
    (env, a, b, c)
}

#[tokio::test(start_paused = true)]
async fn broadcast_targets_are_applied_atomically() {
    let (env, a, b, c) = three_connected().await;
    let local = env.sessions.open_local();
    env.settle().await;
    let target = |id: &String| (id.clone(), env.view(id).sync_target());
    assert!(env.sessions.set_sync_targets([target(&a), target(&b)].into()));
    assert!(receiving(&env, &a) && receiving(&env, &b));
    assert!(!receiving(&env, &c) && !receiving(&env, &local));
    assert!(env.sessions.state().sync_input);
    let (id, mut stale) = target(&b);
    stale.generation += 1;
    assert!(!env.sessions.set_sync_targets([target(&c), (id, stale)].into()));
    assert!(receiving(&env, &a) && !receiving(&env, &c));
    assert!(env.sessions.set_sync_targets([target(&local), target(&c)].into()));
    assert!(receiving(&env, &local) && !receiving(&env, &a));
    assert!(env.sessions.state().sync_input);
    assert!(env.sessions.set_sync_targets(HashMap::new()));
    assert!(!env.sessions.state().sync_input);
    assert!(!receiving(&env, &local) && !receiving(&env, &c));
    broadcast(&env, &[&a, &b]);
    assert!(receiving(&env, &a) && receiving(&env, &b) && !receiving(&env, &c));
    env.sessions.close_all();
    assert!(!env.sessions.state().sync_input);
}

#[tokio::test(start_paused = true)]
async fn a_session_that_leaves_connected_stops_receiving_for_good() {
    let (env, a, b, c) = three_connected().await;
    let stale = env.view(&b).sync_target();
    broadcast(&env, &[&a, &b, &c]);

    disconnect(&env, 1);
    env.settle().await;
    assert!(!receiving(&env, &b));
    assert_eq!(targets(&env, &a), [c.as_str()]);
    assert!(targets(&env, &b).is_empty());

    env.emit(1, SessionEvent::Reconnected).await;
    assert_eq!(env.view(&b).status, SessionStatus::Connected);
    assert!(!receiving(&env, &b));

    assert!(!env.sessions.set_sync_targets([(b.clone(), stale.clone())].into()));
    env.sessions.set_receiving(b.clone(), stale, true);
    assert!(!receiving(&env, &b));
    assert!(receiving(&env, &a));
    env.sessions.set_receiving(b.clone(), env.view(&b).sync_target(), true);
    assert_eq!(targets(&env, &a), [b.clone(), c.clone()]);

    env.emit(2, SessionEvent::Exited(Some(1))).await;
    env.reconnect(&c).await;
    let view = env.view(&c);
    assert_eq!((view.status, view.generation), (SessionStatus::Connected, 2));
    assert!(!view.receiving);
}

#[tokio::test(start_paused = true)]
async fn set_receiving_needs_sharing_and_a_connected_session() {
    let env = env().await;
    assert!(
        !env.sessions
            .set_sync_targets([("missing".into(), SyncTarget { generation: 1, epoch: 1 })].into())
    );
    assert!(!env.sessions.state().sync_input);

    let (a, b) = (env.connect(0), env.connect(1));
    env.settle().await;
    env.sessions.set_receiving(a.clone(), env.view(&a).sync_target(), true);
    assert!(!receiving(&env, &a));

    broadcast(&env, &[&a, &b]);
    disconnect(&env, 1);
    env.settle().await;
    env.sessions.set_receiving(b.clone(), env.view(&b).sync_target(), true);
    assert!(!receiving(&env, &b));
}

#[tokio::test(start_paused = true)]
async fn sync_terminals_follow_receiving() {
    let env = env().await;
    let [a, b, c] = std::array::from_fn(|_| env.sessions.open_local());
    env.settle().await;
    broadcast(&env, &[&a, &b]);
    let peers = env.sessions.sync_terminals(a.clone());
    assert_eq!(peers.len(), 1);
    assert!(Arc::ptr_eq(&peers[0], &env.terminal(&b)));
    assert!(env.sessions.sync_terminals(c).is_empty());
    broadcast(&env, &[]);
    assert!(env.sessions.sync_terminals(a).is_empty());
}

#[tokio::test(start_paused = true)]
async fn sharing_retains_target_handles_until_released() {
    let env = env().await;
    let (a, b) = (env.connect(0), env.connect(1));
    env.settle().await;
    broadcast(&env, &[&a, &b]);
    assert!(receiving(&env, &a));
    assert!(receiving(&env, &b));
    assert_eq!(targets(&env, &a), [b.as_str()]);
    let terminal = env.terminal(&b);
    let before = Arc::strong_count(&terminal);
    let handles = env.sessions.sync_handles(a.clone());
    assert_eq!(handles.len(), 1);
    assert_eq!(Arc::strong_count(&terminal), before + 1);
    let t = handles[0] as usize as *mut rokan_term::ffi::RokanTerm;
    assert_eq!(t.cast_const(), Arc::as_ptr(&terminal));
    unsafe { rokan_term::ffi::rokan_term_release(t) };
    assert_eq!(Arc::strong_count(&terminal), before);
    broadcast(&env, &[]);
    assert!(!receiving(&env, &a));
    assert!(!receiving(&env, &b));
}

fn sent(env: &Env, id: &str) -> Vec<u8> {
    env.mock.take_outbound(id.parse().unwrap(), &env.terminal(id))
}

#[tokio::test(start_paused = true)]
async fn a_line_goes_to_the_focused_session_or_to_the_receiving_set() {
    let (env, a, b, c) = three_connected().await;
    env.terminal(&b).feed(b"\x1b[?2004h");
    sent(&env, &a);
    sent(&env, &b);

    assert_eq!(env.line(&a, "uname -a"), 1);
    assert_eq!(sent(&env, &a), b"uname -a\r");

    broadcast(&env, &[&a, &b]);
    assert_eq!(env.line(&a, "id"), 2);
    assert_eq!(sent(&env, &a), b"id\r");
    assert_eq!(sent(&env, &b), b"\x1b[200~id\x1b[201~\r");

    assert_eq!(env.line(&a, ""), 2);
    assert_eq!(sent(&env, &a), b"\r");
    assert_eq!(sent(&env, &b), b"\r");
    env.terminal(&b).feed(b"\x1b[?2004l");
    sent(&env, &c);
    broadcast(&env, &[&a, &b, &c]);
    env.sessions.set_receiving(b.clone(), env.view(&b).sync_target(), false);

    assert_eq!(env.line(&b, "id"), 2);
    assert_eq!(sent(&env, &a), b"id\r");
    assert_eq!(sent(&env, &c), b"id\r");

    broadcast(&env, &[]);
    assert_eq!(env.line(&b, "mark"), 1);
    assert_eq!(sent(&env, &b), b"mark\r");
}

#[tokio::test(start_paused = true)]
async fn a_line_goes_nowhere_without_a_connected_target() {
    let env = env().await;
    let (a, b, exited) = (env.connect(0), env.connect(1), env.connect(2));
    let local = env.sessions.open_local();
    env.settle().await;
    env.emit(2, SessionEvent::Exited(Some(0))).await;
    assert_eq!(env.view(&exited).status, exit_status(Some(0)));

    assert_eq!(env.line(&exited, "x"), 0);
    assert_eq!(env.line(&Uuid::from_u128(999).to_string(), "x"), 0);
    assert_eq!(env.line(&local, "x"), 1);

    broadcast(&env, &[&a, &b]);
    env.sessions.set_receiving(a.clone(), env.view(&a).sync_target(), false);
    env.sessions.set_receiving(b.clone(), env.view(&b).sync_target(), false);
    assert_eq!(env.line(&a, "x"), 0);

    env.sessions.set_receiving(a.clone(), env.view(&a).sync_target(), true);
    env.sessions.set_receiving(b.clone(), env.view(&b).sync_target(), true);
    env.sessions.close_session(b);
    assert_eq!(env.line(&a, "x"), 1);

    broadcast(&env, &[]);
    let gate = env.mock.gate(method::OPEN_SSH_TERMINAL, 4);
    let connecting = env.connect(0);
    within("the open entering the backend", gate.entered()).await;
    assert_eq!(env.view(&connecting).status, SessionStatus::Connecting);
    assert_eq!(env.line(&connecting, "x"), 0);
    broadcast(&env, &[&a]);
    for id in [&connecting, &local, &exited] {
        assert!(!receiving(&env, id) && targets(&env, id).is_empty(), "{id}");
    }
    env.sessions.set_receiving(local.clone(), env.view(&local).sync_target(), true);
    assert_eq!(targets(&env, &a), [local]);
    gate.release();
}

fn remote(connection: Uuid, connected: bool, epoch: u64, cwd: Option<&str>) -> Option<Remote> {
    Some(Remote {
        connection,
        connected,
        epoch,
        line: Some(Line(1)),
        cwd: cwd.map(str::to_owned),
        shell: Some(Shell {
            user: "root".into(),
            endpoint: endpoint(),
            encoding: "UTF-8".into(),
            route: Route(vec![(connection, 0)]),
        }),
    })
}

#[tokio::test]
async fn every_remote_change_reaches_files() {
    let env = env().await;
    let files = env.app.files();
    let id = env.connect_and_wait(0).await;
    let connection = env.ids[0];
    assert_eq!(files.remote(&id), remote(connection, true, 1, None));
    assert_eq!(cwd_after(&env, &id, "file://h/a").await.as_deref(), Some("/a"));
    assert_eq!(files.remote(&id), remote(connection, true, 1, Some("/a")));
    let second = env.sessions.split(id.clone(), Axis::Horizontal, false).unwrap();
    env.settle().await;
    assert_eq!(files.remote(&second), remote(connection, true, 1, None));

    disconnect(&env, 0);
    env.settle().await;
    assert_eq!(files.remote(&id), remote(connection, false, 1, None));
    env.mock.emit_session(
        0,
        SessionEvent::Reconnecting {
            attempt: 1,
            delay: Duration::from_secs(1),
        },
    );
    env.settle().await;
    assert_eq!(cwd_after(&env, &id, "file://h/b").await.as_deref(), Some("/b"));
    assert_eq!(files.remote(&id), remote(connection, false, 1, Some("/b")));
    assert_eq!(env.view(&id).epoch, 1);
    env.emit(0, SessionEvent::Reconnected).await;
    assert_eq!(files.remote(&id), remote(connection, true, 2, Some("/b")));
    assert_eq!(env.view(&id).epoch, 2);

    let seq = files.seq();
    env.post(&id, 1, TermEvent::Title("marker".into()));
    env.post(&id, 1, TermEvent::Bell);
    env.settle().await;
    assert_eq!(env.view(&id).title, "marker");
    assert_eq!(files.seq(), seq);

    let local = env.sessions.open_local();
    env.settle().await;
    assert_eq!(files.remote(&local), None);
    env.sessions.close_session(id.clone());
    env.settle().await;
    assert_eq!(files.remote(&id), None);
    assert_eq!(files.remote(&second), remote(connection, true, 1, None));
}

#[tokio::test]
async fn the_monitor_token_changes_only_across_a_gap() {
    let env = env().await;
    let token = || env.sessions.inner.lock().monitored.get(&env.ids[0]).map(|watched| watched.token);
    env.connect(0);
    env.settle().await;
    let first = token().unwrap();
    env.connect(0);
    env.settle().await;
    assert_eq!(token(), Some(first));
    env.mock.emit_session(0, SessionEvent::Disconnected(Disconnect::Local));
    env.settle().await;
    assert_eq!(token(), Some(first));
    env.mock.emit_session(1, SessionEvent::Disconnected(Disconnect::Local));
    env.settle().await;
    assert_eq!(token(), None);
    env.mock.emit_session(0, SessionEvent::Reconnected);
    env.mock.emit_session(1, SessionEvent::Reconnected);
    env.settle().await;
    let second = token().unwrap();
    assert_ne!(second, first);
}

#[tokio::test]
async fn the_latest_connected_session_gives_the_line() {
    let env = env().await;
    let connection = env.ids[0];
    let watched = |connection: Uuid| env.sessions.inner.lock().monitored.get(&connection).cloned();
    env.connect(0);
    env.settle().await;
    let a = env.mock.line(connection);
    let token = watched(connection).unwrap().token;
    assert_eq!(watched(connection), Some(Watched { token, line: a }));
    env.edit(0, &[(EditorField::Host, "new.example")]).await;
    env.connect(0);
    env.settle().await;
    let b = env.mock.line(connection);
    assert_ne!(a, b);
    assert_eq!(watched(connection), Some(Watched { token, line: b }));
    env.mock.emit_session(0, SessionEvent::Disconnected(Disconnect::Local));
    env.mock.emit_session(0, SessionEvent::Bound(Line(99)));
    env.mock.emit_session(0, SessionEvent::Reconnected);
    env.settle().await;
    assert_eq!(watched(connection), Some(Watched { token, line: Line(99) }));
    env.sessions.open_local();
    env.settle().await;
    assert_eq!(env.sessions.inner.lock().monitored.len(), 1);

    let gate = env.mock.gate(method::OPEN_SSH_TERMINAL, 3);
    let unbound = env.connect(1);
    within("the open entering the backend", gate.entered()).await;
    env.mock.emit_session(2, SessionEvent::Reconnected);
    until("the unbound session connected", || env.view(&unbound).status == SessionStatus::Connected).await;
    assert_eq!(watched(env.ids[1]), None);
    gate.release();
    env.settle().await;
    assert_eq!(watched(env.ids[1]).map(|watched| watched.line), Some(env.mock.line(env.ids[1])));
}

#[tokio::test]
async fn an_exit_or_a_failure_drops_the_line() {
    let env = env().await;
    let line = |id: &str| env.sessions.inner.lock().find(id).unwrap().line;
    let exited = env.connect(0);
    let failed = env.connect(1);
    env.settle().await;
    assert!(line(&exited).is_some() && line(&failed).is_some());
    env.mock.emit_session(0, SessionEvent::Exited(Some(0)));
    env.mock.emit_session(1, SessionEvent::Disconnected(Disconnect::Local));
    env.mock.emit_session(1, SessionEvent::ReconnectFailed(ManagerError::Locked));
    env.settle().await;
    assert_eq!((line(&exited), line(&failed)), (None, None));
}

#[tokio::test]
async fn a_reopened_session_starts_without_a_line() {
    let env = env().await;
    let line = |id: &str| env.sessions.inner.lock().find(id).unwrap().line;
    let monitored = || env.sessions.inner.lock().monitored.clone();
    let id = env.connect(0);
    env.settle().await;
    assert_eq!(env.view(&id).status, SessionStatus::Connected);
    let before = env.mock.line(env.ids[0]);
    assert_eq!(
        (line(&id), monitored().get(&env.ids[0]).map(|watched| watched.line)),
        (Some(before), Some(before))
    );
    let gate = env.mock.gate(method::OPEN_SSH_TERMINAL, 2);
    let mut fx = env.sessions.inner.effects();
    {
        let mut guard = env.sessions.inner.lock();
        let state = &mut *guard;
        let i = state.sessions.iter().position(|s| s.id.to_string() == id).unwrap();
        env.sessions.inner.reopen(state, i, &mut fx);
        state.recount(&mut fx);
    }
    env.sessions.inner.apply(fx);
    within("the reopen entering the backend", gate.entered()).await;
    assert_eq!(line(&id), None);
    env.mock.emit_session(1, SessionEvent::Reconnected);
    until("the reopened session connected", || env.view(&id).status == SessionStatus::Connected).await;
    assert_eq!(line(&id), None);
    assert!(monitored().is_empty());
    gate.release();
    env.settle().await;
    assert_eq!(monitored().get(&env.ids[0]).map(|watched| watched.line), Some(env.mock.line(env.ids[0])));
}

fn kept(count: u32) -> Vec<Kept> {
    (0..count)
        .map(|i| Kept {
            session: Uuid::from_u128(0x6b00 + u128::from(i)),
            created: 1_000 + u64::from(i),
            attached: 0,
        })
        .collect()
}

fn named(list: &[Kept]) -> Vec<Option<Uuid>> {
    list.iter().map(|kept| Some(kept.session)).collect()
}

async fn keeping_env(count: u32) -> Env {
    let env = env().await;
    env.mock.set_keep(env.ids[0], true);
    env.mock.set_kept(env.ids[0], kept(count));
    env
}

fn tab_names(env: &Env) -> Vec<Option<Uuid>> {
    let state = env.sessions.inner.lock();
    state.tabs.iter().map(|tab| state.session(tab.focused).and_then(|s| s.name)).collect()
}

fn name_of(env: &Env, id: &str) -> Option<Uuid> {
    env.sessions.inner.lock().find(id).and_then(|s| s.name)
}

fn calls_of(env: &Env, op: &str) -> usize {
    env.mock.calls().iter().filter(|call| *call == op).count()
}

fn attaches(env: &Env) -> Vec<Uuid> {
    let opens = env.mock.kept_opens().into_iter();
    opens.filter(|(_, open)| *open == Open::Attach).map(|(name, _)| name).collect()
}

fn news(env: &Env) -> Vec<Uuid> {
    let opens = env.mock.kept_opens().into_iter();
    opens.filter(|(_, open)| *open == Open::New).map(|(name, _)| name).collect()
}

fn session_ids(env: &Env) -> Vec<Uuid> {
    env.sessions.state().sessions.iter().map(|s| s.id.parse().unwrap()).collect()
}

#[tokio::test]
async fn a_connection_without_keep_opens_as_before() {
    let (env, id) = connected().await;
    broadcast(&env, &[&id]);
    let copy = env.sessions.duplicate(id.clone()).unwrap();
    let split = env.sessions.split(id.clone(), Axis::Horizontal, false).unwrap();
    env.settle().await;
    assert!(!receiving(&env, &copy) && !receiving(&env, &split));
    assert!(receiving(&env, &id));
    env.mock.emit_session(0, SessionEvent::Exited(Some(0)));
    env.emit(1, SessionEvent::Disconnected(Disconnect::Local)).await;
    env.sessions.reconnect(id.clone()).unwrap();
    env.sessions.reconnect(copy.clone()).unwrap();
    env.emit(1, SessionEvent::Reconnected).await;
    assert!(env.mock.kept_opens().is_empty());
    assert_eq!(env.mock.links()[1].reconnects(), 1);
    for id in [&id, &copy, &split] {
        let view = env.view(id);
        assert_eq!(view.status, SessionStatus::Connected, "{view:?}");
        assert!(!view.keeping && view.keep_notice.is_none());
    }
    assert_eq!(name_of(&env, &id), None);
}

#[tokio::test]
async fn an_unusable_terminal_fails_before_opening_a_shell() {
    let env = keeping_env(0).await;
    let gate = env.mock.gate(method::KEPT, 1);
    let id = env.connect(0);
    within("the listing", gate.entered()).await;
    env.terminal(&id).close();
    gate.release();
    env.settle().await;
    assert_eq!(opens(&env.mock), 0);
    assert_eq!(
        env.view(&id).status,
        SessionStatus::Failed {
            message: "Could not start the terminal refresh thread.".into(),
        }
    );
    env.reconnect(&id).await;
    assert_eq!(env.view(&id).status, SessionStatus::Connected);
}

#[tokio::test]
async fn connect_reattaches_available_sessions_before_opening_a_new_one() {
    let env = env().await;
    env.mock.set_keep(env.ids[0], true);
    let mut list = kept(3);
    list[1].attached = 3;
    env.mock.set_kept(env.ids[0], list.clone());
    let id = env.connect_and_wait(0).await;
    let state = env.sessions.state();
    assert_eq!(state.tabs.len(), 3);
    assert_eq!(tab_names(&env), named(&list));
    let mut attached = attaches(&env);
    attached.sort();
    assert_eq!(attached, list.iter().map(|kept| kept.session).collect::<Vec<_>>());
    assert!(news(&env).is_empty());
    assert_eq!(state.tabs[0].focused, id);
    assert_eq!(state.active.as_deref(), Some(state.tabs[0].id.as_str()));
    assert!(state.sessions.iter().all(|s| s.keeping && s.status == SessionStatus::Connected), "{state:?}");
    assert_eq!(calls_of(&env, method::KEPT), 1);
    let id = env.connect_and_wait(0).await;
    assert_eq!(env.sessions.state().tabs.len(), 4);
    let name = name_of(&env, &id).unwrap();
    assert_eq!(news(&env), [name]);
    assert!(!list.iter().any(|kept| kept.session == name));
    assert!(!session_ids(&env).contains(&name));
    assert_eq!(attaches(&env).len(), 3);
    assert!(env.view(&id).keeping);
}

#[tokio::test]
async fn at_most_eight_are_reattached_at_once() {
    let env = keeping_env(12).await;
    env.connect(0);
    env.settle().await;
    assert_eq!(tab_names(&env), named(&kept(12)[4..]));
    env.connect(0);
    env.settle().await;
    let mut expected = named(&kept(12)[4..]);
    expected.extend(named(&kept(12)[..4]));
    assert_eq!(tab_names(&env), expected);
    assert!(news(&env).is_empty());
}

#[tokio::test]
async fn keys_typed_while_listing_do_not_reach_a_reattached_session() {
    let env = keeping_env(1).await;
    let gate = env.mock.gate(method::KEPT, 1);
    let id = env.connect(0);
    within("the listing", gate.entered()).await;
    assert!(env.terminal(&id).line("early"));
    gate.release();
    env.settle().await;
    assert!(env.view(&id).keeping);
    assert_eq!(sent(&env, &id), b"");
    assert!(env.terminal(&id).line("late"));
    assert_eq!(sent(&env, &id), b"late\r");
}

#[tokio::test]
async fn a_late_listing_opens_nothing_after_close_or_shutdown() {
    for (name, shutdown) in [("close", false), ("shutdown", true)] {
        let env = keeping_env(3).await;
        let gate = env.mock.gate(method::KEPT, 1);
        let id = env.connect(0);
        within(name, gate.entered()).await;
        let (_, outbound) = outbound_channel(1);
        if shutdown {
            env.app.shutdown();
        }
        env.sessions.inner.poster.post(id.parse().unwrap(), 1, Msg::Listed(kept(3), outbound));
        if !shutdown {
            env.sessions.close_session(id);
        }
        gate.release();
        env.settle().await;
        assert_eq!(opens(&env.mock), 0, "{name}");
        assert!(env.sessions.state().tabs.is_empty() && env.sessions.state().sessions.is_empty(), "{name}");
    }
}

#[tokio::test]
async fn a_failed_connection_fails_the_tab_and_a_failed_listing_opens_a_new_session() {
    let env = keeping_env(2).await;
    env.mock.fail_next(method::KEPT, BackendError::Manager(ManagerError::Locked));
    let id = env.connect_and_wait(0).await;
    assert!(matches!(env.view(&id).status, SessionStatus::Failed { .. }));
    assert_eq!(opens(&env.mock), 0);
    env.reconnect(&id).await;
    assert_eq!(calls_of(&env, method::KEPT), 2);
    assert_eq!(tab_names(&env), named(&kept(2)));

    let failures = [
        ManagerError::Channel(ChannelError::Rejected("session list exited with Some(1)".into())),
        ManagerError::CommandLimit(CommandLimit::Deadline),
    ];
    for (n, failure) in failures.into_iter().enumerate() {
        env.mock.set_keep(env.ids[n + 1], true);
        env.mock.fail_next(method::KEPT, BackendError::Manager(failure));
        let id = env.connect(n + 1);
        env.settle().await;
        assert_eq!(env.view(&id).status, SessionStatus::Connected);
        assert_eq!(news(&env).last(), name_of(&env, &id).as_ref());
    }
    assert_eq!(news(&env).len(), 2);
}

#[tokio::test]
async fn a_session_that_vanished_shows_exited() {
    let env = keeping_env(1).await;
    let gate = env.mock.gate(method::OPEN_SSH_TERMINAL, 1);
    let id = env.connect(0);
    within("the attach", gate.entered()).await;
    env.mock.set_kept(env.ids[0], Vec::new());
    gate.release();
    env.settle().await;
    let view = env.view(&id);
    assert_eq!(view.status, exit_status(None));
    assert!(env.app.activity().state().entries.is_empty());
    assert!(!view.keeping);
    assert_eq!(env.mock.kept_opens(), [(kept(1)[0].session, Open::Attach)]);
    env.reconnect(&id).await;
    assert_eq!(env.mock.kept_opens().last(), Some(&(kept(1)[0].session, Open::New)));
    assert!(env.view(&id).keeping);
}

#[tokio::test]
async fn the_name_survives_a_reopen_and_copies_get_new_ones() {
    let env = keeping_env(0).await;
    let id = env.connect_and_wait(0).await;
    let name = name_of(&env, &id).unwrap();
    env.emit(0, SessionEvent::Exited(Some(0))).await;
    env.reconnect(&id).await;
    env.mock.emit_session(1, SessionEvent::Disconnected(Disconnect::Local));
    env.emit(1, SessionEvent::Reconnected).await;
    assert_eq!(name_of(&env, &id), Some(name));
    let copy = env.sessions.duplicate(id.clone()).unwrap();
    let split = env.sessions.split(id.clone(), Axis::Vertical, false).unwrap();
    env.settle().await;
    let (copied, splitted) = (name_of(&env, &copy).unwrap(), name_of(&env, &split).unwrap());
    assert_eq!(news(&env), [name, name, copied, splitted]);
    let ids = session_ids(&env);
    assert!([name, copied, splitted].iter().all(|name| !ids.contains(name)));
    assert!(copied != name && splitted != name && copied != splitted);
    assert_eq!(calls_of(&env, method::KEPT), 1);
}

#[tokio::test]
async fn refused_agent_forwarding_is_dismissible_on_its_own_terminal() {
    let (env, id) = connected().await;
    let other = env.connect_and_wait(0).await;
    env.emit(0, SessionEvent::AgentForwardingRefused).await;
    assert!(env.view(&id).keep_notice.is_none());
    assert!(env.view(&id).agent_forwarding_refused);
    env.emit(0, SessionEvent::Keeping(Keeping::NoAgent)).await;
    let view = env.view(&id);
    assert_eq!(view.status, SessionStatus::Connected);
    assert_eq!(view.keep_notice, Some(keep_notice(Keeping::NoAgent, "en")));
    assert!(view.agent_forwarding_refused);
    assert!(!env.view(&other).agent_forwarding_refused);
    assert!(env.view(&other).keep_notice.is_none());
    env.sessions.dismiss_agent_refusal(id.clone());
    assert!(!env.view(&id).agent_forwarding_refused);
    assert!(env.view(&id).keep_notice.unwrap().agent);
    env.emit(0, SessionEvent::AgentForwardingRefused).await;
    env.sessions.dismiss_keep_notice(id.clone());
    assert!(env.view(&id).keep_notice.is_none());
    assert!(env.view(&id).agent_forwarding_refused);
    env.emit(0, SessionEvent::Disconnected(Disconnect::Local)).await;
    assert!(!env.view(&id).agent_forwarding_refused);
}

#[tokio::test]
async fn a_fallback_shows_its_reason_until_dismissed() {
    let env = env().await;
    let reasons = [
        (Keeping::NoAgent, "session-keep-no-agent", true),
        (Keeping::Version, "session-keep-version", true),
        (Keeping::Failed, "session-keep-failed", false),
        (Keeping::Encoding, "session-keep-encoding", false),
    ];
    for (n, (reason, text, agent)) in reasons.into_iter().enumerate() {
        let connection = env.ids[n % 3];
        env.mock.set_keep(connection, true);
        env.mock.set_keeping(connection, reason);
        let id = env.connect(n % 3);
        env.settle().await;
        let view = env.view(&id);
        assert_eq!(view.status, SessionStatus::Connected);
        assert!(!view.keeping);
        let notice = KeepNotice {
            text: Text::new(text).render("en"),
            agent,
        };
        assert_eq!(view.keep_notice, Some(notice.clone()));
        env.sessions.dismiss_keep_notice(id.clone());
        assert_eq!(env.view(&id).keep_notice, None);
        if n == 0 {
            env.emit(0, SessionEvent::Exited(Some(0))).await;
            assert_eq!(env.view(&id).keep_notice, None);
            env.reconnect(&id).await;
            assert_eq!(env.view(&id).keep_notice, Some(notice));
            env.emit(0, SessionEvent::Keeping(Keeping::On)).await;
            assert!(!env.view(&id).keeping);
        }
    }
}

#[tokio::test]
async fn closing_never_ends_a_session() {
    let env = keeping_env(3).await;
    let id = env.connect_and_wait(0).await;
    env.sessions.close_session(id);
    let second = env.sessions.state().tabs[0].id.clone();
    env.sessions.close_tab(second);
    env.sessions.close_all();
    env.settle().await;
    assert_eq!(calls_of(&env, method::END_KEPT), 0);
    assert_eq!(env.mock.kept_sessions(env.ids[0]), kept(3));
}

#[tokio::test]
async fn ending_asks_checks_and_closes() {
    let env = keeping_env(0).await;
    let id = env.connect(0);
    let plain = env.connect(1);
    let local = env.sessions.open_local();
    env.settle().await;
    let name = name_of(&env, &id).unwrap();
    let asked = env.sessions.begin_end(id.clone(), 1).unwrap();
    let host = Text::new("session-end-message").arg("host", Arg::Str("root@10.0.0.1".into()));
    assert_eq!(
        asked,
        ConfirmText {
            title: Text::new("session-end-title").render("en"),
            message: host.render("en"),
            action: Text::new("session-end-action").render("en"),
        }
    );
    assert_eq!(env.sessions.end_confirmation(&plain), None);
    assert_eq!(env.sessions.end_confirmation(&local), None);
    env.sessions.finish_end(id.clone(), 1, true).await;
    assert_eq!(env.sessions.state().ending, None);
    env.settle().await;
    assert!(env.sessions.terminal(&id).is_none());
    assert_eq!(calls_of(&env, method::END_KEPT), 1);
    assert!(env.mock.kept_sessions(env.ids[0]).iter().all(|kept| kept.session != name));
}

#[tokio::test]
async fn ending_names_the_server_the_session_is_on() {
    let env = keeping_env(0).await;
    let id = env.connect_and_wait(0).await;
    env.edit(0, &[(EditorField::Name, "moved")]).await;
    assert_eq!(env.view(&id).title, "moved");
    env.edit(0, &[(EditorField::Host, "new.example")]).await;
    let view = env.view(&id);
    assert_eq!((view.title.as_str(), env.sessions.state().tabs[0].title.as_str()), ("10.0.0.1", "10.0.0.1"));
    assert!(matches!(view.target, SessionTarget::Ssh { name, .. } if name == "10.0.0.1"));
    let message = env.sessions.begin_end(id, 1).unwrap().message;
    assert!(message.contains("root@10.0.0.1") && !message.contains("moved"), "{message}");
}

async fn pending_end(env: &Env, id: &str, call: u32) -> (crate::backend::mock::Gate, tokio::task::JoinHandle<Result<(), AppError>>) {
    let gate = env.mock.gate(method::END_KEPT, call);
    let ending = tokio::spawn({
        let (sessions, id) = (env.sessions.clone(), id.to_owned());
        async move { sessions.inner.end(id, 1).await }
    });
    within("the end", gate.entered()).await;
    (gate, ending)
}

#[tokio::test]
async fn a_stale_end_ends_nothing() {
    let env = keeping_env(0).await;
    let id = env.connect(0);
    env.mock.set_keep(env.ids[1], true);
    env.mock.set_keeping(env.ids[1], Keeping::NoAgent);
    let fallen = env.connect_and_wait(1).await;
    assert!(env.sessions.inner.end(id.clone(), 2).await.is_err());
    assert!(env.sessions.inner.end(Uuid::from_u128(0xdead).to_string(), 1).await.is_err());
    assert!(env.sessions.inner.end(fallen.clone(), 1).await.is_err());
    assert_eq!(env.sessions.end_confirmation(&fallen), None);
    env.emit(0, SessionEvent::Disconnected(Disconnect::Local)).await;
    assert_eq!(env.sessions.end_confirmation(&id), None);
    assert!(env.sessions.inner.end(id.clone(), 1).await.is_err());
    env.emit(0, SessionEvent::Reconnected).await;
    assert_eq!(calls_of(&env, method::END_KEPT), 0);

    env.mock
        .fail_next(method::END_KEPT, BackendError::Manager(ManagerError::Channel(ChannelError::Closed)));
    assert!(refused_with(env.sessions.inner.end(id.clone(), 1).await, "session-end-failed"));
    assert_eq!(env.view(&id).status, SessionStatus::Connected);

    let (gate, ending) = pending_end(&env, &id, 2).await;
    assert!(env.sessions.inner.end(id.clone(), 1).await.is_err());
    gate.release();
    within("the end returning", ending).await.unwrap().unwrap();
    assert_eq!(calls_of(&env, method::END_KEPT), 2);
    assert!(env.sessions.terminal(&id).is_none());
}

#[tokio::test]
async fn an_end_survives_an_automatic_reconnect_and_a_closed_tab() {
    let env = keeping_env(0).await;
    let id = env.connect_and_wait(0).await;
    let (gate, ending) = pending_end(&env, &id, 1).await;
    env.mock.emit_session(0, SessionEvent::Disconnected(Disconnect::Local));
    env.mock.emit_session(0, SessionEvent::Reconnected);
    until("reconnected", || env.view(&id).epoch == 2).await;
    gate.release();
    within("the end returning", ending).await.unwrap().unwrap();
    env.settle().await;
    assert!(env.sessions.terminal(&id).is_none());

    let id = env.connect_and_wait(0).await;
    let name = name_of(&env, &id).unwrap();
    let (gate, ending) = pending_end(&env, &id, 2).await;
    env.sessions.close_session(id);
    assert_eq!(env.mock.kept_sessions(env.ids[0]).len(), 1);
    let again = env.connect(0);
    until("the next open", || env.view(&again).status == SessionStatus::Connected).await;
    assert!(!attaches(&env).contains(&name));
    assert_ne!(name_of(&env, &again), Some(name));
    gate.release();
    within("the second end returning", ending).await.unwrap().unwrap();
    assert!(env.mock.kept_sessions(env.ids[0]).iter().all(|kept| kept.session != name));
}

#[tokio::test]
async fn exit_during_end_closes_only_the_original_generation() {
    for (name, reopen) in [("exited", false), ("reopened", true)] {
        let env = keeping_env(0).await;
        let id = env.connect_and_wait(0).await;
        let original = name_of(&env, &id).unwrap();
        let (gate, ending) = pending_end(&env, &id, 1).await;
        env.mock.emit_session(0, SessionEvent::Exited(None));
        until("exited", || env.view(&id).status == exit_status(None)).await;
        if reopen {
            env.sessions.reconnect(id.clone()).unwrap();
            until("reopened", || env.view(&id).status == SessionStatus::Connected).await;
            let renamed = name_of(&env, &id).unwrap();
            assert_ne!(renamed, original, "{name}");
            assert_eq!(env.mock.kept_opens().last(), Some(&(renamed, Open::New)), "{name}");
        }
        gate.release();
        within("the end returning", ending).await.unwrap().unwrap();
        if reopen {
            assert_eq!(env.view(&id).status, SessionStatus::Connected, "{name}");
        } else {
            assert!(env.sessions.terminal(&id).is_none(), "{name}");
        }
    }
}

#[tokio::test]
async fn hostile_listings_do_not_panic() {
    let env = env().await;
    env.mock.set_keep(env.ids[0], true);
    let mut list = kept(200);
    list.extend_from_slice(&kept(200)[144..]);
    list[0].created = u64::MAX;
    list[1].created = 0;
    assert_eq!(list.len(), 256);
    env.mock.set_kept(env.ids[0], list);
    env.connect(0);
    env.settle().await;
    let mut expected = named(&kept(200)[193..]);
    expected.push(Some(kept(1)[0].session));
    assert_eq!(tab_names(&env), expected);
}

#[tokio::test]
async fn replay_resets_the_directory_and_command_even_when_restarted() {
    for (name, restart) in [("first", false), ("restarted", true)] {
        let (env, id) = connected().await;
        if restart {
            env.post(&id, 1, TermEvent::Replay(true));
        }
        env.post(&id, 1, TermEvent::WorkingDirectory("file:///a".into()));
        env.post(&id, 1, TermEvent::CommandStart);
        if !restart {
            env.settle().await;
            assert_eq!(env.view(&id).cwd.as_deref(), Some("/a"), "{name}");
        }
        env.post(&id, 1, TermEvent::Replay(true));
        env.settle().await;
        assert_eq!(env.view(&id).cwd, None, "{name}");
        assert!(env.sessions.inner.lock().find(&id).unwrap().command.is_none(), "{name}");
        if !restart {
            env.post(&id, 1, TermEvent::WorkingDirectory("file:///b".into()));
            env.post(&id, 1, TermEvent::Title("recorded".into()));
            env.settle().await;
            assert_eq!((env.view(&id).cwd.as_deref(), env.view(&id).title.as_str()), (Some("/b"), "recorded"), "{name}");
        }
        env.post(&id, 1, TermEvent::Replay(false));
        env.settle().await;
        assert_eq!(env.view(&id).result(), None, "{name}");
        assert_eq!(env.view(&id).cwd.as_deref(), (!restart).then_some("/b"), "{name}");
    }
}

#[tokio::test]
async fn only_a_command_still_running_after_replay_can_finish_live() {
    use TermEvent::{CommandEnd, CommandStart, Replay};
    for (name, ended, code, want) in [("ended", true, 0, SessionDot::Succeeded), ("running", false, 2, SessionDot::Failed)] {
        let env = env().await;
        let id = env.connect_and_wait(0).await;
        env.post(&id, 1, Replay(true));
        env.post(&id, 1, CommandStart);
        if ended {
            env.post(&id, 1, CommandEnd(Some(1)));
            env.settle().await;
            assert_eq!(env.view(&id).result(), None, "{name}");
        }
        env.post(&id, 1, Replay(false));
        env.settle().await;
        assert_eq!(env.view(&id).result(), None, "{name}");
        if ended {
            env.post(&id, 1, CommandStart);
        }
        env.post(&id, 1, CommandEnd(Some(code)));
        env.settle().await;
        assert_eq!(env.view(&id).result(), Some(want), "{name}");
    }
}

#[tokio::test]
async fn replays_again_and_again_stay_bounded_and_end_where_the_full_sequence_would() {
    let (env, _, b) = two_sessions_a_focused().await;
    let queued = || env.sessions.inner.core.in_flight.count();
    let before = queued();
    for n in 0..10_000 {
        for event in [
            TermEvent::Replay(true),
            TermEvent::ResetTitle,
            TermEvent::WorkingDirectory(format!("file:///r{n}")),
            TermEvent::CommandStart,
            TermEvent::Replay(false),
            TermEvent::Bell,
            TermEvent::Title(format!("live {n}")),
        ] {
            env.post(&b, 1, event);
        }
    }
    assert!(queued() - before <= 1, "{} posts queued", queued() - before);
    env.settle().await;
    let view = env.view(&b);
    assert_eq!((view.cwd.as_deref(), view.title.as_str()), (Some("/r9999"), "live 9999"));
    assert!(notice(&env, &b).is_some());
    let state = env.sessions.inner.lock();
    let s = state.find(&b).unwrap();
    assert!(!s.replaying && matches!(s.command, Some(Command::Running)));
}

fn settings_with(restore: bool, last: &[String]) -> Vec<u8> {
    serde_json::json!({"format": 1, "restore_connections": restore, "last_connections": last})
        .to_string()
        .into_bytes()
}

fn last_saved(mock: &MockBackend) -> Option<serde_json::Value> {
    let saved: serde_json::Value = serde_json::from_slice(&mock.settings()?).ok()?;
    saved.get("last_connections").cloned()
}

async fn restarted(settings: Vec<u8>) -> Env {
    let mock = MockBackend::new(MockScenario::Populated { connections: 3, groups: 0 });
    mock.set_settings(Some(settings));
    env_with(mock).await
}

#[tokio::test]
async fn the_last_connections_are_recorded_in_tab_order() {
    let env = env().await;
    let (a, b) = (env.ids[0].to_string(), env.ids[1].to_string());
    env.connect(0);
    env.connect(1);
    env.connect(0);
    env.settle().await;
    until("recorded", || last_saved(&env.mock) == Some(serde_json::json!([a, b]))).await;
    env.emit(1, SessionEvent::Exited(Some(0))).await;
    until("recorded again", || last_saved(&env.mock) == Some(serde_json::json!([a]))).await;
    env.sessions.close_all();
    env.settle().await;
    assert_eq!(last_saved(&env.mock), Some(serde_json::json!([a])));

    let mut file: serde_json::Value = serde_json::from_slice(&env.mock.settings().unwrap()).unwrap();
    file["restore_connections"] = serde_json::json!(true);
    let restored = restarted(file.to_string().into_bytes()).await;
    assert_eq!(restored.sessions.restore_last().await, 1);
    assert!(matches!(&restored.sessions.state().sessions[0].target, SessionTarget::Ssh { connection, .. } if *connection == a));
    let broken = restarted(settings_with(true, &["not a connection".into()])).await;
    assert_eq!(broken.sessions.restore_last().await, 0);
}

#[tokio::test]
async fn restore_uses_the_boot_record_and_skips_missing_or_open_sessions() {
    let ids = env().await.fixture.ids;
    let saved = [ids[0].to_string(), ids[1].to_string(), Uuid::from_u128(0xdead).to_string()];
    for (name, enabled, open, want) in [("disabled", false, false, 0), ("missing", true, false, 2), ("open", true, true, 1)] {
        let last = if open { &saved[..2] } else { &saved[..] };
        let env = restarted(settings_with(enabled, last)).await;
        if open {
            env.connect_and_wait(1).await;
            until("recorded", || last_saved(&env.mock) == Some(serde_json::json!([last[1]]))).await;
        }
        assert_eq!(env.sessions.restore_last().await, want, "{name}");
        env.settle().await;
        assert_eq!(env.sessions.restore_last().await, 0, "{name}");
        let state = env.sessions.state();
        assert_eq!(state.tabs.len(), if enabled { 2 } else { 0 }, "{name}");
        if enabled && !open {
            for (session, id) in state.sessions.iter().zip(last) {
                assert!(matches!(&session.target, SessionTarget::Ssh { connection, .. } if connection == id), "{name}");
            }
        }
    }
}

#[tokio::test]
async fn reopening_a_tab_whose_name_was_reattached_elsewhere_takes_a_new_name() {
    let env = keeping_env(0).await;
    let old = env.connect_and_wait(0).await;
    let name = name_of(&env, &old).unwrap();
    env.emit(0, SessionEvent::Exited(None)).await;
    let other = env.connect_and_wait(0).await;
    assert_eq!(name_of(&env, &other), Some(name));
    env.reconnect(&old).await;
    let renamed = name_of(&env, &old).unwrap();
    assert_ne!(renamed, name);
    assert_eq!(env.mock.kept_opens().last(), Some(&(renamed, Open::New)));
    assert_eq!(env.view(&old).status, SessionStatus::Connected);
}

#[tokio::test]
async fn a_tab_reopened_as_a_plain_terminal_holds_no_name() {
    let env = keeping_env(1).await;
    let name = kept(1)[0].session;
    env.mock
        .fail_next(method::OPEN_SSH_TERMINAL, BackendError::Manager(ManagerError::Channel(ChannelError::Closed)));
    let old = env.connect_and_wait(0).await;
    assert!(matches!(env.view(&old).status, SessionStatus::Failed { .. }));
    env.mock.set_keep(env.ids[0], false);
    env.reconnect(&old).await;
    assert_eq!(env.view(&old).status, SessionStatus::Connected);
    assert!(!env.view(&old).keeping);
    assert_eq!(name_of(&env, &old), Some(name));
    env.mock.set_keep(env.ids[0], true);
    let other = env.connect_and_wait(0).await;
    assert_eq!(name_of(&env, &other), Some(name));
    assert_eq!(env.mock.kept_opens().last(), Some(&(name, Open::Attach)));
    assert!(env.view(&other).keeping);
}

#[tokio::test]
async fn aborted_and_shutdown_ends_leave_no_claim() {
    for name in ["shutdown", "abort"] {
        let env = keeping_env(0).await;
        let id = env.connect_and_wait(0).await;
        if name == "shutdown" {
            env.app.core.closed.store(true, std::sync::atomic::Ordering::SeqCst);
            assert!(env.sessions.inner.end(id.clone(), 1).await.is_err(), "{name}");
            assert_eq!(calls_of(&env, method::END_KEPT), 0, "{name}");
        } else {
            let gate = env.mock.gate(method::END_KEPT, 1);
            let (inner, target) = (env.sessions.inner.clone(), id.clone());
            let ending = tokio::spawn(async move { inner.end(target, 1).await });
            within("the end", gate.entered()).await;
            ending.abort();
            assert!(within("the abort", ending).await.is_err(), "{name}");
            gate.release();
        }
        assert!(env.sessions.inner.lock().ending.is_empty(), "{name}");
        assert!(env.view(&id).keeping, "{name}");
    }
}

fn lock_while_paused(env: &Env) -> std::sync::mpsc::Receiver<(bool, std::thread::JoinHandle<()>)> {
    let (app, handle, (slot, seen)) = (env.app.clone(), tokio::runtime::Handle::current(), std::sync::mpsc::channel());
    *env.sessions.inner.pause.lock().unwrap() = Some(Arc::new(move || {
        let (app, handle) = (app.clone(), handle.clone());
        let (landed, done) = std::sync::mpsc::channel();
        let locking = std::thread::spawn(move || {
            handle.block_on(app.lock());
            let _ = landed.send(());
        });
        let _ = slot.send((done.recv_timeout(Duration::from_millis(300)).is_ok(), locking));
    }));
    seen
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn locking_waits_for_the_send_or_restore_claim() {
    for (name, restore) in [("send", false), ("restore", true)] {
        let env = if restore {
            let env = env_with(MockBackend::new(MockScenario::Locked)).await;
            env.app.unlock(TEST_PASSWORD.into()).await;
            env
        } else {
            let env = env().await;
            env.app.set_password(None, "a".into()).await.unwrap();
            env.connect_and_wait(0).await;
            env
        };
        let seen = lock_while_paused(&env);
        if restore {
            env.sessions.restore_last().await;
        } else {
            let id = env.sessions.state().tabs[0].focused.clone();
            assert_eq!(env.line(&id, "ls"), 1, "{name}");
        }
        let (landed, locking) = seen.recv().unwrap();
        locking.join().unwrap();
        assert!(!landed && env.app.state().lock.locked, "{name}");
    }
}

#[tokio::test]
async fn a_queued_local_start_checks_the_lock_again() {
    let env = env().await;
    env.app.set_password(None, "a".into()).await.unwrap();
    let id = env.sessions.open_local();
    env.app.core.lock(&env.sessions, || {}).await;
    env.settle().await;
    assert_eq!(calls_of(&env, method::OPEN_LOCAL_TERMINAL), 0);
    assert!(matches!(env.view(&id).status, SessionStatus::Failed { .. }));
}

#[tokio::test]
async fn sharing_cannot_be_turned_on_while_locked() {
    let env = env().await;
    env.app.set_password(None, "a".into()).await.unwrap();
    let id = env.connect_and_wait(0).await;
    env.app.lock().await;
    assert!(!env.sessions.set_sync_targets([(id.clone(), env.view(&id).sync_target())].into()));
    env.app.unlock("a".into()).await;
    let state = env.sessions.state();
    assert!(!state.sync_input);
}

#[tokio::test]
async fn each_ssh_session_keeps_the_endpoint_it_opened_on() {
    let env = env_with(MockBackend::new(MockScenario::Showcase)).await;
    let plain = env.connect(0);
    let gb = env.connect(1);
    let local = env.sessions.open_local();
    env.settle().await;
    let check = |id: &str, address: &str, endpoint: Option<&str>, encoding: Option<&str>| {
        let view = env.view(id);
        assert_eq!(
            (view.address.as_str(), view.endpoint.as_deref(), view.encoding.as_deref()),
            (address, endpoint, encoding)
        );
    };
    let titles = [&plain, &gb].map(|id| env.view(id).title);
    check(&plain, &format!("root@{}", titles[0]), Some("10.0.0.1:22"), Some("UTF-8"));
    check(&gb, &format!("root@{}", titles[1]), Some("10.0.0.2:22"), Some("gb18030"));
    check(&local, "Local", None, None);
    let p = env.mock.connections().await.unwrap().into_iter().find(|p| p.id == env.ids[1]).unwrap();
    let mut draft = crate::testing::draft("renamed", "10.0.0.99", p.auth, p.jump);
    draft.port = 2222;
    draft.user = "deploy".into();
    draft.options = p.options;
    draft.options.encoding = "UTF-8".into();
    env.mock
        .save_connection(Some(p.id), draft, Some(p.edit_version), SecretChange::Keep, SecretChange::Keep)
        .await
        .unwrap();
    env.app.hosts().reload().await.unwrap();
    env.settle().await;
    assert_eq!(env.view(&gb).title, "10.0.0.2");
    check(&gb, "root@10.0.0.2", Some("10.0.0.2:22"), Some("gb18030"));
    let later = env.connect_and_wait(1).await;
    check(&later, "deploy@renamed", Some("10.0.0.99:2222"), Some("UTF-8"));
}

#[tokio::test]
async fn a_flood_of_bells_and_titles_stays_bounded_and_keeps_status_events() {
    let env = env().await;
    let id = env.connect(0);
    let queued = || env.sessions.inner.core.in_flight.count();
    let flood = |from: usize| {
        for n in from..from + 25_000 {
            env.post(&id, 1, TermEvent::Bell);
            env.post(&id, 1, TermEvent::Title(format!("title {n}")));
        }
    };
    let before = queued();
    flood(0);
    assert!(queued() - before <= 1, "{} posts queued", queued() - before);
    env.settle().await;
    let view = env.view(&id);
    assert_eq!((view.status, view.title.as_str()), (SessionStatus::Connected, "title 24999"));

    flood(25_000);
    env.mock.emit_session(0, SessionEvent::Disconnected(Disconnect::KeepaliveTimeout));
    flood(50_000);
    env.mock.emit_session(0, SessionEvent::Reconnected);
    flood(75_000);
    assert!(queued() <= 5, "{} posts queued", queued());
    env.settle().await;
    let view = env.view(&id);
    assert_eq!((view.status, view.title.as_str()), (SessionStatus::Connected, "title 99999"));
    let kinds: Vec<ActivityKind> = env.app.activity().state().entries.iter().rev().map(|entry| entry.kind).collect();
    assert_eq!(kinds, [ActivityKind::Connected, ActivityKind::Disconnected, ActivityKind::Connected]);
}

#[tokio::test]
async fn merged_command_marks_end_where_the_full_sequence_would() {
    let (env, id) = connected().await;
    for (marks, finished) in [
        (
            &[TermEvent::CommandStart, TermEvent::CommandEnd(Some(0)), TermEvent::CommandEnd(Some(2))][..],
            Some(SessionDot::Succeeded),
        ),
        (
            &[TermEvent::CommandEnd(Some(0)), TermEvent::CommandStart, TermEvent::CommandEnd(Some(2))],
            Some(SessionDot::Failed),
        ),
        (&[TermEvent::CommandStart, TermEvent::CommandEnd(Some(0)), TermEvent::CommandStart], None),
        (&[TermEvent::CommandEnd(Some(2)), TermEvent::CommandEnd(Some(0))], Some(SessionDot::Failed)),
    ] {
        for mark in marks {
            env.post(&id, 1, mark.clone());
        }
        env.settle().await;
        assert_eq!(env.view(&id).result(), finished, "{marks:?}");
    }
}

#[tokio::test]
async fn container_shells_never_attach_or_reopen_as_the_host() {
    for (command, keep, event) in [
        ("exec docker exec -it 'id' sh", false, SessionEvent::Exited(Some(0))),
        ("exec sudo -n docker exec -it 'id' sh", true, SessionEvent::Disconnected(Disconnect::Local)),
    ] {
        let env = if keep { keeping_env(1).await } else { env().await };
        let id = env.sessions.connect_with(env.ids[0].to_string(), Some(command.into()), Some("web".into()));
        env.settle().await;
        assert!(env.mock.kept_opens().is_empty(), "{command}");
        assert_eq!(calls_of(&env, method::KEPT), 0, "{command}");
        assert_eq!(sent(&env, &id), format!("{command}\r").as_bytes(), "{command}");
        env.emit(0, event).await;
        if keep {
            assert_eq!(env.view(&id).status, exit_status(None), "{command}");
        }
        assert!(!env.view(&id).can_reconnect && env.sessions.reconnect(id).is_err(), "{command}");
    }
}

#[tokio::test(start_paused = true)]
async fn connecting_delay_is_per_pane_and_generation() {
    crate::testing::set_clock(1_800_000_000_000);
    let env = env().await;
    let first = env.mock.gate(method::OPEN_SSH_TERMINAL, 1);
    let second = env.mock.gate(method::OPEN_SSH_TERMINAL, 2);
    let a = env.connect(0);
    first.entered().await;
    tokio::time::advance(Duration::from_millis(200)).await;
    let b = env.sessions.split(a.clone(), Axis::Horizontal, false).unwrap();
    second.entered().await;
    tokio::time::advance(Duration::from_millis(199)).await;
    assert!(env.view(&a).hidden() && env.view(&b).hidden());
    let status = || env.app.hosts().row(env.ids[0].to_string()).unwrap().status;
    assert_eq!(status(), HostStatus::Idle);
    let before = env.rec.changed().len();
    tokio::time::advance(Duration::from_millis(1)).await;
    until("first delay", || !env.view(&a).hidden()).await;
    assert_eq!(env.rec.changed()[before..], [ModelId::Sessions, ModelId::Hosts, ModelId::Tray]);
    assert_eq!(status(), HostStatus::Connecting { session: a.clone() });
    assert!(env.view(&b).hidden());
    first.release();
    second.release();
    tick(&env.app).await;
    assert!(!env.view(&b).hidden());

    env.mock.fail_next(method::OPEN_SSH_TERMINAL, BackendError::Unavailable);
    let c = env.connect(0);
    until("failed", || matches!(env.view(&c).status, SessionStatus::Failed { .. })).await;
    assert!(!env.view(&c).hidden());
    tokio::time::advance(Duration::from_millis(200)).await;
    let retry = env.mock.gate(method::OPEN_SSH_TERMINAL, 4);
    env.sessions.reconnect(c.clone()).unwrap();
    retry.entered().await;
    tokio::time::advance(Duration::from_millis(201)).await;
    tokio::task::yield_now().await;
    assert!(env.view(&c).hidden());
    retry.release();
    env.settle().await;
    assert!(!env.view(&c).hidden());
}

#[tokio::test]
async fn ending_claims_before_confirmation_and_only_reports_to_the_original_generation() {
    let env = keeping_env(0).await;
    let a = env.connect_and_wait(0).await;
    let b = env.connect_and_wait(0).await;
    assert!(env.sessions.begin_end(a.clone(), 2).is_none());
    assert!(env.sessions.begin_end(a.clone(), 1).is_some());
    assert_eq!(env.sessions.state().ending.as_ref(), Some(&a));
    assert!(env.sessions.begin_end(b.clone(), 1).is_none());
    env.sessions.finish_end(a.clone(), 1, false).await;
    assert!(env.sessions.state().ending.is_none());
    assert_eq!(calls_of(&env, method::END_KEPT), 0);

    for reopen in [false, true] {
        let gate = env.mock.gate(method::END_KEPT, if reopen { 2 } else { 1 });
        env.mock.fail_next(method::END_KEPT, BackendError::Unavailable);
        assert!(env.sessions.begin_end(a.clone(), 1).is_some());
        let sessions = env.sessions.clone();
        let id = a.clone();
        let ending = tokio::spawn(async move { sessions.finish_end(id, 1, true).await });
        within("end requested", gate.entered()).await;
        assert!(env.sessions.begin_end(b.clone(), 1).is_none());
        if reopen {
            env.mock.emit_session(0, SessionEvent::Exited(None));
            until("exited", || env.view(&a).status == exit_status(None)).await;
            env.sessions.reconnect(a.clone()).unwrap();
            until("reopened", || env.view(&a).generation == 2).await;
        }
        gate.release();
        ending.await.unwrap();
        assert_eq!(env.view(&a).end_failure, (!reopen).then(|| Text::new("session-end-failed").render("en")));
        assert_eq!(env.view(&b).end_failure, None);
        assert!(env.sessions.state().ending.is_none());
    }
}

#[tokio::test]
async fn dropping_the_end_waiter_releases_the_claim_and_publishes_failure() {
    for fail in [false, true] {
        let env = keeping_env(0).await;
        let a = env.connect_and_wait(0).await;
        let b = env.connect_and_wait(0).await;
        let gate = env.mock.gate(method::END_KEPT, 1);
        if fail {
            env.mock.fail_next(method::END_KEPT, BackendError::Unavailable);
        }
        env.sessions.begin_end(a.clone(), 1).unwrap();
        tokio::select! {
            _ = env.sessions.finish_end(a.clone(), 1, true) => panic!("not blocked"),
            _ = gate.entered() => {}
        }
        gate.release();
        env.settle().await;
        assert_eq!(env.sessions.state().ending, None);
        if fail {
            assert!(env.view(&a).end_failure.is_some());
        }
        assert!(env.sessions.begin_end(b, 1).is_some());
    }
}

#[tokio::test]
async fn a_closed_sessions_error_is_not_published_again() {
    let env = keeping_env(0).await;
    let a = env.connect_and_wait(0).await;
    let b = env.connect_and_wait(0).await;
    env.mock.fail_next(method::END_KEPT, BackendError::Unavailable);
    env.sessions.begin_end(a.clone(), 1).unwrap();
    env.sessions.finish_end(a.clone(), 1, true).await;
    assert!(env.view(&a).end_failure.is_some());
    env.sessions.close_session(a);
    env.settle().await;
    let gate = env.mock.gate(method::END_KEPT, 2);
    env.sessions.begin_end(b.clone(), 1).unwrap();
    let count = || env.rec.changed().into_iter().filter(|m| *m == ModelId::Sessions).count();
    let before = count();
    let ((), ()) = tokio::join!(env.sessions.finish_end(b, 1, true), async {
        gate.entered().await;
        gate.release();
        assert_eq!(count(), before);
    });
}

#[tokio::test]
async fn the_connection_banner_follows_the_status_and_the_interruption() {
    use crate::i18n::{t, tf};
    let (env, id) = connected().await;
    assert!(connection_banner(env.view(&id)).is_none());
    env.emit(0, SessionEvent::Disconnected(Disconnect::Local)).await;
    let lost = env.view(&id);
    let SessionStatus::Disconnected { reason } = lost.status.clone() else {
        panic!("{lost:?}")
    };
    assert!(lost.interrupted && lost.disconnected_at > 0);
    let shown = |status: SessionStatus, interrupted: bool| {
        connection_banner(SessionView {
            status,
            interrupted,
            can_reconnect: true,
            ..lost.clone()
        })
        .unwrap()
    };
    let banner = shown(lost.status.clone(), true);
    assert_eq!(banner.text, t("ui-session-lost"));
    assert!(banner.detail.unwrap().starts_with(&format!("{reason} · ")));
    assert!(banner.reconnect && banner.route && banner.close && !banner.cancel && !banner.edit && !banner.retrying);

    let banner = shown(SessionStatus::Connecting, true);
    assert!(banner.cancel && !banner.close && !banner.route);
    let banner = shown(SessionStatus::Reconnecting { attempt: 3, in_secs: 2 }, true);
    assert!(banner.retrying && !banner.close && !banner.route);
    let failed = SessionStatus::Failed { message: "timeout".into() };
    let banner = shown(failed.clone(), true);
    assert_eq!(
        banner.detail.as_deref(),
        Some(tf("ui-session-retry-note", &[("reason", Arg::Str("timeout".into()))]).as_str())
    );
    assert!(banner.edit && banner.route && banner.close && !banner.cancel);
    let first = shown(failed.clone(), false);
    assert!(first.route && !first.close);
    let unavailable = connection_banner(SessionView {
        status: failed.clone(),
        can_reconnect: false,
        ..lost.clone()
    });
    assert!(!unavailable.unwrap().reconnect);
    let local = connection_banner(SessionView {
        status: failed,
        target: SessionTarget::Local,
        ..lost.clone()
    });
    assert!(!local.unwrap().route);

    let removed = SessionStatus::Exited {
        code: Some(1),
        agent_removed: true,
    };
    let banner = shown(removed.clone(), true);
    assert_eq!((banner.text, banner.detail), (t("session-status-agent-removed"), None));
    assert!(banner.reconnect && banner.close && !banner.route);
    assert!(!shown(removed, false).close);
}

#[tokio::test]
async fn an_old_session_leaves_the_server_its_host_moved_to_alone() {
    for monitored in [false, true] {
        let env = env().await;
        let host = env.ids[0];
        env.app.monitor().set_enabled(monitored).await.unwrap();
        env.app.monitor().set_tick(Duration::from_millis(5));
        env.mock.set_keeping(host, Keeping::NoAgent);
        let agent = |id: &str| env.sessions.keep_agent(id.to_owned()).map(|agent| agent.state);
        let old = env.probed(0, AgentInfo::linux(Installed::Absent)).await;
        assert_eq!(agent(&old), Some(MonitorAgentState::Absent));
        assert!(env.sessions.monitored(old.clone()));

        env.edit(0, &[(EditorField::Host, "new.example")]).await;
        let new = env.connect_and_wait(0).await;
        assert!(refused_with(env.sessions.install_agent(old.clone()).await, "monitor-agent-busy"));
        env.probe(0).await;
        assert_eq!((agent(&old), agent(&new)), (None, Some(MonitorAgentState::Absent)));
        assert_eq!((env.sessions.monitored(old.clone()), env.sessions.monitored(new.clone())), (false, true));
        assert!(refused_with(env.sessions.install_agent(old).await, "monitor-agent-busy"));
        assert_eq!(calls_of(&env, method::AGENT_INSTALL), 0);
        env.sessions.install_agent(new.clone()).await.unwrap();
        until("the installation", || agent(&new) == Some(MonitorAgentState::Running)).await;
        env.sessions.dismiss_keep_notice(new.clone());
        assert_eq!(agent(&new), None);
    }
}

#[tokio::test]
async fn the_agent_password_prompt_names_the_server_the_operation_runs_on() {
    let env = env().await;
    env.app.monitor().set_enabled(false).await.unwrap();
    env.mock.set_keeping(env.ids[0], Keeping::NoAgent);
    let absent = AgentInfo {
        root: RootAccess::Password,
        ..AgentInfo::linux(Installed::Absent)
    };
    let id = env.probed(0, absent).await;
    env.edit(0, &[(EditorField::Name, "renamed")]).await;
    env.sessions.install_agent(id.clone()).await.unwrap();
    let prompts = env.app.prompts();
    let asked = async || {
        until("the prompt", || !prompts.state().pending.is_empty()).await;
        prompts.state().pending.remove(0)
    };
    let prompt = asked().await;
    assert_eq!(prompt.name, "renamed");
    env.edit(0, &[(EditorField::Host, "new.example"), (EditorField::User, "deploy")]).await;
    assert_eq!(prompts.state().pending[0].name, "10.0.0.1");
    prompts.answer_password(prompt.id, None).unwrap();
    env.settle().await;
    env.sessions.install_agent(id).await.unwrap();
    let prompt = asked().await;
    assert_eq!(prompt.name, "10.0.0.1");
    assert!(matches!(prompt.kind, PromptKind::Sudo { user, .. } if user == "root"));
}

#[tokio::test]
async fn a_missing_agent_on_the_old_server_does_not_stop_keeping_on_the_new_one() {
    let env = env().await;
    env.app.monitor().set_enabled(false).await.unwrap();
    env.probed(0, AgentInfo::linux(Installed::Absent)).await;
    let same = env.connect_and_wait(0).await;
    let view = env.view(&same);
    assert_eq!((view.keeping, view.keep_notice), (false, Some(keep_notice(Keeping::NoAgent, "en"))));
    env.edit(0, &[(EditorField::Host, "new.example")]).await;
    let moved = env.connect_and_wait(0).await;
    let view = env.view(&moved);
    assert_eq!((view.keeping, view.keep_notice), (true, None));
}

#[test]
fn keep_notice_tracks_agent_availability() {
    use crate::monitor::{MonitorAgent, MonitorAgentState::*};
    for state in [
        Absent,
        Blocked,
        Installing,
        Removing,
        Running,
        Stopped,
        Denied,
        AppOutdated,
        Upgrading,
        Unsupported,
    ] {
        let agent = MonitorAgent {
            state,
            text: "unsupported".into(),
            detail: None,
            purpose: None,
            note: "note".into(),
            failed: true,
            others: 0,
        };
        let banner = keep_banner(
            KeepNotice {
                text: "missing".into(),
                agent: true,
            },
            Some(agent.clone()),
        );
        assert_eq!(banner.install, matches!(state, Absent | Blocked));
        assert_eq!(banner.busy, matches!(state, Installing | Removing));
        if banner.install || banner.busy {
            assert_eq!(banner.note.as_deref(), Some("note"));
        } else if state == Unsupported {
            assert_eq!(banner.text, "unsupported");
        } else {
            assert_eq!(banner.text, crate::i18n::t("ui-session-keep-ready"));
        }
        let other = keep_banner(
            KeepNotice {
                text: "encoding".into(),
                agent: false,
            },
            Some(agent),
        );
        assert!(!other.install && !other.busy && other.text == "encoding");
    }
}

#[tokio::test]
async fn expanding_requires_a_split_and_focuses_the_requested_pane() {
    let (env, id) = connected().await;
    assert!(!env.sessions.expand_pane(id.clone()));
    env.sessions.split(id.clone(), Axis::Horizontal, false).unwrap();
    assert!(env.sessions.expand_pane(id.clone()));
    assert_eq!(env.sessions.state().focused, Some(id));
}
