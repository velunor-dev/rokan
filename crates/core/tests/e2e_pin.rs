//! Pin the noftp container through a private relay, with gaps between exec readings longer
//! than the transport idle timeout. Run through scripts/e2e.sh.

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::NoPrompts;
use rokan_core::connections::{AuthRef, ConnectionDraft};
use rokan_core::datadir::DataDir;
use rokan_core::keystore::MemoryKeyStore;
use rokan_core::ssh::{ConnectionManager, Line, SessionEvent, Settings, Source};
use rokan_core::vault::open::{OpenOutcome, Vault};
use rokan_ssh::Endpoint;
use rokan_ssh::transport::Timeouts;
use rokan_ssh_testkit::{E2eEnv, Relay};
use tokio::runtime::Handle;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio::time::{sleep, timeout};
use uuid::Uuid;

const WAIT: Duration = Duration::from_secs(60);
const IDLE: Duration = Duration::from_secs(1);

struct Env {
    _data: tempfile::TempDir,
    _home: tempfile::TempDir,
    manager: Arc<ConnectionManager>,
    id: Uuid,
}

fn env(e2e: &E2eEnv, port: u16, settings: Settings) -> Env {
    let data = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let OpenOutcome::Ready(vault) = Vault::open(DataDir::open(data.path()).unwrap(), Arc::new(MemoryKeyStore::new())).unwrap() else {
        panic!("fresh vault not ready");
    };
    let key = vault
        .import_private_key("e2e", &std::fs::read_to_string(&e2e.user_key).unwrap(), None)
        .unwrap()
        .id;
    let id = vault
        .create_connection(ConnectionDraft {
            name: "e2e".to_owned(),
            host: e2e.host.clone(),
            port,
            user: "noftp".to_owned(),
            auth: vec![AuthRef::Key(key)],
            jump: vec![],
            proxy: None,
            known_hosts: None,
            group: None,
            notes: String::new(),
            incomplete: vec![],
            tags: vec![],
            favorite: false,
            options: Default::default(),
        })
        .unwrap()
        .id;
    let endpoint = Endpoint {
        host: Endpoint::parse_host(&e2e.host).unwrap(),
        port,
    };
    assert!(vault.trust_host_key_if_unknown(&endpoint, &e2e.host_key).unwrap());
    let manager = ConnectionManager::new(
        Arc::new(Mutex::new(vault)),
        Handle::current(),
        home.path().to_owned(),
        Arc::new(NoPrompts),
        settings,
    );
    Env {
        _data: data,
        _home: home,
        manager,
        id,
    }
}

async fn next(events: &mut UnboundedReceiver<SessionEvent>) -> SessionEvent {
    timeout(WAIT, events.recv()).await.unwrap().expect("pin ended")
}

async fn readings(env: &Env, line: Line) {
    let collector = timeout(WAIT, env.manager.collector(line)).await.unwrap().unwrap();
    assert_eq!(collector.source(), Source::Exec);
    for _ in 0..2 {
        sleep(IDLE * 2).await;
        assert!(!timeout(WAIT, collector.sample()).await.unwrap().unwrap().is_empty());
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_pin_line_survives_idle_and_collects() {
    let e2e = E2eEnv::from_env().expect("run through scripts/e2e.sh");
    let relay = Relay::start(e2e.port).await;
    let env = env(
        &e2e,
        relay.port(),
        Settings {
            timeouts: Timeouts {
                idle: IDLE,
                ..Default::default()
            },
            ..Default::default()
        },
    );
    let (tx, mut events) = unbounded_channel();
    let pin = env.manager.start_pin(
        env.id,
        Box::new(move |event| {
            let _ = tx.send(event);
        }),
    );
    let SessionEvent::Bound(first) = next(&mut events).await else {
        panic!("first dial did not bind")
    };
    readings(&env, first).await;
    assert_eq!(relay.connections(), 1);
    relay.cut();
    assert!(matches!(next(&mut events).await, SessionEvent::Disconnected(_)));
    assert!(matches!(next(&mut events).await, SessionEvent::Reconnecting { attempt: 0, .. }));
    assert!(matches!(next(&mut events).await, SessionEvent::Reconnecting { attempt: 1, .. }));
    relay.restore();
    let SessionEvent::Bound(second) = next(&mut events).await else {
        panic!("reconnect did not bind")
    };
    assert_ne!(first, second);
    assert!(matches!(next(&mut events).await, SessionEvent::Reconnected));
    readings(&env, second).await;
    pin.stop().await;
    assert!(events.recv().await.is_none());
}
