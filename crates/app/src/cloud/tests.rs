//! The fake server sends each reply in one write, since the client hangs up after the status line of a 401.

use super::*;
use crate::app::{App, BootState};
use crate::backend::{
    mock::MockScenario,
    real::{RealBackend, RealConfig},
};
use crate::testing::{Recorder, make, system};
use rokan_core::{
    keystore::{KeyStore, KeyStoreError, MemoryKeyStore},
    vault::backup,
};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    sync::atomic::{AtomicBool, Ordering},
    thread,
};
use tokio::runtime::Handle;

thread_local! { static RECEIVED: Arc<AtomicBool> = Arc::default(); }

fn problem(status: u16, code: &str) -> Value {
    json!({"type":"about:blank","title":"Error","status":status,"code":code,"detail":"DO_NOT_DISPLAY"})
}

const LOGIN: &str = "POST /api/auth/desktop/token";
const ME: &str = "GET /api/me";
const UP: &str = "POST /api/spaces/p/backups";
const LIST: &str = "GET /api/spaces/p/backups";

const PASSWORD: &str = "testing-cloud-pass";
const EMAIL: &str = "test@example.org";

async fn mock() -> Arc<App> {
    make(MockScenario::Populated { connections: 1, groups: 0 }).await.0
}

fn callback(url: &str) -> String {
    let state = url.split("state=").nth(1).unwrap().split('&').next().unwrap();
    format!("rokan://auth?code=unique&state={state}")
}

fn server(app: &App, paths: &[&'static str]) -> thread::JoinHandle<()> {
    serve(app, paths, None)
}

fn serve(app: &App, paths: &[&'static str], release: Option<std::sync::mpsc::Receiver<()>>) -> thread::JoinHandle<()> {
    let paths = paths.to_vec();
    let socket = TcpListener::bind("127.0.0.1:0").unwrap();
    app.cloud().inner.port.store(socket.local_addr().unwrap().port(), Ordering::Relaxed);
    let received = RECEIVED.with(Clone::clone);
    received.store(false, Ordering::Relaxed);
    thread::spawn(move || {
        let mut pair = Value::Null;
        let mut file = Vec::new();
        let mut record = Value::Null;
        for path in &paths {
            let mut stream = socket.accept().unwrap().0;
            stream.set_read_timeout(Some(Duration::from_secs(6))).unwrap();
            let mut reader = BufReader::new(&stream);
            let lines: Vec<_> = reader.by_ref().lines().map(Result::unwrap).take_while(|l| !l.is_empty()).collect();
            let expected = match *path {
                "gone" | "401" | "empty" | "four" | "refresh-error" | "retained" => "GET /api/spaces/p/backups",
                "upgrade-download" => "GET /api/spaces/p/backups/one",
                "upgrade-pair" => "POST /api/pairings",
                "foreign-pair" => "POST /api/pairings/00000001/claim",
                "upload-gone" | "quota" | "upgrade" | "abort" | "busy" | "large" | "invalid-receipt" => "POST /api/spaces/p/backups",
                "new-space" | "candidate-401" | "new-account" => "GET /api/me",
                "candidate" => "POST /api/auth/desktop/token",
                p => p,
            };
            assert_eq!(lines[0], format!("{expected} HTTP/1.1"));
            if expected == LIST
                && let Some(release) = &release
            {
                received.store(true, Ordering::Relaxed);
                release.recv_timeout(Duration::from_secs(6)).unwrap();
            }
            let len = lines.iter().find_map(|s| s.strip_prefix("Content-Length: ")).unwrap().parse().unwrap();
            let mut body = vec![0; len];
            reader.read_exact(&mut body).unwrap();
            let content = lines.iter().find_map(|l| l.strip_prefix("Content-Type: "));
            if matches!(expected, UP | "POST /api/spaces/q/backups") {
                assert_eq!(content, Some("application/octet-stream"));
                let name = cloud::device_name()
                    .bytes()
                    .map(|b| {
                        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                            char::from(b).to_string()
                        } else {
                            format!("%{b:02X}")
                        }
                    })
                    .collect::<String>();
                assert!(lines.iter().any(|l| l == &format!("Rokan-Device-Name: {name}")));
            } else if expected.starts_with("GET ") {
                assert!(content.is_none())
            } else {
                assert_eq!(content, Some("application/json"))
            }
            if !expected.ends_with("/token") {
                let token = if *path == "candidate-401" { "other" } else { "session" };
                assert!(lines.iter().any(|l| l == &format!("Authorization: Bearer {token}")));
            }
            let mut status = 200;
            let mut failure = |http_status, code: &str| {
                status = http_status;
                problem(http_status, code)
            };
            let reply = match *path {
                "POST /api/auth/desktop/token" => {
                    let value: Value = serde_json::from_slice(&body).unwrap();
                    assert_eq!(value["code"], "unique");
                    let verifier = value["verifier"].as_str().unwrap();
                    assert_eq!(verifier.len(), 43);
                    json!({"token":"session"})
                }
                "gone" | "upload-gone" | "GET /api/spaces/p/backups/gone" => failure(404, "not_found"),
                "GET /api/me" | "new-account" | "new-space" => {
                    json!({"spaces":[{"kind":"personal","id":if *path=="new-space"{"q"}else{"p"}}],"id":if *path=="new-account"{"B"}else{"A"},"created":"2026-01-01T00:00:00Z","email":EMAIL})
                }
                "candidate" => json!({"token":"other"}),
                "401" | "candidate-401" => failure(401, "unauthorized"),
                "GET /api/spaces/q/backups" if !record.is_null() => json!([record]),
                "GET /api/spaces/q/backups" | "empty" => json!([]),
                "refresh-error" => failure(500, "internal"),
                "upgrade" | "upgrade-download" | "upgrade-pair" => failure(426, "upgrade_required"),
                "quota" => failure(403, "quota_exceeded"),
                "busy" => failure(503, "transfer_busy"),
                "large" => failure(413, "backup_too_large"),
                "four" => Value::Array(
                    (1..=4)
                        .map(|n| {
                            json!({
                                "kind":"snapshot","id":format!("old{n}"),"device":"Other Mac","vault_id":Uuid::nil(),
                                "root_key_id":"00000000000000000000000000000000","created":n,"uploaded":n,"size":1024
                            })
                        })
                        .collect(),
                ),
                "retained" => {
                    let mut latest = record.clone();
                    latest["id"] = json!("newer");
                    latest["created"] = json!(record["created"].as_u64().unwrap() + 1);
                    json!([latest, record])
                }
                "POST /api/pairings" => {
                    pair = serde_json::from_slice(&body).unwrap();
                    assert_eq!(pair.as_object().unwrap().len(), 1);
                    json!({"id":"00000001","expires":"2026-01-01T00:10:00Z"})
                }
                "foreign-pair" => failure(404, "not_found"),
                "POST /api/pairings/00000001/claim" => pair.take(),
                "abort" => {
                    received.store(true, Ordering::Relaxed);
                    assert_eq!(reader.read(&mut [0]).unwrap(), 0);
                    continue;
                }
                UP | "POST /api/spaces/q/backups" | "invalid-receipt" => {
                    let header = backup::read_header(&body).unwrap();
                    assert!(lines.iter().any(|s| s
                        == &format!(
                            "X-Rokan-Sha256: {}",
                            sha2::Sha256::digest(&body).iter().map(|b| format!("{b:02x}")).collect::<String>()
                        )));
                    record = json!({"id":"one","kind":"snapshot","vault_id":header.vault_id,"root_key_id":crate::app::hex(header.root_key_id),"device":"Mac","created":header.created,"uploaded":42,"size":len});
                    if *path == "invalid-receipt" {
                        record["size"] = json!(1)
                    }
                    file = body;
                    status = 201;
                    json!({"backup":record})
                }
                "GET /api/spaces/p/backups" => json!([record]),
                "GET /api/spaces/p/backups/other" => {
                    file = crate::backend::mock::mock_backup(true).bytes;
                    Value::Null
                }
                "GET /api/spaces/p/backups/one" => Value::Null,
                "POST /api/auth/logout" | "DELETE /api/spaces/p/backups/one" => {
                    status = 204;
                    Value::Null
                }
                _ => unreachable!(),
            };
            let body = if path.starts_with("GET /api/spaces/p/backups/") {
                file.clone()
            } else if status == 204 {
                vec![]
            } else {
                reply.to_string().into_bytes()
            };
            let retry = if status == 403 {
                "Retry-After: 120\r\n"
            } else if status == 503 {
                "Retry-After: 7200\r\n"
            } else {
                ""
            };
            let head = format!("HTTP/1.1 {status} OK\r\n{retry}Content-Length: {}\r\n\r\n", body.len());
            stream.write_all(&[head.as_bytes(), &body].concat()).unwrap();
        }
    })
}

async fn login_url(c: &CloudModel, password: Option<String>) -> Result<String, AppError> {
    c.open_sheet(CloudSheet::Login, true);
    let request = c.begin_login(password).ok_or_else(locked)?;
    let CloudResult::Login { url, .. } = request.wait().await? else { panic!() };
    Ok(url)
}

async fn finish_login(c: &CloudModel, cb: String) -> Result<(), AppError> {
    c.accept_callback(cb).ok_or_else(invalid)?.wait().await?;
    c.close_sheet();
    Ok(())
}

async fn backup_now(c: &CloudModel) -> Result<BackupNow, AppError> {
    let CloudResult::Backup { outcome } = c.backup_now().unwrap().wait().await? else {
        panic!()
    };
    Ok(outcome)
}

async fn delete_one(c: &CloudModel) {
    let backup = c.snapshot().backups.remove(0);
    c.open_sheet(CloudSheet::Delete { backup: backup.clone() }, false);
    c.delete(backup).unwrap().wait().await.unwrap();
    assert!(c.snapshot().sheet.is_none());
}

async fn login(app: &App) {
    let cloud = app.cloud();
    let url = login_url(&cloud, None).await.unwrap();
    assert!(url.contains("/login?client=desktop&state="));
    let expected = rokan_core::cloud::challenge(&cloud.inner.state.lock().unwrap().pending.as_ref().unwrap().verifier);
    assert!(url.contains(&format!("&challenge={expected}&lang=")));
    let cb = callback(&url);
    finish_login(&cloud, cb.clone()).await.unwrap();
    assert!(finish_login(&cloud, cb).await.is_err());
    assert_eq!(cloud.snapshot().signed_in.as_deref(), Some(EMAIL));
}

#[tokio::test]
async fn recovery_reminder_survives_sign_out_and_restart() {
    let data = tempfile::tempdir().unwrap();
    let keys = Arc::new(MemoryKeyStore::new());
    let app = start_isolated(&data, keys.clone(), None).await;
    let server1 = server(&app, &["candidate", "candidate-401", LOGIN, ME, LOGIN, ME, "POST /api/auth/logout"]);
    let cloud = app.cloud();
    assert!(finish_login(&cloud, callback(&login_url(&cloud, None).await.unwrap())).await.is_err());
    let path = data.path().join("cloud.json");
    fs::create_dir(&path).unwrap();
    assert!(finish_login(&cloud, callback(&login_url(&cloud, None).await.unwrap())).await.is_err());
    fs::remove_dir(&path).unwrap();
    finish_login(&cloud, callback(&login_url(&cloud, None).await.unwrap())).await.unwrap();
    let root = cloud.snapshot().recovery_reminder.unwrap();
    assert_eq!(Some(root.clone()), app.core.root_id());
    cloud.recovery_reminder_shown(root);
    app.settled().await;
    assert_eq!(cloud.snapshot().recovery_reminder, None);
    assert!(cloud.inner.state.lock().unwrap().job.is_some());
    cloud.sign_out().unwrap().wait().await.unwrap();
    server1.join().unwrap();
    app.shutdown();
    app.settled().await;
    let app = start_isolated(&data, keys, None).await;
    let server2 = server(&app, &[LOGIN, "new-account"]);
    let cloud = app.cloud();
    finish_login(&cloud, callback(&login_url(&cloud, None).await.unwrap())).await.unwrap();
    assert_eq!(cloud.snapshot().recovery_reminder, None);
    server2.join().unwrap();
}

#[tokio::test]
async fn recovery_reminder_waits_for_display_across_restart_and_account_change() {
    let data = tempfile::tempdir().unwrap();
    let keys = Arc::new(MemoryKeyStore::new());
    let app = start_isolated(&data, keys.clone(), None).await;
    let first = server(&app, &[LOGIN, ME]);
    let cloud = app.cloud();
    finish_login(&cloud, callback(&login_url(&cloud, None).await.unwrap())).await.unwrap();
    first.join().unwrap();
    let root = cloud.snapshot().recovery_reminder.unwrap();
    assert!(cloud.inner.state.lock().unwrap().job.is_some());
    app.shutdown();
    app.settled().await;
    let app = start_isolated(&data, keys, Some(cloud.inner.port.load(Ordering::Relaxed))).await;
    let cloud = app.cloud();
    assert_eq!(cloud.snapshot().recovery_reminder.as_ref(), Some(&root));
    let second = server(&app, &["POST /api/auth/logout", LOGIN, "new-account"]);
    cloud.sign_out().unwrap().wait().await.unwrap();
    finish_login(&cloud, callback(&login_url(&cloud, None).await.unwrap())).await.unwrap();
    second.join().unwrap();
    cloud.recovery_reminder_shown("other".into());
    app.settled().await;
    assert_eq!(cloud.snapshot().recovery_reminder, Some(root));
}

#[tokio::test]
async fn login_requires_password_when_locked_with_password() {
    let unopened = App::with_backend(
        crate::backend::mock::MockBackend::new(MockScenario::Locked),
        Arc::new(Recorder::default()),
        Handle::current(),
    );
    assert!(login_url(&unopened.cloud(), None).await.is_err());
    let app = mock().await;
    app.set_password(None, PASSWORD.into()).await.unwrap();
    let c = app.cloud();
    assert!(login_url(&c, None).await.is_err());
    assert!(login_url(&c, Some("bad".into())).await.is_err());
    assert!(login_url(&c, Some(PASSWORD.into())).await.is_ok());
}

#[tokio::test(start_paused = true)]
async fn login_deadline_rejects_invalid_expired_and_cancelled_callbacks() {
    let app = mock().await;
    let c = app.cloud();
    let url = login_url(&c, None).await.unwrap();
    assert!(c.snapshot().login_expires_at.unwrap().abs_diff(now() + 600) <= 1);

    c.close_sheet();
    assert_eq!(c.snapshot().login_expires_at, None);
    assert!(finish_login(&c, callback(&url)).await.is_err());

    let cb = callback(&login_url(&c, None).await.unwrap());
    assert_eq!(finish_login(&c, format!("{cb}x")).await, Err(invalid()));
    assert_eq!(finish_login(&c, format!("{cb}&code=other")).await, Err(invalid()));
    tokio::time::advance(Duration::from_secs(600)).await;
    assert_eq!(finish_login(&c, cb).await, Err(invalid()), "expired callback");
    assert!(c.snapshot().timed_out && !c.snapshot().show_wait_note);
    c.retry_login();
    assert!(!c.snapshot().timed_out);
    let server = server(&app, &[LOGIN, ME]);
    login(&app).await;
    assert_eq!(c.snapshot().login_expires_at, None);
    server.join().unwrap();
}

#[tokio::test]
async fn lock_invalidates_the_waiting_login() {
    let app = mock().await;
    app.set_password(None, PASSWORD.into()).await.unwrap();
    let c = app.cloud();
    let cb = callback(&login_url(&c, Some(PASSWORD.into())).await.unwrap());
    app.lock().await;
    assert!(finish_login(&c, cb.clone()).await.is_err());
    app.unlock(PASSWORD.into()).await;
    assert_eq!(c.snapshot().login_expires_at, None);
    assert!(finish_login(&c, cb).await.is_err());
}

#[tokio::test]
async fn unauthorized_keeps_email_and_marks_expired() {
    let (app, backend, _) = make(MockScenario::FirstRun).await;
    let server = server(&app, &[LOGIN, ME, "401", LOGIN, ME]);
    login(&app).await;
    let c = app.cloud();
    backend.fail_next(crate::backend::mock::method::CLOUD_EXPORT, BackendError::Unavailable);
    assert!(backup_now(&c).await.is_err());
    assert!(c.snapshot().last_error.is_some());
    assert!(c.refresh().unwrap().wait().await.is_err());
    assert_eq!(c.snapshot().signed_in.as_deref(), Some(EMAIL));
    assert!(c.snapshot().expired);
    assert!(c.inner.session().await.unwrap().is_none());
    assert!(c.inner.state.lock().unwrap().job.is_none());
    login(&app).await;
    assert!(!c.snapshot().expired);
    server.join().unwrap();
}

#[tokio::test]
async fn an_expired_account_refuses_every_action() {
    let app = mock().await;
    let server = server(&app, &[LOGIN, ME, UP, LIST, "401"]);
    login(&app).await;
    let c = app.cloud();
    backup_now(&c).await.unwrap();
    let backup = c.snapshot().backups.remove(0);
    let auto = c.snapshot().auto;
    assert!(c.refresh().unwrap().wait().await.is_err());
    server.join().unwrap();
    assert!(!c.snapshot().account_active);
    assert!(c.set_auto(!auto).is_none());
    assert!(c.backup_now().is_none());
    assert!(c.refresh().is_none());
    for sheet in [CloudSheet::AddDevice, CloudSheet::Delete { backup: backup.clone() }] {
        c.open_sheet(sheet, false);
        assert_eq!(c.snapshot().sheet, None);
    }
    assert!(c.pair_device(None).is_none());
    assert!(c.delete(backup.clone()).is_none());
    app.inspect_cloud(backup);
    assert_eq!(app.restore_state().step, None);
    assert_eq!(c.snapshot().auto, auto);
    c.open_sheet(CloudSheet::Login, false);
    assert_eq!(c.snapshot().sheet, Some(CloudSheet::Login));
    c.close_sheet();
    assert!(c.sign_out().unwrap().wait().await.is_ok());
    assert_eq!(c.snapshot().signed_in, None);
}

#[test]
fn schedule_observes_quiet_period_and_minimum_gap() {
    let mut s = Schedule::default();
    assert!(!s.due([1; 32], 0));
    assert!(!s.due([2; 32], 600));
    assert!(!s.due([2; 32], 1199));
    assert!(s.due([2; 32], 1200));
    s.success([1; 32], 0, "one".into());
    s.failure([2; 32], 1, true, 0);
    assert!(!s.due([1; 32], 90000));
    assert!(!s.due([2; 32], 90600));
    assert!(s.due([2; 32], 91200));
    let mut s = Schedule::default();
    s.success([1; 32], 1, "one".into());
    assert!(!s.due([2; 32], 600));
    assert!(!s.due([2; 32], 3600));
    assert!(s.due([2; 32], 3601));
    assert!(!s.due([1; 32], 90000));
    assert!(!s.due([1; 32], 96000));
}

#[test]
fn retry_transient_failures_three_times_but_skip_oversized_backups() {
    let mut s = Schedule::default();
    let h = [1; 32];
    s.failure(h, 0, false, 0);
    for i in 1..=3 {
        assert!(!s.due(h, i * 3600 - 1));
        assert!(s.due(h, i * 3600));
        s.failure(h, i * 3600, false, 0);
    }
    assert!(!s.due(h, 20000));
    assert!(!s.due([2; 32], 21000));
    assert!(s.due([2; 32], 21600));
    let mut s = Schedule::default();
    s.failure([0; 32], 0, true, 0);
    assert!(!s.due([0; 32], 3600));
    assert!(!s.due([0; 32], 86400));
    assert!(!s.due([1; 32], 87000));
    assert!(s.due([1; 32], 87600));
}

#[tokio::test]
async fn lock_during_upload_discards_result() {
    for logout in [false, true] {
        let app = mock().await;
        let server = server(
            &app,
            if logout {
                &["POST /api/auth/desktop/token", "GET /api/me", "abort", "POST /api/auth/logout"]
            } else {
                &["POST /api/auth/desktop/token", "GET /api/me", "abort"]
            },
        );
        login(&app).await;
        app.set_password(None, PASSWORD.into()).await.unwrap();
        let cloud = app.cloud();
        let upload = tokio::spawn(async move { backup_now(&cloud).await });
        tokio::time::timeout(Duration::from_secs(5), async {
            while !RECEIVED.with(|r| r.load(Ordering::Relaxed)) {
                tokio::task::yield_now().await
            }
        })
        .await
        .unwrap();
        if logout {
            app.cloud().sign_out().unwrap().wait().await.unwrap();
        } else {
            app.lock().await
        }
        assert!(upload.await.unwrap().is_err());
        assert_eq!(app.cloud().inner.saved().schedule.last_success, None);
        assert_eq!(app.cloud().snapshot().last_success, None);
        server.join().unwrap();
    }
}

#[tokio::test]
async fn saved_recovery_key_skips_reminder_and_changing_root_uploads_immediately() {
    let app = mock().await;
    app.settings().set_recovery_saved(app.core.root_id().unwrap()).await.unwrap();

    let server = server(&app, &[LOGIN, ME, UP, LIST, UP, LIST, LIST]);

    let cloud = app.cloud();
    finish_login(&cloud, callback(&login_url(&cloud, None).await.unwrap())).await.unwrap();
    assert_eq!(cloud.snapshot().recovery_reminder, None);

    backup_now(&cloud).await.unwrap();
    app.keys().change_root_start(None).await.unwrap();
    app.keys().change_root_confirm().await.unwrap();
    app.settled().await;
    assert_eq!(backup_now(&cloud).await.unwrap(), BackupNow::UpToDate);
    server.join().unwrap();
}

#[tokio::test]
async fn add_device_then_claim_returns_same_words() {
    let app = mock().await;
    let server = server(
        &app,
        &[
            "POST /api/auth/desktop/token",
            "GET /api/me",
            "POST /api/pairings",
            "POST /api/pairings/00000001/claim",
        ],
    );
    login(&app).await;
    let c = app.cloud();
    c.open_sheet(CloudSheet::AddDevice, false);
    let started = now();
    let result = c.pair_device(None).unwrap();
    let CloudResult::Paired { pairing } = result.wait().await.unwrap() else {
        panic!()
    };
    assert!(result.wait().await.is_err());
    assert_eq!(pairing.number, "0000 0001");
    assert!((started + 600..=now() + 600).contains(&pairing.expires));
    let code = c.pairing_text(pairing.ticket).unwrap();
    assert_eq!(code, format!("{} {}", pairing.number, pairing.key));
    c.expire_pairing(pairing.ticket + 1);
    assert!(c.pairing_text(pairing.ticket + 1).is_none());
    crate::testing::set_clock(pairing.expires * 1000);
    assert!(c.pairing_text(pairing.ticket).is_none());
    c.expire_pairing(pairing.ticket);
    assert!(c.snapshot().sheet.is_none());
    let words = c.claim(Zeroizing::new(code)).await.unwrap();
    assert!(*words == app.recovery_words(None).await.unwrap().words);
    assert_eq!(words.split_whitespace().count(), 24);
    server.join().unwrap();
}

#[derive(Default)]
struct Counted {
    keys: MemoryKeyStore,
    calls: Mutex<Vec<&'static str>>,
}

impl KeyStore for Counted {
    fn load(&self) -> Result<Option<Vec<u8>>, KeyStoreError> {
        self.calls.lock().unwrap().push("read");
        self.keys.load()
    }
    fn create(&self, bytes: &[u8]) -> Result<(), KeyStoreError> {
        self.calls.lock().unwrap().push("create");
        self.keys.create(bytes)
    }
    fn replace(&self, expected: &[u8], bytes: &[u8]) -> Result<(), KeyStoreError> {
        self.calls.lock().unwrap().push("update");
        self.keys.replace(expected, bytes)
    }
    fn delete(&self) -> Result<(), KeyStoreError> {
        self.calls.lock().unwrap().push("delete");
        self.keys.delete()
    }
}

#[tokio::test]
async fn recovery_login_preserves_disabled_backups_and_requires_fresh_login() {
    let data = tempfile::tempdir().unwrap();
    let app = isolated(&data).await;
    let words = app.recovery_words(None).await.unwrap().words;
    let first = server(&app, &[LOGIN, ME]);
    login(&app).await;
    first.join().unwrap();
    app.cloud().set_auto(false).unwrap().wait().await.unwrap();
    app.shutdown();
    app.settled().await;
    let path = data.path().join("cloud.json");
    let original = fs::read(&path).unwrap();
    let app = isolated(&data).await;
    assert!(matches!(app.state().boot, BootState::RootMissing { .. }));
    let cloud = app.cloud();
    assert!(cloud.snapshot().signed_in.is_none());
    let second = server(&app, &[LOGIN, "new-account", LOGIN, ME]);
    login(&app).await;
    app.cancel_restore().await.unwrap();
    assert!(fs::read(&path).unwrap() == original);
    assert!(!cloud.snapshot().auto);
    app.recover(words, None).await.unwrap();
    assert!(cloud.snapshot().signed_in.is_none());
    login(&app).await;
    second.join().unwrap();
    assert!(!cloud.snapshot().auto);
    assert!(cloud.inner.state.lock().unwrap().job.is_none());
}

#[tokio::test]
async fn cloud_session_restart_reads_keychain_once() {
    let data = tempfile::tempdir().unwrap();
    let keys = Arc::new(Counted::default());
    let app = start_isolated(&data, keys.clone(), None).await;
    assert_eq!(*keys.calls.lock().unwrap(), ["read", "create", "read"]);
    let first = server(&app, &[LOGIN, ME]);
    login(&app).await;
    first.join().unwrap();
    app.cloud().set_auto(false).unwrap().wait().await.unwrap();
    app.shutdown();
    app.settled().await;
    keys.calls.lock().unwrap().clear();
    let app = start_isolated(&data, keys.clone(), None).await;
    assert_eq!(*keys.calls.lock().unwrap(), ["read"]);
    let cloud = app.cloud();
    assert_eq!(cloud.snapshot().signed_in.as_deref(), Some(EMAIL));
    assert_eq!(cloud.inner.token().await.unwrap().as_str(), "session");
    app.set_password(None, PASSWORD.into()).await.unwrap();
    app.lock().await;
    assert!(cloud.inner.token().await.is_err());
    app.shutdown();
    app.settled().await;
    let app = start_isolated(&data, keys, None).await;
    assert!(app.state().lock.locked);
    app.unlock(PASSWORD.into()).await;
    assert_eq!(app.cloud().inner.token().await.unwrap().as_str(), "session");
}

async fn isolated(data: &tempfile::TempDir) -> Arc<App> {
    start_isolated(data, Arc::new(MemoryKeyStore::new()), None).await
}

async fn start_isolated(data: &tempfile::TempDir, keys: Arc<dyn KeyStore>, resume_port: Option<u16>) -> Arc<App> {
    let home = tempfile::tempdir().unwrap();
    let config = RealConfig {
        tools_endpoint: data.path().join("tools.sock"),
        data_dir: data.path().into(),
        home: home.path().into(),
        agents: None,
        keystore: Ok(keys),
        restore_item: Ok(Arc::new(MemoryKeyStore::new())),
        local_user: None,
        shell: "/bin/sh".into(),
        shell_args: vec![],
    };
    let rec = Arc::new(Recorder::default());
    let backend = RealBackend::new(config, Handle::current());
    let app = App::with_backend(backend, rec.clone(), Handle::current());
    if let Some(port) = resume_port {
        app.cloud().inner.port.store(port, Ordering::Relaxed);
    }
    app.start(system("en-US"));
    rec.until(|_| app.state().boot != BootState::Starting).await;
    app
}

#[tokio::test]
async fn missing_account_id_signs_out_on_startup() {
    let data = tempfile::tempdir().unwrap();
    let keys = Arc::new(MemoryKeyStore::new());
    let app = start_isolated(&data, keys.clone(), None).await;
    let server = server(&app, &[LOGIN, ME, UP, LIST]);
    login(&app).await;
    backup_now(&app.cloud()).await.unwrap();
    server.join().unwrap();
    let port = app.cloud().inner.port.load(Ordering::Relaxed);
    app.shutdown();
    app.settled().await;

    let path = data.path().join("cloud.json");
    let mut file: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(file.as_object_mut().unwrap().remove("account_id"), Some(json!("A")));
    fs::write(&path, serde_json::to_vec(&file).unwrap()).unwrap();

    let restarted = start_isolated(&data, keys, Some(port)).await;
    let c = restarted.cloud();
    assert!(c.snapshot().signed_in.is_none());
    assert!(c.snapshot().last_success.is_none());
    assert!(c.snapshot().last_error.is_none());
    assert!(c.inner.state.lock().unwrap().job.is_none());
    assert!(c.inner.session().await.unwrap().is_none());
    let saved: Saved = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    assert!(saved.signed_in.is_none() && saved.session_hash.is_none());
    assert_eq!(
        serde_json::to_value(saved.schedule).unwrap(),
        serde_json::to_value(Schedule::default()).unwrap()
    );
    assert!(serde_json::from_value::<Saved>(file).is_err());
}

#[tokio::test]
async fn backup_now_reports_up_to_date() {
    let data = tempfile::tempdir().unwrap();
    let app = isolated(&data).await;
    let server = server(
        &app,
        &[
            LOGIN,
            ME,
            UP,
            LIST,
            LIST,
            LIST,
            "GET /api/spaces/p/backups/one",
            "GET /api/spaces/p/backups/other",
            "DELETE /api/spaces/p/backups/one",
            "POST /api/auth/logout",
        ],
    );
    login(&app).await;
    let c = app.cloud();
    assert_eq!(backup_now(&c).await.unwrap(), BackupNow::Uploaded);
    assert_eq!(backup_now(&c).await.unwrap(), BackupNow::UpToDate);
    c.refresh().unwrap().wait().await.unwrap();
    assert!(!c.snapshot().backups[0].needs_old_words);
    assert!(matches!(c.restore("one".into()).await.unwrap(), Inspected::Ready { same_root:true,device:Some(name),size,.. } if name=="Mac" && size>0));
    assert_eq!(c.restore("other".into()).await.unwrap(), Inspected::NeedsWords);
    let path = c.restore_path().unwrap();
    assert!(std::path::Path::new(&path).is_file());
    app.cancel_restore().await.unwrap();
    assert!(!std::path::Path::new(&path).exists());
    delete_one(&c).await;
    assert!(c.snapshot().backups.is_empty());
    c.set_auto(false).unwrap().wait().await.unwrap();
    let state = std::fs::read_to_string(data.path().join("cloud.json")).unwrap();
    assert!(state.contains(EMAIL) && !state.contains(r#""session""#));
    c.sign_out().unwrap().wait().await.unwrap();
    assert!(!std::fs::read_to_string(data.path().join("cloud.json")).unwrap().contains(EMAIL));
    assert!(!c.snapshot().auto);
    server.join().unwrap();
}

#[tokio::test]
async fn missing_backup_reuploads_even_without_local_edits() {
    for action in ["delete", "refresh", "manual"] {
        let app = mock().await;
        let step = if action == "delete" { "DELETE /api/spaces/p/backups/one" } else { "empty" };
        let server = server(&app, &[LOGIN, ME, UP, LIST, step, UP, LIST]);
        login(&app).await;
        let c = app.cloud();
        backup_now(&c).await.unwrap();
        let time = c.snapshot().last_success;
        match action {
            "delete" => delete_one(&c).await,
            "refresh" => {
                c.refresh().unwrap().wait().await.unwrap();
            }
            _ => (),
        }
        assert_eq!(time, c.snapshot().last_success);
        assert_eq!(backup_now(&c).await.unwrap(), BackupNow::Uploaded);
        server.join().unwrap();
    }
}

#[tokio::test]
async fn failed_login_preserves_the_active_session_but_a_new_account_must_upload_again() {
    let app = mock().await;
    let server = server(&app, &[LOGIN, ME, "candidate", "candidate-401", UP, LIST, LOGIN, "new-account", UP, LIST]);
    login(&app).await;
    let c = app.cloud();
    let cb = callback(&login_url(&c, None).await.unwrap());
    assert!(finish_login(&c, cb).await.is_err());
    assert!(c.snapshot().problem.is_some() && c.backup_now().is_none());
    c.close_sheet();
    assert_eq!(c.snapshot().signed_in.as_deref(), Some(EMAIL));
    assert_eq!(backup_now(&c).await.unwrap(), BackupNow::Uploaded);

    login(&app).await;
    assert!(c.snapshot().last_success.is_none());
    assert_eq!(backup_now(&c).await.unwrap(), BackupNow::Uploaded, "new account");
    server.join().unwrap();
}

#[tokio::test]
async fn upload_follows_server_retention_and_refresh_errors_are_separate() {
    for step in ["retained", "refresh-error"] {
        let app = mock().await;
        let server = server(&app, &[LOGIN, ME, UP, step, LIST]);
        login(&app).await;
        let c = app.cloud();
        assert_eq!(backup_now(&c).await.unwrap(), BackupNow::Uploaded);
        assert!(c.snapshot().last_success.is_some());
        if step == "retained" {
            assert_eq!(c.snapshot().backups[0].id, "newer")
        } else {
            assert!(c.snapshot().last_error.is_some())
        }
        assert_eq!(backup_now(&c).await.unwrap(), BackupNow::UpToDate);
        server.join().unwrap();
    }
}

async fn tick(c: &CloudModel) {
    let _ = c.inner.run(|inner| async move { inner.backup(true).await }).await;
}

#[tokio::test]
async fn upload_state_survives_failed_json_replacement() {
    for step in [UP, "busy", "large"] {
        let data = tempfile::tempdir().unwrap();
        let app = isolated(&data).await;
        let steps = if step == UP { vec![LOGIN, ME, UP, LIST] } else { vec![LOGIN, ME, step] };
        let server = server(&app, &steps);
        login(&app).await;
        let c = app.cloud();
        let path = data.path().join("cloud.json");
        fs::rename(&path, data.path().join("old")).unwrap();
        fs::create_dir(&path).unwrap();
        crate::testing::set_clock(1_000_000);
        let _ = backup_now(&c).await;
        assert_eq!(c.snapshot().last_success.is_some(), step == UP);
        assert_eq!(c.snapshot().last_error, Some(i18n::t("error-cloud-storage")));
        for t in [1600, 2200, 2800] {
            crate::testing::set_clock(t * 1000);
            tick(&c).await;
        }
        fs::remove_dir(&path).unwrap();
        crate::testing::set_clock(4_600_000);
        tick(&c).await;
        let persisted: Saved = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(persisted.schedule.last_success.is_some(), step == UP);
        if step == "busy" {
            assert!(c.snapshot().last_error.unwrap().contains("7200"));
        }
        if step == "large" {
            crate::testing::set_clock(100_000_000);
            tick(&c).await;
            assert_eq!(c.snapshot().last_error, Some(i18n::t("error-cloud-too-large")));
        }
        server.join().unwrap();
    }
}

#[tokio::test]
async fn invalid_receipts_and_busy_manual_retries_do_not_confirm_an_upload() {
    let app = mock().await;
    let server = server(&app, &[LOGIN, ME, "invalid-receipt", "busy", "busy", "busy", UP, LIST]);
    login(&app).await;
    let c = app.cloud();
    assert_eq!(backup_now(&c).await, Err(error("error-cloud-format")));
    assert_eq!(c.snapshot().last_success, None);

    for n in 1..=3 {
        assert!(backup_now(&c).await.is_err());
        assert_eq!(c.snapshot().failure_streak, 0, "manual attempt {n}");
    }

    assert_eq!(backup_now(&c).await.unwrap(), BackupNow::Uploaded);
    assert_eq!(c.snapshot().failure_streak, 0, "after upload");
    server.join().unwrap();
}

#[tokio::test]
async fn root_upload_resumes_after_lock_and_after_reload() {
    for reload in [false, true] {
        let data = tempfile::tempdir().unwrap();
        let keys = Arc::new(MemoryKeyStore::new());
        let app = start_isolated(&data, keys.clone(), None).await;
        let server = server(&app, &[LOGIN, ME, UP, LIST, "abort", UP, LIST]);
        login(&app).await;
        let c = app.cloud();
        backup_now(&c).await.unwrap();
        let old = c.inner.saved().schedule.uploaded;
        crate::backup_tests::add(&app, "root").await;
        if !reload {
            app.set_password(None, PASSWORD.into()).await.unwrap();
        }
        app.keys().change_root_start((!reload).then(|| PASSWORD.into())).await.unwrap();
        app.keys().change_root_confirm().await.unwrap();
        tokio::time::timeout(Duration::from_secs(5), async {
            while !RECEIVED.with(|r| r.load(Ordering::Relaxed)) {
                tokio::task::yield_now().await
            }
        })
        .await
        .unwrap();
        let path = data.path().join("cloud.json");
        let pending: Saved = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(pending.schedule.pending_root, app.core.root_id());
        let app = if reload {
            let port = c.inner.port.load(Ordering::Relaxed);
            app.shutdown();
            app.settled().await;
            start_isolated(&data, keys, Some(port)).await
        } else {
            app.lock().await;
            app.unlock(PASSWORD.into()).await;
            app
        };
        app.settled().await;
        let c = app.cloud();
        let confirmed: Saved = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        assert!(confirmed.schedule.pending_root.is_none());
        assert_eq!(confirmed.schedule.upload_id.as_deref(), Some("one"));
        assert_ne!(old, c.inner.saved().schedule.uploaded);
        assert!(c.inner.saved().schedule.uploaded.is_some());
        server.join().unwrap();
    }
}

#[tokio::test]
async fn fingerprint_recovery_restores_stopped_upload_error_without_retrying() {
    use crate::backend::mock::method::{CLOUD_EXPORT, CLOUD_FINGERPRINT};
    for (step, attempts) in [("large", 1), ("busy", 4)] {
        let (app, backend, _) = make(MockScenario::Populated { connections: 1, groups: 0 }).await;
        let mut steps = vec![LOGIN, ME];
        steps.extend(std::iter::repeat_n(step, attempts));
        let server = server(&app, &steps);
        login(&app).await;
        let c = app.cloud();
        crate::testing::set_clock(1000);
        assert!(backup_now(&c).await.is_err());
        for i in 1..attempts {
            crate::testing::set_clock((1 + i as u64 * 7200) * 1000);
            tick(&c).await;
        }
        server.join().unwrap();
        let upload_error = c.snapshot().last_error.unwrap();
        backend.fail_next(CLOUD_FINGERPRINT, BackendError::Unavailable);
        crate::testing::set_clock(100_000_000);
        tick(&c).await;
        assert_eq!(c.snapshot().last_error, Some(i18n::t(error_text(&BackendError::Unavailable).id)));
        let saved = serde_json::to_vec(&c.inner.saved()).unwrap();
        c.inner.state.lock().unwrap().saved = serde_json::from_slice(&saved).unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        c.inner.port.store(listener.local_addr().unwrap().port(), Ordering::Relaxed);
        crate::testing::set_clock(103_600_000);
        tokio::select! {
            _ = listener.accept() => panic!("unexpected cloud request after {step}"),
            _ = tick(&c) => {}
        }
        let calls = backend.calls();
        assert_eq!(calls.iter().filter(|s| s.as_str() == CLOUD_FINGERPRINT).count(), attempts + 2);
        assert_eq!(calls.iter().filter(|s| s.as_str() == CLOUD_EXPORT).count(), attempts);
        assert_eq!(c.snapshot().last_error, Some(upload_error), "{step}");
    }
}

#[tokio::test]
async fn fingerprint_read_backoff_and_missing_vault() {
    use crate::backend::mock::method::CLOUD_FINGERPRINT;
    for missing in [false, true] {
        let (app, backend, _) = make(if missing { MockScenario::RootMissing } else { MockScenario::FirstRun }).await;
        let server = server(&app, &[LOGIN, ME]);
        login(&app).await;
        let c = app.cloud();
        assert_eq!(c.inner.state.lock().unwrap().job.is_none(), missing);
        if !missing {
            for i in 0..=4 {
                backend.fail_next(CLOUD_FINGERPRINT, BackendError::Unavailable);
                crate::testing::set_clock((1 + i * 3600) * 1000);
                tick(&c).await;
                crate::testing::set_clock((601 + i * 3600) * 1000);
                tick(&c).await;
                assert_eq!(backend.calls().iter().filter(|s| s.as_str() == CLOUD_FINGERPRINT).count(), i as usize + 1);
            }
            crate::testing::set_clock(18_001_000);
            tick(&c).await;
            assert!(c.snapshot().last_error.is_none());
            assert!(c.snapshot().upload_failure.is_none());
            assert_eq!(c.snapshot().failure_streak, 0);
        }
        server.join().unwrap();
    }
}

#[tokio::test]
async fn manual_upload_retries_storage_without_enabling_auto_backup() {
    let data = tempfile::tempdir().unwrap();
    let app = isolated(&data).await;
    let server = server(&app, &[LOGIN, ME, UP, LIST, "empty", UP, LIST]);
    login(&app).await;
    let c = app.cloud();
    c.set_auto(false).unwrap().wait().await.unwrap();
    assert_eq!(backup_now(&c).await.unwrap(), BackupNow::Uploaded);
    let path = data.path().join("cloud.json");
    fs::rename(&path, data.path().join("old")).unwrap();
    fs::create_dir(&path).unwrap();
    assert_eq!(backup_now(&c).await.unwrap(), BackupNow::Uploaded);
    assert!(c.inner.state.lock().unwrap().job.is_some());
    fs::remove_dir(&path).unwrap();
    tick(&c).await;
    let saved: Saved = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    assert_eq!(saved.schedule.upload_id.as_deref(), Some("one"));
    assert!(!saved.auto);
    assert!(c.inner.state.lock().unwrap().job.is_none());
    server.join().unwrap();
}

#[tokio::test]
async fn pending_root_respects_busy_backoff_and_account_switch() {
    let app = mock().await;
    let server = server(&app, &[LOGIN, ME, "busy", "busy", "busy", "busy", LOGIN, "new-account"]);
    login(&app).await;
    let c = app.cloud();
    c.set_auto(false).unwrap().wait().await.unwrap();
    crate::testing::set_clock(1000);
    app.keys().change_root_start(None).await.unwrap();
    app.keys().change_root_confirm().await.unwrap();
    app.settled().await;
    for i in 1..=3 {
        crate::testing::set_clock(i * 7200 * 1000);
        tick(&c).await;
        assert!(c.snapshot().last_error.unwrap().contains("7200"));
        crate::testing::set_clock((i * 7200 + 1) * 1000);
        tick(&c).await;
    }
    crate::testing::set_clock(100_000_000);
    tick(&c).await;
    assert!(c.snapshot().last_error.unwrap().contains("7200"));
    assert!(c.inner.saved().schedule.pending_root.is_some());
    login(&app).await;
    assert!(c.inner.saved().schedule.pending_root.is_none());
    assert!(c.inner.state.lock().unwrap().job.is_none());
    server.join().unwrap();
}

#[test]
fn cloud_problems_have_specific_localized_messages() {
    for problem in [
        CloudError::TransferBusy { retry_after: 0 },
        CloudError::TransferBusy { retry_after: 1 },
        CloudError::UpgradeRequired,
        CloudError::PlanRequired,
        CloudError::QuotaExceeded { retry_after: None },
        CloudError::CorruptBackup,
        CloudError::InvalidCode,
    ] {
        let id = cloud_error(&problem);
        assert_ne!(id, "error-cloud-server");
        let text = Text::new(id).arg("seconds", i18n::Arg::Str("1".into()));
        assert_ne!(text.render("en"), text.render("zh-Hans"));
        assert!(!text.render("en").contains("1 seconds"));
    }

    for (e, id) in [
        (CloudError::UpgradeRequired, "error-cloud-upgrade"),
        (CloudError::PlanRequired, "error-cloud-plan"),
        (CloudError::QuotaExceeded { retry_after: Some(120) }, "error-cloud-quota"),
    ] {
        assert_eq!(cloud_error(&e), id, "mapping {id}");
    }
}

#[tokio::test]
async fn backup_operations_retry_in_the_new_space() {
    for (operation, requests) in [
        ("list", &[LOGIN, ME, "gone", "new-space", "GET /api/spaces/q/backups"][..]),
        (
            "upload",
            &[LOGIN, ME, "upload-gone", "new-space", "POST /api/spaces/q/backups", "GET /api/spaces/q/backups"],
        ),
    ] {
        let app = mock().await;
        let server = server(&app, requests);
        login(&app).await;
        let c = app.cloud();
        if operation == "list" {
            c.refresh().unwrap().wait().await.unwrap();
        } else {
            assert_eq!(backup_now(&c).await.unwrap(), BackupNow::Uploaded);
        }
        let saved = c.inner.saved();
        assert_eq!(saved.space_id.as_deref(), Some("q"), "{operation}");
        if operation == "upload" {
            assert_eq!(saved.schedule.upload_id.as_deref(), Some("one"));
            assert_eq!(serde_json::to_value(saved).unwrap()["target"]["space_id"], "q");
        }
        server.join().unwrap();
    }
}

#[tokio::test]
async fn download_404_does_not_retry() {
    let app = mock().await;
    let server = server(&app, &[LOGIN, ME, "GET /api/spaces/p/backups/gone"]);
    login(&app).await;
    let err = app.cloud().restore("gone".into()).await.err().unwrap();
    assert_eq!(err.to_string(), i18n::t("error-cloud-backup-missing"));
    server.join().unwrap();
}

#[tokio::test]
async fn upgrade_pauses_until_version_changes() {
    for step in ["upgrade", "upgrade-download", "upgrade-pair"] {
        let data = tempfile::tempdir().unwrap();
        let app = isolated(&data).await;
        let server = server(&app, &[LOGIN, ME, step]);
        let model = |version: &str| {
            CloudModel::with_client(
                app.core.clone(),
                Some(cloud::ClientId {
                    platform: "macos".into(),
                    version: version.into(),
                }),
            )
        };
        let c = model("0.1.0");
        c.load().await;
        c.inner.port.store(app.cloud().inner.port.load(Ordering::Relaxed), Ordering::Relaxed);
        finish_login(&c, callback(&login_url(&c, None).await.unwrap())).await.unwrap();
        let err = match step {
            "upgrade" => backup_now(&c).await.err(),
            "upgrade-download" => c.restore("one".into()).await.err(),
            _ => {
                c.open_sheet(CloudSheet::AddDevice, false);
                c.pair_device(None).unwrap().wait().await.err()
            }
        };
        assert_eq!(err, Some(error("error-cloud-upgrade")));
        assert!(c.snapshot().upgrade_required);
        assert!(c.inner.state.lock().unwrap().job.is_none());
        let same = model("0.1.0");
        same.load().await;
        assert!(same.snapshot().upgrade_required);
        let new = model("0.2.0");
        new.load().await;
        assert!(!new.snapshot().upgrade_required);
        server.join().unwrap();
    }
}

#[tokio::test]
async fn quota_waits_for_retry_after() {
    let app = mock().await;
    let server = server(&app, &[LOGIN, ME, "quota", UP, LIST]);
    login(&app).await;
    let c = app.cloud();
    crate::testing::set_clock(1_000_000);
    assert_eq!(backup_now(&c).await, Err(error("error-cloud-quota")));
    assert_eq!(c.snapshot().quota_retry_at, Some(1120));
    crate::testing::set_clock(1_119_000);
    tick(&c).await;
    assert!(c.snapshot().last_success.is_none());
    crate::testing::set_clock(1_120_000);
    tick(&c).await;
    assert_eq!(c.snapshot().last_success, Some(1120));
    assert_eq!(c.snapshot().quota_retry_at, None);
    server.join().unwrap();
}

#[test]
fn schedule_resets_when_target_changes() {
    let mut s = Schedule::default();
    let target = |v| schedule::Target {
        account_id: "A".into(),
        space_id: "p".into(),
        vault_id: [v; 16],
    };
    s.rebind(target(1));
    s.success([9; 32], 1, "one".into());
    let mut s: Schedule = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
    s.rebind(target(1));
    assert!(s.upload_id.is_some());
    s.rebind(target(2));
    assert!(s.upload_id.is_none() && s.uploaded.is_none());
    assert!(!s.due([9; 32], 2));
    assert!(!s.due([9; 32], 601));
    assert!(s.due([9; 32], 602));
}

#[tokio::test]
async fn auto_skips_empty_and_staged_vaults() {
    let data = tempfile::tempdir().unwrap();
    let app = isolated(&data).await;
    let server = server(&app, &[LOGIN, ME, "four", "four", UP, LIST, LIST]);
    login(&app).await;
    let c = app.cloud();
    c.refresh().unwrap().wait().await.unwrap();
    assert_eq!(c.snapshot().other_vaults.len(), 4);
    for at in [1, 601] {
        crate::testing::set_clock(at * 1000);
        tick(&c).await;
    }
    c.refresh().unwrap().wait().await.unwrap();
    assert!(c.snapshot().last_success.is_none());
    crate::backup_tests::add(&app, "new").await;
    for at in [1201, 1801] {
        crate::testing::set_clock(at * 1000);
        tick(&c).await;
    }
    assert_eq!(c.snapshot().last_success, Some(1801));
    let outside = tempfile::tempdir().unwrap();
    let file = outside.path().join("local.rokanbackup").to_string_lossy().into_owned();
    app.export_backup(file.clone(), None).await.unwrap();
    let Inspected::Ready { token, .. } = app.inspect_backup(file, None, None).await.unwrap() else {
        panic!()
    };
    app.restore_backup(token).await.unwrap();
    crate::backup_tests::add(&app, "later").await;
    for at in [6000, 6600] {
        crate::testing::set_clock(at * 1000);
        tick(&c).await;
    }
    c.refresh().unwrap().wait().await.unwrap();
    server.join().unwrap();
}

#[tokio::test]
async fn auto_failures_include_reads_exports_and_uploads() {
    use crate::backend::mock::method::{CLOUD_EXPORT, CLOUD_FINGERPRINT};
    for method in [CLOUD_FINGERPRINT, CLOUD_EXPORT, "upload"] {
        let (app, backend, _) = make(MockScenario::Populated { connections: 0, groups: 1 }).await;
        let mut paths = vec![LOGIN, ME];
        if method == "upload" {
            paths.extend(["busy"; 3]);
        }
        paths.extend([UP, LIST]);
        let server = server(&app, &paths);
        login(&app).await;
        let c = app.cloud();
        crate::testing::set_clock(1000);
        tick(&c).await;
        for n in 1..=3 {
            if method != "upload" {
                backend.fail_next(method, BackendError::Unavailable);
            }
            let at = 601 + (n - 1) * 7200;
            crate::testing::set_clock(at * 1000);
            tick(&c).await;
            let snapshot = c.snapshot();
            assert_eq!(snapshot.failure_streak, n as u8);
            assert!(snapshot.failure_code.is_some());
            assert!(snapshot.last_error.is_some());
            use crate::app::CloudNoticeChange;
            let change = app.cloud_notice(vec!["other".into()]);
            if n < 3 {
                assert_eq!(change, CloudNoticeChange::Keep);
            } else {
                let CloudNoticeChange::Post { code, notice } = change else {
                    panic!("missing cloud notice")
                };
                assert_eq!(code, snapshot.failure_code.unwrap());
                assert_eq!(notice.id, "rokan-cloud-backup");
                assert!(notice.body.contains(&snapshot.last_error.unwrap()));
                assert_eq!(app.cloud_notice(vec![code]), CloudNoticeChange::Keep);
                app.submit_notice(notice.id, notice.serial);
            }
            let f = snapshot.upload_failure.unwrap();
            assert_eq!(f.at, at);
            assert!(f.retry_at >= at + 3600);
        }
        crate::testing::set_clock(30000 * 1000);
        tick(&c).await;
        assert_eq!(c.snapshot().failure_streak, 0);
        assert_eq!(app.cloud_notice(vec!["sent".into()]), crate::app::CloudNoticeChange::Clear { withdraw: true });
        server.join().unwrap();
    }
}

#[tokio::test]
async fn status_and_alert_follow_priority() {
    let app = mock().await;
    let mut s = app.cloud().snapshot();
    s.failure_streak = 2;
    assert!(!s.sidebar_alert);
    s.expired = true;
    s.busy = CloudBusy::Uploading;
    s.upgrade_required = true;
    s.quota_retry_at = Some(1);
    s.upload_failure = Some(CloudUploadFailure {
        at: 1,
        too_large: false,
        retry_number: Some(1),
        retry_at: 3601,
    });
    s.last_success = Some(1);
    for (status, alert) in [
        (CloudStatus::Uploading, true),
        (CloudStatus::Expired, true),
        (CloudStatus::Upgrade, true),
        (CloudStatus::Quota, true),
        (CloudStatus::Failed, false),
        (CloudStatus::Done, false),
        (CloudStatus::Never, false),
        (CloudStatus::Off, true),
    ] {
        s.derive_status();
        assert_eq!((s.status, s.sidebar_alert), (status, alert));
        assert_eq!(
            s.status_icon,
            match status {
                CloudStatus::Uploading | CloudStatus::Off | CloudStatus::Never => None,
                CloudStatus::Done => Some(crate::icons::Icon::Check),
                _ => Some(crate::icons::Icon::Warning),
            }
        );
        match status {
            CloudStatus::Uploading => s.busy = CloudBusy::Idle,
            CloudStatus::Expired => s.expired = false,
            CloudStatus::Upgrade => s.upgrade_required = false,
            CloudStatus::Quota => s.quota_retry_at = None,
            CloudStatus::Failed => s.upload_failure = None,
            CloudStatus::Done => s.last_success = None,
            CloudStatus::Never => {
                s.auto = false;
                s.failure_streak = 3;
            }
            CloudStatus::Off => {}
        }
    }
}

#[tokio::test(start_paused = true)]
async fn quota_rechecks_only_the_current_deadline_without_auto() {
    let (app, _, rec) = make(MockScenario::FirstRun).await;
    crate::testing::set_clock(1_000_000);
    let c = app.cloud();
    for deadline in [1001, 1002] {
        {
            let mut s = c.inner.state.lock().unwrap();
            s.saved.auto = false;
            s.saved.quota_retry_at = Some(deadline);
        }
        c.inner.notify();
    }
    let n = rec.changed().len();
    tokio::time::advance(Duration::from_secs(1)).await;
    tokio::task::yield_now().await;
    assert_eq!(rec.changed().len(), n);
    assert_eq!(c.snapshot().status, CloudStatus::Quota);
    tokio::time::advance(Duration::from_secs(1)).await;
    tokio::task::yield_now().await;
    assert_eq!(c.snapshot().status, CloudStatus::Off);
    assert_eq!(&rec.changed()[n..], &[ModelId::Cloud]);
}

#[tokio::test]
async fn callback_claims_before_wait_and_switch_requires_cleanup() {
    let (app, backend, _) = make(MockScenario::FirstRun).await;
    let c = app.cloud();
    let server = server(&app, &[LOGIN, ME]);
    let url = login_url(&c, None).await.unwrap();
    let cb = callback(&url);
    assert!(c.accept_callback(format!("{cb}&state=bad")).is_none());
    assert!(c.accept_callback(format!("{cb}x")).is_none());
    let exchange = c.accept_callback(cb.clone()).unwrap();
    c.close_sheet();
    assert!(c.snapshot().finishing_login && c.snapshot().working);
    assert!(c.accept_callback(cb).is_none());
    drop(exchange);
    app.settled().await;
    server.join().unwrap();
    let s = c.snapshot();
    assert_eq!(s.sheet, Some(CloudSheet::Restore));
    assert!(s.just_signed_in && s.show_recovery_reminder && !s.working);
    backend.fail_next(crate::backend::mock::method::SAVE_CLOUD_SESSION, BackendError::Unavailable);
    let out = c.sign_out().unwrap();
    assert!(c.sign_out().is_none());
    c.close_sheet();
    assert!(c.snapshot().signing_out);
    assert!(out.wait().await.is_err());
    assert!(c.snapshot().switch_failed && c.snapshot().problem.is_some());
    assert_eq!(c.snapshot().restore_action, RestoreAction::RetrySignOut);
    assert_eq!(c.snapshot().sheet, Some(CloudSheet::Restore));
    c.sign_out().unwrap().wait().await.unwrap();
    assert!(c.snapshot().restore_after_login && !c.snapshot().switch_failed);
    assert_eq!(c.snapshot().sheet, Some(CloudSheet::Login));
}

#[tokio::test]
async fn account_work_blocks_sheets_and_errors_survive_unrelated_dismissal() {
    let app = mock().await;
    let server = server(&app, &[LOGIN, ME, "refresh-error", UP, LIST, LIST]);
    login(&app).await;
    let c = app.cloud();
    let refresh = c.refresh().unwrap();
    c.open_sheet(CloudSheet::AddDevice, false);
    c.close_sheet();
    assert!(c.snapshot().working && c.snapshot().sheet.is_none());
    assert!(refresh.wait().await.is_err());
    let problem = c.snapshot().problem.unwrap();
    c.open_sheet(CloudSheet::AddDevice, false);
    assert!(c.snapshot().problem.is_none());
    c.close_sheet();
    assert_eq!(c.snapshot().problem, Some(problem));
    let backup = c.backup_now().unwrap();
    c.open_sheet(CloudSheet::Restore, false);
    assert!(!c.snapshot().can_open_sheet && c.snapshot().sheet.is_none());
    drop(backup);
    app.settled().await;
    assert!(c.snapshot().can_open_sheet);
    backup_now(&c).await.unwrap();
    assert!(c.snapshot().up_to_date);
    c.open_sheet(
        CloudSheet::Delete {
            backup: c.snapshot().backups.remove(0),
        },
        false,
    );
    assert!(c.snapshot().up_to_date);
    c.close_sheet();
    assert!(c.snapshot().up_to_date);
    c.set_auto(false).unwrap().wait().await.unwrap();
    assert!(!c.snapshot().up_to_date);
    let row = c.snapshot().backups.remove(0);
    c.open_sheet(CloudSheet::Delete { backup: row.clone() }, false);
    assert!(c.delete(CloudBackup { size: 0, ..row }).is_none());
    server.join().unwrap();
}

#[test]
fn pairing_groups_the_number_separately() {
    let p = device_pairing("48219-037K3-Q7MZP-2XA9D-WHTR4-LCNBE-6VFY ".into(), 1, 600);
    assert_eq!(p.number, "4821 9037");
    assert_eq!(p.key, "K3Q7M-ZP2XA-9DWHT-R4LCN-BE6VF-Y");
}

fn foreign_backup() -> CloudBackup {
    CloudBackup {
        id: "other".into(),
        created: 1,
        device: "Fallback".into(),
        size: 1,
        needs_old_words: true,
    }
}

#[tokio::test]
async fn scans_and_claims_belong_to_the_active_words_step() {
    let app = mock().await;
    let server = server(
        &app,
        &[
            LOGIN,
            ME,
            "GET /api/spaces/p/backups/other",
            "foreign-pair",
            "POST /api/pairings",
            "POST /api/pairings/00000001/claim",
        ],
    );
    login(&app).await;
    app.inspect_cloud(foreign_backup());
    app.settled().await;
    assert_eq!(app.restore_state().step, Some(crate::app::RestoreStep::Words));
    for op in ["edit", "reset", "new", "claim", "submit"] {
        let scan = app.begin_scan().unwrap();
        match op {
            "edit" => assert!(app.pairing_edited()),
            "reset" => app.reset_restore_input(),
            "new" => {
                let active = app.begin_scan().unwrap();
                assert!(app.finish_scan(active, None));
            }
            "claim" => app.claim_pairing("bad".into()),
            _ => app.submit_restore(app.restore_state().presentation, None, Some("bad".into())),
        }
        assert!(!app.finish_scan(scan, Some("late".into())));
        app.settled().await;
        if matches!(op, "new" | "claim") {
            assert_eq!(app.restore_state().problem, Some(i18n::t("ui-cloud-invalid-pair")));
        }
    }
    let scan = app.begin_scan().unwrap();
    assert!(app.finish_scan(scan, Some("ok".into())));
    assert!(app.restore_state().problem.is_none());
    app.claim_pairing(pair::format_code("00000001", &[1; 16]));
    assert!(app.begin_scan().is_none() && !app.pairing_edited());
    app.settled().await;
    assert_eq!(app.restore_state().problem, Some(i18n::t("ui-cloud-invalid-pair")));
    let root = recovery::parse(&crate::backend::mock::mock_backup(true).words).unwrap();
    let (secret, blob) = pair::seal(&root, Uuid::nil());
    let id = app
        .cloud()
        .inner
        .run(|inner| async move { inner.request(move |api, t| api.create_pairing(t, &blob)).await.map_err(Failure::message) })
        .await
        .unwrap();
    app.claim_pairing(pair::format_code(&id.id, &secret));
    app.settled().await;
    let s = app.restore_state();
    assert!(matches!(
        s.step,
        Some(crate::app::RestoreStep::Confirm {
            same_root: false,
            replaces_data: true,
            ..
        })
    ));
    assert_eq!(s.preview.unwrap().device, "Fallback");
    assert!(!app.state().restore_pending);
    assert!(app.cloud().snapshot().show_recovery_reminder);
    app.confirm_restore(s.presentation, None);
    app.settled().await;
    assert!(app.state().restore_pending && !app.cloud().snapshot().show_recovery_reminder);
    server.join().unwrap();
}

#[tokio::test]
async fn losing_an_account_only_closes_unsubmitted_cloud_checks() {
    for mode in ["local", "cloud", "stage", "failure"] {
        let (app, backend, _) = make(MockScenario::Populated { connections: 1, groups: 0 }).await;
        let server = server(
            &app,
            if mode == "local" {
                &[LOGIN, ME]
            } else {
                &[LOGIN, ME, "GET /api/spaces/p/backups/other"]
            },
        );
        login(&app).await;
        let data = crate::backend::mock::mock_backup(true);
        let dir = tempfile::tempdir().unwrap();
        if mode == "local" {
            let path = dir.path().join("backup");
            fs::write(&path, &data.bytes).unwrap();
            app.inspect_file(app.begin_pick().unwrap(), path.to_str().unwrap().into());
        } else {
            app.inspect_cloud(foreign_backup())
        }
        app.settled().await;
        let stage = matches!(mode, "stage" | "failure");
        let gate = if stage {
            app.submit_restore(app.restore_state().presentation, None, Some(data.words));
            app.settled().await;
            let call = crate::backend::mock::method::STAGE_RESTORE;
            if mode == "failure" {
                backend.fail_next(call, BackendError::Unavailable);
            }
            let gate = backend.gate(call, 1);
            app.confirm_restore(app.restore_state().presentation, None);
            gate.entered().await;
            Some(gate)
        } else {
            None
        };
        let c = app.cloud();
        c.inner.state.lock().unwrap().saved = Saved::default();
        c.inner.notify();
        assert!(c.snapshot().lost_account);
        assert!(c.snapshot().expired && !c.snapshot().can_add_device);
        assert!(!c.snapshot().account_active && c.set_auto(false).is_none());
        assert_eq!(c.snapshot().status, CloudStatus::Expired);
        assert_eq!(c.snapshot().sheet, (mode == "cloud").then_some(CloudSheet::Restore));
        if let Some(gate) = gate {
            assert!(app.restore_state().restoring);
            gate.release();
        }
        app.settled().await;
        let s = app.restore_state();
        assert!(!s.restoring && s.cloud_backup.is_none());
        assert_eq!(app.state().restore_pending, mode == "stage");
        match mode {
            "failure" => assert_eq!(s.step, Some(crate::app::RestoreStep::Failed)),
            "local" => assert_eq!(s.step, Some(crate::app::RestoreStep::Words)),
            _ => assert!(s.step.is_none()),
        }
        server.join().unwrap();
    }
}

#[tokio::test]
async fn switching_with_a_missing_root_opens_the_new_accounts_list() {
    let (app, _, _) = make(MockScenario::RootMissingRecoverable).await;
    let server = server(&app, &[LOGIN, ME, "POST /api/auth/logout", LOGIN, "new-account", "four"]);
    login(&app).await;
    let c = app.cloud();
    c.open_sheet(CloudSheet::Restore, false);
    c.sign_out().unwrap().wait().await.unwrap();
    let s = c.snapshot();
    assert!(s.restore_after_login && s.signed_in.is_none() && !s.lost_account);
    let CloudResult::Login { url, .. } = c.begin_login(None).unwrap().wait().await.unwrap() else {
        panic!()
    };
    c.accept_callback(callback(&url)).unwrap().wait().await.unwrap();
    assert_eq!(c.snapshot().sheet, Some(CloudSheet::Restore));
    c.refresh().unwrap().wait().await.unwrap();
    let backup = c.snapshot().other_vaults.remove(0);
    assert_eq!(backup.id, "old1");
    c.close_sheet();
    app.inspect_cloud(backup);
    assert!(app.restore_state().root_missing);
    app.close_restore();
    app.settled().await;
    server.join().unwrap();
}

#[tokio::test]
async fn account_login_refreshes_and_the_reminder_stays_until_dismissed() {
    let app = mock().await;
    let (tx, rx) = std::sync::mpsc::channel();
    let server = serve(&app, &[LOGIN, ME, "four"], Some(rx));
    let c = app.cloud();
    c.open_sheet(CloudSheet::Login, false);
    let CloudResult::Login { url, ticket } = c.begin_login(None).unwrap().wait().await.unwrap() else {
        panic!()
    };
    assert_eq!(c.login_url(ticket), Some(url.clone()));
    let login = c.accept_callback(callback(&url)).unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        while !RECEIVED.with(|r| r.load(Ordering::Relaxed)) {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let during = c.snapshot();
    tx.send(()).unwrap();
    assert!(during.sheet.is_none() && !during.finishing_login && during.just_signed_in);
    login.wait().await.unwrap();
    let s = c.snapshot();
    assert!(s.sheet.is_none() && s.just_signed_in && s.show_recovery_reminder);
    assert_eq!(s.other_vaults.len(), 4);
    assert_eq!(c.login_url(ticket), None);
    c.recovery_reminder_shown(s.recovery_reminder.unwrap());
    app.settled().await;
    assert!(c.snapshot().show_recovery_reminder);
    c.hide_welcome();
    c.hide_recovery_reminder();
    assert!(!c.snapshot().just_signed_in && !c.snapshot().show_recovery_reminder);
    server.join().unwrap();
}

#[tokio::test]
async fn the_welcome_countdown_starts_after_a_list_without_other_backups() {
    for (list, refreshed, seconds) in [("empty", true, Some(5)), ("four", true, None), ("refresh-error", false, None)] {
        let app = mock().await;
        let (tx, rx) = std::sync::mpsc::channel();
        let server = serve(&app, &[LOGIN, ME, list, "empty"], Some(rx));
        let c = app.cloud();
        c.open_sheet(CloudSheet::Login, false);
        let CloudResult::Login { url, .. } = c.begin_login(None).unwrap().wait().await.unwrap() else {
            panic!()
        };
        let login = c.accept_callback(callback(&url)).unwrap();
        tokio::time::timeout(Duration::from_secs(5), async {
            while !RECEIVED.with(|r| r.load(Ordering::Relaxed)) {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        let during = c.snapshot();
        tx.send(()).unwrap();
        assert!(during.just_signed_in);
        assert_eq!(during.welcome_seconds, None, "{list}");
        login.wait().await.unwrap();
        assert_eq!(c.snapshot().problem.is_none(), refreshed);
        assert_eq!(c.snapshot().welcome_seconds, seconds, "{list}");
        tx.send(()).unwrap();
        c.refresh().unwrap().wait().await.unwrap();
        assert_eq!(c.snapshot().welcome_seconds, Some(5), "{list}");
        server.join().unwrap();
    }
}

#[tokio::test]
async fn locking_during_exchange_invalidates_the_request_before_io() {
    let app = mock().await;
    app.set_password(None, PASSWORD.into()).await.unwrap();
    let c = app.cloud();
    let url = login_url(&c, Some(PASSWORD.into())).await.unwrap();
    let serial = c.inner.serial.lock().await;
    let request = c.accept_callback(callback(&url)).unwrap();
    app.lock().await;
    app.unlock(PASSWORD.into()).await;
    drop(serial);
    assert!(request.wait().await.is_err());
    let s = c.snapshot();
    assert!(!s.working && !s.finishing_login && s.sheet.is_none() && s.signed_in.is_none());
}

#[tokio::test(start_paused = true)]
async fn queued_login_expires_without_exchanging_and_can_retry() {
    for wall in [false, true] {
        let app = mock().await;
        let c = app.cloud();
        let url = login_url(&c, None).await.unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        c.inner.port.store(listener.local_addr().unwrap().port(), Ordering::Relaxed);
        let serial = c.inner.serial.lock().await;
        let deadline = c.snapshot().login_expires_at.unwrap();
        let request = c.accept_callback(callback(&url)).unwrap();
        if wall {
            crate::testing::set_clock(deadline * 1000);
        } else {
            tokio::time::advance(Duration::from_secs(600)).await;
        }
        drop(serial);
        let exchanges = tokio::select! {
            _=listener.accept()=>1,
            _=request.wait()=>0,
        };
        assert_eq!(exchanges, 0);
        let s = c.snapshot();
        assert!(s.timed_out && !s.working && !s.finishing_login && !s.show_wait_note && s.problem.is_none());
        c.retry_login();
        assert!(c.begin_login(None).unwrap().wait().await.is_ok());
    }
}

#[tokio::test]
async fn delayed_auto_backup_shows_the_choice_and_rolls_back_on_failure() {
    let app = mock().await;
    let server = server(&app, &[LOGIN, ME]);
    login(&app).await;
    server.join().unwrap();
    let c = app.cloud();
    for fail in [false, true] {
        let serial = c.inner.serial.lock().await;
        let choice = !c.snapshot().auto;
        let save = c.set_auto(choice).unwrap();
        assert_eq!(c.snapshot().auto, choice);
        if fail {
            c.inner.state.lock().unwrap().stop();
        }
        drop(serial);
        assert_eq!(save.wait().await.is_err(), fail);
        assert_eq!(c.snapshot().auto, choice != fail);
    }
}

#[test]
fn cloud_actions_follow_the_error_kind() {
    assert_eq!(remote(CloudError::UpgradeRequired).cloud_action(), Some(CloudAction::CheckUpdate));
    assert_eq!(remote(CloudError::PlanRequired).cloud_action(), Some(CloudAction::Account));
    assert_eq!(remote(CloudError::InvalidCode).cloud_action(), None);
}
#[test]
fn countdown_stops_at_zero() {
    assert_eq!(cloud_remaining(582, 0), "9:42");
    assert_eq!(cloud_remaining(3, 5), "0:00");
}
#[test]
fn export_requires_password_when_set() {
    for (locked, empty, allowed) in [(true, true, false), (false, true, true), (true, false, true)] {
        assert_eq!(export_allowed(locked, empty), allowed);
    }
}
#[test]
fn restore_confirmation_follows_root_and_password() {
    for (same, replaces, missing, password, review, notes) in [
        (true, false, false, false, false, vec![]),
        (true, true, false, true, true, vec!["archive", "locked"]),
        (false, true, false, true, true, vec!["archive", "archive-key", "no-password"]),
        (false, false, false, false, false, vec!["no-password"]),
        (false, false, false, true, true, vec!["no-password"]),
        (true, true, true, false, true, vec!["archive", "no-password"]),
    ] {
        let p = crate::app::restore_plan(same, replaces, missing, password);
        assert_eq!(p.review, review);
        assert_eq!(p.notes, notes.into_iter().map(|id| format!("ui-backup-restore-{id}")).collect::<Vec<_>>());
        assert_eq!(p.undo_words, replaces && !same && !missing);
    }
}
