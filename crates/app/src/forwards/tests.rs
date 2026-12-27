use super::*;
use crate::backend::mock::{MockBackend, MockForwardLink, MockScenario, method};
use crate::backend::{Backend, BackendError};
use crate::i18n::Text;
use crate::sessions::SessionStatus;
use crate::settings::SortState;
use crate::testing::{make, settle, start};
use rokan_core::forwards::{ForwardDraft, ForwardKind};
use rokan_core::ssh::{Disconnect, ForwardError, ForwardStats, ManagerError, SessionEvent};
use std::sync::Arc;
use std::time::Duration;
use uuid::Uuid;

type Env = crate::testing::Env<Fixture>;

struct Fixture {
    forwards: Arc<Forwards>,
    ids: Vec<String>,
}

async fn env() -> Env {
    env_with(2).await
}

async fn env_with(connections: u32) -> Env {
    let (app, mock, rec) = within(make(MockScenario::Populated { connections, groups: 0 })).await;
    let ids = mock.connections().await.unwrap().iter().map(|profile| profile.id.to_string()).collect();
    let forwards = app.forwards();
    Env {
        app,
        mock,
        rec,
        fixture: Fixture { forwards, ids },
    }
}

pub(crate) fn input(connection: &str, port: u16) -> ForwardInput {
    ForwardInput {
        connection: connection.into(),
        name: format!("fwd-{port}"),
        kind: ForwardKindView::Local,
        bind: "127.0.0.1".into(),
        port: port.to_string(),
        target_host: "db.internal".into(),
        target_port: "5432".into(),
        auto_start: false,
    }
}

fn draft(connection: &str, port: u16, auto_start: bool) -> ForwardDraft {
    ForwardDraft {
        connection: Uuid::parse_str(connection).unwrap(),
        name: format!("fwd-{port}"),
        kind: ForwardKind::Local,
        bind: "127.0.0.1".into(),
        port,
        target_host: "db.internal".into(),
        target_port: 5432,
        auto_start,
    }
}

fn port_in_use() -> BackendError {
    BackendError::Manager(ManagerError::Forward(ForwardError::PortInUse))
}

fn lost() -> SessionEvent {
    SessionEvent::ReconnectFailed(ManagerError::Locked)
}

impl Env {
    async fn saved(&self, connection: usize, port: u16) -> String {
        self.save_input(input(&self.ids[connection], port)).await
    }

    async fn save_input(&self, input: ForwardInput) -> String {
        tokio::time::timeout(Duration::from_secs(5), self.forwards.save(None, input))
            .await
            .expect("saving the test forward timed out")
            .unwrap()
    }

    async fn running(&self, connection: usize, port: u16) -> String {
        let id = self.saved(connection, port).await;
        self.forwards.start(id.clone()).await.unwrap();
        assert_eq!(self.row(&id).state, ForwardState::Running);
        id
    }

    fn row(&self, id: &str) -> ForwardRow {
        self.forwards.state().rows.into_iter().find(|row| row.id == id).unwrap()
    }

    fn starts(&self) -> Vec<String> {
        self.mock.calls().into_iter().filter(|call| call.starts_with(method::START_FORWARD)).collect()
    }

    fn link(&self) -> Arc<MockForwardLink> {
        self.mock.forward_links().last().unwrap().clone()
    }

    fn spawn_start(&self, id: &str) -> tokio::task::JoinHandle<Result<(), AppError>> {
        let (forwards, id) = (self.forwards.clone(), id.to_owned());
        tokio::spawn(async move { forwards.start(id).await })
    }

    fn spawn_stop(&self, id: &str) -> tokio::task::JoinHandle<()> {
        let (forwards, id) = (self.forwards.clone(), id.to_owned());
        tokio::spawn(async move { forwards.stop(id).await })
    }

    fn spawn_save(&self, id: &str, connection: usize, port: u16) -> tokio::task::JoinHandle<Result<String, AppError>> {
        let (forwards, id, input) = (self.forwards.clone(), id.to_owned(), input(&self.ids[connection], port));
        tokio::spawn(async move { forwards.save(Some(id), input).await })
    }

    fn spawn_delete(&self, id: &str) -> tokio::task::JoinHandle<Result<(), AppError>> {
        let (forwards, id) = (self.forwards.clone(), id.to_owned());
        tokio::spawn(async move { forwards.delete(id).await })
    }

    async fn start_dropped(&self) {
        within(async {
            while self.mock.dropped(method::START_FORWARD) != 1 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await;
    }
}

async fn within<T>(work: impl std::future::Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(5), work).await.expect("not done within 5 s")
}

async fn runnable_tasks_wait() {
    tokio::time::sleep(Duration::from_secs(1)).await;
}

#[tokio::test]
async fn starting_twice_runs_one_listener_until_stopped() {
    let env = env().await;
    let id = env.saved(0, 8080).await;
    let gate = env.mock.gate(method::START_FORWARD, 1);
    let first = env.spawn_start(&id);
    within(gate.entered()).await;
    assert_eq!(env.row(&id).state, ForwardState::Starting);
    within(env.forwards.start(id.clone())).await.unwrap();
    gate.release();
    within(first).await.unwrap().unwrap();
    assert_eq!(env.starts().len(), 1);
    assert_eq!(env.row(&id).state, ForwardState::Running);
    env.forwards.start(id.clone()).await.unwrap();
    assert_eq!(env.starts().len(), 1);
    let row = env.row(&id);
    assert_eq!((row.state, row.detail.clone()), (ForwardState::Running, None));
    assert!(row.since.is_some());
    assert_eq!(env.forwards.state().active, 1);
    assert_eq!(env.starts(), [format!("{} interactive=true", method::START_FORWARD)]);

    env.forwards.stop(id.clone()).await;
    let row = env.row(&id);
    assert_eq!((row.state, row.since), (ForwardState::Stopped, None));
    assert_eq!(env.forwards.state().active, 0);
    assert_eq!(env.link().stops(), 1);
}

#[tokio::test]
async fn events_drive_state_and_restart_after_failure() {
    let env = env().await;
    let id = env.running(0, 8080).await;
    let link = env.link();
    let reconnecting = SessionEvent::Reconnecting {
        attempt: 2,
        delay: Duration::from_secs(4),
    };
    let steps = [
        (SessionEvent::Disconnected(Disconnect::Io("reset".into())), ForwardState::Reconnecting),
        (reconnecting, ForwardState::Reconnecting),
        (SessionEvent::Reconnected, ForwardState::Running),
        (lost(), ForwardState::Failed),
    ];
    for (event, expected) in steps {
        link.emit(event);
        let row = env.row(&id);
        assert_eq!(row.state, expected);
        assert_eq!(row.detail.is_some(), expected != ForwardState::Running, "{row:?}");
        assert_eq!(env.forwards.state().active, 1);
    }
    assert_eq!(env.row(&id).detail, Some(Text::new("error-locked").render("en")));
    assert_eq!(link.stops(), 0);
    env.forwards.start(id.clone()).await.unwrap();
    assert_eq!(link.stops(), 1);
    assert_eq!(
        env.starts(),
        [
            format!("{} interactive=true", method::START_FORWARD),
            format!("{} interactive=true", method::START_FORWARD)
        ]
    );
    assert!(!Arc::ptr_eq(&link, &env.link()));
    assert_eq!(env.row(&id).state, ForwardState::Running);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancel_pending_start() {
    for action in ["stop", "delete", "shutdown"] {
        let env = env().await;
        let id = env.saved(0, 8080).await;
        let gate = env.mock.gate(method::START_FORWARD, 1);
        let starting = env.spawn_start(&id);
        within(gate.entered()).await;
        match action {
            "stop" => {
                within(env.forwards.stop(id.clone())).await;
                assert_eq!(env.row(&id).state, ForwardState::Stopped);
                env.start_dropped().await;
                within(starting).await.unwrap().unwrap();
                within(env.forwards.start(id.clone())).await.unwrap();
                assert_eq!(env.starts().len(), 2);
                assert_eq!(env.row(&id).state, ForwardState::Running);
            }
            "delete" => {
                within(env.forwards.delete(id.clone())).await.unwrap();
                assert!(env.forwards.state().rows.is_empty());
                env.start_dropped().await;
                within(starting).await.unwrap().unwrap();
            }
            _ => {
                let app = env.app.clone();
                let shutdown = tokio::task::spawn_blocking(move || app.shutdown());
                env.start_dropped().await;
                within(shutdown).await.unwrap();
                let _ = within(starting).await.unwrap();
            }
        }
        gate.release();
        settle(&env.app).await;
        assert_eq!(env.mock.forward_links().len(), usize::from(action == "stop"), "{action}");
        if action == "stop" {
            assert_eq!(env.row(&id).state, ForwardState::Running);
        } else if action == "shutdown" {
            assert!(env.forwards.start(id).await.is_err());
        }
    }
}

#[tokio::test]
async fn edit_and_delete_failures_keep_the_saved_rule_reusable() {
    let env = env().await;
    let id = env.running(0, 8080).await;
    let old = env.link();
    let gate = env.mock.gate(method::STOP_FORWARD, 1);
    let saving = env.spawn_save(&id, 0, 9090);
    within(gate.entered()).await;
    let during_stop = env.row(&id).port;
    within(env.forwards.reload()).await.unwrap();
    assert_eq!((during_stop, env.row(&id).port), (8080, 8080));
    assert_eq!((old.stops(), env.starts().len()), (0, 1));
    gate.release();
    within(saving).await.unwrap().unwrap();
    assert_eq!((old.stops(), env.row(&id).port), (1, 9090));
    assert_eq!(env.link().forward.draft.port, 9090);
    let new = env.link();
    assert!(new.interactive);
    env.mock.fail_next(method::SAVE_FORWARD, BackendError::Unavailable);
    assert!(env.forwards.save(Some(id.clone()), input(&env.ids[0], 9191)).await.is_err());
    assert_eq!(new.stops(), 0);
    let row = env.row(&id);
    assert_eq!((row.state, row.port), (ForwardState::Running, 9090));
    assert_eq!(env.mock.forward_links().len(), 2);

    let reads = || env.mock.calls().iter().filter(|call| *call == method::FORWARDS).count();
    let before = reads();
    env.mock.fail_next(method::DELETE_FORWARD, BackendError::Unavailable);
    assert!(env.forwards.delete(id.clone()).await.is_err());
    assert_eq!(reads(), before + 1);
    assert_eq!(env.row(&id).state, ForwardState::Stopped, "failed delete");
    within(env.forwards.start(id.clone())).await.unwrap();
    assert_eq!(env.row(&id).state, ForwardState::Running);
}

#[tokio::test]
async fn deleting_the_connection_clears_its_forwards() {
    let env = env().await;
    let running = env.running(0, 8080).await;
    let running_link = env.link();
    let failed = env.running(0, 8081).await;
    let failed_link = env.link();
    failed_link.emit(lost());
    assert_eq!(env.row(&failed).state, ForwardState::Failed);
    let other = env.running(1, 8090).await;
    let other_link = env.link();
    let starting = env.saved(0, 8082).await;
    let gate = env.mock.gate(method::START_FORWARD, 4);
    let pending = env.spawn_start(&starting);
    gate.entered().await;
    assert_eq!(env.row(&starting).state, ForwardState::Starting);

    env.app.hosts().delete(vec![env.ids[0].clone()], Vec::new()).await.unwrap();
    let ids: Vec<String> = env.forwards.state().rows.into_iter().map(|row| row.id).collect();
    assert_eq!(ids, [other.as_str()]);
    assert_eq!((running_link.stops(), failed_link.stops(), other_link.stops()), (1, 1, 0));
    gate.release();
    pending.await.unwrap().unwrap();
    assert_eq!(env.mock.forward_links().len(), 3);
    assert_eq!(env.row(&other).state, ForwardState::Running);
    assert!(!env.forwards.state().rows.iter().any(|row| row.id == running));
}

async fn auto_env() -> (Env, String, String) {
    let env = env().await;
    let manual = env.mock.save_forward(None, draft(&env.ids[0], 8080, false)).await.unwrap();
    let auto = env.mock.save_forward(None, draft(&env.ids[0], 8081, true)).await.unwrap();
    env.mock.save_forward(None, draft(&env.ids[1], 8082, true)).await.unwrap();
    (env, manual.id.to_string(), auto.id.to_string())
}

fn status(env: &Env, session: &str) -> SessionStatus {
    env.app.sessions().state().sessions.into_iter().find(|s| s.id == session).unwrap().status
}

#[tokio::test]
async fn only_the_first_connected_terminal_starts_auto_forwards() {
    let (env, manual, auto) = auto_env().await;
    let sessions = env.app.sessions();
    let first = sessions.connect(env.ids[0].clone());
    settle(&env.app).await;

    assert_eq!(status(&env, &first), SessionStatus::Connected);
    assert_eq!(env.forwards.inner.lock().connected_hosts, [env.ids[0].clone()]);
    assert_eq!(env.forwards.state().rows.len(), 3);
    assert_eq!(env.row(&auto).state, ForwardState::Running);
    assert_eq!(env.row(&manual).state, ForwardState::Stopped);
    assert_eq!(env.forwards.state().active, 1);
    assert_eq!(env.starts(), [format!("{} interactive=false", method::START_FORWARD)]);
    assert!(!env.link().interactive);
    env.forwards.stop(auto.clone()).await;
    assert_eq!((env.row(&auto).connected, env.row(&auto).status.as_str()), (true, "Stopped"));

    let second = sessions.connect(env.ids[0].clone());
    settle(&env.app).await;
    assert_eq!(env.forwards.inner.lock().connected_hosts, [env.ids[0].clone()]);
    assert_eq!(status(&env, &second), SessionStatus::Connected);
    assert_eq!(env.starts().len(), 1);

    env.mock.emit_session(0, SessionEvent::Disconnected(Disconnect::Io("reset".into())));
    settle(&env.app).await;
    env.mock.emit_session(0, SessionEvent::Reconnected);
    settle(&env.app).await;
    assert_eq!(status(&env, &first), SessionStatus::Connected);
    assert_eq!(env.starts().len(), 1);
    assert_eq!(env.row(&auto).state, ForwardState::Stopped);
}

#[tokio::test]
async fn auto_start_failure_does_not_fail_the_session() {
    let (env, _manual, auto) = auto_env().await;
    env.mock.fail_next(method::START_FORWARD, port_in_use());
    let session = env.app.sessions().connect(env.ids[0].clone());
    settle(&env.app).await;
    assert_eq!(status(&env, &session), SessionStatus::Connected);
    let row = env.row(&auto);
    assert_eq!(row.state, ForwardState::Failed);
    assert_eq!(row.detail, Some(Text::new("error-forward-port-in-use").render("en")));
}

#[tokio::test(start_paused = true)]
async fn restart_waits_for_stop_and_ignores_old_events() {
    let env = env().await;
    let id = env.running(0, 8080).await;
    let old = env.link();
    let gate = env.mock.gate(method::STOP_FORWARD, 1);
    let stopping = env.spawn_stop(&id);
    within(gate.entered()).await;
    assert_eq!(env.row(&id).state, ForwardState::Stopped);
    let starting = env.spawn_start(&id);
    runnable_tasks_wait().await;
    assert_eq!(env.starts().len(), 1);
    gate.release();
    within(stopping).await.unwrap();
    within(starting).await.unwrap().unwrap();
    assert_eq!(old.stops(), 1);
    assert_eq!(env.starts().len(), 2);
    assert_eq!(env.row(&id).state, ForwardState::Running);
    old.emit(lost());
    assert_eq!(env.row(&id).state, ForwardState::Running);
}

#[tokio::test(start_paused = true)]
async fn deleting_a_rule_refuses_starts_even_if_reload_fails() {
    for case in ["normal", "failed reload"] {
        let env = env().await;
        let id = env.saved(0, 8080).await;
        env.forwards.set_filter(filter(ForwardScope::All, None, Some(&env.ids[0])));
        let gate = env.mock.gate(method::DELETE_FORWARD, 1);
        if case == "failed reload" {
            env.mock.fail_next(method::FORWARDS, BackendError::Unavailable);
        }
        let deleting = env.spawn_delete(&id);
        within(gate.entered()).await;
        let starting = env.spawn_start(&id);
        runnable_tasks_wait().await;
        assert!(env.starts().is_empty());
        gate.release();
        within(deleting).await.unwrap().unwrap();
        assert!(within(starting).await.unwrap().is_err());
        assert!(env.starts().is_empty());
        assert!(env.forwards.state().rows.is_empty());
        let state = env.forwards.state();
        assert_eq!(state.refresh_error.is_some(), case == "failed reload", "{case}");
        assert_eq!((state.total, state.filter), (0, ForwardFilter::default()));
        assert!(!state.rows.iter().any(|row| row.id == id));
        assert!(within(env.forwards.start(id)).await.is_err());
        assert!(env.starts().is_empty());
    }
}

#[tokio::test]
async fn queued_auto_start_rechecks_the_rule_after_delete_or_move() {
    for action in ["delete", "move"] {
        let (env, _manual, auto) = auto_env().await;
        env.forwards.reload().await.unwrap();
        let (gate, writing) = if action == "delete" {
            let gate = env.mock.gate(method::DELETE_FORWARD, 1);
            env.mock.fail_next(method::FORWARDS, BackendError::Unavailable);
            let deleting = env.spawn_delete(&auto);
            (gate, deleting)
        } else {
            let saves = env.mock.calls().iter().filter(|call| *call == method::SAVE_FORWARD).count() as u32;
            let gate = env.mock.gate(method::SAVE_FORWARD, saves + 1);
            let moved = ForwardInput {
                auto_start: true,
                ..input(&env.ids[1], 8081)
            };
            let saving = tokio::spawn({
                let (forwards, auto) = (env.forwards.clone(), auto.clone());
                async move { forwards.save(Some(auto), moved).await.map(|_| ()) }
            });
            (gate, saving)
        };
        within(gate.entered()).await;
        let (inner, id, host) = (
            env.forwards.inner.clone(),
            Uuid::parse_str(&auto).unwrap(),
            Uuid::parse_str(&env.ids[0]).unwrap(),
        );
        let mut queued = Box::pin(async move { inner.auto_start(inner.turn(id, Job::Start), host).await });
        let pending = std::future::poll_fn(|cx| std::task::Poll::Ready(queued.as_mut().poll(cx).is_pending()));
        assert!(pending.await, "the auto start did not wait for the row's turn");
        gate.release();
        within(writing).await.unwrap().unwrap();
        within(queued).await;
        assert!(env.starts().is_empty(), "{action}");
        if action == "move" {
            let row = env.row(&auto);
            assert_eq!((row.state, row.connection.as_str()), (ForwardState::Stopped, env.ids[1].as_str()));
        } else {
            assert!(!env.forwards.state().rows.iter().any(|row| row.id == auto));
        }
    }
}

#[tokio::test(start_paused = true)]
async fn stop_supersedes_a_start_queued_behind_a_save() {
    let env = env().await;
    let id = env.saved(0, 8080).await;
    let gate = env.mock.gate(method::SAVE_FORWARD, 2);
    let saving = env.spawn_save(&id, 0, 9001);
    within(gate.entered()).await;
    let starting = env.spawn_start(&id);
    runnable_tasks_wait().await;
    within(env.forwards.stop(id.clone())).await;
    gate.release();
    within(saving).await.unwrap().unwrap();
    within(starting).await.unwrap().unwrap();
    assert_eq!(env.row(&id).state, ForwardState::Stopped);
    assert!(env.starts().is_empty());
    within(env.forwards.start(id.clone())).await.unwrap();
    assert_eq!(env.row(&id).state, ForwardState::Running);
}

#[tokio::test(start_paused = true)]
async fn saves_of_one_row_apply_in_order() {
    let env = env().await;
    let id = env.running(0, 8080).await;
    let reloads = env.mock.calls().iter().filter(|call| *call == method::FORWARDS).count() as u32;
    let gate = env.mock.gate(method::FORWARDS, reloads + 1);
    let first = env.spawn_save(&id, 0, 9001);
    within(gate.entered()).await;
    let inner = &env.forwards.inner;
    let queued = |port| inner.save(Some(inner.turn(Uuid::parse_str(&id).unwrap(), Job::Save)), draft(&env.ids[0], port, false));
    let second = queued(9002);
    let third = queued(9003);
    gate.release();
    within(first).await.unwrap().unwrap();
    let (last, middle) = within(async { tokio::join!(biased; third, second) }).await;
    middle.unwrap();
    last.unwrap();
    assert_eq!(env.mock.forwards().await.unwrap()[0].draft.port, 9003);
    let row = env.row(&id);
    assert_eq!((row.state, row.port), (ForwardState::Running, 9003));
    let links = env.mock.forward_links();
    assert_eq!(links.iter().map(|link| link.forward.draft.port).collect::<Vec<_>>(), [8080, 9001, 9002, 9003]);
    let (latest, earlier) = links.split_last().unwrap();
    assert_eq!((latest.forward.draft.port, latest.stops()), (9003, 0));
    assert!(earlier.iter().all(|link| link.stops() == 1), "a replaced link still runs");
}

#[tokio::test]
async fn reload_drops_gone_forwards_when_names_fail() {
    let env = env().await;
    let kept = env.running(0, 8080).await;
    let gone = env.running(0, 8081).await;
    let gone_link = env.link();
    env.mock.delete_forward(Uuid::parse_str(&gone).unwrap()).await.unwrap();
    env.mock.fail_next(method::CONNECTIONS, BackendError::Unavailable);
    assert!(env.forwards.reload().await.is_err());
    let ids: Vec<String> = env.forwards.state().rows.into_iter().map(|row| row.id).collect();
    assert_eq!(ids, [kept.as_str()]);
    assert_eq!(gone_link.stops(), 1);
    assert!(env.forwards.state().refresh_error.is_some());

    let not_found = Text::new("forward-not-found").render("en");
    env.mock
        .fail_next(method::FORWARDS, BackendError::Connection(rokan_core::connections::ConnectionError::NotFound));
    assert_eq!(env.forwards.reload().await.unwrap_err().to_string(), not_found);
    assert_eq!(env.forwards.state().refresh_error, Some(not_found));
}

#[tokio::test]
async fn cold_auto_start_survives_a_superseded_load() {
    let (env, _manual, auto) = auto_env().await;
    let cold = env.mock.gate(method::FORWARDS, 1);
    let user = env.mock.gate(method::FORWARDS, 2);
    env.app.sessions().connect(env.ids[0].clone());
    within(cold.entered()).await;
    let reload = tokio::spawn({
        let forwards = env.forwards.clone();
        async move { forwards.reload().await }
    });
    within(user.entered()).await;
    cold.release();
    within(env.rec.until(|_| env.forwards.state().rows.iter().any(|row| row.id == auto))).await;
    user.release();
    within(reload).await.unwrap().unwrap();
    settle(&env.app).await;
    assert_eq!(env.row(&auto).state, ForwardState::Running);
    assert_eq!(env.starts(), [format!("{} interactive=false", method::START_FORWARD)]);
}

#[tokio::test]
async fn auto_start_when_no_other_tab_is_connected() {
    for (case, event) in [
        ("reopen", SessionEvent::Exited(Some(0))),
        (
            "new tab",
            SessionEvent::Reconnecting {
                attempt: 1,
                delay: Duration::from_secs(2),
            },
        ),
    ] {
        let (env, _manual, auto) = auto_env().await;
        let sessions = env.app.sessions();
        let tab = sessions.connect(env.ids[0].clone());
        settle(&env.app).await;
        env.forwards.stop(auto.clone()).await;
        env.mock.emit_session(0, event);
        settle(&env.app).await;
        assert!(env.forwards.inner.lock().connected_hosts.is_empty());
        let tab = if case == "reopen" {
            sessions.reconnect(tab.clone()).unwrap();
            tab
        } else {
            sessions.connect(env.ids[0].clone())
        };
        settle(&env.app).await;
        assert_eq!(status(&env, &tab), SessionStatus::Connected);
        assert_eq!(env.starts().len(), 2, "{case}");
        assert_eq!(env.row(&auto).state, ForwardState::Running);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn shutdown_initiates_every_stop_at_once() {
    let env = env().await;
    env.running(0, 8080).await;
    env.running(1, 8081).await;
    let gate = env.mock.gate(method::STOP_FORWARD, 1);
    let app = env.app.clone();
    let shutdown = tokio::task::spawn_blocking(move || app.shutdown());
    within(gate.entered()).await;
    let stopped = || env.mock.forward_links().iter().filter(|link| link.stops() == 1).count();
    within(async {
        while stopped() != 1 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await;
    gate.release();
    within(shutdown).await.unwrap();
    assert_eq!(stopped(), 2);
}

fn with(connection: &str, kind: ForwardKindView, bind: &str, port: u16, target: (&str, u16)) -> ForwardInput {
    ForwardInput {
        kind,
        bind: bind.into(),
        target_host: target.0.into(),
        target_port: target.1.to_string(),
        ..input(connection, port)
    }
}

fn ports(state: &ForwardsSnapshot) -> Vec<u16> {
    state.rows.iter().map(|row| row.port).collect()
}

fn sections(state: &ForwardsSnapshot) -> Vec<(Option<String>, String, u32, u32)> {
    state
        .sections
        .iter()
        .map(|section| (section.group.clone(), section.title.clone(), section.start, section.count))
        .collect()
}

fn filter(scope: ForwardScope, kind: Option<ForwardKindView>, connection: Option<&str>) -> ForwardFilter {
    ForwardFilter {
        query: String::new(),
        scope,
        kind,
        connection: connection.map(str::to_owned),
    }
}

async fn grouped() -> (Env, String, String) {
    let env = env_with(4).await;
    let ops = env.mock.create_group(None, "ops".into()).await.unwrap().id;
    let dev = env.mock.create_group(None, "dev".into()).await.unwrap().id;
    let id = |i: usize| Uuid::parse_str(&env.ids[i]).unwrap();
    env.mock.move_connections(vec![id(0), id(1)], Some(ops)).await.unwrap();
    env.mock.move_connections(vec![id(2)], Some(dev)).await.unwrap();
    (env, ops.to_string(), dev.to_string())
}

async fn five(env: &Env) -> Vec<String> {
    let mut ids = Vec::new();
    for (connection, port) in [(0, 8001), (3, 8002), (1, 8003), (2, 8004), (0, 8005)] {
        ids.push(env.saved(connection, port).await);
    }
    ids
}

#[tokio::test]
async fn sections_and_sort_survive_reloads() {
    let (env, ops, dev) = grouped().await;
    let ids = five(&env).await;
    let state = env.forwards.state();
    assert_eq!(ports(&state), [8004, 8003, 8001, 8005, 8002]);
    let hosts: Vec<(&str, &str)> = state.rows.iter().map(|row| (row.host.as_str(), row.group.as_str())).collect();
    assert_eq!(hosts, [("web-3", "dev"), ("cache-2", "ops"), ("db-1", "ops"), ("db-1", "ops"), ("db-4", "")]);
    assert_eq!(
        sections(&state),
        [
            (Some(dev), "dev 1".to_owned(), 0, 1),
            (Some(ops), "ops 3".to_owned(), 1, 3),
            (None, "Ungrouped 1".to_owned(), 4, 1),
        ]
    );
    let unsorted = sections(&state);
    assert_eq!(
        state.sort,
        SortState {
            column: "host".into(),
            ascending: true
        }
    );

    env.forwards.set_sort("listen".into(), false).await.unwrap();
    let state = env.forwards.state();
    assert_eq!(ports(&state), [8004, 8005, 8003, 8001, 8002]);
    assert_eq!(sections(&state), unsorted);
    assert_eq!(
        state.sort,
        SortState {
            column: "listen".into(),
            ascending: false
        }
    );
    env.forwards.set_sort("listen".into(), true).await.unwrap();
    assert_eq!(ports(&env.forwards.state()), [8004, 8001, 8003, 8005, 8002]);

    env.forwards.start(ids[4].clone()).await.unwrap();
    env.forwards.set_sort("status".into(), true).await.unwrap();
    let state = env.forwards.state();
    assert_eq!(ports(&state), [8004, 8005, 8003, 8001, 8002]);
    assert_eq!(sections(&state), unsorted);

    assert!(env.forwards.set_sort("toggle".into(), true).await.is_err());
    assert!(env.forwards.set_sort("bogus".into(), true).await.is_err());
    let saved = SortState {
        column: "status".into(),
        ascending: true,
    };
    assert_eq!(env.forwards.state().sort, saved);

    let mock = MockBackend::new(MockScenario::FirstRun);
    mock.set_settings(env.mock.settings());
    mock.fail_next(method::FORWARDS, BackendError::Unavailable);
    let (app, _rec) = within(start(mock, "en-US")).await;
    let forwards = app.forwards();
    assert!(forwards.state().loading);
    assert!(forwards.reload().await.is_err());
    assert_eq!(forwards.state().sort, saved);
    assert!(forwards.state().loading);
    forwards.reload().await.unwrap();
    assert!(!forwards.state().loading);
    assert_eq!(forwards.state().sort, saved);
}

#[tokio::test]
async fn filter_by_scope_kind_and_host() {
    let env = env().await;
    let (first, second) = (env.ids[0].clone(), env.ids[1].clone());
    let local = env.running(0, 8080).await;
    env.save_input(with(&first, ForwardKindView::Remote, "localhost", 9000, ("127.0.0.1", 3000)))
        .await;
    let dynamic = env.save_input(with(&second, ForwardKindView::Dynamic, "127.0.0.1", 1080, ("", 0))).await;
    env.mock.fail_next(method::START_FORWARD, port_in_use());
    assert!(env.forwards.start(dynamic).await.is_err());
    env.saved(1, 8081).await;
    assert_eq!(env.row(&local).state, ForwardState::Running);
    let full = env.forwards.state();
    assert_eq!(ports(&full), [1080, 8081, 8080, 9000]);

    let cases = [
        (filter(ForwardScope::Running, None, None), vec![8080], (4, 1, 2, 1)),
        (filter(ForwardScope::Stopped, None, None), vec![8081, 9000], (4, 1, 2, 1)),
        (filter(ForwardScope::Failed, None, None), vec![1080], (4, 1, 2, 1)),
        (filter(ForwardScope::All, Some(ForwardKindView::Local), None), vec![8081, 8080], (2, 1, 1, 0)),
        (filter(ForwardScope::All, None, Some(&first)), vec![8080, 9000], (2, 1, 1, 0)),
        (
            filter(ForwardScope::Stopped, Some(ForwardKindView::Local), Some(&second)),
            vec![8081],
            (1, 0, 1, 0),
        ),
        (filter(ForwardScope::All, Some(ForwardKindView::Remote), Some(&second)), vec![], (0, 0, 0, 0)),
        (filter(ForwardScope::All, None, None), vec![1080, 8081, 8080, 9000], (4, 1, 2, 1)),
    ];
    for (filter, expected, chips) in cases {
        env.forwards.set_filter(filter.clone());
        let state = env.forwards.state();
        assert_eq!(state.filter, filter);
        assert_eq!(ports(&state), expected, "{filter:?}");
        let c = state.chips;
        assert_eq!((c.all, c.running, c.stopped, c.failed), chips, "{filter:?}");
        assert_eq!(state.new_connection, filter.connection, "{filter:?}");
        assert_eq!(
            (state.total, state.running, state.stopped, state.failed, state.active),
            (4, 1, 2, 1, 2),
            "{filter:?}"
        );
        assert_eq!((state.local, state.remote, state.dynamic), (2, 1, 1), "{filter:?}");
        assert_eq!(state.running_rows.iter().map(|row| row.port).collect::<Vec<_>>(), [8080], "{filter:?}");
        assert_eq!((&state.all_rows, &state.all_sections), (&full.rows, &full.sections), "{filter:?}");
        let hosts: Vec<(&str, &str, u32, bool)> = state
            .hosts
            .iter()
            .map(|host| (host.connection.as_str(), host.name.as_str(), host.count, host.running))
            .collect();
        assert_eq!(hosts, [(second.as_str(), "cache-2", 2, false), (first.as_str(), "db-1", 2, true)]);
    }
    env.forwards.select(ForwardListing::Page, Some(local.clone()));
    let state = env.forwards.state();
    assert_eq!(state.new_connection, Some(first.clone()));
    assert_eq!(state.stop_all_note, "Stopping “fwd-8080” will close connections through these ports.");
    env.forwards.set_filter(filter(ForwardScope::All, None, Some(&second)));
    env.forwards.stop(local).await;
    let state = env.forwards.state();
    assert_eq!(state.new_connection, Some(second));
    assert_eq!(state.stop_all_note, "Connections through these ports will close.");
}

#[tokio::test]
async fn an_edit_that_crosses_the_remote_side_resets_the_bind() {
    use ForwardKindView::{Dynamic, Local, Remote};
    let env = env().await;
    env.forwards.begin_new(ForwardOrigin::Page, None);
    let cases = [
        (Local, "::1", "::1"),
        (Dynamic, "::1", "::1"),
        (Remote, "::1", "localhost"),
        (Remote, "", ""),
        (Local, "", "127.0.0.1"),
    ];
    for (kind, bind, expected) in cases {
        env.forwards.update_edit(with("", kind, bind, 8080, ("", 0)));
        assert_eq!(env.forwards.presentation().editing.unwrap().input.bind, expected, "{kind:?} {bind}");
    }
}

#[tokio::test]
async fn host_counts_combine_nonadjacent_rules_and_include_later_running_rows() {
    let env = env_with(32).await;
    for host in &env.ids {
        env.mock.save_forward(None, draft(host, 8080, false)).await.unwrap();
    }
    let last = env.mock.save_forward(None, draft(&env.ids[0], 8081, false)).await.unwrap();
    env.forwards.reload().await.unwrap();
    env.forwards.start(last.id.to_string()).await.unwrap();
    let hosts = env.forwards.state().hosts;
    assert_eq!(hosts.len(), env.ids.len());
    for host in hosts {
        let repeated = host.connection == env.ids[0];
        assert_eq!((host.count, host.running), (if repeated { 2 } else { 1 }, repeated));
    }
}

#[tokio::test]
async fn filter_drops_a_host_after_its_last_rule_is_removed_or_moved() {
    for (case, scope) in [("delete", ForwardScope::Stopped), ("move", ForwardScope::All)] {
        let env = env().await;
        env.saved(0, 8080).await;
        let moved = env.saved(1, 8081).await;
        env.forwards.set_filter(filter(scope, None, Some(&env.ids[1])));
        assert_eq!(ports(&env.forwards.state()), [8081], "{case}");
        if case == "delete" {
            env.forwards.delete(moved).await.unwrap();
            assert_eq!(ports(&env.forwards.state()), [8080]);
        } else {
            env.mock.fail_next(method::FORWARDS, BackendError::Unavailable);
            env.forwards.save(Some(moved.clone()), input(&env.ids[0], 8082)).await.unwrap();
            let state = env.forwards.state();
            assert!(state.refresh_error.is_some());

            assert_eq!(env.row(&moved).port, 8082);
        }
        assert_eq!(env.forwards.state().filter, filter(scope, None, None), "{case}");
    }
}

#[tokio::test(start_paused = true)]
async fn stored_drafts_render_normalized_addresses_and_live_traffic() {
    let env = env().await;
    let host = env.ids[0].clone();
    let v4 = env
        .save_input(ForwardInput {
            name: "  db  ".into(),
            port: "08080".into(),
            auto_start: true,
            ..input(&host, 0)
        })
        .await;
    let socks = env.save_input(with(&host, ForwardKindView::Dynamic, "127.0.0.1", 1080, ("ignored", 7))).await;

    let v6 = env.save_input(with(&host, ForwardKindView::Local, "::1", 8081, ("fe80::1", 22))).await;
    let remote = env
        .save_input(with(&host, ForwardKindView::Remote, "localhost", 9000, ("127.0.0.1", 3000)))
        .await;
    let anywhere = env.save_input(with(&host, ForwardKindView::Remote, "", 9001, ("127.0.0.1", 3001))).await;

    let bare = env.save_input(with(&host, ForwardKindView::Remote, "::1", 9002, ("fe80::2", 3002))).await;
    let bracketed = env.save_input(with(&host, ForwardKindView::Remote, "[::1]", 9003, ("[fe80::3]", 3003))).await;
    let wildcard = env.save_input(with(&env.ids[1], ForwardKindView::Remote, "", 9000, ("127.0.0.1", 3000))).await;
    let both = |id: &str| (env.forwards.address(id.into()), env.forwards.url(id.into()));
    assert_eq!(both(&v4), ("127.0.0.1:8080".to_owned(), Some("http://127.0.0.1:8080".to_owned())));
    assert_eq!(both(&v6), ("[::1]:8081".to_owned(), Some("http://[::1]:8081".to_owned())));
    assert_eq!(both(&wildcard), ("*:9000".to_owned(), None));
    assert_eq!(both(&socks), ("127.0.0.1:1080".to_owned(), None));
    assert_eq!(both("missing"), (String::new(), None));
    let text = |id: &str| {
        let row = env.row(id);
        (row.listen, row.target)
    };
    assert_eq!(text(&v4), ("127.0.0.1:8080".to_owned(), "db.internal:5432".to_owned()));
    assert_eq!(text(&v6), ("[::1]:8081".to_owned(), "[fe80::1]:22".to_owned()));
    assert_eq!(text(&remote), ("localhost:9000".to_owned(), "Local 127.0.0.1:3000".to_owned()));
    assert_eq!(text(&anywhere), ("*:9001".to_owned(), "Local 127.0.0.1:3001".to_owned()));
    assert_eq!(text(&socks), ("127.0.0.1:1080".to_owned(), "Specified by client".to_owned()));
    assert_eq!(text(&bare), ("[::1]:9002".to_owned(), "Local [fe80::2]:3002".to_owned()));
    assert_eq!(text(&bracketed), ("[::1]:9003".to_owned(), "Local [fe80::3]:3003".to_owned()));

    env.forwards.set_filter(filter(ForwardScope::Running, None, None));
    let expected = ForwardInput {
        name: "db".into(),
        port: "8080".into(),
        auto_start: true,
        ..input(&host, 0)
    };
    assert_eq!(env.forwards.input(v4.clone()), Some(expected));
    let socks = env.forwards.input(socks).unwrap();
    assert_eq!(
        (socks.kind, socks.target_host.as_str(), socks.target_port.as_str()),
        (ForwardKindView::Dynamic, "", "")
    );
    assert_eq!(env.forwards.input("missing".into()), None);
    env.forwards.set_filter(filter(ForwardScope::All, None, None));
    let row = env.row(&v4);
    assert_eq!((row.status.as_str(), row.traffic_text.as_str()), ("Host disconnected", "0 B"));

    env.forwards.start(v4.clone()).await.unwrap();
    env.link().set_stats(ForwardStats {
        open: 2,
        total: 5,
        sent: 1024,
        received: 2048,
    });
    within(env.rec.until(|_| env.row(&v4).open == 2)).await;
    let row = env.row(&v4);
    assert_eq!(row.status, "Connections 2 · 3.0 KB");
    assert_eq!(row.traffic_text, "3.0 KB");
    assert_eq!(row.speed, "↓ 2.0 KB/s ↑ 1.0 KB/s");

    env.link().emit(SessionEvent::Disconnected(Disconnect::Io("reset".into())));
    let row = env.row(&v4);
    assert_eq!(row.state, ForwardState::Reconnecting);
    assert_eq!(
        (row.status.as_str(), row.detail.as_deref()),
        ("Reconnecting", Some("Connection lost, reconnecting"))
    );
    assert_eq!(env.forwards.details(v4.clone()).reason, row.detail);
    assert_eq!((row.speed.as_str(), row.traffic_text.as_str()), ("", "3.0 KB"));

    env.link().emit(lost());
    let row = env.row(&v4);
    assert_eq!(row.state, ForwardState::Failed);
    assert!(row.since.is_some());
    assert_eq!((row.received_rates.len(), row.speed.as_str()), (0, ""));

    env.forwards.stop(v4.clone()).await;
    assert_eq!((env.row(&v4).connected, env.row(&v4).status.as_str()), (false, "Host disconnected"));
}

#[tokio::test(start_paused = true)]
async fn a_reconnect_starts_a_new_traffic_segment() {
    let env = env().await;
    let id = env.running(0, 8080).await;
    let link = env.link();
    let stats = |sent, received| ForwardStats {
        open: 1,
        total: 1,
        sent,
        received,
    };
    sleep(SAMPLE / 2).await;
    for n in [1, 2] {
        link.set_stats(stats(100 * n, 1000 * n));
        sleep(SAMPLE).await;
    }
    link.emit(SessionEvent::Disconnected(Disconnect::Io("reset".into())));
    let lost = env.row(&id);
    assert_eq!(
        (lost.state, lost.received_rates.len(), lost.speed.as_str()),
        (ForwardState::Reconnecting, 0, "")
    );
    sleep(SAMPLE).await;
    assert!(env.row(&id).received_rates.is_empty());

    link.emit(SessionEvent::Reconnected);
    link.set_stats(stats(250, 2500));
    sleep(SAMPLE).await;
    let back = env.row(&id);
    assert_eq!(back.received_rates.iter().flatten().copied().collect::<Vec<u64>>(), [500]);
    assert_eq!((back.speed.as_str(), back.traffic_text), ("↓ 500 B/s ↑ 50 B/s", format::bytes(2750)));
}

#[tokio::test(start_paused = true)]
async fn the_traffic_history_keeps_the_last_minute() {
    let env = env().await;
    let id = env.running(0, 8080).await;
    let row = env.row(&id);
    assert_eq!((row.received_rates.len(), row.sent_rates.len(), row.speed.as_str()), (0, 0, ""));
    let link = env.link();
    let (mut sent, mut received) = (0, 0);
    sleep(SAMPLE / 2).await;
    let notices = || env.rec.changed().iter().filter(|&&model| model == ModelId::Forwards).count();
    let tray = || env.rec.changed().iter().filter(|&&model| model == ModelId::Tray).count();
    let baseline = tray();
    let before = notices();
    for _ in 0..3 {
        (sent, received) = (sent + 100, received + 1000);
        link.set_stats(ForwardStats {
            open: 1,
            total: 1,
            sent,
            received,
        });
        sleep(SAMPLE).await;
    }
    assert_eq!(notices() - before, 3);
    let early = env.row(&id);
    assert_eq!((early.received_rates.len(), early.sent_rates.len()), (HISTORY, HISTORY));
    assert!(early.received_rates[..HISTORY - 3].iter().all(Option::is_none));
    assert_eq!(early.received_rates[HISTORY - 3..], [Some(1000); 3]);
    assert_eq!(early.sent_rates[HISTORY - 3..], [Some(100); 3]);
    assert_eq!(early.speed, "↓ 1000 B/s ↑ 100 B/s");

    for _ in 0..HISTORY {
        received += 3000;
        link.set_stats(ForwardStats {
            open: 1,
            total: 1,
            sent,
            received,
        });
        sleep(SAMPLE).await;
    }
    let full = env.row(&id);
    assert!(full.received_rates.iter().all(|rate| *rate == Some(3000)));
    assert!(full.sent_rates.iter().all(|rate| *rate == Some(0)));
    assert_eq!(full.speed, "↓ 2.9 KB/s ↑ 0 B/s");

    sleep(SAMPLE * (HISTORY as u32 + 1)).await;
    assert!(env.row(&id).received_rates.iter().all(|rate| *rate == Some(0)));
    let idle = notices();
    sleep(SAMPLE * 3).await;
    assert_eq!(notices(), idle);
    assert_eq!(tray(), baseline);

    assert_eq!(env.row(&id).speed, "↓ 0 B/s ↑ 0 B/s");
    env.forwards.stop(id.clone()).await;
    link.set_stats(ForwardStats {
        open: 0,
        total: 3,
        sent: 50,
        received: 60,
    });
    tokio::time::sleep(Duration::from_millis(2500)).await;

    assert_eq!(env.row(&id).total, 0);
    env.forwards.start(id.clone()).await.unwrap();
    assert_eq!(env.row(&id).received_rates.len(), 0);
}

#[tokio::test]
async fn a_failed_group_read_keeps_the_last_sections() {
    let (env, ops, dev) = grouped().await;
    let cache = env.saved(2, 8004).await;
    env.saved(0, 8001).await;
    let before = vec![(Some(dev), "dev 1".to_owned(), 0, 1), (Some(ops.clone()), "ops 1".to_owned(), 1, 1)];
    assert_eq!(sections(&env.forwards.state()), before);

    let moved = Uuid::parse_str(&env.ids[2]).unwrap();
    env.mock.move_connections(vec![moved], Some(Uuid::parse_str(&ops).unwrap())).await.unwrap();
    env.mock.fail_next(method::GROUPS, BackendError::Unavailable);
    assert!(env.forwards.reload().await.is_err());
    let state = env.forwards.state();
    assert_eq!(sections(&state), before);
    assert_eq!(env.row(&cache).group, "dev");
    assert!(state.refresh_error.is_some());

    env.forwards.reload().await.unwrap();
    let state = env.forwards.state();
    assert_eq!(sections(&state), [(Some(ops), "ops 2".to_owned(), 0, 2)]);
    assert_eq!(env.row(&cache).group, "ops");
    assert_eq!(state.refresh_error, None);
}

fn menu(env: &Env, id: &str) -> Vec<(ForwardAction, bool)> {
    env.forwards.menu(id.into()).into_iter().map(|item| (item.action, item.enabled)).collect()
}

#[tokio::test]
async fn menu_follows_state_and_kind() {
    use ForwardAction::{CopyAddress, Delete, Edit, OpenInBrowser, RouteTest, Start, Stop};
    let actions = |start, stop, browse| {
        [
            (Start, start),
            (Stop, stop),
            (Edit, true),
            (RouteTest, true),
            (CopyAddress, true),
            (OpenInBrowser, browse),
            (Delete, true),
        ]
    };
    let env = env().await;
    let host = env.ids[0].clone();
    let local = env.saved(0, 8080).await;
    assert_eq!(menu(&env, &local), actions(true, false, false));
    env.forwards.start(local.clone()).await.unwrap();
    assert_eq!(menu(&env, &local), actions(false, true, true));
    let running_link = env.link();
    let anywhere = env.save_input(with(&host, ForwardKindView::Remote, "", 9000, ("127.0.0.1", 3000))).await;
    assert_eq!(
        menu(&env, &anywhere),
        [
            (Start, true),
            (Stop, false),
            (Edit, true),
            (RouteTest, true),
            (CopyAddress, false),
            (Delete, true)
        ]
    );
    let remote = env
        .save_input(with(&host, ForwardKindView::Remote, "localhost", 9001, ("127.0.0.1", 3001)))
        .await;
    assert_eq!(
        menu(&env, &remote),
        [
            (Start, true),
            (Stop, false),
            (Edit, true),
            (RouteTest, true),
            (CopyAddress, true),
            (Delete, true)
        ]
    );
    let socks = env.save_input(with(&host, ForwardKindView::Dynamic, "127.0.0.1", 1080, ("", 0))).await;
    assert_eq!(
        menu(&env, &socks),
        [(Start, true), (Stop, false), (Edit, true), (CopyAddress, true), (Delete, true)]
    );

    running_link.emit(lost());
    assert_eq!(env.row(&local).state, ForwardState::Failed);
    assert_eq!(menu(&env, &local), actions(true, true, false));

    env.mock.fail_next(method::START_FORWARD, port_in_use());
    assert!(env.forwards.start(remote.clone()).await.is_err());
    assert_eq!(env.row(&remote).state, ForwardState::Failed);
    assert_eq!(menu(&env, &remote)[..2], [(Start, true), (Stop, true)]);
    env.forwards.stop(remote.clone()).await;
    assert_eq!(env.row(&remote).state, ForwardState::Stopped);
    assert_eq!(menu(&env, &remote)[..2], [(Start, true), (Stop, false)]);

    assert!(env.forwards.menu("missing".into()).is_empty());
}

#[tokio::test]
async fn activity_lists_open_connections_newest_first() {
    let env = env().await;
    let id = env.running(0, 8080).await;
    let utc = |id: &str| env.forwards.inner.lock().details(id, 0, &TimeZone::UTC, "en");
    assert!(utc(&id).connections.is_empty());
    let at = |second: u64| UNIX_EPOCH + Duration::from_secs(second);
    let channel = |n: u64| rokan_core::ssh::ForwardChannel {
        client: format!("127.0.0.1:{}", 50000 + n),
        opened: at(3600 * 14 + 60 + n),
        sent: n * 1024,
        received: 1024,
    };
    env.link().set_channels((0..CONNECTIONS as u64 + 5).map(channel).collect());
    let connections = utc(&id).connections;
    assert_eq!(connections.len(), CONNECTIONS);
    assert_eq!(
        connections[0],
        ForwardConnection {
            client: "127.0.0.1:50024".into(),
            opened: "14:01:24".into(),
            traffic: "25.0 KB".into(),
        }
    );
    assert_eq!(connections[CONNECTIONS - 1].client, "127.0.0.1:50005");
    let since = env.row(&id).since.unwrap();
    let details = env.forwards.inner.lock().details(&id, since, &TimeZone::UTC, "en");
    let uptime = |details: &ForwardDetails| details.lines.iter().find(|line| line.id == "since").map(|line| line.value.clone());
    assert_eq!(uptime(&details), Some(format::duration_in(0, "en")));
    assert_eq!(details.open.as_deref(), Some("Current Connections 0"));

    env.forwards.stop(id.clone()).await;
    let details = utc(&id);
    assert_eq!((details.connections.len(), details.open.as_ref(), uptime(&details)), (0, None, None));
    assert_eq!(env.forwards.details(Uuid::nil().to_string()), ForwardDetails::default());
}

#[tokio::test]
async fn activity_and_failure_details_follow_retries_and_stops() {
    let (env, manual, auto) = auto_env().await;
    let texts = |id: &str| {
        let events = env.forwards.details(id.to_owned()).events;
        assert!(events.iter().all(|event| !event.time.is_empty()));
        events.into_iter().map(|event| event.text).collect::<Vec<_>>()
    };
    let host = env.mock.connections().await.unwrap()[0].name.clone();
    env.app.sessions().connect(env.ids[0].clone());
    settle(&env.app).await;
    assert_eq!(texts(&auto), [format!("Started · with {host}")]);
    assert!(texts(&manual).is_empty());

    env.mock.fail_next(method::START_FORWARD, port_in_use());
    assert!(env.forwards.start(manual.clone()).await.is_err());

    let row = env.row(&manual);
    assert_eq!(row.state, ForwardState::Failed);
    assert_eq!(row.detail, Some(Text::new("error-forward-port-in-use").render("en")));
    assert_eq!(env.forwards.state().failed, 1);

    let failed = format!("Failed · {}", Text::new("error-forward-port-in-use").render("en"));
    assert_eq!(texts(&manual), std::slice::from_ref(&failed));
    env.forwards.start(manual.clone()).await.unwrap();
    let row = env.row(&manual);
    assert_eq!((row.state, row.detail), (ForwardState::Running, None));
    assert_eq!(env.forwards.state().failed, 0, "retry clears failure");
    env.link().emit(lost());
    let gave_up = format!("Failed · {}", env.row(&manual).status);
    env.forwards.stop(manual.clone()).await;
    assert_eq!(texts(&manual), ["Stopped", &gave_up, "Started", &failed]);
    env.forwards.stop(manual.clone()).await;
    assert_eq!(texts(&manual).len(), 4);

    let created = env.saved(1, 9000).await;
    assert_eq!(texts(&created), ["Created"]);
    for _ in 0..EVENTS {
        env.forwards.start(created.clone()).await.unwrap();
        env.forwards.stop(created.clone()).await;
    }
    let events = texts(&created);
    assert_eq!(events.len(), EVENTS);
    assert_eq!((events[0].as_str(), events[EVENTS - 1].as_str()), ("Stopped", "Started"));

    env.forwards.delete(created.clone()).await.unwrap();
    assert!(!env.forwards.inner.lock().events.contains_key(&Uuid::parse_str(&created).unwrap()));
}

#[tokio::test]
async fn host_choices_and_previews_follow_saved_rules_and_new_hosts() {
    let env = env_with(4).await;
    env.saved(2, 8080).await;
    let choices: Vec<(String, String)> = env
        .forwards
        .host_choices()
        .await
        .unwrap()
        .into_iter()
        .map(|choice| (choice.id, choice.name))
        .collect();
    let expected: Vec<(String, String)> = [(1, "cache-2"), (0, "db-1"), (3, "db-4"), (2, "web-3")]
        .into_iter()
        .map(|(i, name)| (env.ids[i].clone(), name.to_owned()))
        .collect();
    assert_eq!(choices, expected);
    let host = env.ids[0].clone();
    let cases = [
        (
            with(&host, ForwardKindView::Local, "127.0.0.1", 8080, ("db.internal", 5432)),
            "Connections to local 127.0.0.1:8080 go through db-1 to db.internal:5432",
        ),
        (
            with(&host, ForwardKindView::Local, "::1", 8081, ("fe80::1", 22)),
            "Connections to local [::1]:8081 go through db-1 to [fe80::1]:22",
        ),
        (
            with(&host, ForwardKindView::Remote, "", 9000, ("127.0.0.1", 3000)),
            "Connections to *:9000 on db-1 come back to local 127.0.0.1:3000",
        ),
        (
            with(&host, ForwardKindView::Dynamic, "127.0.0.1", 1080, ("", 0)),
            "Connections to the local SOCKS5 proxy 127.0.0.1:1080 go out through db-1",
        ),
    ];
    for (input, description) in cases {
        let preview = env.forwards.preview(input.clone());
        let kind = input.kind;
        let id = env.save_input(input).await;
        let row = env.row(&id);
        let (here, there) = ("Local".to_owned(), "db-1".to_owned());
        let (ends, target) = match kind {
            ForwardKindView::Local => ((here, there), preview.to.address.clone()),
            ForwardKindView::Remote => ((there, here), format!("Local {}", preview.to.address)),
            ForwardKindView::Dynamic => ((here, there), row.target.clone()),
        };
        assert_eq!(preview.to.address == "Exit", kind == ForwardKindView::Dynamic);
        assert_eq!((preview.from.title, preview.to.title), ends);
        assert_eq!((&preview.from.address, &target), (&row.listen, &row.target));
        assert_eq!(preview.description, description, "preview of {description}");

        let details = env.forwards.details(id.clone());
        assert_eq!(details.address, env.forwards.url(id).unwrap_or_else(|| row.listen.clone()));
        let this = if cfg!(target_os = "macos") { "This Mac only" } else { "This computer only" };
        let (listen, access) = match kind {
            ForwardKindView::Remote => ("Requested Remote Listen Address", "Decided by the server"),
            _ => ("Local Listen Address", this),
        };
        let lines: Vec<_> = details.lines.iter().map(|line| (line.title.as_str(), line.value.as_str(), line.mono)).collect();
        let expected = [
            (listen, row.listen.as_str(), true),
            ("Target Address", row.target.as_str(), true),
            ("Host", "db-1", false),
            ("Accessible From", access, false),
            ("Total Traffic", "0 B", true),
            ("Start automatically when SSH connects", "No", false),
            ("On Disconnect", "Pause forwarding and resume on reconnect", false),
        ];
        assert_eq!(lines, expected, "{description}");
        assert_eq!((details.reason, details.open), (None, None));
    }
    for (name, port, tip) in [("api", 8101, "api · 127.0.0.1:8101"), ("", 8102, "127.0.0.1:8102")] {
        let id = env
            .save_input(ForwardInput {
                name: name.into(),
                ..input(&host, port)
            })
            .await;
        let row = env.row(&id);
        assert_eq!((row.link, row.tip.as_str()), (format!("{port} → db.internal:5432"), tip));
    }
    let blank = env.forwards.preview(ForwardInput {
        port: String::new(),
        target_host: " ".into(),
        ..input(&host, 0)
    });
    assert_eq!(
        (blank.from.address, blank.to.address, blank.description),
        (String::new(), String::new(), String::new())
    );
    let no_port = env.forwards.preview(ForwardInput {
        target_port: "x".into(),
        ..input(&host, 8080)
    });
    assert_eq!((no_port.from.address.as_str(), no_port.to.address.as_str()), ("127.0.0.1:8080", ""));
    for kind in [ForwardKindView::Local, ForwardKindView::Dynamic] {
        let unbound = env.forwards.preview(with(&host, kind, "", 8080, ("db.internal", 5432)));
        assert_eq!((unbound.from.address.as_str(), unbound.description.as_str()), ("", ""), "{kind:?}");
    }
    let late = crate::testing::add_with_route(&env.mock, "late-host", "late.example", vec![rokan_core::connections::AuthRef::Agent], vec![])
        .await
        .id
        .to_string();
    assert!(env.forwards.host_choices().await.unwrap().iter().any(|choice| choice.id == late));
    assert_eq!(
        env.forwards.preview(input(&late, 8090)).description,
        "Connections to local 127.0.0.1:8090 go through late-host to db.internal:5432"
    );
    let no_host = env.forwards.preview(input("", 8080));
    assert_eq!(
        (no_host.from.address.as_str(), no_host.to.address.as_str(), no_host.description.as_str()),
        ("127.0.0.1:8080", "db.internal:5432", "")
    );
}

#[tokio::test]
async fn host_rows_ignore_filters_and_reveal_only_relaxes_blocking_filters() {
    let env = env().await;
    let first = env.saved(0, 8082).await;
    env.saved(1, 8081).await;
    let second = env.saved(0, 8080).await;
    env.forwards.start(second.clone()).await.unwrap();
    env.forwards
        .set_filter(filter(ForwardScope::Stopped, Some(ForwardKindView::Remote), Some(&env.ids[1])));
    assert!(env.forwards.state().rows.is_empty());
    let rows = env.forwards.rows_for(env.ids[0].clone());
    let rows: Vec<(String, ForwardState)> = rows.into_iter().map(|row| (row.id, row.state)).collect();
    assert_eq!(rows, [(first, ForwardState::Stopped), (second, ForwardState::Running)]);
    assert!(env.forwards.rows_for("missing".into()).is_empty());

    let stopped = env.saved(0, 8081).await;
    env.forwards
        .set_filter(filter(ForwardScope::Running, Some(ForwardKindView::Local), Some(&env.ids[0])));
    assert!(!env.forwards.state().rows.iter().any(|row| row.id == stopped));
    env.forwards.reveal(stopped.clone());
    let state = env.forwards.state();
    assert_eq!(state.filter, filter(ForwardScope::All, Some(ForwardKindView::Local), Some(&env.ids[0])));
    assert!(state.rows.iter().any(|row| row.id == stopped));
}

#[tokio::test]
async fn save_reports_the_invalid_field() {
    use ForwardField::{Bind, Host, Port, TargetHost, TargetPort};
    let env = env().await;
    let host = env.ids[0].clone();
    let base = || input(&host, 8080);
    let mut cases = Vec::new();
    for text in ["", "0", "70000", "8o80"] {
        cases.push((ForwardInput { port: text.into(), ..base() }, "forward-invalid-port", Port));
        cases.push((
            ForwardInput {
                target_port: text.into(),
                ..base()
            },
            "forward-invalid-target-port",
            TargetPort,
        ));
    }
    cases.push((
        ForwardInput {
            target_host: String::new(),
            ..base()
        },
        "forward-invalid-target",
        TargetHost,
    ));
    cases.push((
        ForwardInput {
            bind: "0.0.0.0".into(),
            ..base()
        },
        "forward-invalid-bind",
        Bind,
    ));
    cases.push((input("", 8080), "forward-invalid-host", Host));
    for (input, expected, field) in cases {
        let error = env.forwards.save(None, input.clone()).await.unwrap_err();
        let message = Text::new(expected).render("en");
        assert_eq!(error, AppError::ForwardField { message, field }, "{input:?}");
    }
    assert!(env.forwards.state().rows.is_empty());

    let socks = env
        .save_input(ForwardInput {
            kind: ForwardKindView::Dynamic,
            target_host: "any\0thing".into(),
            target_port: "nope".into(),
            ..base()
        })
        .await;
    let row = env.row(&socks);
    assert_eq!((row.target_host.as_str(), row.target_port), ("", 0));
}

#[tokio::test]
async fn auto_start_and_cosmetic_edits_preserve_the_running_listener() {
    let env = env().await;
    let host = env.ids[0].clone();
    let id = env.running(0, 8080).await;
    let link = env.link();

    let auto = || env.forwards.rows_for(env.ids[0].clone())[0].auto_start;
    env.forwards.set_auto_start(id.clone(), true).await.unwrap();
    assert!(auto());
    env.forwards.set_auto_start(id.clone(), false).await.unwrap();
    assert!(!auto(), "auto-start disabled");
    assert_eq!((env.starts().len(), link.stops(), env.row(&id).state), (1, 0, ForwardState::Running));

    env.mock.fail_next(method::SAVE_FORWARD, BackendError::Unavailable);
    assert!(env.forwards.set_auto_start(id.clone(), true).await.is_err());
    assert!(!auto());
    let missing = Uuid::from_u128(999).to_string();
    let error = env.forwards.set_auto_start(missing, true).await.unwrap_err();
    assert_eq!(error.to_string(), Text::new("forward-not-found").render("en"));
    let renamed = ForwardInput {
        name: "renamed".into(),
        auto_start: true,
        ..input(&host, 8080)
    };
    env.forwards.save(Some(id.clone()), renamed.clone()).await.unwrap();
    assert_eq!((env.starts().len(), link.stops()), (1, 0));
    let row = env.row(&id);
    assert_eq!((row.state, row.name.as_str(), row.auto_start), (ForwardState::Running, "renamed", true));
    let padded = ForwardInput {
        port: " 08080 ".into(),
        ..renamed
    };
    env.forwards.save(Some(id.clone()), padded).await.unwrap();
    assert_eq!((env.starts().len(), link.stops()), (1, 0));
    assert_eq!(env.row(&id).state, ForwardState::Running);

    let failed = env.saved(0, 8081).await;
    env.mock.fail_next(method::START_FORWARD, port_in_use());
    assert!(env.forwards.start(failed.clone()).await.is_err());
    let starts = env.starts().len();
    env.forwards.save(Some(failed.clone()), input(&host, 8082)).await.unwrap();
    let row = env.row(&failed);
    assert_eq!((row.state, row.port), (ForwardState::Failed, 8082));
    assert_eq!(env.starts().len(), starts);

    let gave_up = env.running(0, 8083).await;
    let old = env.link();
    old.emit(lost());
    assert_eq!(env.row(&gave_up).state, ForwardState::Failed);
    env.forwards.save(Some(gave_up.clone()), input(&host, 8084)).await.unwrap();
    assert_eq!(old.stops(), 1);
    assert_eq!(env.starts().len(), starts + 2);
    let new = env.link();
    assert_eq!((new.forward.draft.port, new.interactive), (8084, true));
    assert_eq!(env.row(&gave_up).state, ForwardState::Running);
}

#[tokio::test]
async fn rows_follow_connection_and_group_edits() {
    use crate::editor::EditorField;
    let (env, ops, _dev) = grouped().await;
    let id = env.saved(3, 8080).await;
    let editor = env.app.editor();
    editor.open(Some(env.ids[3].clone()), None).await.unwrap();
    editor.set_text(EditorField::Name, "renamed".into());
    editor.save(None).await.unwrap();
    within(env.rec.until(|_| env.row(&id).host == "renamed")).await;
    assert_eq!(sections(&env.forwards.state()), [(None, "Ungrouped 1".to_owned(), 0, 1)]);

    let hosts = env.app.hosts();
    hosts.move_to_group(vec![env.ids[3].clone()], Some(ops.clone()), None).await.unwrap();
    within(env.rec.until(|_| env.row(&id).group == "ops")).await;
    assert_eq!(sections(&env.forwards.state()), [(Some(ops.clone()), "ops 1".to_owned(), 0, 1)]);

    hosts.rename_group(ops.clone(), "platform".into()).await.unwrap();
    within(env.rec.until(|_| env.row(&id).group == "platform")).await;
    assert_eq!(sections(&env.forwards.state()), [(Some(ops), "platform 1".to_owned(), 0, 1)]);
    assert_eq!(env.row(&id).host, "renamed");
}

fn calls(env: &Env, op: &str) -> u32 {
    env.mock.calls().iter().filter(|call| *call == op).count() as u32
}

#[tokio::test]
async fn reload_cannot_overwrite_a_concurrent_edit() {
    use crate::editor::EditorField;
    for case in ["host", "rule"] {
        let env = env().await;
        let id = if case == "host" {
            env.mock.save_forward(None, draft(&env.ids[0], 8080, false)).await.unwrap().id.to_string()
        } else {
            env.saved(0, 8080).await
        };
        let editor = env.app.editor();
        if case == "host" {
            within(editor.open(Some(env.ids[0].clone()), None)).await.unwrap();
            editor.set_text(EditorField::Name, "renamed".into());
        }
        let gate = env.mock.gate(method::GROUPS, calls(&env, method::GROUPS) + 1);
        let reload = tokio::spawn({
            let forwards = env.forwards.clone();
            async move { forwards.reload().await }
        });
        within(gate.entered()).await;
        if case == "host" {
            within(editor.save(None)).await.unwrap();
        } else {
            within(env.forwards.set_auto_start(id.clone(), true)).await.unwrap();
            assert!(env.row(&id).auto_start);
        }
        gate.release();
        within(reload).await.unwrap().unwrap();
        let row = env.row(&id);
        if case == "host" {
            assert_eq!(row.host, "renamed", "{case}");
        } else {
            assert!(row.auto_start, "{case}");
        }
    }
}

#[tokio::test]
async fn only_the_latest_switch_for_each_row_clears_pending() {
    let env = env().await;
    let f = &env.forwards;
    let a = env.saved(0, 8000).await;
    let b = env.saved(1, 8001).await;
    let before = env.rec.changed().len();
    let old = f.begin_switch(a.clone(), true);
    let other = f.begin_switch(b.clone(), true);
    let same = f.begin_switch(a.clone(), false);
    let new = f.begin_switch(a.clone(), false);
    f.finish_switch(a.clone(), same);
    f.finish_switch(a.clone(), old);
    f.finish_switch(a.clone(), other);
    assert_eq!(f.state().pending_switches, HashMap::from([(a.clone(), false), (b.clone(), true)]));
    f.finish_switch(b, other);
    assert_eq!(f.state().pending_switches, HashMap::from([(a.clone(), false)]));
    f.finish_switch(a, new);
    assert!(f.state().pending_switches.is_empty());
    assert_eq!(&env.rec.changed()[before..], &[ModelId::Forwards; 5]);
}

#[tokio::test]
async fn listing_selections_are_independent_and_reveal_expands_only_its_group() {
    let (env, ops, dev) = grouped().await;
    let f = &env.forwards;
    let a = env.saved(0, 8000).await;
    let b = env.saved(2, 8001).await;
    f.select(ForwardListing::Page, Some(a.clone()));
    f.select(ForwardListing::All, Some(b.clone()));
    assert_eq!(f.state().selection, Some(a.clone()));
    f.set_filter(filter(ForwardScope::Running, None, None));
    assert_eq!(f.state().selection, None);
    f.select(ForwardListing::Page, Some(b.clone()));
    assert_eq!(f.state().selection, None);
    assert_eq!(f.state().panel_selection, Some(b.clone()));
    f.set_filter(filter(ForwardScope::All, None, None));
    f.select(ForwardListing::Page, Some(a.clone()));
    let selected = || (f.state().selection, f.state().panel_selection);
    f.toggle_section(Some(ops.clone()));
    assert_eq!(selected(), (None, Some(b.clone())));
    f.toggle_section(Some(dev.clone()));
    assert_eq!(selected(), (None, None));
    f.reveal(a);
    assert_eq!(f.state().collapsed, [Some(dev.clone())]);
    f.toggle_section(Some(dev));
    assert!(f.state().collapsed.is_empty());
    f.select(ForwardListing::All, Some(b.clone()));
    f.delete(b).await.unwrap();
    assert_eq!(f.state().panel_selection, None);
}

#[tokio::test]
async fn only_page_saves_select_and_reveal_the_saved_forward() {
    let env = env().await;
    let f = &env.forwards;
    f.begin_edit("missing".into(), ForwardOrigin::Page);
    assert!(f.presentation().editing.is_none());
    f.begin_new(ForwardOrigin::Editor, None);
    f.update_edit(input(&env.ids[0], 8080));
    let unbound = f.presentation().editing.unwrap();
    assert!(unbound.locked_host && unbound.input.connection.is_empty());
    f.begin_new(ForwardOrigin::Page, None);
    let new = f.presentation().editing.unwrap();
    assert_eq!((new.input.kind, new.input.bind.as_str()), (ForwardKindView::Local, "127.0.0.1"));
    assert!(!new.locked_host && new.input.connection.is_empty());
    assert!(f.save_edit(f.presentation().editing.unwrap()).await.is_err());
    assert_eq!(f.presentation().editing, Some(new));
    f.set_filter(filter(ForwardScope::Running, None, None));
    f.toggle_section(None);
    f.update_edit(input(&env.ids[0], 8080));
    let id = f.save_edit(f.presentation().editing.unwrap()).await.unwrap();
    let state = f.state();
    assert_eq!(state.selection, Some(id.clone()));
    assert!(f.presentation().editing.is_none() && state.collapsed.is_empty());
    assert_eq!(state.filter.scope, ForwardScope::All);
    let page = filter(ForwardScope::All, None, Some(&env.ids[0]));
    f.set_filter(page.clone());
    f.begin_new(ForwardOrigin::Editor, Some(env.ids[1].clone()));
    for port in [9001, 9002] {
        let edit = f.presentation().editing.unwrap();
        assert!(edit.locked_host);
        assert_eq!(edit.origin, ForwardOrigin::Editor);
        f.update_edit(input(&env.ids[0], port));
        let saved = f.save_edit(f.presentation().editing.unwrap()).await.unwrap();
        assert_eq!(f.input(saved.clone()).unwrap().connection, env.ids[1]);
        assert_eq!(f.state().selection.as_ref(), Some(&id));
        assert_eq!(f.state().filter, page);
        f.begin_edit(saved, ForwardOrigin::Editor);
    }
}

#[tokio::test(start_paused = true)]
async fn save_completion_belongs_to_its_edit_even_when_the_waiter_leaves() {
    for (cancel, replace) in [(true, false), (false, true), (true, true), (false, false)] {
        let env = env().await;
        let f = &env.forwards;
        let id = env.saved(0, 8080).await;
        f.begin_edit(id.clone(), ForwardOrigin::Page);
        f.update_edit(input(&env.ids[0], 9000));
        let gate = env.mock.gate(method::SAVE_FORWARD, 2);
        let forwards = f.clone();
        let edit = f.presentation().editing.unwrap();
        let saving = tokio::spawn(async move { forwards.save_edit(edit).await });
        within(gate.entered()).await;
        if cancel {
            f.cancel_edit();
        }
        if replace && cancel {
            f.begin_new(ForwardOrigin::Editor, Some(env.ids[1].clone()));
        } else if replace {
            f.begin_edit(id.clone(), ForwardOrigin::Page);
            f.update_edit(input(&env.ids[0], 9000));
        }
        let current = f.presentation().editing;
        let abandoned = !cancel && !replace;
        if abandoned {
            saving.abort();
            assert!(saving.await.unwrap_err().is_cancelled());
            gate.release();
            env.rec.until(|_| f.presentation().editing.is_none()).await;
        } else {
            gate.release();
            assert_eq!(within(saving).await.unwrap().unwrap(), id);
            assert_eq!(f.presentation().editing, current);
        }
        assert_eq!(f.state().selection, abandoned.then_some(id.clone()));
        assert_eq!(env.row(&id).port, 9000);
    }
}

#[tokio::test]
async fn identical_save_and_reload_do_not_publish() {
    let env = env().await;
    let id = env.saved(0, 8080).await;
    let count = || env.rec.changed().iter().filter(|&&m| matches!(m, ModelId::Forwards | ModelId::Tray)).count();
    let before = count();
    env.forwards.save(Some(id), input(&env.ids[0], 8080)).await.unwrap();
    env.forwards.reload().await.unwrap();
    assert_eq!(count(), before);
}

#[tokio::test]
async fn replacing_before_poll_rejects_a_save_even_with_identical_input() {
    let env = env().await;
    let f = &env.forwards;
    let id = env.saved(0, 8080).await;
    let version = f.state().list_version;
    f.begin_edit(id.clone(), ForwardOrigin::Page);
    f.update_edit(input(&env.ids[0], 9000));
    let request = f.presentation().editing.unwrap();
    let save = f.save_edit(request);
    f.begin_edit(id.clone(), ForwardOrigin::Page);
    f.update_edit(input(&env.ids[0], 9000));
    assert!(save.await.is_err());
    assert_eq!(env.row(&id).port, 8080);
    assert!(f.presentation().editing.is_some());
    assert_eq!(f.presentation().list_version, version);
    f.toggle_section(None);
    assert_ne!(f.presentation().list_version, version);
}

#[tokio::test]
async fn container_ports_prefill_local_forwards() {
    let env = env().await;
    for (ip, want) in [("", "127.0.0.1"), ("0.0.0.0", "127.0.0.1"), ("::", "127.0.0.1"), ("10.0.0.2", "10.0.0.2")] {
        env.forwards.begin_from_container(env.ids[0].clone(), "web".into(), ip.into(), "8080".into());
        let i = env.forwards.presentation().editing.unwrap().input;
        assert_eq!(
            (i.name.as_str(), i.port.as_str(), i.target_host.as_str(), i.target_port.as_str()),
            ("web", "8080", want, "8080")
        );
        env.forwards.cancel_edit();
    }
}

#[tokio::test]
async fn non_remote_listeners_match_trimmed_custom_binds() {
    let env = env().await;
    let id = env.running(0, 8080).await;
    env.forwards.inner.lock().forwards[0].draft.bind = "10.0.0.2".into();
    let mut i = input(&env.ids[0], 8080);
    i.bind = " 10.0.0.2\n".into();
    i.port = "\n8080\t".into();
    let check = |i: &ForwardInput, id: Option<&String>, occupied| {
        let check = env.forwards.port_check(i.clone(), id.cloned(), occupied);
        assert_eq!(check.note.is_some(), check.conflict.is_some());
        (check.probe, check.note.or(check.conflict))
    };
    let note = || Some("Local port 8080 is in use. Choose another port before saving.".to_owned());
    assert_eq!(check(&i, None, true), (None, note()));
    assert_eq!(check(&i, Some(&id), true), (None, None));
    env.forwards.stop(id).await;
    assert_eq!(check(&i, None, false), (Some(8080), None));
    assert_eq!(check(&i, None, true), (Some(8080), note()));
    i.kind = ForwardKindView::Remote;
    assert_eq!(check(&i, None, true), (None, None));
}

#[tokio::test]
async fn listed_starts_suppress_only_the_error_on_the_row() {
    let env = env().await;
    let id = env.saved(0, 8080).await;
    env.mock.fail_next(method::START_FORWARD, port_in_use());
    env.forwards.start_listed(ForwardListing::All, id.clone()).await.unwrap();
    assert_eq!(env.row(&id).detail, Some(Text::new("error-forward-port-in-use").render("en")));
    assert!(!env.forwards.action_enabled(ForwardListing::All, "missing".into(), ForwardAction::Start));
}

#[tokio::test]
async fn a_failed_start_is_returned_while_the_page_hides_its_row() {
    for all in [false, true] {
        let env = env().await;
        let id = env.saved(0, 8080).await;
        let start = async |scope| {
            env.forwards.set_filter(filter(scope, None, None));
            env.mock.fail_next(method::START_FORWARD, port_in_use());
            if all {
                env.forwards.start_all().await
            } else {
                env.forwards.start_listed(ForwardListing::Page, id.clone()).await
            }
        };
        let reason = Text::new("error-forward-port-in-use").render("en");
        let failure = Err(AppError::Failed {
            message: if all { format!("fwd-8080: {reason}") } else { reason },
        });
        assert_eq!(start(ForwardScope::Stopped).await, failure, "all: {all}");
        assert!(env.forwards.state().rows.is_empty());
        assert_eq!(start(ForwardScope::All).await, Ok(()), "all: {all}");
        assert_eq!(env.row(&id).state, ForwardState::Failed);
        env.forwards.toggle_section(None);
        assert_eq!(start(ForwardScope::All).await, failure, "collapsed, all: {all}");
    }
}

#[tokio::test]
async fn start_all_reports_what_is_hidden_once_every_start_has_ended() {
    let in_use = Text::new("error-forward-port-in-use").render("en");
    let one = format!("fwd-8080: {in_use}");
    let both = "These forwards failed to start: fwd-8080, fwd-8081".to_owned();
    let (all, stopped) = (ForwardScope::All, ForwardScope::Stopped);
    for (from, to, second_fails, restarted, want) in [
        (all, stopped, false, false, Some(one)),
        (stopped, all, false, false, None),
        (stopped, stopped, true, false, Some(both)),
        (all, stopped, false, true, None),
    ] {
        let env = env().await;
        let ids = [env.saved(0, 8080).await, env.saved(0, 8081).await];
        env.forwards.set_filter(filter(from, None, None));
        env.mock.fail_next(method::START_FORWARD, port_in_use());
        let gate = env.mock.gate(method::SAVE_FORWARD, 3);
        let saving = env.spawn_save(&ids[1], 0, 8081);
        within(gate.entered()).await;
        let forwards = env.forwards.clone();
        let starting = tokio::spawn(async move { forwards.start_all().await });
        env.rec.until(|_| env.forwards.state().failed == 1).await;
        if second_fails {
            env.mock.fail_next(method::START_FORWARD, port_in_use());
        }
        if restarted {
            within(env.forwards.start(ids[0].clone())).await.unwrap();
        }
        env.forwards.set_filter(filter(to, None, None));
        gate.release();
        within(saving).await.unwrap().unwrap();
        let got = within(starting).await.unwrap();
        assert_eq!(got, want.map_or(Ok(()), |message| Err(AppError::Failed { message })), "{from:?} to {to:?}");
    }
}

#[tokio::test]
async fn a_start_error_that_no_row_shows_is_returned() {
    let env = env().await;
    let id = env.saved(0, 8080).await;
    let gate = env.mock.gate(method::DELETE_FORWARD, 1);
    let deleting = env.spawn_delete(&id);
    within(gate.entered()).await;
    let mut starting = Box::pin(env.forwards.start_listed(ForwardListing::All, id.clone()));
    let pending = std::future::poll_fn(|cx| std::task::Poll::Ready(starting.as_mut().poll(cx).is_pending()));
    assert!(pending.await, "the start did not wait for the row's turn");
    gate.release();
    within(deleting).await.unwrap().unwrap();
    assert_eq!(within(starting).await, Err(app_error(&Text::new("forward-not-found"))));
}

#[tokio::test]
async fn start_all_takes_stopped_and_failed_rules_whatever_the_filter() {
    let env = env().await;
    let running = env.running(0, 8080).await;
    let (stopped, failed) = (env.saved(0, 8081).await, env.saved(1, 8082).await);
    env.mock.fail_next(method::START_FORWARD, port_in_use());
    assert!(env.forwards.start(failed.clone()).await.is_err());
    env.forwards.set_filter(filter(ForwardScope::Running, None, None));
    let (starts, state) = (env.starts().len(), env.forwards.state());
    assert_eq!((state.rows.len(), state.startable), (1, 2));
    env.forwards.start_all().await.unwrap();
    assert_eq!((env.starts().len(), env.forwards.state().startable), (starts + 2, 0));
    assert!([running, stopped, failed].iter().all(|id| env.row(id).state == ForwardState::Running));
}
