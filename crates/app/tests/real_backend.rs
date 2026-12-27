//! Real backend integration tests use temporary data and home directories, memory key stores,
//! an in-process SSH server and bounded waits. A forked PTY child can inherit the directory
//! lock until exec, so `relock` retries briefly even after release. A session shows that it has
//! connected a moment before its files can be reached, so `send` tries again until then. Keep the
//! process fixture on queued exec replies and the procfs alias so the collector needs no exec
//! channel.
//!
//! shortcut: the forward's port comes from binding `127.0.0.1:0` and closing it, so another process
//! can take it before the forward binds; pass the listener itself once core accepts one.

mod support;
use support::*;

use rokan_app::app::{App, AppError, BootState};
#[cfg(not(windows))]
use rokan_app::app::{BootScreen, Inspected};
use rokan_app::backend::real::{RealBackend, RealConfig};
use rokan_app::backend::{Backend, BackendError, ImportSource, OpenState};
use rokan_app::editor::{AuthChoice, EditorField, TestView};
use rokan_app::files::FilesStatus;
use rokan_app::forwards::{ForwardInput, ForwardKindView, ForwardState};
use rokan_app::prompts::PromptKind;
use rokan_app::sessions::SessionStatus;
#[cfg(all(unix, feature = "local-terminal"))]
use rokan_app::settings::LocalShell;
use rokan_app::transfers::{ConflictChoice, TransferDirection, TransferEnd, TransferState, Transfers};
use rokan_core::collect::{COMMAND, PROCESS_SCRIPT, Signal, Signalled, kill_script};
use rokan_core::connections::{AuthRef, ConnectionDraft, ConnectionProfile, SecretChange};
use rokan_core::datadir::DataDirError;
use rokan_core::forwards::{ForwardDraft, ForwardKind};
use rokan_core::import::{Action, Incomplete, KeyProblem, KeyState};
use rokan_core::keystore::{KeyStore, KeyStoreError};
#[cfg(feature = "mock")]
use rokan_core::ssh::Endpoint;
use rokan_core::ssh::{Direction, FileError, Kind, ManagerError, SessionEvent, TransferRequest, TrustKind, TrustState};
use rokan_ssh_testkit::{ExecAnswers, ServerConfig, SftpConfig, TestServer, ed25519_key};
#[cfg(all(unix, feature = "local-terminal"))]
use rokan_term::session::TermEvent;
use ssh_key::{HashAlg, LineEnding, PublicKey};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant, SystemTime};
#[cfg(feature = "mock")]
use tempfile::TempDir;
use tokio::runtime::Handle;
use tokio::sync::mpsc::unbounded_channel;
use uuid::Uuid;
use zeroize::Zeroizing;

const LONG: Duration = Duration::from_secs(30);

async fn shutdown_with_timeout(app: Arc<App>) {
    let closing = tokio::task::spawn_blocking(move || app.shutdown());
    tokio::time::timeout(LONG, closing).await.expect("shutdown took over 30 s").unwrap();
}

async fn trust_server(backend: &RealBackend, profile: &ConnectionProfile, server: &TestServer) {
    backend
        .resolve_host_key(profile.id, profile.revision, endpoint(server.port()), host_key(), TrustKind::Unknown, vec![])
        .await
        .unwrap();
}

async fn relock(backend: &RealBackend) {
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        match backend.lock_data_dir().await {
            Err(BackendError::DataDir(DataDirError::Locked)) if Instant::now() < deadline => tokio::time::sleep(Duration::from_millis(10)).await,
            result => return result.unwrap(),
        }
    }
}

fn fingerprint(key: &PublicKey) -> String {
    key.fingerprint(HashAlg::Sha256).to_string()
}

#[tokio::test]
async fn crud_and_bulk_edits_apply_once_per_connection() {
    let env = Env::new();
    let backend = env.ready().await;
    let group = backend.create_group(None, "prod".into()).await.unwrap();
    let mut new = draft("web", "web.example", 22, vec![AuthRef::Password]);
    new.tags = vec!["blue".into()];
    new.group = Some(group.id);
    let profile = create(&backend, new, secret("pw")).await;
    assert_eq!(profile.tags, ["blue"]);
    assert_eq!(profile.group, Some(group.id));
    assert!(backend.has_password(profile.id).await.unwrap());
    assert!(!backend.has_proxy_password(profile.id).await.unwrap());
    assert_eq!(backend.groups().await.unwrap(), [group]);

    backend.set_favorite(vec![profile.id], true).await.unwrap();
    backend.set_tags(profile.id, vec!["green".into()]).await.unwrap();
    backend.move_connections(vec![profile.id], None).await.unwrap();
    backend.touch_connection(profile.id, 1_796_000_000).await.unwrap();
    let read = backend.connection(profile.id).await.unwrap().unwrap();
    assert!(read.favorite);
    assert_eq!(read.tags, ["green"]);
    assert_eq!(read.group, None);
    assert_eq!(read.last_used_at, Some(1_796_000_000));
    assert!(backend.has_password(profile.id).await.unwrap());
    assert_eq!(backend.connections().await.unwrap(), [read]);

    let key = backend.generate_key("laptop".into()).await.unwrap();
    assert_eq!(backend.rename_key(key.id, "desk".into()).await.unwrap().name, "desk");
    assert_eq!(backend.keys().await.unwrap().len(), 1);
    backend.delete_key(key.id).await.unwrap();

    backend.delete_connection(profile.id).await.unwrap();
    assert_eq!(backend.connection(profile.id).await.unwrap(), None);

    assert!(backend.load_settings().await.unwrap().is_none());
    backend.save_settings(br#"{"format":1}"#.to_vec()).await.unwrap();
    assert_eq!(backend.load_settings().await.unwrap().unwrap(), br#"{"format":1}"#);

    let a = create(&backend, draft("a", "a.example", 22, vec![AuthRef::Password]), SecretChange::Keep).await;
    let b = create(&backend, draft("b", "b.example", 22, vec![AuthRef::Password]), SecretChange::Keep).await;
    backend.set_favorite(vec![a.id, b.id, a.id], true).await.unwrap();
    backend.move_connections(vec![b.id, b.id], None).await.unwrap();
    let all = backend.connections().await.unwrap();
    assert!(all.iter().all(|profile| profile.favorite), "{all:?}");
    assert_eq!(backend.connection(a.id).await.unwrap().unwrap().edit_version, a.edit_version + 1);
}

#[tokio::test]
async fn exclusive_data_directory_passes_to_the_second_backend_only_after_release() {
    let env = Env::new();
    let first = env.backend();
    assert!(matches!(first.connections().await, Err(BackendError::Unavailable)));
    first.lock_data_dir().await.unwrap();
    first.lock_data_dir().await.unwrap();
    let second = env.backend();
    assert!(matches!(second.lock_data_dir().await, Err(BackendError::DataDir(DataDirError::Locked))));
    assert!(matches!(second.load_settings().await, Err(BackendError::Unavailable)));
    assert!(
        matches!(first.open_vault(Arc::new(NoPrompts)).await.unwrap(), OpenState::Ready { locked: false, .. }),
        "first vault open"
    );
    first.release();
    assert!(matches!(first.connections().await, Err(BackendError::Unavailable)));
    assert!(matches!(first.save_settings(br#"{"format":1}"#.to_vec()).await, Err(BackendError::Unavailable)));
    assert!(matches!(first.lock_data_dir().await, Err(BackendError::Unavailable)));

    relock(&second).await;
    assert!(matches!(
        second.open_vault(Arc::new(NoPrompts)).await.unwrap(),
        OpenState::Ready { locked: false, .. }
    ));
    assert!(second.connections().await.unwrap().is_empty());
}

#[tokio::test]
async fn root_missing_then_reset() {
    let env = Env::new();
    let backend = env.ready().await;
    let profile = create(&backend, draft("web", "web.example", 22, vec![AuthRef::Password]), secret("pw")).await;
    backend.save_cloud_session(Some(Zeroizing::new("session".into()))).await.unwrap();
    drop(backend);
    env.keystore.delete().unwrap();

    let backend = env.backend();
    relock(&backend).await;
    assert!(matches!(backend.open_vault(Arc::new(NoPrompts)).await.unwrap(), OpenState::RootMissing { .. }));
    assert!(matches!(backend.connections().await, Err(BackendError::Unavailable)));
    backend.reset_orphaned(None).await.unwrap();
    assert!(backend.cloud_session().await.unwrap().is_none());
    assert_eq!(backend.connection(profile.id).await.unwrap().unwrap().name, "web");
    assert!(!backend.has_password(profile.id).await.unwrap());
}

#[tokio::test(flavor = "multi_thread")]
async fn resolve_host_key_via_backend() {
    let env = Env::new();
    let backend = env.ready().await;
    let server = TestServer::start(ServerConfig::default()).await;
    let profile = create(&backend, draft("ssh", "127.0.0.1", server.port(), vec![AuthRef::Password]), secret("secret")).await;
    let other = ed25519_key(0xB0).public_key().clone();
    let trust = |key: PublicKey, seen, shown| backend.resolve_host_key(profile.id, profile.revision, endpoint(server.port()), key, seen, shown);
    trust(other.clone(), TrustKind::Unknown, vec![]).await.unwrap();

    let (term, outbound, _events) = terminal();
    let error = backend
        .open_ssh_terminal(profile.id, Uuid::from_u128(7), None, None, (term, outbound), Box::new(|_| {}))
        .await
        .err()
        .expect("open with a mismatched host key");
    let BackendError::Manager(ManagerError::HostKey {
        state: TrustState::Mismatch { .. },
        key,
        revision,
        ..
    }) = error
    else {
        panic!("{error:?}");
    };
    assert_eq!(revision, profile.revision);
    assert_eq!(key.key_data(), host_key().key_data());
    assert!(trust(*key.clone(), TrustKind::Mismatch, vec![]).await.is_err());
    trust(*key, TrustKind::Mismatch, vec![fingerprint(&other)]).await.unwrap();
    let trusted = backend.trusted_host_keys(endpoint(server.port())).await.unwrap();
    assert!(matches!(&trusted[..], [only] if only.key_data() == host_key().key_data()), "{trusted:?}");

    let (term, outbound, _events) = terminal();
    let link = backend
        .open_ssh_terminal(profile.id, Uuid::from_u128(7), None, None, (term, outbound), Box::new(|_| {}))
        .await
        .unwrap();
    close(link).await;
    backend.remove_host_key(endpoint(server.port()), trusted[0].clone()).await.unwrap();
    assert!(backend.trusted_host_keys(endpoint(server.port())).await.unwrap().is_empty());
}

mod sessions {
    use super::*;

    #[tokio::test(flavor = "multi_thread")]
    async fn connect_with_types_startup_once_after_startup() {
        let (_env, backend, app) = booted_real().await;
        let server = TestServer::start(ServerConfig {
            shell: "hold".into(),
            exec_answers: Some(ExecAnswers::new()),
            ..Default::default()
        })
        .await;
        let mut profile = draft("ssh", "127.0.0.1", server.port(), vec![AuthRef::Password]);
        profile.options.startup = "first".into();
        let profile = create(&backend, profile, secret("secret")).await;
        trust_server(&backend, &profile, &server).await;
        let sessions = app.sessions();
        let id = sessions.connect_with(profile.id.to_string(), Some("second".into()), None);
        let terminal = sessions.terminal(&id).unwrap();
        assert!(terminal.text("queued"));
        until("queued input", WAIT, || server.inputs().first().is_some_and(|input| input.ends_with(b"queued"))).await;
        assert_eq!(server.inputs()[0], b"first\rsecond\rqueued");
        server.disconnect_all("reconnect").await;
        until("new shell", WAIT, || sessions.state().sessions[0].epoch == 2).await;
        assert!(terminal.text("again"));
        until("input after reconnect", WAIT, || {
            server.inputs().get(1).is_some_and(|input| input.ends_with(b"again"))
        })
        .await;
        assert_eq!(server.inputs()[1], b"first\ragain");
        tokio::task::spawn_blocking(move || app.shutdown()).await.unwrap();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ssh_terminal_roundtrip() {
    let env = Env::new();
    let backend = env.ready().await;
    let user_key = ed25519_key(0x11);
    let server = TestServer::start(ServerConfig {
        authorized_keys: vec![user_key.public_key().clone()],
        ..ServerConfig::default()
    })
    .await;
    let text = Zeroizing::new(user_key.to_openssh(LineEnding::LF).unwrap().to_string());
    let key = backend.import_key("user".into(), text, None).await.unwrap();
    let profile = create(
        &backend,
        draft("ssh", "127.0.0.1", server.port(), vec![AuthRef::Key(key.id)]),
        SecretChange::Keep,
    )
    .await;
    trust_server(&backend, &profile, &server).await;

    let (term, outbound, _events) = terminal();
    let link = backend
        .open_ssh_terminal(profile.id, Uuid::from_u128(7), None, None, (term.clone(), outbound), Box::new(|_| {}))
        .await
        .unwrap();
    assert!(term.text("rokan-probe-1"));
    let probe = b"rokan-probe-1".as_slice();
    until("probe at the server", WAIT, || {
        server.inputs().first().is_some_and(|input| input.windows(probe.len()).any(|w| w == probe))
    })
    .await;
    until("probe echoed", WAIT, || screen(&term).contains("rokan-probe-1")).await;
    close(link).await;
    until("client close", WAIT, || server.client_closes().len() == 1).await;
}

#[tokio::test]
async fn import_ssh_config() {
    let env = Env::new();
    let config = write_config(
        env.home.path(),
        "Host alpha\n  HostName 10.0.0.1\n  User root\n\nHost beta\n  HostName 10.0.0.2\n  User root\n",
    );
    let backend = env.ready().await;
    let sources = backend.import_sources().await.unwrap();
    assert!(sources.iter().any(|probe| probe.path.as_deref() == Some(config.as_path()) && probe.exists));
    let batch = Arc::new(backend.read_import(ImportSource::SshConfig { config }).await.unwrap());
    let preview = backend.preview_import(batch.clone()).await.unwrap();
    assert_eq!(preview.items.len(), 2);
    assert!(preview.items.iter().all(|item| item.default_action == Action::Create), "{preview:?}");
    let report = backend.commit_import(batch, choices(&preview, None)).await.unwrap();
    assert_eq!(report.created.len(), 2);
    assert_eq!(backend.connections().await.unwrap().len(), 2);
}

#[tokio::test]
async fn import_without_local_user_unknown() {
    let env = Env::new();
    let config = write_config(env.home.path(), "Host alpha\n  HostName 10.0.0.1\n");
    for local_user in [None, Some(String::new())] {
        let backend = RealBackend::new(RealConfig { local_user, ..env.config() }, Handle::current());
        relock(&backend).await;
        backend.open_vault(Arc::new(NoPrompts)).await.unwrap();
        let read = backend.read_import(ImportSource::SshConfig { config: config.clone() }).await;
        assert!(matches!(read, Err(BackendError::LocalUserUnknown)));
    }
}

#[tokio::test]
async fn unpolled_lifecycle_futures_change_nothing() {
    let env = Env::new();
    let backend = env.backend();
    drop(backend.lock_data_dir());
    backend.lock_data_dir().await.unwrap();
    drop(backend.open_vault(Arc::new(NoPrompts)));
    assert!(matches!(
        backend.open_vault(Arc::new(NoPrompts)).await.unwrap(),
        OpenState::Ready { locked: false, .. }
    ));
    drop(backend.reset_orphaned(None));
    assert!(backend.connections().await.unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn concurrent_settings_writes_each_succeed() {
    let env = Env::new();
    let backend = env.backend();
    backend.lock_data_dir().await.unwrap();
    let values: Vec<Vec<u8>> = (0..16)
        .map(|n| format!(r#"{{"format":1,"n":{n},"pad":"{}"}}"#, "x".repeat(4096 * n)).into_bytes())
        .collect();
    let saves: Vec<_> = values
        .iter()
        .map(|bytes| {
            let (backend, bytes) = (backend.clone(), bytes.clone());
            tokio::spawn(async move { backend.save_settings(bytes).await })
        })
        .collect();
    for save in saves {
        save.await.unwrap().unwrap();
    }
    let stored = backend.load_settings().await.unwrap().unwrap();
    assert!(values.contains(&stored));
}

#[tokio::test]
async fn unreadable_theme_listed_without_bytes() {
    use std::os::unix::fs::PermissionsExt;
    let env = Env::new();
    let themes = env.data.path().join("themes");
    fs::create_dir(&themes).unwrap();
    fs::write(themes.join("good.json"), br#"{"format":1,"name":"Good"}"#).unwrap();
    let locked = themes.join("locked.json");
    fs::write(&locked, b"{}").unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
    let locked_readable = match fs::read(&locked) {
        Ok(_) => true,
        Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied => false,
        Err(err) => panic!("could not probe locked.json: {err}"),
    };
    let backend = env.backend();
    backend.lock_data_dir().await.unwrap();
    let listed = backend.user_themes().await.unwrap();
    let found: Vec<_> = listed.iter().map(|theme| (theme.name.as_str(), theme.bytes.is_some())).collect();
    assert_eq!(found, [("good", true), ("locked", locked_readable)]);
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o644)).unwrap();

    fs::remove_dir_all(&themes).unwrap();
    fs::write(&themes, b"not a directory").unwrap();
    assert!(matches!(backend.user_themes().await, Err(BackendError::ThemesUnreadable(path)) if path == themes));
}

#[tokio::test]
async fn plugin_files_are_replaced_listed_and_deleted_below_their_directory() {
    let env = Env::new();
    let backend = env.backend();
    backend.lock_data_dir().await.unwrap();
    assert_eq!(backend.plugin_files().await.unwrap(), []);
    let (a, b) = ("local/file/a.tar.gz".to_owned(), "local/official/b.tar.gz".to_owned());
    for (name, bytes) in [(&a, "old"), (&a, "new"), (&b, "b")] {
        backend.save_plugin_file(name.clone(), Some(bytes.into())).await.unwrap();
    }
    let mut files = backend.plugin_files().await.unwrap();
    files.sort();
    assert_eq!(files, [(a.clone(), b"new".to_vec()), (b.clone(), b"b".to_vec())]);
    for _ in 0..2 {
        backend.save_plugin_file(a.clone(), None).await.unwrap();
    }
    assert_eq!(backend.plugin_files().await.unwrap(), [(b, b"b".to_vec())]);
}

#[tokio::test(flavor = "multi_thread")]
async fn keystore_failure_unlocks_the_data_dir() {
    let env = Env::new();
    let backend = RealBackend::new(
        RealConfig {
            keystore: Err(KeyStoreError::Unavailable("no keychain".into())),
            ..env.config()
        },
        Handle::current(),
    );
    let app = App::with_backend(backend.clone(), Arc::new(Quiet), Handle::current());
    app.start(system());
    until("boot finished", WAIT, || app.state().boot != BootState::Starting).await;
    assert!(matches!(app.state().boot, BootState::KeyStoreUnavailable { .. }));
    assert!(matches!(backend.save_settings(b"{}".to_vec()).await, Err(BackendError::Unavailable)));
    relock(&env.backend()).await;
}

#[cfg(not(windows))]
struct SlowKeyStore {
    store: Arc<dyn KeyStore>,
    creates: bool,
    answers: std::sync::Mutex<std::sync::mpsc::Receiver<Result<(), KeyStoreError>>>,
}

#[cfg(not(windows))]
impl SlowKeyStore {
    fn ask(&self) -> Result<(), KeyStoreError> {
        self.answers.lock().unwrap().recv().unwrap_or(Ok(()))
    }
}

#[cfg(not(windows))]
impl KeyStore for SlowKeyStore {
    fn load(&self) -> Result<Option<Vec<u8>>, KeyStoreError> {
        if !self.creates {
            self.ask()?;
        }
        self.store.load()
    }

    fn create(&self, bytes: &[u8]) -> Result<(), KeyStoreError> {
        if self.creates {
            self.ask()?;
        }
        self.store.create(bytes)
    }

    fn replace(&self, expected: &[u8], bytes: &[u8]) -> Result<(), KeyStoreError> {
        self.store.replace(expected, bytes)
    }

    fn delete(&self) -> Result<(), KeyStoreError> {
        self.store.delete()
    }
}

#[cfg(not(windows))]
fn slow(store: Arc<dyn KeyStore>, creates: bool) -> (Arc<SlowKeyStore>, std::sync::mpsc::Sender<Result<(), KeyStoreError>>) {
    let (answer, answers) = std::sync::mpsc::channel();
    let answers = std::sync::Mutex::new(answers);
    (Arc::new(SlowKeyStore { store, creates, answers }), answer)
}

#[cfg(not(windows))]
#[tokio::test(flavor = "multi_thread")]
async fn a_keychain_prompt_shows_while_the_read_waits() {
    let env = Env::new();
    let (keystore, answer) = slow(env.keystore.clone(), false);
    let config = RealConfig {
        keystore: Ok(keystore),
        ..env.config()
    };
    let app = App::with_backend(RealBackend::new(config, Handle::current()), Arc::new(Quiet), Handle::current());
    let began = Instant::now();
    app.start(system());
    until("the prompt", WAIT, || app.state().screen != BootScreen::Starting).await;
    assert!(began.elapsed() >= Duration::from_millis(500));
    assert_eq!((app.state().screen, app.state().boot), (BootScreen::KeyStoreWaiting, BootState::Starting));

    answer.send(Err(KeyStoreError::Rejected("denied".into()))).unwrap();
    until("the denial", WAIT, || app.state().boot != BootState::Starting).await;
    let denied = app.state().screen;
    assert!(matches!(denied, BootScreen::Problem(BootState::KeyStoreDenied { .. })));

    let retry = tokio::spawn({
        let app = app.clone();
        async move { app.retry().await }
    });
    until("the retry", WAIT, || app.state().boot == BootState::Starting).await;
    assert_eq!(app.state().screen, denied);
    until("the second prompt", WAIT, || app.state().screen == BootScreen::KeyStoreWaiting).await;
    drop(answer);
    retry.await.unwrap().unwrap();
    assert_eq!((app.state().screen, app.state().boot), (BootScreen::Welcome, BootState::Ready));
    shutdown_with_timeout(app).await;
}

#[cfg(not(windows))]
#[tokio::test(flavor = "multi_thread")]
async fn a_keychain_prompt_shows_while_a_restore_finishes() {
    let (other, env) = (Env::new(), Env::new());
    let source = booted(other.backend()).await;
    let file = other.home.path().join("a.rokanbackup").to_str().unwrap().to_owned();
    source.export_backup(file.clone(), None).await.unwrap();
    let words = source.recovery_words(None).await.unwrap().words;
    shutdown_with_timeout(source).await;
    let first = booted(env.backend()).await;
    let Ok(Inspected::Ready { token, .. }) = first.inspect_backup(file, None, Some(words)).await else {
        panic!("the backup was refused");
    };
    first.restore_backup(token).await.unwrap();
    shutdown_with_timeout(first).await;

    let (restore_item, answer) = slow(env.restore_item.clone(), false);
    let config = RealConfig {
        restore_item: Ok(restore_item),
        ..env.config()
    };
    let app = App::with_backend(RealBackend::new(config, Handle::current()), Arc::new(Quiet), Handle::current());
    app.start(system());
    until("the prompt", WAIT, || app.state().screen != BootScreen::Starting).await;
    assert_eq!(app.state().screen, BootScreen::KeyStoreWaiting);
    drop(answer);
    until("boot finished", WAIT, || app.state().boot != BootState::Starting).await;
    assert_eq!(app.state().boot, BootState::Ready);
    shutdown_with_timeout(app).await;
}

#[cfg(not(windows))]
#[tokio::test(flavor = "multi_thread")]
async fn a_first_start_shows_the_prompt_and_can_be_closed_during_it() {
    for creates in [true, false] {
        let env = Env::new();
        let (keystore, answer) = slow(env.keystore.clone(), creates);
        let config = RealConfig {
            keystore: Ok(keystore),
            ..env.config()
        };
        let app = App::with_backend(RealBackend::new(config, Handle::current()), Arc::new(Quiet), Handle::current());
        app.start(system());
        until("the prompt", WAIT, || app.state().screen != BootScreen::Starting).await;
        assert_eq!(app.state().screen, BootScreen::KeyStoreWaiting);
        let closing = tokio::task::spawn_blocking(move || app.shutdown());
        tokio::time::timeout(Duration::from_secs(5), closing)
            .await
            .expect("shutdown waits for the prompt")
            .unwrap();
        drop(answer);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn unlistable_themes_never_fail_boot() {
    let env = Env::new();
    fs::write(env.data.path().join("settings.json"), br#"{"format":1,"ui_scale":120,"theme":"mine"}"#).unwrap();
    let themes = env.data.path().join("themes");
    fs::write(&themes, b"not a directory").unwrap();
    let app = App::with_backend(env.backend(), Arc::new(Quiet), Handle::current());
    app.start(system());
    until("boot finished", WAIT, || app.state().boot != BootState::Starting).await;
    assert_eq!(app.state().boot, BootState::Ready);
    let settings = app.settings().state();
    assert_eq!((settings.ui_scale, settings.theme.as_str()), (120, "mine"));
    assert_eq!(settings.themes.iter().map(|theme| theme.name.as_str()).collect::<Vec<_>>(), ["dark"]);
    assert_eq!(
        settings.themes_error,
        Some(format!(
            "Themes folder {} could not be read, only the builtin theme is available",
            themes.display()
        ))
    );
}

#[tokio::test]
async fn import_encrypted_key() {
    let home = tempfile::tempdir().unwrap();
    let key = ed25519_key(0x33);
    let fingerprint = key.fingerprint(HashAlg::Sha256).to_string();
    let path = home.path().join("id_locked");
    let encrypted = key.encrypt(&mut ssh_key::getrandom::SysRng, "test-pass").unwrap();
    fs::write(&path, encrypted.to_openssh(LineEnding::LF).unwrap().as_bytes()).unwrap();
    let config = write_config(
        home.path(),
        &format!(
            "Host locked\n  HostName 10.0.0.3\n  User root\n  IdentitiesOnly yes\n  IdentityFile {}\n",
            path.display()
        ),
    );

    for (passphrase, imported) in [("test-pass", true), ("wrong", false)] {
        let env = Env::new();
        let backend = env.ready().await;
        let batch = Arc::new(backend.read_import(ImportSource::SshConfig { config: config.clone() }).await.unwrap());
        let preview = backend.preview_import(batch.clone()).await.unwrap();
        assert!(matches!(&preview.keys[..], [k] if matches!(&k.state, KeyState::Importable { encrypted: true, fingerprint: f } if *f == fingerprint)));
        let report = backend.commit_import(batch, choices(&preview, Some(passphrase))).await.unwrap();
        let profile = backend.connection(report.created[0].1).await.unwrap().unwrap();
        let unusable = Incomplete::KeyUnusable {
            path: path.display().to_string(),
            problem: KeyProblem::BadPassphrase,
        };
        if imported {
            assert_eq!(report.keys_imported.len(), 1, "{report:?}");
            assert!(report.incomplete.is_empty() && profile.incomplete.is_empty(), "{profile:?}");
        } else {
            assert!(report.keys_imported.is_empty());
            assert_eq!(report.incomplete, [0]);
            assert!(profile.incomplete.contains(&unusable), "{profile:?}");
        }
    }
}

#[cfg(all(unix, feature = "local-terminal"))]
#[tokio::test(flavor = "multi_thread")]
async fn local_terminal_exit_and_close() {
    let env = Env::new();
    let backend = env.ready().await;
    let (term, outbound, mut events) = terminal();
    let link = backend.open_local_terminal(term.clone(), outbound, LocalShell::Auto).await.unwrap();
    assert!(term.text("exit 3\n"));
    let exit = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            match events.recv().await {
                Some(TermEvent::ChildExit(code)) => return code,
                Some(_) => {}
                None => panic!("terminal events ended"),
            }
        }
    })
    .await
    .expect("no ChildExit within 3 s");
    assert_eq!(exit, Some(3));
    close(link).await;

    let (term, outbound, _events) = terminal();
    let link = backend.open_local_terminal(term.clone(), outbound, LocalShell::Auto).await.unwrap();
    assert!(term.text("echo ready\n"));
    close(link).await;
    assert!(!term.text("late"));
}

#[cfg(all(unix, feature = "local-terminal"))]
#[tokio::test(flavor = "multi_thread")]
async fn dropped_local_open_cleans_up() {
    use std::process::{Command, Stdio};
    use std::task::{Context, Waker};

    async fn wait_pid(file: &Path) -> String {
        until("pid file", WAIT, || fs::read_to_string(file).is_ok_and(|pid| pid.ends_with('\n'))).await;
        fs::read_to_string(file).unwrap().trim().to_owned()
    }

    async fn gone(pid: &str) {
        let alive = || Command::new("kill").args(["-0", pid]).stderr(Stdio::null()).status().unwrap().success();
        until("shell exit", Duration::from_secs(5), || !alive()).await;
    }

    let mut env = Env::new();
    let pid_file = env.home.path().join("pid");
    env.shell_args = vec!["-c".into(), format!("echo $$ > {}; exec sleep 30", pid_file.display())];
    let backend = env.ready().await;

    let (term, outbound, _events) = terminal();
    let mut open = backend.open_local_terminal(term, outbound, LocalShell::Auto);
    assert!(open.as_mut().poll(&mut Context::from_waker(Waker::noop())).is_pending());
    let pid = wait_pid(&pid_file).await;
    drop(open);
    gone(&pid).await;

    fs::remove_file(&pid_file).unwrap();
    let (term, outbound, _events) = terminal();
    let link = backend.open_local_terminal(term, outbound, LocalShell::Auto).await.unwrap();
    let pid = wait_pid(&pid_file).await;
    drop(link);
    gone(&pid).await;
}

mod probe {
    use rokan_app::ai::{EnvSource, InstallResult, SecretGrant};
    use rokan_app::app::{RootAccess, RootChangeOutcome};
    use rokan_app::backend::ServerStatus;
    use rokan_app::backend::{CountedSecret, EnvRead, GrantedKey, SecretValues};
    use rokan_app::costs::lookup::{Fault, Found};
    use rokan_core::costs::{Cost, CostEntry};
    use rokan_core::platform_secrets::SecretDraft;
    use rokan_core::{access, audit};

    use rokan_app::backend::real::RealBackend;
    use rokan_app::backend::{
        AgentFault, AgentInfo, BResult, Backend, BoxFuture, FilesLink, ForwardLink, ImportSource, Inspection, Keep, KeychainWrite, LocalEntry, MonitorError,
        MonitorLink, OpenState, PinLink, PluginFile, SessionEvents, SourceProbe, TerminalLink, ThemeFile, TransferEvents, TransferLink,
    };
    use rokan_core::cloud::CloudError;
    use rokan_core::commands::Command;
    use rokan_core::connections::{ConnectionDraft, ConnectionProfile, Deployment, SecretChange};
    use rokan_core::forwards::{Forward, ForwardDraft};
    use rokan_core::groups::Group;
    use rokan_core::import::Batch;
    use rokan_core::import::{ImportChoices, ImportPreview, ImportReport};
    use rokan_core::keys::KeyInfo;
    use rokan_core::recent::RecentPath;
    use rokan_core::ssh::Endpoint;
    use rokan_core::ssh::{AgentTarget, DeployRequest, Entry, Kept, Line, Route, TransferRequest, Tree, TrialReport, TrustKind, UserPrompts};
    use rokan_core::vault::kdf::RootKey;
    use rokan_https::Cancel;
    use rokan_term::session::{OutboundRx, Terminal};
    use ssh_key::PublicKey;
    use std::future::poll_fn;
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use uuid::Uuid;
    use zeroize::Zeroizing;

    pub struct Probe {
        pub inner: Arc<RealBackend>,
        pub pending_opens: Arc<AtomicUsize>,
    }

    macro_rules! delegate {
        ($(fn $name:ident(&self $(, $arg:ident: $ty:ty)* $(,)?) $(-> $ret:ty)?;)+) => {
            $(fn $name(&self $(, $arg: $ty)*) $(-> $ret)? {
                self.inner.$name($($arg),*)
            })+
        };
    }

    impl Backend for Probe {
        fn open_ssh_terminal(
            &self,
            connection: Uuid,
            session: Uuid,
            keep: Option<Keep>,
            startup_once: Option<String>,
            io: (Arc<Terminal>, OutboundRx),
            events: SessionEvents,
        ) -> BoxFuture<'_, BResult<Box<dyn TerminalLink>>> {
            let mut open = self.inner.open_ssh_terminal(connection, session, keep, startup_once, io, events);
            let (pending_opens, mut counted) = (self.pending_opens.clone(), false);
            Box::pin(poll_fn(move |cx| {
                let poll = open.as_mut().poll(cx);
                if poll.is_pending() && !counted {
                    counted = true;
                    pending_opens.fetch_add(1, Ordering::SeqCst);
                }
                poll
            }))
        }

        delegate! {
            fn server_status(&self) -> ServerStatus;
            fn configure_servers(&self, mcp: Option<u16>, cli: bool) -> BoxFuture<'_, BResult<()>>;
            fn access_keys(&self) -> BoxFuture<'_, BResult<Vec<GrantedKey>>>;
            fn create_access_key(
                &self,
                name: String,
                tier: access::Tier,
                desktop: access::DesktopTier,
                scope: access::Scope,
                expires_at: Option<i64>,
                secret_ids: Vec<Uuid>,
            ) -> BoxFuture<'_, BResult<(access::AccessKey, Zeroizing<String>)>>;
            fn update_access_key(
                &self,
                id: Uuid,
                name: String,
                tier: access::Tier,
                desktop: access::DesktopTier,
                scope: access::Scope,
                expires_at: Option<i64>,
                secret_ids: Vec<Uuid>,
            ) -> BoxFuture<'_, BResult<()>>;
            fn platform_secrets(&self) -> BoxFuture<'_, BResult<Vec<CountedSecret>>>;
            fn secret_values(&self, id: Uuid) -> BoxFuture<'_, BResult<SecretValues>>;
            fn save_platform_secret(&self, id: Option<Uuid>, draft: SecretDraft) -> BoxFuture<'_, BResult<()>>;
            fn delete_platform_secret(&self, id: Uuid) -> BoxFuture<'_, BResult<()>>;
            fn secret_delete_impact(&self, id: Uuid) -> BoxFuture<'_, BResult<Vec<SecretGrant>>>;
            fn read_env_file(&self, path: String) -> BoxFuture<'_, BResult<EnvRead>>;
            fn trash_file(&self, source: Arc<EnvSource>) -> BoxFuture<'_, BResult<Option<String>>>;
            fn revoke_access_key(&self, id: Uuid) -> BoxFuture<'_, BResult<()>>;
            fn resume_access_keys(&self, ids: Option<Vec<Uuid>>) -> BoxFuture<'_, BResult<()>>;
            fn pauses(&self) -> BoxFuture<'_, BResult<Vec<access::Pause>>>;
            fn confirm_pause(&self, key: Uuid, connection: Uuid) -> BoxFuture<'_, BResult<()>>;
            fn list_calls(&self, filter: audit::CallFilter) -> BoxFuture<'_, BResult<Vec<audit::CallRow>>>;
            fn call_args(&self, id: Uuid) -> BoxFuture<'_, BResult<String>>;
            fn clear_calls(&self) -> BoxFuture<'_, BResult<()>>;
            fn keys_covering_group(&self, group: Uuid) -> BoxFuture<'_, BResult<Vec<access::AccessKey>>>;
            fn install_skill(&self, dir: Option<String>, overwrite: bool) -> BoxFuture<'_, BResult<String>>;
            fn install_cli(&self) -> BoxFuture<'_, BResult<InstallResult>>;
            fn docker(&self, connection: Uuid) -> BResult<Arc<dyn rokan_app::backend::DockerLink>>;
            fn release(&self);
            fn lock_data_dir(&self) -> BoxFuture<'_, BResult<()>>;
            fn open_vault(&self, prompts: Arc<dyn UserPrompts>) -> BoxFuture<'_, BResult<OpenState>>;
            fn password_only(&self) -> bool;
            fn create_vault(&self, password: Zeroizing<String>, prompts: Arc<dyn UserPrompts>) -> BoxFuture<'_, BResult<[u8; 16]>>;
            fn reset_orphaned(&self, password: Option<Zeroizing<String>>) -> BoxFuture<'_, BResult<[u8; 16]>>;
            fn lock(&self) -> BoxFuture<'_, BResult<()>>;
            fn derive_root(&self, password: Zeroizing<String>) -> BoxFuture<'_, BResult<RootKey>>;
            fn install_root(&self, root: RootKey) -> BoxFuture<'_, BResult<()>>;
            fn protection(&self) -> BoxFuture<'_, BResult<bool>>;
            fn set_password(&self, current: Option<Zeroizing<String>>, new: Zeroizing<String>) -> BoxFuture<'_, BResult<Box<dyn KeychainWrite>>>;
            fn remove_password(&self, current: Zeroizing<String>) -> BoxFuture<'_, BResult<Box<dyn KeychainWrite>>>;
            fn recovery_words(&self, current: Option<Zeroizing<String>>) -> BoxFuture<'_, BResult<(Zeroizing<String>, [u8; 16])>>;
            fn reset_password(&self, words: Zeroizing<String>, new: Zeroizing<String>) -> BoxFuture<'_, BResult<(RootKey, Box<dyn KeychainWrite>)>>;
            fn orphan_matches(&self, words: Zeroizing<String>) -> BoxFuture<'_, BResult<()>>;
            fn recover_orphaned(&self, words: Zeroizing<String>, password: Option<Zeroizing<String>>) -> BoxFuture<'_, BResult<[u8; 16]>>;
            fn cloud_dir(&self) -> Option<PathBuf>;
            fn components(&self, cancel: Arc<Cancel>) -> BoxFuture<'_, Result<String, CloudError>>;
            fn cloud_session(&self) -> BoxFuture<'_, BResult<Option<Zeroizing<Vec<u8>>>>>;
            fn save_cloud_session(&self, session: Option<Zeroizing<String>>) -> BoxFuture<'_, BResult<()>>;
            fn cloud_vault(&self) -> BoxFuture<'_, BResult<Uuid>>;
            fn cloud_fingerprint(&self, prefs: Vec<u8>, auto: bool) -> BoxFuture<'_, BResult<Option<[u8; 32]>>>;
            fn cloud_export(&self, prefs: Vec<u8>, expected: Option<[u8; 32]>, skip_empty: bool) -> BoxFuture<'_, BResult<Option<Vec<u8>>>>;
            fn finish_restore(&self) -> BoxFuture<'_, BResult<()>>;
            fn export_backup(&self, path: PathBuf, password: Option<Zeroizing<String>>, prefs: Vec<u8>) -> BoxFuture<'_, BResult<()>>;
            fn inspect_backup(&self, path: PathBuf, password: Option<Zeroizing<String>>, words: Option<Zeroizing<String>>) -> BoxFuture<'_, BResult<Inspection>>;
            fn cancel_restore(&self) -> BoxFuture<'_, BResult<()>>;
            fn load_settings(&self) -> BoxFuture<'_, BResult<Option<Vec<u8>>>>;
            fn save_settings(&self, bytes: Vec<u8>) -> BoxFuture<'_, BResult<()>>;
            fn user_themes(&self) -> BoxFuture<'_, BResult<Vec<ThemeFile>>>;
            fn plugin_files(&self) -> BoxFuture<'_, BResult<Vec<PluginFile>>>;
            fn save_plugin_file(&self, name: String, bytes: Option<Vec<u8>>) -> BoxFuture<'_, BResult<()>>;
            fn plugin_download(&self, name: String, limit: u64) -> BoxFuture<'_, BResult<Vec<u8>>>;
            fn log_known(&self) -> BResult<rokan_core::diag::Known>;
            fn connections(&self) -> BoxFuture<'_, BResult<Vec<ConnectionProfile>>>;
            fn connection(&self, id: Uuid) -> BoxFuture<'_, BResult<Option<ConnectionProfile>>>;
            fn save_connection(
                &self,
                id: Option<Uuid>,
                draft: ConnectionDraft,
                expected_version: Option<u64>,
                password: SecretChange,
                proxy_password: SecretChange,
            ) -> BoxFuture<'_, BResult<ConnectionProfile>>;
            fn set_favorite(&self, ids: Vec<Uuid>, favorite: bool) -> BoxFuture<'_, BResult<()>>;
            fn set_tags(&self, id: Uuid, tags: Vec<String>) -> BoxFuture<'_, BResult<()>>;
            fn enable_shell_integration(&self, id: Uuid) -> BoxFuture<'_, BResult<()>>;
            fn move_connections(&self, ids: Vec<Uuid>, group: Option<Uuid>) -> BoxFuture<'_, BResult<()>>;
            fn delete_connection(&self, id: Uuid) -> BoxFuture<'_, BResult<()>>;
            fn has_password(&self, id: Uuid) -> BoxFuture<'_, BResult<bool>>;
            fn has_proxy_password(&self, id: Uuid) -> BoxFuture<'_, BResult<bool>>;
            fn touch_connection(&self, id: Uuid, at: i64) -> BoxFuture<'_, BResult<()>>;
            fn groups(&self) -> BoxFuture<'_, BResult<Vec<Group>>>;
            fn create_group(&self, parent: Option<Uuid>, name: String) -> BoxFuture<'_, BResult<Group>>;
            fn rename_group(&self, id: Uuid, name: String) -> BoxFuture<'_, BResult<Group>>;
            fn delete_group(&self, id: Uuid) -> BoxFuture<'_, BResult<()>>;
            fn keys(&self) -> BoxFuture<'_, BResult<Vec<KeyInfo>>>;
            fn generate_key(&self, name: String) -> BoxFuture<'_, BResult<KeyInfo>>;
            fn import_key(&self, name: String, text: Zeroizing<String>, passphrase: Option<Zeroizing<String>>) -> BoxFuture<'_, BResult<KeyInfo>>;
            fn rename_key(&self, id: Uuid, name: String) -> BoxFuture<'_, BResult<KeyInfo>>;
            fn delete_key(&self, id: Uuid) -> BoxFuture<'_, BResult<()>>;
            fn deployments_for_key(&self, id: Uuid) -> BoxFuture<'_, BResult<Vec<Deployment>>>;
            fn deployments_for_connection(&self, id: Uuid) -> BoxFuture<'_, BResult<Vec<Deployment>>>;
            fn deployment_writes(&self) -> Vec<Uuid>;
            fn deploy(&self, connection: Uuid, key: Uuid, request: DeployRequest) -> BoxFuture<'_, BResult<Deployment>>;
            fn recheck(&self, connection: Uuid, deployment: Uuid, expected: Deployment) -> BoxFuture<'_, BResult<Deployment>>;
            fn revoke(&self, connection: Uuid, deployment: Uuid, expected: Deployment, manual: bool) -> BoxFuture<'_, BResult<Deployment>>;
            fn change_root(&self, access: RootAccess, new_root: RootKey, password: Option<Zeroizing<String>>) -> BoxFuture<'_, BResult<RootChangeOutcome>>;
            fn unlock_recovery(&self, words: Zeroizing<String>) -> BoxFuture<'_, BResult<RootKey>>;
            fn trusted_host_keys(&self, endpoint: Endpoint) -> BoxFuture<'_, BResult<Vec<PublicKey>>>;
            fn remove_host_key(&self, endpoint: Endpoint, key: PublicKey) -> BoxFuture<'_, BResult<()>>;
            fn all_host_keys(&self) -> BoxFuture<'_, BResult<Vec<rokan_core::trust_store::TrustedHostKey>>>;
            fn resolve_host_key(
                &self,
                connection: Uuid,
                revision: u64,
                endpoint: Endpoint,
                key: PublicKey,
                seen: TrustKind,
                shown: Vec<String>,
            ) -> BoxFuture<'_, BResult<()>>;
            fn test_connection(
                &self,
                prompt: Uuid,
                saved: Option<(Uuid, u64)>,
                draft: ConnectionDraft,
                password: SecretChange,
                proxy_password: SecretChange,
            ) -> BoxFuture<'_, BResult<TrialReport>>;
            fn home(&self) -> PathBuf;
            fn import_sources(&self) -> BoxFuture<'_, BResult<Vec<SourceProbe>>>;
            fn read_import(&self, source: ImportSource) -> BoxFuture<'_, BResult<Batch>>;
            fn preview_import(&self, batch: Arc<Batch>) -> BoxFuture<'_, BResult<ImportPreview>>;
            fn commit_import(&self, batch: Arc<Batch>, choices: ImportChoices) -> BoxFuture<'_, BResult<ImportReport>>;
            fn open_local_terminal(&self, terminal: Arc<Terminal>, outbound: OutboundRx, shell: rokan_app::settings::LocalShell) -> BoxFuture<'_, BResult<Box<dyn TerminalLink>>>;
            fn run_command(
                &self,
                connection: Uuid,
                route: rokan_core::ssh::Route,
                command: String,
                capture: rokan_core::ssh::CommandCapture,
                stopped: tokio::sync::watch::Receiver<bool>,
            ) -> BoxFuture<'_, BResult<rokan_core::ssh::CommandEnd>>;
            fn host_output(&self, connection: Uuid, route: rokan_core::ssh::Route, script: String) -> BoxFuture<'_, BResult<Option<Vec<u8>>>>;
            fn kept(&self, connection: Uuid) -> BoxFuture<'_, BResult<Option<Vec<Kept>>>>;
            fn end_kept(&self, line: Line, name: Uuid) -> BoxFuture<'_, BResult<()>>;
            fn forwards(&self) -> BoxFuture<'_, BResult<Vec<Forward>>>;
            fn save_forward(&self, id: Option<Uuid>, draft: ForwardDraft) -> BoxFuture<'_, BResult<Forward>>;
            fn delete_forward(&self, id: Uuid) -> BoxFuture<'_, BResult<()>>;
            fn start_pin(&self, connection: Uuid, events: SessionEvents) -> BResult<Box<dyn PinLink>>;
            fn start_forward(&self, forward: Forward, interactive: bool, events: SessionEvents) -> BoxFuture<'_, BResult<Box<dyn ForwardLink>>>;
            fn quick_commands(&self) -> BoxFuture<'_, BResult<Option<Vec<u8>>>>;
            fn save_quick_commands(&self, bytes: Vec<u8>) -> BoxFuture<'_, BResult<()>>;
            fn commands(&self) -> BoxFuture<'_, BResult<Vec<Command>>>;
            fn record_command(&self, line: String) -> BoxFuture<'_, BResult<Vec<Command>>>;
            fn delete_command(&self, id: Uuid) -> BoxFuture<'_, BResult<()>>;
            fn clear_commands(&self) -> BoxFuture<'_, BResult<()>>;
            fn costs(&self) -> BoxFuture<'_, BResult<Vec<Cost>>>;
            fn save_costs(&self, costs: Vec<(Option<Uuid>, CostEntry)>) -> BoxFuture<'_, BResult<Vec<Cost>>>;
            fn delete_cost(&self, id: Uuid) -> BoxFuture<'_, BResult<()>>;
            fn look_up_domain(&self, name: String) -> BoxFuture<'_, Result<Found, Fault>>;
            fn exchange_rates(&self) -> BoxFuture<'_, BResult<Vec<u8>>>;
            fn recent_paths(&self) -> BoxFuture<'_, BResult<Vec<RecentPath>>>;
            fn record_recent_paths(&self, connection: Uuid, used: Vec<(bool, String)>) -> BoxFuture<'_, BResult<Vec<RecentPath>>>;
            fn delete_recent_path(&self, id: Uuid) -> BoxFuture<'_, BResult<()>>;
            fn open_files(&self, connection: Uuid, interactive: bool, route: Option<Route>) -> BoxFuture<'_, BResult<Arc<dyn FilesLink>>>;
            fn list_ahead(&self, route: Route, dir: String, link: bool) -> BoxFuture<'_, Option<Vec<Entry>>>;
            fn local_entry(&self, path: PathBuf) -> BoxFuture<'_, BResult<LocalEntry>>;
            fn local_tree(&self, root: PathBuf) -> BoxFuture<'_, BResult<Tree>>;
            fn make_local_dir(&self, path: PathBuf) -> BoxFuture<'_, BResult<()>>;
            fn remove_local(&self, path: PathBuf) -> BoxFuture<'_, BResult<()>>;
            fn edits_dir(&self) -> PathBuf;
            fn start_transfer(&self, request: TransferRequest, interactive: bool, events: TransferEvents) -> Box<dyn TransferLink>;
            fn limit_transfers(&self, bytes_per_second: u64);
            fn cert_modified(&self, line: Line, id: String) -> BoxFuture<'_, Option<u64>>;
            fn ssh_link(&self, connection: Uuid, line: Line) -> BoxFuture<'_, Option<rokan_core::collect::manage::SshLink>>;
            fn save_ssh_port(&self, connection: Uuid, line: Line, port: u16) -> BoxFuture<'_, bool>;
            fn reachable(&self, connection: Uuid, line: Line, port: Option<u16>) -> BoxFuture<'_, bool>;
            fn manage(
                &self,
                connection: Uuid,
                line: Line,
                request: rokan_core::collect::manage::ManageRequest,
                chunks: Option<tokio::sync::mpsc::Sender<Vec<u8>>>,
            ) -> BoxFuture<'_, Result<Vec<u8>, rokan_core::ssh::ManageFault>>;
            fn addresses(&self, name: String) -> BoxFuture<'_, Vec<std::net::IpAddr>>;
            fn local_route(
                &self,
                request: rokan_core::collect::route::RouteRequest,
                updates: tokio::sync::mpsc::Sender<rokan_core::collect::route::RouteUpdate>,
            ) -> BoxFuture<'_, ()>;
            fn bench_results(&self) -> BoxFuture<'_, BResult<Vec<rokan_core::vault::secrets::BenchResult>>>;
            fn save_bench_result(&self, result: rokan_core::vault::secrets::BenchResult, endpoint: Option<Endpoint>) -> BoxFuture<'_, BResult<Option<i64>>>;
            fn bench_start(
                &self,
                line: Line,
                spec: rokan_bench::Spec,
            ) -> BoxFuture<'_, Result<Box<dyn rokan_app::backend::BenchLink>, rokan_core::ssh::BenchFault>>;
            fn local_arm_cpu(&self) -> Option<rokan_host::ArmCpu>;
            fn host_info(&self) -> BoxFuture<'_, BResult<rokan_app::backend::HostInfo>>;
            fn save_host_info(&self, connection: Uuid, endpoint: Option<Endpoint>, info: rokan_core::collect::Info) -> BoxFuture<'_, BResult<Option<i64>>>;
            fn open_monitor(&self, connection: Uuid, line: Line) -> BoxFuture<'_, Result<Arc<dyn MonitorLink>, MonitorError>>;
            fn line_endpoint(&self, connection: Uuid, line: Line) -> Option<(String, Endpoint)>;
            fn line_windows(&self, connection: Uuid, line: Line) -> bool;
            fn has_windows_agent(&self) -> bool;
            fn openssh_source(&self, connection: Uuid, line: Line) -> BoxFuture<'_, Option<rokan_core::ssh::OpensshSource>>;
            fn remove_openssh(&self, connection: Uuid, line: Line) -> BoxFuture<'_, BResult<rokan_core::ssh::OpensshRemoval>>;
            fn wants_agent_install(&self, id: Uuid, line: Line) -> BoxFuture<'_, BResult<bool>>;
            fn take_agent_install(&self, id: Uuid, line: Line) -> BoxFuture<'_, BResult<bool>>;
            fn open_desktop(&self, connection: Uuid, line: Line) -> BoxFuture<'_, Result<Box<dyn rokan_app::backend::DesktopLink>, rokan_core::ssh::ManageFault>>;
            fn desktop_settings(
                &self,
                connection: Uuid,
                line: Line,
            ) -> BoxFuture<'_, Result<rokan_core::collect::desktop::DesktopSettings, rokan_core::ssh::ManageFault>>;
            fn set_desktop_preview(
                &self,
                connection: Uuid,
                line: Line,
                on: bool,
            ) -> BoxFuture<'_, Result<rokan_core::collect::desktop::DesktopSettings, rokan_core::ssh::ManageFault>>;
            fn allow_desktop_use(
                &self,
                connection: Uuid,
                line: Line,
                on: bool,
            ) -> BoxFuture<'_, Result<rokan_core::collect::desktop::DesktopSettings, rokan_core::ssh::ManageFault>>;
            fn agent_probe(&self, connection: Uuid, line: Line) -> BoxFuture<'_, Result<Option<AgentInfo>, AgentFault>>;
            fn agent_install(
                &self,
                connection: Uuid,
                line: Line,
                target: AgentTarget,
                password: Option<Zeroizing<String>>,
            ) -> BoxFuture<'_, Result<(), AgentFault>>;
            fn agent_upgrade(&self, connection: Uuid, line: Line, target: AgentTarget) -> BoxFuture<'_, Result<(), AgentFault>>;
            fn agent_uninstall(&self, connection: Uuid, line: Line, password: Option<Zeroizing<String>>) -> BoxFuture<'_, Result<(), AgentFault>>;
            fn upload(&self, connection: Uuid, line: Line, bytes: Arc<[u8]>) -> BoxFuture<'_, Result<rokan_core::ssh::Upload, AgentFault>>;
            fn remove_upload(&self, connection: Uuid, line: Line, upload: rokan_core::ssh::Upload) -> BoxFuture<'_, ()>;
        }
    }
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn files_through_the_real_backend() {
    use std::os::unix::fs::symlink;
    let root = tempfile::tempdir().unwrap();
    let (_server, _env, backend, profile) = sftp_backend(root.path()).await;

    let files = backend.open_files(profile.id, false, None).await.unwrap();
    let home = root.path().to_str().unwrap().to_owned();
    assert_eq!(files.home().await.unwrap(), home);
    let dir = format!("{home}/d");
    files.make_dir(dir.clone()).await.unwrap();
    fs::write(root.path().join("one.txt"), b"1").unwrap();
    fs::write(root.path().join("two.txt"), b"22").unwrap();
    let mut names: Vec<_> = files.list(home.clone()).await.unwrap().into_iter().map(|entry| entry.name).collect();
    names.sort();
    assert_eq!(names, ["d", "one.txt", "two.txt"]);
    assert!(files.rename(format!("{home}/one.txt"), format!("{home}/two.txt")).await.is_err());
    assert_eq!(fs::read(root.path().join("one.txt")).unwrap(), b"1");
    assert_eq!(fs::read(root.path().join("two.txt")).unwrap(), b"22");

    symlink(root.path().join("d"), root.path().join("link")).unwrap();
    assert_eq!(files.lstat(format!("{home}/link")).await.unwrap().kind, Kind::Symlink);
    assert_eq!(files.stat(format!("{home}/link")).await.unwrap().kind, Kind::Dir);
    fs::write(root.path().join("d/inner.txt"), b"333").unwrap();
    let tree = files.tree(home.clone()).await.unwrap();
    let paths: Vec<_> = tree.entries.iter().map(|entry| entry.path.as_str()).collect();
    assert_eq!(paths, ["d", "d/inner.txt", "one.txt", "two.txt"]);
    assert_eq!(tree.skipped, ["link"]);
    files.remove(dir, true).await.unwrap();
    assert!(!root.path().join("d").exists());
    assert_eq!(backend.open_files(profile.id, false, None).await.unwrap().route(), files.route());

    let local = tempfile::tempdir().unwrap();
    let (file, sub, link) = (local.path().join("a.txt"), local.path().join("sub"), local.path().join("lnk"));
    fs::write(&file, b"4444").unwrap();
    fs::create_dir(&sub).unwrap();
    symlink(&sub, &link).unwrap();
    for (path, expected) in [(&file, (Kind::File, false)), (&sub, (Kind::Dir, false)), (&link, (Kind::Dir, true))] {
        let entry = backend.local_entry(path.clone()).await.unwrap();
        assert_eq!((entry.kind, entry.link), expected, "{path:?}");
    }
    let new = local.path().join("new");
    backend.make_local_dir(new.clone()).await.unwrap();
    assert!(new.is_dir());
    backend.make_local_dir(new).await.unwrap();
    for path in [link, file] {
        let made = backend.make_local_dir(path).await;
        assert!(matches!(made, Err(BackendError::File(FileError::Exists))), "{made:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_transfer_through_the_real_backend() {
    let root = tempfile::tempdir().unwrap();
    let (_server, _env, backend, profile) = sftp_backend(root.path()).await;
    let route = backend.open_files(profile.id, false, None).await.unwrap().route();
    let (home, local) = (root.path().to_str().unwrap().to_owned(), tempfile::tempdir().unwrap());
    let upload = |n: u128, size: usize| {
        let name = format!("f{n}.bin");
        let source: Vec<u8> = (0..size).map(|i| (i % 251) as u8).collect();
        fs::write(local.path().join(&name), &source).unwrap();
        let request = TransferRequest {
            id: Uuid::from_u128(n),
            connection: profile.id,
            direction: Direction::Upload,
            local: local.path().join(&name),
            remote: format!("{home}/{name}"),
            overwrite: false,
            route: Some(route.clone()),
            expect: None,
        };
        let (sent, received) = unbounded_channel();
        let link = backend.start_transfer(
            request,
            false,
            Box::new(move |event| {
                let _ = sent.send(event);
            }),
        );
        (link, received, name, source)
    };

    let (_link, mut events, name, source) = upload(1, 200 * 1024);
    finished(&mut events).await.unwrap();
    assert_eq!(fs::read(root.path().join(&name)).unwrap(), source);

    let (link, _events, name, source) = upload(2, 4 * 1024 * 1024);
    until("bytes moved", WAIT, || link.progress().moved > 0).await;
    let part = root.path().join(format!("{name}.rokan-part"));
    match link.stop(true).await {
        Some(left) => {
            assert!(part.exists() && !root.path().join(&name).exists());
            left.discard().await;
            assert!(!part.exists());
        }
        None => assert_eq!(fs::read(root.path().join(&name)).unwrap(), source),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn browse_upload_and_download_end_to_end() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("seed.txt"), b"seed").unwrap();
    let (_server, _env, app, session) = connected_session(root.path()).await;
    let (files, transfers) = (app.files(), app.transfers());
    let (dir, _) = browsing(&app, &session).await;
    assert_eq!(dir, root.path().to_str().unwrap());
    let shown = |name: &str| files.rows(session.clone(), 0, 100).rows.iter().any(|row| row.name == name);
    assert!(shown("seed.txt"));

    let local = tempfile::tempdir().unwrap();
    let source = local.path().join("data.bin");
    let first: Vec<u8> = (0..300 * 1024).map(|i| (i % 251) as u8).collect();
    fs::write(&source, &first).unwrap();
    let remote = root.path().join("data.bin");
    let ids = || transfers.state().rows.into_iter().map(|row| row.id).collect::<Vec<_>>();
    let added = |before: &[String]| ids().into_iter().find(|id| !before.contains(id)).unwrap();
    let state = |id: &str| transfers.state().rows.into_iter().find(|row| row.id == id).map(|row| row.state);
    let upload = |paths: Vec<String>| {
        let (transfers, session, dir, before) = (transfers.clone(), session.clone(), dir.clone(), ids());
        let visit = files.state(session.clone()).visit;
        async move {
            transfers.upload(session, dir, visit, paths, None).await.unwrap();
            added(&before)
        }
    };
    let source_path = source.to_str().unwrap().to_owned();

    let id = upload(vec![source_path.clone()]).await;
    until("the upload done", LONG, || state(&id) == Some(TransferState::Done)).await;
    assert_eq!(fs::read(&remote).unwrap(), first);
    let parts = fs::read_dir(root.path())
        .unwrap()
        .filter(|entry| entry.as_ref().unwrap().file_name().to_string_lossy().ends_with(".rokan-part"));
    assert_eq!(parts.count(), 0);
    until("the upload in the browser", LONG, || shown("data.bin")).await;

    let id = upload(vec![source_path.clone()]).await;
    until("the conflict asked", LONG, || state(&id) == Some(TransferState::Waiting)).await;
    let conflicts = transfers.state().conflicts;
    assert_eq!(conflicts.len(), 1);
    assert_eq!(fs::read(&remote).unwrap(), first);
    transfers.resolve(conflicts[0].id.clone(), ConflictChoice::Skip, false).unwrap();
    until("the skip done", LONG, || state(&id) == Some(TransferState::Done)).await;
    assert_eq!(fs::read(&remote).unwrap(), first);

    let second: Vec<u8> = (0..200 * 1024).map(|i| (i % 253) as u8).collect();
    fs::write(&source, &second).unwrap();
    let id = upload(vec![source_path]).await;
    until("the conflict asked again", LONG, || state(&id) == Some(TransferState::Waiting)).await;
    let conflict = transfers.state().conflicts[0].id.clone();
    transfers.resolve(conflict, ConflictChoice::Overwrite, false).unwrap();
    until("the overwrite done", LONG, || state(&id) == Some(TransferState::Done)).await;
    assert_eq!(fs::read(&remote).unwrap(), second);

    let downloads = tempfile::tempdir().unwrap();
    let before = ids();
    let target = downloads.path().to_str().unwrap().to_owned();
    let visit = files.state(session.clone()).visit;
    transfers
        .download(session.clone(), dir.clone(), visit, vec!["data.bin".into()], target)
        .await
        .unwrap();
    let id = added(&before);
    until("the download done", LONG, || state(&id) == Some(TransferState::Done)).await;
    assert_eq!(fs::read(downloads.path().join("data.bin")).unwrap(), second);

    let folder = local.path().join("tree");
    fs::create_dir_all(folder.join("sub")).unwrap();
    fs::write(folder.join("top.txt"), b"top").unwrap();
    fs::write(folder.join("sub/deep.txt"), b"deep").unwrap();
    let id = upload(vec![folder.to_str().unwrap().to_owned()]).await;
    until("the folder upload done", LONG, || state(&id) == Some(TransferState::Done)).await;
    let detail = transfers.detail(id).unwrap();
    assert_eq!((detail.files, detail.finished), (2, 2));
    assert_eq!(fs::read(root.path().join("tree/top.txt")).unwrap(), b"top");
    assert_eq!(fs::read(root.path().join("tree/sub/deep.txt")).unwrap(), b"deep");
    let mut made: Vec<_> = fs::read_dir(root.path().join("tree"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    made.sort();
    assert_eq!(made, ["sub", "top.txt"]);

    until("the folder in the browser", LONG, || shown("tree")).await;
    let dropped = tempfile::tempdir().unwrap();
    let drop_to = |row: &str, name: &str| {
        let (transfers, session, dir) = (transfers.clone(), session.clone(), dir.clone());
        let (visit, row, local) = (files.state(session.clone()).visit, row.to_owned(), dropped.path().join(name));
        async move {
            let id = transfers
                .download_to(session, dir, visit, row, local.to_str().unwrap().to_owned())
                .await
                .unwrap();
            tokio::time::timeout(LONG, transfers.settled(id)).await.expect("no end within 30 s")
        }
    };
    assert_eq!(drop_to("data.bin", "renamed copy.txt").await, TransferEnd::Done);
    assert_eq!(fs::read(dropped.path().join("renamed copy.txt")).unwrap(), second);
    let names = |path: &Path| fs::read_dir(path).unwrap().map(|entry| entry.unwrap().file_name()).collect::<Vec<_>>();
    assert_eq!(names(dropped.path()), ["renamed copy.txt"]);
    assert_eq!(drop_to("tree", "renamed folder").await, TransferEnd::Done);
    assert_eq!(fs::read(dropped.path().join("renamed folder/top.txt")).unwrap(), b"top");
    assert_eq!(fs::read(dropped.path().join("renamed folder/sub/deep.txt")).unwrap(), b"deep");

    let before = ids();
    let visit = files.state(session.clone()).visit;
    let into = local.path().join("into.txt");
    fs::write(&into, b"into").unwrap();
    transfers
        .upload(
            session.clone(),
            dir.clone(),
            visit,
            vec![into.to_str().unwrap().to_owned()],
            Some("tree".into()),
        )
        .await
        .unwrap();
    let id = added(&before);
    until("the upload into the folder done", LONG, || state(&id) == Some(TransferState::Done)).await;
    assert_eq!(fs::read(root.path().join("tree/into.txt")).unwrap(), b"into");

    let listed = files.state(session.clone());
    let deleted = files.delete(session.clone(), dir, listed.visit, listed.revision, vec!["tree".into()]);
    tokio::time::timeout(LONG, deleted).await.expect("delete took over 30 s").unwrap();
    assert!(!root.path().join("tree").exists());

    shutdown_with_timeout(app).await;
}

async fn sftp_backend(root: &Path) -> (TestServer, Env, Arc<RealBackend>, ConnectionProfile) {
    let server = TestServer::start(ServerConfig {
        sftp: Some(SftpConfig::new(root.to_owned())),
        exec_home: Some(root.to_owned()),
        ..ServerConfig::default()
    })
    .await;
    let env = Env::new();
    let backend = env.ready().await;
    let password = secret(server.exec_password().unwrap());
    let profile = create(&backend, draft("sftp", "127.0.0.1", server.port(), vec![AuthRef::Password]), password).await;
    trust_server(&backend, &profile, &server).await;
    (server, env, backend, profile)
}

async fn connected_session(root: &Path) -> (TestServer, Env, Arc<App>, String) {
    let (server, env, app, _, session) = connected(ServerConfig {
        sftp: Some(SftpConfig::new(root.to_owned())),
        exec_home: Some(root.to_owned()),
        ..ServerConfig::default()
    })
    .await;
    (server, env, app, session)
}

async fn connected(config: ServerConfig) -> (TestServer, Env, Arc<App>, String, String) {
    let server = TestServer::start(config).await;
    let (env, backend, app) = booted_real().await;
    let password = secret(server.exec_password().unwrap());
    let profile = create(&backend, draft("sftp", "127.0.0.1", server.port(), vec![AuthRef::Password]), password).await;
    trust_server(&backend, &profile, &server).await;
    let sessions = app.sessions();
    let session = sessions.connect(profile.id.to_string());
    let status = || sessions.state().sessions.into_iter().find(|view| view.id == session).map(|view| view.status);
    until("the session connected", Duration::from_secs(30), || status() == Some(SessionStatus::Connected)).await;
    (server, env, app, profile.id.to_string(), session)
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_connected_terminal_gets_monitored() {
    use rokan_app::monitor::{MonitorSlot, MonitorStatus};
    const STAT: &str = "cpu  1000 0 500 8000 100 0 0 0 0 0\ncpu0 500 0 250 4000 50 0 0 0 0 0\ncpu1 500 0 250 4000 50 0 0 0 0 0\nintr 0\n";
    const STAT_LATER: &str = "cpu  1600 0 800 8400 100 0 0 0 0 0\ncpu0 800 0 400 4200 50 0 0 0 0 0\ncpu1 800 0 400 4200 50 0 0 0 0 0\nintr 0\n";
    const MEMINFO: &str = "MemTotal:        2048000 kB\nMemFree:          512000 kB\nMemAvailable:    1024000 kB\nBuffers:           64000 kB\nCached:           256000 kB\nSwapTotal:       1024000 kB\nSwapFree:         768000 kB\n";
    const NET_DEV: &str = "Inter-|   Receive                                                |  Transmit\n face |bytes    packets errs drop fifo frame compressed multicast|bytes    packets errs drop fifo colls carrier compressed\n    lo:   12345      120    0    0    0     0          0         0    12345      120    0    0    0     0       0          0\n  eth0: 98765432   65432    0    0    0     0          0         0 12345678    43210    0    0    0     0       0          0\n";

    fn overwrite(path: &Path, text: &str) {
        use std::io::Write;
        fs::OpenOptions::new().write(true).open(path).unwrap().write_all(text.as_bytes()).unwrap();
    }

    let root = tempfile::tempdir().unwrap();
    let proc = root.path().join("procfs");
    fs::create_dir_all(proc.join("net")).unwrap();
    for (name, text) in [
        ("stat", STAT),
        ("meminfo", MEMINFO),
        ("loadavg", "0.52 0.34 0.21 1/123 4567\n"),
        ("uptime", "100.00 180.00\n"),
        ("net/dev", NET_DEV),
        ("diskstats", "   8       0 sda 1000 0 20000 500 2000 0 40000 800 0 1000 1300 0 0 0 0\n"),
    ] {
        fs::write(proc.join(name), text).unwrap();
    }
    let (_server, _env, app, connection, session) = connected(ServerConfig {
        sftp: Some(SftpConfig {
            proc: Some(proc.clone()),
            ..SftpConfig::new(root.path().to_owned())
        }),
        ..ServerConfig::default()
    })
    .await;

    let monitor = app.monitor();
    let status = || {
        monitor
            .usage_since(None)
            .changed
            .into_iter()
            .find(|host| host.connection == connection)
            .map(|host| host.status)
    };
    until("the host collected live", LONG, || status() == Some(MonitorStatus::Live)).await;
    monitor.claim(MonitorSlot::Dock, "panel".into(), Some(connection.clone()));
    let host = || monitor.detail(MonitorSlot::Dock, None).host.unwrap();
    until("the first sample", LONG, || host().memory_total.is_some()).await;
    let first = host();
    assert_eq!(first.memory_total, Some(2_048_000 * 1024));
    assert_eq!(first.memory_used, Some(1_024_000 * 1024));
    assert_eq!(first.usage.memory, Some(500));
    assert_eq!(first.load, [52, 34, 21]);
    assert_eq!(first.usage.cpu, None);

    overwrite(&proc.join("uptime"), "110.00 190.00\n");
    overwrite(&proc.join("stat"), STAT_LATER);
    let cpu = std::cell::Cell::new(None);
    until("a CPU value", LONG, || {
        cpu.set(host().usage.cpu);
        cpu.get().is_some()
    })
    .await;
    assert_eq!(cpu.get(), Some(692));
    assert!(!monitor.detail(MonitorSlot::Dock, None).delta.points.is_empty());

    app.sessions().close_session(session);
    until("the host left", LONG, || monitor.usage_since(None).changed.is_empty()).await;
    shutdown_with_timeout(app).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_host_without_proc_is_unsupported() {
    use rokan_app::monitor::MonitorStatus;
    let root = tempfile::tempdir().unwrap();
    let (server, _env, app, connection, _session) = connected(ServerConfig {
        sftp: Some(SftpConfig::new(root.path().to_owned())),
        reject_exec: true,
        ..ServerConfig::default()
    })
    .await;

    let monitor = app.monitor();
    let status = || {
        monitor
            .usage_since(None)
            .changed
            .into_iter()
            .find(|host| host.connection == connection)
            .map(|host| host.status)
    };
    until("the host unsupported", LONG, || status() == Some(MonitorStatus::Unsupported)).await;
    let execs = || server.requests().concat().iter().filter(|name| *name == "exec").count();
    assert_eq!(server.subsystems(), ["sftp"]);
    assert_eq!(execs(), 1);
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(server.subsystems(), ["sftp"]);
    assert_eq!(execs(), 1);
    assert_eq!(status(), Some(MonitorStatus::Unsupported));

    shutdown_with_timeout(app).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_real_backend_lists_and_signals() {
    const LISTING: &str = concat!(
        "\n==> self <==\n4321 4321/ pid:[4026531836]\n",
        "\n==> clock <==\n100\n4096\n",
        "\n==> boot <==\n0f8fad5b-d9cb-469f-a165-70867728950e\n",
        "\n==> uptime <==\n12345.67 54321.00\n",
        "\n==> passwd <==\nroot:0\nalice:1000\n",
        "\n==> stat <==\n",
        "1/stat:1 (systemd) S 0 1 1 0 -1 4194560 52311 1893042 98 1532 412 977 3810 2290 20 0 1 0 15 172154880 3211 18446744073709551615 1 1 0 0 0 0 671173123 4096 1260 0 0 0 17 3 0 0 0 0 0 0 0 0 0 0 0 0 0\n",
        "1500/stat:1500 (bash) R 1499 1500 1500 34816 1530 4194304 2210 15122 0 3 31 12 120 40 20 0 1 0 98765 8908800 1342 18446744073709551615 1 1 0 0 0 0 65536 3670020 1266777851 0 0 0 17 1 0 0 0 0 0 0 0 0 0 0 0 0 0\n",
        "\n==> cmdline <==\n1/cmdline:/sbin/init splash \n1500/cmdline:bash --login \n",
        "\n==> uid <==\n1/status:Uid:\t0\t0\t0\t0\n1500/status:Uid:\t1000\t1000\t1000\t1000\n",
        "\n==> end <==\n"
    );
    let root = tempfile::tempdir().unwrap();
    let proc = root.path().join("procfs");
    fs::create_dir_all(&proc).unwrap();
    fs::write(proc.join("uptime"), "100.00 180.00\n").unwrap();
    let answers = ExecAnswers::new();
    let server = within(
        "the server",
        TestServer::start(ServerConfig {
            sftp: Some(SftpConfig {
                proc: Some(proc),
                ..SftpConfig::new(root.path().to_owned())
            }),
            exec_home: None,
            exec_answers: Some(answers.clone()),
            ..ServerConfig::default()
        }),
    )
    .await;
    let env = Env::new();
    let backend = within("the backend", env.ready()).await;
    let draft = draft("ssh", "127.0.0.1", server.port(), vec![AuthRef::Password]);
    let profile = within("the save", create(&backend, draft, secret(server.exec_password().unwrap()))).await;
    let (terminal, line) = open_terminal_line(&backend, &profile, &server).await;
    let link = within("the monitor", backend.open_monitor(profile.id, line)).await.unwrap();
    assert!(!link.slow());

    answers.push(LISTING);
    answers.push("ROKAN-KILL changed\n");
    let listed = within("the listing", link.processes()).await.unwrap();
    assert_eq!(listed, rokan_core::collect::listing(LISTING).unwrap());
    let target = listed.target(1500).unwrap();
    let signalled = within("the signal", link.signal(target.clone(), Signal::Term)).await;
    assert_eq!(signalled.unwrap(), Signalled::Changed);
    let sent = |script: &str| (COMMAND.as_bytes().to_vec(), script.as_bytes().to_vec());
    assert_eq!(answers.requests(), [sent(PROCESS_SCRIPT), sent(&kill_script(&target, Signal::Term))]);

    drop(link);
    close(terminal).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_real_monitor_opens_on_the_terminal_line_after_an_edit() {
    let root = tempfile::tempdir().unwrap();
    let proc = root.path().join("procfs");
    fs::create_dir_all(&proc).unwrap();
    fs::write(proc.join("uptime"), "100.00 180.00\n").unwrap();
    let server = within(
        "the server",
        TestServer::start(ServerConfig {
            sftp: Some(SftpConfig {
                proc: Some(proc),
                ..SftpConfig::new(root.path().to_owned())
            }),
            exec_home: None,
            exec_answers: Some(ExecAnswers::new()),
            ..ServerConfig::default()
        }),
    )
    .await;
    let env = Env::new();
    let backend = within("the backend", env.ready()).await;
    let password = server.exec_password().unwrap();
    let draft = draft("ssh", "127.0.0.1", server.port(), vec![AuthRef::Password]);
    let profile = within("the save", create(&backend, draft.clone(), secret(password))).await;
    let (terminal, line) = open_terminal_line(&backend, &profile, &server).await;

    let edited = ConnectionDraft {
        host: "localhost".into(),
        ..draft
    };
    let saving = backend.save_connection(Some(profile.id), edited, Some(profile.edit_version), secret(password), SecretChange::Keep);
    assert_eq!(within("the edit", saving).await.unwrap().host, "localhost");
    assert_eq!(backend.line_endpoint(profile.id, line), Some((profile.user.clone(), endpoint(server.port()))));
    let link = within("the monitor", backend.open_monitor(profile.id, line)).await.unwrap();
    assert!(within("current", link.current()).await);
    within("the sample", link.sample()).await.unwrap();
    assert_eq!(server.accepted_connections(), 1);

    drop(link);
    close(terminal).await;
}

async fn open_terminal_line(
    backend: &RealBackend,
    profile: &ConnectionProfile,
    server: &TestServer,
) -> (Box<dyn rokan_app::backend::TerminalLink>, rokan_core::ssh::Line) {
    let trust = backend.resolve_host_key(profile.id, profile.revision, endpoint(server.port()), host_key(), TrustKind::Unknown, vec![]);
    within("the host key", trust).await.unwrap();
    let (term, outbound, _events) = terminal();
    let (bound, announced) = std::sync::mpsc::channel();
    let events = Box::new(move |event| {
        if let SessionEvent::Bound(line) = event {
            let _ = bound.send(line);
        }
    });
    let opening = backend.open_ssh_terminal(profile.id, Uuid::from_u128(7), None, None, (term, outbound), events);
    let terminal = within("the terminal", opening).await.unwrap();
    let line = announced.try_recv().unwrap();
    (terminal, line)
}

async fn within<T>(what: &str, work: impl Future<Output = T>) -> T {
    tokio::time::timeout(WAIT, work)
        .await
        .unwrap_or_else(|_| panic!("{what} not done within {WAIT:?}"))
}

#[cfg(unix)]
async fn send(transfers: &Transfers, session: &str, paths: Vec<String>) -> Result<String, AppError> {
    let early = AppError::Failed {
        message: rokan_app::i18n::t("transfer-send-disconnected"),
    };
    let sent = async {
        loop {
            match transfers.send(session.to_owned(), 1, paths.clone()).await {
                Err(e) if e == early => tokio::time::sleep(Duration::from_millis(10)).await,
                result => return result,
            }
        }
    };
    tokio::time::timeout(LONG, sent).await.expect("no end within 30 s")
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_send_uploads_into_a_private_directory() {
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir().unwrap();
    let (_server, _env, app, session) = connected_session(root.path()).await;

    let local = tempfile::tempdir().unwrap();
    let data: Vec<u8> = (0..100 * 1024).map(|i| (i % 251) as u8).collect();
    fs::write(local.path().join("data.bin"), &data).unwrap();
    fs::create_dir_all(local.path().join("tree/sub")).unwrap();
    fs::write(local.path().join("tree/sub/deep.txt"), b"deep").unwrap();
    let paths = ["data.bin", "tree"].map(|name| local.path().join(name).to_str().unwrap().to_owned());
    let text = send(&app.transfers(), &session, paths.to_vec()).await.unwrap();

    assert!(!text.contains('\\') && text.ends_with(' '), "{text:?}");
    let sent: Vec<&Path> = text.split_whitespace().map(Path::new).collect();
    assert_eq!(sent.len(), 2, "{text:?}");
    assert_eq!(fs::read(sent[0]).unwrap(), data);
    assert_eq!(fs::read(sent[1].join("sub/deep.txt")).unwrap(), b"deep");
    let dir = sent[0].parent().unwrap();
    assert_eq!(sent[1].parent(), Some(dir));
    assert_eq!(dir.parent().unwrap(), root.path());
    assert!(dir.file_name().unwrap().to_str().unwrap().starts_with(".rokan-"), "{dir:?}");
    assert_eq!(fs::symlink_metadata(dir).unwrap().permissions().mode() & 0o777, 0o700);

    shutdown_with_timeout(app).await;
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_send_refuses_a_link_to_a_folder_written_with_a_slash() {
    let root = tempfile::tempdir().unwrap();
    let (_server, _env, app, session) = connected_session(root.path()).await;
    let local = tempfile::tempdir().unwrap();
    fs::create_dir(local.path().join("folder")).unwrap();
    std::os::unix::fs::symlink(local.path().join("folder"), local.path().join("link")).unwrap();
    let path = format!("{}/", local.path().join("link").to_str().unwrap());
    let transfers = app.transfers();
    let sent = send(&transfers, &session, vec![path]).await;
    let refused = rokan_app::i18n::tf("transfer-folder-link", &[("name", rokan_app::i18n::Arg::Str("link".into()))]);
    assert_eq!(sent, Err(AppError::Failed { message: refused }));
    assert!(transfers.state().rows.is_empty());
    assert_eq!(fs::read_dir(root.path()).unwrap().count(), 0);

    shutdown_with_timeout(app).await;
}

async fn browsing(app: &App, session: &str) -> (String, u64) {
    let files = app.files();
    files.open(session.to_owned()).await.unwrap();
    until("the browser listed", Duration::from_secs(30), || {
        files.state(session.to_owned()).status == FilesStatus::Ready
    })
    .await;
    let state = files.state(session.to_owned());
    (state.path, state.visit)
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_remote_file_is_edited_in_memory() {
    use rokan_app::documents::{DocumentProblem, DocumentStatus};
    use rokan_app::files::FilesPlace;
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("app.conf");
    fs::write(&file, "a = 1\r\nb = 2\r\n").unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o640)).unwrap();
    std::os::unix::fs::symlink("app.conf", root.path().join("link")).unwrap();
    let (server, _env, app, session) = connected_session(root.path()).await;
    let (dir, visit) = browsing(&app, &session).await;
    let before = server.sftp().ops().len();
    let open = |row: &str| {
        let (session, dir) = (session.clone(), dir.clone());
        app.documents().open(FilesPlace { session, dir, visit }, row.into()).unwrap()
    };
    let document = open("app.conf");
    let ready = || document.state().status == DocumentStatus::Ready;
    until("the file is loaded", LONG, ready).await;
    let ops: Vec<_> = server.sftp().ops()[before..]
        .iter()
        .map(|op| op.split(' ').next().unwrap().to_owned())
        .collect();
    assert_eq!(ops.iter().filter(|op| *op == "open").count(), 2, "{ops:?}");
    assert!(ops.iter().all(|op| ["open", "fstat", "read", "close"].contains(&op.as_str())), "{ops:?}");
    let reads = server.sftp().reads();
    assert_eq!(reads.iter().map(|(_, at, len)| (*at, *len)).collect::<Vec<_>>(), [(0, 14)]);
    let text = document.text(0, 0).unwrap();
    assert_eq!((text.text.as_str(), text.done), ("a = 1\nb = 2\n", true));

    document.edited(1);
    assert!(document.save(1, "a = 3\nb = 2\n".into(), false).await, "{:?}", document.state().problem);
    assert_eq!(fs::read(&file).unwrap(), b"a = 3\r\nb = 2\r\n");
    assert_eq!(fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o640);
    assert!(document.save(2, "a = 4\nb = 2\n".into(), false).await, "{:?}", document.state().problem);

    fs::write(&file, "changed by someone else").unwrap();
    assert!(!document.save(3, "mine\n".into(), false).await);
    assert!(matches!(document.state().problem, Some(DocumentProblem::Changed { .. })));
    assert_eq!(fs::read(&file).unwrap(), b"changed by someone else");
    assert!(document.save(3, "mine\n".into(), true).await);
    assert_eq!(fs::read(&file).unwrap(), b"mine\r\n");
    assert_eq!(fs::read_dir(root.path()).unwrap().count(), 2);

    let link = open("link");
    until("the link is loaded", LONG, || link.state().status == DocumentStatus::Ready).await;
    assert!(link.save(1, "through the link\r\n".into(), false).await);
    assert_eq!(fs::read(&file).unwrap(), b"through the link\r\n");
    assert!(fs::symlink_metadata(root.path().join("link")).unwrap().is_symlink());
    shutdown_with_timeout(app).await;
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_large_remote_file_is_searched_and_counted_on_the_host() {
    use rokan_app::documents::{DocumentStatus, FoundText, PartAt};
    use rokan_app::files::FilesPlace;
    use std::fmt::Write as _;
    const LINES: u64 = 1_700_000;
    let root = tempfile::tempdir().unwrap();
    let name = "it's a log";
    let mut text = String::new();
    for n in 0..LINES {
        writeln!(text, "{n:08} GET /items/{n:08} 'quoted' back\\slash and some words..").unwrap();
    }
    let line = text.len() as u64 / LINES;
    fs::write(root.path().join(name), &text).unwrap();
    let (server, _env, app, session) = connected_session(root.path()).await;
    let (dir, visit) = browsing(&app, &session).await;
    let document = app.documents().open(FilesPlace { session, dir, visit }, name.into()).unwrap();
    until("the file is loaded", LONG, || document.state().status == DocumentStatus::Ready).await;
    assert!(document.state().partial);

    let read = server.sftp().moved();
    assert_eq!(document.line_at(1_600_000 * line + 5).await, Some(1_600_001));
    assert_eq!(document.line_at(1_500_000 * line).await, Some(1_500_001));
    let at = document.locate("1650001".into()).await.unwrap();
    assert_eq!(at, 1_650_000 * line);
    let query = "/01234567 'quoted' back\\slash".to_owned();
    let start = 1_234_567 * line + 19;
    let found = Ok(Some(FoundText {
        start,
        end: start + query.len() as u64,
    }));
    assert_eq!(document.find(query.clone(), 0, true).await, found);
    assert_eq!(document.find(query.clone(), text.len() as u64, false).await, found);
    assert_eq!(document.find(query, start + 1, true).await, Ok(None));
    assert_eq!(server.sftp().moved(), read);

    let part = document.part(PartAt::Around { offset: at }).await.unwrap();
    assert!(part.text == text[part.start as usize..part.end as usize]);
    assert!(part.text[(at - part.start) as usize..].starts_with("01650000 GET"));
    shutdown_with_timeout(app).await;
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_rotated_or_truncated_log_ends_the_document() {
    use rokan_app::documents::{Document, DocumentStatus, PartAt};
    use rokan_app::files::FilesPlace;
    const SIZE: u64 = 200 * 1024 * 1024;
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("access.log");
    let fill = || {
        fs::write(&path, "an old line\n".repeat(30_000)).unwrap();
        fs::File::options().write(true).open(&path).unwrap().set_len(SIZE).unwrap();
    };
    fill();
    let (_server, _env, app, session) = connected_session(root.path()).await;
    let (dir, visit) = browsing(&app, &session).await;
    let document = app.documents().open(FilesPlace { session, dir, visit }, "access.log".into()).unwrap();
    let ready = async |document: &Document, size: u64| {
        until("the file is loaded", LONG, || document.state().status != DocumentStatus::Loading).await;
        assert_eq!((document.state().status, document.state().size), (DocumentStatus::Ready, size));
    };
    let failed = |document: &Document| matches!(document.state().status, DocumentStatus::Failed { .. });
    ready(&document, SIZE).await;

    fs::rename(&path, root.path().join("access.log.1")).unwrap();
    fs::write(&path, "a zebra\n").unwrap();
    assert!(document.find("zebra".into(), 0, true).await.is_err());
    assert!(failed(&document));
    document.reload(None);
    ready(&document, 8).await;

    fill();
    document.reload(None);
    ready(&document, SIZE).await;
    fs::File::options().write(true).open(&path).unwrap().set_len(6400).unwrap();
    assert!(document.part(PartAt::Around { offset: SIZE / 2 }).await.is_err());
    assert!(failed(&document));
    shutdown_with_timeout(app).await;
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_host_script_ends_with_its_caller() {
    let root = tempfile::tempdir().unwrap();
    let (_server, _env, backend, profile) = sftp_backend(root.path()).await;
    let route = backend.open_files(profile.id, false, None).await.unwrap().route();
    let run = |script: String| backend.host_output(profile.id, route.clone(), script);
    assert_eq!(run("printf 'a b'".into()).await.unwrap().unwrap(), b"a b");
    assert_eq!(run("echo a; exit 64".into()).await.unwrap(), None);

    let marks = root.path().join("marks");
    let size = || fs::metadata(&marks).map_or(0, |meta| meta.len());
    let endless = run(format!("while :; do echo x >>'{}'; sleep 0.05; done", marks.display()));
    tokio::select! {
        _ = endless => panic!("the script never ends"),
        () = until("the script runs", LONG, || size() > 4) => {}
    }
    until("the script has ended", LONG, || {
        let before = size();
        std::thread::sleep(Duration::from_millis(500));
        size() == before
    })
    .await;
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_folder_that_never_answers_holds_up_nothing_else() {
    use rokan_app::files::FilesPlace;
    let root = tempfile::tempdir().unwrap();
    for dir in ["lost", "near"] {
        fs::create_dir(root.path().join(dir)).unwrap();
    }
    let (server, _env, app, session) = connected_session(root.path()).await;
    browsing(&app, &session).await;
    let files = app.files();
    files.go(session.clone(), root.path().to_str().unwrap().to_owned()).await.unwrap();
    let state = files.state(session.clone());
    let place = FilesPlace {
        session: session.clone(),
        dir: state.path.clone(),
        visit: state.visit,
    };
    let opened = || server.sftp().ops().iter().filter(|op| op.starts_with("opendir")).count();
    let before = opened();
    server.sftp().stall("opendir", 1);
    files.point(place.clone(), Some("lost".into()));
    until("the folder was asked for", Duration::from_secs(10), || opened() > before).await;
    let limit = Duration::from_secs(2);
    let refreshed = tokio::time::timeout(limit, files.refresh(session.clone())).await;
    refreshed.expect("a refresh waited").unwrap();
    let made = files.make_folder(session.clone(), state.path.clone(), state.visit, "made".into());
    tokio::time::timeout(limit, made).await.expect("a new folder waited").unwrap();
    let entered = files.enter(session.clone(), state.path.clone(), files.state(session.clone()).visit, "near".into());
    tokio::time::timeout(limit, entered).await.expect("another folder waited").unwrap();
    assert!(files.state(session.clone()).path.ends_with("/near"));
    shutdown_with_timeout(app).await;
}

async fn edit_notes(app: &App, session: String) -> PathBuf {
    let (dir, visit) = browsing(app, &session).await;
    let transfers = app.transfers();
    let opened = tokio::time::timeout(LONG, transfers.edit(session, dir, visit, "notes.txt".into()))
        .await
        .expect("no end within 30 s")
        .unwrap();
    PathBuf::from(opened)
}

async fn saved(transfers: &Transfers, path: &Path, content: &[u8], later: u64) {
    fs::write(path, content).unwrap();
    let file = fs::File::options().write(true).open(path).unwrap();
    file.set_modified(SystemTime::now() + Duration::from_secs(60 * later)).unwrap();
    transfers.check_edits().await;
    tokio::time::sleep(Duration::from_millis(1100)).await;
    transfers.check_edits().await;
}

async fn checked_until(what: &str, transfers: &Transfers, done: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !done() {
        assert!(Instant::now() < deadline, "{what} not reached within 30 s");
        transfers.check_edits().await;
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

fn uploads_done(transfers: &Transfers) -> usize {
    let rows = transfers.state().rows.into_iter();
    rows.filter(|row| row.direction == TransferDirection::Upload && row.state == TransferState::Done)
        .count()
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn an_edited_file_goes_back_with_its_mode() {
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir().unwrap();
    let remote = root.path().join("notes.txt");
    fs::write(&remote, b"first").unwrap();
    fs::set_permissions(&remote, fs::Permissions::from_mode(0o640)).unwrap();
    let (_server, env, app, session) = connected_session(root.path()).await;
    let transfers = app.transfers();
    let path = edit_notes(&app, session).await;
    assert!(path.starts_with(env.data.path().join("edits")), "{path:?}");
    assert_eq!(fs::read(&path).unwrap(), b"first");

    saved(&transfers, &path, b"second", 1).await;
    checked_until("the upload back done", &transfers, || uploads_done(&transfers) == 1).await;
    assert_eq!(fs::read(&remote).unwrap(), b"second");
    assert_eq!(fs::metadata(&remote).unwrap().permissions().mode() & 0o777, 0o640);

    saved(&transfers, &path, b"second, longer", 2).await;
    checked_until("the next upload back ended", &transfers, || {
        uploads_done(&transfers) == 2 || !transfers.state().conflicts.is_empty()
    })
    .await;
    assert!(transfers.state().conflicts.is_empty());
    assert_eq!(fs::read(&remote).unwrap(), b"second, longer");
    assert_eq!(fs::metadata(&remote).unwrap().permissions().mode() & 0o777, 0o640);

    shutdown_with_timeout(app).await;
    assert!(!path.exists() && !path.parent().unwrap().exists(), "{path:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_changed_on_the_server_is_asked_about() {
    let root = tempfile::tempdir().unwrap();
    let remote = root.path().join("notes.txt");
    fs::write(&remote, b"first").unwrap();
    let (_server, _env, app, session) = connected_session(root.path()).await;
    let transfers = app.transfers();
    let path = edit_notes(&app, session).await;
    fs::write(&remote, b"changed on the server").unwrap();
    let file = fs::File::options().write(true).open(&remote).unwrap();
    file.set_modified(SystemTime::now() + Duration::from_secs(3600)).unwrap();

    let state = |id: &str| transfers.state().rows.into_iter().find(|row| row.id == id).map(|row| row.state);
    let mut answered = Vec::new();
    for (later, content, choice) in [(1, &b"local"[..], ConflictChoice::Skip), (2, b"local, longer", ConflictChoice::Overwrite)] {
        saved(&transfers, &path, content, later).await;
        let asked = || transfers.state().conflicts.into_iter().find(|conflict| !answered.contains(&conflict.id));
        until("the upload back asked", LONG, || asked().is_some()).await;
        let conflict = asked().unwrap();
        assert!(conflict.changed);
        assert_eq!(fs::read(&remote).unwrap(), b"changed on the server");
        transfers.resolve(conflict.id.clone(), choice, false).unwrap();
        until("the answered row done", LONG, || state(&conflict.transfer) == Some(TransferState::Done)).await;
        answered.push(conflict.id);
    }
    assert_eq!(fs::read(&remote).unwrap(), b"local, longer");

    fs::write(&path, b"not sent").unwrap();
    shutdown_with_timeout(app).await;
    assert_eq!(fs::read(&path).unwrap(), b"not sent");
}

#[tokio::test(flavor = "multi_thread")]
async fn shared_dial_prompt_survives_close() {
    let env = Env::new();
    let mut config = ServerConfig::default();
    config.methods.truncate(1);
    assert_eq!(format!("{:?}", config.methods), "[[Password]]");
    let server = TestServer::start(config).await;
    let backend = env.backend();
    let pending_opens = Arc::new(AtomicUsize::new(0));
    let probe = Arc::new(probe::Probe {
        inner: backend.clone(),
        pending_opens: pending_opens.clone(),
    });
    let app = App::with_backend(probe, Arc::new(Quiet), Handle::current());
    app.start(system());
    until("boot finished", WAIT, || app.state().boot != BootState::Starting).await;
    assert_eq!(app.state().boot, BootState::Ready);
    let profile = create(&backend, draft("ssh", "127.0.0.1", server.port(), vec![AuthRef::Password]), SecretChange::Keep).await;
    trust_server(&backend, &profile, &server).await;

    let (sessions, prompts) = (app.sessions(), app.prompts());
    let first = sessions.connect(profile.id.to_string());
    let second = sessions.connect(profile.id.to_string());
    until("both opens waiting on the dial", WAIT, || pending_opens.load(Ordering::SeqCst) == 2).await;
    until("password prompt", WAIT, || !prompts.state().pending.is_empty()).await;
    let pending = prompts.state().pending;
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].kind, PromptKind::Password { user: "u".into() });
    sessions.close_session(first);
    assert_eq!(prompts.state().pending, pending);

    prompts.answer_password(pending[0].id, Some("secret".into())).unwrap();
    let status = |id: &str| sessions.state().sessions.into_iter().find(|s| s.id == id).map(|s| s.status);
    until("second session connected", WAIT, || status(&second) == Some(SessionStatus::Connected)).await;
    assert_eq!(sessions.state().sessions.len(), 1);
    assert!(prompts.state().pending.is_empty());
    assert_eq!(server.open_connections(), 1);
    app.shutdown();
}

#[cfg(feature = "mock")]
async fn deploy_and_trust_preconditions(backend: &dyn Backend, profile: &ConnectionProfile, key: Uuid, presented: PublicKey) {
    use rokan_core::connections::{ConnectionError, ConnectionField, VerifyStatus};
    use rokan_core::ssh::{DeployRequest, DeployTarget};
    let here = DeployTarget {
        endpoint: Endpoint {
            host: profile.host.clone(),
            port: profile.port,
        },
        user: profile.user.clone(),
    };
    let elsewhere = DeployTarget {
        user: "other".into(),
        ..here.clone()
    };
    let missing = Uuid::from_u128(77);
    for request in [
        DeployRequest::Resume {
            id: missing,
            expected: here.clone(),
        },
        DeployRequest::Verify {
            id: missing,
            expected: here.clone(),
        },
        DeployRequest::New { expected: elsewhere },
    ] {
        let refused = backend.deploy(profile.id, key, request).await;
        assert!(matches!(refused, Err(BackendError::Manager(ManagerError::DeploymentChanged))), "{refused:?}");
    }

    let at = here.endpoint.clone();
    let resolve = |revision: u64, endpoint: Endpoint, key: &PublicKey, seen: TrustKind, shown: Vec<String>| {
        backend.resolve_host_key(profile.id, revision, endpoint, key.clone(), seen, shown)
    };
    let changed = |result: Result<(), BackendError>| {
        assert!(
            matches!(result, Err(BackendError::Manager(ManagerError::Profile(ConnectionError::RouteChanged)))),
            "{result:?}"
        );
    };
    let mismatch = |result: Result<(), BackendError>| {
        assert!(
            matches!(
                result,
                Err(BackendError::Manager(ManagerError::HostKey {
                    state: TrustState::Mismatch { .. },
                    ..
                }))
            ),
            "{result:?}"
        );
    };
    changed(resolve(profile.revision + 1, at.clone(), &presented, TrustKind::Unknown, vec![]).await);
    let moved = Endpoint {
        port: at.port + 1,
        ..at.clone()
    };
    changed(resolve(profile.revision, moved, &presented, TrustKind::Unknown, vec![]).await);
    let other = ed25519_key(0xB1).public_key().clone();
    resolve(profile.revision, at.clone(), &other, TrustKind::Unknown, vec![]).await.unwrap();
    mismatch(resolve(profile.revision, at.clone(), &presented, TrustKind::Unknown, vec![]).await);
    mismatch(resolve(profile.revision, at.clone(), &presented, TrustKind::Mismatch, vec!["SHA256:shown".into()]).await);
    resolve(profile.revision, at.clone(), &presented, TrustKind::Mismatch, vec![fingerprint(&other)])
        .await
        .unwrap();
    let trusted = backend.trusted_host_keys(at).await.unwrap();
    assert!(matches!(&trusted[..], [only] if only.key_data() == presented.key_data()), "{trusted:?}");

    let before = backend.connection(profile.id).await.unwrap().unwrap();
    let deployed = backend.deploy(profile.id, key, DeployRequest::New { expected: here }).await.unwrap();
    assert_eq!(deployed.verify, VerifyStatus::Verified);
    let after = backend.connection(profile.id).await.unwrap().unwrap();
    assert_eq!(after.auth.first(), Some(&AuthRef::Key(key)));
    assert_eq!((after.revision, after.edit_version), (before.revision + 1, before.edit_version + 1));

    let fresh = ed25519_key(0xB2).public_key().clone();
    let renamed = PublicKey::new(fresh.key_data().clone(), "renamed");
    for (name, host, spelling) in [("v6", "::1", "[::1]"), ("dns", "db.example", "Db.EXAMPLE")] {
        let new = draft(name, host, 22, vec![AuthRef::Password]);
        let hop = backend.save_connection(None, new, None, SecretChange::Keep, SecretChange::Keep).await.unwrap();
        let canonical = Endpoint {
            host: hop.host.clone(),
            port: hop.port,
        };
        let other = Endpoint {
            host: spelling.into(),
            port: hop.port,
        };
        let trust = |at: &Endpoint, key: &PublicKey| backend.resolve_host_key(hop.id, hop.revision, at.clone(), key.clone(), TrustKind::Unknown, vec![]);
        trust(&other, &fresh).await.unwrap();
        let trusted = backend.trusted_host_keys(canonical.clone()).await.unwrap();
        assert!(matches!(&trusted[..], [only] if only.key_data() == fresh.key_data()), "{spelling}: {trusted:?}");
        let again = trust(&canonical, &renamed).await;
        assert!(
            matches!(
                again,
                Err(BackendError::Manager(ManagerError::HostKey {
                    state: TrustState::Trusted,
                    ..
                }))
            ),
            "{spelling}: {again:?}"
        );
        assert_eq!(backend.trusted_host_keys(other.clone()).await.unwrap().len(), 1, "{spelling}");
        backend.remove_host_key(other, renamed.clone()).await.unwrap();
        assert!(backend.trusted_host_keys(canonical).await.unwrap().is_empty(), "{spelling}");
    }
    let bad = Endpoint {
        host: "bad host".into(),
        port: 22,
    };
    let invalid = |result: Result<(), BackendError>| {
        assert!(
            matches!(result, Err(BackendError::Connection(ConnectionError::Invalid(ConnectionField::Host)))),
            "{result:?}"
        );
    };
    invalid(backend.trusted_host_keys(bad.clone()).await.map(drop));
    invalid(backend.remove_host_key(bad, fresh).await);
}

#[cfg(feature = "mock")]
#[tokio::test(flavor = "multi_thread")]
async fn mock_and_real_share_deploy_and_trust_preconditions() {
    use rokan_app::backend::mock::{MockBackend, MockScenario};
    let user_key = ed25519_key(0x44);
    let remote = tempfile::tempdir().unwrap();
    let server = TestServer::start(ServerConfig {
        exec_home: Some(remote.path().to_owned()),
        authorized_keys: vec![user_key.public_key().clone()],
        ..ServerConfig::default()
    })
    .await;
    let text = || Zeroizing::new(user_key.to_openssh(LineEnding::LF).unwrap().to_string());

    let env = Env::new();
    let real = env.ready().await;
    let password = secret(server.exec_password().unwrap());
    let profile = create(&real, draft("ssh", "127.0.0.1", server.port(), vec![AuthRef::Password]), password).await;
    let key = real.import_key("user".into(), text(), None).await.unwrap();
    deploy_and_trust_preconditions(&*real, &profile, key.id, host_key()).await;

    let mock = MockBackend::new(MockScenario::FirstRun);
    mock.lock_data_dir().await.unwrap();
    mock.open_vault(Arc::new(NoPrompts)).await.unwrap();
    let draft = draft("ssh", "127.0.0.1", server.port(), vec![AuthRef::Password]);
    let profile = mock.save_connection(None, draft, None, SecretChange::Keep, SecretChange::Keep).await.unwrap();
    let key = mock.import_key("user".into(), text(), None).await.unwrap();
    deploy_and_trust_preconditions(&*mock, &profile, key.id, host_key()).await;
}

fn forward_input(draft: &ForwardDraft) -> ForwardInput {
    ForwardInput {
        connection: draft.connection.to_string(),
        name: draft.name.clone(),
        kind: match draft.kind {
            ForwardKind::Local => ForwardKindView::Local,
            ForwardKind::Remote => ForwardKindView::Remote,
            ForwardKind::Dynamic => ForwardKindView::Dynamic,
        },
        bind: draft.bind.clone(),
        port: draft.port.to_string(),
        target_host: draft.target_host.clone(),
        target_port: draft.target_port.to_string(),
        auto_start: draft.auto_start,
    }
}

async fn booted_real() -> (Env, Arc<RealBackend>, Arc<App>) {
    let env = Env::new();
    let backend = env.backend();
    let app = booted(backend.clone()).await;
    (env, backend, app)
}

#[cfg(feature = "mock")]
#[tokio::test(flavor = "multi_thread")]
async fn validation_matches_core() {
    use rokan_app::backend::mock::{MockBackend, MockScenario};
    let env = Env::new();
    let backends: [Arc<dyn Backend>; 2] = [env.backend(), MockBackend::new(MockScenario::FirstRun)];
    let mut seen = Vec::new();
    for backend in backends {
        let app = booted(backend.clone()).await;
        let connection = backend
            .save_connection(
                None,
                draft("ssh", "127.0.0.1", 22, vec![AuthRef::Password]),
                None,
                SecretChange::Keep,
                SecretChange::Keep,
            )
            .await
            .unwrap()
            .id;
        let base = |kind| forward_draft(connection, kind, 8080, 5432);
        let with = |kind, change: fn(&mut ForwardDraft)| {
            let mut draft = base(kind);
            change(&mut draft);
            draft
        };
        let cases = [
            with(ForwardKind::Local, |d| d.port = 0),
            with(ForwardKind::Remote, |d| d.port = 0),
            with(ForwardKind::Dynamic, |d| d.port = 0),
            with(ForwardKind::Local, |d| d.bind = "0.0.0.0".into()),
            with(ForwardKind::Dynamic, |d| d.bind = "localhost".into()),
            with(ForwardKind::Remote, |d| d.bind = "127.0.0.1\0".into()),
            with(ForwardKind::Local, |d| d.target_host = "db\0internal".into()),
            with(ForwardKind::Local, |d| d.target_host = " \t".into()),
            with(ForwardKind::Remote, |d| d.target_host = String::new()),
            with(ForwardKind::Local, |d| d.target_port = 0),
            with(ForwardKind::Remote, |d| d.target_port = 0),
            with(ForwardKind::Local, |d| d.connection = Uuid::from_u128(77)),
        ];
        let mut errors = Vec::new();
        for draft in cases {
            let error = backend.save_forward(None, draft.clone()).await.unwrap_err();
            errors.push(format!("{error:?}"));
            let shown = app.forwards().save(None, forward_input(&draft)).await.unwrap_err();
            assert!(!shown.to_string().is_empty(), "{draft:?}");
        }
        let missing = backend.save_forward(Some(Uuid::from_u128(78)), base(ForwardKind::Local)).await.unwrap_err();
        errors.push(format!("{missing:?}"));
        assert!(backend.forwards().await.unwrap().is_empty());
        seen.push(errors);
        app.shutdown();
    }
    assert_eq!(seen[0], seen[1]);
    assert!(seen[0][0].contains("Invalid(Port)"), "{:?}", seen[0]);
    assert!(seen[0][11].contains("NotFound"), "{:?}", seen[0]);
}

#[cfg(feature = "mock")]
#[tokio::test(flavor = "multi_thread")]
async fn import_keeps_the_records_groups_alike_on_both_backends() {
    use rokan_app::backend::mock::{MockBackend, MockScenario};
    use rokan_core::import::{AuthSpec, Batch, ImportChoices, ImportGroup, Origin, Record, Source};
    let record = |name: &str, host: &str, group: &[&str]| Record {
        name: name.into(),
        host: host.into(),
        port: 22,
        user: "u".into(),
        group: group.iter().map(|part| (*part).to_owned()).collect(),
        notes: String::new(),
        auth: vec![AuthSpec::Password],
        jump: vec![],
        proxy: None,
        known_hosts: None,
        password: None,
        proxy_password: None,
        incomplete: vec![],
        ignored: vec![],
        origin: Origin {
            file: PathBuf::from("config"),
            line: None,
        },
    };
    let env = Env::new();
    let backends: [Arc<dyn Backend>; 2] = [env.backend(), MockBackend::new(MockScenario::FirstRun)];
    let mut seen = Vec::new();
    for backend in backends {
        let app = booted(backend.clone()).await;
        let old = backend.create_group(None, "old".into()).await.unwrap().id;
        backend.create_group(None, "ops".into()).await.unwrap();
        let mut kept = Vec::new();
        for (name, host) in [("beta", "10.0.0.2"), ("delta", "10.0.0.4")] {
            let draft = ConnectionDraft {
                group: Some(old),
                ..draft(name, host, 22, vec![AuthRef::Password])
            };
            kept.push(
                backend
                    .save_connection(None, draft, None, SecretChange::Keep, SecretChange::Keep)
                    .await
                    .unwrap(),
            );
        }
        let batch = Arc::new(Batch {
            source: Source::SshConfig,
            records: vec![
                record("alpha", "10.0.0.1", &["ops", "db"]),
                record("beta", "10.0.0.2", &["ops"]),
                record("gamma", "10.0.0.3", &[]),
                record("delta", "10.0.0.4", &[]),
            ],
            skipped: vec![],
        });
        backend.preview_import(batch.clone()).await.unwrap();
        let overwrite = |profile: &ConnectionProfile| Action::Overwrite {
            id: profile.id,
            revision: profile.revision,
            edit_version: profile.edit_version,
        };
        let choices = ImportChoices {
            actions: vec![(0, Action::Create), (1, overwrite(&kept[0])), (2, Action::Create), (3, overwrite(&kept[1]))],
            keys: vec![],
            group: ImportGroup::Keep,
        };
        backend.commit_import(batch, choices).await.unwrap();
        let groups = backend.groups().await.unwrap();
        let path = |mut id: Option<Uuid>| {
            let mut names = Vec::new();
            while let Some(group) = id.and_then(|id| groups.iter().find(|group| group.id == id)) {
                names.insert(0, group.name.clone());
                id = group.parent;
            }
            names.join("/")
        };
        let mut placed: Vec<_> = backend.connections().await.unwrap().into_iter().map(|p| (p.name, path(p.group))).collect();
        placed.sort();
        let mut paths: Vec<_> = groups.iter().map(|group| path(Some(group.id))).collect();
        paths.sort();
        seen.push((placed, paths));
        app.shutdown();
    }
    assert_eq!(seen[0], seen[1]);
    let placed = [("alpha", "ops/db"), ("beta", "ops"), ("delta", "old"), ("gamma", "")];
    assert_eq!(seen[0].0, placed.map(|(name, path)| (name.to_owned(), path.to_owned())));
    assert_eq!(seen[0].1, ["old", "ops", "ops/db"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn real_backend_forward_roundtrip() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{TcpListener, TcpStream};
    let echo = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let echo_port = echo.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = echo.accept().await {
            tokio::spawn(async move {
                let (mut read, mut write) = socket.split();
                let _ = tokio::io::copy(&mut read, &mut write).await;
            });
        }
    });
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();

    let (_env, backend, app) = booted_real().await;
    let server = TestServer::start(ServerConfig::default()).await;
    let profile = create(&backend, draft("ssh", "127.0.0.1", server.port(), vec![AuthRef::Password]), secret("secret")).await;
    trust_server(&backend, &profile, &server).await;

    let forwards = app.forwards();
    let id = forwards
        .save(None, forward_input(&forward_draft(profile.id, ForwardKind::Local, port, echo_port)))
        .await
        .unwrap();
    forwards.start(id.clone()).await.unwrap();
    let row = || forwards.state().rows.into_iter().find(|row| row.id == id).unwrap();
    assert_eq!(row().state, ForwardState::Running);

    let mut client = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    client.write_all(b"rokan-forward-1").await.unwrap();
    let mut back = [0; 15];
    tokio::time::timeout(WAIT, client.read_exact(&mut back)).await.unwrap().unwrap();
    assert_eq!(&back, b"rokan-forward-1");
    until("traffic in the snapshot", WAIT, || {
        let row = row();
        row.sent > 0 && row.received > 0 && row.total == 1
    })
    .await;
    assert_eq!(server.forwards(), [("127.0.0.1".to_owned(), u32::from(echo_port))]);
    drop(client);

    forwards.stop(id.clone()).await;
    assert_eq!(row().state, ForwardState::Stopped);
    TcpListener::bind(("127.0.0.1", port)).await.expect("the forward's port was not released");
    app.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn stopping_a_start_at_its_prompt_releases_the_port() {
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let (_env, backend, app) = booted_real().await;
    let mut config = ServerConfig::default();
    config.methods.truncate(1);
    let server = TestServer::start(config).await;
    let profile = create(&backend, draft("ssh", "127.0.0.1", server.port(), vec![AuthRef::Password]), SecretChange::Keep).await;
    trust_server(&backend, &profile, &server).await;

    let (forwards, prompts) = (app.forwards(), app.prompts());
    let id = forwards
        .save(None, forward_input(&forward_draft(profile.id, ForwardKind::Local, port, 9)))
        .await
        .unwrap();
    let starting = tokio::spawn({
        let (forwards, id) = (forwards.clone(), id.clone());
        async move { forwards.start(id).await }
    });
    until("password prompt", WAIT, || !prompts.state().pending.is_empty()).await;
    tokio::time::timeout(WAIT, forwards.stop(id.clone())).await.expect("stop waited for the prompt");
    until("the forward's port released", WAIT, || std::net::TcpListener::bind(("127.0.0.1", port)).is_ok()).await;
    until("prompt withdrawn", WAIT, || prompts.state().pending.is_empty()).await;
    tokio::time::timeout(WAIT, starting)
        .await
        .expect("start waited for the prompt")
        .unwrap()
        .unwrap();
    assert_eq!(forwards.state().rows[0].state, ForwardState::Stopped);
    app.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn real_backend_tests_a_draft() {
    let (_env, backend, app) = booted_real().await;
    let server = TestServer::start(ServerConfig::default()).await;
    let (editor, prompts) = (app.editor(), app.prompts());
    editor.open(None, None).await.unwrap();
    editor.set_text(EditorField::Host, "127.0.0.1".into());
    editor.set_text(EditorField::Port, server.port().to_string());
    editor.set_text(EditorField::User, "u".into());
    editor.set_auth(vec![AuthChoice::Password]);
    editor.set_password(Some("secret".into()));
    editor.test();
    until("host key prompt", WAIT, || !prompts.state().pending.is_empty()).await;
    let prompt = prompts.state().pending[0].clone();
    assert!(matches!(prompt.kind, PromptKind::HostKey { .. }), "{prompt:?}");
    assert_eq!(prompt.name, "127.0.0.1");
    prompts.answer_host_key(prompt.id, true).unwrap();
    until("test finished", WAIT, || !matches!(editor.state().test, TestView::Running)).await;
    let state = editor.state();
    let TestView::Passed { text, .. } = &state.test else { panic!("{state:?}") };
    assert!(text.ends_with(&fingerprint(&host_key())), "{text}");
    assert_eq!(state.test_passes, 1);
    assert!(backend.connections().await.unwrap().is_empty());
    app.shutdown();
}

#[cfg(feature = "mock")]
#[test]
fn isolated_app_boots_ready() {
    let env = Env::new();
    let path = |dir: &TempDir| dir.path().to_str().unwrap().to_owned();
    let app = App::isolated(path(&env.data), path(&env.home), String::new(), Arc::new(Quiet));
    app.start(system());
    let deadline = Instant::now() + WAIT;
    while app.state().boot == BootState::Starting || app.hosts().state().loading {
        assert!(Instant::now() < deadline, "isolated app still booting");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(app.state().boot, BootState::Ready);
    assert_eq!(app.hosts().state().total, 0);
    app.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn real_backend_revokes_a_deployed_key() {
    use rokan_app::deployments::RevokeAction;
    use rokan_core::connections::{Found, RevokeStatus, ServerCheck, WriteStatus};
    use rokan_core::ssh::{DeployRequest, DeployTarget};
    let remote = tempfile::tempdir().unwrap();
    let server = TestServer::start(ServerConfig {
        exec_home: Some(remote.path().to_owned()),
        ..ServerConfig::default()
    })
    .await;
    let (_env, backend, app) = booted_real().await;
    let password = secret(server.exec_password().unwrap());
    let profile = create(&backend, draft("ssh", "127.0.0.1", server.port(), vec![AuthRef::Password]), password).await;
    trust_server(&backend, &profile, &server).await;
    let key = backend.generate_key("k".into()).await.unwrap();
    let target = DeployTarget {
        endpoint: endpoint(server.port()),
        user: profile.user.clone(),
    };
    let deployed = within("the deploy", backend.deploy(profile.id, key.id, DeployRequest::New { expected: target }))
        .await
        .unwrap();
    assert_eq!(deployed.write, WriteStatus::Written);
    let line = deployed.line.clone().unwrap();
    let authorized = remote.path().join(".ssh/authorized_keys");
    assert_eq!(fs::read_to_string(&authorized).unwrap(), format!("{line}\n"));

    let keys = app.keys();
    keys.reload().await.unwrap();
    keys.select(key.id.to_string());
    let row = || keys.state().selected.unwrap().deployments.remove(0).status;
    assert_eq!(row().revoke_action, Some(RevokeAction::Revoke));
    let Err(AppError::RevokeFirst { targets, .. }) = keys.delete(key.id.to_string(), vec![]).await else {
        panic!()
    };
    assert_eq!(targets.len(), 1);
    assert_eq!(targets[0].deployment, deployed.id.to_string());
    assert!(targets[0].manual_reason.is_none());
    within("the revoke", keys.revoke(profile.id.to_string(), deployed.id.to_string(), false))
        .await
        .unwrap();
    let stored = backend.deployments_for_connection(profile.id).await.unwrap();
    assert_eq!(
        stored[0].revoke,
        Some(RevokeStatus::Revoked {
            found: Found::Line,
            manual: false,
            server: ServerCheck::Refused
        })
    );
    assert_eq!(fs::read_to_string(&authorized).unwrap(), format!("{:<1$}\n", "#", line.len()));
    let status = row();
    assert_eq!((status.revoke.as_deref(), status.revoke_action), (Some("Revoked"), None));
    app.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn real_root_change_reopens_and_accepts_only_new_recovery_words() {
    let home = tempfile::tempdir().unwrap();
    let server = TestServer::start(ServerConfig {
        exec_home: Some(home.path().to_owned()),
        authorized_file: true,
        ..ServerConfig::default()
    })
    .await;
    let (env, backend, app) = booted_real().await;
    let keys = app.keys();
    let key = keys.generate("root change".into()).await.unwrap();
    let id = Uuid::parse_str(&key).unwrap();
    let profile = create(
        &backend,
        draft("fixture", "127.0.0.1", server.port(), vec![AuthRef::Password, AuthRef::Key(id)]),
        secret(server.exec_password().unwrap()),
    )
    .await;
    trust_server(&backend, &profile, &server).await;
    let request = rokan_core::ssh::DeployRequest::New {
        expected: rokan_core::ssh::DeployTarget {
            endpoint: endpoint(server.port()),
            user: profile.user.clone(),
        },
    };
    let old_line = backend.deploy(profile.id, id, request).await.unwrap();
    let revision = backend.connection(profile.id).await.unwrap().unwrap().revision;
    backend
        .save_connection(
            Some(profile.id),
            draft("fixture", "127.0.0.1", server.port(), vec![AuthRef::Password, AuthRef::Key(id)]),
            Some(revision),
            SecretChange::Keep,
            SecretChange::Keep,
        )
        .await
        .unwrap();
    assert_eq!(old_line.write, rokan_core::connections::WriteStatus::Written);
    app.set_password(None, "pw".into()).await.unwrap();
    let old = app.recovery_words(Some("pw".into())).await.unwrap();
    let discarded = keys.change_root_start(Some("pw".into())).await.unwrap();
    app.shutdown();
    drop((keys, app, backend));
    let backend = env.backend();
    let deadline = Instant::now() + Duration::from_secs(70);
    while let Err(BackendError::DataDir(DataDirError::Locked)) = backend.lock_data_dir().await {
        assert!(Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let app = booted(backend.clone()).await;
    app.unlock("pw".into()).await;
    let keys = app.keys();
    keys.reload().await.unwrap();
    assert!(keys.change_root_confirm().await.is_err());
    let new = keys.change_root_start(Some("pw".into())).await.unwrap();
    assert_ne!(new.root_id, discarded.root_id);
    keys.change_root_confirm().await.unwrap();
    app.lock().await;
    app.unlock("pw".into()).await;
    assert!(!app.state().lock.locked);
    let records = backend.deployments_for_key(id).await.unwrap();
    assert_eq!(records, [old_line]);
    assert_eq!(
        fs::read_to_string(home.path().join(".ssh/authorized_keys")).unwrap(),
        format!("{}\n", records[0].line.as_ref().unwrap())
    );
    assert!(app.settings().state().recovery_saved);
    app.lock().await;
    assert!(app.unlock_recovery(old.words.clone()).await.is_err());
    app.unlock_recovery(new.words.clone()).await.unwrap();
    assert!(!app.state().lock.locked);
    app.shutdown();
    drop((keys, app, backend));
    env.keystore.delete().unwrap();
    let backend = env.backend();
    let deadline = Instant::now() + Duration::from_secs(70);
    while let Err(BackendError::DataDir(DataDirError::Locked)) = backend.lock_data_dir().await {
        assert!(Instant::now() < deadline);
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let app = App::with_backend(backend.clone(), Arc::new(Quiet), Handle::current());
    app.start(system());
    until("orphaned boot", WAIT, || app.state().boot != BootState::Starting).await;
    assert!(matches!(app.state().boot, BootState::RootMissing { recoverable: true, .. }));
    assert!(app.recover(old.words, None).await.is_err());
    app.recover(new.words, None).await.unwrap();
    assert!(backend.keys().await.unwrap().iter().any(|key| key.id == id));
    app.shutdown();
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn containers_read_compose_and_match_stopped_images_without_a_terminal() {
    use rokan_app::containers::{ContainerStatus, Tab};
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("compose.yaml");
    fs::write(&file, "services: {}\n").unwrap();
    let answers = ExecAnswers::new();
    let server = TestServer::start(ServerConfig {
        sftp: Some(SftpConfig::new(root.path().to_owned())),
        exec_answers: Some(answers.clone()),
        ..Default::default()
    })
    .await;
    let (_env, backend, app) = booted_real().await;
    let profile = create(
        &backend,
        draft("docker", "127.0.0.1", server.port(), vec![AuthRef::Password]),
        secret(server.exec_password().unwrap()),
    )
    .await;
    trust_server(&backend, &profile, &server).await;
    let id = "a".repeat(64);
    let image = format!("sha256:{}", "b".repeat(64));
    let listing = format!(
        r#"
==> ps <==
{{"ID":"{id}","Names":"old","Image":"acme/app:old","State":"exited","Status":"Exited (0)"}}
==> stats <==
==> compose <==
[{{"Name":"app","Status":"exited(1)","ConfigFiles":"{}"}}]
==> end <==
"#,
        file.display()
    );
    answers.push("{\"Server\":{\"Version\":\"27.3\"}}\n2.29.7\n");
    answers.push(listing);
    answers.push("");
    answers.push(".\n=\n=\n=\n");
    answers.push(format!(
        r#"{{"Id":"{id}","Name":"/old","Image":"{image}","Config":{{"Image":"acme/app:old"}}}}"#
    ));
    answers.push(format!(r#"{{"ID":"{image}","Repository":"acme/app","Tag":"new","Size":"388MB"}}"#));
    let model = app.containers();
    model.watch_target(profile.id.to_string(), None, false);
    model.set_tab(Tab::Images);
    until("image references", WAIT, || model.state().resource_table.count > 0).await;
    assert_eq!(model.state().status, ContainerStatus::Ready);
    let page = model.resource_rows(Tab::Images, 0, 1);
    let rokan_app::containers::ResourceRow::Image(row) = &page.rows[0] else {
        panic!()
    };
    assert_eq!(row.image.id, image);
    assert_eq!(model.image_users(row.image.id.clone()), ["old"]);
    assert_eq!(model.compose_file("app".into()).await.unwrap(), "services: {}\n");
    fs::write(&file, vec![b'x'; 1024 * 1024 + 1]).unwrap();
    assert!(model.compose_file("app".into()).await.is_err());
    assert_eq!(server.accepted_connections(), 1);
    assert!(server.pty_modes().is_empty());
    assert!(app.sessions().state().sessions.is_empty());
    model.unwatch();
    tokio::task::spawn_blocking(move || app.shutdown()).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn containers_only_prompt_on_explicit_retry() {
    use rokan_app::containers::ContainerStatus;
    let env = Env::new();
    let answers = ExecAnswers::new();
    let mut config = ServerConfig {
        exec_answers: Some(answers.clone()),
        ..Default::default()
    };
    config.methods.truncate(1);
    let server = TestServer::start(config).await;
    let backend = env.backend();
    let app = booted(backend.clone()).await;
    let profile = create(
        &backend,
        draft("docker", "127.0.0.1", server.port(), vec![AuthRef::Password]),
        SecretChange::Keep,
    )
    .await;
    trust_server(&backend, &profile, &server).await;
    let model = app.containers();
    model.watch_target(profile.id.to_string(), None, false);
    until("noninteractive watch", WAIT, || model.state().status == ContainerStatus::ConnectionFailed).await;
    let prompts = app.prompts();
    assert!(prompts.state().pending.is_empty());
    answers.push("{\"Server\":{\"Version\":\"27.3\"}}\n2.29.7\n");
    answers.push("\n==> ps <==\n\n==> end <==\n");
    model.retry();
    until("explicit password prompt", WAIT, || !prompts.state().pending.is_empty()).await;
    let prompt = prompts.state().pending.remove(0);
    assert_eq!(prompt.kind, PromptKind::Password { user: "u".into() });
    prompts.answer_password(prompt.id, Some("secret".into())).unwrap();
    until("authenticated sample", WAIT, || model.state().status == ContainerStatus::Empty).await;
    model.unwatch();
    tokio::task::spawn_blocking(move || app.shutdown()).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn change_root_start_then_confirm_switches_root() {
    let (_env, backend, app) = booted_real().await;
    let profile = create(&backend, draft("web", "web.example", 22, vec![AuthRef::Password]), secret("login")).await;
    let key = backend.generate_key("local".into()).await.unwrap();
    let keys = app.keys();
    let new = keys.change_root_start(None).await.unwrap();
    assert_eq!(new.words.split_whitespace().count(), 24);
    let root = rokan_core::vault::recovery::parse(&new.words).unwrap();
    assert_eq!(
        new.root_id,
        rokan_core::vault::kdf::root_key_id(&root)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    );
    assert_ne!(app.recovery_words(None).await.unwrap().root_id, new.root_id);
    keys.change_root_confirm().await.unwrap();
    assert_eq!(app.recovery_words(None).await.unwrap().root_id, new.root_id);
    assert!(app.settings().state().recovery_saved);
    assert!(keys.change_root_confirm().await.is_err());
    assert_eq!(backend.keys().await.unwrap(), [key]);
    assert_eq!(backend.connections().await.unwrap(), [profile]);
}

#[tokio::test(flavor = "multi_thread")]
async fn abandoned_root_changes_cannot_be_confirmed() {
    for case in ["cancel", "lock", "wrong password"] {
        let env = Env::new();
        let backend = env.backend();
        let app = booted(backend).await;
        let old = app.recovery_words(None).await.unwrap();
        let password = (case != "cancel").then(|| "pw".to_owned());
        if password.is_some() {
            app.set_password(None, "pw".into()).await.unwrap();
        }
        let keys = app.keys();
        let first = keys.change_root_start(password.clone()).await.unwrap();
        match case {
            "lock" => {
                app.lock().await;
                app.unlock("pw".into()).await;
                assert!(!app.state().lock.locked);
            }
            "wrong password" => {
                assert_eq!(keys.change_root_start(Some("wrong".into())).await.unwrap_err().to_string(), "Wrong password");
            }
            _ => keys.change_root_cancel(),
        }
        assert!(keys.change_root_confirm().await.is_err(), "{case}");
        if case != "wrong password" {
            assert_eq!(app.recovery_words(password.clone()).await.unwrap().root_id, old.root_id, "{case}");
            assert_ne!(keys.change_root_start(password).await.unwrap().root_id, first.root_id, "{case}");
        }
    }
}
