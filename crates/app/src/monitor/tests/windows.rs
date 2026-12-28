//! Agents on Windows hosts: their sentences, the one install that adding a computer asks for, and what an uninstall
//! does with the OpenSSH server.

use super::*;
use crate::activity::ActivityKind;
use crate::forwards::ForwardState;
use rokan_core::connections::ConnectionOptions;
use rokan_core::ssh::{OpensshRemoval, OpensshSource};

fn text(key: &'static str) -> String {
    Text::new(key).render("en")
}

fn about(key: &'static str, name: &str) -> String {
    Text::new(key).arg("host", Arg::Str(name.into())).render("en")
}

fn standard(installed: Installed) -> MockAgent {
    agent(Ok(Some(AgentInfo {
        root: RootAccess::None,
        ..AgentInfo::linux(installed)
    })))
}

fn windows_host(env: &Env, id: Uuid, agent: MockAgent) {
    env.mock.set_monitor(id, MockMonitor::Unsupported);
    env.mock.set_agent(id, agent);
    env.mock.set_windows(id, true);
}

async fn asked(env: &Env, name: &str, agent: MockAgent) -> Uuid {
    let draft = ConnectionDraft {
        options: ConnectionOptions {
            install_agent: true,
            ..Default::default()
        },
        ..crate::testing::draft(name, name, vec![AuthRef::Agent], Vec::new())
    };
    let id = env
        .mock
        .save_connection(None, draft, None, SecretChange::Keep, SecretChange::Keep)
        .await
        .unwrap()
        .id;
    env.app.hosts().reload().await.unwrap();
    windows_host(env, id, agent);
    id
}

#[tokio::test(start_paused = true)]
async fn windows_agent_states() {
    use MonitorAction::*;
    use MonitorAgentState as S;
    let env = env().await;
    let standard_user = || Some(Text::new("win-agent-admin-note").arg("user", Arg::Str("root".into())).render("en"));
    let root = || Some(text("win-agent-root-note"));
    let failing = |failure, installed| MockAgent {
        install: Err(AgentFault::Failed(failure)),
        ..agent(probed(installed))
    };
    let cases = [
        (
            agent(probed(Installed::Absent)),
            false,
            S::Absent,
            "win-agent-absent",
            root(),
            "",
            vec![Install],
        ),
        (
            standard(Installed::Absent),
            false,
            S::Unsupported,
            "win-agent-admin",
            standard_user(),
            "",
            vec![],
        ),
        (
            standard(Installed::Denied),
            false,
            S::Unsupported,
            "win-agent-admin",
            standard_user(),
            "",
            vec![],
        ),
        (
            agent(Err(AgentFault::Failed(AgentFailure::UnsupportedSystem))),
            false,
            S::Unsupported,
            "win-agent-old",
            Some(text("win-agent-old-note")),
            "",
            vec![],
        ),
        (
            agent(Err(AgentFault::Failed(AgentFailure::UnsupportedShell))),
            false,
            S::Unsupported,
            "win-agent-old",
            Some(text("win-agent-old-note")),
            "",
            vec![],
        ),
        (
            failing(AgentFailure::Root, Installed::Absent),
            true,
            S::Unsupported,
            "win-agent-admin",
            standard_user(),
            "",
            vec![],
        ),
        (
            failing(AgentFailure::Blocked, Installed::Absent),
            true,
            S::Blocked,
            "win-agent-absent",
            None,
            "win-agent-blocked",
            vec![Retry],
        ),
        (
            failing(AgentFailure::Start, Installed::Stopped),
            true,
            S::Stopped,
            "win-agent-stopped",
            None,
            "monitor-agent-fail-start",
            vec![Reinstall],
        ),
        (
            failing(AgentFailure::Start, Installed::Absent),
            true,
            S::Absent,
            "win-agent-absent",
            root(),
            "win-agent-undone",
            vec![Install],
        ),
        (
            failing(AgentFailure::Upload, Installed::Absent),
            true,
            S::Absent,
            "win-agent-absent",
            root(),
            "monitor-agent-failed-upload",
            vec![Install],
        ),
    ];
    let mut hosts = Vec::new();
    for n in 0..cases.len() {
        hosts.push(named(&env, &format!("pc{n}")).await);
    }
    for (&id, (agent, ..)) in hosts.iter().zip(&cases) {
        windows_host(&env, id, agent.clone());
    }
    env.started(&hosts.iter().map(|&id| (id, 1)).collect::<Vec<_>>()).await;
    env.ticks(2).await;
    for (&id, (_, install, state, title, detail, note, actions)) in hosts.iter().zip(cases) {
        if install {
            env.monitor.install_agent(id.to_string()).await.unwrap();
            drain().await;
        }
        let shown = env.monitor.agent(id.to_string()).unwrap();
        let note = if note.is_empty() { String::new() } else { text(note) };
        assert_eq!(
            (shown.state, &shown.text, &shown.detail, &shown.note),
            (state, &text(title), &detail, &note),
            "{title}"
        );
        assert_eq!(shown.failed, !note.is_empty(), "{title}");
        assert_eq!(agent_actions(shown.state, shown.failed), actions, "{title}");
    }

    let gate = env.mock.gate(method::AGENT_INSTALL, env.calls(method::AGENT_INSTALL) as u32 + 1);
    env.monitor.install_agent(hosts[0].to_string()).await.unwrap();
    gate.entered().await;
    let shown = env.monitor.agent(hosts[0].to_string()).unwrap();
    assert_eq!(
        (shown.state, shown.text, shown.detail),
        (S::Installing, text("monitor-agent-installing"), root())
    );
    gate.release();
    env.ticks(3).await;
    let shown = env.monitor.agent(hosts[0].to_string()).unwrap();
    assert_eq!((shown.state, shown.detail), (S::Running, None));
}

#[tokio::test(start_paused = true)]
async fn other_systems_keep_their_sentences() {
    let env = env().await;
    env.mock.set_agent(A, standard(Installed::Absent));
    env.mock.set_agent(
        B,
        MockAgent {
            install: Err(AgentFault::Failed(AgentFailure::Blocked)),
            ..agent(probed(Installed::Absent))
        },
    );
    env.mock.set_agent(C, detected(MAC, Installed::Absent));
    env.started(&[(A, 1), (B, 1), (C, 1)]).await;
    env.ticks(2).await;
    env.monitor.install_agent(B.to_string()).await.unwrap();
    drain().await;
    let absent = |note| super::shown(MonitorAgentState::Absent, "monitor-agent-absent", note);
    assert_eq!(env.monitor.agent(A.to_string()), absent(None));
    assert_eq!(env.monitor.agent(C.to_string()), absent(None));
    assert_eq!(env.monitor.agent(B.to_string()), absent(Some("monitor-agent-failed-execute")));
}

#[tokio::test(start_paused = true)]
async fn the_status_names_the_agent_of_the_system() {
    let env = env().await;
    let windows = [
        (agent(probed(Installed::Absent)), "win-agent-absent"),
        (standard(Installed::Absent), "win-agent-admin"),
        (agent(probed(Installed::Stopped)), "win-agent-stopped"),
        (agent(probed(Installed::AppOutdated)), "monitor-agent-app-outdated"),
        (agent(Err(AgentFault::Failed(AgentFailure::UnsupportedSystem))), "win-agent-old"),
        (agent(Err(AgentFault::Failed(AgentFailure::UnsupportedShell))), "win-agent-old"),
    ];
    let mut hosts = Vec::new();
    for (n, (agent, key)) in windows.into_iter().enumerate() {
        let id = named(&env, &format!("pc{n}")).await;
        env.mock.set_agent(id, agent);
        env.mock.set_windows(id, true);
        hosts.push((id, key));
    }
    for (name, installed) in [("mac0", Installed::Absent), ("mac1", Installed::Stopped)] {
        let id = named(&env, name).await;
        env.mock.set_agent(id, detected(MAC, installed));
        hosts.push((id, "monitor-status-needs-agent"));
    }
    for &(id, _) in &hosts {
        env.mock.set_monitor(id, MockMonitor::Unsupported);
    }
    env.started(&hosts.iter().map(|&(id, _)| (id, 1)).collect::<Vec<_>>()).await;
    env.ticks(3).await;
    for (id, key) in hosts {
        let host = env.host(id);
        assert_eq!(host.usage.status, MonitorStatus::NeedsAgent, "{key}");
        assert_eq!((host.usage.note, host.text.status), (text(key), text(key)));
        assert_eq!(host.usage.failure, "", "the agent has said why");
        if env.monitor.windows(id) {
            let processes = env.app.processes();
            processes.claim("monitor".into(), Some(id.to_string()));
            env.ticks(2).await;
            let listed = processes.state();
            assert_eq!((listed.status, listed.note), (crate::processes::ProcessesStatus::NeedsAgent, text(key)));
        }
    }
}

#[tokio::test(start_paused = true)]
async fn windows_has_no_load() {
    let env = env().await;
    let (windows, linux) = (named(&env, "pc").await, named(&env, "web").await);
    env.mock.set_agent(windows, agent(probed(Installed::Running)));
    env.mock.set_windows(windows, true);
    env.started(&[(windows, 1), (linux, 1)]).await;
    env.ticks(4).await;
    for (id, none) in [(windows, true), (linux, false)] {
        let host = env.host(id);
        assert!(!host.usage.cpu_text.is_empty());
        assert_eq!([host.usage.load_text.is_empty(), host.text.load.is_empty(), host.load.is_empty()], [none; 3]);
        assert_eq!(env.live(id).last().unwrap().load.is_none(), none);
    }
}

#[tokio::test(start_paused = true)]
async fn the_agent_installs_once_after_connecting() {
    let env = env().await;
    let id = asked(&env, "pc", agent(probed(Installed::Absent))).await;
    env.started(&[(id, 1)]).await;
    env.ticks(3).await;
    assert_eq!(env.calls_for(method::AGENT_INSTALL, id), 1);
    assert_eq!(env.monitor.agent(id.to_string()).unwrap().state, MonitorAgentState::Running);
    assert_eq!(env.app.hosts().profile(id, |p| p.options.install_agent), Some(false));
    env.mock.set_agent(id, agent(probed(Installed::Absent)));
    env.mock.set_windows(id, true);
    env.push_on(&[(id, 2, 2)]);
    env.ticks(3).await;
    assert_eq!(env.monitor.agent(id.to_string()).unwrap().state, MonitorAgentState::Absent);
    assert_eq!(env.calls_for(method::AGENT_INSTALL, id), 1);
}

#[tokio::test(start_paused = true)]
async fn the_agent_installs_without_monitoring_and_without_a_page() {
    let env = env().await;
    env.monitor.set_enabled(false).await.unwrap();
    let id = asked(&env, "pc", agent(probed(Installed::Absent))).await;
    env.push(&[(id, 1)]);
    until("the agent was installed", || env.calls_for(method::AGENT_INSTALL, id) == 1).await;
    drain().await;
    assert_eq!(env.app.hosts().profile(id, |p| p.options.install_agent), Some(false));
    env.push_on(&[(id, 2, 2)]);
    drain().await;
    assert_eq!(env.calls_for(method::AGENT_INSTALL, id), 1);
}

#[tokio::test(start_paused = true)]
async fn a_line_that_came_during_an_old_probe_gets_its_install() {
    let env = env().await;
    env.monitor.set_enabled(false).await.unwrap();
    let id = asked(&env, "pc", agent(probed(Installed::Absent))).await;
    let probe = env.mock.gate(method::AGENT_PROBE, 1);
    env.push(&[(id, 1)]);
    probe.entered().await;
    env.push_on(&[(id, 2, 2)]);
    probe.release();
    drain().await;
    assert_eq!(env.calls_for(method::AGENT_INSTALL, id), 1);
    assert_eq!(env.app.hosts().profile(id, |p| p.options.install_agent), Some(false));
}

#[tokio::test(start_paused = true)]
async fn a_retry_looks_for_the_agent_again() {
    use crate::manage::ManageStatus;
    for monitored in [true, false] {
        let env = env().await;
        env.monitor.set_enabled(monitored).await.unwrap();
        let id = named(&env, "pc").await;
        windows_host(&env, id, agent(Err(AgentFault::Other)));
        env.push(&[(id, 1)]);
        let manage = env.app.manage();
        manage.watch(id.to_string());
        env.ticks(4).await;
        assert_eq!(manage.state().status, ManageStatus::ProbeFailed, "{monitored}");
        env.mock.set_agent(id, agent(probed(Installed::Absent)));
        env.mock.set_windows(id, true);
        let (probes, version) = (env.calls(method::AGENT_PROBE), env.monitor.summary().agent_version);
        env.monitor.retry_for(MonitorSlot::Dock, "agent".into(), id.to_string());
        assert!(env.monitor.summary().agent_version > version, "{monitored}");
        env.ticks(2).await;
        assert_eq!(env.calls(method::AGENT_PROBE), probes + 1, "{monitored}");
        assert_eq!(manage.state().status, ManageStatus::NotInstalled, "{monitored}");
    }
}

#[tokio::test(start_paused = true)]
async fn an_answer_ends_the_error_of_an_earlier_probe() {
    use crate::manage::ManageStatus;
    let old = || agent(Err(AgentFault::Failed(AgentFailure::UnsupportedSystem)));
    for monitored in [true, false] {
        for (answer, status) in [
            (agent(probed(Installed::Running)), ManageStatus::Available),
            (agent(probed(Installed::Absent)), ManageStatus::NotInstalled),
            (old(), ManageStatus::Unsupported),
        ] {
            let env = env().await;
            env.monitor.set_enabled(monitored).await.unwrap();
            let id = named(&env, "pc").await;
            windows_host(&env, id, agent(Err(AgentFault::Other)));
            env.push(&[(id, 1)]);
            env.monitor.probe_management(id);
            env.ticks(3).await;
            assert!(env.monitor.agent_details(id).2.is_some(), "{monitored} {status:?}");
            env.mock.set_agent(id, answer);
            env.mock.set_windows(id, true);
            assert!(env.monitor.look_again(id, Line(1)));
            drain().await;
            assert_eq!(env.monitor.management(id).unwrap().1, Some(status), "{monitored}");
            assert_eq!(env.monitor.agent_details(id).2, None, "{monitored} {status:?}");
            assert!(!env.monitor.agent(id.to_string()).unwrap().failed, "{monitored} {status:?}");
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_repeated_probe_shows_only_when_it_is_asked_for() {
    use crate::manage::ManageStatus::{Available, Checking, ProbeFailed};
    let env = env().await;
    let id = named(&env, "pc").await;
    windows_host(&env, id, agent(Err(AgentFault::Other)));
    env.started(&[(id, 1)]).await;
    env.ticks(3).await;
    let seen = || (env.monitor.management(id).unwrap().1, env.monitor.agent_details(id).2);
    let before = seen();
    assert_eq!(before.0, Some(ProbeFailed));
    assert!(before.1.is_some());
    env.mock.set_agent(id, agent(probed(Installed::Running)));
    env.mock.set_windows(id, true);
    let gate = env.mock.gate(method::AGENT_PROBE, 2);
    env.ticks(32).await;
    gate.entered().await;
    assert_eq!(seen(), before);
    assert!(env.monitor.look_again(id, Line(1)));
    assert_eq!(seen(), (Some(Checking), None));
    gate.release();
    drain().await;
    assert_eq!((env.calls(method::AGENT_PROBE), seen()), (2, (Some(Available), None)));
}

#[tokio::test(start_paused = true)]
async fn a_failed_install_outlives_a_probe() {
    for monitored in [true, false] {
        let env = env().await;
        env.monitor.set_enabled(monitored).await.unwrap();
        let id = named(&env, "pc").await;
        let failing = |probe| MockAgent {
            install: Err(AgentFault::Failed(AgentFailure::Upload)),
            ..agent(probe)
        };
        windows_host(&env, id, failing(probed(Installed::Absent)));
        env.push(&[(id, 1)]);
        env.monitor.probe_management(id);
        env.ticks(3).await;
        env.monitor.install_agent(id.to_string()).await.unwrap();
        drain().await;
        for probe in [Err(AgentFault::Other), probed(Installed::Absent)] {
            env.mock.set_agent(id, failing(probe));
            env.mock.set_windows(id, true);
            assert!(env.monitor.look_again(id, Line(1)));
            drain().await;
        }
        assert_eq!(
            env.monitor.agent(id.to_string()).unwrap().note,
            text("monitor-agent-failed-upload"),
            "{monitored}"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn a_new_line_tells_that_the_removal_is_old() {
    let env = env().await;
    env.monitor.set_enabled(false).await.unwrap();
    env.mock.set_agent(A, agent(probed(Installed::Running)));
    env.mock.set_windows(A, true);
    env.push(&[(A, 1)]);
    env.monitor.probe_management(A);
    drain().await;
    env.monitor.uninstall_confirmation(A.to_string()).await.unwrap();
    env.monitor.uninstall_agent(A.to_string(), true).await.unwrap();
    drain().await;
    env.push(&[]);
    assert_eq!(
        env.monitor.agent(A.to_string()).unwrap().note,
        about("win-openssh-removed", &env.app.hosts().name(A))
    );
    let (version, notices) = (env.monitor.summary().agent_version, env.notices());
    env.push_on(&[(A, 2, 2)]);
    assert_eq!(env.monitor.agent(A.to_string()), None);
    assert!(env.monitor.summary().agent_version > version);
    assert_eq!(env.notices(), notices + 1);
}

#[tokio::test(start_paused = true)]
async fn a_busy_host_keeps_the_install_for_later() {
    let env = env().await;
    let id = asked(&env, "pc", agent(probed(Installed::Absent))).await;
    let wants = env.mock.gate(method::WANTS_AGENT_INSTALL, 1);
    env.push(&[(id, 1)]);
    env.ticks(3).await;
    wants.entered().await;
    let probe = env.mock.gate(method::AGENT_PROBE, env.calls(method::AGENT_PROBE) as u32 + 1);
    assert!(env.monitor.look_again(id, Line(1)));
    probe.entered().await;
    wants.release();
    drain().await;
    assert_eq!(env.calls(method::AGENT_INSTALL), 0);
    assert_eq!(env.app.hosts().profile(id, |p| p.options.install_agent), Some(true));
    probe.release();
    env.ticks(3).await;
    assert_eq!(env.calls_for(method::AGENT_INSTALL, id), 1);
    assert_eq!(env.app.hosts().profile(id, |p| p.options.install_agent), Some(false));
}

#[tokio::test(start_paused = true)]
async fn no_install_on_a_computer_that_the_connection_no_longer_names() {
    let env = env().await;
    let id = asked(&env, "old", agent(probed(Installed::Absent))).await;
    env.mock.set_line(Line(1), id);
    let saved = env.app.hosts().profile(id, |p| (crate::editor::draft_of(p), p.edit_version));
    let (mut draft, version) = saved.unwrap();
    draft.host = "new".into();
    env.mock
        .save_connection(Some(id), draft, Some(version), SecretChange::Keep, SecretChange::Keep)
        .await
        .unwrap();
    env.app.hosts().reload().await.unwrap();
    env.started(&[(id, 1)]).await;
    env.ticks(3).await;
    assert_eq!(env.calls(method::AGENT_INSTALL), 0);
    assert_eq!(env.app.hosts().profile(id, |p| p.options.install_agent), Some(true));
    env.push_on(&[(id, 2, 2)]);
    env.ticks(3).await;
    assert_eq!(env.calls_for(method::AGENT_INSTALL, id), 1);
}

#[tokio::test(start_paused = true)]
async fn an_uninstall_needs_the_line_it_was_confirmed_for() {
    let env = env().await;
    env.mock.set_agent(A, agent(probed(Installed::Running)));
    env.mock.set_windows(A, true);
    env.mock.set_openssh(A, OpensshSource::Rokan);
    let refused = async |openssh| {
        let refusal = env.monitor.uninstall_agent(A.to_string(), openssh).await.unwrap_err();
        assert_eq!(refusal.to_string(), text("monitor-agent-changed"));
    };
    env.started(&[(A, 1)]).await;
    env.ticks(3).await;
    refused(true).await;
    assert!(env.monitor.uninstall_confirmation(A.to_string()).await.is_some());
    env.push_on(&[(A, 1, 2)]);
    for ticks in [0, 8] {
        env.ticks(ticks).await;
        refused(false).await;
        refused(true).await;
    }
    assert_eq!((env.calls(method::AGENT_UNINSTALL), env.calls(method::REMOVE_OPENSSH)), (0, 0));
    assert!(env.monitor.uninstall_confirmation(A.to_string()).await.is_some());
    env.monitor.uninstall_agent(A.to_string(), true).await.unwrap();
    drain().await;
    assert_eq!((env.calls(method::AGENT_UNINSTALL), env.calls(method::REMOVE_OPENSSH)), (1, 1));
}

#[tokio::test(start_paused = true)]
async fn no_install_without_the_choice() {
    let env = env().await;
    let id = named(&env, "pc").await;
    windows_host(&env, id, agent(probed(Installed::Absent)));
    env.started(&[(id, 1)]).await;
    env.ticks(3).await;
    assert_eq!((env.calls(method::WANTS_AGENT_INSTALL), env.calls(method::TAKE_AGENT_INSTALL)), (0, 0));
    assert_eq!(env.calls(method::AGENT_INSTALL), 0);
}

#[tokio::test(start_paused = true)]
async fn no_install_for_a_standard_user() {
    let env = env().await;
    let old = agent(Err(AgentFault::Failed(AgentFailure::UnsupportedSystem)));
    for (n, agent) in [standard(Installed::Absent), old, agent(probed(Installed::Stopped))].into_iter().enumerate() {
        let id = asked(&env, &format!("pc{n}"), agent).await;
        env.push(&[(id, 1)]);
        env.ticks(3).await;
        assert_eq!(env.calls(method::AGENT_INSTALL), 0, "{n}");
        assert_eq!(env.app.hosts().profile(id, |p| p.options.install_agent), Some(false), "{n}");
    }
}

#[tokio::test(start_paused = true)]
async fn the_management_page_gives_the_same_reasons() {
    use crate::manage::ManageStatus;
    let env = env().await;
    let old = agent(Err(AgentFault::Failed(AgentFailure::UnsupportedSystem)));
    let user = Text::new("win-agent-admin-note").arg("user", Arg::Str("root".into())).render("en");
    let manage = env.app.manage();
    for (n, (agent, status, locked, title, detail, action)) in [
        (
            standard(Installed::Absent),
            ManageStatus::Unsupported,
            true,
            "win-agent-admin",
            user.clone(),
            "manage-terminal",
        ),
        (
            standard(Installed::Stopped),
            ManageStatus::Unsupported,
            true,
            "win-agent-admin",
            user,
            "manage-terminal",
        ),
        (
            old,
            ManageStatus::Unsupported,
            true,
            "win-agent-old",
            text("win-agent-old-note"),
            "manage-terminal",
        ),
        (
            agent(probed(Installed::Stopped)),
            ManageStatus::NeedsUpdate,
            false,
            "monitor-agent-stopped",
            String::new(),
            "monitor-agent-reinstall",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let id = named(&env, &format!("pc{n}")).await;
        windows_host(&env, id, agent);
        env.push(&[(id, 1)]);
        env.ticks(3).await;
        manage.watch(id.to_string());
        drain().await;
        let state = manage.state();
        let empty = state.empty.unwrap();
        assert_eq!((state.status, empty.locked), (status, locked), "{n}");
        assert_eq!((empty.title, empty.detail, empty.action), (text(title), detail, text(action)), "{n}");
    }
}

#[tokio::test(start_paused = true)]
async fn openssh_is_offered_only_when_rokan_installed_it() {
    let env = env().await;
    for (id, source) in [(A, None), (B, Some(OpensshSource::Existing)), (C, Some(OpensshSource::Rokan))] {
        env.mock.set_agent(id, agent(probed(Installed::Running)));
        env.mock.set_windows(id, true);
        if let Some(source) = source {
            env.mock.set_openssh(id, source);
        }
    }
    env.started(&[(A, 1), (B, 1), (C, 1)]).await;
    env.ticks(3).await;
    for (id, offered) in [(A, false), (B, false), (C, true)] {
        let ask = env.monitor.uninstall_confirmation(id.to_string()).await.unwrap();
        assert_eq!(ask.message, text("win-agent-uninstall-body"));
        let option = offered.then(|| OpensshOption {
            label: text("win-openssh-remove"),
            note: text("win-openssh-remove-note"),
        });
        assert_eq!(ask.openssh, option);
    }
    env.monitor.uninstall_agent(C.to_string(), false).await.unwrap();
    drain().await;
    assert_eq!((env.calls(method::AGENT_UNINSTALL), env.calls(method::REMOVE_OPENSSH)), (1, 0));
}

#[tokio::test(start_paused = true)]
async fn a_failed_uninstall_leaves_openssh() {
    let env = env().await;
    env.mock.set_agent(
        A,
        MockAgent {
            uninstall: Err(AgentFault::Failed(AgentFailure::Stop)),
            ..agent(probed(Installed::Running))
        },
    );
    env.mock.set_windows(A, true);
    env.started(&[(A, 1)]).await;
    env.ticks(3).await;
    env.monitor.uninstall_confirmation(A.to_string()).await.unwrap();
    env.monitor.uninstall_agent(A.to_string(), true).await.unwrap();
    drain().await;
    assert_eq!((env.calls(method::AGENT_UNINSTALL), env.calls(method::REMOVE_OPENSSH)), (1, 0));
    assert_eq!(env.monitor.agent(A.to_string()).unwrap().note, text("monitor-agent-failed-stop"));
}

#[tokio::test(start_paused = true)]
async fn removal_results_are_announced() {
    let env = env().await;
    for (removal, key, kind) in [
        (OpensshRemoval::Removed, "win-openssh-removed", ActivityKind::ManagementDone),
        (OpensshRemoval::Failed, "win-openssh-failed", ActivityKind::ManagementFailed),
        (OpensshRemoval::Unconfirmed, "win-openssh-unconfirmed", ActivityKind::ManagementInterrupted),
    ] {
        let id = named(&env, key).await;
        env.mock.set_agent(id, agent(probed(Installed::Running)));
        env.mock.set_windows(id, true);
        env.mock.set_openssh_removal(id, removal);
        env.app.pins().pin(id.to_string()).await.unwrap();
        env.push(&[(id, 1)]);
        env.ticks(3).await;
        let forwards = env.app.forwards();
        let forward = forwards.save(None, crate::forwards::tests::input(&id.to_string(), 8080)).await.unwrap();
        forwards.start(forward.clone()).await.unwrap();
        env.monitor.uninstall_confirmation(id.to_string()).await.unwrap();
        let gate = env.mock.gate(method::REMOVE_OPENSSH, env.calls(method::REMOVE_OPENSSH) as u32 + 1);
        env.monitor.uninstall_agent(id.to_string(), true).await.unwrap();
        gate.entered().await;
        let shown = env.monitor.agent(id.to_string()).unwrap();
        assert_eq!((shown.state, shown.text), (MonitorAgentState::Removing, text("win-openssh-removing")));
        if removal != OpensshRemoval::Failed {
            env.push(&[]);
            assert_eq!(env.monitor.agent(id.to_string()).unwrap().state, MonitorAgentState::Removing);
        }
        gate.release();
        env.ticks(2).await;
        let shown = env.monitor.agent(id.to_string()).unwrap();
        assert_eq!((shown.note, shown.failed), (about(key, key), removal != OpensshRemoval::Removed));
        let latest = env.app.activity().state().latest.unwrap();
        assert_eq!((latest.kind, latest.text), (kind, about(key, key)));
        assert_eq!(env.app.pins().state().rows.is_empty(), removal != OpensshRemoval::Failed);
        let row = forwards.rows_for(id.to_string()).pop().unwrap();
        assert_eq!(row.state == ForwardState::Running, removal == OpensshRemoval::Failed);
        if removal == OpensshRemoval::Failed {
            assert!(env.monitor.look_again(id, env.monitor.management(id).unwrap().0));
            drain().await;
            assert_eq!(env.monitor.agent(id.to_string()).unwrap().note, about(key, key), "a probe keeps it");
        }
        forwards.delete(forward).await.unwrap();
        let _ = env.app.background().removed(&[id]).await;
        env.push_on(&[(id, 9, 9)]);
        assert_eq!(env.monitor.agent(id.to_string()), None, "a new line knows nothing of it");
        env.push(&[]);
    }
}
