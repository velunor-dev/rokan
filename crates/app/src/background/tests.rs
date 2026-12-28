use super::*;
use crate::app::App;
use crate::backend::mock::{MockBackend, MockScenario};
use crate::backend::{AgentFault, Installed};
use crate::desktops::TileAction;
use crate::hosts::{HostAction, HostStatusFilter};
use crate::pins::tests::{env, saved};
use crate::testing::{agent, seconds, settle, start, until};
use rokan_core::ssh::{Disconnect, Keeping, LoginError};
use serde_json::{Value, json};
use std::time::Duration;

const WIN: Uuid = Uuid::from_u128(1);
const OTHER: Uuid = Uuid::from_u128(2);
const LIVE: HostStatus = HostStatus::Connected { sessions: 0 };

/// An app that has just started. `WIN` is a Windows host with a running agent, `OTHER` a host without one.
async fn launched(prefs: Value) -> (Arc<App>, Arc<MockBackend>) {
    let mock = MockBackend::new(MockScenario::Populated { connections: 3, groups: 0 });
    mock.set_windows(WIN, true);
    mock.set_agent(WIN, agent(Installed::Running));
    mock.set_agent(OTHER, agent(Installed::Absent));
    let mut doc = json!({"format": 1, "welcome_done": true});
    doc.as_object_mut().unwrap().extend(prefs.as_object().unwrap().clone());
    mock.set_settings(Some(doc.to_string().into_bytes()));
    let (app, _) = start(mock.clone(), "en").await;
    app.enter_shell();
    seconds(3).await;
    (app, mock)
}

fn status(app: &App, id: Uuid) -> HostStatus {
    app.hosts().row(id.to_string()).unwrap().status
}

fn fail(mock: &MockBackend, error: ManagerError) {
    mock.pin_links().last().unwrap().emit(SessionEvent::ReconnectFailed(error));
}

#[tokio::test(start_paused = true)]
async fn hosts_with_the_agent_connect_at_start_and_outlive_a_terminal() {
    let (app, mock) = launched(json!({"agent_hosts": [WIN]})).await;
    assert_eq!((status(&app, WIN), status(&app, OTHER)), (LIVE, HostStatus::Idle));
    assert!(app.sessions().state().tabs.is_empty());
    let desktops = app.desktops();
    desktops.show("overview".into(), vec![WIN.to_string()]);
    seconds(3).await;
    assert!(desktops.card(WIN.to_string()).unwrap().picture.is_some());

    let tab = app.sessions().connect(WIN.to_string());
    seconds(1).await;
    assert_eq!(status(&app, WIN), HostStatus::Connected { sessions: 1 });
    app.sessions().close_session(tab);
    seconds(1).await;
    assert_eq!(status(&app, WIN), LIVE);
    let links = mock.pin_links();
    assert_eq!((links.len(), links[0].stops()), (1, 0));
}

#[tokio::test(start_paused = true)]
async fn a_probe_decides_which_hosts_connect_at_the_next_start() {
    let silent = || crate::backend::mock::MockAgent {
        probe: Err(AgentFault::Other),
        ..agent(Installed::Running)
    };
    for (case, known, found, kept) in [
        ("running", false, agent(Installed::Running), true),
        ("about to be updated", false, agent(Installed::Outdated), true),
        ("absent", true, agent(Installed::Absent), false),
        ("stopped", true, agent(Installed::Stopped), true),
        ("stopped, new", false, agent(Installed::Stopped), false),
        ("denied", true, agent(Installed::Denied), true),
        ("no answer", true, silent(), true),
    ] {
        let hosts = |on: bool| if on { json!([OTHER]) } else { json!([]) };
        let (app, mock) = launched(json!({"agent_hosts": hosts(known), "auto_connect": false})).await;
        mock.set_agent(OTHER, found);
        app.background().ask(OTHER.to_string()).await.unwrap();
        seconds(3).await;
        assert_eq!(saved(&mock).get("agent_hosts").cloned().unwrap_or(json!([])), hosts(kept), "{case}");
        assert_eq!(status(&app, OTHER), LIVE, "{case}");
    }
}

#[tokio::test(start_paused = true)]
async fn uninstalling_forgets_the_agent_but_keeps_the_connection_for_this_run() {
    let (app, mock) = launched(json!({"agent_hosts": [WIN]})).await;
    let monitor = app.monitor();
    monitor.uninstall_confirmation(WIN.to_string()).await.unwrap();
    monitor.uninstall_agent(WIN.to_string(), false).await.unwrap();
    seconds(2).await;
    assert_eq!(saved(&mock)["agent_hosts"], json!([]));
    app.background().refresh().await.unwrap();
    assert_eq!(status(&app, WIN), LIVE);
}

#[tokio::test(start_paused = true)]
async fn the_switch_connects_and_disconnects_at_once_but_not_pinned_or_asked_hosts() {
    let (app, mock) = launched(json!({"agent_hosts": [WIN], "pinned_hosts": [OTHER], "auto_connect": false})).await;
    let asked = Uuid::from_u128(3);
    app.background().ask(asked.to_string()).await.unwrap();
    let statuses = || [WIN, OTHER, asked].map(|id| status(&app, id));
    assert_eq!(statuses(), [HostStatus::Idle, LIVE, LIVE]);
    assert_eq!(app.pins().state().rows.len(), 1);
    assert_eq!((app.pins().count(), app.tray().state().counts.pinned), (1, 1));
    app.settings().set_auto_connect(true).await.unwrap();
    assert_eq!(statuses(), [LIVE, LIVE, LIVE]);
    assert_eq!(app.pins().count(), 1);
    app.settings().set_auto_connect(false).await.unwrap();
    assert_eq!(statuses(), [HostStatus::Idle, LIVE, LIVE]);
    assert_eq!(mock.pin_links().iter().map(|link| link.stops()).sum::<u32>(), 1);
}

#[tokio::test(start_paused = true)]
async fn disconnecting_lasts_until_the_host_is_connected_again() {
    let (app, mock) = launched(json!({"agent_hosts": [WIN], "pinned_hosts": [OTHER]})).await;
    let disconnect = |id: Uuid| {
        let menu = app.desktops().menu(id.to_string());
        menu.into_iter().flatten().find(|item| item.action == HostAction::Disconnect).unwrap().enabled
    };
    assert_eq!((disconnect(WIN), disconnect(OTHER)), (true, false));
    let tabs = [WIN, OTHER].map(|id| app.sessions().connect(id.to_string()));
    seconds(2).await;
    assert_eq!((disconnect(WIN), disconnect(OTHER)), (true, true));
    for id in [WIN, OTHER] {
        app.disconnect_host(id.to_string());
    }
    seconds(3).await;
    assert_eq!((status(&app, WIN), status(&app, OTHER)), (HostStatus::Idle, LIVE));
    assert_eq!((disconnect(WIN), disconnect(OTHER)), (false, false));
    assert!(app.sessions().state().sessions.iter().all(|s| !tabs.contains(&s.id)));
    // A probe that was under way does not connect the host again.
    app.background().probed(WIN, true);
    seconds(1).await;
    assert_eq!((status(&app, WIN), disconnect(WIN)), (HostStatus::Idle, false));

    let tab = app.sessions().connect(WIN.to_string());
    until("connected", || status(&app, WIN) == HostStatus::Connected { sessions: 1 }).await;
    app.sessions().close_session(tab);
    seconds(1).await;
    assert_eq!(status(&app, WIN), LIVE);

    mock.pin_links().last().unwrap().emit(SessionEvent::Disconnected(Disconnect::KeepaliveTimeout));
    assert_eq!(app.hosts().row(WIN.to_string()).unwrap().status_text, crate::i18n::t("background-retrying"));
    assert!(disconnect(WIN));
    app.disconnect_host(WIN.to_string());
    seconds(1).await;
    assert_eq!((status(&app, WIN), disconnect(WIN)), (HostStatus::Idle, false));
}

#[tokio::test(start_paused = true)]
async fn what_stops_a_connection_is_told_with_its_way_out() {
    let (app, mock) = launched(json!({"agent_hosts": [WIN]})).await;
    let refused = |cause| {
        ManagerError::Login(Box::new(LoginError {
            connection: WIN,
            address: "root@win".into(),
            banner: None,
            cause,
        }))
    };
    let auth = |error| ConnectError::Auth { hop: 0, error };
    let exhausted = AuthError::Exhausted {
        attempted: vec!["password".into()],
        remaining: vec![],
    };
    let unexpected = ManagerError::HostKeyUnexpected {
        connection: WIN,
        endpoint: rokan_core::ssh::Endpoint { host: "win".into(), port: 22 },
    };
    let tile = || app.desktops().tile(None, app.hosts().row(WIN.to_string()).unwrap()).unwrap();
    for (error, reason, terminal, button) in [
        (refused(auth(exhausted)), "login-rejected", false, "ui-retry"),
        (unexpected, "pin-key-changed", true, "ui-host-action-connect"),
        (
            ManagerError::Connect(auth(AuthError::InteractionRequired)),
            "pin-interaction",
            true,
            "ui-host-action-connect",
        ),
    ] {
        fail(&mock, error);
        let reason = crate::i18n::t(reason);
        assert_eq!(
            status(&app, WIN),
            HostStatus::Background {
                reason: Some(reason.clone()),
                terminal
            }
        );
        let tile = tile();
        assert_eq!((tile.title, tile.action_label), (reason, Some(crate::i18n::t(button))));
        assert_eq!(tile.action, Some(TileAction::Host));
    }
    mock.pin_links()[0].emit(SessionEvent::Disconnected(Disconnect::Local));
    assert_eq!(tile().action_label, Some(crate::i18n::t("ui-retry")));
    app.background().retry(WIN.to_string());
    assert_eq!(mock.pin_links()[0].reconnects(), 1);
    app.disconnect_host(WIN.to_string());
    seconds(1).await;
    assert_eq!((status(&app, WIN), tile().action), (HostStatus::Idle, Some(TileAction::Connect)));
}

#[tokio::test(start_paused = true)]
async fn background_connections_count_as_connected() {
    let (app, _mock) = launched(json!({"agent_hosts": [WIN]})).await;
    let hosts = app.hosts();
    let state = hosts.state();
    let count = |filter| state.filters.iter().find(|item| item.filter == filter).unwrap().count;
    assert_eq!(
        (state.connected, count(HostStatusFilter::Connected), count(HostStatusFilter::Disconnected)),
        (1, 1, 2)
    );
    assert_eq!(hosts.row(WIN.to_string()).unwrap().status_text, crate::i18n::t("ui-host-status-connected"));
    let found = app.global_search(String::new(), None);
    assert_eq!(
        found.iter().filter(|hit| hit.connected).map(|hit| hit.id.clone()).collect::<Vec<_>>(),
        [WIN.to_string()]
    );
    hosts.set_status_filter(HostStatusFilter::Connected);
    assert_eq!(hosts.state().shown + hosts.state().desktops, 1);
}

#[tokio::test(start_paused = true)]
async fn every_kind_of_background_connection_follows_locks_edits_and_deletions() {
    for (case, prefs) in [
        ("pinned", json!({"pinned_hosts": [WIN]})),
        ("automatic", json!({"agent_hosts": [WIN]})),
        ("asked", json!({"auto_connect": false})),
    ] {
        let (app, mock) = launched(prefs).await;
        if case == "asked" {
            app.background().ask(WIN.to_string()).await.unwrap();
            seconds(3).await;
        }
        app.set_password(None, "pw".into()).await.unwrap();
        app.lock().await;
        app.unlock("pw".into()).await;
        seconds(1).await;
        assert_eq!((status(&app, WIN), mock.pin_links().len(), mock.pin_links()[0].stops()), (LIVE, 1, 0), "{case}");

        let editor = app.editor();
        editor.open(Some(WIN.to_string()), None).await.unwrap();
        editor.set_text(crate::editor::EditorField::Host, "changed.example".into());
        editor.save(None).await.unwrap();
        assert_eq!((status(&app, WIN), mock.pin_links().len(), mock.pin_links()[0].stops()), (LIVE, 2, 1), "{case}");

        app.hosts().delete(vec![WIN.to_string()], vec![]).await.unwrap();
        assert_eq!(mock.pin_links()[1].stops(), 1, "{case}");
        let doc = saved(&mock);
        assert_eq!((&doc["pinned_hosts"], &doc["agent_hosts"]), (&json!([]), &json!([])), "{case}");
        app.background().refresh().await.unwrap();
        assert_eq!(mock.pin_links().len(), 2, "{case}");
    }
}

#[tokio::test(start_paused = true)]
async fn pin_tracks_line_changes_and_reopens_the_collector_after_reconnect() {
    let (app, mock, ids) = env().await;
    let pins = app.pins();
    let background = app.background();
    pins.pin(ids[0].clone()).await.unwrap();
    let link = mock.pin_links()[0].clone();
    let id = Uuid::parse_str(&ids[0]).unwrap();
    let line = || background.inner.state.lock().unwrap().rows[&id].line;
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
        let (pins, background) = (app.pins(), app.background());
        pins.pin(ids[0].clone()).await.unwrap();
        let old = mock.pin_links()[0].clone();
        let stop = old.hold_stop();
        let first = tokio::spawn({
            let background = background.clone();
            async move { background.trust_changed().await }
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
            let generation = || background.inner.state.lock().unwrap().rows[&id].generation;
            let replacing = generation();
            let second = tokio::spawn({
                let background = background.clone();
                async move { background.trust_changed().await }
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
    let (pins, background) = (app.pins(), app.background());
    for id in &ids[..2] {
        pins.pin(id.clone()).await.unwrap();
    }
    let links = mock.pin_links();
    let stops = [links[0].hold_stop(), links[1].hold_stop()];
    let caller = tokio::spawn({
        let background = background.clone();
        async move { background.trust_changed().await }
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
