use super::*;
use crate::app::App;
use crate::backend::mock::{MockBackend, MockScenario, SHOWCASE_HOSTS};
use crate::hosts::SearchKind;
use crate::monitor::Watched;
use crate::testing::{make, settle, until};
use rokan_core::ssh::{CloseReason, Line, StreamEvent};

const HOST: Uuid = SHOWCASE_HOSTS[0];

#[test]
fn confirmation_sizes_follow_the_language() {
    for (lang, item, total) in [
        ("ru", "1,5 GB", "1\u{a0}500,25 MB"),
        ("en", "1.5 GB", "1500.25 MB"),
        ("zh-Hans", "1.5 GB", "1500.25 MB"),
    ] {
        assert_eq!(display_quantity("1.5 GB", lang), item);
        assert_eq!(display_quantity("1500.25 MB", lang), total);
        assert_eq!(display_size(1_500_250_000, lang), total);
        assert_eq!(display_quantity("—", lang), "—");
    }
}

impl Containers {
    fn rows(&self) -> Rows {
        self.inner.state.lock().unwrap().rows.clone()
    }

    fn confirmation(&self, target: String, action: ContainerAction) -> Option<Confirmation> {
        self.inner.state.lock().unwrap().confirmation(target, action)
    }

    async fn removal_confirmation(&self, target: String) -> Result<Confirmation, ContainersError> {
        let link = self.inner.state.lock().unwrap().session()?.link;
        self.confirmation(target, ContainerAction::Remove { volumes: false })
            .ok_or_else(changed)?
            .removal(link.as_ref())
            .await
    }

    async fn perform_confirmed(
        &self,
        target: String,
        action: ContainerAction,
        key: Arc<ContainerConfirmationKey>,
        volumes: bool,
    ) -> Result<(), ContainersError> {
        let (session, op) = {
            let state = self.inner.state.lock().unwrap();
            if key.target != target || key.action != action {
                return Err(changed());
            }
            (state.session()?, state.confirmed(&key, volumes)?)
        };
        self.inner.execute(session, target, action.label(), op).await.map(drop)
    }
}

async fn recorded() -> (Arc<App>, Arc<MockBackend>, Arc<crate::testing::Recorder>) {
    let fixture = make(MockScenario::Showcase).await;
    fixture.0.hosts().reload().await.unwrap();
    fixture
}

async fn setup() -> (Arc<App>, Arc<MockBackend>, Arc<Containers>) {
    let (app, mock, _) = recorded().await;
    let model = app.containers();
    (app, mock, model)
}

async fn watching() -> (Arc<App>, Arc<MockBackend>, Arc<Containers>, String) {
    let (app, mock, model) = setup().await;
    let id = ready(&model).await;
    (app, mock, model, id)
}

async fn ready(model: &Containers) -> String {
    model.watch_target(HOST.to_string(), None, false);
    until("container list", || model.state().status == ContainerStatus::Ready).await;
    model.rows().containers[0].id.clone()
}

async fn advance(seconds: u64) {
    tokio::time::advance(Duration::from_secs(seconds)).await;
    tokio::task::yield_now().await;
}

#[tokio::test(start_paused = true)]
async fn refresh_every_two_seconds_only_while_watched() {
    let (app, mock, model) = setup().await;
    let data = mock.docker_fixture(HOST);
    ready(&model).await;
    assert!(app.sessions().state().sessions.is_empty());
    advance(1).await;
    assert_eq!(data.lock().unwrap().refreshes, 1);
    advance(1).await;
    until("second refresh", || data.lock().unwrap().refreshes == 2).await;
    model.unwatch();
    advance(6).await;
    assert_eq!(data.lock().unwrap().refreshes, 2);
}

#[tokio::test(start_paused = true)]
async fn six_states() {
    let (_app, mock, model) = setup().await;
    let data = mock.docker_fixture(HOST);
    for (probe, expected) in [
        (Some(ProbeResult::NotInstalled), ContainerStatus::NotInstalled),
        (Some(ProbeResult::PermissionDenied), ContainerStatus::PermissionDenied),
        (Some(ProbeResult::DaemonDown), ContainerStatus::DaemonDown),
        (None, ContainerStatus::ConnectionFailed),
    ] {
        data.lock().unwrap().probe = probe;
        model.watch_target(HOST.to_string(), None, false);
        assert_eq!(model.state().status, ContainerStatus::Connecting);
        until("probe", || model.state().status == expected).await;
        let reason = model.state().message;
        assert!(!reason.is_empty());
        {
            let mut state = model.inner.state.lock().unwrap();
            state.lang = "previous";
            state.view.message = "previous".into();
        }
        assert_eq!(model.state().message, reason);
        assert!(model.state().row_selection.is_none());
        assert!(model.resource_rows(Tab::Containers, 0, 1).ids.is_empty());
    }
    data.lock().unwrap().probe = Some(ProbeResult::Ready {
        version: "27".into(),
        compose: None,
    });
    data.lock().unwrap().snapshot.containers.clear();
    model.retry();
    until("loading", || model.state().status == ContainerStatus::Loading).await;
    until("empty", || model.state().status == ContainerStatus::Empty).await;
    assert_eq!(model.state().version, "27");
    assert!(model.state().interactive);
    model.set_tab(Tab::Images);
    until("empty host images", || model.state().row_selection.is_some()).await;
    let page = model.resource_rows(Tab::Images, 0, 1);
    assert_eq!(model.state().row_selection.as_ref(), page.ids.first());
}

#[tokio::test(start_paused = true)]
async fn changed_container_reports() {
    let (_app, mock, model, id) = watching().await;
    let data = mock.docker_fixture(HOST);
    data.lock().unwrap().snapshot.containers[0].name = "renamed".into();
    model.request_action(id, ContainerAction::Stop);
    model.answer_request(model.state().pending.unwrap().id, true, false);
    until("refresh after change", || model.rows().containers[0].name == "renamed").await;
    assert_eq!(model.rows().containers[0].state, "running");
    let entry = model.state().activity.remove(0);
    assert_eq!((entry.action, entry.success), (t("containers-stop"), false));
}

async fn reject(model: &Containers, mock: &MockBackend, target: String, action: ContainerAction, confirmation: Confirmation, volumes: bool) {
    let data = mock.docker_fixture(HOST);
    let resources = || {
        let data = data.lock().unwrap();
        (
            data.snapshot.containers.clone(),
            data.snapshot.projects.clone(),
            data.images.clone(),
            data.volumes.clone(),
            data.networks.clone(),
        )
    };
    let before = resources();
    let activity = model.state().activity.len();
    let result = model.perform_confirmed(target, action, confirmation.key, volumes).await;
    assert_eq!(data.lock().unwrap().applications, 0);
    assert_eq!(resources(), before);
    assert_eq!(model.state().activity.len(), activity);
    assert!(matches!(result, Err(ContainersError::Changed { .. })));
}

#[tokio::test(start_paused = true)]
async fn stop_confirmation_binds_action_identity_and_watch() {
    for case in ["rename", "replacement", "remove", "rewatch"] {
        let (_app, mock, model) = setup().await;
        let mut id = ready(&model).await;
        let stop = model.confirmation(id.clone(), ContainerAction::Stop).unwrap();
        let action = match case {
            "rename" => {
                mock.docker_fixture(HOST).lock().unwrap().snapshot.containers[0].name = "renamed".into();
                model.refresh();
                until("renamed", || model.rows().containers[0].name == "renamed").await;
                ContainerAction::Stop
            }
            "replacement" => {
                let replacement = "a".repeat(64);
                mock.docker_fixture(HOST).lock().unwrap().snapshot.containers[0].id = replacement.clone();
                model.refresh();
                until("replacement", || model.rows().containers[0].id == replacement).await;
                id = replacement;
                ContainerAction::Stop
            }
            "remove" => ContainerAction::Remove { volumes: false },
            _ => {
                assert_eq!(ready(&model).await, id, "{case}");
                ContainerAction::Stop
            }
        };
        reject(&model, &mock, id, action, stop, false).await;
    }
}

#[tokio::test(start_paused = true)]
async fn down_confirmation_binds_members_and_config() {
    for change in ["config", "members"] {
        let (_app, mock, model) = setup().await;
        ready(&model).await;
        let down = || model.confirmation("app".into(), ContainerAction::Down).unwrap();
        let old = down();
        let data = mock.docker_fixture(HOST);
        if change == "config" {
            data.lock().unwrap().snapshot.projects[0].config_files = vec!["/new".into()];
        } else {
            data.lock().unwrap().snapshot.containers[0].id = "a".repeat(64);
        }
        model.refresh();
        until(change, || down().key != old.key).await;
        reject(&model, &mock, "app".into(), ContainerAction::Down, old, false).await;
    }
}

#[tokio::test(start_paused = true)]
async fn stale_network_and_prune_confirmations_reject_resource_changes() {
    let (_app, mock, model) = setup().await;
    ready(&model).await;
    model.set_tab(Tab::Networks);
    until("networks", || model.rows().networks.len() == 5).await;
    let network = model.rows().networks.into_iter().find(|row| row.disabled_reason.is_none()).unwrap().network;
    let action = ContainerAction::RemoveNetwork;
    let confirmation = model.confirmation(network.id.clone(), action).unwrap();
    assert!(confirmation.title.contains(&network.name));
    let data = mock.docker_fixture(HOST);
    data.lock().unwrap().networks.iter_mut().find(|n| n.id == network.id).unwrap().name = "renamed".into();
    model.refresh();
    until("new network name", || model.rows().networks.iter().any(|n| n.network.name == "renamed")).await;
    reject(&model, &mock, network.id, action, confirmation, false).await;

    model.set_tab(Tab::Images);
    until("images", || model.rows().images.len() == 5).await;
    let prune = model.confirmation(String::new(), ContainerAction::PruneImages).unwrap();

    let mut image = data.lock().unwrap().images.iter().find(|i| i.dangling).unwrap().clone();
    image.id = "f".repeat(64);
    data.lock().unwrap().images.push(image);
    model.refresh();
    until("new image", || model.rows().images.len() == 6).await;
    reject(&model, &mock, String::new(), ContainerAction::PruneImages, prune, false).await;
}

#[tokio::test(start_paused = true)]
async fn confirmed_removal_only_applies_anonymous_volume_choice_after_validation() {
    for checked in [true, false] {
        let (_app, mock, model) = setup().await;
        ready(&model).await;
        let id = model.rows().containers[3].id.clone();
        let old = model.removal_confirmation(id.clone()).await.unwrap();
        let volume = mock.docker_fixture(HOST).lock().unwrap().volumes[2].name.clone();
        assert_eq!(old.items, [format!("{} · 36 MB", &volume[..12])]);
        let action = ContainerAction::Remove { volumes: false };
        ready(&model).await;
        reject(&model, &mock, id.clone(), action, old, checked).await;
        model.request_action(id.clone(), action);
        until("removal", || model.state().pending.is_some()).await;
        model.answer_request(model.state().pending.unwrap().id, true, checked);
        until("removed", || model.rows().containers.len() == 3).await;
        let data = mock.docker_fixture(HOST);
        let data = data.lock().unwrap();
        assert_eq!(data.applications, 1);
        assert!(!data.snapshot.containers.iter().any(|row| row.id == id));
        assert_eq!(data.volumes.iter().any(|row| row.name == volume), !checked);
    }
}

#[tokio::test(start_paused = true)]
async fn env_values_masked_in_activity() {
    let (_app, _, model, id) = watching().await;
    model.select_row(id.clone());
    until("details", || model.state().details.is_some()).await;
    assert_eq!(model.reveal_env(id, "NODE_ENV".into()).as_deref(), Some("production"));
    let spec = RunSpec {
        image: "node:20-alpine".into(),
        name: "demo".into(),
        env: vec!["TOKEN=hidden-value".into()],
        ..Default::default()
    };
    let preview = model.run_preview(spec.clone()).unwrap();
    assert!(preview.contains("--env-file") && !preview.contains("hidden-value"));
    let invalid = RunSpec {
        env: vec!["X=line\nbreak".into()],
        ..spec.clone()
    };
    assert!(matches!(model.run_preview(invalid), Err(RunError::Invalid { .. })));
    model.present(Some(ContainerSheet::Run), String::new());
    model.run_selected(spec, false).unwrap().finish().await.unwrap();
    let snapshot = model.state();
    assert!(snapshot.activity[0].success);
    assert!(!format!("{snapshot:?}").contains("hidden-value"));
    assert!(!format!("{snapshot:?}").contains("production"));
}

#[tokio::test(start_paused = true)]
async fn logs_cap_5000_lines() {
    let (app, mock, recorder) = recorded().await;
    let model = app.containers();
    ready(&model).await;
    settle(&app).await;
    let before = recorder.changed().len();
    let data = mock.docker_fixture(HOST);
    model.set_logging(true);
    until("log stream", || data.lock().unwrap().logs.is_some()).await;
    let tx = data.lock().unwrap().logs.clone().unwrap();
    let lines = (0..5002).map(|n| format!("INFO {n}\n")).collect::<String>();
    tx.send(StreamEvent::Stdout(lines.into_bytes().into())).unwrap();
    tx.send(StreamEvent::Stderr(b"ERR".to_vec().into())).unwrap();
    tx.send(StreamEvent::Stderr(b"OR last".to_vec().into())).unwrap();
    tx.send(StreamEvent::Exit(Some(1))).unwrap();
    tx.send(StreamEvent::Closed(CloseReason::Remote)).unwrap();
    until("logs end", || model.logs().ended.is_some()).await;
    let logs = model.logs();
    let delta = model.log_delta(logs.stream, logs.id.clone(), 0, logs.next - 1);
    assert!(!delta.reset);
    assert_eq!(delta.drop_front, u32::try_from(logs.first).unwrap());
    assert_eq!(delta.data.lines.len(), 1);
    model.set_following(false);
    let end = model.log_delta(logs.stream, logs.id.clone(), logs.first, logs.next);
    assert!(!end.data.following && end.data.ended.is_some() && end.data.lines.is_empty());
    {
        let mut state = model.inner.state.lock().unwrap();
        state.lang = "previous";
        state.logs.ended = Some("previous".into());
    }
    model.versions();
    assert_eq!(model.logs().ended, logs.ended);
    for (id, first, next) in [
        (String::new(), 0, 0),
        (logs.id.clone(), logs.first + 1, logs.next),
        (logs.id.clone(), logs.first, logs.next + 1),
    ] {
        let reset = model.log_delta(logs.stream, id, first, next);
        assert!(reset.reset);
        assert_eq!(reset.data.lines.len(), 5000);
    }
    assert!(!recorder.changed()[before..].contains(&ModelId::Containers));
    assert_eq!(logs.lines.len(), 5000);
    assert_eq!(logs.lines[0].text, "INFO 3");
    assert_eq!(logs.lines.last().unwrap().level, LogLevel::Error);
}

#[tokio::test(start_paused = true)]
async fn leaving_closes_logs_but_preserves_container_search() {
    let (_app, mock, model, id) = watching().await;
    let data = mock.docker_fixture(HOST);
    model.set_logging(true);
    until("logs open", || data.lock().unwrap().logs.is_some()).await;
    model.inner.state.lock().unwrap().line(false, b"first");
    let first = model.logs();
    model.inner.state.lock().unwrap().line(false, b"second");
    assert_eq!(model.logs_since(first.next).lines.len(), 1);
    model.unwatch();
    until("logs closed", || data.lock().unwrap().logs.as_ref().unwrap().is_closed()).await;
    assert!(model.logs().lines.is_empty());
    let results = model.search("APP-web".into());
    assert_eq!(results.len(), 1, "search after leaving");
    assert_eq!(results[0].kind, SearchKind::Container);
    assert!(results[0].id.contains(&id));
    assert!(results[0].id.contains(&HOST.to_string()));
}

#[test]
fn pull_totals_exclude_extraction() {
    let mut state = State::default();
    state.line(true, b"e4fff0779e6d: Downloading [=>]  1MB/12MB");
    let total = state.pull.layers[0].total.unwrap();
    state.line(true, b"e4fff0779e6d: Extracting [=>]  2MB/37MB");
    assert_eq!(state.pull.layers[0].total, Some(total));
    assert_eq!(state.pull.layers[0].status, "Extracting");
}

#[tokio::test(start_paused = true)]
async fn cancelling_a_pull_allows_another_to_run_while_sampling_is_paused() {
    let (_app, mock, model) = setup().await;
    ready(&model).await;
    let data = mock.docker_fixture(HOST);
    model.pull("acme/app:2.4.2".into());
    until("pull layers", || !model.pull_delta(0, 0).data.layers.is_empty()).await;
    model.cancel_pull();
    until("pull closed", || data.lock().unwrap().pull.as_ref().unwrap().is_closed()).await;
    assert!(!model.pull_delta(0, 0).data.running);
    assert!(model.pull_delta(0, 0).data.ended.is_some());
    model.pull("web".into());
    model.set_visible(false);
    advance(5).await;
    assert!(model.pull_delta(0, 0).data.running, "paused during second pull");
    assert_eq!(data.lock().unwrap().refreshes, 1);
    model.set_visible(true);
    until("resume", || data.lock().unwrap().refreshes > 1).await;
}

#[test]
fn a_failed_pull_names_the_missing_tag() {
    let missing = "Error response from daemon: Manifest Unknown: manifest unknown";
    for (image, output, text) in [
        ("registry:5000/acme/app:2.4", missing, "Tag 2.4 was not found"),
        ("registry:5000/acme/app", missing, "Tag latest was not found"),
        ("acme/app:2.4@sha256:0123", missing, "Pull failed"),
        ("nginx:latest", "denied: requested access to the resource is denied", "Pull failed"),
    ] {
        let pull = PullState {
            image: image.into(),
            other: vec!["Using default tag".into(), output.into()],
            ..Default::default()
        };
        assert!(pull.explain("en").starts_with(text), "{image}");
    }
}

#[tokio::test(start_paused = true)]
async fn the_page_keeps_its_host_then_follows_the_focused_session() {
    let (app, _, model) = setup().await;
    let first = app.hosts().command_targets().remove(0).id;
    model.watch_default();
    assert_eq!(model.state().connection, first);
    let next = SHOWCASE_HOSTS.map(|id| id.to_string()).into_iter().find(|id| *id != first).unwrap();
    app.sessions().connect(next.clone());
    model.watch_default();
    assert_eq!(model.state().connection, first);
    model.unwatch();
    model.watch_default();
    assert_eq!(model.state().connection, next);
}

#[tokio::test(start_paused = true)]
async fn enter_opens_tab_with_exec() {
    let (app, mock, model) = setup().await;
    let id = ready(&model).await;
    let session = model.enter(id.clone()).unwrap().finish().await.unwrap();
    settle(&app).await;
    let sessions = app.sessions();
    assert!(sessions.state().tabs[0].title.starts_with("app-web @ "));
    let shell = sessions.state().sessions[0].container.clone().unwrap();
    assert_eq!(shell.name, "app-web");
    assert_eq!(shell.image, model.rows().containers.iter().find(|row| row.id == id).unwrap().image);
    let bytes = mock.take_outbound(Uuid::parse_str(&session).unwrap(), &sessions.terminal(&session).unwrap());
    assert_eq!(
        String::from_utf8(bytes).unwrap(),
        format!("exec docker exec -it '{id}' sh -c 'command -v bash >/dev/null && exec bash || exec sh'\r")
    );
}

#[tokio::test(start_paused = true)]
async fn right_panel_samples_every_five_seconds() {
    let (app, mock, _model) = setup().await;
    let data = mock.docker_fixture(HOST);
    let monitor = app.monitor();
    monitor.sessions(1, [(HOST, Watched { token: 1, line: Line(1) })].into());
    until("panel", || data.lock().unwrap().samples == 1).await;
    assert_eq!(monitor.host(HOST.to_string()).unwrap().containers.len(), 4);
    for _ in 0..4 {
        advance(1).await;
    }
    assert_eq!(data.lock().unwrap().samples, 1);
    advance(1).await;
    until("second sample", || data.lock().unwrap().samples == 2).await;
    monitor.sessions(2, Default::default());
    advance(6).await;
    assert_eq!(data.lock().unwrap().samples, 2);
}

#[tokio::test(start_paused = true)]
async fn project_and_resource_confirmations_include_dependencies() {
    use ContainerAction::*;
    let (_app, _, model) = setup().await;
    ready(&model).await;
    assert_eq!(model.state().groups.iter().map(|g| g.count).collect::<Vec<_>>(), [3, 1]);

    let link = model.inner.state.lock().unwrap().session().unwrap().link;
    let confirm = model.confirmation("app".into(), Down).unwrap().down(link.as_ref()).await.unwrap();
    for name in ["app_default", "app_cache", "app_redis-data"] {
        assert!(confirm.consequence.contains(name), "{name}");
    }
    assert!(!model.available_images().await.unwrap().is_empty());

    let id = model.rows().containers[3].id.clone();
    assert_eq!(model.removal_confirmation(id).await.unwrap().items.len(), 1);
    assert_eq!(model.state().selected, Some(model.rows().containers[0].id.clone()));
    for action in [StopAll, Down] {
        let confirm = model.confirmation("app".into(), action).unwrap();
        assert_eq!(confirm.items, ["app-web", "app-worker", "app-redis"]);
        assert!(confirm.consequence.contains("app-web"));
    }
    assert!(model.compose_file("app".into()).await.unwrap().contains("redis:7.4-alpine"));
    model.set_tab(Tab::Images);
    until("images", || model.rows().images.len() == 5).await;
    let image = model.rows().images.remove(1);
    assert!(image.disabled_reason.unwrap().contains("db-migrate"));
    assert!(model.confirmation(image.image.id.clone(), RemoveImage).is_none());
    model.request_action(image.image.id, RemoveImage);
    assert!(model.state().pending.is_none());
    let prune = model.confirmation(String::new(), PruneImages).unwrap();
    assert_eq!(prune.size.as_deref(), Some("409 MB"));
    assert!(prune.items[0].contains("e7a13f58c204"));
    model.request_action(String::new(), PruneImages);
    model.answer_request(model.state().pending.unwrap().id, true, false);
    until("pruned", || model.rows().images.len() == 4).await;
    model.set_tab(Tab::Volumes);
    until("volumes", || model.rows().volumes.len() == 5).await;
    let volumes = model.rows().volumes;
    assert_eq!(volumes.iter().filter(|r| r.anonymous).count(), 1);
    assert!(volumes[2].anonymous);
    assert!(volumes[2].disabled_reason.as_ref().unwrap().contains("db-migrate"));
    assert!(model.confirmation("old_uploads".into(), RemoveVolume).is_some());
    model.set_tab(Tab::Networks);
    until("networks", || model.rows().networks.len() == 5).await;
    let networks = model.rows().networks;
    assert_eq!(networks[0].addresses.len(), 3);
    assert_eq!(networks.iter().filter(|r| r.builtin).count(), 3);
    assert_eq!(networks.iter().filter(|r| r.disabled_reason.is_none()).count(), 1);
    model.inner.state.lock().unwrap().view.projects[0].config_files.clear();
    assert!(model.confirmation("app".into(), ContainerAction::Down).is_none());
}

#[tokio::test(start_paused = true)]
async fn disappearing_container_ends_logs_with_a_reason() {
    let (_app, mock, model, id) = watching().await;
    model.set_logging(true);
    until("first lines", || !model.logs().lines.is_empty()).await;
    let data = mock.docker_fixture(HOST);
    data.lock().unwrap().snapshot.containers.remove(0);
    advance(2).await;
    until("closed", || model.state().error.is_some()).await;
    assert_eq!(model.state().error, Some(t("containers-changed")));
    assert_ne!(model.logs().id, id);
}
#[tokio::test(start_paused = true)]
async fn inspect_and_restart_before_creating_and_pruning_resources() {
    let (_app, mock, model, id) = watching().await;
    model.select_row(id.clone());
    until("details", || model.state().details.is_some()).await;
    let details = model.state().details.unwrap();
    assert_eq!(details.command, "node server.js");
    assert!(!details.image_created.is_empty());

    model.inner.state.lock().unwrap().view.details.as_mut().unwrap().name = "stale".into();
    model.request_action(id, ContainerAction::Restart);
    settle(&_app).await;
    assert_eq!(model.state().details.unwrap().name, "app-web", "after restart");
    model.present(Some(ContainerSheet::Volume), String::new());
    assert!(model.create_volume("bad\nname".into(), "".into()).is_err());
    model.create_volume("saved".into(), "".into()).unwrap().finish().await.unwrap();
    until("created volume", || model.state().row_selection.as_deref() == Some("saved")).await;
    model.present(Some(ContainerSheet::Network), String::new());
    model
        .create_network("unused".into(), "".into(), "10.0.0.0/8".into())
        .unwrap()
        .finish()
        .await
        .unwrap();
    until("created network", || {
        model
            .rows()
            .networks
            .iter()
            .any(|r| r.network.name == "unused" && Some(r.network.id.clone()) == model.state().row_selection)
    })
    .await;
    model.request_prune();
    until("estimate", || model.state().pending.is_some()).await;
    let confirm = model.state().pending.unwrap().confirmation;
    assert_eq!(confirm.items.len(), 4);
    assert!(confirm.size.is_some());
    let data = mock.docker_fixture(HOST);
    assert_eq!(data.lock().unwrap().networks.last().unwrap().driver, "bridge");
    model.answer_request(model.state().pending.unwrap().id, true, false);
    until("system prune", || model.rows().containers.len() == 3).await;
    let data = data.lock().unwrap();
    assert_eq!(data.volumes.last().unwrap().driver, "local");
    assert_eq!(data.volumes.len(), 6);
    assert_eq!(data.snapshot.containers.len(), 3);
    assert_eq!(data.images.len(), 4);
    assert!(data.networks.iter().all(|n| n.name != "unused"));
    assert!(data.networks.iter().any(|n| n.name == "app_default"));
}
#[tokio::test(start_paused = true)]
async fn compose_refuses_rebuilt_members_and_changed_paths() {
    for path in [true, false] {
        let (_app, mock, model) = setup().await;
        ready(&model).await;
        let down = model.confirmation("app".into(), ContainerAction::Down).unwrap();
        let data = mock.docker_fixture(HOST);
        if path {
            data.lock().unwrap().snapshot.projects[0].config_files = vec!["/new".into()];
        } else {
            data.lock().unwrap().snapshot.containers[0].id = "a".repeat(64);
        }
        assert!(matches!(
            model.perform_confirmed("app".into(), ContainerAction::Down, down.key, false).await,
            Err(ContainersError::Changed { .. })
        ));
    }
}
#[tokio::test(start_paused = true)]
async fn image_removal_binds_the_clicked_tag() {
    let (_app, mock, model) = setup().await;
    let data = mock.docker_fixture(HOST);
    let mut alias = data.lock().unwrap().images[0].clone();
    alias.id = "f".repeat(64);
    data.lock().unwrap().images.push(alias.clone());
    alias.tag = "second".into();
    data.lock().unwrap().images.push(alias.clone());
    ready(&model).await;
    model.set_tab(Tab::Images);
    until("images", || model.rows().images.len() == 7).await;
    let key = format!("{}@{}:second", alias.id, alias.repository);
    assert!(model.confirmation(key.clone(), ContainerAction::RemoveImage).unwrap().title.contains("second"));
    model.select_row(key.clone());
    assert_eq!(model.state().row_selection.as_ref(), Some(&key));
    model.request_action(key, ContainerAction::RemoveImage);
    model.answer_request(model.state().pending.unwrap().id, true, false);
    until("removed tag", || model.rows().images.len() == 6).await;
    assert_eq!(data.lock().unwrap().images.len(), 6);
}
#[test]
fn bounded_logs_locate_level_words_in_utf16() {
    let mut s = State::default();
    for (text, word) in [
        ("ERROR: failed", "ERROR"),
        ("level=warning", "warning"),
        ("2026-01-02T09:00:00Z 🚨 noterror [Error]", "Error"),
        ("normal", ""),
    ] {
        s.line(false, text.as_bytes());
        let line = s.lines.back().unwrap();
        let units = text.encode_utf16().collect::<Vec<_>>();
        let range = line.level_start as usize..(line.level_start + line.level_length) as usize;
        assert_eq!(String::from_utf16(&units[range]).unwrap(), word);
    }

    for _ in 0..256 {
        s.line(false, &[b'x'; 16384]);
    }
    assert!(s.lines.len() <= 128);
    assert!(reason("containers-in-use", std::iter::once("n".repeat(4096)), "en").unwrap().len() < 1024);
}

#[tokio::test(start_paused = true)]
async fn completion_survives_leaving_but_not_lock() {
    let (_app, _, model) = setup().await;
    ready(&model).await;
    let session = model.inner.state.lock().unwrap().session().unwrap();
    model.unwatch();
    model.inner.execute(session, "test".into(), "containers-prune", Operation::Prune).await.unwrap();
    ready(&model).await;
    assert_eq!(model.state().activity[0].target, "test");
    let session = model.inner.state.lock().unwrap().session().unwrap();
    model.clear();
    let _ = model.inner.execute(session, "locked".into(), "containers-prune", Operation::Prune).await;
    assert!(model.inner.state.lock().unwrap().history.is_empty());
}

#[tokio::test(start_paused = true)]
async fn destination_selection_and_compose_follow_live_rows() {
    let (_app, mock, model, first) = watching().await;
    let data = mock.docker_fixture(HOST);
    let second = data.lock().unwrap().snapshot.containers[1].id.clone();
    assert!(!model.state().interactive);
    model.watch_target(HOST.to_string(), Some(second.clone()), true);
    assert!(model.state().row_selection.is_none());
    until("destination", || model.state().row_selection.as_ref() == Some(&second)).await;
    assert!(model.state().interactive);
    model.set_console(ContainerConsole::Compose);
    assert_eq!(model.state().console, ContainerConsole::Compose);
    let version = model.state().rows_version;
    data.lock().unwrap().snapshot.projects[0].config_files.clear();
    advance(2).await;
    until("invalid compose", || model.state().console == ContainerConsole::Logs).await;
    assert!(model.state().compose_issue.is_some());
    assert_eq!(model.state().rows_version, version);
    model.set_logging(true);
    model.set_visible(false);
    assert_eq!(model.logs().id, "");
    model.set_visible(true);
    assert_eq!(model.logs().id, second);
    data.lock().unwrap().snapshot.containers.remove(1);
    model.refresh();
    until("first remaining", || model.state().row_selection.as_ref() == Some(&first)).await;
    assert_eq!(model.state().error, Some(t("containers-changed")));
    assert!(model.state().rows_version > version);
    assert_eq!(model.logs().id, first);
}

#[tokio::test(start_paused = true)]
async fn requests_are_scoped_to_one_watch_tab_and_form() {
    let (app, mock, model, id) = watching().await;
    let data = mock.docker_fixture(HOST);
    model.request_action(id.clone(), ContainerAction::Remove { volumes: false });
    model.present(Some(ContainerSheet::Run), "draft".into());
    model.present(None, String::new());
    settle(&app).await;
    assert!(model.state().pending.is_none());
    model.request_prune();
    model.request_prune();
    assert!(model.state().estimating);
    model.set_tab(Tab::Images);
    model.set_tab(Tab::Containers);
    settle(&app).await;
    assert!(!model.state().estimating && model.state().pending.is_none());
    model.request_action("app".into(), ContainerAction::Down);
    until("down", || model.state().pending.is_some()).await;
    let old = model.state().pending.unwrap();
    assert!(old.confirmation.consequence.contains("app_default"));
    model.retry();
    until("reconnect", || model.state().status == ContainerStatus::Ready).await;
    model.request_action(id.clone(), ContainerAction::Stop);
    let stop = model.state().pending.unwrap();
    assert!(stop.confirmation.consequence.contains("8080"));
    assert_eq!(stop.confirmation.action, t("containers-stop-button"));
    model.answer_request(old.id, true, false);
    assert_eq!(model.state().pending.unwrap().id, stop.id);
    assert_eq!(data.lock().unwrap().applications, 0);
    model.answer_request(stop.id, true, false);
    model.answer_request(stop.id, true, false);
    until("stopped", || model.state().selected_row.is_some_and(|r| r.state == "exited")).await;
    assert_eq!(data.lock().unwrap().applications, 1);
}

#[tokio::test(start_paused = true)]
async fn run_reveals_one_shell_action_even_if_the_waiter_leaves() {
    let (app, _, model, _) = watching().await;
    model.set_tab(Tab::Images);
    model.present(Some(ContainerSheet::Run), "nginx".into());
    let spec = RunSpec {
        image: "nginx:latest".into(),
        name: "test-web".into(),
        ..Default::default()
    };
    drop(model.run_selected(spec, true).unwrap());
    until("new row", || model.state().enter_ready).await;
    assert_eq!(model.state().tab, Tab::Containers);
    assert!(model.state().sheet.is_none());
    assert_eq!(model.state().selected_row.unwrap().name, "test-web");
    let job = model.take_enter().unwrap();
    assert!(model.take_enter().is_none());
    let session = job.finish().await.unwrap();
    settle(&app).await;
    assert_eq!(app.sessions().state().sessions[0].container.as_ref().unwrap().name, "test-web");
    app.sessions().close_session(session);
    settle(&app).await;
    model.request_action(model.state().selected.unwrap(), ContainerAction::Stop);
    assert!(model.state().pending.unwrap().confirmation.title.contains("test-web"));
}

#[tokio::test(start_paused = true)]
async fn pull_progress_does_not_advance_table_versions() {
    let (_app, _, model, _) = watching().await;
    let before = model.state();
    model.pull("nginx:latest".into());
    until("all layers", || model.pull_delta(0, 0).data.layers.len() == 6).await;
    let progress = model.pull_delta(0, 0).data;
    assert!(
        progress
            .summary
            .contains(&format!("{} / {}", crate::format::bytes(73_000_000), crate::format::bytes(238_000_000)))
    );
    assert_eq!(model.state().rows_version, before.rows_version);
    assert!(model.state().pull_version > before.pull_version);
    model.cancel_pull();
    assert!(!model.pull_delta(0, 0).data.summary.contains(" · "));
}

#[test]
fn layer_bytes_saturate_and_sampling_waits_a_quarter_second() {
    let mut state = State::default();
    let now = std::time::Instant::now();
    state.pull.running = true;
    state.pull.layers.push(PullLayer {
        id: "a".into(),
        status: "Downloading".into(),
        current: Some(10),
        total: Some(100),
    });
    state.sample_pull(now);
    state.sample_pull(now + Duration::from_millis(249));
    assert!(!state.pull.summary.contains(" · "));
    state.sample_pull(now + Duration::from_millis(250));
    assert!(state.pull.summary.ends_with(&crate::format::rate(40)));
    state.pull.layers[0].current = Some(1);
    state.sample_pull(now + Duration::from_millis(500));
    assert!(state.pull.summary.ends_with(&crate::format::rate(0)));
    for status in ["Pull complete", "Download complete", "Extracting", "Verifying Checksum"] {
        state.pull.layers[0].status = status.into();
        assert_eq!(state.pull.totals(), (100, 100));
    }
    state.pull.layers.push(PullLayer {
        id: "b".into(),
        status: "Downloading".into(),
        current: Some(u64::MAX),
        total: Some(u64::MAX),
    });
    assert_eq!(state.pull.totals(), (u64::MAX, u64::MAX));
}

#[tokio::test(start_paused = true)]
async fn changing_watch_before_jobs_are_polled_cannot_move_the_new_page() {
    let (app, mock, model, id) = watching().await;
    let enter = model.enter(id).unwrap();
    model.present(Some(ContainerSheet::Run), "old".into());
    let run = model
        .run_selected(
            RunSpec {
                image: "nginx".into(),
                name: "old-web".into(),
                ..Default::default()
            },
            true,
        )
        .unwrap();
    let next = SHOWCASE_HOSTS[1];
    model.watch_target(next.to_string(), None, false);
    until("next host", || model.state().status == ContainerStatus::Ready).await;
    model.present(Some(ContainerSheet::Run), "next".into());
    assert!(matches!(run.finish().await, Err(ContainersError::Changed { .. })));
    assert!(matches!(enter.finish().await, Err(ContainersError::Changed { .. })));
    settle(&app).await;
    let state = model.state();
    assert_eq!(state.sheet, Some(ContainerSheet::Run));
    assert_eq!(state.image, "next");
    assert!(!state.enter_ready && state.error.is_none());
    assert!(app.sessions().state().sessions.is_empty());
    assert_eq!(mock.docker_fixture(next).lock().unwrap().applications, 0);
    assert_eq!(mock.docker_fixture(HOST).lock().unwrap().applications, 1);
}

#[tokio::test(start_paused = true)]
async fn pages_reuse_unchanged_blocks_and_selection_never_changes_rows() {
    let (_app, mock, model) = setup().await;
    let data = mock.docker_fixture(HOST);
    {
        let mut data = data.lock().unwrap();
        let mut row = data.snapshot.containers.last().unwrap().clone();
        for n in 0..selection::BLOCK {
            row.id = format!("{n:064x}");
            data.snapshot.containers.push(row.clone());
        }
    }
    ready(&model).await;
    let before = model.state();
    let size = before.container_table.block_size;
    assert_eq!(before.container_table.blocks.len(), 2);
    let page = model.resource_rows(Tab::Containers, size, size);
    assert_eq!(page.version, before.rows_version);
    assert_eq!(page.rows.len(), 4);
    model.select_row(page.ids[3].clone());
    assert_eq!(model.state().row_selection.as_ref(), Some(&page.ids[3]));
    assert_eq!(model.state().rows_version, before.rows_version);
    data.lock().unwrap().snapshot.containers.last_mut().unwrap().cpu = Some("12%".into());
    model.refresh();
    until("new sample", || model.state().rows_version != page.version).await;
    let after = model.state();
    assert_eq!(after.container_table.blocks[0], before.container_table.blocks[0]);
    assert_ne!(after.container_table.blocks[1], before.container_table.blocks[1]);
    assert_eq!(after.selected_row.unwrap().cpu, "12%");
    assert!(model.resource_rows(Tab::Containers, u32::MAX, size).rows.is_empty());
}

#[tokio::test(start_paused = true)]
async fn language_change_republishes_localized_resource_blocks() {
    let (_app, _, model, _) = watching().await;
    model.set_tab(Tab::Images);
    until("images", || model.state().resource_table.count == 5).await;
    let before = model.state();
    let reason = model.rows().images[1].disabled_reason.clone().unwrap();
    {
        let mut state = model.inner.state.lock().unwrap();
        state.lang = "previous";
        state.rows.images[1].disabled_reason = Some("previous".into());
    }
    let after = model.state();
    assert_ne!(after.resource_table.blocks, before.resource_table.blocks);
    assert_eq!(after.container_table.blocks, before.container_table.blocks);
    assert_eq!(model.rows().images[1].disabled_reason.as_ref(), Some(&reason));
    assert_eq!(after.rows_version, model.state().rows_version);
}

#[tokio::test(start_paused = true)]
async fn image_reference_budget_counts_names_once_per_image() {
    for (length, allowed) in [(32, true), (6000, false)] {
        let (_app, mock, model) = setup().await;
        let data = mock.docker_fixture(HOST);
        let rows = {
            let mut d = data.lock().unwrap();
            let image = d.images[0].clone();
            let row = d.snapshot.containers[0].clone();
            d.images = (0..200)
                .map(|n| {
                    let mut copy = image.clone();
                    if n != 0 {
                        copy.tag = n.to_string();
                    }
                    copy
                })
                .collect();
            d.snapshot.containers = (0..200)
                .map(|n| {
                    let mut c = row.clone();
                    c.id = format!("{n:064x}");
                    c.name = format!("{n:0length$}");
                    c.image = format!("{}:{}", image.repository, image.tag);
                    c
                })
                .collect();
            d.snapshot.containers.clone()
        };
        let result = resources(data.as_ref(), Tab::Images, &rows).await;
        if allowed {
            let Resources::Images(images, users) = result.unwrap() else { panic!() };
            assert_eq!(images.len(), 200);
            assert_eq!(users.len(), 1);
            assert_eq!(users[&images[0].image.id].len(), 200);
        } else {
            assert!(matches!(result, Err(DockerError::InvalidOutput)));
        }
        drop(model);
    }
}

#[tokio::test(start_paused = true)]
async fn late_activity_only_publishes_on_the_original_host() {
    for back in [false, true] {
        let (app, _, rec) = recorded().await;
        let model = app.containers();
        ready(&model).await;
        let session = model.inner.state.lock().unwrap().session().unwrap();
        model.watch_target(SHOWCASE_HOSTS[1].to_string(), None, false);
        if back {
            ready(&model).await;
        }
        settle(&app).await;
        let before = rec.changed().len();
        let revision = model.state().revision;
        model.inner.execute(session, "late".into(), "containers-prune", Operation::Prune).await.unwrap();
        assert_eq!(model.state().activity.iter().any(|a| a.target == "late"), back);
        assert_eq!(model.state().revision > revision, back);
        assert_eq!(rec.changed()[before..].contains(&ModelId::Containers), back);
    }
}

#[tokio::test]
async fn same_id_log_restart_replaces_an_equal_length_tail() {
    let (_app, _, model) = setup().await;
    for text in ["new", ""] {
        let mut state = model.inner.state.lock().unwrap();
        state.close_logs();
        state.logs.id = "id".into();
        state.line(false, b"old");
        drop(state);
        let old = model.logs();
        let mut state = model.inner.state.lock().unwrap();
        state.close_logs();
        state.logs.id = "id".into();
        if !text.is_empty() {
            state.line(false, text.as_bytes());
        }
        drop(state);
        let delta = model.log_delta(old.stream, old.id, old.first, old.next);
        assert!(delta.reset);
        assert_eq!(delta.data.lines.first().map(|l| l.text.as_str()).unwrap_or_default(), text);
    }
}

#[tokio::test]
async fn one_changed_layer_skips_unchanged_progress_and_output() {
    let (_app, _, model) = setup().await;
    let mut state = model.inner.state.lock().unwrap();
    for n in 0..1024 {
        state.line(true, format!("{n:012x}: Downloading [=>]  1MB/12MB").as_bytes());
        state.line(true, b"output");
    }
    state.sample_pull(std::time::Instant::now());
    let version = state.view.pull_version;
    assert_eq!(state.pull.layers.len(), 1024);
    state.line(true, b"000000000000: Downloading [=>]  2MB/12MB");
    state.line(true, b"added");
    state.sample_pull(std::time::Instant::now());
    assert!(state.view.pull_version > version);
    drop(state);
    let header = model.versions();
    assert_eq!(header.pull_version, version + 1);
    let delta = model.pull_delta(version, 1024);
    assert_eq!(delta.indices, [0]);
    assert_eq!(delta.drop_front, 1);
    assert!(!delta.reset);
    let data = delta.data;
    assert_eq!(data.layers.len(), 1);
    assert_eq!(data.other, ["added"]);
}

#[test]
fn volume_and_network_creation_require_name_and_driver() {
    for (name, driver, want) in [("n", "", false), (" ", "local", false), ("n", "bridge", true)] {
        assert_eq!(resource_ready(name.into(), driver.into()), want);
    }
}

#[test]
fn unclassified_logs_use_normal_ink() {
    assert_eq!(log_tone(LogLevel::Other), LogTone::Normal);
    assert_eq!(log_tone(LogLevel::Debug), LogTone::Muted);
}

#[test]
fn blocked_compose_and_removal_keep_titles_and_explain_why() {
    let items = compose_menu(Some("blocked".into()));
    assert_eq!(items.len(), 6);
    assert!(items.iter().all(|i| i.disabled && i.hint.as_deref() == Some("blocked")));
    assert!(items[3].separator && items[4].separator && items[5].title.ends_with('…'));
    let delete = resource_delete(ContainerAction::RemoveImage, Some("used".into()));
    assert_eq!(delete.title, crate::i18n::t("ui-delete"));
    assert_eq!(delete.hint.as_deref(), Some("used"));
}
