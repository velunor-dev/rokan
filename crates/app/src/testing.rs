//! Shared mock app fixtures. Listener reentry exposes notifications made under model locks.
//! Keep waits asynchronous on the current-thread runtime. `tick` needs a paused clock and an
//! active sampler. The monitor clock is thread-local. `until` yields without advancing
//! a paused clock, and after 1000 turns also gives blocking threads real time.

use crate::ai::{AiQuestion, AiResult, MoveApproval};
use crate::app::{App, AppSnapshot, BootState, Listener, ModelId, SystemInfo};
use crate::backend::mock::{MockAgent, MockBackend, MockScenario};
use crate::backend::{AgentFault, AgentInfo, Backend, Installed};
use crate::deployments::PromptAnswer;
use crate::sessions::SAMPLE;
use rokan_core::access::{DesktopTier, Scope, Tier};
use rokan_core::connections::{AuthRef, ConnectionDraft, ConnectionProfile, Deployment, SecretChange, VerifyStatus, WriteStatus};
use rokan_core::keys::KeyInfo;
use rokan_core::ssh::Endpoint;
use std::cell::Cell;
use std::pin::pin;
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::Duration;
use tokio::runtime::Handle;
use tokio::sync::Notify;
use tokio::time::Instant;
use uuid::Uuid;

#[path = "../../https/src/server.rs"]
pub(crate) mod server;

thread_local! {
    pub(crate) static BEFORE_UNPIN_NOTIFY: Cell<Option<tokio::sync::oneshot::Receiver<()>>> = const { Cell::new(None) };
    pub(crate) static AFTER_SNAPSHOT_READ: Cell<Option<Box<dyn FnOnce()>>> = const { Cell::new(None) };
    static CLOCK: Cell<Option<(u64, Instant)>> = const { Cell::new(None) };
}

#[derive(Default)]
pub(crate) struct Recorder {
    changed: Mutex<Vec<ModelId>>,
    clipboard: Mutex<Vec<(String, u64, String)>>,
    seen: Mutex<Vec<AppSnapshot>>,
    app: OnceLock<Weak<App>>,
    wake: Notify,
}

impl Recorder {
    pub(crate) fn reenter(&self, app: &Arc<App>) {
        let _ = self.app.set(Arc::downgrade(app));
    }

    pub(crate) fn changed(&self) -> Vec<ModelId> {
        self.changed.lock().unwrap().clone()
    }

    pub(crate) fn clipboard(&self) -> Vec<(String, u64, String)> {
        self.clipboard.lock().unwrap().clone()
    }

    pub(crate) fn seen(&self) -> Vec<AppSnapshot> {
        self.seen.lock().unwrap().clone()
    }

    pub(crate) async fn until(&self, cond: impl Fn(&Recorder) -> bool) {
        self.until_named("recorder condition", cond).await;
    }

    pub(crate) async fn until_named(&self, what: &str, cond: impl Fn(&Recorder) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let mut notified = pin!(self.wake.notified());
            notified.as_mut().enable();
            if cond(self) {
                return;
            }
            tokio::time::timeout_at(deadline, notified)
                .await
                .unwrap_or_else(|_| panic!("timed out waiting for {what}"));
        }
    }
}

impl Listener for Recorder {
    fn changed(&self, model: ModelId) {
        self.changed.lock().unwrap().push(model);
        if let Some(app) = self.app.get().and_then(Weak::upgrade) {
            let state = app.state();
            self.seen.lock().unwrap().push(state);
        }
        self.wake.notify_waiters();
    }

    fn clipboard(&self, session: String, generation: u64, text: String) {
        self.clipboard.lock().unwrap().push((session, generation, text));
        self.wake.notify_waiters();
    }
}

pub(crate) fn system(locale: &str) -> SystemInfo {
    SystemInfo {
        locale: locale.into(),
        preferred_scale: 100,
    }
}

pub(crate) async fn start(mock: Arc<MockBackend>, locale: &str) -> (Arc<App>, Arc<Recorder>) {
    start_with(mock, system(locale)).await
}

pub(crate) async fn start_with(mock: Arc<MockBackend>, system: SystemInfo) -> (Arc<App>, Arc<Recorder>) {
    start_prepared(mock, system, |_| ()).await
}

pub(crate) async fn start_prepared(mock: Arc<MockBackend>, system: SystemInfo, prepare: impl FnOnce(&App)) -> (Arc<App>, Arc<Recorder>) {
    let rec = Arc::new(Recorder::default());
    let app = App::with_backend(mock, rec.clone(), Handle::current());
    prepare(&app);
    app.start(system);
    rec.until_named("app startup", |_| app.state().boot != BootState::Starting).await;
    (app, rec)
}

pub(crate) async fn make(scenario: MockScenario) -> (Arc<App>, Arc<MockBackend>, Arc<Recorder>) {
    let mock = MockBackend::new(scenario);
    let (app, rec) = start(mock.clone(), "en-US").await;
    (app, mock, rec)
}

pub(crate) async fn settle(app: &App) {
    let limit = Duration::from_secs(10);
    tokio::time::timeout(limit, app.settled())
        .await
        .unwrap_or_else(|_| panic!("the actions the App spawned did not finish within {limit:?}"));
}

pub(crate) async fn tick(app: &App) {
    let mut samples = app.sessions().samples();
    samples.borrow_and_update();
    tokio::time::advance(SAMPLE).await;
    let limit = Duration::from_secs(10);
    let _ = tokio::time::timeout(limit, samples.changed())
        .await
        .unwrap_or_else(|_| panic!("no sample was taken within {limit:?}"));
    settle(app).await;
}

pub(crate) fn set_clock(unix_ms: u64) {
    CLOCK.set(Some((unix_ms, Instant::now())));
}

pub(crate) fn clock() -> Option<u64> {
    CLOCK.get().map(|(unix_ms, set)| unix_ms + set.elapsed().as_millis() as u64)
}

pub(crate) async fn until(what: &str, done: impl Fn() -> bool) {
    let start = std::time::Instant::now();
    let mut turns = 0;
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(10), "{what}");
        turns += 1;
        if turns > 1000 {
            std::thread::sleep(Duration::from_millis(1));
        }
        tokio::task::yield_now().await;
    }
}

pub(crate) async fn turn() {
    for _ in 0..60 {
        tokio::task::yield_now().await;
    }
}

pub(crate) async fn seconds(n: u64) {
    for _ in 0..n {
        tokio::time::advance(Duration::from_secs(1)).await;
        turn().await;
    }
}

pub(crate) fn agent(installed: Installed) -> MockAgent {
    MockAgent {
        probe: Ok(Some(AgentInfo::linux(installed))),
        install: Ok(()),
        upgrade: Err(AgentFault::Other),
        root_check: Ok(()),
        uninstall: Ok(()),
        past: None,
    }
}

pub(crate) struct Env<T> {
    pub(crate) app: Arc<App>,
    pub(crate) mock: Arc<MockBackend>,
    pub(crate) rec: Arc<Recorder>,
    pub(crate) fixture: T,
}

impl<T> std::ops::Deref for Env<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.fixture
    }
}

impl<T> Env<T> {
    pub(crate) async fn settle(&self) {
        settle(&self.app).await;
    }
}

pub(crate) fn draft(name: &str, host: &str, auth: Vec<AuthRef>, jump: Vec<Uuid>) -> ConnectionDraft {
    ConnectionDraft {
        name: name.into(),
        host: host.into(),
        port: 22,
        user: "root".into(),
        auth,
        jump,
        proxy: None,
        known_hosts: None,
        group: None,
        notes: String::new(),
        incomplete: Vec::new(),
        tags: Vec::new(),
        favorite: false,
        options: Default::default(),
    }
}

pub(crate) async fn add_with_route(mock: &MockBackend, name: &str, host: &str, auth: Vec<AuthRef>, jump: Vec<Uuid>) -> ConnectionProfile {
    mock.save_connection(None, draft(name, host, auth, jump), None, SecretChange::Keep, SecretChange::Keep)
        .await
        .unwrap()
}

pub(crate) fn record(profile: &ConnectionProfile, key: &KeyInfo, n: u128, write: WriteStatus, verify: VerifyStatus) -> Deployment {
    let body: Vec<&str> = key.public_openssh.split(' ').take(2).collect();
    Deployment {
        id: Uuid::from_u128(1000 + n),
        connection: profile.id,
        key: key.id,
        fingerprint: key.fingerprint.clone(),
        target: Endpoint {
            host: profile.host.clone(),
            port: profile.port,
        },
        user: profile.user.clone(),
        revision: profile.revision,
        write,
        verify,
        updated_at: 0,
        line: Some(format!("{} rokan-{n:08x}", body.join(" "))),
        revoke: None,
    }
}

pub(crate) async fn add(mock: &MockBackend, name: &str, auth: Vec<AuthRef>) -> ConnectionProfile {
    add_with_route(mock, name, &format!("{name}.example"), auth, Vec::new()).await
}

pub(crate) async fn cover(mock: &MockBackend, name: &str, group: Uuid) -> Uuid {
    let scope = Scope::Groups(vec![group]);
    let made = mock
        .create_access_key(name.into(), Tier::ReadOnly, DesktopTier::None, scope, None, vec![])
        .await;
    made.unwrap().0.id
}

pub(crate) async fn agree(app: &App, group: Uuid) -> Option<Arc<MoveApproval>> {
    let question = app.ai().question(AiQuestion::Move { group: group.to_string() });
    let AiResult::Ask { prompt } = question.wait().await.unwrap() else {
        panic!("no question")
    };
    match prompt.answer(PromptAnswer::Action).wait().await.unwrap() {
        AiResult::Approved { approval } => Some(approval),
        _ => None,
    }
}
