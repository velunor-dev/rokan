//! Backup and restore tests on mock and isolated real backends. Keep both memory key stores
//! alive across app instances to simulate a restart.

use crate::app::{App, AppError, BootState, Inspected};
use crate::backend::BackendError;
use crate::backend::mock::{MockScenario, method, mock_backup, mock_recovery_words};
use crate::backend::real::{RealBackend, RealConfig};
use crate::format;
use crate::i18n::Text;
use crate::testing::{Recorder, make, settle, system};
use rokan_core::connections::{AuthRef, ConnectionDraft, SecretChange};
use rokan_core::keystore::{FileKeyStore, KeyStore, MemoryKeyStore};
use rokan_core::vault::backup::{self, Header};
use rokan_core::vault::kdf::{Purpose, derive_key, root_key_id};
use rokan_core::vault::recovery;
use rokan_core::zone;
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tempfile::TempDir;
use tokio::runtime::Handle;
use uuid::Uuid;

const PASSWORD: &str = "synthetic-pw-7";

fn message(id: &'static str) -> AppError {
    AppError::Failed {
        message: Text::new(id).render("en"),
    }
}

fn put(dir: &TempDir, name: &str, bytes: &[u8]) -> String {
    let path = dir.path().join(name);
    fs::write(&path, bytes).unwrap();
    text(&path)
}

fn text(path: &Path) -> String {
    path.to_str().unwrap().to_owned()
}

fn token(inspected: Result<Inspected, AppError>) -> u64 {
    match inspected {
        Ok(Inspected::Ready { token, .. }) => token,
        other => panic!("{other:?}"),
    }
}

async fn undo_ticket(app: &App) -> u64 {
    let path = app.restore_record().unwrap().undo.unwrap();
    token(app.inspect_backup(path, None, None).await)
}

fn ready(inspected: &Result<Inspected, AppError>, file: &str) -> (bool, bool) {
    match inspected {
        Ok(Inspected::Ready {
            same_root,
            replaces_data,
            created,
            ..
        }) => {
            let made = backup::read_header(&fs::read(file).unwrap()).unwrap().created;
            assert_eq!(*created, format::date_time(made as i64, &zone::system()));
            (*same_root, *replaces_data)
        }
        other => panic!("{other:?}"),
    }
}

fn draft(name: &str) -> ConnectionDraft {
    crate::testing::draft(name, &format!("{name}.example"), vec![AuthRef::Agent], Vec::new())
}

struct Real {
    data: TempDir,
    home: TempDir,
    main: Arc<MemoryKeyStore>,
    item: Arc<MemoryKeyStore>,
}

impl Real {
    fn new() -> Real {
        Real {
            data: tempfile::tempdir().unwrap(),
            home: tempfile::tempdir().unwrap(),
            main: Arc::new(MemoryKeyStore::new()),
            item: Arc::new(MemoryKeyStore::new()),
        }
    }

    async fn restart(&self, app: Arc<App>) -> Arc<App> {
        app.shutdown();
        drop(app);
        self.app().await
    }

    async fn app(&self) -> Arc<App> {
        let app = self.start().await;
        assert_eq!(app.state().boot, BootState::Ready);
        app
    }

    async fn start(&self) -> Arc<App> {
        self.start_with(self.main.clone(), self.item.clone()).await
    }

    async fn start_in_files(&self) -> Arc<App> {
        let [main, item] = ["vault-slots.json", "vault-restore.json"].map(|name| Arc::new(FileKeyStore::new(self.file(name))));
        self.start_with(main, item).await
    }

    async fn start_with(&self, main: Arc<dyn KeyStore>, item: Arc<dyn KeyStore>) -> Arc<App> {
        let config = RealConfig {
            tools_endpoint: self.data.path().join("tools.sock"),
            data_dir: self.data.path().to_owned(),
            home: self.home.path().to_owned(),
            agents: None,
            keystore: Ok(main),
            restore_item: Ok(item),
            local_user: None,
            shell: "/bin/sh".into(),
            shell_args: Vec::new(),
        };
        let rec = Arc::new(Recorder::default());
        let app = App::with_backend(RealBackend::new(config, Handle::current()), rec.clone(), Handle::current());
        app.start(system("en-US"));
        rec.until(|_| app.state().boot != BootState::Starting).await;
        app
    }

    fn file(&self, name: &str) -> PathBuf {
        self.data.path().join(name)
    }
}

pub(crate) async fn add(app: &App, name: &str) {
    let backend = app.core.backend.clone();
    backend
        .save_connection(None, draft(name), None, SecretChange::Keep, SecretChange::Keep)
        .await
        .unwrap();
}

async fn names(app: &App) -> Vec<String> {
    let mut names: Vec<_> = app.core.backend.connections().await.unwrap().into_iter().map(|p| p.name).collect();
    names.sort();
    names
}

#[tokio::test]
async fn manual_export_still_requires_lock_password() {
    let (app, mock, _rec) = make(MockScenario::Populated { connections: 2, groups: 0 }).await;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.rokanbackup");
    app.set_password(None, PASSWORD.into()).await.unwrap();
    assert_eq!(app.export_backup(text(&file), None).await, Err(message("error-backup-password")));
    assert_eq!(
        app.export_backup(text(&file), Some("wrong".into())).await,
        Err(message("error-vault-wrong-password"))
    );
    assert!(!file.exists());
    app.export_backup(text(&file), Some(PASSWORD.into())).await.unwrap();
    assert_eq!(
        ready(&app.inspect_backup(text(&file), Some(PASSWORD.into()), None).await, &text(&file)),
        (true, true)
    );
    let exports: Vec<String> = mock.calls().into_iter().filter(|call| call.starts_with(method::EXPORT_BACKUP)).collect();
    assert_eq!(exports, vec![format!("{} {} password=set", method::EXPORT_BACKUP, file.display()); 2]);
    assert!(mock.calls().iter().all(|call| !call.contains(PASSWORD) && !call.contains("wrong")));

    app.lock().await;
    assert_eq!(app.export_backup(text(&file), Some(PASSWORD.into())).await, Err(message("error-locked")));
}

#[tokio::test]
async fn inspect_states() {
    let dir = tempfile::tempdir().unwrap();
    let same = put(&dir, "same.rokanbackup", &mock_backup(false).bytes);
    let other = mock_backup(true);
    let other_path = put(&dir, "other.rokanbackup", &other.bytes);

    let (app, _mock, _rec) = make(MockScenario::FirstRun).await;
    assert_eq!(ready(&app.inspect_backup(same.clone(), None, None).await, &same), (true, false));
    assert_eq!(app.inspect_backup(other_path.clone(), None, None).await, Ok(Inspected::NeedsWords));
    assert_eq!(
        ready(&app.inspect_backup(other_path.clone(), None, Some(other.words.clone())).await, &other_path),
        (false, false)
    );

    let (app, mock, _rec) = make(MockScenario::Populated { connections: 1, groups: 0 }).await;
    app.set_password(None, PASSWORD.into()).await.unwrap();
    assert_eq!(app.inspect_backup(same.clone(), None, None).await, Ok(Inspected::NeedsPassword));
    assert_eq!(
        app.inspect_backup(same.clone(), Some("wrong".into()), None).await,
        Err(message("error-vault-wrong-password"))
    );
    assert_eq!(ready(&app.inspect_backup(same.clone(), Some(PASSWORD.into()), None).await, &same), (true, true));
    assert_eq!(
        ready(&app.inspect_backup(other_path.clone(), None, Some(other.words.clone())).await, &other_path),
        (false, true)
    );
    assert_eq!(mock.live_checks(), 1);
    assert!(mock.calls().iter().all(|call| !call.contains(PASSWORD) && !call.contains(&other.words)));
}

#[tokio::test]
async fn bad_files() {
    let (app, mock, _rec) = make(MockScenario::Populated { connections: 1, groups: 0 }).await;
    let dir = tempfile::tempdir().unwrap();
    let root = recovery::parse(&mock_recovery_words()).unwrap();
    let ours = mock_backup(false).bytes;
    let vault_id = backup::read_header(&ours).unwrap().vault_id;
    let seal = |vault_id: Uuid, snapshot: &[u8]| {
        let header = Header {
            vault_id,
            root_key_id: root_key_id(&root),
            created: 1,
        };
        backup::seal(&derive_key(&root, &Purpose::Backup), &header, b"{}", snapshot).unwrap()
    };
    let mut damaged = ours.clone();
    *damaged.last_mut().unwrap() ^= 1;
    let cases = [
        (put(&dir, "text", b"hello"), None, "error-backup-not-a-backup"),
        (put(&dir, "damaged", &damaged), None, "error-backup-damaged"),
        (
            put(&dir, "other", &mock_backup(true).bytes),
            Some(mock_recovery_words()),
            "error-backup-other-root",
        ),
        (
            put(&dir, "vault", &seal(Uuid::nil(), br#"{"connections":1}"#)),
            None,
            "error-backup-other-vault",
        ),
        (put(&dir, "unsafe", &seal(vault_id, b"SQLite format 3")), None, "error-backup-unsafe"),
        (text(&dir.path().join("missing")), None, "error-file-local-not-found"),
    ];
    for (path, words, error) in cases {
        assert_eq!(app.inspect_backup(path, None, words).await, Err(message(error)), "{error}");
    }
    let state = app.state();
    assert_eq!(state.boot, BootState::Ready);
    assert!(!state.restore_pending);
    assert_eq!(mock.live_checks(), 0);
    assert_eq!(mock.staged(), None);
}

#[tokio::test]
async fn a_stale_token_is_refused() {
    let (app, mock, _rec) = make(MockScenario::Populated { connections: 1, groups: 0 }).await;
    app.set_password(None, PASSWORD.into()).await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let same = put(&dir, "same", &mock_backup(false).bytes);
    let inspect = || app.inspect_backup(same.clone(), Some(PASSWORD.into()), None);

    let a = token(inspect().await);
    let b = token(inspect().await);
    assert_eq!(mock.live_checks(), 1);
    assert_eq!(app.restore_backup(a).await, Err(message("error-restore-stale")));
    app.cancel_restore().await.unwrap();
    assert_eq!(mock.live_checks(), 0);
    assert_eq!(app.restore_backup(b).await, Err(message("error-restore-stale")));

    let c = token(inspect().await);
    app.lock().await;
    assert_eq!(mock.live_checks(), 0);
    assert_eq!(app.restore_backup(c).await, Err(message("error-restore-stale")));
    app.unlock(PASSWORD.into()).await;
    assert!(!app.state().lock.locked);
    assert_eq!(app.restore_backup(c).await, Err(message("error-restore-stale")));

    let (orphaned, orphan_mock, _rec) = make(MockScenario::RootMissingRecoverable).await;
    let d = token(orphaned.inspect_backup(same, None, Some(mock_recovery_words())).await);
    assert!(orphaned.begin_reset().is_some());
    orphaned.confirm_reset(None).await.unwrap();
    assert_eq!(orphan_mock.live_checks(), 0);
    assert_eq!(orphaned.restore_backup(d).await, Err(message("error-restore-stale")));

    for mock in [mock, orphan_mock] {
        assert_eq!(mock.staged(), None);
        assert!(mock.calls().iter().all(|call| call != method::STAGE_RESTORE));
    }
    assert!(!app.state().restore_pending && !orphaned.state().restore_pending);
}

#[tokio::test]
async fn cancel_discards_queued_and_active_checks() {
    for (case, method) in [("queued", method::EXPORT_BACKUP), ("active", method::INSPECT_BACKUP)] {
        let (app, mock, _rec) = make(MockScenario::Populated { connections: 1, groups: 0 }).await;
        let dir = tempfile::tempdir().unwrap();
        let same = put(&dir, "same", &mock_backup(false).bytes);
        let gate = mock.gate(method, 1);
        let exporting = if case == "queued" {
            let exporting = tokio::spawn({
                let (app, file) = (app.clone(), text(&dir.path().join("out.rokanbackup")));
                async move { app.export_backup(file, None).await }
            });
            gate.entered().await;
            Some(exporting)
        } else {
            None
        };
        let checking = tokio::spawn({
            let (app, same) = (app.clone(), same.clone());
            async move { app.inspect_backup(same, None, None).await }
        });
        if exporting.is_some() {
            for _ in 0..10 {
                tokio::task::yield_now().await;
            }
            assert!(mock.calls().iter().all(|call| !call.starts_with(method::INSPECT_BACKUP)));
        } else {
            gate.entered().await;
        }
        app.cancel_restore().await.unwrap();
        gate.release();
        if let Some(exporting) = exporting {
            exporting.await.unwrap().unwrap();
        }
        assert_eq!(checking.await.unwrap(), Err(message("error-restore-stale")), "{case}");
        assert_eq!(mock.live_checks(), 0);
        for token in [0, 1, u64::MAX] {
            assert_eq!(app.restore_backup(token).await, Err(message("error-restore-stale")));
        }
        assert_eq!(mock.staged(), None);
        assert_eq!(ready(&app.inspect_backup(same.clone(), None, None).await, &same), (true, true));
    }
}

#[tokio::test]
async fn root_missing_restore_stages_too() {
    let (app, mock, _rec) = make(MockScenario::RootMissingRecoverable).await;
    let dir = tempfile::tempdir().unwrap();
    let same = put(&dir, "same", &mock_backup(false).bytes);
    assert_eq!(app.inspect_backup(same.clone(), None, None).await, Ok(Inspected::NeedsWords));
    let checked = app.inspect_backup(same.clone(), None, Some(mock_recovery_words())).await;
    assert_eq!(ready(&checked, &same), (true, false));
    app.restore_backup(token(checked)).await.unwrap();
    assert!(app.state().restore_pending);
    assert!(matches!(app.state().boot, BootState::RootMissing { .. }));
    let staged: Value = serde_json::from_slice(&mock.staged().unwrap()).unwrap();
    assert_eq!((staged["scrollback"].as_u64(), staged["welcome_done"].as_bool()), (Some(20_000), Some(true)));

    let unavailable = message("error-unavailable");
    assert_eq!(app.confirm_reset(None).await, Err(unavailable.clone()));
    assert_eq!(app.recover(mock_recovery_words(), None).await, Err(unavailable.clone()));
    assert_eq!(app.inspect_backup(same, None, Some(mock_recovery_words())).await, Err(unavailable));
    assert!(app.state().restore_pending);
}

#[tokio::test]
async fn a_failed_stage_that_may_have_committed_stays_pending() {
    let (app, mock, _rec) = make(MockScenario::Populated { connections: 1, groups: 0 }).await;
    app.enter_shell();
    settle(&app).await;
    let dir = tempfile::tempdir().unwrap();
    let same = put(&dir, "same", &mock_backup(false).bytes);
    mock.fail_next(method::STAGE_RESTORE, BackendError::Unavailable);
    assert_eq!(
        app.restore_backup(token(app.inspect_backup(same.clone(), None, None).await)).await,
        Err(message("error-unavailable"))
    );
    assert!(!app.state().restore_pending);

    mock.fail_next(method::STAGE_RESTORE, BackendError::Staged(Box::new(BackendError::Unavailable)));
    let failed = app.restore_backup(token(app.inspect_backup(same, None, None).await)).await;
    let Err(AppError::Failed { message }) = failed else { panic!("{failed:?}") };
    assert!(
        message.starts_with(&Text::new("error-unavailable").render("en")) && message.len() > 30,
        "{message}"
    );
    assert!(app.state().restore_pending);
    app.cancel_restore().await.unwrap();
    assert!(!app.state().restore_pending);
    app.enter_shell();
    settle(&app).await;
    assert_eq!(app.state().restores, 1);
    assert_eq!(mock.calls().iter().filter(|call| *call == method::COMMANDS).count(), 2);
    assert_eq!(mock.calls().iter().filter(|call| *call == method::CANCEL_RESTORE).count(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn export_refuses_the_data_directory() {
    let env = Real::new();
    let app = env.app().await;
    let outside = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(env.data.path(), outside.path().join("data")).unwrap();
    std::os::unix::fs::symlink(env.file("rokan.sqlite"), outside.path().join("db")).unwrap();
    let listing = |dir: &Path| {
        let mut names: Vec<_> = fs::read_dir(dir).unwrap().map(|entry| entry.unwrap().file_name()).collect();
        names.sort();
        names
    };
    let before = listing(env.data.path());
    let db = fs::read(env.file("rokan.sqlite")).unwrap();
    for path in [env.file("a.rokanbackup"), outside.path().join("data/a.rokanbackup"), outside.path().join("db")] {
        assert_eq!(app.export_backup(text(&path), None).await, Err(message("error-backup-in-data-dir")), "{path:?}");
    }
    assert_eq!(listing(env.data.path()), before);
    assert_eq!(fs::read(env.file("rokan.sqlite")).unwrap(), db);
    assert!(fs::symlink_metadata(outside.path().join("db")).unwrap().is_symlink());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn atomic_export_stages_without_touching_live_data_and_restores_on_restart() {
    let env = Real::new();
    let app = env.app().await;
    assert!(app.state().welcome);
    app.settings().set_scrollback(20_000).await.unwrap();

    add(&app, "kept").await;
    let outside = tempfile::tempdir().unwrap();
    let file = outside.path().join("a.rokanbackup");
    fs::write(&file, b"old").unwrap();
    app.export_backup(text(&file), None).await.unwrap();
    assert_ne!(fs::read(&file).unwrap(), b"old");
    assert_eq!(ready(&app.inspect_backup(text(&file), None, None).await, &text(&file)), (true, true));

    let taken = outside.path().join("taken");
    fs::create_dir(&taken).unwrap();
    fs::write(taken.join("inside"), b"keep").unwrap();
    assert_eq!(app.export_backup(text(&taken), None).await, Err(message("error-file-local")));
    assert_eq!(fs::read(taken.join("inside")).unwrap(), b"keep");
    let mut files: Vec<_> = fs::read_dir(outside.path()).unwrap().map(|entry| entry.unwrap().file_name()).collect();
    files.sort();
    assert_eq!(files, ["a.rokanbackup", "taken"]);
    app.settings().set_scrollback(5_000).await.unwrap();
    app.settings().set_editor_app("/Applications/Local.app".into()).await.unwrap();

    add(&app, "later").await;
    let db = fs::read(env.file("rokan.sqlite")).unwrap();
    let main = env.main.contents();
    let checked = app.inspect_backup(text(&file), None, None).await;
    assert_eq!(ready(&checked, &text(&file)), (true, true));
    app.restore_backup(token(checked)).await.unwrap();
    assert!(app.state().restore_pending);
    for staged in ["marker.json", "db.sqlite", "settings.json"] {
        assert!(env.file("rokan.restore").join(staged).is_file(), "{staged}");
    }
    assert_eq!(fs::read(env.file("rokan.sqlite")).unwrap(), db);
    assert_eq!(env.main.contents(), main);
    assert_eq!(env.item.contents(), None);
    assert_eq!(names(&app).await, ["kept", "later"], "before restart");
    let app = env.restart(app).await;
    let state = app.state();
    assert!(!state.welcome && !state.restore_pending, "{state:?}");
    let settings = app.settings().state();
    assert_eq!((settings.scrollback, settings.editor_app.as_str()), (20_000, "/Applications/Local.app"));
    assert_eq!(names(&app).await, ["kept"], "after restart");
    assert!(!env.file("rokan.restore").exists());
    let archived = fs::read_dir(env.data.path())
        .unwrap()
        .filter(|entry| entry.as_ref().unwrap().file_name().to_string_lossy().starts_with("rokan.orphaned-"))
        .count();
    assert_eq!(archived, 1);

    let (_app, mock, _rec) = make(MockScenario::FirstRun).await;
    assert_eq!(mock.calls()[..3], [method::LOCK_DATA_DIR, method::FINISH_RESTORE, method::LOAD_SETTINGS]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn staged_foreign_backup_cancels_or_fails_without_its_root() {
    for outcome in ["cancel", "missing root"] {
        let (source, env) = (Real::new(), Real::new());
        let outside = tempfile::tempdir().unwrap();
        let cancel = outcome == "cancel";
        let file = if cancel { outside.path() } else { env.home.path() }.join("a.rokanbackup");
        let words = {
            let app = source.app().await;
            if cancel {
                add(&app, "theirs").await;
            }
            app.export_backup(text(&file), None).await.unwrap();
            app.recovery_words(None).await.unwrap().words
        };
        let app = env.app().await;
        if cancel {
            add(&app, "ours").await;
        }
        let main = env.main.contents();
        let checked = app.inspect_backup(text(&file), None, Some(words)).await;
        if cancel {
            assert_eq!(ready(&checked, &text(&file)), (false, true));
        }
        app.restore_backup(token(checked)).await.unwrap();
        assert!(app.state().restore_pending, "{outcome}");
        assert!(env.file("rokan.restore").join("marker.json").is_file());
        assert!(env.item.contents().is_some());

        if cancel {
            app.cancel_restore().await.unwrap();
            assert!(!app.state().restore_pending);
            assert!(!env.file("rokan.restore").exists());
            assert_eq!(env.item.contents(), None);
            assert_eq!(env.main.contents(), main);
        }
        app.shutdown();
        drop(app);
        if cancel {
            let app = env.app().await;
            assert_eq!(names(&app).await, ["ours"]);
        } else {
            env.item.delete().unwrap();
            let app = env.start().await;
            let expected = Text::new("error-restore-item-missing").render("en");
            assert_eq!(app.state().boot, BootState::Failed { message: expected });
            assert!(env.file("rokan.restore").join("marker.json").is_file());
        }
    }
}

#[tokio::test]
async fn restore_saves_copy_and_record() {
    let env = Real::new();
    let outside = tempfile::tempdir().unwrap();
    let file = text(&outside.path().join("data.rokanbackup"));
    let mut app = env.app().await;
    app.export_backup(file.clone(), None).await.unwrap();
    for i in 0..=4 {
        if i > 0 {
            add(&app, "local").await;
        }
        let checked = app.inspect_backup(file.clone(), None, None).await;
        let Ok(Inspected::Ready { backup, current, size, .. }) = &checked else {
            panic!()
        };
        assert_eq!(backup.hosts, 0);
        assert_eq!(current.map(|c| c.hosts), (i > 0).then_some(1));
        assert_eq!(*size, fs::metadata(&file).unwrap().len());
        app.restore_backup(token(checked)).await.unwrap();
        app = env.restart(app).await;
        let record = app.restore_record().unwrap();
        assert_eq!(record.created, backup::read_header(&fs::read(&file).unwrap()).unwrap().created);
        assert!(record.at > 0);
        if i == 0 {
            assert!(record.undo.is_none());
            assert!(!env.file("Before Restore").exists());
        } else {
            assert!(Path::new(&record.undo.unwrap()).is_file());
            assert_eq!(fs::read_dir(env.file("Before Restore")).unwrap().count(), i.min(3));
        }
    }
    app.dismiss_restore_record().unwrap();
    assert!(app.restore_record().is_none());
    assert_eq!(fs::read_dir(env.file("Before Restore")).unwrap().count(), 3);
}

#[tokio::test]
async fn undo_restores_previous_data() {
    let env = Real::new();
    let outside = tempfile::tempdir().unwrap();
    let file = text(&outside.path().join("data.rokanbackup"));
    let app = env.app().await;
    add(&app, "a").await;
    app.export_backup(file.clone(), None).await.unwrap();
    add(&app, "b").await;
    app.restore_backup(token(app.inspect_backup(file, None, None).await)).await.unwrap();
    let app = env.restart(app).await;
    assert_eq!(names(&app).await, ["a"]);
    app.inspect_undo();
    app.settled().await;
    let state = app.restore_state();
    assert_eq!(state.undo_at, Some(app.restore_record().unwrap().at));
    assert!(state.preview.is_none());
    app.confirm_restore(state.presentation, None);
    app.settled().await;
    let app = env.restart(app).await;
    assert_eq!(names(&app).await, ["a", "b"]);
    assert!(app.restore_record().unwrap().undo.is_some());
}

#[tokio::test]
async fn copy_failure_blocks_staging_even_if_data_arrived_after_preview() {
    let env = Real::new();
    let app = env.app().await;
    let outside = tempfile::tempdir().unwrap();
    let file = text(&outside.path().join("data.rokanbackup"));
    app.export_backup(file.clone(), None).await.unwrap();
    let checked = app.inspect_backup(file, None, None).await;
    add(&app, "new").await;
    fs::write(env.file("Before Restore"), b"occupied").unwrap();
    assert!(app.restore_backup(token(checked)).await.is_err());
    assert!(!app.state().restore_pending);
    assert!(!env.file("rokan.restore").exists());
    assert!(!env.file("restored.json").exists());
    assert_eq!(names(&app).await, ["new"]);
}

#[tokio::test]
async fn pending_record_preserves_previous_undo_on_cancel_and_retry() {
    let env = Real::new();
    let outside = tempfile::tempdir().unwrap();
    let file = text(&outside.path().join("b.rokanbackup"));
    let app = env.app().await;
    app.export_backup(file.clone(), None).await.unwrap();
    add(&app, "c").await;
    let third = text(&outside.path().join("c.rokanbackup"));
    app.export_backup(third.clone(), None).await.unwrap();
    add(&app, "a").await;
    app.restore_backup(token(app.inspect_backup(file, None, None).await)).await.unwrap();
    assert!(app.restore_record().is_none());
    let app = env.restart(app).await;
    let undo = app.restore_record().unwrap().undo.unwrap();
    add(&app, "b").await;
    app.restore_backup(token(app.inspect_backup(third, None, None).await)).await.unwrap();
    app.cancel_restore().await.unwrap();
    assert_eq!(app.restore_record().unwrap().undo.as_ref(), Some(&undo));
    assert_eq!(names(&app).await, ["b"]);
    for _ in 0..4 {
        app.restore_backup(undo_ticket(&app).await).await.unwrap();
        app.cancel_restore().await.unwrap();
        assert_eq!(app.restore_record().unwrap().undo.as_ref(), Some(&undo));
        assert!(Path::new(&undo).is_file());
    }
    app.restore_backup(undo_ticket(&app).await).await.unwrap();
    app.shutdown();
    drop(app);
    let record = env.file("restored.json");
    fs::remove_file(&record).unwrap();
    fs::create_dir(&record).unwrap();
    let app = env.start().await;
    assert!(matches!(app.state().boot, BootState::Failed { .. }));
    assert!(env.file("rokan.restore/marker.json").exists());
    app.shutdown();
    drop(app);
    fs::remove_dir(record).unwrap();
    let app = env.app().await;
    assert_eq!(names(&app).await, ["a", "c"]);
    let completed = app.restore_record().unwrap();
    assert_ne!(completed.undo.as_ref(), Some(&undo));
    assert!(completed.at > 0);
    app.restore_backup(undo_ticket(&app).await).await.unwrap();
    app.shutdown();
    drop(app);
    assert_eq!(names(env.app().await.as_ref()).await, ["b"]);
}

#[tokio::test]
async fn settings_only_restore_keeps_copy_without_comparison() {
    let env = Real::new();
    let outside = tempfile::tempdir().unwrap();
    let file = text(&outside.path().join("blank.rokanbackup"));
    let app = env.app().await;
    app.export_backup(file.clone(), None).await.unwrap();
    app.settings().set_scrollback(20_000).await.unwrap();
    let checked = app.inspect_backup(file, None, None).await;
    assert!(matches!(
        checked,
        Ok(Inspected::Ready {
            current: None,
            replaces_data: true,
            ..
        })
    ));
    app.restore_backup(token(checked)).await.unwrap();
    let app = env.restart(app).await;
    app.restore_backup(undo_ticket(&app).await).await.unwrap();
    app.shutdown();
    drop(app);
    assert_eq!(env.app().await.settings().state().scrollback, 20_000);
}

#[test]
fn restore_banner_and_preview_compare_only_current_data() {
    use crate::app::{CountField::*, RestorePreview, RestoreRecord, restore_visible};
    use rokan_core::vault::restore::Counts;
    for (now, visible) in [(0, true), (604899, true), (604900, false)] {
        assert_eq!(
            restore_visible(
                RestoreRecord {
                    device: None,
                    created: 1,
                    at: 100,
                    undo: None
                },
                now
            ),
            visible
        );
    }
    let backup = Counts {
        hosts: 12,
        keys: 4,
        secrets: 7,
        commands: 15,
        costs: 0,
    };
    for (current, changed) in [
        (None, vec![]),
        (
            Some(Counts {
                hosts: 9,
                secrets: 5,
                ..backup
            }),
            vec![Hosts, Secrets],
        ),
        (
            Some(Counts {
                keys: 1,
                commands: 0,
                costs: 3,
                ..backup
            }),
            vec![Keys, Commands, Costs],
        ),
    ] {
        let view = RestorePreview::new("Origin".into(), 123, backup, current);
        assert_eq!(view.changed, changed);
        assert_eq!((view.device.as_str(), view.size, view.backup, view.current), ("Origin", 123, backup, current));
    }
}

#[tokio::test]
async fn restore_claims_checks_and_credentials_in_the_callers_turn() {
    use crate::app::RestoreStep::*;
    let dir = tempfile::tempdir().unwrap();
    for other in [false, true] {
        let (app, mock, rec) = make(MockScenario::Populated { connections: 1, groups: 0 }).await;
        app.set_password(None, PASSWORD.into()).await.unwrap();
        let data = mock_backup(other);
        let file = put(&dir, "file.rokanbackup", &data.bytes);
        let stale = app.begin_pick().unwrap();
        let pick = app.begin_pick().unwrap();
        app.inspect_file(stale, file.clone());
        assert!(app.restore_state().step.is_none());
        let n = rec.changed().len();
        app.inspect_file(pick, file.clone());
        assert_eq!(app.restore_state().step, Some(Checking));
        assert_eq!(&rec.changed()[n..], &[crate::app::ModelId::App]);
        app.settled().await;
        let s = app.restore_state();
        assert_eq!(s.file_name, "file.rokanbackup");
        assert_eq!(s.step, Some(if other { Words } else { Password }));
        assert_eq!(s.words_ticket.is_some(), other);
        assert!(app.begin_scan().is_none());
        if !other {
            app.submit_restore(s.presentation, None, None);
            assert_eq!(app.restore_state().problem, Some(crate::i18n::t("ui-security-password-empty")));
        }
        app.submit_restore(s.presentation, Some("wrong".into()), Some("wrong".into()));
        assert!(app.restore_state().busy && app.restore_state().words_ticket.is_none());
        app.settled().await;
        let retry = app.restore_state();
        assert_eq!(retry.step, s.step);
        assert!(retry.problem.is_some());
        app.submit_restore(retry.presentation, (!other).then(|| PASSWORD.into()), other.then_some(data.words));
        app.settled().await;
        assert!(matches!(app.restore_state().step,Some(Confirm{same_root,replaces_data:true,..}) if same_root!=other));
        assert_eq!(mock.live_checks(), 1);
        app.close_restore();
        app.settled().await;
        assert_eq!(mock.live_checks(), 0);
        let ticket = app.begin_pick().unwrap();
        app.lock().await;
        app.unlock(PASSWORD.into()).await;
        app.inspect_file(ticket, file);
        assert!(app.restore_state().step.is_none());
    }
}

#[tokio::test]
async fn a_replacement_waits_for_the_closed_inspection() {
    let (app, mock, _) = make(MockScenario::FirstRun).await;
    let dir = tempfile::tempdir().unwrap();
    let file = put(&dir, "backup", &mock_backup(false).bytes);
    let gate = mock.gate(method::INSPECT_BACKUP, 1);
    app.inspect_file(app.begin_pick().unwrap(), file.clone());
    gate.entered().await;
    app.close_restore();
    app.inspect_file(app.begin_pick().unwrap(), file);
    gate.release();
    app.settled().await;
    assert_eq!(mock.live_checks(), 1);
    assert!(matches!(app.restore_state().step, Some(crate::app::RestoreStep::Confirm { .. })));
    app.confirm_restore(app.restore_state().presentation, None);
    app.confirm_restore(app.restore_state().presentation, None);
    assert!(app.restore_state().restoring);
    app.close_restore();
    app.settled().await;
    assert!(app.state().restore_pending && !app.restore_state().restoring);
    assert_eq!(mock.calls().iter().filter(|c| *c == method::STAGE_RESTORE).count(), 1);
    app.close_restore();
    app.settled().await;
    assert!(app.state().restore_pending);
    app.cancel_pending();
    app.settled().await;
    assert!(!app.state().restore_pending);
}

#[tokio::test]
async fn confirmation_consumes_the_token_even_when_staging_fails() {
    for staged in [false, true] {
        let (app, mock, _) = make(MockScenario::FirstRun).await;
        let dir = tempfile::tempdir().unwrap();
        let file = put(&dir, "backup", &mock_backup(false).bytes);
        app.inspect_file(app.begin_pick().unwrap(), file);
        app.settled().await;
        let error = BackendError::Unavailable;
        mock.fail_next(method::STAGE_RESTORE, if staged { BackendError::Staged(Box::new(error)) } else { error });
        app.confirm_restore(app.restore_state().presentation, None);
        app.settled().await;
        let s = app.restore_state();
        assert_eq!(s.step, (!staged).then_some(crate::app::RestoreStep::Failed));
        assert!(s.problem.is_some() && !s.busy && !s.restoring);
        assert_eq!(app.state().restore_pending, staged);
        app.confirm_restore(app.restore_state().presentation, None);
        app.settled().await;
        assert_eq!(mock.calls().iter().filter(|c| *c == method::STAGE_RESTORE).count(), 1);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_vault_with_its_key_in_a_file_creates_restores_and_resets() {
    async fn reopen(env: &Real, app: Arc<App>, password: &str) -> Arc<App> {
        app.shutdown();
        drop(app);
        let app = env.start_in_files().await;
        assert!(app.state().lock.locked && app.state().lock.password_only);
        app.unlock(password.into()).await;
        assert_eq!(app.state().lock.error, None);
        assert!(!app.state().lock.locked);
        app
    }
    let (source, env) = (Real::new(), Real::new());
    let file = text(&source.home.path().join("a.rokanbackup"));
    let theirs = source.app().await;
    add(&theirs, "theirs").await;
    theirs.export_backup(file.clone(), None).await.unwrap();
    let words = theirs.recovery_words(None).await.unwrap().words;

    let app = env.start_in_files().await;
    assert_eq!(app.state().boot, BootState::PasswordNeeded);
    assert_eq!(
        fs::read_dir(env.data.path())
            .unwrap()
            .filter(|e| e.as_ref().unwrap().file_name().to_str().unwrap().contains("vault"))
            .count(),
        0
    );
    app.create_vault("first".into()).await.unwrap();
    assert!(app.state().lock.password && !app.state().lock.locked);
    add(&app, "ours").await;
    let app = reopen(&env, app, "first").await;
    assert_eq!(names(&app).await, ["ours"]);
    assert!(app.remove_password("first".into()).await.is_err());

    app.inspect_file(app.begin_pick().unwrap(), file);
    app.settled().await;
    app.submit_restore(app.restore_state().presentation, None, Some(words));
    app.settled().await;
    app.confirm_restore(app.restore_state().presentation, Some("second".into()));
    app.settled().await;
    assert!(app.state().restore_pending, "{:?}", app.restore_state().problem);
    let app = reopen(&env, app, "second").await;
    assert_eq!(names(&app).await, ["theirs"]);

    app.shutdown();
    drop(app);
    fs::remove_file(env.file("vault-slots.json")).unwrap();
    let app = env.start_in_files().await;
    assert!(matches!(app.state().boot, BootState::RootMissing { .. }));
    assert!(app.begin_reset().is_some());
    app.confirm_reset(Some("third".into())).await.unwrap();
    reopen(&env, app, "third").await;
}
