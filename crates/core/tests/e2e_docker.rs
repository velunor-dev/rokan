//! Run only with scripts/e2e.sh --run e2e_docker. The fixture version gates all mutations.
//! Both logins use the test password and a pinned, per-run host key. No terminal is opened.

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use rokan_collect::docker::{Action, ComposeAction, Prefix, ProbeResult, PullLine, RunSpec, pull_line};
use rokan_core::connections::{AuthRef, ConnectionDraft, SecretChange};
use rokan_core::datadir::DataDir;
use rokan_core::keystore::MemoryKeyStore;
use rokan_core::ssh::{CloseReason, ConnectionManager, Docker, DockerError, Mode, Settings, StreamEvent, StreamHandle};
use rokan_core::vault::open::{OpenOutcome, Vault};
use rokan_ssh::Endpoint;
use rokan_ssh_testkit::E2eEnv;
use tempfile::TempDir;
use tokio::runtime::Handle;
use tokio::time::timeout;
use zeroize::Zeroizing;

const ID: &str = "af13b4723ee7dc256278d80341de9f55bba07652316543bf6fd7fa5eb9bc8acf";

async fn connect(user: &str, prefix: Prefix) -> (Docker, TempDir) {
    let env = E2eEnv::from_env().expect("run scripts/e2e.sh --run e2e_docker");
    let dir = tempfile::tempdir().unwrap();
    let OpenOutcome::Ready(vault) = Vault::open(DataDir::open(dir.path()).unwrap(), Arc::new(MemoryKeyStore::new())).unwrap() else {
        panic!("fresh vault not ready");
    };
    let endpoint = Endpoint {
        host: Endpoint::parse_host(&env.host).unwrap(),
        port: env.port,
    };
    vault.trust_host_key_if_unknown(&endpoint, &env.host_key).unwrap();
    let draft = ConnectionDraft {
        name: user.into(),
        host: env.host,
        port: env.port,
        user: user.into(),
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
    };
    let id = vault
        .save_connection(None, draft, None, SecretChange::Set(Zeroizing::new("rokan-test-pw".into())), SecretChange::Keep)
        .unwrap()
        .id;
    let manager = ConnectionManager::new(
        Arc::new(Mutex::new(vault)),
        Handle::current(),
        dir.path().to_owned(),
        Arc::new(common::NoPrompts),
        Settings::default(),
    );
    let docker = manager.docker(id, Mode::NonInteractive);
    let expected = ProbeResult::Ready {
        version: "27.3.1-rokan-fixture".into(),
        compose: Some("2.29.7".into()),
    };
    assert_eq!(docker.probe_with_prefix().await.unwrap(), (expected.clone(), prefix));
    assert_eq!(manager.docker(id, Mode::NonInteractive).probe().await.unwrap(), expected);
    (docker, dir)
}

async fn next(stream: &mut StreamHandle) -> StreamEvent {
    timeout(Duration::from_secs(10), stream.events().recv())
        .await
        .expect("stream timed out")
        .expect("stream ended without close")
}

async fn read(mut stream: StreamHandle) -> (String, String) {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let mut exit = None;
    loop {
        match next(&mut stream).await {
            StreamEvent::Stdout(data) => out.extend_from_slice(&data),
            StreamEvent::Stderr(data) => err.extend_from_slice(&data),
            StreamEvent::Exit(code) => exit = code,
            StreamEvent::Closed(reason) => {
                assert_eq!(reason, CloseReason::Remote);
                break;
            }
        }
    }
    assert_eq!(exit, Some(0));
    (String::from_utf8(out).unwrap(), String::from_utf8(err).unwrap())
}

#[tokio::test]
#[ignore = "requires scripts/e2e.sh --run e2e_docker"]
async fn e2e_docker_list_act_logs_pull() {
    let (docker, _dir) = connect("pw", Prefix::Docker).await;
    let spec = RunSpec {
        image: "fixture".into(),
        env: vec!["VALUE=  a'b $HOME  ".into()],
        ..Default::default()
    };
    assert_eq!(docker.run(spec).await.unwrap(), ID);
    let snapshot = docker.refresh().await.unwrap();
    assert_eq!(snapshot.containers.len(), 1);
    assert_eq!(docker.resource_counts().await.unwrap(), [1, 1, 1]);
    let web = &snapshot.containers[0];
    assert_eq!(web.id, ID);
    assert_eq!(web.name, "app-web");
    assert_eq!(web.cpu.as_deref(), Some("11.4%"));
    assert_eq!(web.project.as_deref(), Some("app"));
    assert_eq!(snapshot.projects[0].config_files, ["/opt/app/compose.yaml"]);
    docker.compose(&snapshot.projects[0], ComposeAction::Restart).await.unwrap();
    let details = docker.inspect(ID).await.unwrap();
    assert_eq!(details.command, "node server.js");
    assert_eq!(details.image_created, "2026-11-23T09:02:00Z");
    assert_eq!(docker.references(vec![ID.into()]).await.unwrap()[0].mounts[0].source, "app_cache");
    assert!(matches!(docker.act(ID, "old-web", Action::Restart).await, Err(DockerError::Changed)));
    docker.act(ID, "app-web", Action::Restart).await.unwrap();
    let images = docker.images().await.unwrap();
    assert_eq!(images[0].id, details.image_id);
    assert_eq!(images[0].architecture, "linux/amd64");
    assert_eq!(images[0].layers, Some(2));
    assert_eq!(images[0].workdir, "/app");
    assert_eq!(images[0].command, "node server.js");
    assert_eq!(docker.volumes().await.unwrap()[0].created_at, "2026-11-17T08:02:00Z");
    let networks = docker.networks().await.unwrap();
    assert_eq!(networks[0].subnet, "172.18.0.0/16");
    assert_eq!(networks[0].gateway, "172.18.0.1");
    docker.create_volume("cache", "").await.unwrap();
    docker.create_network("jobs", "", "10.8.0.0/16").await.unwrap();
    docker.create_network("automatic", "bridge", "").await.unwrap();
    assert_eq!(docker.prune_estimate().await.unwrap(), 441_000_000);
    docker.prune_system().await.unwrap();
    let (logs, errors) = read(docker.logs(ID).await.unwrap()).await;
    assert!(logs.contains("INFO started"));
    assert!(errors.contains("WARN retry"));
    let (pull, _) = read(docker.pull("acme/app:2.4.1").await.unwrap()).await;
    assert!(pull.lines().any(|s| matches!(
        pull_line(s),
        PullLine::Layer {
            current: Some(1_000_000),
            total: Some(2_000_000),
            ..
        }
    )));
    assert!(pull.contains("Pull complete"));
    let mut cancel = docker.pull("acme/app:slow").await.unwrap();
    assert!(matches!(next(&mut cancel).await, StreamEvent::Stdout(_)));
    assert!(docker.volumes().await.unwrap().iter().any(|v| v.name == "stream-live"));
    cancel.close();
    assert!(cancel.events().recv().await.is_none());
    wait_stopped(&docker).await;
    for _ in 0..2 {
        let mut quiet = docker.logs(&"a".repeat(64)).await.unwrap();
        assert!(matches!(next(&mut quiet).await, StreamEvent::Stdout(_)));
        assert!(docker.volumes().await.unwrap().iter().any(|v| v.name == "stream-live"));
        drop(quiet);
        wait_stopped(&docker).await;
    }
}

async fn wait_stopped(docker: &Docker) {
    timeout(Duration::from_secs(4), async {
        while docker.volumes().await.unwrap().iter().any(|v| v.name == "stream-live") {
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    })
    .await
    .expect("silent remote process survived cancellation");
}

#[tokio::test]
#[ignore = "requires scripts/e2e.sh --run e2e_docker"]
async fn e2e_docker_sudo_fallback() {
    let (docker, _dir) = connect("dockersudo", Prefix::SudoDocker).await;
    assert_eq!(docker.refresh().await.unwrap().containers[0].id, ID);
    docker.act(ID, "app-web", Action::Restart).await.unwrap();
    let bad = RunSpec {
        image: "failure".into(),
        env: vec!["TOKEN=not-in-argv".into()],
        ..Default::default()
    };
    assert!(!format!("{:?}", docker.run(bad).await.unwrap_err()).contains("not-in-argv"));
    docker.create_volume("cache", "local").await.unwrap();
    assert_eq!(docker.prune_estimate().await.unwrap(), 441_000_000);
    docker.prune_system().await.unwrap();
    assert!(read(docker.logs(ID).await.unwrap()).await.0.contains("INFO started"));
}
