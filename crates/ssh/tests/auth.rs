//! Single-hop authentication against TestServer. The temporary agent blocks confirmation
//! between the signer's two authorization checks.

mod common;

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use common::{Script, id, local, spec};
use rokan_ssh::auth::{AgentSource, AuthError, AuthKind, KbdPrompt, KeyProbe};
use rokan_ssh::transport::{ConnectError, Disconnect, connect, probe_public_key};
use rokan_ssh_testkit::{RawKexServer, ServerConfig, TestServer, ed25519_key, question, rsa_key};
use russh::MethodKind::{KeyboardInteractive, Password, PublicKey};
use russh::keys::agent::Constraint;
use russh::keys::agent::client::AgentClient;
use russh::keys::agent::server::{Agent, serve};
use russh::keys::ssh_key::getrandom::SysRng;
use russh::keys::{Algorithm, PrivateKey};
use tokio::sync::{Notify, watch};

fn server(methods: Vec<Vec<russh::MethodKind>>) -> ServerConfig {
    ServerConfig {
        methods,
        authorized_keys: vec![ed25519_key(1).public_key().clone()],
        ..ServerConfig::default()
    }
}

fn auth_error(result: Result<impl Sized, ConnectError>) -> AuthError {
    match result {
        Err(ConnectError::Auth { hop: 0, error }) => error,
        Err(other) => panic!("unexpected error {other:?}"),
        Ok(_) => panic!("unexpected success"),
    }
}

#[tokio::test]
async fn password_ok() {
    let server = TestServer::start(server(vec![vec![Password]])).await;
    let script = Arc::new(Script::default());
    let transport = connect(local(server.port(), vec![AuthKind::Password]), script.clone()).await.unwrap();
    assert_eq!(script.log().passwords, 1);
    assert_eq!(server.methods_tried(), ["none", "password"]);
    assert!(!transport.is_closed());
    assert_eq!(*transport.closed().borrow(), None);
    transport.close();
    assert!(transport.is_closed());
    assert_eq!(*transport.closed().borrow(), Some(Disconnect::Local));
}

#[tokio::test]
async fn publickey_ok() {
    let server = TestServer::start(server(vec![vec![PublicKey]])).await;
    let script = Arc::new(Script {
        keys: vec![(id(1), Ok(Arc::new(ed25519_key(1))))],
        ..Script::default()
    });
    connect(local(server.port(), vec![AuthKind::PublicKey(id(1))]), script.clone()).await.unwrap();
    assert_eq!(script.log().private_keys, [id(1)]);
    assert_eq!(server.attempts()[1].algorithm.as_deref(), Some("ssh-ed25519"));
}

#[tokio::test]
async fn rsa_key_uses_sha512_when_no_sig_algs() {
    let rsa = rsa_key();
    let server = TestServer::start(ServerConfig {
        methods: vec![vec![PublicKey]],
        authorized_keys: vec![rsa.public_key().clone()],
        host_key_algorithms: vec![Algorithm::Ed25519],
        ..ServerConfig::default()
    })
    .await;
    let script = Arc::new(Script {
        keys: vec![(id(2), Ok(Arc::new(rsa)))],
        ..Script::default()
    });
    connect(local(server.port(), vec![AuthKind::PublicKey(id(2))]), script).await.unwrap();
    assert_eq!(server.methods_tried(), ["none", "publickey"]);
    assert_eq!(server.attempts()[1].algorithm.as_deref(), Some("rsa-sha2-512"));
}

async fn sign_with(answers: Vec<Result<(), AuthError>>) -> (TestServer, Arc<Script>, Result<(), ConnectError>) {
    let server = TestServer::start(server(vec![vec![PublicKey]])).await;
    let script = Arc::new(Script {
        keys: vec![(id(1), Ok(Arc::new(ed25519_key(1))))],
        signatures: Mutex::new(answers.into()),
        ..Script::default()
    });
    let result = connect(local(server.port(), vec![AuthKind::PublicKey(id(1))]), script.clone()).await;
    (server, script, result.map(drop))
}

#[tokio::test]
async fn signature_refused_before_signing() {
    let (server, script, result) = sign_with(vec![Err(AuthError::Cancelled)]).await;
    assert_eq!(auth_error(result), AuthError::Cancelled);
    assert_eq!(script.log().signature_checks, 1);
    assert!(server.methods_tried().contains(&"publickey"), "{:?}", server.methods_tried());
    assert_eq!(server.signed_logins(), 0);
}

#[tokio::test]
async fn signature_withheld_after_signing() {
    let (server, script, result) = sign_with(vec![Ok(()), Err(AuthError::Cancelled)]).await;
    assert_eq!(auth_error(result), AuthError::Cancelled);
    assert_eq!(script.log().signature_checks, 2);
    assert_eq!(server.signed_logins(), 0);
}

#[tokio::test]
async fn signature_sent_when_authorized() {
    let (server, script, result) = sign_with(vec![Ok(()), Ok(())]).await;
    result.unwrap();
    assert_eq!(script.log().signature_checks, 2);
    assert_eq!(server.signed_logins(), 1);
}

#[cfg(unix)]
struct Incoming(tokio::net::UnixListener);

#[cfg(unix)]
impl futures_core::Stream for Incoming {
    type Item = std::io::Result<tokio::net::UnixStream>;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let (stream, _) = std::task::ready!(self.0.poll_accept(cx))?;
        Poll::Ready(Some(Ok(stream)))
    }
}

#[cfg(unix)]
#[derive(Clone)]
struct HeldConfirm {
    entered: Arc<Notify>,
    gate: watch::Receiver<bool>,
}

#[cfg(unix)]
impl Agent for HeldConfirm {
    fn confirm(self, _key: Arc<PrivateKey>) -> Box<dyn Future<Output = (Self, bool)> + Unpin + Send> {
        Box::new(Box::pin(async move {
            self.entered.notify_one();
            let opened = self.gate.clone().wait_for(|open| *open).await.is_ok();
            (self, opened)
        }))
    }
}

#[cfg(unix)]
#[tokio::test]
async fn signature_checked_again_after_the_agent_signed() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("agent.sock");
    let (entered, (gate, held)) = (Arc::new(Notify::new()), watch::channel(false));
    let listener = tokio::net::UnixListener::bind(&socket).unwrap();
    let agent = tokio::spawn(serve(
        Incoming(listener),
        HeldConfirm {
            entered: entered.clone(),
            gate: held,
        },
    ));
    let key = ed25519_key(7);
    let mut client = AgentClient::connect_uds(&socket).await.unwrap();
    client.add_identity(&key, &[Constraint::Confirm]).await.unwrap();
    let server = TestServer::start(ServerConfig {
        authorized_keys: vec![key.public_key().clone()],
        ..server(vec![vec![PublicKey]])
    })
    .await;
    let script = Arc::new(Script::default());
    let connecting = tokio::spawn(connect(local(server.port(), vec![AuthKind::Agent(AgentSource::Path(socket))]), script.clone()));
    tokio::time::timeout(Duration::from_secs(5), entered.notified()).await.unwrap();
    assert_eq!(script.log().signature_checks, 1);
    script.signatures.lock().unwrap().push_back(Err(AuthError::Cancelled));
    gate.send(true).unwrap();
    let result = tokio::time::timeout(Duration::from_secs(5), connecting).await.unwrap().unwrap();
    let error = AuthError::Cancelled;
    assert_eq!(result.err(), Some(ConnectError::Auth { hop: 0, error }));
    assert_eq!(script.log().signature_checks, 2);
    let started = Instant::now();
    while server.open_connections() > 0 {
        assert!(started.elapsed() < Duration::from_secs(5), "the server kept the connection");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(server.signed_logins(), 0);
    agent.abort();
}

#[tokio::test]
async fn stored_key_that_cannot_sign_ends_like_a_lost_session() {
    let server = TestServer::start(server(vec![vec![PublicKey], vec![Password]])).await;
    let encrypted = ed25519_key(1).encrypt(&mut SysRng, "pw").unwrap();
    let script = Arc::new(Script {
        keys: vec![(id(1), Ok(Arc::new(encrypted)))],
        ..Script::default()
    });
    let result = connect(local(server.port(), vec![AuthKind::PublicKey(id(1)), AuthKind::Password]), script.clone()).await;
    assert_eq!(auth_error(result), AuthError::Disconnected);
    assert_eq!(server.methods_tried(), ["none", "publickey"]);
    let probed = probe_public_key(local(server.port(), vec![]), script, id(1)).await;
    assert!(matches!(probed, Err(ConnectError::Io { hop: 0, .. })), "{probed:?}");
    assert_eq!(server.signed_logins(), 0);
}

#[tokio::test]
async fn kbd_two_rounds() {
    let server = TestServer::start(ServerConfig {
        kbd_rounds: vec![vec![question("Password: ", false, "secret")], vec![question("Code: ", true, "123")]],
        ..server(vec![vec![KeyboardInteractive]])
    })
    .await;
    let script = Arc::new(Script {
        kbd: Script::kbd_answers(vec![Ok(Some(vec!["secret".to_owned()])), Ok(Some(vec!["123".to_owned()]))]),
        ..Script::default()
    });
    connect(local(server.port(), vec![AuthKind::KeyboardInteractive]), script.clone())
        .await
        .unwrap();
    let log = script.log();
    let prompts = log.kbd.iter().map(|r| r.prompts.clone()).collect::<Vec<_>>();
    assert_eq!(
        prompts,
        [
            vec![KbdPrompt {
                text: "Password: ".to_owned(),
                echo: false
            }],
            vec![KbdPrompt {
                text: "Code: ".to_owned(),
                echo: true
            }]
        ]
    );
}

async fn kbd_server_with_prompts(count: usize) -> TestServer {
    TestServer::start(ServerConfig {
        kbd_rounds: vec![vec![question("Code: ", false, "123"); count]],
        ..server(vec![vec![KeyboardInteractive]])
    })
    .await
}

#[tokio::test]
async fn kbd_accepts_32_prompts() {
    let server = kbd_server_with_prompts(32).await;
    let script = Arc::new(Script {
        kbd: Script::kbd_answers(vec![Ok(Some(vec!["123".to_owned(); 32]))]),
        ..Script::default()
    });
    connect(local(server.port(), vec![AuthKind::KeyboardInteractive]), script.clone())
        .await
        .unwrap();
    assert_eq!(script.log().kbd.len(), 1);
}

async fn assert_oversized_kbd_request_rejected(interactive: bool) {
    let server = kbd_server_with_prompts(33).await;
    let script = Arc::new(Script {
        interactive,
        ..Script::default()
    });
    let error = connect(local(server.port(), vec![AuthKind::KeyboardInteractive]), script.clone()).await.err();
    assert!(
        matches!(&error, Some(ConnectError::Protocol { hop: 0, error }) if error == "33 keyboard-interactive prompts exceed the limit of 32"),
        "{error:?}"
    );
    assert!(script.log().kbd.is_empty());
}

#[tokio::test]
async fn kbd_rejects_33_prompts_before_callback() {
    assert_oversized_kbd_request_rejected(true).await;
}

#[tokio::test]
async fn non_interactive_kbd_rejects_33_prompts_as_protocol_error() {
    assert_oversized_kbd_request_rejected(false).await;
}

#[tokio::test]
async fn kbd_zero_prompts_not_shown() {
    let server = TestServer::start(ServerConfig {
        kbd_rounds: vec![vec![], vec![question("Password: ", false, "secret")]],
        ..server(vec![vec![KeyboardInteractive]])
    })
    .await;
    let script = Arc::new(Script {
        kbd: Script::kbd_answers(vec![Ok(Some(vec!["secret".to_owned()]))]),
        ..Script::default()
    });
    connect(local(server.port(), vec![AuthKind::KeyboardInteractive]), script.clone())
        .await
        .unwrap();
    assert_eq!(script.log().kbd.len(), 1);
}

#[tokio::test]
async fn kbd_wrong_answer_count_fails() {
    let server = TestServer::start(server(vec![vec![KeyboardInteractive]])).await;
    let script = Arc::new(Script {
        kbd: Script::kbd_answers(vec![Ok(Some(vec!["a".to_owned(), "b".to_owned()]))]),
        ..Script::default()
    });
    let result = connect(local(server.port(), vec![AuthKind::KeyboardInteractive]), script).await;
    assert!(matches!(result, Err(ConnectError::Protocol { hop: 0, .. })), "{:?}", result.err());
}

#[tokio::test]
async fn partial_success_then_kbd() {
    let server = TestServer::start(server(vec![vec![PublicKey, KeyboardInteractive]])).await;
    let script = Arc::new(Script {
        keys: vec![(id(1), Ok(Arc::new(ed25519_key(1))))],
        kbd: Script::kbd_answers(vec![Ok(Some(vec!["secret".to_owned()]))]),
        ..Script::default()
    });
    let auth = vec![AuthKind::KeyboardInteractive, AuthKind::PublicKey(id(1))];
    connect(local(server.port(), auth), script).await.unwrap();
    assert_eq!(server.methods_tried(), ["none", "publickey", "keyboard-interactive"]);
}

#[tokio::test]
async fn accepted_keys_are_reported() {
    let server = TestServer::start(server(vec![vec![PublicKey, KeyboardInteractive]])).await;
    let script = Arc::new(Script {
        keys: vec![(id(1), Ok(Arc::new(ed25519_key(1)))), (id(2), Ok(Arc::new(ed25519_key(2))))],
        kbd: Script::kbd_answers(vec![Ok(Some(vec!["secret".to_owned()]))]),
        ..Script::default()
    });
    let auth = vec![AuthKind::PublicKey(id(2)), AuthKind::PublicKey(id(1)), AuthKind::KeyboardInteractive];
    connect(local(server.port(), auth), script.clone()).await.unwrap();
    assert_eq!(script.log().accepted, [(0, ed25519_key(1).public_key().clone(), true)]);

    let server = TestServer::start(self::server(vec![vec![PublicKey], vec![Password]])).await;
    let script = Arc::new(Script {
        keys: vec![(id(1), Ok(Arc::new(ed25519_key(1)))), (id(2), Ok(Arc::new(ed25519_key(2))))],
        ..Script::default()
    });
    let auth = vec![AuthKind::PublicKey(id(2)), AuthKind::Password, AuthKind::PublicKey(id(1))];
    connect(local(server.port(), auth), script.clone()).await.unwrap();
    assert!(script.log().accepted.is_empty());
    connect(local(server.port(), vec![AuthKind::PublicKey(id(1))]), script.clone()).await.unwrap();
    assert_eq!(script.log().accepted, [(0, ed25519_key(1).public_key().clone(), false)]);
}

#[tokio::test]
async fn cancel_stops_everything() {
    let server = TestServer::start(server(vec![vec![KeyboardInteractive], vec![Password]])).await;
    let script = Arc::new(Script {
        kbd: Script::kbd_answers(vec![Ok(None)]),
        ..Script::default()
    });
    let result = connect(local(server.port(), vec![AuthKind::KeyboardInteractive, AuthKind::Password]), script.clone()).await;
    assert_eq!(auth_error(result), AuthError::Cancelled);
    assert_eq!(script.log().passwords, 0);
    assert_eq!(server.methods_tried(), ["none", "keyboard-interactive"]);
}

#[tokio::test]
async fn non_interactive_fails_fast() {
    let server = TestServer::start(server(vec![vec![KeyboardInteractive], vec![Password]])).await;
    let script = Arc::new(Script {
        interactive: false,
        ..Script::default()
    });
    let result = connect(local(server.port(), vec![AuthKind::KeyboardInteractive, AuthKind::Password]), script.clone()).await;
    assert_eq!(auth_error(result), AuthError::InteractionRequired);
    assert_eq!(script.log().kbd.len(), 0);
    assert_eq!(script.log().passwords, 0);

    let script = Arc::new(Script {
        interactive: false,
        password: Err(AuthError::InteractionRequired),
        ..Script::default()
    });
    let result = connect(local(server.port(), vec![AuthKind::Password, AuthKind::KeyboardInteractive]), script.clone()).await;
    assert_eq!(auth_error(result), AuthError::InteractionRequired);
    assert_eq!(script.log().kbd.len(), 0);
    assert_eq!(server.methods_tried(), ["none", "keyboard-interactive", "none"]);
}

#[tokio::test]
async fn locked_stops() {
    let server = TestServer::start(server(vec![vec![Password], vec![PublicKey]])).await;
    let script = Arc::new(Script {
        password: Err(AuthError::Locked),
        keys: vec![(id(1), Ok(Arc::new(ed25519_key(1))))],
        ..Script::default()
    });
    let result = connect(local(server.port(), vec![AuthKind::Password, AuthKind::PublicKey(id(1))]), script.clone()).await;
    assert_eq!(auth_error(result), AuthError::Locked);
    assert!(script.log().private_keys.is_empty());
}

#[tokio::test]
async fn exhausted_lists_remaining() {
    let server = TestServer::start(server(vec![vec![Password], vec![PublicKey]])).await;
    let script = Arc::new(Script {
        password: Ok(Some("wrong".to_owned())),
        ..Script::default()
    });
    let result = connect(local(server.port(), vec![AuthKind::Password]), script).await;
    assert_eq!(
        auth_error(result),
        AuthError::Exhausted {
            attempted: vec!["password".to_owned()],
            remaining: vec!["password".to_owned(), "publickey".to_owned()]
        }
    );
}

#[tokio::test]
async fn host_key_rejected_before_auth() {
    let server = TestServer::start(server(vec![vec![Password], vec![PublicKey]])).await;
    let script = Arc::new(Script {
        reject_hops: vec![0],
        keys: vec![(id(1), Ok(Arc::new(ed25519_key(1))))],
        ..Script::default()
    });
    let result = connect(local(server.port(), vec![AuthKind::Password, AuthKind::PublicKey(id(1))]), script.clone()).await;
    assert_eq!(result.err(), Some(ConnectError::HostKeyRejected { hop: 0 }));
    assert!(server.attempts().is_empty());
    let log = script.log();
    assert_eq!(log.verified.len(), 1);
    assert_eq!(log.passwords, 0);
    assert!(log.private_keys.is_empty());
}

#[tokio::test]
async fn certificate_host_key_rejected() {
    let server = RawKexServer::start("ssh-ed25519-cert-v01@openssh.com").await;
    let script = Arc::new(Script::default());
    let result = connect(local(server.port(), vec![AuthKind::Password]), script.clone()).await;
    assert!(matches!(result, Err(ConnectError::Protocol { hop: 0, .. })), "{:?}", result.err());
    assert!(script.log().verified.is_empty());
}

#[tokio::test]
async fn invalid_endpoint_rejected() {
    let script = Arc::new(Script::default());
    for spec in [
        spec("a b", 22, "alice", vec![AuthKind::Password]),
        spec("127.0.0.1", 0, "alice", vec![AuthKind::Password]),
    ] {
        let result = connect(spec, script.clone()).await;
        assert!(matches!(result, Err(ConnectError::Protocol { hop: 0, .. })), "{:?}", result.err());
    }
    assert_eq!(script.log().known_lookups, 0);
}

#[tokio::test]
async fn handshake_timeout_excludes_prompt() {
    let server = TestServer::start(server(vec![vec![Password]])).await;
    let script = Arc::new(Script {
        host_delay: Duration::from_millis(500),
        ..Script::default()
    });
    let mut spec = local(server.port(), vec![AuthKind::Password]);
    spec.timeouts.handshake = Duration::from_millis(200);
    connect(spec.clone(), script).await.unwrap();

    let stalled = RawKexServer::start("ssh-ed25519").await;
    spec.hops[0].endpoint.port = stalled.port();
    let started = Instant::now();
    let result = connect(spec, Arc::new(Script::default())).await;
    let elapsed = started.elapsed();
    assert_eq!(result.err(), Some(ConnectError::Timeout { hop: 0 }));
    assert!(elapsed >= Duration::from_millis(200) && elapsed < Duration::from_secs(2), "{elapsed:?}");
}

#[tokio::test]
async fn banner_forwarded() {
    let server = TestServer::start(ServerConfig {
        banner: Some("Authorized use only\n".to_owned()),
        ..server(vec![vec![Password]])
    })
    .await;
    let script = Arc::new(Script::default());
    connect(local(server.port(), vec![AuthKind::Password]), script.clone()).await.unwrap();
    assert_eq!(script.log().banners, ["Authorized use only\n"]);
}

#[tokio::test]
async fn probe_partial_and_rejected() {
    let server = TestServer::start(server(vec![vec![PublicKey, KeyboardInteractive]])).await;
    let script = Arc::new(Script {
        keys: vec![(id(1), Ok(Arc::new(ed25519_key(1)))), (id(2), Ok(Arc::new(ed25519_key(2))))],
        ..Script::default()
    });
    let spec = local(server.port(), vec![AuthKind::Password]);
    assert_eq!(probe_public_key(spec.clone(), script.clone(), id(1)).await, Ok(KeyProbe::AcceptedPartial));
    assert_eq!(probe_public_key(spec, script, id(2)).await, Ok(KeyProbe::Rejected));
    assert_eq!(server.methods_tried(), ["publickey", "publickey"]);
}

#[tokio::test]
async fn probe_server_drops_after_sign() {
    let server = TestServer::start(ServerConfig {
        drop_after_signature: true,
        ..server(vec![vec![PublicKey]])
    })
    .await;
    let script = Arc::new(Script {
        keys: vec![(id(1), Ok(Arc::new(ed25519_key(1))))],
        ..Script::default()
    });
    let result = probe_public_key(local(server.port(), vec![]), script, id(1)).await;
    assert!(matches!(result, Err(ConnectError::Io { hop: 0, .. })), "{result:?}");
}

#[tokio::test]
async fn missing_key_falls_through() {
    let server = TestServer::start(server(vec![vec![PublicKey], vec![Password]])).await;
    let script = Arc::new(Script {
        keys: vec![(id(1), Err(AuthError::Credential("missing".to_owned())))],
        ..Script::default()
    });
    connect(local(server.port(), vec![AuthKind::PublicKey(id(1)), AuthKind::Password]), script.clone())
        .await
        .unwrap();
    assert_eq!(script.log().private_keys, [id(1)]);
    assert_eq!(server.methods_tried(), ["none", "password"]);
}

#[tokio::test]
async fn only_key_missing_is_exhausted() {
    let server = TestServer::start(server(vec![vec![PublicKey]])).await;
    let script = Arc::new(Script {
        keys: vec![(id(1), Err(AuthError::Credential("missing".to_owned())))],
        ..Script::default()
    });
    let result = connect(local(server.port(), vec![AuthKind::PublicKey(id(1))]), script.clone()).await;
    assert_eq!(
        auth_error(result),
        AuthError::Exhausted {
            attempted: Vec::new(),
            remaining: vec!["publickey".to_owned()]
        }
    );
    assert_eq!(script.log().private_keys, [id(1)]);
}

#[tokio::test]
async fn abandoned_connect_drops_host_key_prompt() {
    let server = TestServer::start(server(vec![vec![Password]])).await;
    let script = Arc::new(Script {
        host_delay: Duration::from_secs(3600),
        ..Script::default()
    });
    let abandoned = tokio::time::timeout(
        Duration::from_millis(300),
        connect(local(server.port(), vec![AuthKind::Password]), script.clone()),
    )
    .await;
    assert!(abandoned.is_err());
    assert_eq!(script.log().verified.len(), 1);
    let started = Instant::now();
    while server.open_connections() > 0 || script.log().verify_dropped == 0 {
        assert!(started.elapsed() < Duration::from_secs(1), "connection or host key prompt still alive");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(script.log().passwords, 0);
}
