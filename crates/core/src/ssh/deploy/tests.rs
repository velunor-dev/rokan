use std::fs;
use std::time::Instant;

use rokan_ssh_testkit::{ExecAnswers, MethodKind, ServerConfig};
use ssh_key::private::{Ed25519Keypair, KeypairData};
use ssh_key::{PrivateKey, PublicKey};
use tokio::sync::watch;
use tokio::time::timeout;

use super::*;
use crate::connections::{AuthRef, ConnectionDraft};
use crate::ssh::CommandLimit;
use crate::testing::{Fixture, WAIT, draft_of, fast, fixture};

fn key(seed: u8) -> PublicKey {
    PrivateKey::new(KeypairData::from(Ed25519Keypair::from_seed(&[seed; 32])), "c")
        .unwrap()
        .public_key()
        .clone()
}

fn type_body(key: &PublicKey) -> String {
    let openssh = key.to_openssh().unwrap();
    openssh.rsplit_once(' ').unwrap().0.to_owned()
}

#[test]
fn presence_follows_type_and_body() {
    let (key, other) = (key(1), key(2));
    let body = type_body(&key);
    let (kind, data) = body.split_once(' ').unwrap();
    let cases = [
        (
            format!("# comment\n\nfrom=\"a b\",command=\"echo \\\"x\\\"\" {body} c\n"),
            Presence::PresentRestricted,
        ),
        (format!("no-pty\t{body}\r\n"), Presence::PresentRestricted),
        (format!("{body}\n"), Presence::Present),
        (format!("{body}  some other comment\r\n"), Presence::Present),
        (format!("from=\"x\" {body} a\n{body} b"), Presence::Present),
        (format!("{} c\nfrom=\"{body}\" {} d\n", type_body(&other), type_body(&other)), Presence::Absent),
        (String::new(), Presence::Absent),
        ("garbage\n# only a comment\n".to_owned(), Presence::Absent),
        (format!("{kind} {data}A\n"), Presence::Absent),
        (format!("ssh-rsa {data}\n"), Presence::Absent),
    ];
    for (text, presence) in cases {
        assert_eq!(find(&text, &key).0, presence, "{text:?}");
    }
}

#[test]
fn key_line_validation() {
    assert_eq!(key_body("ssh-ed25519 AAAA+/= laptop").as_deref(), Some("ssh-ed25519 AAAA+/="));
    assert_eq!(key_body("sk-ssh-ed25519@openssh.com AAAA").as_deref(), Some("sk-ssh-ed25519@openssh.com AAAA"));
    for bad in [
        "ssh-ed25519 AAAA'x c",
        "ssh-ed25519 AAAA\nx c",
        "ssh-$ed25519 AAAA c",
        "ssh-ed25519 AA$A c",
        "ssh-ed25519",
        "ssh-ed25519  AAAA",
        " AAAA",
    ] {
        assert_eq!(key_body(bad), None, "{bad:?}");
    }
    let body = key_body(&key(3).to_openssh().unwrap()).unwrap();
    assert_eq!(body, type_body(&key(3)));
    assert!(tagged(&format!("{body} rokan-0123abcd"), &body));
    for bad in [
        "rokan",
        "rokan-0123abc",
        "rokan-0123abcde",
        "rokan-0123ABCD",
        "rokan-0123abcd ",
        "x rokan-0123abcd",
    ] {
        assert!(!tagged(&format!("{body} {bad}"), &body), "{bad:?}");
    }
    assert!(!tagged(&format!("{} rokan-0123abcd", type_body(&key(4))), &body));
}

#[test]
fn read_command_runs_under_posix_sh() {
    let script = READ.strip_prefix("/bin/sh -c '").and_then(|rest| rest.strip_suffix('\'')).unwrap();
    assert!(!script.contains('\''), "{script}");
}

#[test]
fn script_has_single_insertion_point() {
    for (script, body) in [(APPEND, include_str!("../deploy_append.sh")), (REVOKE, include_str!("../deploy_revoke.sh"))] {
        assert_eq!(script.matches(PLACEHOLDER).count(), 1);
        assert_eq!(body.lines().next(), Some("KEY='@ROKAN_KEY@'"));
        assert_eq!(script.matches('\'').count() % 2, 0);
        let script = script.replacen(PLACEHOLDER, "ssh-ed25519 AAAA rokan-0123abcd", 1);
        assert!(script.contains("\nKEY='ssh-ed25519 AAAA rokan-0123abcd'\n"));
        assert!(!script.contains(PLACEHOLDER));
    }
}

#[test]
fn revoke_script_takes_only_tagged_lines() {
    let body = type_body(&key(1));
    let line = format!("{body} rokan-0123abcd");
    assert!(revoke_script(&line).unwrap().contains(&format!("\nKEY='{line}'\n")));
    for line in [
        format!("{body} rokan"),
        format!("{body} rokan-0123abcd'; touch x; '"),
        format!("{body} it's"),
        format!("from=\"a'b\" {body} c"),
        format!("{body} c"),
        format!("{body} rokan-0123abcd x"),
        "x'".to_owned(),
    ] {
        let refused = revoke_script(&line);
        assert!(
            matches!(refused, Err(ManagerError::Profile(ConnectionError::Invalid(ConnectionField::Key)))),
            "{line}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn lock_before_exec_confirmation_sends_no_script() {
    let (gate, request_gate) = watch::channel(false);
    let config = ServerConfig {
        request_gate: Some(request_gate),
        ..ServerConfig::default()
    };
    let env = fixture(config, false, fast()).await;
    let pinned = env.manager.route(env.id).await.unwrap().key;
    let (manager, id) = (env.manager.clone(), env.id);
    let running = tokio::spawn(async move { manager.run(id, &pinned, Uuid::nil(), "drain", Some(b"script".to_vec().into()), None).await });
    env.shells(1).await;
    env.manager.set_locked(true);
    gate.send(true).unwrap();
    let ran = timeout(WAIT, running).await.unwrap().unwrap();
    assert!(matches!(ran, Err(ManagerError::Locked)), "{:?}", ran.err());
    let deadline = Instant::now() + WAIT;
    while env.server.client_closes().is_empty() {
        assert!(Instant::now() < deadline, "the uncommitted channel was not closed");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert_eq!(env.server.inputs(), [Vec::<u8>::new()]);
}

#[tokio::test(flavor = "multi_thread")]
async fn deadline_covers_a_stalled_stdin_write() {
    let (_gate, data_gate) = watch::channel(false);
    let config = ServerConfig {
        data_gate: Some(data_gate),
        window_size: 32 * 1024,
        ..ServerConfig::default()
    };
    let env = fixture(config, false, fast()).await;
    let pinned = env.manager.route(env.id).await.unwrap().key;
    let started = Instant::now();
    let ran = timeout(
        WAIT,
        env.manager.run(env.id, &pinned, Uuid::nil(), "drain", Some(vec![0; 1024 * 1024].into()), None),
    )
    .await
    .expect("the deadline did not end the stalled write");
    assert!(matches!(ran, Err(ManagerError::CommandLimit(CommandLimit::Deadline))), "{:?}", ran.err());
    assert!(started.elapsed() >= DEADLINE);
}

#[tokio::test(flavor = "multi_thread")]
async fn probe_on_a_changed_route_fails_the_record() {
    let env = fixture(ServerConfig::default(), false, fast()).await;
    let route = env.manager.route(env.id).await.unwrap();
    let (key, mut record) = {
        let vault = env.manager.vault.lock().unwrap();
        let key = vault.generate_ed25519("k").unwrap();
        let profile = vault.get_connection(env.id).unwrap().unwrap();
        let draft = ConnectionDraft {
            name: profile.name,
            host: profile.host,
            port: profile.port,
            user: "v".to_owned(),
            auth: profile.auth,
            jump: profile.jump,
            proxy: profile.proxy,
            known_hosts: profile.known_hosts,
            group: profile.group,
            notes: profile.notes,
            incomplete: profile.incomplete,
            tags: profile.tags,
            favorite: profile.favorite,
            options: profile.options,
        };
        vault.update_connection(env.id, draft).unwrap();
        let target = route.hops[0].endpoint.clone();
        let record = Deployment {
            id: random_uuid().unwrap(),
            connection: env.id,
            key: key.id,
            fingerprint: key.fingerprint.clone(),
            target,
            user: "u".to_owned(),
            revision: route.key[0].1,
            write: WriteStatus::Written,
            verify: VerifyStatus::NotRun,
            updated_at: 0,
            line: Some(line_of(&key, TAG)),
            revoke: None,
        };
        (key.id, record)
    };
    let (mut stored, gate) = (None, env.manager.lock_changes());
    env.manager.save(&mut record, &mut stored, &gate).await.unwrap();
    let verified = timeout(WAIT, env.manager.verify(&route, record, stored, &gate)).await.unwrap();
    assert!(matches!(verified, Err(ManagerError::Profile(ConnectionError::RouteChanged))), "{verified:?}");
    let records = env.manager.vault.lock().unwrap().deployments_for_connection(env.id).unwrap();
    let saved: Vec<_> = records.iter().map(|d| (d.key, d.write, d.verify)).collect();
    assert_eq!(saved, [(key, WriteStatus::Failed, VerifyStatus::NotRun)]);
}

#[tokio::test(flavor = "multi_thread")]
async fn resume_checks_target() {
    let remote = tempfile::tempdir().unwrap();
    let config = ServerConfig {
        exec_home: Some(remote.path().to_owned()),
        ..ServerConfig::default()
    };
    let env = fixture(config, false, fast()).await;
    let authorized = remote.path().join(".ssh/authorized_keys");
    let installed = || std::fs::read_to_string(&authorized).ok();
    let vault = env.manager.vault.clone();
    vault.lock().unwrap().set_connection_password(env.id, env.server.exec_password()).unwrap();
    let (key, other) = {
        let vault = vault.lock().unwrap();
        (vault.generate_ed25519("k").unwrap(), vault.generate_ed25519("other").unwrap().id)
    };
    let target = env.manager.route(env.id).await.unwrap().hops[0].endpoint.clone();
    let record = |id: u128, write: WriteStatus, verify: VerifyStatus| {
        let d = Deployment {
            id: Uuid::from_u128(id),
            connection: env.id,
            key: key.id,
            fingerprint: key.fingerprint.clone(),
            target: target.clone(),
            user: "u".to_owned(),
            revision: 1,
            write,
            verify,
            updated_at: 0,
            line: Some(line_of(&key, &format!("rokan-{id:08x}"))),
            revoke: None,
        };
        vault.lock().unwrap().record_deployment(&d, None).unwrap();
        d
    };
    let stored = |id: Uuid| {
        let records = vault.lock().unwrap().deployments_for_connection(env.id).unwrap();
        records.into_iter().find(|d| d.id == id).map(|d| (d.write, d.verify))
    };
    let edit_host = |host: &str| {
        let vault = vault.lock().unwrap();
        let mut draft = draft_of(&vault.get_connection(env.id).unwrap().unwrap());
        draft.host = host.to_owned();
        vault.update_connection(env.id, draft).unwrap();
    };
    let refused = |result: Result<Deployment, ManagerError>| {
        assert!(matches!(result, Err(ManagerError::DeploymentChanged)), "{result:?}");
    };
    let here = DeployTarget {
        endpoint: target.clone(),
        user: "u".to_owned(),
    };
    let elsewhere = DeployTarget {
        endpoint: Endpoint {
            host: "localhost".to_owned(),
            port: target.port,
        },
        ..here.clone()
    };
    let resume = |id: Uuid, expected: &DeployTarget| DeployRequest::Resume {
        id,
        expected: expected.clone(),
    };
    let verify = |id: Uuid, expected: &DeployTarget| DeployRequest::Verify {
        id,
        expected: expected.clone(),
    };
    let pending = record(1, WriteStatus::Pending, VerifyStatus::NotRun);
    let done = record(2, WriteStatus::Written, VerifyStatus::Verified);

    edit_host("localhost");
    refused(env.manager.deploy(env.id, key.id, resume(pending.id, &here)).await);
    refused(env.manager.deploy(env.id, key.id, resume(pending.id, &elsewhere)).await);
    refused(env.manager.deploy(env.id, key.id, DeployRequest::New { expected: here.clone() }).await);
    edit_host("127.0.0.1");
    refused(env.manager.deploy(env.id, key.id, DeployRequest::New { expected: elsewhere.clone() }).await);
    refused(env.manager.deploy(env.id, other, resume(pending.id, &here)).await);
    refused(env.manager.deploy(env.id, Uuid::from_u128(99), resume(pending.id, &here)).await);
    refused(env.manager.deploy(env.id, key.id, resume(done.id, &here)).await);
    refused(env.manager.deploy(env.id, key.id, verify(pending.id, &here)).await);
    refused(env.manager.deploy(env.id, key.id, resume(Uuid::from_u128(9), &here)).await);
    assert_eq!((env.server.session_opens(), installed()), (0, None));
    assert_eq!(stored(pending.id), Some((WriteStatus::Pending, VerifyStatus::NotRun)));

    let resumed = env.manager.deploy(env.id, key.id, resume(pending.id, &here)).await.unwrap();
    assert_eq!(
        (resumed.id, resumed.write, resumed.verify),
        (pending.id, WriteStatus::Written, VerifyStatus::Rejected)
    );
    let line = resumed.line.clone().unwrap();
    assert!(tagged(&line, &key_body(&key.public_openssh).unwrap()), "{line}");
    assert_eq!(installed(), Some(format!("{line}\n")));
    let opened = env.server.session_opens();

    let verifying = record(3, WriteStatus::Written, VerifyStatus::Pending);
    refused(env.manager.deploy(env.id, key.id, resume(verifying.id, &here)).await);
    fs::remove_file(&authorized).unwrap();
    let verified = env.manager.deploy(env.id, key.id, verify(verifying.id, &here)).await.unwrap();
    assert_eq!(
        (verified.id, verified.write, verified.verify),
        (verifying.id, WriteStatus::Written, VerifyStatus::Rejected)
    );
    assert_eq!((env.server.session_opens(), installed()), (opened, None));
    fs::write(&authorized, format!("{line}\n")).unwrap();

    let waiting = record(4, WriteStatus::Pending, VerifyStatus::NotRun);
    let fresh = env.manager.deploy(env.id, key.id, DeployRequest::New { expected: here.clone() }).await.unwrap();
    assert!(![pending.id, done.id, verifying.id, waiting.id].contains(&fresh.id));
    assert_eq!(
        (fresh.write, fresh.verify, fresh.line.as_ref()),
        (WriteStatus::AlreadyPresent, VerifyStatus::Rejected, Some(&line))
    );
    assert_eq!(stored(waiting.id), Some((WriteStatus::Pending, VerifyStatus::NotRun)));
    assert_eq!(installed(), Some(format!("{line}\n")));
    assert_eq!(vault.lock().unwrap().deployments_for_connection(env.id).unwrap().len(), 5);
    let resumed = env.manager.deploy_public_key(env.id, key.id).await.unwrap();
    assert_eq!(resumed.id, waiting.id);
}

#[tokio::test(flavor = "multi_thread")]
async fn resume_refuses_a_changed_key() {
    let env = fixture(ServerConfig::default(), false, fast()).await;
    let vault = env.manager.vault.clone();
    let key = vault.lock().unwrap().generate_ed25519("k").unwrap();
    let target = env.manager.route(env.id).await.unwrap().hops[0].endpoint.clone();
    let here = DeployTarget {
        endpoint: target.clone(),
        user: "u".to_owned(),
    };
    let record = |id: u128, write: WriteStatus, verify: VerifyStatus, fingerprint: &str| {
        let d = Deployment {
            id: Uuid::from_u128(id),
            connection: env.id,
            key: key.id,
            fingerprint: fingerprint.to_owned(),
            target: target.clone(),
            user: "u".to_owned(),
            revision: 1,
            write,
            verify,
            updated_at: 0,
            line: Some(line_of(&key, &format!("rokan-{id:08x}"))),
            revoke: None,
        };
        vault.lock().unwrap().record_deployment(&d, None).unwrap();
        d
    };
    let changed = [
        record(1, WriteStatus::Pending, VerifyStatus::NotRun, "SHA256:other"),
        record(3, WriteStatus::Written, VerifyStatus::Pending, "SHA256:other"),
    ];
    for d in &changed {
        let request = match d.write {
            WriteStatus::Pending => DeployRequest::Resume {
                id: d.id,
                expected: here.clone(),
            },
            _ => DeployRequest::Verify {
                id: d.id,
                expected: here.clone(),
            },
        };
        let result = env.manager.deploy(env.id, key.id, request).await;
        assert!(matches!(result, Err(ManagerError::DeploymentChanged)), "{:?}: {result:?}", d.id);
    }
    assert_eq!(env.server.session_opens(), 0);
    assert_eq!(vault.lock().unwrap().deployments_for_connection(env.id).unwrap(), changed);
}

#[tokio::test(flavor = "multi_thread")]
async fn delete_key_waits_out_a_deployment() {
    let remote = tempfile::tempdir().unwrap();
    let (gate, open_gate) = watch::channel(false);
    let config = ServerConfig {
        exec_home: Some(remote.path().to_owned()),
        open_gate: Some(open_gate),
        ..ServerConfig::default()
    };
    let env = fixture(config, false, fast()).await;
    let vault = env.manager.vault.clone();
    vault.lock().unwrap().set_connection_password(env.id, env.server.exec_password()).unwrap();
    let key = vault.lock().unwrap().generate_ed25519("k").unwrap();
    let (manager, id) = (env.manager.clone(), env.id);
    let running = tokio::spawn(async move { manager.deploy_public_key(id, key.id).await });
    let deadline = Instant::now() + WAIT;
    while env.server.session_opens() == 0 {
        assert!(Instant::now() < deadline, "the deployment opened no channel");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let pending = vault.lock().unwrap().deployments_for_connection(id).unwrap();
    assert_eq!(env.manager.deployment_writes(), [pending[0].id]);
    assert!(matches!(env.manager.delete_key(key.id), Err(KeyError::Deploying)));
    assert_eq!(vault.lock().unwrap().list_keys().unwrap().len(), 1);
    gate.send(true).unwrap();
    let deployed = timeout(WAIT, running).await.unwrap().unwrap().unwrap();
    assert_eq!(deployed.write, WriteStatus::Written);
    assert!(env.manager.deployment_writes().is_empty());
    env.manager.delete_key(key.id).unwrap();
    assert!(vault.lock().unwrap().list_keys().unwrap().is_empty());
    assert!(matches!(env.manager.delete_key(key.id), Err(KeyError::NotFound)));
}

#[tokio::test(flavor = "multi_thread")]
async fn exec_needs_the_run_password() {
    let remote = tempfile::tempdir().unwrap();
    let user_key = rokan_ssh_testkit::ed25519_key(0x11);
    let config = ServerConfig {
        exec_home: Some(remote.path().to_owned()),
        authorized_keys: vec![user_key.public_key().clone()],
        ..ServerConfig::default()
    };
    let env = fixture(config, false, fast()).await;
    let vault = env.manager.vault.clone();
    let run = |command: &'static str, stdin: Option<Vec<u8>>| {
        let manager = env.manager.clone();
        let id = env.id;
        async move {
            let pinned = manager.route(id).await.unwrap().key;
            manager.run(id, &pinned, Uuid::nil(), command, stdin.map(Into::into), None).await
        }
    };
    let done = |ran: Result<Ran, ManagerError>| match ran {
        Ok(Ran::Done { stdout, exit }) => (stdout, exit),
        Ok(Ran::Rejected) => panic!("exec rejected"),
        Err(error) => panic!("{error:?}"),
    };

    let static_password = run("echo hi", None).await;
    assert!(
        matches!(&static_password, Err(ManagerError::Login(login)) if matches!(login.cause, ConnectError::Auth { .. })),
        "{:?}",
        static_password.err()
    );
    vault.lock().unwrap().set_connection_password(env.id, env.server.exec_password()).unwrap();
    assert_eq!(done(run("echo hi", None).await), ("hi\n".to_owned(), Some(0)));
    let input = vec![b'x'; 512 * 1024];
    let (echoed, exit) = done(run("cat", Some(input.clone())).await);
    assert_eq!((echoed.len(), exit), (input.len(), Some(0)));

    let key = vault
        .lock()
        .unwrap()
        .import_private_key("user", &user_key.to_openssh(ssh_key::LineEnding::LF).unwrap(), None)
        .unwrap();
    {
        let vault = vault.lock().unwrap();
        let mut draft = draft_of(&vault.get_connection(env.id).unwrap().unwrap());
        draft.auth = vec![crate::connections::AuthRef::Key(key.id)];
        vault.update_connection(env.id, draft).unwrap();
    }
    assert!(matches!(run("echo hi", None).await, Ok(Ran::Rejected)));
    assert!(std::fs::read_dir(remote.path()).unwrap().next().is_none());
}

const TAG: &str = "rokan-0123abcd";

fn line_of(key: &KeyInfo, comment: &str) -> String {
    format!("{} {comment}", key_body(&key.public_openssh).unwrap())
}

fn comment_of(line: &str) -> String {
    format!("{:<1$}", "#", line.len())
}

fn set_auth(env: &Fixture, connection: Uuid, auth: Vec<AuthRef>) {
    let vault = env.manager.vault.lock().unwrap();
    let mut draft = draft_of(&vault.get_connection(connection).unwrap().unwrap());
    draft.auth = auth;
    vault.update_connection(connection, draft).unwrap();
}

fn connection_like(env: &Fixture, name: &str, port: u16, user: &str, auth: Vec<AuthRef>) -> Uuid {
    let vault = env.manager.vault.lock().unwrap();
    let mut draft = draft_of(&vault.get_connection(env.id).unwrap().unwrap());
    (draft.name, draft.port, draft.user, draft.auth) = (name.to_owned(), port, user.to_owned(), auth);
    let id = vault.create_connection(draft).unwrap().id;
    vault.set_connection_password(id, Some("secret")).unwrap();
    id
}

async fn deployed(env: &Fixture, key: &KeyInfo, n: u128, write: WriteStatus, line: Option<String>, revoke: Option<RevokeStatus>) -> Deployment {
    let route = env.manager.route(env.id).await.unwrap();
    let d = Deployment {
        id: Uuid::from_u128(n),
        connection: env.id,
        key: key.id,
        fingerprint: key.fingerprint.clone(),
        target: route.hops[route.hops.len() - 1].endpoint.clone(),
        user: "u".to_owned(),
        revision: route.key[route.key.len() - 1].1,
        write,
        verify: VerifyStatus::Verified,
        updated_at: 0,
        line,
        revoke,
    };
    env.manager.vault.lock().unwrap().record_deployment(&d, None).unwrap();
    d
}

async fn written(env: &Fixture, key: &KeyInfo) -> Deployment {
    deployed(env, key, 1, WriteStatus::Written, Some(line_of(key, TAG)), None).await
}

fn stored(env: &Fixture, id: Uuid) -> Deployment {
    env.manager.vault.lock().unwrap().deployment(id).unwrap().unwrap()
}

async fn revoke(env: &Fixture, record: &Deployment, guard: Guard) -> Result<Deployment, ManagerError> {
    timeout(WAIT, env.manager.revoke(env.id, record.id, record.clone(), guard)).await.unwrap()
}

fn revoked(found: Found, manual: bool, server: ServerCheck) -> Option<RevokeStatus> {
    Some(RevokeStatus::Revoked { found, manual, server })
}

fn import(env: &Fixture, private: &PrivateKey) -> KeyInfo {
    let openssh = private.to_openssh(ssh_key::LineEnding::LF).unwrap();
    env.manager.vault.lock().unwrap().import_private_key("k", &openssh, None).unwrap()
}

fn answered(answers: ExecAnswers, config: ServerConfig) -> ServerConfig {
    ServerConfig {
        exec_answers: Some(answers),
        ..config
    }
}

async fn authorized() -> (Fixture, ExecAnswers, KeyInfo) {
    let answers = ExecAnswers::new();
    let user_key = rokan_ssh_testkit::ed25519_key(0x11);
    let config = ServerConfig {
        authorized_keys: vec![user_key.public_key().clone()],
        ..ServerConfig::default()
    };
    let env = fixture(answered(answers.clone(), config), false, fast()).await;
    let key = import(&env, &user_key);
    (env, answers, key)
}

async fn real_home() -> (Fixture, KeyInfo, tempfile::TempDir) {
    let remote = tempfile::tempdir().unwrap();
    let config = ServerConfig {
        exec_home: Some(remote.path().to_owned()),
        ..ServerConfig::default()
    };
    let env = fixture(config, false, fast()).await;
    let key = {
        let vault = env.manager.vault.lock().unwrap();
        vault.set_connection_password(env.id, env.server.exec_password()).unwrap();
        vault.generate_ed25519("k").unwrap()
    };
    set_auth(&env, env.id, vec![AuthRef::Key(key.id), AuthRef::Password]);
    fs::create_dir(remote.path().join(".ssh")).unwrap();
    (env, key, remote)
}

#[tokio::test(flavor = "multi_thread")]
async fn revoke_marks_revoked_and_keeps_write_and_verify() {
    let (env, key, remote) = real_home().await;
    let authorized = remote.path().join(".ssh/authorized_keys");
    let (line, other) = (line_of(&key, TAG), format!("{} c", type_body(&super::tests::key(2))));
    let restricted = format!("from=\"x\" {} c", key_body(&key.public_openssh).unwrap());
    fs::write(&authorized, format!("{other}\n{restricted}\n{line}\n")).unwrap();
    let record = deployed(&env, &key, 1, WriteStatus::Written, Some(line.clone()), None).await;
    let sibling = deployed(&env, &key, 2, WriteStatus::AlreadyPresent, Some(line.clone()), None).await;
    let unrelated = deployed(&env, &key, 3, WriteStatus::Written, Some(line_of(&key, "rokan-89abcdef")), None).await;
    assert_eq!(env.manager.vault.lock().unwrap().revocable(record.id).unwrap(), Revocable::Line(line.clone()));
    assert_eq!(env.manager.vault.lock().unwrap().revocable(sibling.id).unwrap(), Revocable::No);

    let done = revoke(&env, &record, Guard::Probe).await.unwrap();
    assert_eq!(done.revoke, revoked(Found::Line, false, ServerCheck::Refused));
    assert_eq!(
        (done.write, done.verify, done.line.as_ref()),
        (WriteStatus::Written, VerifyStatus::Verified, Some(&line))
    );
    assert_eq!(stored(&env, record.id), done);
    assert_eq!(stored(&env, sibling.id).revoke, done.revoke);
    assert_eq!(stored(&env, unrelated.id), unrelated);
    assert_eq!(
        fs::read_to_string(&authorized).unwrap(),
        format!("{other}\n{restricted}\n{}\n", comment_of(&line))
    );
    assert_eq!(env.manager.vault.lock().unwrap().revocable(record.id).unwrap(), Revocable::No);
    assert!(matches!(revoke(&env, &done, Guard::Probe).await, Err(ManagerError::DeploymentChanged)));
    assert!(env.manager.deploys.lock().unwrap().values().all(|turn| turn.strong_count() == 0));
}

#[tokio::test(flavor = "multi_thread")]
async fn still_accepted_note() {
    let (env, answers, key) = authorized().await;
    set_auth(&env, env.id, vec![AuthRef::Key(key.id), AuthRef::Password]);
    let line = line_of(&key, TAG);
    let record = deployed(&env, &key, 1, WriteStatus::Written, Some(line.clone()), None).await;
    answers.push("ROKAN-REVOKE removed\n");
    let done = revoke(&env, &record, Guard::Probe).await.unwrap();
    assert_eq!(done.revoke, revoked(Found::Line, false, ServerCheck::StillAccepted));
    let requests = answers.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].0, COMMAND.as_bytes());
    let script = String::from_utf8(requests[0].1.clone()).unwrap();
    assert_eq!(script, REVOKE.replacen(PLACEHOLDER, &line, 1));

    set_auth(&env, env.id, vec![AuthRef::Password]);
    env.manager.delete_key(key.id).unwrap();
    let orphan = deployed(&env, &key, 2, WriteStatus::Written, Some(line_of(&key, "rokan-89abcdef")), None).await;
    answers.push("ROKAN-REVOKE none\n");
    let done = revoke(&env, &orphan, Guard::Probe).await.unwrap();
    assert_eq!(done.revoke, revoked(Found::NoLine, false, ServerCheck::Unchecked));
    assert_eq!(answers.requests().len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn revocation_requires_an_alternative_and_no_other_key_users() {
    let answers = ExecAnswers::new();
    let env = fixture(answered(answers.clone(), ServerConfig::default()), false, fast()).await;
    let user_key = rokan_ssh_testkit::ed25519_key(0x11);
    let (key, copy) = (import(&env, &user_key), import(&env, &user_key));
    let record = written(&env, &key).await;
    for auth in [vec![AuthRef::Key(key.id)], vec![AuthRef::Key(copy.id), AuthRef::Key(key.id)]] {
        set_auth(&env, env.id, auth);
        let refused = revoke(&env, &record, Guard::Probe).await;
        assert!(matches!(refused, Err(ManagerError::NoAlternative)), "{refused:?}");
    }
    assert!(matches!(
        env.manager.probe_alternative(env.id, key.id, Mode::Interactive).await,
        Err(ManagerError::NoAlternative)
    ));
    assert_eq!((env.server.accepted_connections(), answers.requests().len()), (0, 0));
    assert_eq!(stored(&env, record.id), record);
    set_auth(&env, env.id, vec![AuthRef::Key(key.id), AuthRef::Password]);

    let by_id = connection_like(&env, "same id", 1, "u", vec![AuthRef::Password, AuthRef::Key(key.id)]);
    let by_copy = connection_like(&env, "same key", 2, "u", vec![AuthRef::Key(copy.id)]);
    connection_like(&env, "other user", 3, "v", vec![AuthRef::Key(key.id)]);
    connection_like(&env, "other key", 4, "u", vec![AuthRef::Password]);
    let refused = revoke(&env, &record, Guard::Probe).await;
    match refused {
        Err(ManagerError::InUseElsewhere(by)) => assert_eq!(by, [by_id, by_copy]),
        other => panic!("{other:?}"),
    }
    assert_eq!((env.server.accepted_connections(), answers.requests().len()), (0, 0));
    assert_eq!(stored(&env, record.id), record);
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn revoke_refuses_when_agent_offers_the_same_key() {
    let answers = ExecAnswers::new();
    let (same, other) = (rokan_ssh_testkit::ed25519_key(0x11), rokan_ssh_testkit::ed25519_key(0x12));
    let config = ServerConfig {
        authorized_keys: vec![same.public_key().clone(), other.public_key().clone()],
        methods: vec![vec![MethodKind::PublicKey]],
        ..ServerConfig::default()
    };
    let env = fixture(answered(answers.clone(), config), false, fast()).await;
    let key = import(&env, &same);
    let record = written(&env, &key).await;
    let dir = tempfile::tempdir().unwrap();

    let socket = dir.path().join("same.sock");
    let _agent = rokan_ssh_testkit::TestAgent::start(&socket, std::slice::from_ref(&same)).await;
    set_auth(&env, env.id, vec![AuthRef::Key(key.id), AuthRef::AgentPath(socket)]);
    let refused = revoke(&env, &record, Guard::Probe).await;
    assert!(matches!(refused, Err(ManagerError::AlternativeRejected)), "{refused:?}");
    assert_eq!(env.server.methods_tried(), ["none"]);
    assert_eq!((answers.requests().len(), stored(&env, record.id)), (0, record.clone()));

    let socket = dir.path().join("both.sock");
    let _agent = rokan_ssh_testkit::TestAgent::start(&socket, &[same.clone(), other]).await;
    set_auth(&env, env.id, vec![AuthRef::Key(key.id), AuthRef::AgentPath(socket)]);
    answers.push("ROKAN-REVOKE removed\n");
    let done = revoke(&env, &record, Guard::Probe).await.unwrap();
    assert_eq!(done.revoke, revoked(Found::Line, false, ServerCheck::StillAccepted));
    assert_eq!(answers.requests().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn revoke_refuses_when_only_publickey_plus_kbd_works() {
    let answers = ExecAnswers::new();
    let user_key = rokan_ssh_testkit::ed25519_key(0x11);
    let config = ServerConfig {
        authorized_keys: vec![user_key.public_key().clone()],
        methods: vec![vec![MethodKind::PublicKey, MethodKind::KeyboardInteractive]],
        ..ServerConfig::default()
    };
    let env = fixture(answered(answers.clone(), config), false, fast()).await;
    let key = import(&env, &user_key);
    set_auth(&env, env.id, vec![AuthRef::Key(key.id), AuthRef::KeyboardInteractive]);
    let record = written(&env, &key).await;
    let refused = revoke(&env, &record, Guard::Probe).await;
    assert!(matches!(refused, Err(ManagerError::AlternativeRejected)), "{refused:?}");
    assert!(matches!(revoke(&env, &record, Guard::Manual).await, Err(ManagerError::DeploymentChanged)));
    assert_eq!((answers.requests().len(), stored(&env, record.id)), (0, record));
}

#[tokio::test(flavor = "multi_thread")]
async fn revoke_refuses_a_key_user_saved_during_the_probe() {
    let (env, key, remote) = real_home().await;
    let authorized = remote.path().join(".ssh/authorized_keys");
    let line = line_of(&key, TAG);
    fs::write(&authorized, format!("{line}\n")).unwrap();
    let record = deployed(&env, &key, 1, WriteStatus::Written, Some(line.clone()), None).await;
    let (manager, id, key_id) = (Arc::downgrade(&env.manager), env.id, key.id);
    let (saved, late) = std::sync::mpsc::channel();
    *env.manager.before_commit.lock().unwrap() = Some(Box::new(move || {
        let manager = manager.upgrade().unwrap();
        let vault = manager.vault.lock().unwrap();
        let mut draft = draft_of(&vault.get_connection(id).unwrap().unwrap());
        (draft.name, draft.auth) = ("late".to_owned(), vec![AuthRef::Key(key_id)]);
        saved.send(vault.create_connection(draft).unwrap().id).unwrap();
    }));
    let refused = revoke(&env, &record, Guard::Probe).await;
    let late = late.try_recv().unwrap();
    match refused {
        Err(ManagerError::InUseElsewhere(by)) => assert_eq!(by, [late]),
        other => panic!("{other:?}"),
    }
    assert_eq!(stored(&env, record.id), record);
    assert_eq!(fs::read_to_string(&authorized).unwrap(), format!("{line}\n"));
}

#[tokio::test(flavor = "multi_thread")]
async fn revoke_refuses_when_the_key_authenticates_a_jump() {
    let (env, answers, key) = authorized().await;
    let port = env.manager.route(env.id).await.unwrap().hops[0].endpoint.port;
    let jump = connection_like(&env, "jump", port, "j", vec![AuthRef::Key(key.id)]);
    {
        let vault = env.manager.vault.lock().unwrap();
        let mut draft = draft_of(&vault.get_connection(env.id).unwrap().unwrap());
        (draft.auth, draft.jump) = (vec![AuthRef::Key(key.id), AuthRef::Password], vec![jump]);
        vault.update_connection(env.id, draft).unwrap();
    }
    let record = written(&env, &key).await;
    let refused = revoke(&env, &record, Guard::Probe).await;
    assert!(matches!(refused, Err(ManagerError::NoAlternative)), "{refused:?}");
    assert_eq!((env.server.accepted_connections(), answers.requests().len()), (0, 0));

    set_auth(&env, jump, vec![AuthRef::Key(key.id), AuthRef::Password]);
    let record = Deployment {
        revision: env.manager.route(env.id).await.unwrap().key[1].1,
        ..record
    };
    answers.push("ROKAN-REVOKE removed\n");
    let done = revoke(&env, &record, Guard::Probe).await.unwrap();
    assert_eq!(done.revoke, revoked(Found::Line, false, ServerCheck::StillAccepted));
}

#[tokio::test(flavor = "multi_thread")]
async fn manual_guard_only_after_interaction_unavailable() {
    let (env, answers, key) = authorized().await;
    set_auth(&env, env.id, vec![AuthRef::Key(key.id), AuthRef::KeyboardInteractive]);
    let record = written(&env, &key).await;
    assert!(matches!(revoke(&env, &record, Guard::Manual).await, Err(ManagerError::DeploymentChanged)));
    let asked = revoke(&env, &record, Guard::Probe).await;
    assert!(matches!(asked, Err(ManagerError::AlternativeNeedsConfirmation)), "{asked:?}");
    {
        let vault = env.manager.vault.lock().unwrap();
        let mut draft = draft_of(&vault.get_connection(env.id).unwrap().unwrap());
        draft.options.keepalive += 1;
        vault.update_connection(env.id, draft).unwrap();
    }
    assert!(matches!(revoke(&env, &record, Guard::Manual).await, Err(ManagerError::DeploymentChanged)));
    let asked = revoke(&env, &record, Guard::Probe).await;
    assert!(matches!(asked, Err(ManagerError::AlternativeNeedsConfirmation)), "{asked:?}");
    assert_eq!((answers.requests().len(), stored(&env, record.id)), (0, record.clone()));

    answers.push("ROKAN-REVOKE removed\n");
    let done = revoke(&env, &record, Guard::Manual).await.unwrap();
    assert_eq!(done.revoke, revoked(Found::Line, true, ServerCheck::StillAccepted));
    assert_eq!(answers.requests().len(), 1);
    let again = Deployment {
        revoke: None,
        ..deployed(&env, &key, 2, WriteStatus::Written, Some(line_of(&key, "rokan-89abcdef")), None).await
    };
    assert!(matches!(revoke(&env, &again, Guard::Manual).await, Err(ManagerError::DeploymentChanged)));
}

#[tokio::test(flavor = "multi_thread")]
async fn revoke_resumes_from_sent() {
    let (env, key, remote) = real_home().await;
    let authorized = remote.path().join(".ssh/authorized_keys");
    let (sent, failed) = (line_of(&key, TAG), line_of(&key, "rokan-89abcdef"));
    fs::write(&authorized, format!("{}\n{failed}\n", comment_of(&sent))).unwrap();
    let record = deployed(&env, &key, 1, WriteStatus::Written, Some(sent.clone()), Some(RevokeStatus::Sent)).await;
    let done = revoke(&env, &record, Guard::Probe).await.unwrap();
    assert_eq!(done.revoke, revoked(Found::NoLine, false, ServerCheck::Refused));

    let retried = deployed(
        &env,
        &key,
        2,
        WriteStatus::Written,
        Some(failed.clone()),
        Some(RevokeStatus::Kept(KeptReason::Failed)),
    )
    .await;
    let done = revoke(&env, &retried, Guard::Probe).await.unwrap();
    assert_eq!(done.revoke, revoked(Found::Line, false, ServerCheck::Refused));
    let expected = format!("{}\n{}\n", comment_of(&sent), comment_of(&failed));
    assert_eq!(fs::read_to_string(&authorized).unwrap(), expected);

    for (n, kept) in [(3, KeptReason::Ambiguous), (4, KeptReason::Changed), (5, KeptReason::Denied)] {
        let record = deployed(&env, &key, n, WriteStatus::Written, Some(sent.clone()), Some(RevokeStatus::Kept(kept))).await;
        assert!(matches!(revoke(&env, &record, Guard::Probe).await, Err(ManagerError::DeploymentChanged)));
    }
    fs::remove_file(&authorized).unwrap();
    let gone = deployed(&env, &key, 6, WriteStatus::Written, Some(sent), Some(RevokeStatus::Sent)).await;
    let done = revoke(&env, &gone, Guard::Probe).await.unwrap();
    assert_eq!(done.revoke, revoked(Found::NoFile, false, ServerCheck::Refused));
    assert!(!authorized.exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn revoke_keeps_sent_on_lock_and_disconnect() {
    let answers = ExecAnswers::new();
    let env = fixture(answered(answers.clone(), ServerConfig::default()), true, fast()).await;
    let key = env.manager.vault.lock().unwrap().generate_ed25519("k").unwrap();
    set_auth(&env, env.id, vec![AuthRef::Key(key.id), AuthRef::Password]);
    let record = written(&env, &key).await;
    let sent = || Some(RevokeStatus::Sent);

    let spawn = |record: &Deployment| {
        let (manager, record) = (env.manager.clone(), record.clone());
        tokio::spawn(async move { manager.revoke(record.connection, record.id, record, Guard::Probe).await })
    };
    let script = REVOKE.replacen(PLACEHOLDER, record.line.as_deref().unwrap(), 1);
    let sent_scripts = |count: usize| {
        let (answers, script) = (answers.clone(), script.clone());
        async move {
            let deadline = Instant::now() + WAIT;
            while answers.requests().get(count - 1).is_none_or(|(_, stdin)| *stdin != script.as_bytes()) {
                assert!(Instant::now() < deadline, "the revocation sent no script");
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        }
    };

    let release = answers.hold("ROKAN-REVOKE removed\n");
    let running = spawn(&record);
    sent_scripts(1).await;
    env.manager.set_locked(true);
    release();
    assert!(matches!(timeout(WAIT, running).await.unwrap().unwrap(), Err(ManagerError::Locked)));
    let left = stored(&env, record.id);
    assert_eq!(left.revoke, sent());
    assert!(matches!(revoke(&env, &left, Guard::Probe).await, Err(ManagerError::Locked)));
    env.manager.set_locked(false);

    let release = answers.hold("ROKAN-REVOKE removed\n");
    let running = spawn(&left);
    sent_scripts(2).await;
    env.relay.as_ref().unwrap().cut();
    assert!(timeout(WAIT, running).await.unwrap().unwrap().is_err());
    release();
    let resent = stored(&env, record.id);
    assert_eq!(
        Deployment {
            updated_at: left.updated_at,
            ..resent.clone()
        },
        left
    );

    env.relay.as_ref().unwrap().restore();
    answers.push("ROKAN-REVOKE none\n");
    let done = revoke(&env, &resent, Guard::Probe).await.unwrap();
    assert_eq!(done.revoke, revoked(Found::NoLine, false, ServerCheck::Refused));
}

#[tokio::test(flavor = "multi_thread")]
async fn missing_or_untagged_lines_require_manual_removal() {
    let (env, key, remote) = real_home().await;
    let authorized = remote.path().join(".ssh/authorized_keys");
    let line = line_of(&key, "rokan");
    fs::write(&authorized, &line).unwrap();
    for (id, stored) in [(1, None), (2, Some(line.clone())), (3, Some(format!("{line}'; touch x; '")))] {
        let record = deployed(&env, &key, id, WriteStatus::Written, stored, None).await;
        assert_eq!(env.manager.vault.lock().unwrap().revocable(record.id).unwrap(), Revocable::Manual);
        assert!(matches!(revoke(&env, &record, Guard::Probe).await, Err(ManagerError::DeploymentChanged)));
    }
    assert_eq!(fs::read_to_string(&authorized).unwrap(), line);
}

#[tokio::test(flavor = "multi_thread")]
async fn revoked_records_are_not_selected() {
    let (env, key, remote) = real_home().await;
    let route = env.manager.route(env.id).await.unwrap();
    let here = DeployTarget {
        endpoint: route.hops[0].endpoint.clone(),
        user: "u".to_owned(),
    };
    let pending = Deployment {
        write: WriteStatus::Pending,
        verify: VerifyStatus::NotRun,
        ..deployed(&env, &key, 1, WriteStatus::Pending, Some(line_of(&key, TAG)), Some(RevokeStatus::Sent)).await
    };
    env.manager
        .vault
        .lock()
        .unwrap()
        .record_deployment(&pending, Some((WriteStatus::Pending, VerifyStatus::Verified)))
        .unwrap_err();
    let verifying = deployed(
        &env,
        &key,
        2,
        WriteStatus::Written,
        Some(line_of(&key, TAG)),
        revoked(Found::Line, false, ServerCheck::Refused),
    )
    .await;
    let verifying = Deployment {
        verify: VerifyStatus::Pending,
        ..verifying
    };
    {
        let vault = env.manager.vault.lock().unwrap();
        vault
            .store
            .conn
            .execute("UPDATE key_deployments SET verify = '\"Pending\"' WHERE id = ?1", [verifying.id.to_string()])
            .unwrap();
        vault
            .store
            .conn
            .execute(
                "UPDATE key_deployments SET write = '\"Pending\"', verify = '\"NotRun\"' WHERE id = ?1",
                [pending.id.to_string()],
            )
            .unwrap();
    }
    assert_eq!((stored(&env, pending.id), stored(&env, verifying.id)), (pending.clone(), verifying.clone()));
    let refused = |result: Result<Deployment, ManagerError>| assert!(matches!(result, Err(ManagerError::DeploymentChanged)), "{result:?}");
    refused(
        env.manager
            .deploy(
                env.id,
                key.id,
                DeployRequest::Resume {
                    id: pending.id,
                    expected: here.clone(),
                },
            )
            .await,
    );
    refused(
        env.manager
            .deploy(
                env.id,
                key.id,
                DeployRequest::Verify {
                    id: verifying.id,
                    expected: here.clone(),
                },
            )
            .await,
    );
    refused(timeout(WAIT, env.manager.recheck(env.id, verifying.id, verifying.clone())).await.unwrap());
    assert_eq!(env.server.session_opens(), 0);

    let fresh = env.manager.deploy_public_key(env.id, key.id).await.unwrap();
    assert!(![pending.id, verifying.id].contains(&fresh.id));
    assert_eq!((fresh.write, fresh.revoke), (WriteStatus::Written, None));
    assert!(tagged(fresh.line.as_deref().unwrap(), &key_body(&key.public_openssh).unwrap()));
    assert_ne!(fresh.line, pending.line);
    let installed = fs::read_to_string(remote.path().join(".ssh/authorized_keys")).unwrap();
    assert_eq!(installed, format!("{}\n", fresh.line.unwrap()));
    assert_eq!((stored(&env, pending.id), stored(&env, verifying.id)), (pending, verifying));
}

async fn here(env: &Fixture, connection: Uuid) -> DeployTarget {
    let route = env.manager.route(connection).await.unwrap();
    DeployTarget {
        endpoint: route.hops[route.hops.len() - 1].endpoint.clone(),
        user: env.manager.vault.lock().unwrap().get_connection(connection).unwrap().unwrap().user,
    }
}

type When = Arc<dyn Fn(&ConnectionManager) -> bool + Send + Sync>;

fn arm_when(manager: &Arc<ConnectionManager>, when: When, then: Box<dyn FnOnce(&ConnectionManager) + Send>) {
    let weak = Arc::downgrade(manager);
    *manager.before_commit.lock().unwrap() = Some(Box::new(move || {
        let manager = weak.upgrade().unwrap();
        if when(&manager) { then(&manager) } else { arm_when(&manager, when, then) }
    }));
}

fn at_first(manager: &Arc<ConnectionManager>, then: Box<dyn FnOnce(&ConnectionManager) + Send>) {
    arm_when(manager, Arc::new(|_: &ConnectionManager| true), then);
}

fn relock(manager: &ConnectionManager) {
    manager.set_locked(true);
    manager.set_locked(false);
}

#[tokio::test(flavor = "multi_thread")]
async fn deploys_recheck_lock_before_each_command() {
    let answers = ExecAnswers::new();
    let env = fixture(answered(answers.clone(), ServerConfig::default()), false, fast()).await;
    let key = env.manager.vault.lock().unwrap().generate_ed25519("web").unwrap();
    let target = here(&env, env.id).await;
    let request = DeployRequest::New { expected: target };
    at_first(&env.manager, Box::new(relock));
    let locked = timeout(WAIT, env.manager.deploy(env.id, key.id, request)).await.unwrap();
    assert!(matches!(locked, Err(ManagerError::Locked)), "{locked:?}");
    assert!(answers.requests().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn deploy_commits_recheck_the_lock() {
    let (env, key, remote) = real_home().await;
    let target = here(&env, env.id).await;
    let file = remote.path().join(".ssh/authorized_keys");
    let written = file.clone();
    arm_when(&env.manager, Arc::new(move |_: &ConnectionManager| written.exists()), Box::new(relock));
    let request = DeployRequest::New { expected: target };
    let locked = timeout(WAIT, env.manager.deploy(env.id, key.id, request)).await.unwrap();
    assert!(matches!(locked, Err(ManagerError::Locked)), "{locked:?}");
    let left = env.manager.vault.lock().unwrap().deployments_for_key(key.id).unwrap();
    assert_eq!(left.iter().map(|d| d.write).collect::<Vec<_>>(), [WriteStatus::Pending]);
    assert_eq!(fs::read_to_string(&file).unwrap(), format!("{}\n", left[0].line.clone().unwrap()));
}
