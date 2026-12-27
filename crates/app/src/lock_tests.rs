//! Mock tests for vault protection and model behavior across app lock transitions.

use crate::app::{App, AppError, AppSnapshot, BootAction, BootScreen, BootState, Inspected, Listener, ModelId, RootChangeOutcome, failed};
use crate::backend::mock::{MockBackend, MockScenario, PromptStep, TEST_PASSWORD, method, mock_backup, mock_recovery_words};
use crate::backend::{Backend, BackendError, SourceKind};
use crate::errors::error_text;
use crate::forwards::{ForwardInput, ForwardKindView, ForwardRow, ForwardState};
use crate::i18n::Text;
use crate::import::ImportStep;
use crate::sessions::{SessionDot, SessionStatus};
use crate::settings::QuickClick;
use crate::testing::{Recorder, make, settle, system, tick, until};
use rokan_core::import::{ImportPreview, KeyPreview, KeyState};
use rokan_core::ssh::{Disconnect, SessionEvent, UserPrompts};
use rokan_core::vault::open::VaultError;
use rokan_core::vault::recovery::RecoveryError;
use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock, Weak};
use std::time::Duration;
use tokio::runtime::Handle;
use uuid::Uuid;

fn message(id: &'static str) -> AppError {
    AppError::Failed {
        message: Text::new(id).render("en"),
    }
}

fn calls(mock: &MockBackend, op: &str) -> usize {
    mock.calls().iter().filter(|call| call.split(' ').next() == Some(op)).count()
}

fn error(app: &App) -> String {
    app.state().lock.error.unwrap_or_default()
}

async fn protected() -> (Arc<App>, Arc<MockBackend>, Arc<Recorder>) {
    let (app, mock, rec) = make(MockScenario::Populated { connections: 2, groups: 0 }).await;
    app.set_password(None, "a".into()).await.unwrap();
    (app, mock, rec)
}

async fn connected(app: &App, mock: &MockBackend, n: usize) -> String {
    let id = mock.connections().await.unwrap()[n].id;
    let session = app.sessions().connect(id.to_string());
    settle(app).await;
    assert_eq!(status(app, &session), SessionStatus::Connected);
    session
}

fn status(app: &App, session: &str) -> SessionStatus {
    app.sessions().state().sessions.into_iter().find(|s| s.id == session).unwrap().status
}

#[tokio::test]
async fn relock_rejects_queued_credentials_before_verification() {
    for method in [method::DERIVE_ROOT, method::RESET_PASSWORD, method::UNLOCK_RECOVERY] {
        let (app, mock, _rec) = make(MockScenario::Locked).await;
        let before = calls(&mock, method);
        let ops = app.core.ops.lock().await;
        let mut pending = std::pin::pin!(async {
            match method {
                method::DERIVE_ROOT => app.unlock(TEST_PASSWORD.into()).await,
                method::RESET_PASSWORD => app.reset_password(mock_recovery_words(), "new".into()).await,
                _ => assert!(app.unlock_recovery(mock_recovery_words()).await.is_err()),
            }
        });
        assert!(
            pending
                .as_mut()
                .poll(&mut std::task::Context::from_waker(std::task::Waker::noop()))
                .is_pending()
        );
        app.lock().await;
        drop(ops);
        pending.await;
        assert_eq!(calls(&mock, method), before, "{method}");
        assert!(app.state().lock.locked);
    }
}

#[tokio::test]
async fn a_password_vault_starts_locked() {
    let mock = MockBackend::new(MockScenario::Locked);
    let rec = Arc::new(Recorder::default());
    let app = App::with_backend(mock.clone(), rec.clone(), Handle::current());
    rec.reenter(&app);
    app.start(system("en-US"));
    rec.until(|_| app.state().boot != BootState::Starting).await;
    let first = rec.seen().into_iter().find(|seen: &AppSnapshot| seen.boot == BootState::Ready).unwrap();
    assert_eq!(first.screen, BootScreen::Locked);
    assert_eq!(first.lock_generation, 1);
    app.enter_shell();
    assert!(first.lock.locked && first.lock.password && !first.lock.password_unknown);
    settle(&app).await;
    assert_eq!(app.sessions().restore_last().await, 0);
    assert_eq!(calls(&mock, method::COMMANDS), 0);

    let before = mock.calls().len();
    app.unlock(TEST_PASSWORD.into()).await;
    settle(&app).await;
    let lock = app.state().lock;
    assert!(!lock.locked && !lock.unlocking && lock.error.is_none());
    assert_eq!(
        mock.calls()[before..],
        [method::DERIVE_ROOT, method::INSTALL_ROOT, method::QUICK_COMMANDS, method::COSTS]
    );
    assert!(mock.calls().iter().all(|call| !call.contains(TEST_PASSWORD)));
    assert_eq!(calls(&mock, method::COMMANDS), 0);
    for generation in 1..=2 {
        if generation == 2 {
            app.lock().await;
            assert_eq!(app.state().screen, BootScreen::Locked);
            let epoch = app.lock_epoch();
            app.lock().await;
            assert_ne!(app.lock_epoch(), epoch);
            assert_eq!(app.state().lock_generation, generation);
            app.unlock(TEST_PASSWORD.into()).await;
        }
        assert_eq!(app.state().screen, BootScreen::Shell);
        app.enter_shell();
        app.enter_shell();
        settle(&app).await;
        assert_eq!(calls(&mock, method::OPEN_SSH_TERMINAL), 1);
        assert_eq!(calls(&mock, method::COMMANDS), generation as usize);
        assert_eq!(calls(&mock, method::RECENT_PATHS), generation as usize);
        assert_eq!(app.state().restores, 1);
    }
    assert_eq!(app.sessions().state().tabs.len(), 1);
}

#[tokio::test]
async fn a_late_restore_cannot_open_a_tab_after_relocking() {
    let (app, mock, _) = make(MockScenario::Locked).await;
    app.unlock(TEST_PASSWORD.into()).await;
    let gate = mock.gate_after(method::CONNECTION, 1);
    app.enter_shell();
    gate.entered().await;
    app.lock().await;
    app.unlock(TEST_PASSWORD.into()).await;
    app.enter_shell();
    gate.release();
    settle(&app).await;
    assert_eq!(app.state().restores, 1);
    assert_eq!(app.state().page, crate::app::AppPage::Overview);
    assert!(app.sessions().state().tabs.is_empty());
}

#[tokio::test(start_paused = true)]
async fn wrong_passwords_wait_longer() {
    let (app, mock, _rec) = make(MockScenario::Locked).await;
    let wrong = Text::new("error-vault-wrong-password").render("en");
    for _ in 0..2 {
        app.unlock("wrong".into()).await;
        assert!(!app.state().lock.waiting);
        assert_eq!(error(&app), wrong);
    }
    app.unlock("wrong".into()).await;
    assert!(app.state().lock.waiting);
    assert!(error(&app).contains('5'));
    let derived = calls(&mock, method::DERIVE_ROOT);
    app.unlock(TEST_PASSWORD.into()).await;
    assert_eq!(calls(&mock, method::DERIVE_ROOT), derived);
    assert!(app.state().lock.locked);
    tokio::time::advance(Duration::from_secs(5)).await;
    until("the first wait ended", || !app.state().lock.waiting).await;
    assert_eq!(error(&app), wrong);

    app.unlock("wrong".into()).await;
    assert!(app.state().lock.waiting);
    assert!(error(&app).contains("10"));
    tokio::time::advance(Duration::from_secs(9)).await;
    for _ in 0..10 {
        tokio::task::yield_now().await;
    }
    assert!(app.state().lock.waiting);
    tokio::time::advance(Duration::from_secs(1)).await;
    until("the second wait ended", || !app.state().lock.waiting).await;

    app.unlock(TEST_PASSWORD.into()).await;
    assert!(!app.state().lock.locked);
    app.lock().await;
    app.unlock("wrong".into()).await;
    assert!(!app.state().lock.waiting);
    assert_eq!(error(&app), wrong);
}

#[tokio::test]
async fn lock_or_shutdown_discards_unlock() {
    for action in ["lock", "shutdown"] {
        let (app, mock, rec) = make(MockScenario::Locked).await;
        rec.reenter(&app);
        let gate = if action == "lock" {
            mock.gate(method::DERIVE_ROOT, 1)
        } else {
            mock.gate_after(method::DERIVE_ROOT, 1)
        };
        let unlocking = tokio::spawn({
            let app = app.clone();
            async move { app.unlock(TEST_PASSWORD.into()).await }
        });
        gate.entered().await;
        if action == "lock" {
            let locking = tokio::spawn({
                let app = app.clone();
                async move { app.lock().await }
            });
            until("the lock reached the backend", || calls(&mock, method::LOCK) == 1).await;
            gate.release();
            locking.await.unwrap();
        } else {
            app.shutdown();
            gate.release();
        }
        unlocking.await.unwrap();

        settle(&app).await;
        assert!(app.state().lock.locked);
        assert_eq!(calls(&mock, method::INSTALL_ROOT), 0, "{action}");
        if action == "lock" {
            assert!(!rec.seen().is_empty());
        }
        assert!(rec.seen().iter().all(|seen| seen.lock.locked));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_root_installs_completed_within_the_shutdown_wait_take_effect() {
    for timeout in [false, true] {
        let (app, mock, _rec) = make(MockScenario::Locked).await;
        let installing = mock.gate(method::INSTALL_ROOT, 1);
        let unlocking = tokio::spawn({
            let app = app.clone();
            async move { app.unlock(TEST_PASSWORD.into()).await }
        });
        installing.entered().await;
        let shutdown = std::thread::spawn({
            let app = app.clone();
            move || app.shutdown()
        });
        if timeout {
            tokio::task::spawn_blocking(move || shutdown.join().unwrap()).await.unwrap();
            installing.release();
            unlocking.await.unwrap();
            assert!(mock.vault_locked());
            assert!(app.state().lock.locked, "install after shutdown");
        } else {
            while app.core.admit().is_ok() {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
            assert!(!shutdown.is_finished());
            installing.release();
            unlocking.await.unwrap();
            shutdown.join().unwrap();
            assert!(!app.state().lock.locked, "install during shutdown");
        }
    }
}

#[tokio::test]
async fn locking_requires_a_password_and_removal_disables_locking() {
    let (app, mock, _rec) = make(MockScenario::Populated { connections: 1, groups: 0 }).await;
    let lock = app.state().lock;
    assert!(!lock.password_unknown && !lock.password && !lock.locked);
    assert!(!mock.calls().iter().any(|call| call == method::PROTECTION));
    app.lock().await;
    assert!(!app.state().lock.locked);
    assert!(!app.state().lock.password);
    assert_eq!(calls(&mock, method::LOCK), 0);

    assert_eq!(app.set_password(None, String::new()).await, Err(message("error-password-empty")));
    app.set_password(None, "a".into()).await.unwrap();
    assert!(app.state().lock.password);
    assert_eq!(
        app.set_password(Some("bad".into()), "b".into()).await,
        Err(message("error-vault-wrong-password"))
    );
    app.set_password(Some("a".into()), "b".into()).await.unwrap();
    assert!(app.state().lock.password);
    app.remove_password("b".into()).await.unwrap();
    let lock = app.state().lock;
    assert!(!lock.password && !lock.password_unknown && !lock.locked);
}

#[tokio::test]
async fn lock_needs_a_known_password() {
    let (app, mock, _rec) = protected().await;
    mock.fail_next(method::WRITE_KEYCHAIN, BackendError::Vault(VaultError::KeyStoreUnconfirmed));
    assert!(app.set_password(Some("a".into()), "b".into()).await.is_err());
    assert!(app.state().lock.password_unknown);
    app.lock().await;
    assert!(!app.state().lock.locked);
    assert_eq!(calls(&mock, method::LOCK), 0);
}

#[tokio::test]
async fn unlock_falls_back_to_the_stored_slot() {
    let (app, mock, _rec) = make(MockScenario::Locked).await;
    mock.set_lock_password(None);
    app.unlock("anything".into()).await;
    let lock = app.state().lock;
    assert!(!lock.locked && lock.error.is_none());
}

#[tokio::test]
async fn locking_drops_plaintext_and_refuses_input_and_new_imports() {
    let (app, mock, _rec) = protected().await;
    let session = connected(&app, &mock, 0).await;
    let commands = app.commands();
    assert!(commands.send(Some(session.clone()), "ls".into(), QuickClick::Execute).sent);
    settle(&app).await;
    assert_eq!(commands.state().entries.len(), 1);

    let editor = app.editor();
    editor.open(None, None).await.unwrap();
    editor.set_password(Some("typed".into()));
    assert!(editor.state().open && editor.state().has_password);

    let import = app.import();
    import.begin().await.unwrap();
    mock.push_preview(ImportPreview {
        items: Vec::new(),
        keys: vec![KeyPreview {
            path: "/h/.ssh/id_a".into(),
            state: KeyState::Importable {
                fingerprint: "SHA256:a".into(),
                encrypted: true,
            },
        }],
        skipped: Vec::new(),
    });
    import.read(SourceKind::SshConfig, None).await.unwrap();
    import.set_passphrase(0, Some("phrase".into())).unwrap();
    assert!(import.state().keys[0].passphrase_set);

    let prompts = app.prompts();
    mock.prompt_on_open(PromptStep::Password);
    let id = mock.connections().await.unwrap()[1].id;
    app.sessions().connect(id.to_string());
    until("the prompt is queued", || prompts.state().pending.len() == 1).await;

    let sessions = app.sessions();
    let target = sessions.state().sessions.iter().find(|s| s.id == session).unwrap().sync_target();
    let generation = target.generation;
    assert!(sessions.set_sync_targets([(session.clone(), target.clone())].into()));
    assert!(sessions.accept_clipboard(session.clone(), generation));

    app.lock().await;
    settle(&app).await;
    assert!(app.state().lock.locked);
    assert!(commands.state().entries.is_empty());
    assert!(!editor.state().open);
    assert_eq!(import.state().step, ImportStep::Choose);
    assert!(import.state().keys.is_empty());
    assert!(prompts.state().pending.is_empty());
    let state = sessions.state();
    assert!(!state.sync_input);

    let recorded = calls(&mock, method::RECORD_COMMAND);
    assert!(!commands.send(Some(session.clone()), "ls".into(), QuickClick::Execute).sent);
    settle(&app).await;
    assert_eq!(calls(&mock, method::RECORD_COMMAND), recorded);
    assert!(commands.state().entries.is_empty());
    assert!(!sessions.set_sync_targets([(session.clone(), target.clone())].into()));
    assert!(sessions.sync_handles(session.clone()).is_empty());
    assert!(!sessions.accept_clipboard(session.clone(), generation));
    let tabs = sessions.state().tabs.len();
    assert_eq!(sessions.open_local(), "");
    assert_eq!(sessions.connect(id.to_string()), "");
    assert_eq!(sessions.duplicate(session), Err(message("error-locked")));
    assert_eq!(sessions.state().tabs.len(), tabs);
    let reads = || calls(&mock, method::IMPORT_SOURCES) + calls(&mock, method::READ_IMPORT);
    let before = reads();
    assert_eq!(import.begin().await, Err(message("error-locked")));
    assert_eq!(
        import.read(SourceKind::SshConfig, Some("/h/.ssh/config".into())).await,
        Err(message("error-locked"))
    );
    assert_eq!(reads(), before, "locked import reached the backend");
    assert_eq!(import.state().step, ImportStep::Choose);
}

#[tokio::test]
async fn late_results_after_a_lock_are_dropped() {
    let (app, mock, _rec) = protected().await;
    let session = connected(&app, &mock, 0).await;
    let commands = app.commands();
    commands.send(Some(session), "ls".into(), QuickClick::Execute);
    settle(&app).await;
    app.lock().await;
    app.unlock("a".into()).await;
    assert!(commands.state().entries.is_empty());
    let gate = mock.gate(method::COMMANDS, 1);
    let reading = tokio::spawn({
        let commands = commands.clone();
        async move { commands.reload().await }
    });
    gate.entered().await;
    app.lock().await;
    app.unlock("a".into()).await;
    gate.release();
    assert_eq!(reading.await.unwrap(), Err(message("error-locked")));
    let state = commands.state();
    assert!(state.entries.is_empty() && state.error.is_none());

    let import = app.import();
    import.begin().await.unwrap();
    import.read(SourceKind::SshConfig, None).await.unwrap();
    assert_eq!(import.state().step, ImportStep::Preview);
    let gate = mock.gate(method::COMMIT_IMPORT, 1);
    let committing = tokio::spawn({
        let import = import.clone();
        async move { import.commit(crate::import::ImportTarget::Keep, None).await }
    });
    gate.entered().await;
    app.lock().await;
    gate.release();
    assert!(committing.await.unwrap().is_err());
    assert_eq!(import.state().step, ImportStep::Choose);
    assert!(import.state().rows.is_empty());

    let prompts = app.prompts();
    assert!(prompts.password(Uuid::from_u128(1), "root").await.is_none());
    assert!(prompts.state().pending.is_empty());
}

#[tokio::test]
async fn a_read_from_before_a_lock_does_not_keep_the_next_form_open() {
    let (app, mock, _rec) = protected().await;
    let import = app.import();
    import.begin().await.unwrap();
    let gate = mock.gate(method::READ_IMPORT, 1);
    let reading = import.begin_read(SourceKind::SshConfig, None).unwrap().unwrap();
    gate.entered().await;
    assert!(!import.close(import.state().form));
    app.lock().await;
    app.unlock("a".into()).await;
    import.begin().await.unwrap();
    assert!(import.close(import.state().form));
    assert!(import.busy());
    gate.release();
    reading.finish().await.unwrap();
    assert!(!import.busy());
}

struct LockOnImport {
    app: OnceLock<Weak<App>>,
    armed: AtomicBool,
    runtime: Handle,
}

impl Listener for LockOnImport {
    fn changed(&self, model: ModelId) {
        if model != ModelId::Import || !self.armed.swap(false, Ordering::SeqCst) {
            return;
        }
        let (Some(app), runtime) = (self.app.get().and_then(Weak::upgrade), self.runtime.clone()) else {
            return;
        };
        std::thread::spawn(move || runtime.block_on(app.lock())).join().unwrap();
    }

    fn clipboard(&self, _: String, _: u64, _: String) {}
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_lock_as_the_commit_starts_closes_the_import() {
    let mock = MockBackend::new(MockScenario::Populated { connections: 1, groups: 0 });
    let listener = Arc::new(LockOnImport {
        app: OnceLock::new(),
        armed: AtomicBool::new(false),
        runtime: Handle::current(),
    });
    let app = App::with_backend(mock, listener.clone(), Handle::current());
    let _ = listener.app.set(Arc::downgrade(&app));
    app.start(system("en-US"));
    while app.state().boot == BootState::Starting {
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    app.set_password(None, "a".into()).await.unwrap();
    let import = app.import();
    import.begin().await.unwrap();
    import.read(SourceKind::SshConfig, None).await.unwrap();
    assert_eq!(import.state().step, ImportStep::Preview);
    listener.armed.store(true, Ordering::SeqCst);
    assert!(import.commit(crate::import::ImportTarget::Keep, None).await.is_err());
    assert!(app.state().lock.locked);
    assert_eq!(import.state().step, ImportStep::Choose);
    assert!(import.state().rows.is_empty());
}

async fn overtaken<T: Send + 'static>(app: &Arc<App>, mock: &MockBackend, op: &'static str, call: u32, work: impl Future<Output = T> + Send + 'static) -> T {
    let prepared = mock.gate_after(op, call);
    let working = tokio::spawn(work);
    prepared.entered().await;
    app.lock().await;
    prepared.release();
    working.await.unwrap()
}

#[tokio::test]
async fn a_lock_before_the_keychain_write_wins() {
    let (app, mock, _rec) = protected().await;
    let changing = {
        let app = app.clone();
        async move { app.set_password(Some("a".into()), "b".into()).await }
    };
    assert_eq!(overtaken(&app, &mock, method::SET_PASSWORD, 2, changing).await, Err(message("error-locked")));
    assert!(app.state().lock.password);
    app.unlock("a".into()).await;
    assert!(!app.state().lock.locked);

    let removing = {
        let app = app.clone();
        async move { app.remove_password("a".into()).await }
    };
    assert_eq!(overtaken(&app, &mock, method::REMOVE_PASSWORD, 1, removing).await, Err(message("error-locked")));
    let lock = app.state().lock;
    assert!(lock.locked && lock.password);
    assert_eq!(mock.protection().await.ok(), Some(true));

    let resetting = {
        let app = app.clone();
        async move { app.reset_password(mock_recovery_words(), "n".into()).await }
    };
    overtaken(&app, &mock, method::RESET_PASSWORD, 1, resetting).await;
    assert!(app.state().lock.locked);
    assert_eq!(calls(&mock, method::INSTALL_ROOT), 1);
    app.unlock("a".into()).await;
    assert!(!app.state().lock.locked);
}

#[tokio::test]
async fn a_lock_after_the_keychain_write_sees_the_new_password() {
    let (app, mock, _rec) = make(MockScenario::Populated { connections: 1, groups: 0 }).await;
    for (call, password) in [(1, true), (2, false)] {
        let writing = mock.gate(method::WRITE_KEYCHAIN, call);
        let changing = tokio::spawn({
            let app = app.clone();
            async move {
                match password {
                    true => app.set_password(None, "a".into()).await,
                    false => app.remove_password("a".into()).await,
                }
            }
        });
        writing.entered().await;
        let locking = tokio::spawn({
            let app = app.clone();
            async move { app.lock().await }
        });
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(!locking.is_finished());
        writing.release();
        changing.await.unwrap().unwrap();
        locking.await.unwrap();
        let lock = app.state().lock;
        assert_eq!((lock.password, lock.locked), (password, password));
        if password {
            app.unlock("a".into()).await;
        }
    }
    assert_eq!(calls(&mock, method::LOCK), 1);
}

#[tokio::test]
async fn keychain_write_outcomes() {
    let (app, mock, _rec) = make(MockScenario::Populated { connections: 1, groups: 0 }).await;
    let unavailable = || BackendError::Vault(VaultError::KeyStoreUnavailable("mock keychain unavailable".into()));
    mock.fail_next(method::SET_PASSWORD, unavailable());
    assert_eq!(app.set_password(None, "a".into()).await, Err(failed(&unavailable())));
    assert!(!app.state().lock.password && !app.state().lock.password_unknown);

    let prepared = mock.gate_after(method::SET_PASSWORD, 2);
    mock.fail_next(method::WRITE_KEYCHAIN, BackendError::Vault(VaultError::KeyStoreChanged));
    let setting = tokio::spawn({
        let app = app.clone();
        async move { app.set_password(None, "a".into()).await }
    });
    prepared.entered().await;
    mock.set_lock_password(Some("elsewhere"));
    prepared.release();
    assert!(setting.await.unwrap().is_err());
    assert!(app.state().lock.password && !app.state().lock.password_unknown);

    mock.fail_next(method::WRITE_KEYCHAIN, BackendError::Vault(VaultError::KeyStoreUnconfirmed));
    assert_eq!(
        app.set_password(Some("elsewhere".into()), "a".into()).await,
        Err(message("error-keystore-unconfirmed"))
    );
    let lock = app.state().lock;
    assert!(lock.password_unknown && !lock.password && !lock.locked);
    assert_eq!(
        lock.password_note.as_deref(),
        Some(Text::new("error-keystore-unconfirmed").render("en").as_str())
    );
}

#[tokio::test]
async fn recovery_words_need_the_password() {
    let (app, mock, _rec) = protected().await;
    assert!(app.recovery_words(None).await.is_err());
    let key = app.recovery_words(Some("a".into())).await.unwrap();
    assert_eq!(key.words.split_whitespace().count(), 24);
    assert_eq!(key.words, mock_recovery_words());
    assert_eq!(key.root_id.len(), 32);
    assert!(key.root_id.chars().all(|c| c.is_ascii_hexdigit()));
    assert!(!format!("{key:?}").contains(&key.words));

    let gate = mock.gate(method::RECOVERY_WORDS, 3);
    let asking = tokio::spawn({
        let app = app.clone();
        async move { app.recovery_words(Some("a".into())).await }
    });
    gate.entered().await;
    app.lock().await;
    gate.release();
    assert_eq!(asking.await.unwrap().err(), Some(message("error-locked")));
}

#[tokio::test]
async fn reset_password_with_the_recovery_key() {
    let (app, _mock, _rec) = make(MockScenario::Locked).await;
    let words = mock_recovery_words();
    let mut wrong: Vec<&str> = words.split(' ').collect();
    wrong[2] = "zzzzzz";
    app.reset_password(wrong.join(" "), "n".into()).await;
    let unknown = error_text(&BackendError::Vault(VaultError::Recovery(RecoveryError::UnknownWord(3)))).render("en");
    assert_eq!(error(&app), unknown);
    assert!(app.state().lock.locked);
    assert_eq!(app.core.failures(), 0);

    app.reset_password(words, "n".into()).await;
    let lock = app.state().lock;
    assert!(!lock.locked && lock.password && lock.error.is_none());
    app.lock().await;
    app.unlock("n".into()).await;
    assert!(!app.state().lock.locked);
}

#[tokio::test]
async fn missing_root_stays_missing_until_valid_recovery() {
    let (app, mock, rec) = make(MockScenario::RootMissingRecoverable).await;
    assert!(matches!(app.state().boot, BootState::RootMissing { recoverable: true, .. }));

    rec.reenter(&app);
    let words = mock_recovery_words();
    let mut wrong: Vec<_> = words.split(' ').collect();
    wrong[2] = "zzzzzz";
    assert!(app.recover(wrong.join(" "), None).await.is_err());
    let failure = app.state().failure.unwrap();
    assert_eq!(failure.action, BootAction::Recover);
    assert!(failure.message.contains('3'));
    assert!(matches!(app.state().screen, BootScreen::Problem(BootState::RootMissing { recoverable: true, message }) if message.contains("recovery key")));
    settle(&app).await;
    assert!(
        rec.seen()
            .iter()
            .all(|seen| matches!(seen.boot, BootState::RootMissing { recoverable: true, .. })),
        "{:?}",
        rec.seen()
    );

    assert!(matches!(app.state().boot, BootState::RootMissing { recoverable: true, .. }));
    assert_eq!(calls(&mock, method::RECOVER_ORPHANED), 0);
    app.recover(words.clone(), Some("p".into())).await.unwrap();
    assert!(
        rec.seen()
            .iter()
            .any(|s| s.boot == BootState::Starting && matches!(s.screen, BootScreen::Problem(BootState::RootMissing { .. })))
    );
    assert_eq!(app.state().failure, None);
    assert_eq!(app.state().boot, BootState::Ready);
    let lock = app.state().lock;
    assert!(lock.password && !lock.locked);

    let (app, _mock, _rec) = make(MockScenario::RootMissing).await;
    assert!(matches!(app.state().boot, BootState::RootMissing { recoverable: false, .. }));
    assert!(matches!(app.state().screen, BootScreen::Problem(BootState::RootMissing { recoverable: false, message }) if !message.contains("recovery key")));
    assert_eq!(app.recover(words, None).await, Err(message("error-vault-not-recoverable")));
    assert!(matches!(app.state().boot, BootState::RootMissing { recoverable: false, .. }));
}

#[tokio::test(start_paused = true)]
async fn existing_sessions_keep_running_while_locked() {
    let (app, mock, _rec) = protected().await;
    let session = connected(&app, &mock, 0).await;
    let connection = mock.connections().await.unwrap()[0].id.to_string();
    let forwards = app.forwards();
    let input = ForwardInput {
        connection,
        name: "db".into(),
        kind: ForwardKindView::Local,
        bind: "127.0.0.1".into(),
        port: "15432".into(),
        target_host: "db.internal".into(),
        target_port: "5432".into(),
        auto_start: false,
    };
    let forward = forwards.save(None, input).await.unwrap();
    forwards.start(forward.clone()).await.unwrap();
    let running = forwards.state().rows.into_iter().find(|row| row.id == forward).unwrap();
    assert_eq!(running.state, ForwardState::Running);

    app.lock().await;
    settle(&app).await;
    let sessions = app.sessions();
    sessions.terminal(&session).unwrap().feed(b"hello");
    tick(&app).await;
    let view = sessions.state().sessions.into_iter().find(|s| s.id == session).unwrap();
    assert_eq!((view.status, view.dot), (SessionStatus::Connected, SessionDot::Output));
    mock.emit_session(0, SessionEvent::Disconnected(Disconnect::KeepaliveTimeout));
    settle(&app).await;
    assert!(matches!(status(&app, &session), SessionStatus::Disconnected { .. }));
    mock.emit_session(0, SessionEvent::Reconnected);
    settle(&app).await;
    assert_eq!(status(&app, &session), SessionStatus::Connected);
    let after = forwards.state().rows.into_iter().find(|row| row.id == forward).unwrap();
    let (received_rates, sent_rates, speed) = (running.received_rates.clone(), running.sent_rates.clone(), running.speed.clone());
    assert_eq!(
        ForwardRow {
            received_rates,
            sent_rates,
            speed,
            ..after
        },
        running
    );
    assert_eq!(mock.forward_links().last().unwrap().stops(), 0);
    forwards.stop(forward).await;
    settle(&app).await;
}

#[tokio::test]
async fn needs_restart_closes_live_sessions_and_refuses_traffic() {
    let (app, mock, _rec) = make(MockScenario::Populated { connections: 1, groups: 0 }).await;
    let session = connected(&app, &mock, 0).await;
    let connection = mock.connections().await.unwrap()[0].id;
    let sftp = mock.open_files(connection, true, None).await.unwrap();
    sftp.home().await.unwrap();
    let terminal = app.sessions().terminal(&session).unwrap();
    assert!(app.commands().send(Some(session.clone()), " echo before".into(), QuickClick::Execute).sent);
    app.files().open(session.clone()).await.unwrap();
    app.keys().change_root_start(None).await.unwrap();
    mock.fail_next(method::CHANGE_ROOT, BackendError::Vault(VaultError::RootChangeInterrupted));
    assert!(app.keys().change_root_confirm().await.is_err());
    assert_eq!(app.state().boot, BootState::NeedsRestart);
    assert!(!app.commands().send(Some(session.clone()), " echo after".into(), QuickClick::Execute).sent);
    assert!(app.files().refresh(session).await.is_err());
    assert!(app.sessions().state().sessions.is_empty());
    assert!(!terminal.line("echo after"));
    assert!(sftp.home().await.is_err());
}

#[tokio::test]
async fn switching_root_preserves_data_and_ignores_outdated_recovery_sheets() {
    let (app, backend, _rec) = make(MockScenario::FirstRun).await;
    let profile = crate::testing::add(&backend, "web", vec![rokan_core::connections::AuthRef::Password]).await;
    let key = backend.generate_key("local".into()).await.unwrap();
    let keys = app.keys();

    let old = app.recovery_words(None).await.unwrap();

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
    assert_eq!(keys.change_root_confirm().await.unwrap(), RootChangeOutcome::Complete);
    assert_eq!(app.recovery_words(None).await.unwrap().root_id, new.root_id);
    assert!(app.settings().state().recovery_saved);
    assert!(keys.change_root_confirm().await.is_err());
    assert_eq!(backend.keys().await.unwrap(), [key]);
    assert_eq!(backend.connections().await.unwrap(), [profile]);
    app.settings().set_recovery_saved(old.root_id).await.unwrap();
    assert!(app.settings().state().recovery_saved);
    let saved: serde_json::Value = serde_json::from_slice(&backend.settings().unwrap()).unwrap();
    assert_eq!(saved["recovery_saved"].as_str(), Some(new.root_id.as_str()));
}

#[tokio::test]
async fn abandoned_root_changes_cannot_be_confirmed() {
    for case in ["cancel", "lock", "wrong password", "saved recovery"] {
        let (app, _backend, _rec) = make(MockScenario::FirstRun).await;
        let old = app.recovery_words(None).await.unwrap();
        let password = matches!(case, "lock" | "wrong password").then(|| "pw".to_owned());
        if password.is_some() {
            app.set_password(None, "pw".into()).await.unwrap();
        }
        if case == "saved recovery" {
            app.settings().set_recovery_saved(old.root_id.clone()).await.unwrap();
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
        if case == "saved recovery" {
            assert!(app.settings().state().recovery_saved);
        }
        assert_eq!(app.recovery_words(password.clone()).await.unwrap().root_id, old.root_id, "{case}");
        if matches!(case, "cancel" | "lock") {
            assert_ne!(keys.change_root_start(password).await.unwrap().root_id, first.root_id, "{case}");
        }
    }
}

#[tokio::test]
async fn change_root_cancel_during_password_check_discards_result() {
    let (app, mock, _) = make(MockScenario::FirstRun).await;
    app.set_password(None, "pw".into()).await.unwrap();
    let gate = mock.gate_after(method::DERIVE_ROOT, 1);
    let keys = app.keys();
    let start = tokio::spawn(async move { keys.change_root_start(Some("pw".into())).await });
    gate.entered().await;
    app.keys().change_root_cancel();
    gate.release();
    assert!(start.await.unwrap().is_err());
    assert!(app.keys().change_root_confirm().await.is_err());
}

#[tokio::test]
async fn pending_root_allows_backup_and_expires_on_password_change() {
    let (app, _, _) = make(MockScenario::FirstRun).await;
    let keys = app.keys();
    keys.change_root_start(None).await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    app.export_backup(dir.path().join("backup").to_string_lossy().into(), None).await.unwrap();
    checked_restore(&app).await;
    app.set_password(None, "pw".into()).await.unwrap();
    assert!(keys.change_root_confirm().await.is_err());
    keys.change_root_start(Some("pw".into())).await.unwrap();
    app.remove_password("pw".into()).await.unwrap();
    assert!(keys.change_root_confirm().await.is_err());
}

async fn checked_restore(app: &App) -> u64 {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("backup");
    std::fs::write(&path, mock_backup(false).bytes).unwrap();
    let Inspected::Ready { token, .. } = app.inspect_backup(path.to_string_lossy().into(), None, None).await.unwrap() else {
        panic!()
    };
    token
}

#[tokio::test]
async fn switching_root_invalidates_restore_even_if_driver_is_cancelled() {
    for driver in ["complete", "cancel"] {
        let (app, mock, _) = make(MockScenario::FirstRun).await;
        let token = checked_restore(&app).await;
        let words = app.keys().change_root_start(None).await.unwrap();

        assert_ne!(app.core.root_id(), Some(words.root_id.clone()));
        if driver == "complete" {
            app.keys().change_root_confirm().await.unwrap();
        } else {
            let gate = mock.gate_after(method::CHANGE_ROOT, 1);
            let keys = app.keys();
            let running = tokio::spawn(async move { keys.change_root_confirm().await });
            gate.entered().await;
            running.abort();
            gate.release();
            let _ = running.await;
            settle(&app).await;
        }
        assert_eq!(app.core.root_id(), Some(words.root_id), "{driver}");
        assert!(app.settings().state().recovery_saved);
        assert_eq!(
            app.restore_backup(token).await.unwrap_err().to_string(),
            Text::new("error-restore-stale").render("en")
        );
    }
}

#[tokio::test]
async fn lock_during_switch_waits_then_locks() {
    let (app, mock, _) = make(MockScenario::FirstRun).await;
    app.set_password(None, "pw".into()).await.unwrap();
    let words = app.keys().change_root_start(Some("pw".into())).await.unwrap();
    let gate = mock.gate_after(method::CHANGE_ROOT, 1);
    let keys = app.keys();
    let running = tokio::spawn(async move { keys.change_root_confirm().await });
    gate.entered().await;
    let locking = tokio::spawn({
        let app = app.clone();
        async move { app.lock().await }
    });
    tokio::task::yield_now().await;
    assert!(!app.state().lock.locked);
    gate.release();
    locking.await.unwrap();
    let _ = running.await;
    assert!(app.state().lock.locked);
    assert_eq!(app.core.root_id(), Some(words.root_id));
    assert!(app.settings().state().recovery_saved);
}

#[tokio::test]
async fn settings_failure_does_not_undo_the_new_root() {
    let (app, mock, rec) = make(MockScenario::FirstRun).await;
    app.settings().set_recovery_saved(app.core.root_id().unwrap()).await.unwrap();
    let words = app.keys().change_root_start(None).await.unwrap();
    let before = rec.changed().len();
    mock.fail_next(method::SAVE_SETTINGS, BackendError::Unavailable);
    assert_eq!(
        app.keys().change_root_confirm().await.unwrap(),
        RootChangeOutcome::MarkFailed {
            root_id: words.root_id.clone()
        }
    );
    assert!(rec.changed()[before..].contains(&ModelId::Settings));
    assert_eq!(app.core.root_id().as_ref(), Some(&words.root_id));
    assert!(!app.settings().state().recovery_saved);
    let (reopened, _) = crate::testing::start(mock, "en").await;
    assert_eq!(reopened.core.root_id(), Some(words.root_id));
    assert!(!reopened.settings().state().recovery_saved);
}

#[tokio::test]
async fn needs_restart_shows_restart_page_and_refuses_everything() {
    let (app, mock, _) = make(MockScenario::FirstRun).await;
    app.keys().change_root_start(None).await.unwrap();
    mock.fail_next(
        method::CHANGE_ROOT,
        BackendError::Vault(rokan_core::vault::open::VaultError::RootChangeInterrupted),
    );
    assert_eq!(
        app.keys().change_root_confirm().await.unwrap_err().to_string(),
        Text::new("error-root-change-interrupted").render("en")
    );
    assert_eq!(app.state().boot, crate::app::BootState::NeedsRestart);
    assert!(mock.connections().await.is_err());
    assert!(app.keys().generate("refused".into()).await.is_err());
    assert!(app.recovery_words(None).await.is_err());
}

#[tokio::test]
async fn root_change_lock_allows_password_reset_with_old_words() {
    let (app, mock, _) = make(MockScenario::FirstRun).await;
    let old = app.recovery_words(None).await.unwrap();
    app.set_password(None, "old".into()).await.unwrap();
    app.keys().change_root_start(Some("old".into())).await.unwrap();
    app.lock().await;

    app.unlock_recovery(old.words.clone()).await.unwrap();
    assert!(app.keys().change_root_confirm().await.is_err());
    app.lock().await;
    app.reset_password(old.words, "new".into()).await;
    assert_eq!(calls(&mock, method::RESET_PASSWORD), 1);
    assert!(!app.state().lock.locked);
}

#[tokio::test]
async fn locking_only_notifies_watched_models_when_clearing_them() {
    for watched in [false, true] {
        let (app, mock, rec) = protected().await;
        if watched {
            let id = mock.connections().await.unwrap()[0].id.to_string();
            let start = rec.changed().len();
            app.containers().watch_target(id.clone(), None, false);
            app.manage().watch(id);
            until("watchers ready", || {
                rec.changed()[start..].iter().filter(|m| **m == ModelId::Manage).count() >= 2
                    && !matches!(
                        app.containers().state().status,
                        crate::containers::ContainerStatus::Connecting | crate::containers::ContainerStatus::Loading
                    )
            })
            .await;
        }
        let before = rec.changed().len();
        app.lock().await;
        for model in [ModelId::Containers, ModelId::Manage] {
            assert_eq!(
                rec.changed()[before..].iter().filter(|m| **m == model).count(),
                usize::from(watched),
                "{model:?}"
            );
        }
    }
}

#[tokio::test]
async fn delivery_rechecks_the_latest_submission_and_both_lock_states() {
    use crate::app::{CloudNoticeChange, Delivery};
    let (app, _, _) = protected().await;
    let id = || "a".to_owned();
    let submit = app.submit_notice(id(), 1);
    assert!(!submit);
    assert_eq!(app.notice_delivery(id(), 1, submit), Delivery::Show);
    app.lock().await;
    assert_eq!(app.cloud_notice(vec!["sent".into()]), CloudNoticeChange::Keep);
    assert_eq!(app.notice_delivery(id(), 1, submit), Delivery::Placeholder);
    let hidden = app.submit_notice(id(), 2);
    assert!(hidden);
    app.unlock("a".into()).await;
    assert_eq!(app.notice_delivery(id(), 2, hidden), Delivery::Placeholder);
    assert_eq!(app.notice_delivery(id(), 1, submit), Delivery::Skip);
    app.submit_notice("b".into(), 1);
    assert!(!app.withdraw_notices(vec![id()]));
    assert_eq!(app.notice_delivery(id(), 2, hidden), Delivery::Skip);
    assert!(app.withdraw_notices(vec!["b".into()]));
    app.submit_notice(id(), 3);
    app.clear_notices();
    assert!(!app.has_notices());
    assert_eq!(app.notice_delivery(id(), 3, false), Delivery::Skip);
}

#[tokio::test]
async fn password_needed_leads_to_welcome() {
    let (app, mock, rec) = make(MockScenario::PasswordNeeded).await;
    let state = app.state();
    assert_eq!((state.boot, state.screen), (BootState::PasswordNeeded, BootScreen::SetPassword));
    assert_eq!(app.create_vault(String::new()).await, Err(message("error-password-empty")));
    assert_eq!(calls(&mock, method::CREATE_VAULT), 0);

    rec.reenter(&app);
    mock.fail_next(method::CREATE_VAULT, BackendError::Unavailable);
    app.create_vault("p".into()).await.unwrap_err();
    let state = app.state();
    assert_eq!(state.screen, BootScreen::SetPassword);
    assert_eq!(state.failure.unwrap().action, BootAction::Create);

    app.create_vault("p".into()).await.unwrap();
    let state = app.state();
    assert_eq!((state.boot, state.screen, state.failure), (BootState::Ready, BootScreen::Welcome, None));
    assert!(state.lock.password && state.lock.password_only && !state.lock.locked);
    settle(&app).await;
    assert!(
        rec.seen()
            .iter()
            .all(|seen| matches!(seen.screen, BootScreen::SetPassword | BootScreen::Welcome))
    );
    app.lock().await;
    app.unlock("p".into()).await;
    assert!(!app.state().lock.locked);
}

#[tokio::test]
async fn reset_and_restore_need_a_password_here() {
    let empty = Err(message("error-password-empty"));
    let (app, mock, _rec) = make(MockScenario::RootMissingRecoverable).await;
    mock.set_password_only();
    for password in [None, Some(String::new())] {
        assert!(app.begin_reset().is_some());
        assert_eq!(app.confirm_reset(password).await, empty);
    }
    assert_eq!(app.recover(mock_recovery_words(), None).await, empty);
    assert_eq!(calls(&mock, method::RESET_ORPHANED) + calls(&mock, method::RECOVER_ORPHANED), 0);
    assert!(matches!(app.state().boot, BootState::RootMissing { .. }));
    assert!(app.begin_reset().is_some());
    app.confirm_reset(Some("p".into())).await.unwrap();
    assert!(app.state().lock.password);

    let dir = tempfile::tempdir().unwrap();
    for other in [false, true] {
        let (app, mock, _rec) = make(MockScenario::Populated { connections: 1, groups: 0 }).await;
        app.set_password(None, "p".into()).await.unwrap();
        mock.set_password_only();
        let backup = mock_backup(other);
        let file = dir.path().join("backup");
        std::fs::write(&file, &backup.bytes).unwrap();
        app.inspect_file(app.begin_pick().unwrap(), file.to_str().unwrap().into());
        settle(&app).await;
        app.submit_restore(app.restore_state().presentation, (!other).then(|| "p".into()), other.then_some(backup.words));
        settle(&app).await;
        let ticket = app.restore_state().presentation;
        app.confirm_restore(ticket, None);
        settle(&app).await;
        if other {
            assert_eq!(app.restore_state().problem, Some(crate::i18n::t("error-password-empty")));
            assert_eq!(calls(&mock, method::STAGE_RESTORE), 0);
            app.confirm_restore(ticket, Some("new".into()));
            settle(&app).await;
        }
        assert!(app.state().restore_pending);
        assert_eq!(calls(&mock, method::STAGE_RESTORE), 1);
    }
}

#[tokio::test]
async fn the_lock_password_cannot_be_removed_here() {
    let (app, mock, _rec) = make(MockScenario::PasswordNeeded).await;
    app.create_vault("p".into()).await.unwrap();
    assert_eq!(app.remove_password("p".into()).await, Err(message("error-vault-password-required")));
    assert_eq!(calls(&mock, method::WRITE_KEYCHAIN), 0);
    assert!(app.state().lock.password);
    app.set_password(Some("p".into()), "q".into()).await.unwrap();
}
