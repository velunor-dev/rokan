//! OpenSSH stream and forwarding tests via scripts/e2e.sh. Isolate the temporary agent exchange
//! in a task so assertion failures still allow cleanup. Keep docker exec off runtime workers.

mod common;

use std::net::SocketAddr;
use std::path::Path;
use std::process::{Command, Output};
use std::sync::Arc;
use std::time::Duration;

use common::{Script, id, spec};
use rokan_ssh::auth::AuthKind;
use rokan_ssh::channel::{ChannelError, ChannelEvent, ChannelOwner};
use rokan_ssh::forward::Forwarded;
use rokan_ssh::stream::StreamTarget;
use rokan_ssh::transport::{Transport, connect};
use rokan_ssh_testkit::E2eEnv;
use russh::keys::PrivateKey;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc;

fn env() -> E2eEnv {
    E2eEnv::from_env().expect("ROKAN_E2E_* is not set; run scripts/e2e.sh")
}

async fn transport(env: &E2eEnv) -> Transport {
    let key = PrivateKey::from_openssh(std::fs::read_to_string(&env.user_key).unwrap()).unwrap();
    let script = Arc::new(Script {
        trusted: vec![env.host_key.clone()],
        keys: vec![(id(1), Ok(Arc::new(key)))],
        ..Script::default()
    });
    connect(spec(&env.host, env.port, "key", vec![AuthKind::PublicKey(id(1))]), script)
        .await
        .unwrap()
}

fn owner() -> ChannelOwner {
    ChannelOwner::Forward(id(1))
}

async fn within<T>(future: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(5), future).await.expect("timed out")
}

async fn run(transport: &Transport, command: &str) -> (Option<u32>, String) {
    let (tx, mut events) = mpsc::unbounded_channel();
    let sink = Box::new(move |event| {
        let _ = tx.send(event);
    });
    let _channel = transport
        .open_session(ChannelOwner::Command(id(2)), None, Some(command.to_owned()), sink)
        .await
        .unwrap();
    let mut status = None;
    let mut output = Vec::new();
    loop {
        match within(events.recv()).await.unwrap() {
            ChannelEvent::Data(data) => output.extend_from_slice(&data),
            ChannelEvent::ExitStatus(code) => status = Some(code),
            ChannelEvent::Closed(_) => break,
            _ => {}
        }
    }
    (status, String::from_utf8(output).unwrap())
}

fn variable<'a>(output: &'a str, name: &str) -> &'a str {
    let start = output.find(&format!("{name}=")).unwrap_or_else(|| panic!("no {name} in {output:?}"));
    let rest = &output[start + name.len() + 1..];
    &rest[..rest.find(';').unwrap()]
}

async fn docker_bash(container: &str, script: String) -> Output {
    let container = container.to_owned();
    tokio::task::spawn_blocking(move || Command::new("docker").args(["exec", &container, "bash", "-c", &script]).output().unwrap())
        .await
        .unwrap()
}

#[tokio::test]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_sftp_subsystem_answers_init() {
    let transport = transport(&env()).await;
    let mut stream = transport.open_stream(owner(), StreamTarget::Subsystem("sftp".to_owned())).await.unwrap();
    within(stream.write_all(&[0, 0, 0, 5, 1, 0, 0, 0, 3])).await.unwrap();
    let mut got = [0u8; 9];
    within(stream.read_exact(&mut got)).await.unwrap();
    assert_eq!(got[4], 2);
    assert_eq!(got[5..], [0, 0, 0, 3]);
}

#[tokio::test]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_unknown_subsystem_is_rejected() {
    let transport = transport(&env()).await;
    let result = transport.open_stream(owner(), StreamTarget::Subsystem("rokan-nope".to_owned())).await;
    assert!(matches!(result.err(), Some(ChannelError::Rejected(_))));
}

#[tokio::test]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_direct_tcpip_reaches_internal_target() {
    let env = env();
    let transport = transport(&env).await;
    let target = StreamTarget::DirectTcpip {
        host: env.target_name.clone(),
        port: 22,
        originator: SocketAddr::from(([127, 0, 0, 1], 0)),
    };
    let mut stream = transport.open_stream(owner(), target).await.unwrap();
    let mut got = [0u8; 8];
    within(stream.read_exact(&mut got)).await.unwrap();
    assert_eq!(&got, b"SSH-2.0-");
}

#[tokio::test]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_direct_streamlocal_reaches_agent_socket() {
    let transport = transport(&env()).await;
    let (status, output) = run(&transport, "d=$(mktemp -d) && HOME=$d ssh-agent -a $d/agent.sock").await;
    assert_eq!(status, Some(0), "{output}");
    let socket = variable(&output, "SSH_AUTH_SOCK").to_owned();
    let pid = variable(&output, "SSH_AGENT_PID").to_owned();
    let dir = Path::new(&socket).parent().unwrap().display().to_string();
    let opened = transport.open_stream(owner(), StreamTarget::DirectStreamlocal(socket)).await;
    let exchange = tokio::spawn(async move {
        let mut stream = opened.unwrap();
        within(stream.write_all(&[0, 0, 0, 1, 11])).await.unwrap();
        let mut got = [0u8; 9];
        within(stream.read_exact(&mut got)).await.unwrap();
        got
    })
    .await;
    let (cleaned, output) = run(&transport, &format!("kill {pid} && rm -rf {dir}")).await;
    assert_eq!(exchange.unwrap(), [0, 0, 0, 5, 12, 0, 0, 0, 0]);
    assert_eq!(cleaned, Some(0), "{output}");
}

#[tokio::test]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_remote_forward_roundtrip() {
    let env = env();
    let transport = transport(&env).await;
    let (tx, mut accepted) = mpsc::unbounded_channel();
    let accept = Box::new(move |forwarded: Forwarded| {
        let _ = tx.send(());
        tokio::spawn(async move {
            let (mut read, mut write) = tokio::io::split(forwarded.stream);
            let _ = tokio::io::copy(&mut read, &mut write).await;
        });
    });
    let forward = transport.forward_remote(owner(), "127.0.0.1", 0, accept).await.unwrap();
    let port = forward.port();
    let roundtrip = format!(r#"exec 3<>/dev/tcp/127.0.0.1/{port} && echo rokan >&3 && IFS= read -r -t 5 line <&3 && [ "$line" = rokan ]"#);
    let output = docker_bash(&env.container, roundtrip).await;
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    assert_eq!(within(accepted.recv()).await, Some(()));
    within(forward.cancel()).await.unwrap();
    let output = docker_bash(&env.container, format!("exec 3<>/dev/tcp/127.0.0.1/{port}")).await;
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!output.status.success());
    assert!(stderr.contains("Connection refused"), "{stderr}");
}
