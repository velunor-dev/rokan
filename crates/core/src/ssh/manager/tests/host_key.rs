//! A new Windows computer names the fingerprint of its host key before the first connection.

use rokan_ssh_testkit::rsa_key;
use ssh_key::public::KeyData;

use super::*;

fn print_of(key: &PublicKey) -> String {
    super::super::fingerprint(key)
}

impl Env {
    fn expect(&self, fingerprint: &str) {
        self.edit(|draft| draft.options.host_key = Some(fingerprint.to_owned()));
    }

    fn expected(&self) -> Option<String> {
        self.vault().get_connection(self.id).unwrap().unwrap().options.host_key
    }
}

async fn expecting(config: ServerConfig, fingerprint: &str) -> Env {
    let env = env_on(config, Prompts::default()).await;
    env.store_password(Some("secret"));
    env.expect(fingerprint);
    env
}

fn assert_unexpected<T>(env: &Env, result: Result<T, ManagerError>, connection: Uuid) {
    match result {
        Err(ManagerError::HostKeyUnexpected { connection: id, endpoint }) => assert_eq!((id, endpoint), (connection, env.endpoint())),
        Err(other) => panic!("expected HostKeyUnexpected, got {other:?}"),
        Ok(_) => panic!("expected HostKeyUnexpected, got a connection"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_expected_key_is_trusted_without_a_prompt() {
    for mode in [Mode::Interactive, Mode::NonInteractive, Mode::Unattended] {
        let env = expecting(ServerConfig::default(), &print_of(&server_key())).await;
        assert_echoes(&mut env.open(mode).await.unwrap()).await;
        assert_eq!(env.trusted(), [server_key().key_data().clone()]);
        assert_eq!((env.prompts.calls(), env.expected()), (0, None));
        assert_echoes(&mut env.open(mode).await.unwrap()).await;
        assert_eq!(env.server.accepted_connections(), 1);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unexpected_key_is_refused_before_login() {
    let fingerprint = print_of(&other_key());
    let env = expecting(ServerConfig::default(), &fingerprint).await;
    for mode in [Mode::Interactive, Mode::NonInteractive] {
        assert_unexpected(&env, env.open(mode).await, env.id);
    }
    assert!(env.server.attempts().is_empty() && env.trusted().is_empty());
    assert_eq!((env.prompts.calls(), env.expected()), (0, Some(fingerprint)));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_expected_key_overrules_a_trusted_one() {
    let env = expecting(ServerConfig::default(), &print_of(&server_key())).await;
    assert!(env.vault().trust_host_key_if_unknown(&env.endpoint(), &other_key()).unwrap());
    env.open(Mode::NonInteractive).await.unwrap();
    assert_eq!(env.trusted(), [server_key().key_data().clone()]);

    let env = expecting(ServerConfig::default(), &print_of(&other_key())).await;
    env.trust();
    assert_unexpected(&env, env.open(Mode::Interactive).await, env.id);
    assert_eq!(env.trusted(), [server_key().key_data().clone()]);
    assert!(env.server.attempts().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_expected_key_ignores_known_algorithms() {
    let config = ServerConfig {
        second_host_key: Some(rsa_key()),
        ..ServerConfig::default()
    };
    let env = expecting(config, &print_of(&server_key())).await;
    let known = rsa_key().public_key().clone();
    assert!(env.vault().trust_host_key_if_unknown(&env.endpoint(), &known).unwrap());
    env.open(Mode::NonInteractive).await.unwrap();
    assert_eq!(env.trusted(), [server_key().key_data().clone()]);

    env.vault().replace_host_key(&env.endpoint(), &known).unwrap();
    env.open(Mode::NonInteractive).await.unwrap();
    assert!(matches!(
        env.manager.state.lock().unwrap().pool.values().next().unwrap().accepted[0].key.key_data(),
        KeyData::Rsa(_)
    ));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_revoked_key_stays_refused() {
    let env = expecting(ServerConfig::default(), &print_of(&server_key())).await;
    env.write_known_hosts(&format!("{}\n", env.known_hosts_line("@revoked ", &server_key())));
    assert_eq!(host_key_state(env.open(Mode::Interactive).await).0, TrustState::Revoked);
    assert!(env.server.attempts().is_empty() && env.trusted().is_empty() && env.expected().is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_jump_host_never_takes_the_expectation() {
    let env = password_env().await;
    let jump = env.jump_to(&env.server);
    let mut draft = draft_of(&env.vault().get_connection(jump).unwrap().unwrap());
    draft.options.host_key = Some(print_of(&other_key()));
    env.vault().update_connection(jump, draft).unwrap();
    env.edit(|draft| draft.jump = vec![jump]);
    env.trust();
    env.open(Mode::NonInteractive).await.unwrap();

    env.expect(&print_of(&other_key()));
    env.edit(|draft| draft.options.keepalive += 1);
    assert_unexpected(&env, env.open(Mode::NonInteractive).await, env.id);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_trial_leaves_no_trace() {
    let env = expecting(ServerConfig::default(), &print_of(&server_key())).await;
    let old = other_key().key_data().clone();
    assert!(env.vault().trust_host_key_if_unknown(&env.endpoint(), &other_key()).unwrap());
    let (saved, draft) = env.saved();
    let kept = |env: &Env| assert_eq!((env.trusted(), env.expected()), (vec![old.clone()], Some(print_of(&server_key()))));

    env.trial(saved, draft.clone(), set("wrong"), SecretChange::Keep).await.unwrap_err();
    assert!(env.server.methods_tried().contains(&"password"));
    kept(&env);
    env.trial(saved, draft.clone(), SecretChange::Keep, SecretChange::Keep).await.unwrap();
    kept(&env);

    env.open(Mode::NonInteractive).await.unwrap();
    assert_eq!((env.trusted(), env.expected()), (vec![server_key().key_data().clone()], None));

    let mut draft = draft;
    draft.options.host_key = Some(print_of(&other_key()));
    assert_unexpected(&env, env.trial(None, draft, set("secret"), SecretChange::Keep).await, PROMPT);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_trial_refuses_a_revoked_key() {
    let env = expecting(ServerConfig::default(), &print_of(&server_key())).await;
    env.write_known_hosts(&format!("{}\n", env.known_hosts_line("@revoked ", &server_key())));
    let (saved, draft) = env.saved();
    let trial = env.trial(saved, draft, SecretChange::Keep, SecretChange::Keep).await;
    assert_eq!(host_key_state(trial).0, TrustState::Revoked);
    assert!(env.server.attempts().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn later_changes_use_the_normal_review() {
    let env = expecting(ServerConfig::default(), &print_of(&server_key())).await;
    env.open(Mode::NonInteractive).await.unwrap();
    env.vault().replace_host_key(&env.endpoint(), &other_key()).unwrap();
    let state = host_key_state(env.open(Mode::Interactive).await).0;
    assert!(matches!(state, TrustState::Mismatch { .. }), "{state:?}");
}
