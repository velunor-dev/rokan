//! Saved jump routes and unsaved connection trials via scripts/e2e.sh.
//! Trust each host key only at its own endpoint so misrouting fails the test.

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::NoPrompts;
use rokan_core::connections::{AuthRef, ConnectionDraft, SecretChange};
use rokan_core::datadir::DataDir;
use rokan_core::keystore::MemoryKeyStore;
use rokan_core::ssh::{ConnectionManager, ManagerError, Mode, Settings};
use rokan_core::vault::open::{OpenOutcome, Vault};
use rokan_ssh::Endpoint;
use rokan_ssh::channel::{ChannelEvent, ChannelOwner};
use rokan_ssh::transport::ConnectError;
use rokan_ssh_testkit::E2eEnv;
use ssh_key::HashAlg;
use tokio::runtime::Handle;
use tokio::sync::mpsc::unbounded_channel;
use tokio::time::timeout;
use uuid::Uuid;
use zeroize::Zeroizing;

const PASSWORD: &str = "rokan-test-pw";

fn draft(host: &str, port: u16, jump: Vec<Uuid>) -> ConnectionDraft {
    ConnectionDraft {
        name: host.to_owned(),
        host: host.to_owned(),
        port,
        user: "pw".to_owned(),
        auth: vec![AuthRef::Password],
        jump,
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

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_profile_with_jump_and_stored_password() {
    let env = E2eEnv::from_env().expect("ROKAN_E2E_* is not set; run scripts/e2e.sh");
    let data = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let OpenOutcome::Ready(vault) = Vault::open(DataDir::open(data.path()).unwrap(), Arc::new(MemoryKeyStore::new())).unwrap() else {
        panic!("fresh vault not ready");
    };
    let password = || SecretChange::Set(Zeroizing::new(PASSWORD.to_owned()));
    let jump = vault
        .save_connection(None, draft(&env.host, env.port, vec![]), None, password(), SecretChange::Keep)
        .unwrap()
        .id;
    let target = vault
        .save_connection(None, draft(&env.target_name, 22, vec![jump]), None, password(), SecretChange::Keep)
        .unwrap()
        .id;
    for (host, port, key) in [(&env.host, env.port, &env.host_key), (&env.target_name, 22, &env.target_host_key)] {
        let endpoint = Endpoint {
            host: Endpoint::parse_host(host).unwrap(),
            port,
        };
        assert!(vault.trust_host_key_if_unknown(&endpoint, key).unwrap());
    }
    let manager = ConnectionManager::new(
        Arc::new(Mutex::new(vault)),
        Handle::current(),
        home.path().to_owned(),
        Arc::new(NoPrompts),
        Settings::default(),
    );

    let (events, mut received) = unbounded_channel();
    let sink = Box::new(move |event| {
        let _ = events.send(event);
    });
    let channel = manager
        .open_channel(
            target,
            Mode::NonInteractive,
            ChannelOwner::Command(Uuid::nil()),
            None,
            Some("echo e2e-ok".to_owned()),
            sink,
        )
        .await
        .unwrap();
    let mut output = Vec::new();
    loop {
        match timeout(Duration::from_secs(10), received.recv()).await.unwrap().unwrap() {
            ChannelEvent::Data(bytes) => output.extend_from_slice(&bytes),
            ChannelEvent::Closed(_) => break,
            _ => {}
        }
    }
    channel.close().await;
    assert_eq!(output, b"e2e-ok\n");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_trial_reports_the_container() {
    let env = E2eEnv::from_env().expect("ROKAN_E2E_* is not set; run scripts/e2e.sh");
    let data = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let OpenOutcome::Ready(vault) = Vault::open(DataDir::open(data.path()).unwrap(), Arc::new(MemoryKeyStore::new())).unwrap() else {
        panic!("fresh vault not ready");
    };
    let endpoint = Endpoint {
        host: Endpoint::parse_host(&env.host).unwrap(),
        port: env.port,
    };
    assert!(vault.trust_host_key_if_unknown(&endpoint, &env.host_key).unwrap());
    let manager = ConnectionManager::new(
        Arc::new(Mutex::new(vault)),
        Handle::current(),
        home.path().to_owned(),
        Arc::new(NoPrompts),
        Settings::default(),
    );
    let trial = |password: &str| {
        let password = SecretChange::Set(Zeroizing::new(password.to_owned()));
        manager.test_connection(Uuid::from_u128(0x7e57), None, draft(&env.host, env.port, vec![]), password, SecretChange::Keep)
    };

    let report = timeout(Duration::from_secs(20), trial(PASSWORD)).await.unwrap().unwrap();
    assert_eq!(report.system, "Debian GNU/Linux 12 (bookworm)");
    assert_eq!(report.fingerprint, env.host_key.fingerprint(HashAlg::Sha256).to_string());
    assert!(report.latency > Duration::ZERO, "{report:?}");

    let wrong = timeout(Duration::from_secs(20), trial("wrong-pw")).await.unwrap();
    assert!(matches!(wrong, Err(ManagerError::Connect(ConnectError::Auth { .. }))), "{wrong:?}");
}
