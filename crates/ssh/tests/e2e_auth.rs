//! OpenSSH authentication tests via scripts/e2e.sh. Use a temporary HOME and private agent
//! socket. Even the in-process signature test requires the harness-generated key.

mod common;

use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::{Script, id, local, spec};
use rokan_ssh::auth::{AgentSource, AuthError, AuthKind};
use rokan_ssh::transport::{ConnectError, ConnectSpec, connect};
use rokan_ssh_testkit::{E2eEnv, ServerConfig, TestServer};
use russh::MethodKind;
use russh::keys::{PrivateKey, PublicKey};

const PASSWORD: &str = "rokan-test-pw";

fn env() -> E2eEnv {
    E2eEnv::from_env().expect("ROKAN_E2E_* is not set; run scripts/e2e.sh")
}

fn target(env: &E2eEnv, user: &str, auth: Vec<AuthKind>) -> ConnectSpec {
    spec(&env.host, env.port, user, auth)
}

fn script(env: &E2eEnv) -> Arc<Script> {
    let key = PrivateKey::from_openssh(std::fs::read_to_string(&env.user_key).unwrap()).unwrap();
    Arc::new(Script {
        trusted: vec![env.host_key.clone()],
        password: Ok(Some(PASSWORD.to_owned())),
        keys: vec![(id(1), Ok(Arc::new(key)))],
        kbd: Script::kbd_answers(vec![Ok(Some(vec![PASSWORD.to_owned()]))]),
        ..Script::default()
    })
}

#[tokio::test]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_password() {
    let env = env();
    let script = script(&env);
    let transport = connect(target(&env, "pw", vec![AuthKind::Password]), script.clone()).await.unwrap();
    assert!(!transport.is_closed());
    assert_eq!(script.log().verified.len(), 1);
}

#[tokio::test]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_publickey() {
    let env = env();
    let script = script(&env);
    connect(target(&env, "key", vec![AuthKind::Password, AuthKind::PublicKey(id(1))]), script.clone())
        .await
        .unwrap();
    assert_eq!(script.log().passwords, 0);
}

#[tokio::test]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_keyboard_interactive() {
    let env = env();
    let script = script(&env);
    connect(target(&env, "kbd", vec![AuthKind::KeyboardInteractive]), script.clone()).await.unwrap();
    assert_eq!(script.log().kbd.len(), 1);
    assert!(!script.log().kbd[0].prompts[0].echo);
}

#[tokio::test]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_mfa_partial_success() {
    let env = env();
    let script = script(&env);
    connect(
        target(&env, "mfa", vec![AuthKind::KeyboardInteractive, AuthKind::PublicKey(id(1))]),
        script.clone(),
    )
    .await
    .unwrap();
    assert_eq!(script.log().private_keys, [id(1)]);
    assert_eq!(script.log().kbd.len(), 1);
}

struct Agent(Child);

impl Drop for Agent {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn start_agent(home: &Path, socket: &Path, key: &Path) -> Agent {
    let agent = Agent(
        Command::new("ssh-agent")
            .arg("-D")
            .arg("-a")
            .arg(socket)
            .env("HOME", home)
            .stdout(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let started = Instant::now();
    while !socket.exists() {
        assert!(started.elapsed() < Duration::from_secs(5), "ssh-agent did not create its socket");
        std::thread::sleep(Duration::from_millis(20));
    }
    let added = Command::new("ssh-add")
        .arg("-q")
        .arg(key)
        .env("HOME", home)
        .env("SSH_AUTH_SOCK", socket)
        .status()
        .unwrap();
    assert!(added.success());
    agent
}

#[tokio::test]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_agent() {
    let env = env();
    let home = tempfile::tempdir().unwrap();
    let socket = home.path().join("agent.sock");
    let _agent = start_agent(home.path(), &socket, &env.user_key);
    let script = script(&env);
    connect(target(&env, "key", vec![AuthKind::Agent(AgentSource::Path(socket))]), script.clone())
        .await
        .unwrap();
    assert!(script.log().private_keys.is_empty());
}

#[tokio::test]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_agent_signature_withheld() {
    let env = env();
    let public = PublicKey::from_openssh(&std::fs::read_to_string(env.user_key.with_extension("pub")).unwrap()).unwrap();
    let server = TestServer::start(ServerConfig {
        methods: vec![vec![MethodKind::PublicKey]],
        authorized_keys: vec![public],
        ..ServerConfig::default()
    })
    .await;
    let home = tempfile::tempdir().unwrap();
    let socket = home.path().join("agent.sock");
    let _agent = start_agent(home.path(), &socket, &env.user_key);
    let script = Arc::new(Script {
        signatures: Mutex::new(vec![Ok(()), Err(AuthError::Cancelled)].into()),
        ..Script::default()
    });
    let result = connect(local(server.port(), vec![AuthKind::Agent(AgentSource::Path(socket))]), script.clone()).await;
    let error = AuthError::Cancelled;
    assert_eq!(result.err(), Some(ConnectError::Auth { hop: 0, error }));
    assert_eq!(script.log().signature_checks, 2);
    assert_eq!(server.signed_logins(), 0);
}
