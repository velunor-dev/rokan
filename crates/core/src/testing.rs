use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rokan_ssh::auth::KbdRequest;
use rokan_ssh::{BoxFuture, Endpoint};
use rokan_ssh_testkit::{Relay, ServerConfig, TestServer};
use ssh_key::PublicKey;
use tokio::runtime::Handle;
use uuid::Uuid;
use zeroize::Zeroizing;

pub(crate) use crate::connections::test_draft as draft_of;
use crate::connections::{AuthRef, ConnectionDraft};
use crate::costs::{CostEntry, CostKind, Cycle, CycleUnit, Price};
use crate::datadir::DataDir;
use crate::keystore::MemoryKeyStore;
use crate::ssh::{ConnectionManager, HostKeyPrompt, ReconnectPolicy, Settings, UserPrompts};
use crate::vault::kdf::RootKey;
use crate::vault::open::{OpenOutcome, Vault};
use crate::vault::slots::SlotList;

pub(crate) fn vault() -> (tempfile::TempDir, Vault) {
    let tmp = tempfile::tempdir().unwrap();
    let dir = DataDir::open(tmp.path()).unwrap();
    match Vault::open(dir, Arc::new(MemoryKeyStore::new())).unwrap() {
        OpenOutcome::Ready(vault) => (tmp, vault),
        other => panic!("expected Ready, got {other:?}"),
    }
}

pub(crate) fn first_version(path: &Path) {
    rusqlite::Connection::open(path).unwrap().execute_batch(include_str!("store/v1.sql")).unwrap();
}

pub(crate) fn first_version_slots() -> SlotList {
    SlotList::new_direct(Uuid::from_u128(42), RootKey::from_bytes([7; 32]))
}

pub(crate) fn draft(name: &str, host: &str) -> ConnectionDraft {
    ConnectionDraft {
        name: name.to_owned(),
        host: host.to_owned(),
        port: 22,
        user: "root".to_owned(),
        auth: vec![AuthRef::Password],
        jump: vec![],
        proxy: None,
        known_hosts: None,
        group: None,
        notes: String::new(),
        incomplete: vec![],
        tags: vec![],
        favorite: false,
        options: Default::default(),
    }
}

pub(crate) fn cost(name: &str, hosts: &[Uuid]) -> CostEntry {
    CostEntry {
        kind: if hosts.is_empty() { CostKind::Domain } else { CostKind::Host },
        name: name.to_owned(),
        hosts: hosts.to_vec(),
        vendor: "Example Registrar".to_owned(),
        price: Some(Price {
            minor: 1044,
            currency: "USD".to_owned(),
        }),
        cycle: Cycle::Every {
            count: 1,
            unit: CycleUnit::Year,
        },
        due: None,
        pinned: false,
        auto_renew: false,
        notes: "Paid by card".to_owned(),
        registry: None,
    }
}

pub(crate) fn server_key() -> PublicKey {
    ServerConfig::default().host_key.public_key().clone()
}

pub(crate) fn test_connection(vault: &Vault, port: u16) -> Uuid {
    vault
        .create_connection(ConnectionDraft {
            port,
            user: "u".to_owned(),
            ..draft("test", "127.0.0.1")
        })
        .unwrap()
        .id
}

pub(crate) const WAIT: Duration = Duration::from_secs(10);

struct NoPrompts;

impl UserPrompts for NoPrompts {
    fn confirm_new_host_key<'a>(&'a self, _prompt: &'a HostKeyPrompt) -> BoxFuture<'a, bool> {
        Box::pin(async { false })
    }

    fn password<'a>(&'a self, _connection: Uuid, _user: &'a str) -> BoxFuture<'a, Option<Zeroizing<String>>> {
        Box::pin(async { None })
    }

    fn keyboard_interactive<'a>(&'a self, _connection: Uuid, _request: &'a KbdRequest) -> BoxFuture<'a, Option<Vec<Zeroizing<String>>>> {
        Box::pin(async { None })
    }

    fn banner(&self, _connection: Uuid, _hop: Uuid, _text: &str) {}
}

pub(crate) fn windows(config: ServerConfig) -> ServerConfig {
    ServerConfig {
        server_id: Some("SSH-2.0-OpenSSH_for_Windows_9.5".to_owned()),
        connect_command: Some(r#"cmd /c "C:\Program Files\Rokan Agent\rokan-agent.exe" connect"#.to_owned()),
        ..config
    }
}

pub(crate) struct Fixture {
    _data: tempfile::TempDir,
    pub(crate) home: tempfile::TempDir,
    pub(crate) vault: Arc<Mutex<Vault>>,
    pub(crate) server: TestServer,
    pub(crate) relay: Option<Relay>,
    pub(crate) manager: Arc<ConnectionManager>,
    pub(crate) id: Uuid,
}

pub(crate) async fn fixture(config: ServerConfig, relayed: bool, reconnect: ReconnectPolicy) -> Fixture {
    let settings = Settings {
        reconnect,
        ..Settings::default()
    };
    fixture_with(config, relayed, settings).await
}

pub(crate) async fn fixture_with(config: ServerConfig, relayed: bool, settings: Settings) -> Fixture {
    let server = TestServer::start(config).await;
    let relay = match relayed {
        true => Some(Relay::start(server.port()).await),
        false => None,
    };
    let port = relay.as_ref().map_or(server.port(), Relay::port);
    let (data, vault) = vault();
    let id = test_connection(&vault, port);
    let endpoint = Endpoint {
        host: "127.0.0.1".to_owned(),
        port,
    };
    let key = server_key();
    assert!(vault.trust_host_key_if_unknown(&endpoint, &key).unwrap());
    vault.set_connection_password(id, Some("secret")).unwrap();
    let home = tempfile::tempdir().unwrap();
    let vault = Arc::new(Mutex::new(vault));
    let manager = ConnectionManager::new(vault.clone(), Handle::current(), home.path().to_owned(), Arc::new(NoPrompts), settings);
    Fixture {
        _data: data,
        home,
        vault,
        server,
        relay,
        manager,
        id,
    }
}

pub(crate) fn fast() -> ReconnectPolicy {
    ReconnectPolicy {
        initial: Duration::from_millis(50),
        ..ReconnectPolicy::default()
    }
}
