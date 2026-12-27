use super::*;
use crate::app::App;
use crate::backend::mock::{MockBackend, MockScenario, method};
use crate::backend::{Backend, BackendError};
use crate::sessions::HostKeyKind;
use crate::testing::{AFTER_SNAPSHOT_READ, make, settle, start, system};
use rokan_core::ssh::{Disconnect, Endpoint, Keeping};
use serde_json::{Value, json};
use std::time::Duration;

async fn env() -> (Arc<App>, Arc<MockBackend>, Vec<String>) {
    let (app, mock, _) = make(MockScenario::Populated { connections: 7, groups: 0 }).await;
    let ids = mock.connections().await.unwrap().iter().map(|p| p.id.to_string()).collect();
    (app, mock, ids)
}

fn saved(mock: &MockBackend) -> Value {
    serde_json::from_slice(&mock.settings().unwrap()).unwrap()
}

#[tokio::test]
async fn synchronous_events_during_start_are_kept() {
    let (app, mock, ids) = env().await;
    for (i, (kind, key)) in [
        (HostKeyKind::Unknown, "pin-key-unknown"),
        (HostKeyKind::Mismatch, "pin-key-changed"),
        (HostKeyKind::Undecidable, "pin-key-undecidable"),
    ]
    .into_iter()
    .enumerate()
    {
        mock.arm_pin_host_key(kind);
        app.pins().pin(ids[i].clone()).await.unwrap();
        let row = &app.pins().state().rows[i];
        assert_eq!(row.state, PinState::NeedsTrust);
        assert_eq!(row.reason, Some(Text::new(key).render("en")));
    }
    let unexpected = ManagerError::HostKeyUnexpected {
        connection: Uuid::nil(),
        endpoint: Endpoint {
            host: "a.example".into(),
            port: 22,
        },
    };
    mock.fail_next(method::START_PIN, BackendError::Manager(unexpected));
    app.pins().pin(ids[3].clone()).await.unwrap();
    let row = &app.pins().state().rows[3];
    assert_eq!(row.state, PinState::NeedsTrust);
    assert_eq!(row.reason, Some(Text::new("pin-key-changed").render("en")));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stale_handle_installed_late_is_stopped() {
    let (app, mock, ids) = env().await;
    let (sent, entered) = tokio::sync::oneshot::channel();
    let (resume, wait) = std::sync::mpsc::channel();
    mock.after_pin_start(move || {
        sent.send(()).unwrap();
        wait.recv_timeout(Duration::from_secs(5)).unwrap();
    });
    let start = tokio::spawn({
        let pins = app.pins();
        let id = ids[0].clone();
        async move { pins.pin(id).await }
    });
    entered.await.unwrap();
    app.pins().unpin(ids[0].clone()).await.unwrap();
    resume.send(()).unwrap();
    start.await.unwrap().unwrap();
    settle(&app).await;
    assert_eq!(mock.pin_links()[0].stops(), 1);
    assert!(app.pins().state().rows.is_empty());
}

#[tokio::test]
async fn pin_limit_and_display_options_are_persisted_after_validation() {
    let (app, mock, ids) = env().await;
    let p = app.pins();
    assert!(p.pin(Uuid::nil().to_string()).await.is_err());
    mock.set_incomplete_pin_route(Uuid::parse_str(&ids[6]).unwrap(), Uuid::parse_str(&ids[5]).unwrap());
    for id in &ids[5..] {
        assert!(p.pin(id.clone()).await.is_err());
    }
    for id in &ids[..3] {
        p.pin(id.clone()).await.unwrap();
    }
    p.pin(ids[0].clone()).await.unwrap();
    let (a, b) = tokio::join!(p.pin(ids[3].clone()), p.pin(ids[4].clone()));
    assert_ne!(a.is_ok(), b.is_ok());
    p.pin(ids[0].clone()).await.unwrap();
    assert_eq!(p.state().rows.len(), 4);
    assert_eq!(mock.pin_links().len(), 4);
    assert_eq!(saved(&mock)["pinned_hosts"].as_array().unwrap().len(), 4);
    p.set_style(PinStyle::Number).await.unwrap();
    use PinMetric::{Cpu, Disk, Memory};
    p.set_metrics(vec![Disk, Cpu]).await.unwrap();
    assert_eq!(p.state().metrics, [Cpu, Disk]);
    for order in [vec![], vec![Disk, Cpu], vec![Disk, Cpu, Disk], vec![Memory, Disk, Cpu, Memory]] {
        assert!(p.set_metric_order(order).await.is_err());
    }
    p.set_metric_order(vec![Disk, Memory, Cpu]).await.unwrap();
    assert_eq!(p.state().metrics, [Disk, Cpu]);
    for enabled in [vec![Cpu], vec![Cpu, Memory], vec![Disk, Cpu]] {
        p.set_metrics(enabled).await.unwrap();
        assert_eq!(p.state().metric_order, [Disk, Memory, Cpu]);
    }
    p.set_show_names(false).await.unwrap();
    p.set_hide_when_locked(true).await.unwrap();
    assert!(p.state().hide_default);
    p.set_hide_default(false).await.unwrap();
    for bad in [vec![], vec![PinMetric::Memory, PinMetric::Memory]] {
        assert!(p.set_metrics(bad).await.is_err());
    }
    mock.fail_next(method::SAVE_SETTINGS, BackendError::Unavailable);
    assert!(p.set_style(PinStyle::Rings).await.is_err());
    assert_eq!(p.state().style, PinStyle::Number);
    assert_eq!(p.state().metrics, [PinMetric::Disk, PinMetric::Cpu]);
    assert!(!p.state().show_names && p.state().hide_when_locked && !p.state().hide_default);
    assert_eq!(p.state().limit, 4);
    let doc = saved(&mock);
    assert_eq!(doc["pinned_style"], "number");
    assert_eq!(doc["pinned_metrics"], json!(["disk", "cpu"]));
    assert_eq!(doc["pinned_metric_order"], json!(["disk", "memory", "cpu"]));
    assert_eq!(doc["pinned_names"], false);
    assert_eq!(doc["pinned_hide_locked"], true);
    assert_eq!(doc["pinned_hide_default"], false);
}

#[tokio::test]
async fn reordering_and_unpinning_only_publish_persisted_changes() {
    let (app, mock, ids) = env().await;
    let p = app.pins();
    for id in &ids[..3] {
        p.pin(id.clone()).await.unwrap();
    }
    p.move_pin(ids[2].clone(), 0).await.unwrap();
    let order = [&ids[2], &ids[0], &ids[1]];
    assert_eq!(p.state().rows.iter().map(|r| &r.connection).collect::<Vec<_>>(), order);
    assert_eq!(saved(&mock)["pinned_hosts"], json!(order));
    for id in &ids[1..3] {
        p.unpin(id.clone()).await.unwrap();
    }
    mock.fail_next(method::SAVE_SETTINGS, BackendError::Unavailable);
    assert!(p.unpin(ids[0].clone()).await.is_err());
    assert_eq!(p.state().rows.len(), 1);
    assert_eq!(mock.pin_links()[0].stops(), 0, "failed unpin");
    p.unpin(ids[0].clone()).await.unwrap();
    assert!(p.state().rows.is_empty());
    assert_eq!(saved(&mock)["pinned_hosts"], json!([]));
    assert_eq!(mock.pin_links()[0].stops(), 1);
    p.pin(ids[0].clone()).await.unwrap();
    mock.pin_links()[0].emit(SessionEvent::Disconnected(Disconnect::Local));
    assert_eq!(p.state().rows[0].state, PinState::Live, "stale disconnect after repinning");
}

#[tokio::test]
async fn wake_asks_live_and_interrupted_lines_and_retry_also_redials_blocked_pins() {
    let (app, mock, ids) = env().await;
    let p = app.pins();
    for id in &ids[..2] {
        p.pin(id.clone()).await.unwrap();
    }

    mock.arm_pin_host_key(HostKeyKind::Unknown);
    p.pin(ids[2].clone()).await.unwrap();
    mock.arm_pin_interaction();
    p.pin(ids[3].clone()).await.unwrap();
    assert_eq!(p.state().rows[3].state, PinState::Failed);
    assert_eq!(p.state().rows[3].reason, Some(Text::new("pin-interaction").render("en")));

    let links = mock.pin_links();
    links[1].emit(SessionEvent::Disconnected(Disconnect::Local));
    p.system_woke();
    assert_eq!((links[0].reconnects(), links[1].reconnects()), (1, 1));
    p.retry(ids[0].clone());
    p.retry(ids[1].clone());
    assert_eq!((links[0].reconnects(), links[1].reconnects()), (1, 2));
    for (id, link) in ids[2..].iter().zip(&links[2..]) {
        assert_eq!(link.reconnects(), 0);
        p.retry(id.clone());
        assert_eq!(link.reconnects(), 1);
    }
}

#[tokio::test]
async fn start_is_idempotent_uses_the_backend_catalog_and_keeps_settings_on_load_failure() {
    let mock = MockBackend::new(MockScenario::Populated { connections: 2, groups: 0 });
    let ids = [Uuid::from_u128(2), Uuid::nil(), Uuid::from_u128(1)];
    let before = json!({"format":1,"pinned_hosts":ids});
    mock.set_settings(Some(before.to_string().into_bytes()));
    let (app, _) = start(mock.clone(), "en").await;
    let p = app.pins();
    mock.fail_next(method::CONNECTIONS, BackendError::Unavailable);
    assert!(p.start().await.is_err());
    assert_eq!(saved(&mock), before);
    assert!(mock.pin_links().is_empty());
    let (a, b) = tokio::join!(p.start(), p.start());
    a.unwrap();
    b.unwrap();
    assert_eq!(mock.pin_links().len(), 2);
    assert_eq!(saved(&mock)["pinned_hosts"], json!([ids[0], ids[2]]));
    assert_eq!(p.state().rows[0].connection, ids[0].to_string());
}

#[tokio::test]
async fn saved_pin_with_an_incomplete_jump_waits_for_retry() {
    let mock = MockBackend::new(MockScenario::Populated { connections: 2, groups: 0 });
    let (hop, id) = (Uuid::from_u128(1), Uuid::from_u128(2));
    mock.set_incomplete_pin_route(id, hop);
    mock.set_settings(Some(json!({"format":1,"pinned_hosts":[id]}).to_string().into_bytes()));
    let (app, _) = start(mock.clone(), "en").await;
    app.pins().start().await.unwrap();
    let row = &app.pins().state().rows[0];
    assert_eq!(row.state, PinState::Failed);
    assert_eq!(row.reason, Some(Text::new("error-connection-incomplete").render("en")));
    assert_eq!(saved(&mock)["pinned_hosts"], json!([id]));
}

#[tokio::test]
async fn start_before_settings_load_leaves_restore_available() {
    let mock = MockBackend::new(MockScenario::Populated { connections: 1, groups: 0 });
    let id = Uuid::from_u128(1);
    mock.set_settings(Some(json!({"format":1,"pinned_hosts":[id]}).to_string().into_bytes()));
    let app = App::with_backend(mock.clone(), Arc::new(crate::testing::Recorder::default()), tokio::runtime::Handle::current());
    let pins = app.pins();
    assert!(pins.start().await.is_err());
    app.start(system("en"));
    settle(&app).await;
    pins.start().await.unwrap();
    assert_eq!(pins.state().rows[0].connection, id.to_string());
}

#[tokio::test]
async fn queued_settings_write_keeps_only_successful_pin_edits() {
    for succeeds in [true, false] {
        let (app, mock, ids) = env().await;
        let gate = mock.gate(method::SAVE_SETTINGS, 1);
        if !succeeds {
            mock.fail_next(method::SAVE_SETTINGS, BackendError::Unavailable);
        }
        let pins = app.pins();
        let pin = tokio::spawn({
            let id = ids[0].clone();
            let pins = pins.clone();
            async move { pins.pin(id).await }
        });
        gate.entered().await;
        assert!(pins.state().rows.is_empty());
        let settings = app.settings();
        let write = tokio::spawn(async move { settings.set_scrollback(4321).await });
        crate::testing::until("second write queued", || app.settings().state().scrollback == 4321).await;
        gate.release();
        assert_eq!(pin.await.unwrap().is_ok(), succeeds);
        write.await.unwrap().unwrap();
        let expected = if succeeds { json!([ids[0]]) } else { json!([]) };
        assert_eq!(saved(&mock)["pinned_hosts"], expected);
        assert_eq!(pins.state().rows.len(), usize::from(succeeds));
        assert_eq!(mock.pin_links().len(), usize::from(succeeds));
    }
}

#[tokio::test]
async fn locked_snapshot_hides_names_keeps_state() {
    let (app, mock, ids) = env().await;
    let p = app.pins();
    mock.arm_pin_host_key(HostKeyKind::Mismatch);
    p.pin(ids[0].clone()).await.unwrap();
    app.set_password(None, "pw".into()).await.unwrap();
    let before = p.state();
    let check = |s: PinsSnapshot| {
        let row = &s.rows[0];
        assert_eq!(row.connection, before.rows[0].connection);
        assert_eq!(row.state, PinState::NeedsTrust);
        assert!(row.name.is_empty() && row.address.is_empty() && row.reason.is_none());
        assert_eq!(s.metrics, before.metrics);
    };
    assert!(before.rows[0].reason.is_some() && !before.rows[0].address.is_empty() && !before.rows[0].name.is_empty());
    let (tx, rx) = tokio::sync::oneshot::channel();
    let (release, resume) = std::sync::mpsc::channel();
    let read = tokio::task::spawn_blocking({
        let p = p.clone();
        move || {
            AFTER_SNAPSHOT_READ.set(Some(Box::new(move || {
                tx.send(()).unwrap();
                resume.recv_timeout(Duration::from_secs(5)).unwrap();
            })));
            p.state()
        }
    });
    rx.await.unwrap();
    app.lock().await;
    check(p.state());
    app.unlock("pw".into()).await;
    release.send(()).unwrap();
    check(read.await.unwrap());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn shutdown_and_root_change_stop_all_lines() {
    for interrupted in [true, false] {
        let (app, mock, ids) = env().await;
        let p = app.pins();
        for id in &ids[..2] {
            p.pin(id.clone()).await.unwrap();
        }
        if interrupted {
            app.keys().change_root_start(None).await.unwrap();
            mock.fail_next(
                method::CHANGE_ROOT,
                BackendError::Vault(rokan_core::vault::open::VaultError::RootChangeInterrupted),
            );
            assert!(app.keys().change_root_confirm().await.is_err());
            settle(&app).await;
        } else {
            app.shutdown();
        }
        assert!(p.state().rows.is_empty());
        assert!(p.pin(ids[2].clone()).await.is_err());
        assert!(mock.pin_links().iter().all(|l| l.stops() == 1));
        assert_eq!(saved(&mock)["pinned_hosts"], json!(&ids[..2]));
    }
}

#[test]
fn texts_exist_in_both_languages() {
    for key in [
        "pin-limit",
        "pin-metrics",
        "pin-key-unknown",
        "pin-key-changed",
        "pin-key-undecidable",
        "pin-interaction",
        "error-connection-incomplete",
        "pin-failed",
    ] {
        let text = Text::new(key);
        crate::i18n::tests::assert_complete(&text);
        assert_ne!(text.render("en"), text.render("zh-Hans"));
    }
}

#[tokio::test(start_paused = true)]
async fn pin_tracks_line_changes_and_reopens_the_collector_after_reconnect() {
    let (app, mock, ids) = env().await;
    let pins = app.pins();
    pins.pin(ids[0].clone()).await.unwrap();
    let link = mock.pin_links()[0].clone();
    let id = Uuid::parse_str(&ids[0]).unwrap();
    let line = || pins.inner.state.lock().unwrap().rows[&id].line;
    let first = mock.line(id);
    assert_eq!(line(), Some(first));
    assert_eq!(pins.state().rows[0].state, PinState::Live);
    for event in [
        SessionEvent::Disconnected(Disconnect::KeepaliveTimeout),
        SessionEvent::Reconnecting {
            attempt: 1,
            delay: Duration::ZERO,
        },
    ] {
        link.emit(event);
        assert_eq!(pins.state().rows[0].state, PinState::Reconnecting);
        assert_eq!(line(), None);
    }
    let second = mock.line(Uuid::nil());
    link.emit(SessionEvent::Bound(second));
    assert_eq!(line(), Some(second));
    assert_eq!(pins.state().rows[0].state, PinState::Live);
    for event in [SessionEvent::Reconnected, SessionEvent::Exited(Some(1)), SessionEvent::Keeping(Keeping::On)] {
        link.emit(event);
        assert_eq!(line(), Some(second));
        assert_eq!(pins.state().rows[0].state, PinState::Live);
    }

    link.emit(SessionEvent::Disconnected(Disconnect::Local));
    assert!(app.monitor().state().hosts.is_empty());
    link.emit(SessionEvent::Bound(Line(150)));
    link.emit(SessionEvent::Reconnected);
    tokio::time::advance(Duration::from_secs(1)).await;
    crate::testing::until("collector opens on the reconnected line", || {
        mock.monitor_lines().last().is_some_and(|(_, line)| *line == Line(150))
    })
    .await;
    assert_eq!(mock.monitor_lines().last(), Some(&(id, Line(150))));
    link.emit(SessionEvent::ReconnectFailed(ManagerError::Locked));
    assert_eq!(line(), None);
    assert_eq!(pins.state().rows[0].state, PinState::Failed);
    link.emit(SessionEvent::ReconnectFailed(ManagerError::Profile(ConnectionError::Incomplete {
        connection: id,
    })));
    assert_eq!(pins.state().rows[0].reason, Some(Text::new("error-connection-incomplete").render("en")));
    link.emit(SessionEvent::ReconnectFailed(ManagerError::Connect(ConnectError::Io {
        hop: 0,
        error: "remote-controlled text".into(),
    })));
    assert_eq!(pins.state().rows[0].reason, Some(Text::new("pin-failed").render("en")));
}

#[tokio::test]
async fn pin_replacement_finishes_once_despite_cancellation_or_overlap() {
    for case in ["cancel", "overlap"] {
        let (app, mock, ids) = env().await;
        let pins = app.pins();
        pins.pin(ids[0].clone()).await.unwrap();
        let old = mock.pin_links()[0].clone();
        let stop = old.hold_stop();
        let first = tokio::spawn({
            let pins = pins.clone();
            async move { pins.trust_changed().await }
        });
        stop.entered().await;
        if case == "cancel" {
            first.abort();
            assert!(first.await.unwrap_err().is_cancelled());
            assert_eq!(mock.pin_links().len(), 1);
            stop.release();
            settle(&app).await;
        } else {
            let id = Uuid::parse_str(&ids[0]).unwrap();
            let generation = || pins.inner.state.lock().unwrap().rows[&id].generation;
            let replacing = generation();
            let second = tokio::spawn({
                let pins = pins.clone();
                async move { pins.trust_changed().await }
            });
            crate::testing::until("second replacement registered", || generation() > replacing).await;
            let before_stop = mock.pin_links().len();
            stop.release();
            first.await.unwrap();
            second.await.unwrap();
            assert_eq!(before_stop, 1);
        }
        assert_eq!(old.stops(), 1, "{case}");
        assert_eq!(mock.pin_links().len(), 2);
        assert_eq!(pins.state().rows[0].state, PinState::Live);
    }
}

#[tokio::test]
async fn pin_replacement_on_another_host_can_launch_while_one_stop_is_held() {
    let (app, mock, ids) = env().await;
    let pins = app.pins();
    for id in &ids[..2] {
        pins.pin(id.clone()).await.unwrap();
    }
    let links = mock.pin_links();
    let stops = [links[0].hold_stop(), links[1].hold_stop()];
    let caller = tokio::spawn({
        let pins = pins.clone();
        async move { pins.trust_changed().await }
    });
    let held = tokio::select! {
        () = stops[0].entered() => 0,
        () = stops[1].entered() => 1,
    };
    let other = 1 - held;
    stops[other].release();
    crate::testing::until("other host did not relaunch while the first stop was held", || {
        pins.state().rows[other].state == PinState::Live
    })
    .await;
    assert_eq!(links[held].stops(), 0);
    assert_eq!(links[other].stops(), 1);
    assert_eq!(mock.pin_links().len(), 3);
    stops[held].release();
    caller.await.unwrap();
    assert_eq!(mock.pin_links().len(), 4);
    assert!(pins.state().rows.iter().all(|row| row.state == PinState::Live));
}

#[tokio::test]
async fn prelock_pin_debug_only_shows_ordered_states_and_display_options() {
    let (app, mock, ids) = env().await;
    let pins = app.pins();
    for (i, id) in ids[..2].iter().enumerate() {
        if i == 1 {
            mock.arm_pin_host_key(HostKeyKind::Unknown);
        }
        pins.pin(id.clone()).await.unwrap();
    }
    let snapshot = pins.state();
    app.set_password(None, "pw".into()).await.unwrap();
    app.lock().await;
    let debug = format!("{snapshot:?}");
    for row in &snapshot.rows {
        let row_debug = format!("{row:?}");
        for private in [&row.name, &row.address, &row.connection].into_iter().chain(row.reason.as_ref()) {
            assert!(!private.is_empty());
            assert!(!row_debug.contains(private));
            assert!(!debug.contains(private));
        }
        assert!(row_debug.contains(&format!("{:?}", row.state)));
    }
    assert!(debug.find("Live").unwrap() < debug.find("NeedsTrust").unwrap());
    for field in ["style", "metrics", "show_names", "hide_when_locked", "hide_default", "limit"] {
        assert!(debug.contains(field));
    }
}
