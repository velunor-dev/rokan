use super::plugin_dialog_tests::{confirm, ready, sent};
use super::plugin_tests::{APT, DNF, World, activity, open, task};
use super::*;
use crate::backend::mock::{MockRun, PluginScene};
use crate::plugins::form::{PluginForm, PluginInput};
use crate::plugins::page::{PluginBlock, PluginLoad, PluginRowBlock};
use crate::plugins::testing::{bundle, manifest};
use rokan_core::collect::plugins::{PluginCause, PluginFailure, PluginFault, PluginRows, PluginSource, PluginState, PluginStep, PluginTask};
use serde_json::{Value, json};

async fn selected(index: usize) -> World {
    let world = open(index).await;
    world.2.select_plugin(Some(if index == 0 { "postgresql" } else { "redis" }.into())).wait().await;
    world
}
fn rows(m: &ManageModel) -> PluginRowBlock {
    m.plugin_rows("roles".into(), 0, 100)
}
fn load(m: &ManageModel, id: &str) -> PluginLoad {
    m.plugin_page()
        .unwrap()
        .blocks
        .into_iter()
        .find_map(|b| match b {
            PluginBlock::Table { query, load, .. } | PluginBlock::Status { query, load, .. } if query == id => Some(load),
            _ => None,
        })
        .unwrap()
}
fn data(rows: Value) -> PluginRows {
    PluginRows {
        rows: serde_json::from_value(rows).unwrap(),
        truncated: false,
        invalid: vec![],
    }
}
fn form(m: &ManageModel) -> PluginForm {
    match m.plugin_dialog() {
        Some(PluginDialog::Action { form }) => form,
        d => panic!("{d:?}"),
    }
}
fn role(name: &str) -> Vec<PluginInput> {
    [("name", name), ("password", "private-test-pass")]
        .into_iter()
        .map(|(id, value)| PluginInput {
            id: id.into(),
            text: value.to_string().into(),
            on: false,
        })
        .collect()
}
async fn create(m: &ManageModel) -> u64 {
    m.request_plugin_action("create_role".into(), None).wait().await;
    form(m).ticket
}

#[tokio::test(start_paused = true)]
async fn page_queries_run_one_at_a_time() {
    let (_app, mock, m) = selected(0).await;
    let q = sent(&mock, "plugin_query");
    assert_eq!(q.len(), 4);
    assert!(q.last().unwrap().ends_with("databases"));
    let gate = hold(&mock, 1);
    let work = m.refresh_plugin_page();
    gate.entered().await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(sent(&mock, "plugin_query").len(), 5);
    m.select_plugin(None);
    gate.release();
    work.wait().await;
    assert_eq!(sent(&mock, "plugin_query").len(), 5);
    assert!(m.plugin_page().is_none());
}

#[tokio::test(start_paused = true)]
async fn action_goes_before_waiting_queries() {
    let (_app, mock, m) = selected(0).await;
    let ticket = create(&m).await;
    let gate = hold(&mock, 1);
    let read = m.refresh_plugin_page();
    gate.entered().await;
    let write = m.submit_plugin_form(ticket, role("orders"));
    tokio::task::yield_now().await;
    assert!(form(&m).busy && sent(&mock, "plugin_action").is_empty());
    gate.release();
    write.wait().await;
    read.wait().await;
    let calls: Vec<_> = mock
        .calls()
        .into_iter()
        .filter(|s| s.contains("plugin_query") || s.contains("plugin_action"))
        .collect();
    assert!(calls[5].contains("plugin_action"), "{calls:?}");
    assert_eq!(rows(&m).rows.len(), 5);
}

#[tokio::test(start_paused = true)]
async fn no_queries_during_a_run() {
    let (_app, mock, m) = open(0).await;
    mock.hold_plugin_run(APT, PluginStep::Install);
    let ticket = ready(&m).await;
    m.answer_plugin_install(ticket, true, vec![]).wait().await;
    m.refresh_plugin_page().wait().await;
    assert!(sent(&mock, "plugin_query").is_empty());
    later("install step", || task(&m).steps[2].mark == StepMark::Running).await;
    assert!(mock.release_plugin_run(APT));
    later("queries after Done", || sent(&mock, "plugin_query").len() == 3).await;
}

#[tokio::test(start_paused = true)]
async fn busy_is_retried_then_shown() {
    let (_app, mock, m) = open(0).await;
    mock.plugin_rows(APT, "postgresql", "roles", Err(wire::ManageError::Busy));
    let start = tokio::time::Instant::now();
    m.select_plugin(Some("postgresql".into())).wait().await;
    assert_eq!(sent(&mock, "plugin_query").iter().filter(|c| c.ends_with(" roles")).count(), 4);
    assert!(start.elapsed() >= Duration::from_secs(3));
    assert!(load(&m, "roles").failure.is_some());
}

#[tokio::test(start_paused = true)]
async fn a_refused_query_names_the_plugin() {
    let (_app, mock, m) = open(0).await;
    let fault = PluginFault::State {
        state: Some(PluginState::UninstallFailed),
    };
    mock.plugin_rows(APT, "postgresql", "roles", Err(wire::ManageError::Plugin { fault }));
    m.select_plugin(Some("postgresql".into())).wait().await;
    let message = load(&m, "roles").failure.unwrap().message;
    assert!(message.contains("PostgreSQL"), "{message}");
}

#[tokio::test(start_paused = true)]
async fn cached_rows_show_first_and_survive_a_failure() {
    let (_app, mock, m) = selected(0).await;
    let first = rows(&m);
    assert_eq!(first.rows.len(), 4);
    m.select_plugin(None);
    mock.plugin_rows(APT, "postgresql", "roles", Err(wire::ManageError::NotFound));
    let work = m.select_plugin(Some("postgresql".into()));
    assert!(load(&m, "roles").loading);
    assert_eq!(rows(&m), first);
    work.wait().await;
    assert!(load(&m, "roles").failure.is_some());
    assert_eq!(rows(&m), first);
    mock.edit_plugins(APT, |list| list[0].current.as_mut().unwrap().sha256 = "b".repeat(64));
    m.refresh_plugins().wait().await;
    assert!(rows(&m).rows.is_empty());
}

#[tokio::test(start_paused = true)]
async fn lock_drops_the_cache() {
    let (app, _mock, m) = selected(0).await;
    assert_eq!(rows(&m).rows.len(), 4);
    app.set_password(None, crate::backend::mock::TEST_PASSWORD.into()).await.unwrap();
    app.lock().await;
    assert!(rows(&m).rows.is_empty());
    app.unlock(crate::backend::mock::TEST_PASSWORD.into()).await;
    assert!(m.inner.state.lock().unwrap().plugins.get(&APT).is_none_or(|h| h.selected.is_none()));
}

#[tokio::test(start_paused = true)]
async fn unchanged_rows_keep_their_version() {
    let (_app, mock, m) = selected(0).await;
    let v = rows(&m).version;
    assert!(v > 0 && m.plugin_page().unwrap().read_at.is_some());
    m.refresh_plugin_page().wait().await;
    assert_eq!(rows(&m).version, v);
    mock.plugin_rows(APT, "postgresql", "roles", Ok(data(json!([]))));
    m.refresh_plugin_page().wait().await;
    assert!(rows(&m).version > v);
}

#[tokio::test(start_paused = true)]
async fn status_form_opens_only_on_fresh_values() {
    let (_app, mock, m) = selected(4).await;
    assert!(load(&m, "settings").loaded);
    for port in [json!(6380), Value::Null] {
        m.select_plugin(None);
        mock.plugin_rows(DNF, "redis", "settings", Ok(data(json!([{"port":port,"password_required":true}]))));
        let r = m.select_plugin(Some("redis".into()));
        m.request_plugin_action("access".into(), None).wait().await;
        r.wait().await;
        let f = form(&m);
        assert!(f.danger && f.message.is_some());
        assert_eq!(f.fields[1].text, if port.is_null() { "" } else { "6380" });
        m.close_plugin_form(f.ticket);
    }
    mock.plugin_rows(DNF, "redis", "settings", Err(wire::ManageError::NotFound));
    m.refresh_plugin_page().wait().await;
    m.request_plugin_action("access".into(), None).wait().await;
    assert!(m.plugin_dialog().is_none());
}

#[tokio::test(start_paused = true)]
async fn failed_action_keeps_the_form() {
    let (_app, mock, m) = selected(0).await;
    let ticket = create(&m).await;
    assert!(!m.check_plugin_form(ticket, vec![]).is_empty());
    m.submit_plugin_form(ticket, role("billing")).wait().await;
    let f = form(&m);
    let issue = f.issue.unwrap();
    assert_eq!(issue.message, crate::i18n::t("plugin-view-refused"));
    assert!(issue.detail.unwrap().contains("billing") && !f.busy);
    assert_eq!(ticket, f.ticket);
    assert_eq!(sent(&mock, "plugin_action").len(), 1);
}

#[tokio::test(start_paused = true)]
async fn unknown_result_is_not_repeated() {
    let (_app, mock, m) = selected(0).await;
    let ticket = create(&m).await;
    mock.lose_plugin_reply(APT);
    for _ in 0..2 {
        m.submit_plugin_form(ticket, role("orders")).wait().await;
    }
    assert_eq!(sent(&mock, "plugin_action").len(), 1);
    assert!(m.plugins_state().notice.is_some() && m.plugin_dialog().is_none());
    assert_eq!(rows(&m).rows.len(), 5);
}

#[tokio::test(start_paused = true)]
async fn vanished_row_closes_the_form() {
    let (_app, mock, m) = selected(0).await;
    m.request_plugin_action("drop_role".into(), Some("fake".into())).wait().await;
    assert_eq!(m.plugin_dialog(), None);
    m.request_plugin_action("drop_role".into(), Some("app".into())).wait().await;
    let ticket = form(&m).ticket;
    mock.plugin_rows(APT, "postgresql", "roles", Ok(data(json!([]))));
    m.refresh_plugin_page().wait().await;
    assert!(m.plugin_dialog().is_none() && m.plugins_state().notice.is_some());
    m.submit_plugin_form(ticket, vec![]).wait().await;
    assert!(sent(&mock, "plugin_action").is_empty());
}

#[tokio::test(start_paused = true)]
async fn passwords_leave_no_trace() {
    let (app, mock, m) = selected(0).await;
    let ticket = create(&m).await;
    let secret = "private-test-pass";
    mock.expect_secret("plugin_action.password", secret);
    let gate = hold(&mock, 1);
    let work = m.submit_plugin_form(ticket, role("orders"));
    gate.entered().await;
    assert!(!format!("{:?}", form(&m)).contains(secret));
    gate.release();
    work.wait().await;
    assert_eq!(mock.secret_matched("plugin_action.password"), Some(true));
    assert_eq!(sent(&mock, "plugin_action").len(), 1);
    assert_eq!(activity(&app), [ActivityKind::ManagementDone]);
    let entry = &app.activity().state().entries[0];
    assert!(entry.text.contains("PostgreSQL"));
    assert!(m.plugin_dialog().is_none());
    assert!(
        !format!(
            "{:?}{:?}{:?}{:?}{:?}{:?}{:?}",
            entry,
            mock.calls(),
            m.state(),
            m.plugin_page(),
            m.plugins_state(),
            rows(&m),
            String::from_utf8(m.text_block(OutputSource::Plugin, 0, 4096).bytes).unwrap()
        )
        .contains(secret)
    );
}

#[tokio::test(start_paused = true)]
async fn ports_open_only_for_our_finished_run() {
    for case in ["own", "lost", "foreign", "failed", "unchecked"] {
        let (_app, mock, m) = open(0).await;
        if case == "foreign" {
            mock.start_foreign_run(APT, "redis", PluginTask::Install);
            m.refresh_plugins().wait().await;
        } else {
            let ticket = ready(&m).await;
            assert!(confirm(&m).ports[0].offered);
            if case == "lost" {
                mock.lose_plugin_reply(APT);
            }
            if case == "failed" {
                mock.script_plugin_run(
                    APT,
                    MockRun {
                        failure: Some(PluginFailure {
                            step: PluginStep::Install,
                            cause: PluginCause::Interrupted,
                        }),
                        ..Default::default()
                    },
                );
            }
            let ports = if case == "unchecked" { vec![9] } else { vec![0, 0, 9] };
            m.answer_plugin_install(ticket, true, ports).wait().await;
        }
        tokio::time::sleep(Duration::from_secs(20)).await;
        m.refresh_plugins().wait().await;
        tokio::time::sleep(Duration::from_secs(10)).await;
        let expected = if case == "own" { vec!["apply", "confirm"] } else { vec![] };
        assert_eq!(firewall_calls(&mock), expected, "{case}");
    }
}

#[tokio::test(start_paused = true)]
async fn chosen_port_that_moved_is_not_opened() {
    let (_app, mock, m) = open(0).await;
    let ticket = ready(&m).await;
    mock.plugin_rows(APT, "redis", "settings", Ok(data(json!([{"port":6380}]))));
    m.answer_plugin_install(ticket, true, vec![0]).wait().await;
    later("moved", || m.plugins_state().notice.is_some()).await;
    assert!(m.plugins_state().notice.unwrap().contains("6380"));
    assert!(firewall_calls(&mock).is_empty());
    m.open_plugin_port(0).wait().await;
    let q = m.guard_state().question.unwrap();
    assert!(matches!(q.change,FirewallChange::Add{rule,..} if rule==tcp_rule(6380)));
    m.answer_firewall(q.ticket, true, false).wait().await;
    assert_eq!(firewall_calls(&mock), ["apply", "confirm"]);
}

#[tokio::test(start_paused = true)]
async fn revert_stops_the_remaining_ports() {
    let (_app, mock, m) = open(0).await;
    let dir = tempfile::tempdir().unwrap();
    let ports = [7001, 7002].map(|port| json!({"label":{"en":"Demo"},"port":port,"protocol":"tcp"}));
    let b = bundle(manifest(json!({"ports":ports})), &[], PluginSource::File);
    let path = dir.path().join("demo.tar.gz");
    std::fs::write(&path, &b.bytes).unwrap();
    m.open_plugin_file(path.to_string_lossy().into_owned()).wait().await;
    mock.set_reachable(APT, vec![false, false]);
    m.answer_plugin_install(confirm(&m).ticket, true, vec![0, 1]).wait().await;
    later("stopped", || m.plugins_state().notice.is_some()).await;
    assert!(m.plugins_state().notice.unwrap().contains("7002"));
    assert_eq!(firewall_calls(&mock), ["apply", "revert"]);
    assert_eq!(task(&m).id, "demo");
    let run = task(&m).run.unwrap();
    m.dismiss_plugin_task(run + 1);
    assert_eq!(task(&m).run, Some(run));
    m.dismiss_plugin_task(run);
    assert!(m.plugins_state().task.is_none());
    assert!(m.plugins_state().notice.unwrap().contains("7002"));
    m.dismiss_plugin_notice();
    assert!(m.plugins_state().notice.is_none());
}

#[tokio::test(start_paused = true)]
async fn log_and_service_jumps_carry_the_unit() {
    let (_app, mock, m) = selected(0).await;
    let unit = "postgresql.service".to_owned();
    m.plugin_service(unit, ServiceAction::Restart).wait().await;
    let q = m.service_state().pending.unwrap();
    assert_eq!(q.service.unit, "postgresql.service");
    m.answer_service(q.ticket, true).wait().await;
    assert_eq!(sent(&mock, "plugin_query").len(), 8);
    m.show_plugin_log(0).wait().await;
    assert_eq!(m.log_state().path.as_deref(), Some("postgresql/postgresql-15-main.log"));
    m.refresh(false).wait().await;
    assert!(m.log_state().loaded_bytes > 0);
    let (_app, mock, m) = open(4).await;
    mock.set_plugin_scene(DNF, PluginScene::Many);
    m.refresh_plugins().wait().await;
    m.select_plugin(Some("postgresql".into())).wait().await;
    m.show_plugin_log(0).wait().await;
    assert_eq!(m.log_state().filter.unit.as_deref(), Some("postgresql.service"));
}

#[tokio::test(start_paused = true)]
async fn plugin_firewall_scene_matches_the_two_services() {
    let (_app, mock, m) = open(0).await;
    mock.set_plugin_scene(APT, PluginScene::Many);
    m.refresh_plugins().wait().await;
    for (id, state) in [("postgresql", "10.0.0.0/8"), ("redis", "Not open")] {
        m.select_plugin(Some(id.into())).wait().await;
        let port = m
            .plugin_page()
            .unwrap()
            .blocks
            .into_iter()
            .find_map(|b| match b {
                PluginBlock::Ports { rows, .. } => rows.into_iter().next(),
                _ => None,
            })
            .unwrap();
        assert!(port.state.contains(state), "{port:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn changed_release_or_missing_current_cannot_open_ports() {
    for case in ["version", "sha", "unread", "restart_after_done"] {
        let (app, mock, m) = open(0).await;
        mock.hold_plugin_run(APT, PluginStep::Install);
        let ticket = ready(&m).await;
        m.answer_plugin_install(ticket, true, vec![0]).wait().await;
        later("held", || task(&m).steps[2].mark == StepMark::Running).await;
        mock.fail_plugin_lists(APT, true);
        assert!(mock.release_plugin_run(APT));
        later("ended", || activity(&app).len() == 2).await;
        if case == "restart_after_done" {
            mock.restart_agent(APT);
        }
        if case == "unread" {
            mock.plugin_rows(APT, "redis", "settings", Err(wire::ManageError::NotFound));
        }
        mock.edit_plugins(APT, |list| {
            let r = list.iter_mut().find(|p| p.id == "redis").unwrap().current.as_mut().unwrap();
            match case {
                "version" => r.version = "2.0.0".into(),
                "sha" => r.sha256 = "a".repeat(64),
                _ => {}
            }
        });
        mock.fail_plugin_lists(APT, false);
        m.refresh_plugins().wait().await;
        tokio::time::sleep(Duration::from_secs(5)).await;
        if case == "restart_after_done" {
            assert_eq!(firewall_calls(&mock), ["apply", "confirm"], "matching Done was already received");
        } else {
            assert!(firewall_calls(&mock).is_empty(), "{case}");
        }
    }
}

#[tokio::test(start_paused = true)]
async fn periodic_guard_refresh_only_reads_firewall() {
    let (_app, mock, m) = selected(4).await;
    m.open_plugin_port(0).wait().await;
    let q = m.guard_state().question.unwrap();
    let gate = hold(&mock, 1);
    let w = m.answer_firewall(q.ticket, true, false);
    gate.entered().await;
    assert!(m.plugins_state().port_note.is_some());
    let n = mock.calls().len();
    m.refresh(true).wait().await;
    let calls = mock.calls();
    let sent: Vec<_> = calls[n..].iter().filter(|c| c.starts_with(method::MANAGE)).collect();
    assert_eq!(sent.len(), 1);
    assert!(sent[0].contains("firewall_state"));
    gate.release();
    w.wait().await;
    assert!(m.plugins_state().port_note.is_none());
}

#[tokio::test(start_paused = true)]
async fn idle_after_an_unseen_success_grants_no_ports() {
    let (app, mock, m) = open(0).await;
    mock.hold_plugin_run(APT, PluginStep::Install);
    let ticket = ready(&m).await;
    m.answer_plugin_install(ticket, true, vec![0]).wait().await;
    later("install", || task(&m).steps[2].mark == StepMark::Running).await;
    mock.fail_plugin_views(APT, true);
    mock.drop_plugin_views(APT);
    assert!(mock.release_plugin_run(APT));
    tokio::time::sleep(Duration::from_secs(20)).await;
    m.refresh_plugins().wait().await;
    mock.restart_agent(APT);
    mock.fail_plugin_views(APT, false);
    m.refresh_plugins().wait().await;
    later("settled", || activity(&app).len() == 2).await;
    assert_eq!(activity(&app)[0], ActivityKind::ManagementDone);
    assert!(firewall_calls(&mock).is_empty());
}

#[tokio::test(start_paused = true)]
async fn action_timeout_consumes_the_ticket() {
    let (_app, mock, m) = selected(0).await;
    let t = create(&m).await;
    mock.refuse_plugin_request(
        APT,
        wire::ManageError::Plugin {
            fault: rokan_core::collect::plugins::PluginFault::Script {
                kind: rokan_core::collect::plugins::ScriptErrorKind::Timeout,
                message: String::new(),
            },
        },
    );
    m.submit_plugin_form(t, role("orders")).wait().await;
    m.submit_plugin_form(t, role("orders")).wait().await;
    assert_eq!(sent(&mock, "plugin_action").len(), 1);
    assert!(m.plugin_dialog().is_none());
}

#[tokio::test(start_paused = true)]
async fn opening_a_port_advances_only_after_confirmation_and_cancel_clears_busy() {
    let (_app, _mock, m) = selected(4).await;
    m.open_plugin_port(0).wait().await;
    let q = m.guard_state().question.unwrap();
    m.answer_firewall(q.ticket, false, false).wait().await;
    assert!(
        !m.plugin_page()
            .unwrap()
            .blocks
            .iter()
            .any(|b| matches!(b,PluginBlock::Ports{rows,..} if rows.iter().any(|p|p.busy)))
    );
}

#[tokio::test(start_paused = true)]
async fn automatic_ports_continue_only_on_success() {
    for fail in ["none", "error", "question"] {
        let (_app, mock, m) = open(0).await;
        let dir = tempfile::tempdir().unwrap();
        let ports = [7001, 7002].map(|port| json!({"label":{"en":"Demo"},"port":port,"protocol":"udp"}));
        let b = bundle(manifest(json!({"ports":ports})), &[], PluginSource::File);
        let path = dir.path().join("demo.tar.gz");
        std::fs::write(&path, &b.bytes).unwrap();
        m.open_plugin_file(path.to_string_lossy().into_owned()).wait().await;
        match fail {
            "error" => mock.fail_firewall(APT, wire::ManageError::Failed { message: "error".into() }),
            "question" => mock.fail_firewall(APT, wire::ManageError::SshLockout),
            _ => {}
        }
        m.answer_plugin_install(confirm(&m).ticket, true, vec![1, 0]).wait().await;
        tokio::time::sleep(Duration::from_secs(30)).await;
        if fail == "none" {
            assert_eq!(firewall_calls(&mock), ["apply", "confirm", "apply", "confirm"]);
            assert!(m.plugins_state().notice.is_none());
        } else {
            if fail == "question" {
                assert_eq!(firewall_calls(&mock), ["apply"])
            } else {
                assert_eq!(firewall_calls(&mock), ["apply", "confirm"])
            }
            assert!(m.plugins_state().notice.unwrap().contains("7002"));
            assert_eq!(m.guard_state().question.is_some(), fail == "question");
        }
    }
}

#[tokio::test(start_paused = true)]
async fn returning_to_the_section_reloads_settings_before_save() {
    let (_app, mock, m) = selected(4).await;
    m.select_section(ManageSection::Services);
    mock.plugin_rows(
        DNF,
        "redis",
        "settings",
        Ok(data(json!([{"bind":"127.0.0.1","port":6400,"password_required":true}]))),
    );
    m.select_section(ManageSection::Plugins);
    m.request_plugin_action("access".into(), None).wait().await;
    let f = form(&m);
    assert_eq!(f.fields[1].text, "6400");
    let values = f
        .fields
        .into_iter()
        .map(|field| PluginInput {
            id: field.id,
            text: field.text.into(),
            on: field.on,
        })
        .collect();
    m.submit_plugin_form(f.ticket, values).wait().await;
    assert_eq!(sent(&mock, "plugin_action").len(), 1);
    assert!(m.plugin_dialog().is_none());
}

#[tokio::test(start_paused = true)]
async fn short_and_long_buttons_run_and_follow_only_once() {
    let (app, mock, m) = open(0).await;
    let actions = json!({"actions":[{"id":"ping","label":{"en":"Ping"}},{"id":"backup","label":{"en":"Backup"},"long":true}]});
    let b = bundle(manifest(actions), &[("server.js", b"")], PluginSource::File);
    mock.edit_plugins(APT, |list| {
        let mut p = list[0].clone();
        p.id = "demo".into();
        let r = p.current.as_mut().unwrap();
        r.version = b.package.manifest.version.clone();
        r.manifest = String::from_utf8(b.package.manifest_json.clone()).unwrap();
        r.source = PluginSource::File;
        list.push(p);
    });
    m.refresh_plugins().wait().await;
    m.select_plugin(Some("demo".into())).wait().await;
    m.request_plugin_action("ping".into(), None).wait().await;
    assert!(m.plugins_state().notice.is_some());
    m.request_plugin_action("backup".into(), None).wait().await;
    later("action end", || activity(&app).len() == 3).await;
    assert_eq!(
        activity(&app),
        [ActivityKind::ManagementDone, ActivityKind::ManagementStarted, ActivityKind::ManagementDone]
    );
    assert_eq!(sent(&mock, "plugin_action").len(), 2);
    assert!(m.plugin_dialog().is_none());
}

#[tokio::test(start_paused = true)]
async fn starting_a_stopped_service_refreshes_the_queries() {
    let (_app, mock, m) = available(0).await;
    mock.set_plugin_scene(APT, PluginScene::Stopped);
    m.select_section(ManageSection::Plugins);
    m.refresh(false).wait().await;
    m.select_plugin(Some("postgresql".into())).wait().await;
    assert!(load(&m, "roles").failure.is_some());
    m.plugin_service("postgresql.service".into(), ServiceAction::Start).wait().await;
    assert!(load(&m, "roles").loaded);
}

#[tokio::test(start_paused = true)]
async fn a_waiting_row_action_does_not_outlive_the_row() {
    let (_app, mock, m) = selected(0).await;
    m.request_plugin_action("drop_role".into(), Some("app".into())).wait().await;
    let ticket = form(&m).ticket;
    mock.plugin_rows(APT, "postgresql", "roles", Ok(data(json!([]))));
    let gate = hold(&mock, 1);
    let r = m.refresh_plugin_page();
    gate.entered().await;
    let w = m.submit_plugin_form(ticket, vec![]);
    gate.release();
    w.wait().await;
    r.wait().await;
    assert_eq!(m.inspect(|s| s.page.plugin_read), Some(true));
    assert!(!load(&m, "databases").loading);
    assert!(sent(&mock, "plugin_action").is_empty());
    assert!(m.plugin_dialog().is_none());
}

#[tokio::test(start_paused = true)]
async fn waiting_for_settings_cannot_cross_releases() {
    let (_app, mock, m) = selected(4).await;
    let gate = hold(&mock, 1);
    let read = m.refresh_plugin_page();
    gate.entered().await;
    m.request_plugin_action("access".into(), None).wait().await;
    mock.edit_plugins(DNF, |list| list[0].current.as_mut().unwrap().sha256 = "a".repeat(64));
    let refresh = m.refresh_plugins();
    later("new release", || {
        m.inspect(|s| s.host_plugins()?.entry("redis")?.current.as_ref().map(|r| r.sha256.starts_with("aaa"))) == Some(Some(true))
    })
    .await;
    gate.release();
    read.wait().await;
    refresh.wait().await;
    assert!(m.plugin_dialog().is_none());
}

#[tokio::test(start_paused = true)]
async fn pending_plugin_revert_keeps_its_origin_until_retry() {
    let (_app, mock, m) = selected(4).await;
    mock.set_reachable(DNF, vec![false, false]);
    mock.fail_firewall(DNF, wire::ManageError::RevertFailed { message: "reload".into() });
    m.open_plugin_port(0).wait().await;
    let q = m.guard_state().question.unwrap();
    m.answer_firewall(q.ticket, true, false).wait().await;
    assert!(m.guard_state().retry_id.is_some());
    assert!(m.plugins_state().port_note.is_some());
    m.retry_revert().wait().await;
    assert!(m.plugins_state().port_note.is_none());
}

#[tokio::test(start_paused = true)]
async fn a_host_serializes_queries_across_plugins() {
    let (_app, mock, m) = open(0).await;
    mock.set_plugin_scene(APT, PluginScene::Many);
    m.refresh_plugins().wait().await;
    let gate = hold(&mock, 1);
    let first = m.select_plugin(Some("postgresql".into()));
    gate.entered().await;
    let second = m.select_plugin(Some("redis".into()));
    tokio::time::sleep(Duration::from_secs(1)).await;
    let count = sent(&mock, "plugin_query").len();
    gate.release();
    first.wait().await;
    second.wait().await;
    assert_eq!(count, 1);
    assert!(load(&m, "settings").loaded);
}

#[tokio::test(start_paused = true)]
async fn both_busy_replies_discover_the_other_run() {
    for transport in [true, false] {
        let (_app, mock, m) = selected(0).await;
        let ticket = create(&m).await;
        mock.hold_plugin_run(APT, PluginStep::Install);
        mock.start_foreign_run(APT, "redis", PluginTask::Install);
        if transport {
            mock.busy_plugin_action(APT)
        } else {
            mock.refuse_plugin_request(APT, wire::ManageError::Busy)
        }
        m.submit_plugin_form(ticket, role("orders")).wait().await;
        later("other task", || m.inspect(|s| s.running_plugin() == Some("redis")) == Some(true)).await;
        assert_eq!(sent(&mock, "plugin_action").len(), 1);
        assert_eq!(form(&m).ticket, ticket);
    }
}

#[tokio::test(start_paused = true)]
async fn manual_port_uses_the_displayed_value_during_refresh() {
    let (_app, mock, m) = selected(4).await;
    mock.plugin_rows(DNF, "redis", "settings", Ok(data(json!([{"port":6380}]))));
    m.refresh_plugin_page().wait().await;
    let gate = hold(&mock, 1);
    let work = m.refresh_plugin_page();
    gate.entered().await;
    m.open_plugin_port(0).wait().await;
    let q = m.guard_state().question.unwrap();
    gate.release();
    work.wait().await;
    assert!(matches!(q.change,FirewallChange::Add{rule,..} if rule==tcp_rule(6380)));
}

#[tokio::test(start_paused = true)]
async fn automatic_ports_require_their_own_firewall_read() {
    let (_app, mock, m) = open(0).await;
    mock.hold_plugin_run(APT, PluginStep::Install);
    let ticket = ready(&m).await;
    m.answer_plugin_install(ticket, true, vec![0]).wait().await;
    later("install", || task(&m).steps[2].mark == StepMark::Running).await;
    let gate = hold(&mock, 6);
    assert!(mock.release_plugin_run(APT));
    gate.entered().await;
    mock.fail_next(method::MANAGE, crate::backend::BackendError::Unavailable);
    gate.release();
    tokio::time::sleep(Duration::from_secs(10)).await;
    assert!(firewall_calls(&mock).is_empty());
    assert!(m.plugins_state().notice.unwrap().contains("6379"));
}

fn database_service(m: &ManageModel) -> crate::plugins::page::PluginServiceRow {
    m.plugin_page()
        .unwrap()
        .blocks
        .into_iter()
        .find_map(|b| match b {
            PluginBlock::Services { rows, .. } => rows.into_iter().find(|r| r.unit == "postgresql.service"),
            _ => None,
        })
        .unwrap()
}

#[tokio::test(start_paused = true)]
async fn plugin_refresh_and_reentry_read_services() {
    let (_app, mock, m) = selected(0).await;
    mock.set_plugin_scene(APT, PluginScene::Stopped);
    m.refresh_plugins().wait().await;
    assert_eq!(database_service(&m).commands, [ServiceAction::Start]);
    m.select_section(ManageSection::Logs);
    mock.set_plugin_scene(APT, PluginScene::Many);
    m.select_section(ManageSection::Plugins);
    m.refresh(false).wait().await;
    assert!(database_service(&m).commands.contains(&ServiceAction::Restart));
}

#[tokio::test(start_paused = true)]
async fn unread_system_services_are_unknown() {
    let (_app, mock, m) = available(0).await;
    m.select_section(ManageSection::Plugins);
    mock.fail_next(method::MANAGE, crate::backend::BackendError::Unavailable);
    m.refresh_services().await;
    m.load_plugins(false).await;
    m.select_plugin(Some("postgresql".into())).wait().await;
    assert_eq!(database_service(&m).state, "—");
}

#[tokio::test(start_paused = true)]
async fn dismissing_a_notice_never_closes_an_ended_run() {
    let (_app, _mock, m) = open(0).await;
    let ticket = ready(&m).await;
    m.answer_plugin_install(ticket, true, vec![]).wait().await;
    later("ended", || task(&m).dismissable).await;
    m.dismiss_plugin_notice();
    assert!(m.plugins_state().task.is_some());
    assert!(task(&m).run.is_some());
}

#[tokio::test(start_paused = true)]
async fn language_change_preserves_the_action_form_and_renews_the_tables() {
    let (_app, _mock, m) = selected(0).await;
    m.state();
    let ticket = create(&m).await;
    let old = m.plugin_rows("databases".into(), 0, 1).version;
    let page = m.state().plugin_page_version;
    m.inner.state.lock().unwrap().page.locale = "old";
    assert!(m.state().plugin_page_version > page);
    assert_eq!(form(&m).ticket, ticket);
    let table = m.plugin_rows("databases".into(), 0, 1).version;
    assert!(table > old);
    assert_eq!(m.plugin_rows("databases".into(), 0, 1).version, table);
    m.refresh_plugin_page().wait().await;
    assert_eq!(m.plugin_rows("databases".into(), 0, 1).version, table);
}

#[tokio::test(start_paused = true)]
async fn queued_action_does_not_survive_a_page_reset() {
    for restore in [true, false] {
        let (_app, mock, m) = selected(0).await;
        let ticket = create(&m).await;
        let gate = hold(&mock, 1);
        let read = m.refresh_plugin_page();
        gate.entered().await;
        let write = m.submit_plugin_form(ticket, role("orders"));
        tokio::task::yield_now().await;
        assert!(form(&m).busy && sent(&mock, "plugin_action").is_empty());
        m.inner.state.lock().unwrap().reset_page();
        if restore {
            m.load_plugins(false).await;
        }
        gate.release();
        write.wait().await;
        read.wait().await;
        assert!(sent(&mock, "plugin_action").is_empty());
    }
}

#[tokio::test(start_paused = true)]
async fn queued_action_needs_a_runnable_release() {
    let (_app, mock, m) = selected(0).await;
    let ticket = create(&m).await;
    let gate = hold(&mock, 1);
    let read = m.refresh_plugin_page();
    gate.entered().await;
    let write = m.submit_plugin_form(ticket, role("orders"));
    tokio::task::yield_now().await;
    mock.edit_plugins(APT, |list| list[0].state = rokan_core::collect::plugins::PluginState::Damaged);
    m.load_plugins(false).await;
    gate.release();
    write.wait().await;
    read.wait().await;
    assert!(sent(&mock, "plugin_action").is_empty());
}

#[tokio::test(start_paused = true)]
async fn only_complete_system_lists_rule_out_a_missing_service() {
    let (_app, mock, m) = selected(0).await;
    mock.plugin_rows(APT, "postgresql", "units", Ok(data(json!([{"unit":"absent.service"}]))));
    for (scope, expected) in [(ManageScope::System, "—"), (ManageScope::User, "Not found")] {
        mock.partial_services(APT, scope);
        m.refresh_plugins().wait().await;
        assert!(database_service(&m).commands.contains(&ServiceAction::Restart));
        let missing = m
            .plugin_page()
            .unwrap()
            .blocks
            .into_iter()
            .find_map(|b| match b {
                PluginBlock::Services { rows, .. } => rows.into_iter().find(|r| r.unit == "absent.service"),
                _ => None,
            })
            .unwrap();
        assert_eq!(missing.state, expected);
    }
}

#[tokio::test(start_paused = true)]
async fn a_conflicting_run_reports_the_refusal_in_the_open_form() {
    let (_app, mock, m) = selected(0).await;
    let ticket = create(&m).await;
    mock.hold_plugin_run(APT, PluginStep::Uninstall);
    mock.start_foreign_run(APT, "postgresql", PluginTask::Uninstall);
    m.follow(Stream::Plugin, ManageRequest::PluginView).unwrap();
    let action = ManageAction::PluginAction { id: "postgresql".into() };
    later("conflicting task", || m.refusal(&action).is_some()).await;
    let before = m.state().plugin_dialog_version;
    let work = m.submit_plugin_form(ticket, role("orders"));
    assert_eq!(work.rejected.as_ref().map(ToString::to_string), m.refusal(&action));
    assert!(sent(&mock, "plugin_action").is_empty());
    let f = form(&m);
    assert_eq!(f.ticket, ticket);
    assert!(!f.busy);
    assert_eq!(f.issue.map(|e| e.message), m.refusal(&action));
    assert!(m.state().plugin_dialog_version > before);
}

#[tokio::test(start_paused = true)]
async fn a_changed_port_withdraws_the_question_during_refresh() {
    let (_app, mock, m) = selected(4).await;
    mock.plugin_rows(DNF, "redis", "settings", Ok(data(json!([{"port":6380}]))));
    m.refresh_plugin_page().wait().await;
    mock.plugin_rows(DNF, "redis", "settings", Ok(data(json!([{"port":6381}]))));
    let gate = hold(&mock, 1);
    let read = m.refresh_plugin_page();
    gate.entered().await;
    m.open_plugin_port(0).wait().await;
    let old = m.guard_state().question.unwrap();
    assert!(matches!(old.change,FirewallChange::Add{rule,..} if rule==tcp_rule(6380)));
    let before = m.state();
    gate.release();
    read.wait().await;
    assert!(m.guard_state().question.is_none());
    assert!(m.state().guard_version > before.guard_version && m.state().plugins_version > before.plugins_version);
    let notice = m.plugins_state().notice.unwrap();
    assert!(notice.contains("6380") && notice.contains("6381"));
    m.open_plugin_port(0).wait().await;
    let new = m.guard_state().question.unwrap();
    assert!(matches!(&new.change,FirewallChange::Add{rule,..} if rule==&tcp_rule(6381)));
    m.answer_firewall(old.ticket, true, false).wait().await;
    assert_eq!(m.guard_state().question, Some(new));
    assert!(firewall_calls(&mock).is_empty());
}

#[tokio::test(start_paused = true)]
async fn removing_a_plugin_withdraws_its_port_question() {
    let (_app, mock, m) = selected(4).await;
    m.open_plugin_port(0).wait().await;
    let old = m.guard_state().question.unwrap();
    mock.edit_plugins(DNF, |list| list.retain(|p| p.id != "redis"));
    m.refresh_plugins().wait().await;
    assert!(m.guard_state().question.is_none());
    assert_eq!(m.plugins_state().notice, Some(crate::i18n::t("plugin-dialog-changed")));
    m.answer_firewall(old.ticket, true, false).wait().await;
    assert!(firewall_calls(&mock).is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_service_confirmation_of_a_removed_plugin_is_withdrawn() {
    let (_app, mock, m) = selected(4).await;
    m.plugin_service("valkey.service".into(), ServiceAction::Restart).wait().await;
    let ticket = m.service_state().pending.unwrap().ticket;
    let version = m.inspect(|s| s.page.service_version).unwrap();
    mock.edit_plugins(DNF, |list| list.retain(|p| p.id != "redis"));
    m.refresh_plugins().wait().await;
    m.answer_service(ticket, true).wait().await;
    assert!(m.service_state().pending.is_none());
    assert!(m.inspect(|s| s.page.service_version).unwrap() > version);
    assert_eq!(m.plugins_state().notice, Some(crate::i18n::t("plugin-dialog-changed")));
}

#[tokio::test(start_paused = true)]
async fn a_port_confirmation_rechecks_the_firewall_rule() {
    let (_app, mock, m) = selected(4).await;
    m.open_plugin_port(0).wait().await;
    let ticket = m.guard_state().question.unwrap().ticket;
    let mut fw = m.firewall_state().unwrap();
    fw.kind = None;
    m.sample_firewall(fw);
    m.answer_firewall(ticket, true, false).wait().await;
    assert!(m.guard_state().question.is_none());
    assert_eq!(m.plugins_state().notice, Some(crate::i18n::t("manage-firewall-conflict")));
    assert!(firewall_calls(&mock).is_empty());
}
