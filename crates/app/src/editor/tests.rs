//! Mock connection editor tests. Park running trials on a password prompt. Before asserting
//! that nothing happened, observe cancellation through the mock's dropped call or wait for
//! the expected call and settle tracked work.

use super::form::draft_of;
use super::ops::{fingerprint_of, passed_texts};
use super::*;
use crate::app::App;
use crate::backend::mock::{MockBackend, MockScenario, PromptStep, method};
use crate::backend::{Backend, BackendError};
use crate::deployments::deployment_view;
use crate::prompts::PromptView;
use crate::testing::{Recorder, make, settle};
use rokan_core::connections::{
    AuthRef, ConnectionError, ConnectionField, ConnectionOptions, ConnectionProfile, ProxyConfig, SecretChange, VerifyStatus, WriteStatus,
};
use rokan_core::import::Incomplete;
use rokan_core::keys::KeyInfo;
use rokan_core::ssh::{Endpoint, ManagerError, ProxyKind, TrialReport};
use ssh_key::HashAlg;
use ssh_key::public::{Ed25519PublicKey, KeyData};
use std::future::Future;
use std::time::Duration;

fn draft(name: &str) -> ConnectionDraft {
    crate::testing::draft(name, &format!("{name}.example"), vec![AuthRef::Agent], Vec::new())
}

fn proxy(host: &str) -> ProxyConfig {
    ProxyConfig {
        kind: ProxyKind::Socks5,
        host: host.into(),
        port: 1080,
        user: Some("u".into()),
    }
}

fn set(secret: &str) -> SecretChange {
    SecretChange::Set(Zeroizing::new(secret.into()))
}

async fn add(mock: &MockBackend, draft: ConnectionDraft) -> ConnectionProfile {
    mock.save_connection(None, draft, None, SecretChange::Keep, SecretChange::Keep).await.unwrap()
}

async fn stored(mock: &MockBackend, id: &str) -> ConnectionProfile {
    mock.connection(Uuid::parse_str(id).unwrap()).await.unwrap().unwrap()
}

fn fields(editor: &Editor) -> Vec<EditorField> {
    editor.state().errors.into_iter().map(|error| error.field).collect()
}

fn saves(mock: &MockBackend) -> usize {
    mock.calls().iter().filter(|call| call.starts_with(method::SAVE_CONNECTION)).count()
}

#[tokio::test]
async fn create_with_validation() {
    let (app, mock, _rec) = make(MockScenario::FirstRun).await;
    let editor = app.editor();
    editor.open(None, None).await.unwrap();
    let state = editor.state();
    assert!(state.open && !state.dirty && state.id.is_none(), "{state:?}");
    assert_eq!(state.port, "22");
    assert_eq!(option_values(&state), ("15".into(), "UTF-8".into(), String::new(), false));
    assert!(!state.shell_integration && !state.keep);
    assert_eq!(ids_of(&state.options.keepalives), ["0", "15", "30", "60", "120"]);
    assert_eq!(titles_of(&state.options.keepalives), ["Off", "15 s", "30 s", "60 s", "120 s"]);
    assert_eq!(
        ids_of(&state.options.encodings),
        ["UTF-8", "gb18030", "Big5", "Shift_JIS", "EUC-JP", "EUC-KR", "windows-1252"]
    );
    assert_eq!(
        titles_of(&state.options.encodings),
        ["UTF-8", "GB18030 (GBK)", "Big5", "Shift_JIS", "EUC-JP", "EUC-KR", "ISO-8859-1 (Windows-1252)"]
    );
    editor.set_text(EditorField::User, "root".into());
    editor.set_auth(vec![AuthChoice::Agent]);
    editor.set_text(EditorField::Port, "0".into());
    editor.set_password(Some("pw".into()));
    assert!(editor.save(None).await.is_err());
    assert_eq!(fields(&editor), [EditorField::Host, EditorField::Port]);
    assert_eq!(saves(&mock), 0);

    editor.set_text(EditorField::Host, "New.example".into());
    assert_eq!(fields(&editor), [EditorField::Port]);
    editor.set_text(EditorField::Port, " 2222".into());
    assert!(editor.save(None).await.is_err());
    assert_eq!(fields(&editor), [EditorField::Port], "a blank is not part of a port");
    editor.set_text(EditorField::Port, "2222".into());
    let id = editor.save(None).await.unwrap();
    assert_eq!(saves(&mock), 1);
    assert_eq!(last_save(&mock), format!("{} password=set proxy_password=keep", method::SAVE_CONNECTION));
    let profile = stored(&mock, &id).await;
    assert_eq!(
        (profile.name.as_str(), profile.host.as_str(), profile.port),
        ("new.example", "new.example", 2222)
    );
    let state = editor.state();
    assert_eq!(state.id.as_deref(), Some(id.as_str()));
    assert!(state.errors.is_empty() && !state.dirty && !state.saving && state.has_password, "{state:?}");
    let rows = app.hosts().rows(0, 10).rows;
    assert_eq!(
        rows.iter().map(|row| (row.id.as_str(), row.name.as_str())).collect::<Vec<_>>(),
        [(id.as_str(), "new.example")]
    );

    editor.delete(Vec::new()).await.unwrap();
    assert!(!editor.state().open);
    assert!(mock.connections().await.unwrap().is_empty());
    assert_eq!(app.hosts().state().total, 0);
}

#[tokio::test]
async fn password_never_echoed() {
    let (app, mock, _rec) = make(MockScenario::FirstRun).await;
    let editor = app.editor();
    editor.open(None, None).await.unwrap();
    editor.set_text(EditorField::Host, "a.example".into());
    editor.set_text(EditorField::User, "root".into());
    editor.set_auth(vec![AuthChoice::Password]);
    mock.expect_secret("save_connection.password", "hunter2");
    editor.set_password(Some("hunter2".into()));
    let state = editor.state();
    assert!(state.has_password);
    assert!(!format!("{state:?}").contains("hunter2"));
    editor.save(None).await.unwrap();
    assert_eq!(mock.secret_matched("save_connection.password"), Some(true));
    assert!(!format!("{:?}", mock.calls()).contains("hunter2"));
    assert!(!format!("{:?}", editor.state()).contains("hunter2"));
    assert!(editor.state().has_password);
}

#[tokio::test]
async fn removed_method_drops_pending_secret() {
    let (app, mock, _rec) = make(MockScenario::FirstRun).await;
    let mut d = draft("alpha");
    d.auth = vec![AuthRef::Password, AuthRef::Agent];
    d.proxy = Some(proxy("proxy.example"));
    let stored_both = mock.save_connection(None, d.clone(), None, set("pw"), set("ppw")).await.unwrap();
    let bare = add(&mock, draft("beta")).await;
    let editor = app.editor();
    let without = |auth: Vec<AuthChoice>| auth.into_iter().filter(|a| *a != AuthChoice::Password).collect::<Vec<_>>();

    editor.open(Some(bare.id.to_string()), None).await.unwrap();
    editor.set_auth(vec![AuthChoice::Agent, AuthChoice::Password]);
    editor.set_password(Some("typed".into()));
    editor.set_proxy(Some(ProxyInput {
        kind: ProxyKindInput::Socks5,
        host: "p.example".into(),
        port: "1080".into(),
        user: "u".into(),
    }));
    editor.set_proxy_password(Some("typed-proxy".into()));
    editor.set_auth(without(editor.state().auth));
    editor.set_proxy(None);
    assert!(!editor.state().has_password && !editor.state().has_proxy_password);
    editor.save(None).await.unwrap();
    assert!(
        mock.calls().contains(&format!("{} password=keep proxy_password=keep", method::SAVE_CONNECTION)),
        "{:?}",
        mock.calls()
    );
    assert!(!mock.has_password(bare.id).await.unwrap() && !mock.has_proxy_password(bare.id).await.unwrap());

    editor.open(Some(stored_both.id.to_string()), None).await.unwrap();
    editor.set_password(Some("other".into()));
    editor.set_auth(without(editor.state().auth));
    editor.save(None).await.unwrap();
    assert!(mock.has_password(stored_both.id).await.unwrap());
    editor.set_auth(vec![AuthChoice::Password, AuthChoice::Agent]);
    editor.set_password(Some(String::new()));
    editor.set_auth(vec![AuthChoice::Agent]);
    editor.set_proxy(None);
    editor.save(None).await.unwrap();
    assert!(!mock.has_password(stored_both.id).await.unwrap());
}

#[tokio::test]
async fn a_save_failure_is_returned_without_a_persistent_form_error() {
    let (app, mock, _rec) = make(MockScenario::FirstRun).await;
    let (editor, _) = opened(&app, &mock, draft("alpha")).await;
    mock.fail_next(method::SAVE_CONNECTION, BackendError::Unavailable);
    assert_eq!(editor.save(None).await.unwrap_err().to_string(), "Not available");
    editor.set_text(EditorField::Notes, "edited".into());
    assert!(editor.state().errors.is_empty());
    mock.fail_next(
        method::SAVE_CONNECTION,
        BackendError::Connection(ConnectionError::Invalid(ConnectionField::Host)),
    );
    assert!(editor.save(None).await.is_err());
    editor.set_text(EditorField::Notes, "again".into());
    assert_eq!(fields(&editor), [EditorField::Host]);
}

#[tokio::test]
async fn concurrent_edit_detected() {
    let (app, mock, _rec) = make(MockScenario::FirstRun).await;
    let (editor, a) = opened(&app, &mock, draft("alpha")).await;
    editor.set_text(EditorField::Notes, "edited".into());
    let mut renamed = draft("alpha");
    renamed.name = "beta".into();
    mock.save_connection(Some(a.id), renamed, Some(a.edit_version), SecretChange::Keep, SecretChange::Keep)
        .await
        .unwrap();
    assert!(editor.save(None).await.is_err());
    let state = editor.state();
    let changed = FieldError {
        field: EditorField::Form,
        message: "The settings of this host were changed elsewhere".into(),
    };
    assert_eq!(state.errors, std::slice::from_ref(&changed));
    assert_eq!((state.name.as_str(), state.notes.as_str()), ("beta", "edited"));
    let id = editor.save(None).await.unwrap();
    let profile = stored(&mock, &id).await;
    assert_eq!((profile.name.as_str(), profile.notes.as_str()), ("beta", "edited"));

    mock.save_connection(Some(a.id), draft_of(&profile), Some(profile.edit_version), set("x"), SecretChange::Keep)
        .await
        .unwrap();
    editor.set_text(EditorField::Notes, "again".into());
    assert!(editor.save(None).await.is_err());
    let state = editor.state();
    editor.set_text(EditorField::Notes, "after conflict".into());
    assert_eq!(editor.state().errors, [changed]);
    assert!(state.has_password);
}

#[tokio::test]
async fn credential_target_change() {
    let (app, mock, _rec) = make(MockScenario::FirstRun).await;
    let mut d = draft("alpha");
    d.proxy = Some(proxy("proxy.example"));
    let a = mock.save_connection(None, d, None, set("pw"), set("ppw")).await.unwrap();
    let editor = app.editor();
    editor.open(Some(a.id.to_string()), None).await.unwrap();
    let cleared = |editor: &Editor| {
        let state = editor.state();
        (
            state.has_password,
            state.password_cleared_on_save,
            state.has_proxy_password,
            state.proxy_password_cleared_on_save,
        )
    };
    assert_eq!(cleared(&editor), (true, false, true, false));
    editor.set_text(EditorField::Host, "ALPHA.example".into());
    assert_eq!(cleared(&editor), (true, false, true, false));
    editor.set_text(EditorField::Host, "other.example".into());
    assert_eq!(cleared(&editor), (true, true, true, false));
    editor.set_password(Some("new".into()));
    assert_eq!(cleared(&editor), (true, false, true, false));
    editor.set_proxy(Some(ProxyInput {
        kind: ProxyKindInput::Socks5,
        host: "proxy2.example".into(),
        port: "1080".into(),
        user: "u".into(),
    }));
    assert_eq!(cleared(&editor), (true, false, true, true));
    editor.save(None).await.unwrap();
    assert_eq!(cleared(&editor), (true, false, false, false));
    assert!(!mock.has_proxy_password(a.id).await.unwrap());
}

#[tokio::test]
async fn stale_save_ignored() {
    let (app, mock, _rec) = make(MockScenario::FirstRun).await;
    let a = add(&mock, draft("alpha")).await;
    let b = add(&mock, draft("beta")).await;
    let editor = app.editor();
    editor.open(Some(a.id.to_string()), None).await.unwrap();
    editor.set_text(EditorField::Notes, "x".into());
    let gate = mock.gate(method::SAVE_CONNECTION, 3);
    let saving = spawn_save(&editor);
    gate.entered().await;
    assert!(editor.state().saving);
    editor.open(Some(b.id.to_string()), None).await.unwrap();
    gate.release();
    assert_eq!(saving.await.unwrap().unwrap(), a.id.to_string());
    let state = editor.state();
    assert_eq!(state.id, Some(b.id.to_string()));
    assert_eq!((state.name.as_str(), state.notes.as_str(), state.saving), ("beta", "", false));
    assert_eq!(stored(&mock, &a.id.to_string()).await.notes, "x");
}

#[tokio::test]
async fn preserves_untouched_fields() {
    let (app, mock, _rec) = make(MockScenario::FirstRun).await;
    let mut d = draft("alpha");
    d.known_hosts = Some(vec!["/h/known_hosts".into()]);
    d.proxy = Some(proxy("proxy.example"));
    let (editor, a) = opened(&app, &mock, d).await;
    editor.set_text(EditorField::Name, "renamed".into());
    assert!(editor.state().dirty);
    editor.save(None).await.unwrap();
    let profile = stored(&mock, &a.id.to_string()).await;
    assert_eq!(profile.name, "renamed");
    assert_eq!((profile.known_hosts, profile.proxy), (a.known_hosts, a.proxy));
}

#[tokio::test]
async fn imported_route_fallbacks_block_save_and_trial_until_corrected() {
    let (app, mock, _) = make(MockScenario::FirstRun).await;
    let mut d = draft("alias");
    d.incomplete = vec![
        Incomplete::UnresolvedToken {
            option: "HostName".into(),
            token: "%x".into(),
        },
        Incomplete::InvalidValue { field: "port".into() },
        Incomplete::UnsupportedOption {
            option: "ProxyCommand".into(),
            file: "config".into(),
            line: 1,
        },
        Incomplete::JumpNotImported { hop: "gateway".into() },
    ];
    let (editor, profile) = opened(&app, &mock, d).await;
    editor.set_text(EditorField::Notes, "edited".into());
    assert_eq!(editor.test(), [EditorField::Host, EditorField::Port, EditorField::Proxy, EditorField::Jump]);
    assert!(editor.save(None).await.is_err());
    editor.set_text(EditorField::Host, "fixed.test".into());
    editor.set_text(EditorField::Port, "2222".into());
    assert!(editor.save(None).await.is_err());
    assert_eq!(fields(&editor), [EditorField::Proxy, EditorField::Jump]);
    assert_eq!(stored(&mock, &profile.id.to_string()).await.incomplete, profile.incomplete);
}

#[tokio::test]
async fn missing_fields_validate_on_save() {
    let (app, mock, _rec) = make(MockScenario::FirstRun).await;
    let mut d = draft("alpha");
    (d.user, d.incomplete) = (String::new(), vec![Incomplete::MissingUser]);
    let (editor, a) = opened(&app, &mock, d).await;
    assert!(!editor.state().dirty);
    assert!(editor.save(None).await.is_err());
    assert_eq!(fields(&editor), [EditorField::User]);
    editor.set_text(EditorField::User, "root".into());
    editor.save(None).await.unwrap();
    let profile = stored(&mock, &a.id.to_string()).await;
    assert!(profile.incomplete.is_empty());
    assert_eq!(profile.user, "root");
}

#[tokio::test]
async fn jump_options_exclude_invalid() {
    let (app, mock, _rec) = make(MockScenario::FirstRun).await;
    let me = add(&mock, draft("me")).await;
    let plain = add(&mock, draft("plain")).await;
    let mut hopping = draft("hopping");
    hopping.jump = vec![plain.id];
    add(&mock, hopping).await;
    let mut proxied = draft("proxied");
    proxied.proxy = Some(proxy("proxy.example"));
    add(&mock, proxied).await;
    add(&mock, draft("other")).await;
    let ops = mock.create_group(None, "ops".into()).await.unwrap();
    mock.create_group(Some(ops.id), "edge".into()).await.unwrap();
    mock.generate_key("deploy".into()).await.unwrap();
    let editor = app.editor();
    editor.open(Some(me.id.to_string()), None).await.unwrap();
    let options = editor.state().options;
    assert_eq!(titles_of(&options.jumps), ["other", "plain"]);
    assert_eq!(options.jumps[1].id, plain.id.to_string());
    assert_eq!(titles_of(&options.groups), ["ops", "ops / edge"]);
    assert!(options.keys[0].title.starts_with("deploy · SHA256:"));
}

#[tokio::test]
async fn duplicate_connection() {
    let (app, mock, _rec) = make(MockScenario::FirstRun).await;
    let setup = ConnectionOptions {
        host_key: Some("SHA256:x".into()),
        install_agent: true,
        ..custom_options()
    };
    let mut d = with_options("alpha", setup.clone());
    (d.tags, d.favorite, d.notes) = (vec!["prod".into(), "web".into()], true, "n".into());
    let a = mock.save_connection(None, d, None, set("pw"), SecretChange::Keep).await.unwrap();
    let editor = app.editor();
    editor.duplicate(a.id.to_string()).await.unwrap();
    let state = editor.state();
    assert_eq!(state.id, None);
    assert_eq!(
        (state.name.as_str(), state.host.as_str(), state.notes.as_str()),
        ("alpha copy", "alpha.example", "n")
    );
    assert_eq!(option_values(&state), ("60".into(), "gb18030".into(), "tmux new -A -s main".into(), true));
    assert_eq!(state.tags, ["prod", "web"]);
    assert!(!state.has_password && state.dirty, "{state:?}");
    let id = editor.save(None).await.unwrap();
    assert_ne!(id, a.id.to_string());
    let profile = stored(&mock, &id).await;
    assert_eq!((profile.name.as_str(), profile.favorite), ("alpha copy", false));
    assert_eq!(profile.options, custom_options());
    assert!(!mock.has_password(profile.id).await.unwrap());
    assert_eq!(editor.state().name, "alpha copy");
    editor.open(Some(a.id.to_string()), None).await.unwrap();
    editor.set_text(EditorField::Notes, "edited".into());
    editor.save(None).await.unwrap();
    assert_eq!(stored(&mock, &a.id.to_string()).await.options, setup);
}

fn deployment(a: &ConnectionProfile, key: &KeyInfo, n: u128, write: WriteStatus, verify: VerifyStatus, host: &str) -> Deployment {
    Deployment {
        target: Endpoint { host: host.into(), port: 22 },
        ..crate::testing::record(a, key, n, write, verify)
    }
}

#[tokio::test]
async fn deployment_rows() {
    use DeploymentAction::{Redeploy, Resume, Verify};
    use VerifyStatus as V;
    use WriteStatus as W;
    let (app, mock, _rec) = make(MockScenario::FirstRun).await;
    let a = add(&mock, draft("alpha")).await;
    let key = mock.generate_key("deploy".into()).await.unwrap();
    let record = |n, write, verify, host: &str| deployment(&a, &key, n, write, verify, host);
    let here = "alpha.example";
    let rejected =
        Some("Possible causes: directory or file permissions too open, AuthorizedKeysFile not at the default location, existing entry with restrictions");
    let manual = Some("Public key to be added manually");
    let cases = [
        (record(1, W::Pending, V::NotRun, here), "Result unknown", "Not verified", None, Some(Resume)),
        (record(2, W::Written, V::Pending, here), "Written", "Pending check", None, Some(Verify)),
        (record(3, W::Written, V::Verified, here), "Written", "Verified", None, None),
        (
            record(4, W::AlreadyPresent, V::VerifiedSecondFactor, here),
            "Already present",
            "Verified (second factor required)",
            None,
            None,
        ),
        (
            record(5, W::AlreadyPresentRestricted, V::Rejected, here),
            "Already present (restricted)",
            "Verification failed",
            rejected,
            Some(Redeploy),
        ),
        (record(6, W::Unsupported, V::NotRun, here), "Unsupported", "Not verified", manual, None),
        (record(7, W::Failed, V::NotRun, here), "Failed", "Not verified", None, Some(Redeploy)),
        (record(8, W::Pending, V::NotRun, "old.example"), "Result unknown", "Not verified", None, None),
    ];
    for (deployment, ..) in &cases {
        mock.add_deployment(deployment.clone());
    }
    let editor = app.editor();
    editor.open(Some(a.id.to_string()), None).await.unwrap();
    let rows = editor.state().deployments;
    assert_eq!(rows.len(), cases.len());
    for ((deployment, write, verify, detail, action), row) in cases.iter().zip(&rows) {
        assert_eq!(
            (row.id.clone(), row.key.clone(), row.key_name.as_str()),
            (deployment.id.to_string(), key.id.to_string(), "deploy")
        );
        let status = &row.status;
        assert_eq!((status.write.as_str(), status.verify.as_str()), (*write, *verify), "{deployment:?}");
        assert_eq!((status.detail.as_deref(), status.action), (*detail, *action), "{deployment:?}");
    }
    assert_eq!(rows[0].status, deployment_view(&cases[0].0, true, std::slice::from_ref(&key)));
    assert_eq!(deployment_view(&cases[0].0, false, std::slice::from_ref(&key)).action, None);

    let id = |n: usize| cases[n].0.id.to_string();
    for (id, action) in [(id(7), Resume), (id(2), Redeploy), ("nope".into(), Resume), (id(1), Redeploy)] {
        assert!(editor.deployment_action(id.clone(), action).await.is_err(), "{id} {action:?}");
    }
    assert!(!mock.calls().iter().any(|call| call == method::DEPLOY));

    editor.deployment_action(id(1), DeploymentAction::Verify).await.unwrap();
    let rows = editor.state().deployments;
    assert_eq!((rows[1].status.verify.as_str(), rows[1].status.action), ("Verified", None));

    editor.deployment_action(id(6), DeploymentAction::Redeploy).await.unwrap();
    let rows = editor.state().deployments;
    assert_eq!(rows.len(), cases.len() + 1);
    assert_eq!(rows[6].status.write, "Failed");
    assert_eq!((rows[8].status.write.as_str(), rows[8].status.verify.as_str()), ("Written", "Verified"));

    mock.fail_next(method::DEPLOY, BackendError::Unavailable);
    let before = mock.calls().len();
    assert!(editor.deployment_action(id(4), DeploymentAction::Redeploy).await.is_err());
    let after = &mock.calls()[before..];
    assert_eq!(after[0], method::DEPLOY);
    assert!(after.iter().any(|call| call == method::CONNECTION), "{after:?}");
    assert!(after.iter().any(|call| call == method::DEPLOYMENTS_FOR_CONNECTION), "{after:?}");
}

#[tokio::test]
async fn displayed_verify_never_becomes_redeploy() {
    let (app, mock, _rec) = make(MockScenario::FirstRun).await;
    let a = add(&mock, draft("alpha")).await;
    let key = mock.generate_key("deploy".into()).await.unwrap();
    let mut record = deployment(&a, &key, 1, WriteStatus::Written, VerifyStatus::Pending, "alpha.example");
    mock.add_deployment(record.clone());
    let editor = app.editor();
    editor.open(Some(a.id.to_string()), None).await.unwrap();
    assert_eq!(editor.state().deployments[0].status.action, Some(DeploymentAction::Verify));
    record.verify = VerifyStatus::Rejected;
    mock.add_deployment(record.clone());
    editor.refresh_connection(a.id).await;
    let error = editor.deployment_action(record.id.to_string(), DeploymentAction::Verify).await.unwrap_err();
    assert_eq!(error.to_string(), "Deployment record or target changed, list refreshed");
    assert!(!mock.calls().iter().any(|call| call == method::DEPLOY), "{:?}", mock.calls());
    assert_eq!(editor.state().deployments.len(), 1);
}

fn key(byte: u8) -> PublicKey {
    PublicKey::new(KeyData::Ed25519(Ed25519PublicKey([byte; 32])), "")
}

fn trust_two_keys(mock: &MockBackend) -> Endpoint {
    let endpoint = Endpoint {
        host: "alpha.example".into(),
        port: 22,
    };
    for byte in [1, 2] {
        mock.add_host_key(endpoint.clone(), key(byte));
    }
    endpoint
}

#[tokio::test]
async fn host_keys() {
    let (app, mock, _rec) = make(MockScenario::FirstRun).await;
    let a = add(&mock, draft("alpha")).await;
    let endpoint = trust_two_keys(&mock);
    let editor = app.editor();
    editor.open(Some(a.id.to_string()), None).await.unwrap();
    let rows = editor.state().host_keys;
    let row = |byte| HostKeyRow {
        algorithm: "ssh-ed25519".into(),
        fingerprint: key(byte).fingerprint(HashAlg::Sha256).to_string(),
    };
    assert_eq!(rows, [row(1), row(2)]);
    editor.remove_host_key(rows[0].fingerprint.clone()).await.unwrap();
    assert_eq!(editor.state().host_keys, [row(2)]);
    assert_eq!(mock.trusted_host_keys(endpoint).await.unwrap(), [key(2)]);
    assert!(editor.remove_host_key("SHA256:unknown".into()).await.is_err());
}

fn last_save(mock: &MockBackend) -> String {
    mock.calls().into_iter().rev().find(|call| call.starts_with(method::SAVE_CONNECTION)).unwrap()
}

#[tokio::test]
async fn changed_rebase_drops_moved_password() {
    let (app, mock, _rec) = make(MockScenario::FirstRun).await;
    let mut d = draft("alpha");
    d.proxy = Some(proxy("proxy.example"));
    let a = mock.save_connection(None, d, None, set("pw"), set("ppw")).await.unwrap();
    let editor = app.editor();
    editor.open(Some(a.id.to_string()), None).await.unwrap();
    editor.set_password(Some("typed-for-alpha".into()));
    editor.set_proxy_password(Some("typed-for-proxy".into()));
    editor.set_text(EditorField::Notes, "n".into());
    let mut moved = draft_of(&a);
    (moved.host, moved.proxy) = ("beta.example".into(), Some(proxy("proxy2.example")));
    mock.save_connection(Some(a.id), moved, Some(a.edit_version), SecretChange::Keep, SecretChange::Keep)
        .await
        .unwrap();
    assert!(editor.save(None).await.is_err());
    let state = editor.state();
    assert_eq!((state.host.as_str(), state.notes.as_str()), ("beta.example", "n"));
    assert!(!state.has_password && !state.has_proxy_password, "{state:?}");
    let reentry = |field, message: &str| FieldError {
        field,
        message: message.into(),
    };
    let changed = reentry(EditorField::Form, "The settings of this host were changed elsewhere");
    let password = reentry(EditorField::Auth, "Target changed, password needs re-entry");
    let proxy_password = reentry(EditorField::Proxy, "Target changed, proxy password needs re-entry");
    assert_eq!(state.errors, [changed.clone(), password, proxy_password.clone()]);
    editor.set_password(Some("typed-for-beta".into()));
    assert_eq!(editor.state().errors, [changed, proxy_password]);
    editor.set_password(Some(String::new()));
    editor.save(None).await.unwrap();
    assert_eq!(last_save(&mock), format!("{} password=clear proxy_password=keep", method::SAVE_CONNECTION));
}

#[tokio::test]
async fn actions_wait_for_load_and_keep_later_edits() {
    let (app, mock, _rec) = make(MockScenario::FirstRun).await;
    let a = add(&mock, draft("alpha")).await;
    let editor = app.editor();
    let gate = mock.gate(method::CONNECTION, 1);
    let opening = {
        let editor = editor.clone();
        let id = a.id.to_string();
        tokio::spawn(async move { editor.open(Some(id), None).await })
    };
    gate.entered().await;
    editor.set_text(EditorField::Notes, "early".into());
    assert!(editor.save(None).await.is_err());
    assert!(!editor.state().open);
    assert_eq!(saves(&mock), 1);
    gate.release();
    opening.await.unwrap().unwrap();
    let state = editor.state();
    assert!(state.open && !state.dirty && state.notes.is_empty(), "{state:?}");

    let gate = mock.gate(method::SAVE_CONNECTION, 2);
    editor.set_text(EditorField::Notes, "first".into());
    editor.set_text(EditorField::Host, "alpha2.example".into());
    let saving = spawn_save(&editor);
    gate.entered().await;
    editor.set_text(EditorField::Notes, "second".into());
    editor.set_password(Some("later".into()));
    let second = tokio::time::timeout(std::time::Duration::from_secs(1), editor.save(None)).await;
    assert!(matches!(second, Ok(Err(_))), "a second save must be refused, not queued: {second:?}");
    gate.release();
    saving.await.unwrap().unwrap();
    assert_eq!(saves(&mock), 2);
    assert_eq!(stored(&mock, &a.id.to_string()).await.notes, "first");
    let state = editor.state();
    assert_eq!(state.notes, "second");
    assert!(state.dirty && state.has_password && !state.saving, "{state:?}");
    editor.save(None).await.unwrap();
    assert_eq!(last_save(&mock), format!("{} password=set proxy_password=keep", method::SAVE_CONNECTION));
}

#[tokio::test]
async fn older_refresh_cannot_replace_newer_save() {
    let (app, mock, rec) = make(MockScenario::FirstRun).await;
    let a = add(&mock, draft("alpha")).await;
    trust_two_keys(&mock);
    let editor = app.editor();
    editor.open(Some(a.id.to_string()), None).await.unwrap();
    let gate = mock.gate(method::TRUSTED_HOST_KEYS, 2);
    let removing = {
        let editor = editor.clone();
        let fingerprint = fingerprint_of(&key(1));
        tokio::spawn(async move { editor.remove_host_key(fingerprint).await })
    };
    gate.entered().await;
    editor.set_text(EditorField::Name, "renamed".into());
    let saving = spawn_save(&editor);
    until(&rec, "the save claimed the editor", || editor.state().saving).await;
    gate.release();
    within("the refresh after release", removing).await.unwrap().unwrap();
    within("the save after release", saving).await.unwrap().unwrap();
    let state = editor.state();
    assert_eq!(state.name, "renamed");
    assert_eq!(state.host_keys.len(), 1);
    editor.set_text(EditorField::Notes, "x".into());
    editor.save(None).await.unwrap();
}

#[tokio::test]
async fn refresh_survives_option_failure() {
    let (app, mock, _rec) = make(MockScenario::FirstRun).await;
    let a = add(&mock, draft("alpha")).await;
    let key = mock.generate_key("deploy".into()).await.unwrap();
    let record = |n, write, verify| deployment(&a, &key, n, write, verify, "alpha.example");
    mock.add_deployment(record(1, WriteStatus::Written, VerifyStatus::Pending));
    mock.add_deployment(record(2, WriteStatus::Pending, VerifyStatus::NotRun));
    let editor = app.editor();
    editor.open(Some(a.id.to_string()), None).await.unwrap();
    mock.fail_next(method::KEYS, BackendError::Unavailable);
    editor
        .deployment_action(Uuid::from_u128(1001).to_string(), DeploymentAction::Verify)
        .await
        .unwrap();
    let state = editor.state();
    assert_eq!(state.deployments[0].status.verify, "Verified");
    assert!(state.errors.is_empty(), "{state:?}");
    assert!(state.options.keys[0].title.starts_with("deploy · SHA256:"));

    mock.fail_next(method::DEPLOYMENTS_FOR_CONNECTION, BackendError::Unavailable);
    editor
        .deployment_action(Uuid::from_u128(1002).to_string(), DeploymentAction::Resume)
        .await
        .unwrap();
    let state = editor.state();
    let unavailable = FieldError {
        field: EditorField::Form,
        message: "Not available".into(),
    };
    assert_eq!(state.errors, std::slice::from_ref(&unavailable));
    editor.set_text(EditorField::Notes, "edited".into());
    assert_eq!(editor.state().errors, [unavailable]);
    let stale = editor.deployment_action(Uuid::from_u128(1002).to_string(), DeploymentAction::Resume);
    assert_eq!(stale.await.unwrap_err().to_string(), "Deployment record or target changed, list refreshed");
    assert!(editor.state().errors.is_empty(), "{:?}", editor.state());
}

fn titles_of(choices: &[Choice]) -> Vec<String> {
    choices.iter().map(|choice| choice.title.clone()).collect()
}

#[tokio::test]
async fn invalid_connection_and_group_ids_are_rejected() {
    let (app, _mock, _rec) = make(MockScenario::FirstRun).await;
    let editor = app.editor();
    for (name, id, group) in [("connection", Some("not-a-uuid"), None), ("group", None, Some("not-a-uuid"))] {
        assert!(editor.open(id.map(String::from), group.map(String::from)).await.is_err(), "{name}");
        assert!(!editor.state().open, "{name}");
    }
}

fn ids_of(choices: &[Choice]) -> Vec<String> {
    choices.iter().map(|choice| choice.id.clone()).collect()
}

fn with_options(name: &str, options: ConnectionOptions) -> ConnectionDraft {
    ConnectionDraft { options, ..draft(name) }
}

fn custom_options() -> ConnectionOptions {
    ConnectionOptions {
        keepalive: 60,
        startup: "tmux new -A -s main".into(),
        encoding: "gb18030".into(),
        forward_agent: true,
        shell_integration: true,
        keep: true,
        ..Default::default()
    }
}

fn option_values(state: &EditorSnapshot) -> (String, String, String, bool) {
    (state.keepalive.clone(), state.encoding.clone(), state.startup.clone(), state.forward_agent)
}

#[tokio::test]
async fn options_save_and_reopen() {
    let (app, mock, _rec) = make(MockScenario::FirstRun).await;
    let (editor, a) = opened(&app, &mock, draft("alpha")).await;
    editor.set_keepalive("120".into());
    let mut noted = draft_of(&a);
    noted.notes = "elsewhere".into();
    mock.save_connection(Some(a.id), noted, Some(a.edit_version), SecretChange::Keep, SecretChange::Keep)
        .await
        .unwrap();
    editor.refresh_connection(a.id).await;
    let state = editor.state();
    assert_eq!((state.keepalive.as_str(), state.notes.as_str()), ("120", "elsewhere"));
    editor.set_keepalive("60".into());
    editor.set_encoding("gb18030".into());
    editor.set_text(EditorField::Startup, "tmux new -A -s main".into());
    editor.set_forward_agent(true);
    editor.set_shell_integration(true);
    editor.set_keep(true);
    assert!(editor.state().dirty);
    editor.save(None).await.unwrap();
    assert!(!editor.state().dirty, "{:?}", editor.state());
    assert_eq!(stored(&mock, &a.id.to_string()).await.options, custom_options());
    editor.close();
    editor.open(Some(a.id.to_string()), None).await.unwrap();
    let state = editor.state();
    assert_eq!(option_values(&state), ("60".into(), "gb18030".into(), "tmux new -A -s main".into(), true));
    assert_eq!(state.notes, "elsewhere");
    assert!(state.shell_integration && state.keep);
    assert!(!state.dirty);
}

#[tokio::test]
async fn saving_an_invalid_proxy_user_marks_the_proxy_field() {
    let (app, mock, _rec) = make(MockScenario::FirstRun).await;
    let (editor, _) = opened(&app, &mock, draft("alpha")).await;
    editor.set_proxy(Some(ProxyInput {
        kind: ProxyKindInput::Socks5,
        host: "proxy.example".into(),
        port: "1080".into(),
        user: "a".repeat(256),
    }));
    assert!(editor.save(None).await.is_err());
    assert_eq!(fields(&editor), [EditorField::Proxy]);
}

#[tokio::test]
async fn invalid_startup_is_a_field_error() {
    let (app, mock, _rec) = make(MockScenario::FirstRun).await;
    let (editor, a) = opened(&app, &mock, draft("alpha")).await;
    let invalid = FieldError {
        field: EditorField::Startup,
        message: "Startup command must be a single line of at most 1024 characters".into(),
    };
    for value in ["x".repeat(1025), "ls\nrm".into()] {
        editor.set_text(EditorField::Startup, value);
        assert!(editor.save(None).await.is_err());
        assert_eq!(editor.state().errors, std::slice::from_ref(&invalid));
    }
    assert_eq!(saves(&mock), 1);
    editor.set_text(EditorField::Startup, "界".repeat(1024));
    assert!(editor.state().errors.is_empty());
    editor.save(None).await.unwrap();
    assert_eq!(stored(&mock, &a.id.to_string()).await.options.startup, "界".repeat(1024));
}

#[tokio::test]
async fn custom_keepalive_stays_listed_while_selected() {
    let (app, mock, _rec) = make(MockScenario::FirstRun).await;
    let options = ConnectionOptions {
        keepalive: 45,
        ..Default::default()
    };
    let (editor, a) = opened(&app, &mock, with_options("alpha", options)).await;
    let state = editor.state();
    assert_eq!(state.keepalive, "45");
    assert_eq!(ids_of(&state.options.keepalives), ["0", "15", "30", "45", "60", "120"]);
    assert_eq!(state.options.keepalives[3].title, "45 s");
    editor.set_keepalive("15".into());
    editor.set_keepalive("45".into());
    assert!(!editor.state().dirty);

    editor.set_keepalive("60".into());
    let gate = mock.gate(method::SAVE_CONNECTION, 2);
    let saving = spawn_save(&editor);
    gate.entered().await;
    editor.set_keepalive("45".into());
    gate.release();
    saving.await.unwrap().unwrap();
    assert_eq!(stored(&mock, &a.id.to_string()).await.options.keepalive, 60);
    let state = editor.state();
    assert_eq!(state.keepalive, "45");
    assert!(state.dirty);
    assert_eq!(ids_of(&state.options.keepalives), ["0", "15", "30", "45", "60", "120"]);
    editor.set_keepalive("15".into());
    assert_eq!(ids_of(&editor.state().options.keepalives), ["0", "15", "30", "60", "120"]);
}

#[tokio::test]
async fn option_edits_keep_other_fields() {
    let (app, mock, _rec) = make(MockScenario::FirstRun).await;
    let (editor, a) = opened_with_password(&app, &mock).await;
    editor.set_encoding("Big5".into());
    editor.save(None).await.unwrap();
    assert_eq!(last_save(&mock), format!("{} password=keep proxy_password=keep", method::SAVE_CONNECTION));
    let profile = stored(&mock, &a.id.to_string()).await;
    assert_eq!((profile.host.as_str(), &profile.auth), (a.host.as_str(), &a.auth));
    assert_eq!(profile.options.encoding, "Big5");
    let state = editor.state();
    assert!(state.has_password && !state.dirty, "{state:?}");
    assert_eq!((state.host.as_str(), state.encoding.as_str()), ("alpha.example", "Big5"));
}

#[tokio::test]
async fn unknown_choices_are_ignored() {
    let (app, mock, _rec) = make(MockScenario::FirstRun).await;
    let (editor, _) = opened(&app, &mock, draft("alpha")).await;
    let before = editor.state();
    editor.set_keepalive("7".into());
    editor.set_keepalive("45".into());
    editor.set_encoding("latin9".into());
    editor.set_encoding("utf-8".into());
    let after = editor.state();
    assert_eq!(after, before);
    assert!(!after.dirty);
    editor.set_keepalive("30".into());
    assert!(editor.state().dirty);
}

const WAIT: Duration = Duration::from_secs(5);

async fn within<T>(what: &str, work: impl Future<Output = T>) -> T {
    tokio::time::timeout(WAIT, work).await.unwrap_or_else(|_| panic!("{what}: not within {WAIT:?}"))
}

async fn until(rec: &Recorder, what: &str, done: impl Fn() -> bool) {
    within(what, rec.until(|_| done())).await;
}

fn trials(mock: &MockBackend) -> usize {
    mock.calls().iter().filter(|call| call.starts_with(method::TEST_CONNECTION)).count()
}

fn presented_fingerprint() -> String {
    PublicKey::new(KeyData::Ed25519(Ed25519PublicKey([0xa1; 32])), "")
        .fingerprint(HashAlg::Sha256)
        .to_string()
}

async fn parked(app: &App, mock: &MockBackend, rec: &Recorder, editor: &Editor) -> PromptView {
    mock.prompt_next(PromptStep::Password);
    editor.test();
    assert_eq!(editor.state().test, TestView::Running);
    let prompts = app.prompts();
    until(rec, "the test's password prompt", || prompts.state().pending.len() == 1).await;
    prompts.state().pending[0].clone()
}

async fn withdrawn(app: &App, mock: &MockBackend, rec: &Recorder) {
    let prompts = app.prompts();
    until(rec, "the cancelled test's backend call dropped and its prompt withdrawn", || {
        prompts.state().pending.is_empty() && mock.dropped(method::TEST_CONNECTION) == 1
    })
    .await;
}

async fn passed(rec: &Recorder, editor: &Editor, passes: u32) {
    until(rec, "the test passed", || {
        let state = editor.state();
        matches!(state.test, TestView::Passed { .. }) && state.test_passes == passes
    })
    .await;
}

async fn failed(rec: &Recorder, editor: &Editor) -> String {
    until(rec, "the test failed", || matches!(editor.state().test, TestView::Failed { .. })).await;
    let TestView::Failed { text } = editor.state().test else { unreachable!() };
    text
}

fn spawn_save(editor: &Arc<Editor>) -> tokio::task::JoinHandle<Result<String, crate::app::AppError>> {
    let editor = editor.clone();
    tokio::spawn(async move { editor.save(None).await })
}

async fn opened_with_password(app: &App, mock: &MockBackend) -> (Arc<Editor>, ConnectionProfile) {
    let mut d = draft("alpha");
    d.auth = vec![AuthRef::Password, AuthRef::Agent];
    let a = mock.save_connection(None, d, None, set("pw"), SecretChange::Keep).await.unwrap();
    let editor = app.editor();
    editor.open(Some(a.id.to_string()), None).await.unwrap();
    (editor, a)
}

async fn opened(app: &App, mock: &MockBackend, d: ConnectionDraft) -> (Arc<Editor>, ConnectionProfile) {
    let a = add(mock, d).await;
    let editor = app.editor();
    editor.open(Some(a.id.to_string()), None).await.unwrap();
    (editor, a)
}

#[tokio::test]
async fn test_reports_latency_system_and_fingerprint() {
    let (app, mock, rec) = make(MockScenario::FirstRun).await;
    let mut through = draft("alpha");
    through.jump = vec![add(&mock, draft("beta")).await.id, add(&mock, draft("gamma")).await.id];
    let (editor, a) = opened(&app, &mock, through).await;
    let prompt = parked(&app, &mock, &rec, &editor).await;
    assert_eq!(trials(&mock), 1);
    editor.test();
    let prompts = app.prompts();
    assert_eq!(prompts.state().pending, std::slice::from_ref(&prompt));
    prompts.answer_password(prompt.id, Some("pw".into())).unwrap();
    passed(&rec, &editor, 1).await;
    settle(&app).await;
    assert_eq!(trials(&mock), 1);
    assert!(prompts.state().pending.is_empty());
    let text = format!("32 ms · Ubuntu 24.04 LTS · Fingerprint {}", presented_fingerprint());
    let via = "Via beta → gamma";
    let result = |summary: &str, text: String| TestView::Passed { summary: summary.into(), text };
    assert_eq!(editor.state().test, result(&format!("32 ms · {via}"), format!("{text} · {via}")));
    editor.set_jump(vec![]);
    editor.test();
    passed(&rec, &editor, 2).await;
    assert_eq!(editor.state().test, result("32 ms", text));
    editor.close();
    editor.open(Some(a.id.to_string()), None).await.unwrap();
    let state = editor.state();
    assert_eq!((state.test, state.test_passes), (TestView::Idle, 2));

    let report = |micros, system: &str| TrialReport {
        latency: Duration::from_micros(micros),
        system: system.into(),
        fingerprint: "SHA256:x".into(),
    };
    let text = |report| passed_texts(&report)[1].render("en");
    assert_eq!(text(report(400, "")), "1 ms · Fingerprint SHA256:x");
    assert_eq!(text(report(1500, "Alpine")), "2 ms · Alpine · Fingerprint SHA256:x");
    assert_eq!(text(report(1_234_400, "")), "1234 ms · Fingerprint SHA256:x");
    assert_eq!(passed_texts(&report(1500, "Alpine"))[1].render("zh-Hans"), "2 ms · Alpine · 指纹 SHA256:x");
}

#[tokio::test]
async fn trial_errors_distinguish_invalid_fields_from_stale_profiles() {
    use ConnectionError::{Changed, Invalid, JumpCycle, RouteChanged};
    let (app, mock, rec) = make(MockScenario::FirstRun).await;
    let (editor, a) = opened(&app, &mock, draft("alpha")).await;
    let mut runs = std::collections::HashSet::new();
    for (name, error, field) in [
        ("host", Invalid(ConnectionField::Host), Some(EditorField::Host)),
        ("cycle", JumpCycle, Some(EditorField::Jump)),
        ("route", RouteChanged, None),
        ("version", Changed, None),
    ] {
        mock.fail_next(method::TEST_CONNECTION, BackendError::Manager(ManagerError::Profile(error)));
        editor.test();
        if let Some(field) = field {
            until(&rec, name, || fields(&editor) == [field]).await;
            let state = editor.state();
            assert_eq!((state.test, state.test_passes), (TestView::Idle, 0), "{name}");
            let rejection = state.test_rejection.expect(name);
            assert_eq!(rejection.field, field, "{name}");
            assert!(runs.insert(rejection.run), "{name}");
        } else {
            assert!(!failed(&rec, &editor).await.is_empty(), "{name}");
            assert!(editor.state().errors.is_empty(), "{name}: {:?}", editor.state());
            assert_eq!(editor.state().test_rejection, None, "{name}");
        }
    }
    let reject = async || {
        mock.fail_next(method::TEST_CONNECTION, BackendError::Manager(ManagerError::Profile(JumpCycle)));
        editor.test();
        until(&rec, "a rejected field", || editor.state().test_rejection.is_some()).await;
    };
    reject().await;
    editor.set_jump(vec![]);
    assert_eq!(editor.state().test_rejection, None, "an edit answers the rejection");
    reject().await;
    editor.open(Some(a.id.to_string()), None).await.unwrap();
    assert_eq!(editor.state().test_rejection, None, "a rejection stays with its editor");
}

#[tokio::test]
async fn a_test_keeps_the_reentry_hints() {
    let (app, mock, rec) = make(MockScenario::FirstRun).await;
    let mut d = draft("alpha");
    d.auth = vec![AuthRef::Password];
    let a = mock.save_connection(None, d, None, set("pw"), SecretChange::Keep).await.unwrap();
    let editor = app.editor();
    editor.open(Some(a.id.to_string()), None).await.unwrap();
    editor.set_password(Some("typed-for-alpha".into()));
    let mut moved = draft_of(&a);
    moved.host = "beta.example".into();
    mock.save_connection(Some(a.id), moved, Some(a.edit_version), SecretChange::Keep, SecretChange::Keep)
        .await
        .unwrap();
    assert!(editor.save(None).await.is_err());
    assert_eq!(fields(&editor), [EditorField::Form, EditorField::Auth]);
    let hints = editor.state().errors;
    mock.fail_next(
        method::TEST_CONNECTION,
        BackendError::Manager(ManagerError::Profile(ConnectionError::JumpCycle)),
    );
    editor.test();
    until(&rec, "the test's field error", || fields(&editor).contains(&EditorField::Jump)).await;
    assert_eq!(fields(&editor), [EditorField::Form, EditorField::Auth, EditorField::Jump]);
    editor.test();
    assert_eq!(editor.state().errors, hints);
    passed(&rec, &editor, 1).await;
    assert_eq!(editor.state().errors, hints);
}

#[tokio::test]
async fn test_passes_the_unsaved_form() {
    let (app, mock, rec) = make(MockScenario::FirstRun).await;
    let (editor, a) = opened_with_password(&app, &mock).await;
    editor.set_text(EditorField::Host, "beta.example".into());
    editor.set_password(Some("typed".into()));
    editor.test();
    passed(&rec, &editor, 1).await;
    let call = mock.last_trial().unwrap();
    assert_eq!(call.saved, Some((a.id, a.edit_version)));
    assert_eq!((call.draft.host.as_str(), call.password, call.proxy_password), ("beta.example", "set", "keep"));
    assert!(!format!("{:?}", mock.calls()).contains("typed"));

    assert_eq!(mock.connections().await.unwrap(), std::slice::from_ref(&a));
    assert!(editor.state().dirty);
    editor.save(None).await.unwrap();
    assert_eq!((editor.state().test, editor.state().test_passes), (TestView::Idle, 1));

    editor.open(None, None).await.unwrap();
    editor.set_text(EditorField::User, "root".into());
    editor.set_auth(vec![AuthChoice::Agent]);
    editor.test();
    assert_eq!(fields(&editor), [EditorField::Host]);
    assert_eq!(editor.state().test, TestView::Idle);
    editor.set_text(EditorField::Host, "gamma.example".into());
    editor.test();
    passed(&rec, &editor, 2).await;
    let call = mock.last_trial().unwrap();
    assert_eq!((call.saved, call.draft.host.as_str()), (None, "gamma.example"));
    mock.fail_next(method::TEST_CONNECTION, BackendError::Unavailable);
    editor.test();
    assert_eq!(failed(&rec, &editor).await, "Not available");
    assert_eq!(editor.state().test_passes, 2);
}

#[tokio::test]
async fn changing_or_closing_the_form_cancels_a_running_test() {
    #[derive(Debug, PartialEq)]
    enum Action {
        Edit,
        Close,
        Save,
        Refresh,
    }
    use Action::*;
    for action in [Edit, Close, Save, Refresh] {
        let (app, mock, rec) = make(MockScenario::FirstRun).await;
        let (editor, a) = if action == Refresh {
            opened_with_password(&app, &mock).await
        } else {
            opened(&app, &mock, draft("alpha")).await
        };
        parked(&app, &mock, &rec, &editor).await;
        match action {
            Refresh => {
                editor.refresh_connection(a.id).await;
                assert_eq!(editor.state().test, TestView::Running, "{action:?}");
                mock.save_connection(Some(a.id), draft_of(&a), Some(a.edit_version), set("other"), SecretChange::Keep)
                    .await
                    .unwrap();
                editor.refresh_connection(a.id).await;
                let state = editor.state();
                assert!(state.has_password && !state.dirty, "{action:?}: {state:?}");
            }
            Edit => editor.set_text(EditorField::Notes, "x".into()),
            Close => editor.close(),
            Save => {
                within("the save", editor.save(None)).await.unwrap();
            }
        }
        assert_eq!(editor.state().test, TestView::Idle, "{action:?}");
        withdrawn(&app, &mock, &rec).await;
        let state = editor.state();
        if action != Save {
            assert_eq!((&state.test, state.test_passes), (&TestView::Idle, 0), "{action:?}");
        }
        if action == Edit {
            assert!(state.errors.is_empty(), "{action:?}: {state:?}");
            editor.test();
            passed(&rec, &editor, 1).await;
        }
    }
}

#[tokio::test]
async fn a_cancelled_test_cannot_touch_the_next_one() {
    let (app, mock, rec) = make(MockScenario::FirstRun).await;
    let (editor, _a) = opened(&app, &mock, draft("alpha")).await;
    let first = parked(&app, &mock, &rec, &editor).await;
    editor.cancel_test();
    assert_eq!(editor.state().test, TestView::Idle);
    mock.prompt_next(PromptStep::Password);
    editor.test();
    let prompts = app.prompts();
    until(&rec, "the first test dropped, only the second test's prompt", || {
        let pending = prompts.state().pending;
        pending.len() == 1 && pending[0].id != first.id && mock.dropped(method::TEST_CONNECTION) == 1
    })
    .await;
    assert_eq!(editor.state().test, TestView::Running);
    let second = prompts.state().pending[0].clone();
    assert_ne!(second.connection, first.connection);
    prompts.answer_password(second.id, Some("pw".into())).unwrap();
    passed(&rec, &editor, 1).await;
}

#[tokio::test]
async fn prompt_names_the_unsaved_connection() {
    let (app, mock, rec) = make(MockScenario::FirstRun).await;
    let prompts = app.prompts();
    let editor = app.editor();
    editor.open(None, None).await.unwrap();
    editor.set_text(EditorField::Name, "db".into());
    editor.set_text(EditorField::Host, "db.example".into());
    editor.set_text(EditorField::User, "root".into());
    editor.set_auth(vec![AuthChoice::Agent]);
    assert_eq!(parked(&app, &mock, &rec, &editor).await.name, "db");
    editor.set_text(EditorField::Name, String::new());
    until(&rec, "the prompt withdrawn", || prompts.state().pending.is_empty()).await;
    assert_eq!(parked(&app, &mock, &rec, &editor).await.name, "db.example");
    editor.cancel_test();
    until(&rec, "the prompt withdrawn", || prompts.state().pending.is_empty()).await;

    let (editor, a) = opened(&app, &mock, draft("alpha")).await;
    let prompt = parked(&app, &mock, &rec, &editor).await;
    assert_eq!(prompt.name, "alpha");
    assert_ne!(prompt.connection, a.id.to_string());
    prompts.answer_password(prompt.id, Some("pw".into())).unwrap();
    passed(&rec, &editor, 1).await;
    assert!(prompts.state().pending.iter().all(|p| p.name != "alpha"));
}

#[tokio::test]
async fn removing_trust_moves_pins_to_needs_trust_and_keeps_terminals() {
    for remove_jump in [false, true] {
        let (app, mock, _) = make(MockScenario::FirstRun).await;
        let hop = add(&mock, draft("jump")).await;
        let mut target = draft("target");
        target.jump.push(hop.id);
        let target = add(&mock, target).await;
        let p = if remove_jump { &hop } else { &target };
        let key = PublicKey::new(KeyData::Ed25519(Ed25519PublicKey([crate::backend::mock::PRESENTED; 32])), "");
        mock.add_host_key(
            Endpoint {
                host: p.host.clone(),
                port: p.port,
            },
            key.clone(),
        );
        let sessions = app.sessions();
        let session = sessions.connect(target.id.to_string());
        settle(&app).await;
        app.pins().pin(target.id.to_string()).await.unwrap();
        let editor = app.editor();
        editor.open(Some(p.id.to_string()), None).await.unwrap();
        assert_eq!(app.pins().state().rows[0].state, crate::pins::PinState::Live);
        editor.remove_host_key(fingerprint_of(&key)).await.unwrap();
        assert_eq!(app.pins().state().rows[0].state, crate::pins::PinState::NeedsTrust);
        assert_eq!(mock.pin_links()[0].stops(), 1);
        assert!(
            sessions
                .state()
                .sessions
                .iter()
                .any(|row| row.id == session && row.status == crate::sessions::SessionStatus::Connected)
        );
    }
}

#[test]
fn address_grammar() {
    use AddressIssue::*;
    for (input, user, host, port) in [
        ("ssh://ops@10.0.0.9:2222", Some("ops"), "10.0.0.9", Some("2222")),
        ("SSH://10.0.0.9", None, "10.0.0.9", None),
        ("deploy@203.0.113.26:2222", Some("deploy"), "203.0.113.26", Some("2222")),
        ("root@web.example", Some("root"), "web.example", None),
        ("web.example:22", None, "web.example", Some("22")),
        ("web.example", None, "web.example", None),
        ("a@[::1]:2200", Some("a"), "::1", Some("2200")),
        ("[::1]", None, "::1", None),
        ("fe80::1", None, "fe80::1", None),
        ("alice@corp.example@web.example", Some("alice@corp.example"), "web.example", None),
        ("", None, "", None),
        ("ssh://", None, "", None),
        ("user@", Some("user"), "", None),
        (":00000", None, "", Some("00000")),
        ("host:65536", None, "host", Some("65536")),
        ("::1:22", None, "::1:22", None),
        ("[::1\0suffix]", None, "::1\0suffix", None),
        ("host]", None, "host]", None),
    ] {
        assert_eq!(
            split_address(input.into()),
            EditorAddress::Parsed {
                user: user.map(String::from),
                host: host.into(),
                port: port.map(String::from)
            },
            "{input}"
        );
    }
    for (input, issue) in [
        ("ssh://ops:fake-pass-1@10.0.0.9:22", Password),
        ("ops:fake-pass-1@10.0.0.9", Password),
        ("ops:fake@pass@10.0.0.9", Password),
        ("@web.example", User),
        ("a@@web.example", User),
        ("@a@web.example", User),
        ("web.example:ssh", Port),
        ("web.example:", Port),
        ("[::1]:x", Port),
        ("[web.example]:22", Host),
        ("[::1]22", Host),
        ("a:b:c", Host),
        ("[::1]:", Port),
        ("[::1", Host),
        ("[]", Host),
        ("a:1:2", Host),
        ("x:１２", Port),
    ] {
        assert_eq!(split_address(input.into()), EditorAddress::Invalid { issue }, "{input}");
    }
}

#[test]
fn editor_offers_three_auth_kinds() {
    use AuthChoice::*;
    let plain = Uuid::nil().to_string();
    let kind = editor_auth_kind;
    assert_eq!(kind(vec![Password]), Some(AuthKind::Password));
    assert_eq!(kind(vec![Key { id: plain }]), Some(AuthKind::Key));
    assert_eq!(kind(vec![Agent]), Some(AuthKind::Agent));
    for auth in [vec![], vec![Password, Agent], vec![KeyboardInteractive], vec![AgentPath { path: "/a".into() }]] {
        assert_eq!(kind(auth), None);
    }
}

#[test]
fn a_refused_field_names_its_page_and_mode() {
    use EditorField::*;
    use EditorSection as S;
    for (fields, expected) in [
        (vec![], None),
        (vec![Form], None),
        (vec![Host], Some((S::Basic, Host, false))),
        (vec![Auth, Port, User], Some((S::Basic, Port, false))),
        (vec![Form, Auth], Some((S::Auth, Auth, false))),
        (vec![Tags], Some((S::Basic, Tags, true))),
        (vec![Startup, Proxy], Some((S::Network, Proxy, true))),
        (vec![Notes, Host], Some((S::Basic, Host, true))),
        (vec![Notes, Encoding], Some((S::Session, Encoding, true))),
        (vec![Keepalive], Some((S::Session, Keepalive, true))),
    ] {
        let expected = expected.map(|(section, field, advanced)| EditorReveal { section, field, advanced });
        assert_eq!(editor_reveal(&fields), expected, "{fields:?}");
    }
}

#[tokio::test]
async fn pages_count_what_a_connection_holds() {
    let (app, mock, _rec) = make(MockScenario::Showcase).await;
    let editor = app.editor();
    let mut most = [0; 8];
    for connection in mock.connections().await.unwrap() {
        editor.open(Some(connection.id.to_string()), None).await.unwrap();
        let state = editor.state();
        let counts: Vec<u32> = state.pages.iter().map(|page| page.count).collect();
        let held = [0, state.auth.len(), state.jump.len(), 0, 0, state.host_keys.len(), state.deployments.len(), 0];
        assert_eq!(counts, held.map(|n| n as u32));
        most = std::array::from_fn(|i| most[i].max(counts[i]));
        editor.close();
    }
    assert!([1, 2, 5, 6].iter().all(|i| most[*i] > 0), "{most:?}");
    let pages = editor.state().pages;
    assert_eq!(
        pages.iter().map(|page| (page.section, &*page.title)).collect::<Vec<_>>(),
        [
            (EditorSection::Basic, "Basic Information"),
            (EditorSection::Auth, "Login Method"),
            (EditorSection::Network, "Network"),
            (EditorSection::Session, "Session"),
            (EditorSection::Forwards, "Port Forwarding"),
            (EditorSection::HostKeys, "Host Verification"),
            (EditorSection::Deployments, "Deployments"),
            (EditorSection::Notes, "Notes"),
        ]
    );
}

#[tokio::test]
async fn only_settings_missing_from_simple_mode_require_advanced() {
    use AuthChoice::*;
    let (app, _mock, _rec) = make(MockScenario::Showcase).await;
    let editor = app.editor();
    editor.open(None, None).await.unwrap();
    let mut base = editor.state();
    base.auth = vec![Password];
    base.name = "n".into();
    assert!(!editor_needs_advanced(&base));
    assert!(!editor_needs_advanced(&EditorSnapshot { auth: vec![], ..base.clone() }));
    let changes: [fn(&mut EditorSnapshot); 13] = [
        |s| s.auth = vec![Password, Agent],
        |s| s.auth = vec![KeyboardInteractive],
        |s| s.auth = vec![AgentPath { path: "/tmp/a".into() }],
        |s| s.jump = vec!["j".into()],
        |s| {
            s.proxy = Some(ProxyInput {
                kind: ProxyKindInput::Socks5,
                host: "h".into(),
                port: "1".into(),
                user: String::new(),
            })
        },
        |s| s.tags = vec!["t".into()],
        |s| s.notes = "n".into(),
        |s| s.startup = "top".into(),
        |s| s.forward_agent = true,
        |s| s.shell_integration = true,
        |s| s.keep = true,
        |s| s.keepalive = "60".into(),
        |s| s.encoding = "gb18030".into(),
    ];
    for change in changes {
        let mut snapshot = base.clone();
        change(&mut snapshot);
        assert!(editor_needs_advanced(&snapshot));
    }
}

#[tokio::test]
async fn explicit_password_removal_needs_no_confirmation() {
    let (app, mock, _) = make(MockScenario::FirstRun).await;
    let mut d = draft("web");
    d.proxy = Some(proxy("proxy.example"));
    let saved = mock.save_connection(None, d, None, set("pw"), set("proxy")).await.unwrap();
    let editor = app.editor();
    editor.open(Some(saved.id.to_string()), None).await.unwrap();
    editor.set_password(Some(String::new()));
    editor.set_proxy_password(Some(String::new()));
    let s = editor.state();
    assert!(!s.has_password && !s.has_proxy_password && s.clear_message.is_none());
}

#[tokio::test]
async fn a_newer_version_drops_a_pending_password_removal() {
    let (app, mock, _) = make(MockScenario::FirstRun).await;
    let mut d = draft("web");
    d.proxy = Some(proxy("proxy.example"));
    let saved = mock.save_connection(None, d, None, set("pw"), set("proxy")).await.unwrap();
    let editor = app.editor();
    editor.open(Some(saved.id.to_string()), None).await.unwrap();
    let clear = || {
        editor.set_password(Some(String::new()));
        editor.set_proxy_password(Some(String::new()));
    };
    let present = || (editor.state().has_password, editor.state().has_proxy_password);
    clear();
    editor.refresh_open().await;
    assert_eq!((present(), fields(&editor)), ((false, false), vec![]), "the same version keeps the edit");

    mock.save_connection(Some(saved.id), draft_of(&saved), Some(saved.edit_version), set("newer"), set("newer"))
        .await
        .unwrap();
    assert!(editor.save(None).await.is_err());
    assert_eq!(present(), (true, true));
    let errors: Vec<_> = editor.state().errors.into_iter().map(|error| error.message).collect();
    assert_eq!(
        errors,
        [
            "The settings of this host were changed elsewhere",
            "Changed elsewhere, password removal undone",
            "Changed elsewhere, proxy password removal undone"
        ]
    );
    clear();
    assert_eq!(fields(&editor), [EditorField::Form]);

    let gate = mock.gate(method::SAVE_CONNECTION, 4);
    editor.set_text(EditorField::Notes, "n".into());
    let saving = spawn_save(&editor);
    gate.entered().await;
    clear();
    gate.release();
    saving.await.unwrap().unwrap();
    assert_eq!(
        (present(), fields(&editor)),
        ((false, false), vec![]),
        "the editor's own save is not a newer version"
    );
}

#[test]
fn chip_input_trims_line_breaks() {
    assert_eq!(editor_tags(" one\n,\r\n,\ttwo ".into()), ["one", "two"]);
}
