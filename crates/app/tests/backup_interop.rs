//! Password restore requires the matching vault slots. Keep only the synthetic
//! password-wrapped slots beside the fixture. App::isolated resets them at each start.

#[path = "support/backup.rs"]
mod backup;
pub mod support;
use support::*;

use backup::{MAC, PASSWORD, WIN};
use rokan_core::keystore::KeyStore;
use std::path::PathBuf;

fn fixture(file: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/backup").join(file)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore]
async fn write_mac_fixture() {
    let env = Env::new();
    let path = fixture("mac.rokanbackup");
    backup::seed(env.data.path(), env.keystore.clone(), MAC).unwrap();
    let app = booted(env.backend()).await;
    app.unlock(PASSWORD.into()).await;
    app.export_backup(path.display().to_string(), Some(PASSWORD.into())).await.unwrap();
    backup::write_slots(env.keystore.as_ref(), &path, &path.with_extension("slots")).unwrap();
    app.shutdown();
}

async fn restore(path: PathBuf, slots: &[u8], paths: [&str; 2]) {
    let env = Env::new();
    env.keystore.create(slots).unwrap();
    let app = booted(env.backend()).await;
    app.unlock(PASSWORD.into()).await;
    backup::stage(&app, &path).await.unwrap();
    app.shutdown();
    drop(app);
    let app = booted(env.backend()).await;
    app.unlock(PASSWORD.into()).await;
    assert!(!app.state().lock.locked);
    app.shutdown();
    drop(app);
    backup::verify(env.data.path(), env.keystore, paths).unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mac_fixture_restores() {
    restore(fixture("mac.rokanbackup"), backup::SLOTS, MAC).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn windows_export_restores_on_mac() {
    let path = fixture("win.rokanbackup");
    let slots = path.with_extension("slots");
    for file in [&path, &slots] {
        assert!(file.is_file(), "fixture missing: {}", file.display());
    }
    restore(path, &std::fs::read(slots).unwrap(), WIN).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mac_fixture_restores_on_new_device() {
    let source = Env::new();
    source.keystore.create(backup::SLOTS).unwrap();
    let app = booted(source.backend()).await;
    app.unlock(PASSWORD.into()).await;
    let recovery = app.recovery_words(Some(PASSWORD.into())).await.unwrap();
    app.shutdown();
    drop(app);

    let env = Env::new();
    let app = booted(env.backend()).await;
    let root = backup::stage_new_device(&app, &fixture("mac.rokanbackup"), recovery, env.restore_item.as_ref())
        .await
        .unwrap();
    app.shutdown();
    drop(app);
    let app = booted(env.backend()).await;
    backup::check_restart(&app, &root, env.restore_item.as_ref()).await.unwrap();
    app.shutdown();
    drop(app);
    backup::verify_new_device(env.data.path(), env.keystore).unwrap();
}
