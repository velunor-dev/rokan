use super::*;
use crate::backend::mock::{MockRun, PluginScene};
use crate::plugins::list::{PluginCommand, PluginRow, PluginStatus};
use crate::plugins::official::official;
use crate::plugins::task::{PluginRunView, PluginTone};
use crate::plugins::testing::{bundle, manifest};
use rokan_core::collect::plugins::{PluginCause, PluginChunk, PluginFailure, PluginSource, PluginState, PluginStep, PluginTask};
use serde_json::json;

pub(super) type World = (Arc<App>, Arc<MockBackend>, Arc<ManageModel>);

pub(super) async fn open(index: usize) -> World {
    let world = available(index).await;
    open_first(&world.2).await;
    world
}

pub(super) async fn open_first(m: &ManageModel) {
    m.refresh(false).wait().await;
    let first = m.plugins_state().rows[0].id.clone();
    m.select_plugin(Some(first)).wait().await;
    assert_eq!(m.state().section, ManageSection::Plugins);
}

pub(super) fn row(m: &ManageModel, id: &str) -> Option<PluginRow> {
    m.plugins_state().rows.into_iter().find(|row| row.id == id)
}

fn output(m: &ManageModel) -> String {
    String::from_utf8(m.text_block(OutputSource::Plugin, 0, 65536).bytes).unwrap()
}

pub(super) fn task(m: &ManageModel) -> PluginRunView {
    m.plugins_state().task.unwrap_or_else(|| panic!("{:?}", m.plugins_state()))
}

pub(super) fn activity(app: &App) -> Vec<ActivityKind> {
    app.activity().state().entries.into_iter().map(|e| e.kind).collect()
}

fn own(run: u64, id: &str, task: PluginTask) -> Own {
    let m = &official().iter().find(|b| b.package.manifest.id == id).unwrap().package.manifest;
    let title = m.name["en"].clone();
    Own {
        removal: None,
        run,
        id: id.into(),
        task,
        version: m.version.clone(),
        target: format!("{title} {}", m.version),
        title,
    }
}

pub(super) async fn start(mock: &MockBackend, m: &ManageModel, host: Uuid, id: &str, task: PluginTask) -> u64 {
    let run = mock.start_foreign_run(host, id, task.clone());
    m.follow_own(own(run, id, task)).await;
    run
}

pub(super) async fn connect(app: &App, m: &ManageModel, host: Uuid, line: u64) {
    app.monitor().sessions(line, [(host, Watched { token: line, line: Line(line) })].into());
    m.watch(host.to_string());
    later("connected", || m.state().status == ManageStatus::Available).await;
    m.refresh(false).wait().await;
}

fn step_of(m: &ManageModel) -> Option<String> {
    task(m).steps.into_iter().find(|s| s.mark == StepMark::Running).map(|s| s.title)
}

pub(super) const APT: Uuid = SHOWCASE_HOSTS[0];
pub(super) const DNF: Uuid = SHOWCASE_HOSTS[4];

#[tokio::test(start_paused = true)]
async fn section_is_linux_only() {
    let (app, mock, m) = setup(12, false).await;
    advance_monitor().await;
    app.monitor().install_agent(SHOWCASE_HOSTS[12].to_string()).await.unwrap();
    later("running", || m.state().status == ManageStatus::Available).await;
    m.select_section(ManageSection::Plugins);
    m.refresh(false).wait().await;
    let state = m.state();
    assert_eq!((state.system, state.plugins_nav.as_slice()), (ManageSystem::Mac, &[][..]));
    assert_eq!((state.section, m.plugins_state()), (ManageSection::Cron, PluginsPane::default()));
    m.refresh_plugins().wait().await;
    let asked = |call: &String| call.contains("plugin") && call != method::PLUGIN_FILES;
    assert!(!mock.calls().iter().any(asked));

    let (_app, _, m) = open(0).await;
    let pane = m.plugins_state();
    assert_eq!((pane.view, pane.task, pane.loading, pane.issue), (Some(PluginView::Page), None, false, None));
    assert!(pane.rows[0].headline.starts_with("prod-web-01 · "));
    assert!(!m.state().sections.contains(&ManageSection::Plugins));
}

#[tokio::test(start_paused = true)]
async fn the_sidebar_names_the_plugins_and_what_needs_attention() {
    for (index, scene, expected) in [
        (0, None, vec![("PostgreSQL", None, false)]),
        (0, Some(PluginScene::None), vec![]),
        (0, Some(PluginScene::Running), vec![("PostgreSQL", None, true)]),
        (
            0,
            Some(PluginScene::RunningScript),
            vec![("PostgreSQL", None, false), ("Node Exporter", None, true)],
        ),
        (0, Some(PluginScene::Damaged), vec![("PostgreSQL", Some("plugin-list-damaged"), false)]),
        (4, None, vec![("Redis", Some("plugin-list-update"), false)]),
        (6, None, vec![("Redis", Some("plugin-list-install-failed"), false)]),
    ] {
        let (_app, mock, m) = available(index).await;
        if let Some(scene) = scene {
            mock.set_plugin_scene(SHOWCASE_HOSTS[index], scene);
        }
        m.refresh(false).wait().await;
        let nav = m.state().plugins_nav;
        let shown: Vec<_> = nav.iter().map(|p| (p.name.as_str(), p.mark.clone(), p.busy)).collect();
        let expected: Vec<_> = expected.into_iter().map(|(name, mark, busy)| (name, mark.map(crate::i18n::t), busy)).collect();
        assert_eq!(shown, expected, "{scene:?}, read from another section");
        let alert = |p: &PluginNav| p.mark.is_some() && p.mark != Some(crate::i18n::t("plugin-list-update"));
        assert!(nav.iter().all(|p| p.alert == alert(p) && !p.selected), "{nav:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn the_page_of_a_plugin_needs_one() {
    let (app, mock, m) = open(0).await;
    let nav = |m: &ManageModel| m.state().plugins_nav.into_iter().filter(|p| p.selected).map(|p| p.id).collect::<Vec<_>>();
    assert_eq!(nav(&m), ["postgresql"]);
    m.select_section(ManageSection::Services);
    assert!(nav(&m).is_empty());
    m.select_plugin(Some("postgresql".into())).wait().await;
    m.select_plugin(None).wait().await;
    assert_eq!((m.state().section, nav(&m)), (ManageSection::default(), vec![]));

    let jump = app.open_host_plugin(APT.to_string(), "postgresql".into()).unwrap();
    assert_eq!((jump.connection, jump.section), (APT.to_string(), ManageSection::Plugins));
    later("opened", || nav(&m) == ["postgresql"]).await;
    mock.edit_plugins(APT, |list| list.clear());
    m.refresh_plugins().wait().await;
    let pane = m.plugins_state();
    assert_eq!((m.state().section, pane.selected, pane.view), (ManageSection::default(), None, None));

    app.open_host_plugin(APT.to_string(), "nothing".into()).unwrap();
    m.refresh(false).wait().await;
    assert_eq!(m.state().section, ManageSection::default(), "it is not on the host");
}

#[tokio::test(start_paused = true)]
async fn failed_read_keeps_the_list() {
    let (_app, mock, m) = available(0).await;
    open_first(&m).await;
    let before = m.plugins_state();
    mock.fail_next(method::MANAGE, crate::backend::BackendError::Unavailable);
    m.load_plugins(false).await;
    let after = m.plugins_state();
    assert_eq!(after.issue.unwrap().message, crate::i18n::t("manage-unavailable"));
    assert_eq!((after.rows, after.loading), (before.rows, false));
    m.refresh_plugins().wait().await;
    assert_eq!(m.plugins_state().issue, None);
}

#[tokio::test(start_paused = true)]
async fn an_agent_without_plugins_leaves_the_other_sections_alone() {
    let (_app, mock, m) = available(0).await;
    mock.forget_plugin_requests(APT);
    m.refresh(false).wait().await;
    assert_eq!(m.state().issue, None);
    m.refresh_plugins().wait().await;
    let pane = m.plugins_state();
    assert_eq!(pane.issue.unwrap().message, crate::i18n::t("manage-needs-update"));
    assert!(pane.rows.is_empty() && m.state().status == ManageStatus::Available);
    assert!(!m.streaming(Stream::Plugin) && !mock.calls().iter().any(|call| call.contains("plugin_view")));
}

#[tokio::test(start_paused = true)]
async fn reconnect_resumes_the_run() {
    let (app, mock, m) = open(0).await;
    mock.hold_plugin_run(APT, PluginStep::Install);
    let run = start(&mock, &m, APT, "redis", PluginTask::Install).await;
    let pane = m.plugins_state();
    assert_eq!((pane.selected.as_deref(), pane.view), (Some("redis"), Some(PluginView::Task)));
    later("install script", || step_of(&m).is_some_and(|step| step == task(&m).steps[2].title)).await;
    let shown = task(&m);
    assert_eq!((shown.run, shown.tone, shown.has_output), (Some(run), PluginTone::Running, true));

    app.monitor().sessions(2, Default::default());
    later("disconnected", || m.state().status == ManageStatus::Disconnected).await;
    connect(&app, &m, APT, 3).await;
    until("followed again", || output(&m).contains("Setting up redis-server")).await;
    let again = task(&m);
    assert!(again.stream != shown.stream && again.run == shown.run && step_of(&m).is_some());
    mock.release_plugin_run(APT);
    later("ended", || task(&m).tone == PluginTone::Done).await;
    let pane = m.plugins_state();
    assert_eq!((pane.view, pane.rows[1].status), (Some(PluginView::Page), PluginStatus::Installed));
    assert!(pane.task.unwrap().dismissable);
    for text in ["Setting up redis-server", "Configuration of redis is ready"] {
        assert_eq!(output(&m).matches(text).count(), 1);
    }
    assert_eq!(activity(&app), [ActivityKind::ManagementDone, ActivityKind::ManagementStarted]);
}

#[tokio::test(start_paused = true)]
async fn replayed_run_has_no_second_effect() {
    let (app, mock, m) = available(0).await;
    mock.set_plugin_scene(APT, PluginScene::Done);
    open_first(&m).await;
    until("replayed", || !m.streaming(Stream::Plugin)).await;
    let pane = m.plugins_state();
    assert_eq!((pane.view, pane.task), (Some(PluginView::Page), None), "another client's");
    assert!(activity(&app).is_empty());

    start(&mock, &m, APT, "redis", PluginTask::Install).await;
    later("ended", || task(&m).tone == PluginTone::Done).await;
    m.refresh_plugins().wait().await;
    until("replayed", || !m.streaming(Stream::Plugin)).await;
    assert_eq!(task(&m).tone, PluginTone::Done);
    m.dismiss_plugin_task(task(&m).run.unwrap());
    m.refresh_plugins().wait().await;
    until("replayed", || !m.streaming(Stream::Plugin)).await;
    assert_eq!(m.plugins_state().task, None);
    assert_eq!(activity(&app).len(), 2);
}

#[tokio::test(start_paused = true)]
async fn foreign_run_is_shown_and_cancellable() {
    let (app, mock, m) = open(0).await;
    mock.hold_plugin_run(APT, PluginStep::Install);
    let run = mock.start_foreign_run(APT, "redis", PluginTask::Install);
    assert_eq!(row(&m, "redis"), None, "nothing polls");
    m.refresh_plugins().wait().await;
    m.select_plugin(Some("redis".into()));
    later("install script", || step_of(&m).is_some_and(|step| step == task(&m).steps[2].title)).await;
    let row = m.plugins_state().rows.remove(1);
    assert!(row.busy && row.status_text.contains(&step_of(&m).unwrap()));
    let button = |m: &ManageModel| task(m).buttons.remove(0);
    assert_eq!((button(&m).command, button(&m).blocked), (PluginCommand::Cancel, None));

    mock.fail_next(method::MANAGE, crate::backend::BackendError::Unavailable);
    m.cancel_plugin_run(run).wait().await;
    assert_eq!(m.state().issue.unwrap().action, crate::i18n::t("plugin-task-cancel"));
    assert_eq!(button(&m).blocked, None, "a refused cancel can be tried again");
    m.cancel_plugin_run(run + 1).wait().await;
    let sent = || mock.calls().iter().filter(|call| call.contains("plugin_cancel")).count();
    assert_eq!(sent(), 1);
    m.cancel_plugin_run(run).wait().await;
    if let Some(button) = m.plugins_state().task.filter(|t| t.tone == PluginTone::Running).map(|t| t.buttons[0].clone()) {
        assert!(button.blocked.is_some());
        m.cancel_plugin_run(run).wait().await;
        assert_eq!(sent(), 2);
    }
    later("cancelled", || task(&m).tone == PluginTone::Failed).await;
    let commands: Vec<_> = task(&m).buttons.iter().map(|b| b.command).collect();
    assert_eq!(
        (m.plugins_state().view, commands),
        (Some(PluginView::Task), vec![PluginCommand::Retry, PluginCommand::Uninstall])
    );
    assert!(activity(&app).is_empty() && m.refusal(&ManageAction::Site).is_none());
}

#[tokio::test(start_paused = true)]
async fn agent_restart_ends_our_run_as_interrupted() {
    for other in [None, Some("postgresql")] {
        let (app, mock, m) = open(0).await;
        mock.hold_plugin_run(APT, PluginStep::Install);
        let run = start(&mock, &m, APT, "redis", PluginTask::Install).await;
        later("install script", || step_of(&m).is_some_and(|step| step == task(&m).steps[2].title)).await;
        mock.restart_agent(APT);
        if let Some(id) = other {
            mock.hold_plugin_run(APT, PluginStep::Uninstall);
            assert_eq!(mock.start_foreign_run(APT, id, PluginTask::Uninstall), run, "the number of our run");
        }
        later("interrupted", || task(&m).tone == PluginTone::Failed).await;
        let commands: Vec<_> = task(&m).buttons.iter().map(|b| b.command).collect();
        assert_eq!(commands, [PluginCommand::Retry, PluginCommand::Uninstall]);
        if other.is_some() {
            assert_eq!(activity(&app)[0], ActivityKind::ManagementInterrupted);
        } else {
            assert_eq!(activity(&app), [ActivityKind::ManagementFailed, ActivityKind::ManagementStarted]);
        }
        mock.release_plugin_run(APT);
        later("over", || m.refusal(&ManageAction::Site).is_none()).await;
        assert_eq!(activity(&app).len(), 2);
    }
}

#[tokio::test(start_paused = true)]
async fn a_stream_that_stays_lost_offers_a_refresh() {
    let (app, mock, m) = open(0).await;
    mock.hold_plugin_run(APT, PluginStep::Install);
    let views = || mock.calls().iter().filter(|call| call.contains("plugin_view")).count();
    let before = views();
    start(&mock, &m, APT, "redis", PluginTask::Install).await;
    for _ in 0..12 {
        mock.drop_plugin_views(APT);
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    assert_eq!(views() - before, 4, "once, and three times again");
    let lost = task(&m);
    assert_eq!((lost.tone, lost.buttons[0].command), (PluginTone::Failed, PluginCommand::Refresh));
    assert!(m.refusal(&ManageAction::Site).is_some(), "it may still run");
    assert_eq!(activity(&app), [ActivityKind::ManagementStarted]);
    m.refresh_plugins().wait().await;
    until("seen again", || task(&m).tone == PluginTone::Running).await;
    mock.release_plugin_run(APT);
    later("ended", || task(&m).tone == PluginTone::Done).await;
}

#[tokio::test(start_paused = true)]
async fn a_finished_uninstallation_closes_the_page() {
    let (app, mock, m) = open(0).await;
    mock.hold_plugin_run(APT, PluginStep::Remove);
    let run = start(&mock, &m, APT, "postgresql", PluginTask::Uninstall).await;
    later("removal", || step_of(&m).is_some_and(|step| step == task(&m).steps.last().unwrap().title)).await;
    let shown = task(&m);
    assert!(shown.steps[0].detail.as_deref() == Some("postgresql.service") && shown.buttons[0].blocked.is_some());
    m.cancel_plugin_run(run).wait().await;
    assert!(!mock.calls().iter().any(|call| call.contains("plugin_cancel")));
    mock.release_plugin_run(APT);
    later("ended", || activity(&app).len() == 2).await;
    assert_eq!(m.plugins_state(), PluginsPane::default());
    assert_eq!(m.state().section, ManageSection::default());
}

#[tokio::test(start_paused = true)]
async fn package_install_end_is_seen_while_a_plugin_runs() {
    for package_first in [true, false] {
        let (app, mock, m) = available(0).await;
        m.select_section(ManageSection::Sites);
        m.refresh(false).wait().await;
        let gate = hold(&mock, 2);
        m.request_package(Package::Nginx, PackageAction::Update).wait().await;
        gate.entered().await;
        mock.hold_plugin_run(APT, PluginStep::Install);
        start(&mock, &m, APT, "redis", PluginTask::Install).await;
        let package = || m.package_state().job.is_some_and(|j| j.done.is_some());
        let plugin = || m.inspect(|s| s.running_plugin().is_none()) == Some(true);
        if package_first {
            gate.release();
            later("package", package).await;
            assert!(!plugin());
            mock.release_plugin_run(APT);
            later("plugin", plugin).await;
        } else {
            mock.release_plugin_run(APT);
            later("plugin", plugin).await;
            assert!(!package());
            gate.release();
            later("package", package).await;
        }
        assert_eq!(activity(&app).iter().filter(|kind| **kind == ActivityKind::ManagementDone).count(), 2);
    }
}

#[tokio::test(start_paused = true)]
async fn a_plugin_task_names_itself_when_it_refuses() {
    let (app, mock, m) = available(0).await;
    m.refresh(false).wait().await;
    mock.hold_plugin_run(APT, PluginStep::Install);
    let stop = mock.start_foreign_run(APT, "redis", PluginTask::Install);
    assert_eq!(m.refusal(&ManageAction::Site), None);
    let refused = m.request::<()>(ManageRequest::CertDelete { id: "a".into() }).await;
    assert!(refused.is_err());
    until("looked for the reason", || {
        m.refusal(&ManageAction::Site).is_some_and(|text| text.contains("Redis"))
    })
    .await;
    assert_eq!(m.refusal(&ManageAction::Firewall), None);
    let error = app.monitor().uninstall_agent(APT.to_string(), false).await.unwrap_err();
    assert!(error.to_string().contains("Redis"), "{error}");
    assert!(!mock.calls().iter().any(|call| call.starts_with(method::AGENT_UNINSTALL)));
    let rows = m.plugins_state();
    let blocked = rows.rows[0].menu.iter().find(|b| b.command == PluginCommand::Uninstall).unwrap();
    assert!(blocked.blocked.as_ref().unwrap().contains("Redis"));
    until("followed", || m.streaming(Stream::Plugin)).await;
    mock.release_plugin_run(APT);
    later("free without the section", || m.refusal(&ManageAction::Site).is_none()).await;
    assert!(stop > 0 && activity(&app).iter().all(|kind| *kind != ActivityKind::ManagementDone));
}

#[tokio::test(start_paused = true)]
async fn switching_hosts_keeps_each_run() {
    let (app, mock, m) = open(0).await;
    let both = || {
        let one = |n: usize| {
            (
                SHOWCASE_HOSTS[n],
                Watched {
                    token: n as u64 + 1,
                    line: Line(n as u64 + 1),
                },
            )
        };
        [one(0), one(4)].into()
    };
    app.monitor().sessions(2, both());
    mock.hold_plugin_run(APT, PluginStep::Install);
    let run = start(&mock, &m, APT, "redis", PluginTask::Install).await;
    m.watch(DNF.to_string());
    later("second host", || m.state().status == ManageStatus::Available).await;
    m.refresh(false).wait().await;
    let pane = m.plugins_state();
    assert_eq!((pane.selected, pane.task), (None, None));
    assert_eq!(pane.rows[0].status, PluginStatus::UpdateAvailable);
    assert_eq!(m.refusal(&ManageAction::Site), None, "the other host's task");
    mock.release_plugin_run(APT);
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(activity(&app).len(), 1);
    m.watch(APT.to_string());
    later("first host", || m.state().status == ManageStatus::Available).await;
    m.refresh(false).wait().await;
    until("ended", || !m.streaming(Stream::Plugin)).await;
    m.select_plugin(Some("redis".into())).wait().await;
    let ended = task(&m);
    assert_eq!((ended.id.as_str(), ended.tone, ended.has_output), ("redis", PluginTone::Done, true));
    assert!(run > 0 && activity(&app).len() == 2);
}

#[tokio::test(start_paused = true)]
async fn a_plugin_without_a_page_says_why() {
    let (_app, mock, m) = available(0).await;
    mock.set_plugin_scene(APT, PluginScene::Damaged);
    open_first(&m).await;
    let Some(PluginView::Notice { title, raw, button, .. }) = m.plugins_state().view else {
        panic!()
    };
    assert!(title.contains("PostgreSQL") && raw.unwrap().contains("plugin.json is damaged"));
    assert_eq!(button.unwrap().command, PluginCommand::ForceRemove);

    mock.set_plugin_scene(APT, PluginScene::Many);
    mock.edit_plugins(APT, |list| {
        let current = list.iter_mut().find(|p| p.id == "redis").unwrap().current.as_mut().unwrap();
        current.manifest = current.manifest.replacen('{', r#"{"later":1,"#, 1);
    });
    m.refresh_plugins().wait().await;
    m.select_plugin(Some("redis".into()));
    let Some(PluginView::Notice { title, raw, button, .. }) = m.plugins_state().view else {
        panic!()
    };
    assert!(title.contains("Redis") && raw.is_none());
    assert_eq!(button.unwrap().command, PluginCommand::Uninstall);
    m.select_plugin(Some("nothing".into()));
    assert_eq!(m.plugins_state().selected.as_deref(), Some("redis"));
    mock.edit_plugins(APT, |list| list.retain(|p| p.id != "redis"));
    m.refresh_plugins().wait().await;
    assert_eq!((m.plugins_state().selected, m.plugins_state().view), (None, None));
}

#[tokio::test(start_paused = true)]
async fn a_failure_looks_the_same_after_a_restart() {
    let (_app, mock, m) = open(4).await;
    let failure = PluginFailure {
        step: PluginStep::Update,
        cause: PluginCause::Interrupted,
    };
    mock.script_plugin_run(
        DNF,
        MockRun {
            output: vec![(PluginStep::Update, "half\u{1b}[31m way\n".into())],
            failure: Some(failure),
        },
    );
    start(&mock, &m, DNF, "redis", PluginTask::Update).await;
    later("failed", || task(&m).tone == PluginTone::Failed).await;
    let mut live = task(&m);
    assert_eq!((m.plugins_state().view, output(&m).as_str()), (Some(PluginView::Page), "half[31m way\n"));
    mock.restart_agent(DNF);
    mock.edit_plugins(DNF, |list| list[0].output = Some("stored".into()));
    m.refresh_plugins().wait().await;
    until("asked", || !m.streaming(Stream::Plugin)).await;
    assert_ne!(live.stream, task(&m).stream);
    live.stream = task(&m).stream;
    assert_eq!((task(&m), output(&m).as_str()), (live, "stored"));
}

#[tokio::test(start_paused = true)]
async fn language_change_renders_again() {
    let (_app, _, m) = open(0).await;
    let before = m.state();
    assert_eq!(m.state().plugins_version, before.plugins_version);
    m.inner.state.lock().unwrap().page.locale = "old";
    assert!(m.state().plugins_version > before.plugins_version);
}

#[cfg(feature = "mock")]
#[tokio::test(start_paused = true)]
async fn the_done_scene_has_a_banner_and_output() {
    let (app, mock, m) = available(0).await;
    let _ = app.mock.set(mock);
    assert!(app.mock_plugins(APT.to_string(), PluginScene::Done));
    open_first(&m).await;
    until("replayed", || !m.streaming(Stream::Plugin)).await;
    let banner = task(&m);
    assert_eq!((m.plugins_state().view, banner.tone), (Some(PluginView::Page), PluginTone::Done));
    assert!(banner.dismissable && banner.has_output && output(&m).contains("Setting up postgresql"));
}

#[tokio::test(start_paused = true)]
async fn a_long_action_ends_over_the_page() {
    let backup = || PluginTask::Action { action: "backup".into() };
    for ends in ["well", "cancelled", "with the agent"] {
        let (app, mock, m) = available(0).await;
        let actions = json!({"actions": [{"id": "backup", "label": {"en": "Back up"}, "long": true}]});
        let b = bundle(manifest(actions), &[("server.js", b"")], PluginSource::File);
        mock.edit_plugins(APT, |list| {
            let mut p = list[0].clone();
            p.id = "demo".into();
            p.state = PluginState::UpdateFailed;
            p.failure = Some(PluginFailure {
                step: PluginStep::Update,
                cause: PluginCause::Interrupted,
            });
            p.output = Some("update".into());
            p.target = p.current.clone();
            let r = p.current.as_mut().unwrap();
            r.manifest = String::from_utf8(b.package.manifest_json.clone()).unwrap();
            r.source = PluginSource::File;
            list.push(p);
        });
        open_first(&m).await;
        mock.hold_plugin_run(APT, PluginStep::Action);
        let run = mock.start_foreign_run(APT, "demo", backup());
        let title = "Back up".to_owned();
        let own = Own {
            removal: None,
            run,
            id: "demo".into(),
            task: backup(),
            version: "1.0.0".into(),
            target: title.clone(),
            title,
        };
        m.follow_own(own).await;
        later("running", || task(&m).has_output).await;
        assert!(m.plugins_state().view == Some(PluginView::Page) && task(&m).title.contains("Back up"));
        match ends {
            "well" => assert!(mock.release_plugin_run(APT)),
            "cancelled" => m.cancel_plugin_run(run).wait().await,
            _ => {
                mock.restart_agent(APT);
                mock.hold_plugin_run(APT, PluginStep::StopServices);
                assert_eq!(mock.start_foreign_run(APT, "postgresql", PluginTask::Uninstall), run, "our number");
            }
        }
        if ends == "with the agent" {
            later("replaced", || activity(&app).len() == 2).await;
            assert_eq!(activity(&app)[0], ActivityKind::ManagementInterrupted);
            assert_eq!(output(&m), "update");
            continue;
        }
        let well = ends == "well";
        let tone = if well { PluginTone::Done } else { PluginTone::Failed };
        later(ends, || task(&m).tone == tone).await;
        assert!(task(&m).dismissable && task(&m).buttons.is_empty(), "{ends}");
        let kind = if well { ActivityKind::ManagementDone } else { ActivityKind::ManagementFailed };
        assert_eq!(activity(&app), [kind, ActivityKind::ManagementStarted], "{ends}");
        m.change(|s| {
            s.plugins.get_mut(&APT).unwrap().receive(PluginChunk::Idle, 0);
            true
        });
        assert!(!task(&m).has_output && output(&m).is_empty());
        assert_eq!(m.text_block(OutputSource::Plugin, 50, 64).version, m.state().plugin_output_version);
        m.dismiss_plugin_task(task(&m).run.unwrap());
        assert_eq!(output(&m), "update");
    }
}

#[tokio::test(start_paused = true)]
async fn an_uninstallation_names_the_services_in_use() {
    let (_app, mock, m) = available(4).await;
    mock.set_plugin_scene(DNF, PluginScene::UninstallFailed);
    mock.edit_plugins(DNF, |list| {
        let mut target = list[0].current.clone().unwrap();
        target.manifest = target.manifest.replace("valkey.service", "later.service");
        list[0].target = Some(target);
    });
    open_first(&m).await;
    assert_eq!(task(&m).steps[0].detail.as_deref(), Some("valkey.service"));
}
#[tokio::test(start_paused = true)]
async fn a_late_list_cannot_end_a_retry() {
    let (app, mock, m) = available(0).await;
    mock.set_plugin_scene(APT, PluginScene::InstallFailed);
    let gate = hold(&mock, 1);
    let old = tokio::spawn({
        let m = m.clone();
        async move { m.load_plugins(false).await }
    });
    gate.entered().await;
    mock.hold_plugin_run(APT, PluginStep::Install);
    start(&mock, &m, APT, "postgresql", PluginTask::Install).await;
    gate.release();
    old.await.unwrap();
    assert_eq!(activity(&app), [ActivityKind::ManagementStarted]);
    mock.release_plugin_run(APT);
    later("finished", || activity(&app).len() == 2).await;
    assert_eq!(activity(&app)[0], ActivityKind::ManagementDone);
}

#[tokio::test(start_paused = true)]
async fn a_list_alone_cannot_claim_a_success() {
    let (app, mock, m) = available(0).await;
    mock.set_plugin_scene(APT, PluginScene::Done);
    mock.fail_plugin_views(APT, true);
    m.follow_own(own(88, "postgresql", PluginTask::Install)).await;
    later("lost", || !m.streaming(Stream::Plugin)).await;
    assert_eq!(activity(&app), [ActivityKind::ManagementStarted]);
    mock.fail_plugin_views(APT, false);
    m.load_plugins(false).await;
    later("another run", || activity(&app).len() == 2).await;
    assert_eq!(activity(&app)[0], ActivityKind::ManagementInterrupted);
}

#[tokio::test(start_paused = true)]
async fn other_sections_refresh_a_listed_task_after_losing_the_stream() {
    for periodic in [true, false] {
        let (_app, mock, m) = available(0).await;
        mock.hold_plugin_run(APT, PluginStep::Install);
        mock.start_foreign_run(APT, "redis", PluginTask::Install);
        mock.fail_plugin_views(APT, true);
        m.refresh(false).wait().await;
        later("lost", || !m.streaming(Stream::Plugin)).await;
        m.select_plugin(Some("redis".into()));
        assert_eq!(task(&m).buttons.first().map(|b| b.command), Some(PluginCommand::Refresh));
        mock.fail_plugin_views(APT, false);
        m.select_section(ManageSection::Sites);
        m.refresh(periodic).wait().await;
        until("following", || m.inspect(|s| s.host_plugins().is_some_and(|h| h.run.is_some())) == Some(true)).await;
        mock.release_plugin_run(APT);
        later("free", || m.refusal(&ManageAction::Site).is_none()).await;
    }
}

#[tokio::test(start_paused = true)]
async fn done_survives_an_unreadable_list() {
    let (app, mock, m) = open(0).await;
    mock.hold_plugin_run(APT, PluginStep::Install);
    start(&mock, &m, APT, "redis", PluginTask::Install).await;
    later("installing", || task(&m).steps[2].mark == StepMark::Running).await;
    mock.fail_plugin_lists(APT, true);
    m.cancel_plugin_run(task(&m).run.unwrap()).wait().await;
    later("ended", || activity(&app).len() == 2).await;
    assert_eq!(task(&m).tone, PluginTone::Failed);
    assert!(m.plugins_state().issue.is_some() && m.plugins_state().rows.iter().all(|r| !r.busy));
    assert_eq!(task(&m).buttons[0].command, PluginCommand::Refresh);
    assert_eq!(m.refusal(&ManageAction::Site), None);
    mock.fail_plugin_lists(APT, false);
    m.refresh_plugins().wait().await;
    later("read", || !m.streaming(Stream::Plugin)).await;
    assert_eq!(task(&m).buttons[0].command, PluginCommand::Retry);
}

#[tokio::test(start_paused = true)]
async fn replaced_subscription_cannot_publish() {
    let (_app, mock, m) = open(0).await;
    mock.hold_plugin_run(APT, PluginStep::Install);
    let run = start(&mock, &m, APT, "redis", PluginTask::Install).await;
    later("installing", || task(&m).has_output).await;
    let access = m.access().unwrap();
    let inner = m.inner.clone();
    tokio::spawn(async move { inner.plugin_frame(access, PluginChunk::Idle, false).await })
        .await
        .unwrap();
    assert_eq!(task(&m).run, Some(run));
}

#[tokio::test(start_paused = true)]
async fn stored_output_stream_tracks_selection_and_replacement() {
    let (_app, mock, m) = open(0).await;
    mock.edit_plugins(APT, |list| {
        let mut second = list[0].clone();
        second.id = "redis".into();
        list.push(second);
        for p in list {
            p.state = PluginState::UpdateFailed;
            p.failure = Some(PluginFailure {
                step: PluginStep::Update,
                cause: PluginCause::Interrupted,
            });
            p.output = Some(p.id.clone());
        }
    });
    m.refresh_plugins().wait().await;
    m.select_plugin(Some("postgresql".into()));
    let first = task(&m).stream;
    m.select_plugin(Some("redis".into()));
    let second = task(&m).stream;
    assert_ne!(first, second);
    for (text, append) in [("redis more", true), ("replacement", false)] {
        mock.edit_plugins(APT, |list| list[1].output = Some(text.into()));
        m.refresh_plugins().wait().await;
        assert_eq!(output(&m), text);
        assert_eq!(task(&m).stream == second, append);
    }
    let shown = task(&m).stream;
    mock.edit_plugins(APT, |list| list[1].output = None);
    m.refresh_plugins().wait().await;
    assert_ne!(task(&m).stream, shown, "a list too long for one reply leaves the output out");
}

#[tokio::test(start_paused = true)]
async fn work_version_tracks_plugin_ownership_not_steps() {
    let (_app, mock, m) = open(0).await;
    let before = m.state().work_version;
    mock.hold_plugin_run(APT, PluginStep::Install);
    start(&mock, &m, APT, "redis", PluginTask::Install).await;
    let busy = m.state().work_version;
    assert!(busy > before);
    later("installing", || task(&m).has_output).await;
    assert_eq!(m.state().work_version, busy);
    mock.release_plugin_run(APT);
    later("done", || task(&m).tone == PluginTone::Done).await;
    assert!(m.state().work_version > busy);
}

#[tokio::test(start_paused = true)]
async fn busy_certificate_upload_discovers_plugin_work() {
    let (_app, mock, m) = available(0).await;
    m.refresh(false).wait().await;
    mock.hold_plugin_run(APT, PluginStep::Install);
    mock.start_foreign_run(APT, "redis", PluginTask::Install);
    assert!(m.cert_upload(None, "chain".into(), "key".into(), false).await.is_err());
    until("busy", || m.refusal(&ManageAction::Site).is_some()).await;
}

#[tokio::test(start_paused = true)]
async fn agent_uninstall_names_plugins() {
    let (app, mock, _m) = open(0).await;
    let read = async || app.monitor().uninstall_confirmation(APT.to_string()).await.unwrap().message;
    assert!(read().await.contains("PostgreSQL"));
    mock.set_plugin_scene(APT, PluginScene::None);
    let none = read().await;
    assert!(!none.contains("PostgreSQL"));
    mock.fail_plugin_lists(APT, true);
    assert!(read().await.len() > none.len());
}

fn started(run: u64) -> PluginChunk {
    PluginChunk::Started {
        run,
        id: "redis".into(),
        version: "1.0.0".into(),
        task: PluginTask::Install,
        retry: false,
    }
}

#[test]
fn done_is_final_across_partial_replay() {
    let mut h = HostPlugins::default();
    h.receive(started(7), 1);
    h.receive(
        PluginChunk::Done {
            run: 7,
            id: "redis".into(),
            task: PluginTask::Install,
            state: Some(PluginState::Installed),
            failure: None,
        },
        2,
    );
    h.receive(started(7), 3);
    assert!(h.running().is_none());
}

#[tokio::test(start_paused = true)]
async fn replacement_beats_unsettled_idle() {
    let (_app, mock, _m) = open(4).await;
    let mut h = HostPlugins::default();
    let mut o = own(7, "redis", PluginTask::Install);
    o.version = mock.plugins(DNF)[0].current.as_ref().unwrap().version.clone();
    h.own = Some(o);
    h.receive(PluginChunk::Idle, 1);
    h.receive(started(8), 2);
    h.listed(mock.plugins(DNF), 3);
    assert_eq!(h.settle().unwrap().1, None);
}

#[tokio::test(start_paused = true)]
async fn transient_unavailability_releases_work() {
    let (_app, _mock, m) = open(0).await;
    m.write(
        ManageAction::Site,
        String::new(),
        |_| Some(()),
        |model| async move {
            model.inner.state.lock().unwrap().status = ManageStatus::NeedsUpdate;
        },
    )
    .wait()
    .await;
    assert!(m.inner.state.lock().unwrap().work.is_empty());
}

#[tokio::test(start_paused = true)]
async fn successful_done_waits_for_a_valid_list() {
    let (app, mock, m) = open(0).await;
    mock.hold_plugin_run(APT, PluginStep::Install);
    start(&mock, &m, APT, "redis", PluginTask::Install).await;
    later("installing", || task(&m).has_output).await;
    mock.fail_plugin_lists(APT, true);
    mock.release_plugin_run(APT);
    later("done", || activity(&app).len() == 2).await;
    mock.fail_plugin_lists(APT, false);
    m.refresh_plugins().wait().await;
    later("read", || !m.streaming(Stream::Plugin)).await;
    assert!(task(&m).has_output && task(&m).dismissable);
    assert_eq!(activity(&app).len(), 2);
}

#[tokio::test(start_paused = true)]
async fn unavailable_subscription_releases_the_slot() {
    let (_app, mock, m) = open(0).await;
    later("idle", || !m.streaming(Stream::Plugin)).await;
    let gate = hold(&mock, 1);
    m.follow(Stream::Plugin, ManageRequest::PluginView).unwrap();
    gate.entered().await;
    m.inner.state.lock().unwrap().status = ManageStatus::NeedsUpdate;
    gate.release();
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert!(m.inner.state.lock().unwrap().streams[Stream::Plugin as usize].job.is_none());
}
