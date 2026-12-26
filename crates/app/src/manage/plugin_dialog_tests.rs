use super::plugin_tests::{APT, DNF, activity, connect, open, task};
use super::*;
use crate::backend::mock::PluginScene;
use crate::plugins::confirm::PluginConfirm;
use crate::plugins::list::{PluginCommand, PluginStatus};
use crate::plugins::official::{Bundle, official, sha256};
use crate::plugins::task::PluginTone;
use crate::plugins::testing::{bundle, manifest};
use rokan_core::collect::manage::ManageError;
use rokan_core::collect::plugins::{PluginFault, PluginSource, PluginState, PluginStep, PluginTask, PluginUnsupported, UninstallOptions};
use serde_json::json;

pub(super) fn confirm(m: &ManageModel) -> PluginConfirm {
    match m.plugin_dialog() {
        Some(PluginDialog::Install { confirm }) => confirm,
        other => panic!("{other:?}"),
    }
}

fn removal(m: &ManageModel) -> PluginRemoval {
    match m.plugin_dialog() {
        Some(PluginDialog::Uninstall { confirm }) => confirm,
        other => panic!("{other:?}"),
    }
}

struct Refused {
    ticket: u64,
    title: String,
    message: String,
    raw: Option<String>,
    refresh: bool,
}

fn refused(m: &ManageModel) -> Refused {
    match m.plugin_dialog() {
        Some(PluginDialog::Refused {
            ticket,
            title,
            message,
            raw,
            action,
            refresh,
        }) => {
            assert_eq!(action, crate::i18n::t(if refresh { "ui-hosts-refresh" } else { "ui-close" }));
            Refused {
                ticket,
                title,
                message,
                raw,
                refresh,
            }
        }
        other => panic!("{other:?}"),
    }
}

pub(super) fn sent(mock: &MockBackend, what: &str) -> Vec<String> {
    mock.calls()
        .into_iter()
        .filter(|call| call.split_whitespace().any(|word| word.strip_prefix("manage.").unwrap_or(word) == what))
        .collect()
}

fn embedded(id: &str) -> &'static Arc<Bundle> {
    official().iter().find(|b| b.package.manifest.id == id).unwrap()
}

pub(super) async fn ready(m: &ManageModel) -> u64 {
    m.run_plugin_command("redis".into(), PluginCommand::Install).wait().await;
    let ticket = confirm(m).ticket;
    tokio::time::sleep(Duration::from_secs(3)).await;
    ticket
}

fn file(dir: &tempfile::TempDir, name: &str, bytes: &[u8]) -> String {
    let path = dir.path().join(name);
    std::fs::write(&path, bytes).unwrap();
    path.to_string_lossy().into_owned()
}

#[tokio::test(start_paused = true)]
async fn confirm_waits_three_seconds() {
    let (app, mock, m) = open(0).await;
    let started = tokio::time::Instant::now();
    m.run_plugin_command("redis".into(), PluginCommand::Install).wait().await;
    let first = confirm(&m);
    assert!(first.ticket > 0 && first.files.ticket == first.ticket && first.wide);
    let mut versions = vec![];
    for left in [3, 2, 1] {
        let view = confirm(&m);
        assert!(!view.ready && view.action.contains(&left.to_string()), "{left}: {}", view.action);
        versions.push(m.state().plugin_dialog_version);
        if left > 1 {
            tokio::time::sleep(Duration::from_secs(1)).await;
            until("countdown notification", || m.state().plugin_dialog_version > *versions.last().unwrap()).await;
        }
    }
    assert!(versions.is_sorted_by(|a, b| a < b), "each second is announced: {versions:?}");
    tokio::time::sleep_until(started + Duration::from_millis(2900)).await;
    m.answer_plugin_install(first.ticket, true, vec![]).wait().await;
    assert_eq!(sent(&mock, method::UPLOAD).len(), 0);
    assert_eq!(confirm(&m).ticket, first.ticket, "too early is not an answer");
    tokio::time::sleep_until(started + Duration::from_secs(3)).await;
    until("ready", || m.state().plugin_dialog_version > versions[2]).await;
    let view = confirm(&m);
    assert!(view.ready && view.action == view.spoken_action && m.state().plugin_dialog_version > versions[2]);
    m.answer_plugin_install(first.ticket + 1, true, vec![]).wait().await;
    assert_eq!(sent(&mock, method::UPLOAD).len(), 0);
    m.answer_plugin_install(first.ticket, true, vec![]).wait().await;
    assert_eq!((m.plugin_dialog(), sent(&mock, "plugin_install").len()), (None, 1));
    m.answer_plugin_install(first.ticket, true, vec![]).wait().await;
    assert_eq!(sent(&mock, "plugin_install").len(), 1, "a ticket counts once");
    later("installed", || task(&m).tone == PluginTone::Done).await;
    assert_eq!(activity(&app), [ActivityKind::ManagementDone, ActivityKind::ManagementStarted]);
    let target = &app.activity().state().entries[0];
    assert!(target.text.contains("Redis 1.0.2"), "{}", target.text);

    m.run_plugin_command("redis".into(), PluginCommand::Reinstall).wait().await;
    let again = confirm(&m);
    assert!(again.ticket > first.ticket && !again.ready, "another ticket waits again");
    m.answer_plugin_install(again.ticket, false, vec![]).wait().await;
    assert_eq!((m.plugin_dialog(), sent(&mock, method::UPLOAD).len()), (None, 1));
}

#[tokio::test(start_paused = true)]
async fn uploaded_bytes_are_the_confirmed_bytes() {
    let (_app, mock, m) = open(0).await;
    let dir = tempfile::tempdir().unwrap();
    let shown = bundle(manifest(json!({})), &[("server.js", b"shown")], PluginSource::File);
    let other = bundle(manifest(json!({})), &[("server.js", b"other")], PluginSource::File);
    let path = file(&dir, "demo-1.0.0.tar.gz", &shown.bytes);
    m.open_plugin_file(path.clone()).wait().await;
    let view = confirm(&m);
    assert!(view.facts.iter().any(|fact| fact.text == "demo-1.0.0.tar.gz"));
    std::fs::write(&path, &other.bytes).unwrap();
    let index = view.files.files.iter().find(|f| f.path == "server.js").unwrap().index;
    assert_eq!(m.plugin_file(view.ticket, index, 0, 4096).bytes, b"shown");
    assert_eq!(m.plugin_file(view.ticket + 1, index, 0, 4096).bytes, b"");
    tokio::time::sleep(Duration::from_secs(3)).await;
    let gate = mock.gate(method::REMOVE_UPLOAD, 1);
    let work = m.answer_plugin_install(view.ticket, true, vec![]);
    gate.entered().await;
    let uploads = mock.uploads(APT);
    assert!(uploads.len() == 1 && uploads[0].1 == shown.bytes);
    gate.release();
    work.wait().await;
    later("installed", || task(&m).tone == PluginTone::Done).await;
    let p = mock.plugins(APT).into_iter().find(|p| p.id == "demo").unwrap();
    let release = p.current.unwrap();
    assert_eq!(
        (release.sha256, release.source, release.scripts_ok),
        (sha256(&shown.bytes), PluginSource::File, true)
    );
    assert!(mock.uploads(APT).is_empty());
}

#[tokio::test(start_paused = true)]
async fn ticket_dies_with_connection_or_release() {
    for how in ["host", "reconnect", "lock", "section"] {
        let (app, mock, m) = open(0).await;
        let ticket = ready(&m).await;
        match how {
            "host" => {
                m.watch(DNF.to_string());
                m.watch(APT.to_string());
                later("back", || m.state().status == ManageStatus::Available).await;
            }
            "reconnect" => {
                app.monitor().sessions(2, Default::default());
                later("disconnected", || m.state().status == ManageStatus::Disconnected).await;
                connect(&app, &m, APT, 3).await;
            }
            "lock" => {
                app.set_password(None, crate::backend::mock::TEST_PASSWORD.into()).await.unwrap();
                app.lock().await;
                assert!(m.state().connection.is_empty());
                app.unlock(crate::backend::mock::TEST_PASSWORD.into()).await;
            }
            _ => {
                m.select_section(ManageSection::Services);
                m.select_section(ManageSection::Plugins);
            }
        }
        assert_eq!(m.plugin_dialog(), None, "{how}");
        m.answer_plugin_install(ticket, true, vec![]).wait().await;
        assert_eq!(sent(&mock, method::UPLOAD).len(), 0, "{how}");
    }

    let (_app, mock, m) = open(4).await;
    m.run_plugin_command("redis".into(), PluginCommand::Update).wait().await;
    let ticket = confirm(&m).ticket;
    m.refresh_plugins().wait().await;
    assert_eq!(confirm(&m).ticket, ticket, "the same list changes nothing");
    let foreign = |list: &mut Vec<rokan_core::collect::plugins::InstalledPlugin>| list[0].current.as_mut().unwrap().sha256 = "0".repeat(64);
    mock.edit_plugins(DNF, foreign);
    m.refresh_plugins().wait().await;
    let view = refused(&m);
    assert_eq!(view.title, crate::i18n::t("plugin-dialog-changed"));
    assert!(view.refresh && view.message.contains("Redis") && view.ticket != ticket);
    tokio::time::sleep(Duration::from_secs(3)).await;
    m.answer_plugin_install(ticket, true, vec![]).wait().await;
    assert_eq!((sent(&mock, method::UPLOAD).len(), refused(&m).ticket), (0, view.ticket));
    m.close_plugin_dialog(ticket);
    assert_eq!(refused(&m).ticket, view.ticket);
    m.close_plugin_dialog(view.ticket);
    assert_eq!(m.plugin_dialog(), None);

    let (app, mock, m) = open(0).await;
    let ticket = ready(&m).await;
    mock.start_foreign_run(APT, "redis", PluginTask::Install);
    tokio::time::sleep(Duration::from_secs(5)).await;
    m.answer_plugin_install(ticket, true, vec![]).wait().await;
    assert!(refused(&m).refresh, "changed since the list was read");
    assert!(sent(&mock, "plugin_install").is_empty() && mock.uploads(APT).is_empty() && activity(&app).is_empty());
    assert_eq!(m.plugins_state().rows[1].status, PluginStatus::Installed);
}

#[tokio::test(start_paused = true)]
async fn upload_is_removed_after_every_reply() {
    let fault = |fault| ManageError::Plugin { fault };
    let unsupported = |reason| fault(PluginFault::Unsupported { reason });
    for (error, title, refresh) in [
        (ManageError::Busy, "manage-busy", false),
        (unsupported(PluginUnsupported::Docker), "plugin-dialog-unsupported", false),
        (unsupported(PluginUnsupported::Systemd), "plugin-dialog-unsupported", false),
        (unsupported(PluginUnsupported::PackageManager), "plugin-dialog-unsupported", false),
        (
            unsupported(PluginUnsupported::AgentVersion { needs: "9.0.0".into() }),
            "plugin-dialog-unsupported",
            false,
        ),
        (
            fault(PluginFault::State {
                state: Some(PluginState::UninstallFailed),
            }),
            "plugin-dialog-changed",
            true,
        ),
        (ManageError::NotFound, "plugin-dialog-changed", true),
        (fault(PluginFault::Older { installed: "2.0.0".into() }), "plugin-dialog-failed", false),
        (fault(PluginFault::Official), "plugin-dialog-failed", false),
        (fault(PluginFault::ScriptsNotConfirmed), "plugin-dialog-failed", false),
        (fault(PluginFault::Package { message: "bad".into() }), "plugin-dialog-failed", false),
        (ManageError::Failed { message: "disk full".into() }, "plugin-dialog-failed", false),
        (ManageError::Invalid, "plugin-dialog-failed", false),
    ] {
        let (app, mock, m) = open(0).await;
        let ticket = ready(&m).await;
        mock.refuse_plugin_request(APT, error.clone());
        m.answer_plugin_install(ticket, true, vec![]).wait().await;
        let words = [
            ("task", crate::i18n::Arg::Str("install".into())),
            ("name", crate::i18n::Arg::Str("Redis".into())),
        ];
        let view = refused(&m);
        assert_eq!((view.title, view.refresh), (crate::i18n::tf(title, &words), refresh), "{error:?}");
        assert!(!view.message.is_empty() && !view.message.contains("plugin-"), "{error:?}");
        assert_eq!((sent(&mock, "plugin_install").len(), mock.uploads(APT).len()), (1, 0), "{error:?}");
        assert!(activity(&app).is_empty() && m.refusal(&ManageAction::Site).is_none());
        assert_eq!(m.plugins_state().view, PluginView::List);
        m.close_plugin_dialog(view.ticket);
        let row = |m: &ManageModel| m.plugins_state().rows.remove(1);
        if matches!(
            &error,
            ManageError::Plugin {
                fault: PluginFault::Unsupported {
                    reason: PluginUnsupported::Docker
                }
            }
        ) {
            assert_eq!((row(&m).status, row(&m).button), (PluginStatus::Unsupported, None));
            m.load_plugins(false).await;
            assert_eq!(row(&m).status, PluginStatus::Unsupported);
            m.refresh_plugins().wait().await;
        }
        if matches!(
            error,
            ManageError::Plugin {
                fault: PluginFault::Unsupported { .. }
            }
        ) {
            m.refresh_plugins().wait().await;
        }
        assert_eq!(row(&m).status, PluginStatus::NotInstalled, "{error:?}");
    }

    let (_app, mock, m) = open(0).await;
    let ticket = ready(&m).await;
    mock.hold_plugin_run(APT, PluginStep::Uninstall);
    mock.start_foreign_run(APT, "postgresql", PluginTask::Uninstall);
    m.answer_plugin_install(ticket, true, vec![]).wait().await;
    assert_eq!(refused(&m).title, crate::i18n::t("manage-busy"));
    assert_eq!((sent(&mock, "plugin_install").len(), mock.uploads(APT).len()), (1, 0));
    later("the other task is known", || m.refusal(&ManageAction::Site).is_some()).await;
    m.close_plugin_dialog(refused(&m).ticket);
    let ticket = ready(&m).await;
    m.answer_plugin_install(ticket, true, vec![]).wait().await;
    assert_eq!(refused(&m).title, crate::i18n::t("manage-busy"));
    assert_eq!(sent(&mock, method::UPLOAD).len(), 1, "refused before the upload");
}

#[tokio::test(start_paused = true)]
async fn an_agent_without_plugins_is_said_to_be_old() {
    let (_app, mock, m) = open(0).await;
    let ticket = ready(&m).await;
    mock.forget_plugin_requests(APT);
    m.answer_plugin_install(ticket, true, vec![]).wait().await;
    assert_eq!(refused(&m).message, crate::i18n::t("manage-needs-update"));
    assert!(sent(&mock, "plugin_install").is_empty() && mock.uploads(APT).is_empty());
}

#[tokio::test(start_paused = true)]
async fn cancel_during_upload_installs_nothing() {
    for how in ["cancel", "reconnect"] {
        let (app, mock, m) = open(0).await;
        let ticket = ready(&m).await;
        let gate = mock.gate_after(method::UPLOAD, 1);
        let work = m.answer_plugin_install(ticket, true, vec![]);
        gate.entered().await;
        let pane = m.plugins_state();
        assert_eq!((pane.selected.as_deref(), pane.view), (Some("redis"), PluginView::Task));
        assert!(pane.rows[1].status == PluginStatus::Installing && pane.rows[1].busy && pane.rows[1].tab);
        let shown = pane.task.unwrap();
        assert_eq!(shown.detail, Some(crate::i18n::t("plugin-task-uploading")));
        assert_eq!((shown.tone, shown.run, shown.steps[0].mark), (PluginTone::Running, None, StepMark::Running));
        assert!(shown.buttons[0].command == PluginCommand::Cancel && shown.buttons[0].blocked.is_none());
        assert!(m.refusal(&ManageAction::Site).is_some());
        if how == "cancel" {
            m.run_plugin_command("redis".into(), PluginCommand::Cancel).wait().await;
        } else {
            app.monitor().sessions(2, Default::default());
            later("disconnected", || m.state().status == ManageStatus::Disconnected).await;
        }
        work.wait().await;
        gate.release();
        until("removed", || sent(&mock, method::REMOVE_UPLOAD).len() == 1).await;
        until("gone", || mock.uploads(APT).is_empty()).await;
        assert!(sent(&mock, "plugin_install").is_empty() && activity(&app).is_empty(), "{how}");
        if how == "cancel" {
            let pane = m.plugins_state();
            assert_eq!((pane.selected, pane.view, pane.task), (None, PluginView::List, None));
            assert!(pane.rows[1].status == PluginStatus::NotInstalled && m.refusal(&ManageAction::Site).is_none());
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_failed_upload_changes_nothing() {
    let (app, mock, m) = open(0).await;
    let ticket = ready(&m).await;
    mock.fail_next(method::UPLOAD, crate::backend::BackendError::Unavailable);
    m.answer_plugin_install(ticket, true, vec![]).wait().await;
    let view = refused(&m);
    assert!(view.message.contains("prod-web-01") && !view.refresh);
    assert!(sent(&mock, "plugin_install").is_empty() && activity(&app).is_empty());
    assert_eq!(m.plugins_state().rows[1].status, PluginStatus::NotInstalled);
}

#[tokio::test(start_paused = true)]
async fn lost_reply_is_not_resent() {
    let (app, mock, m) = open(0).await;
    let ticket = ready(&m).await;
    mock.lose_plugin_reply(APT);
    mock.hold_plugin_run(APT, PluginStep::Install);
    m.answer_plugin_install(ticket, true, vec![]).wait().await;
    until("found", || m.plugins_state().task.is_some_and(|t| t.run.is_some())).await;
    assert_eq!((sent(&mock, "plugin_install").len(), mock.uploads(APT).len()), (1, 0));
    assert_eq!((m.plugin_dialog(), m.state().issue), (None, None));
    mock.release_plugin_run(APT);
    later("over", || m.plugins_state().view == PluginView::Page).await;
    assert_eq!(m.plugins_state().task, None, "not ours");
    assert!(activity(&app).is_empty() && sent(&mock, "plugin_install").len() == 1);

    let (_app, mock, m) = open(0).await;
    m.run_plugin_command("postgresql".into(), PluginCommand::Uninstall).wait().await;
    let ticket = removal(&m).ticket;
    mock.lose_plugin_reply(APT);
    m.answer_plugin_uninstall(ticket, true, true, false, false).wait().await;
    later("gone", || m.plugins_state().rows[0].status == PluginStatus::NotInstalled).await;
    assert_eq!((sent(&mock, "plugin_uninstall").len(), m.state().issue), (1, None));

    let (_app, mock, m) = open(0).await;
    let ticket = ready(&m).await;
    let gate = hold(&mock, 1);
    let work = m.answer_plugin_install(ticket, true, vec![]);
    gate.entered().await;
    mock.fail_next(method::MANAGE, crate::backend::BackendError::Unavailable);
    gate.release();
    work.wait().await;
    let issue = m.state().issue.unwrap();
    assert_eq!(
        (issue.message, issue.action),
        (crate::i18n::t("manage-unavailable"), crate::i18n::t("plugin-task-label-install"))
    );
    assert_eq!((m.plugins_state().view, m.plugin_dialog()), (PluginView::List, None));
    assert_eq!((sent(&mock, "plugin_install").len(), mock.uploads(APT).len()), (1, 0));
}

#[tokio::test(start_paused = true)]
async fn file_is_refused_with_a_reason() {
    let (_app, mock, m) = open(0).await;
    let dir = tempfile::tempdir().unwrap();
    let older = bundle(manifest(json!({"version": "0.9.0"})), &[], PluginSource::File);
    let same = bundle(manifest(json!({})), &[], PluginSource::File);
    let big = dir.path().join("big");
    std::fs::File::create(&big)
        .unwrap()
        .set_len(rokan_plugin_core::package::MAX_ARCHIVE + 1)
        .unwrap();
    for (path, message, raw) in [
        (big.to_string_lossy().into_owned(), "plugin-error-package", true),
        (dir.path().to_string_lossy().into_owned(), "plugin-dialog-unreadable", true),
        (dir.path().join("none").to_string_lossy().into_owned(), "plugin-dialog-unreadable", true),
        (file(&dir, "broken", b"nothing"), "plugin-error-package", true),
    ] {
        m.open_plugin_file(path.clone()).wait().await;
        let view = refused(&m);
        assert_eq!(
            (view.title, view.message),
            (crate::i18n::t("plugin-dialog-file"), crate::i18n::t(message)),
            "{path}"
        );
        assert_eq!((view.raw.is_some(), view.refresh), (raw, false));
        assert!(!view.raw.unwrap().contains(dir.path().to_str().unwrap()));
        m.close_plugin_dialog(view.ticket);
    }
    m.open_plugin_file(file(&dir, "official", &embedded("redis").bytes)).wait().await;
    let view = refused(&m);
    assert!(view.title == crate::i18n::t("plugin-dialog-file") && view.message.contains("redis") && view.raw.is_none());
    m.close_plugin_dialog(view.ticket);

    m.open_plugin_file(file(&dir, "demo", &same.bytes)).wait().await;
    let ticket = confirm(&m).ticket;
    assert!(confirm(&m).ready);
    assert_eq!(confirm(&m).warnings.len(), 1);
    m.answer_plugin_install(ticket, true, vec![]).wait().await;
    later("installed", || task(&m).tone == PluginTone::Done).await;
    m.open_plugin_file(file(&dir, "older", &older.bytes)).wait().await;
    let view = refused(&m);
    assert!(view.message.contains("1.0.0") && view.message.contains("0.9.0"), "{}", view.message);
    assert_eq!(sent(&mock, method::UPLOAD).len(), 1);
}

#[tokio::test(start_paused = true)]
async fn scriptless_official_updates_in_one_step() {
    let redis = |files: &[(&str, &[u8])]| {
        let newer = json!({"id": "redis", "version": "1.2.0", "name": {"en": "Redis"}});
        bundle(manifest(newer), files, PluginSource::Official)
    };
    let (app, mock, m) = open(4).await;
    m.offer_plugin(redis(&[]), None, PluginCommand::Update).wait().await;
    assert_eq!((m.plugin_dialog(), sent(&mock, "plugin_install").len()), (None, 1));
    later("updated", || task(&m).tone == PluginTone::Done).await;
    assert_eq!(mock.plugins(DNF)[0].current.as_ref().unwrap().version, "1.2.0");
    assert!(!mock.plugins(DNF)[0].current.as_ref().unwrap().scripts_ok);
    assert_eq!(activity(&app).len(), 2);

    let (_app, mock, m) = open(4).await;
    m.offer_plugin(redis(&[("server.js", b"")]), None, PluginCommand::Update).wait().await;
    assert!(!confirm(&m).ready && sent(&mock, method::UPLOAD).is_empty());
    let (_app, mock, m) = open(0).await;
    m.offer_plugin(redis(&[]), None, PluginCommand::Update).wait().await;
    assert!(
        confirm(&m).ready && sent(&mock, method::UPLOAD).is_empty(),
        "nothing to update: a first installation asks"
    );
}

#[tokio::test(start_paused = true)]
async fn uninstall_defaults_respect_adoption() {
    let options = |m: &ManageModel| {
        let view = removal(m);
        [view.stop_services, view.remove_packages, view.remove_data].map(|c| (c.shown, c.on))
    };
    for (adopted, added, failed_at, expected) in [
        (false, true, None, [(true, true), (true, false), (true, false)]),
        (true, false, None, [(true, false), (false, false), (true, false)]),
        (false, false, Some(PluginStep::Packages), [(true, false), (false, false), (true, false)]),
        (false, true, Some(PluginStep::Packages), [(true, true), (true, false), (true, false)]),
        (false, false, Some(PluginStep::Services), [(true, true), (false, false), (true, false)]),
    ] {
        let (_app, mock, m) = open(0).await;
        mock.edit_plugins(APT, |list| {
            let p = &mut list[0];
            p.adopted = adopted;
            if !added {
                p.added.clear();
            }
            if let Some(step) = failed_at {
                p.target = p.current.take();
                p.state = PluginState::InstallFailed;
                p.failure = Some(rokan_core::collect::plugins::PluginFailure {
                    step,
                    cause: rokan_core::collect::plugins::PluginCause::Interrupted,
                });
            }
        });
        m.refresh_plugins().wait().await;
        m.run_plugin_command("postgresql".into(), PluginCommand::Uninstall).wait().await;
        assert_eq!(options(&m), expected, "{adopted} {added} {failed_at:?}");
        let view = removal(&m);
        assert!(view.title.contains("PostgreSQL") && view.message.contains("prod-web-01") && !view.force);
        assert!(view.stop_services.detail.contains("postgresql.service"));
        assert!(view.confirm != view.confirm_data);
    }

    let (app, mock, m) = open(0).await;
    mock.edit_plugins(APT, |list| list[0].added.clear());
    m.refresh_plugins().wait().await;
    m.run_plugin_command("postgresql".into(), PluginCommand::Uninstall).wait().await;
    let ticket = removal(&m).ticket;
    m.answer_plugin_uninstall(ticket, false, true, true, true).wait().await;
    assert_eq!((m.plugin_dialog(), sent(&mock, "plugin_uninstall").len()), (None, 0));
    m.answer_plugin_uninstall(ticket, true, true, true, true).wait().await;
    assert_eq!(sent(&mock, "plugin_uninstall").len(), 0);
    m.run_plugin_command("postgresql".into(), PluginCommand::Uninstall).wait().await;
    m.answer_plugin_uninstall(removal(&m).ticket, true, false, true, true).wait().await;
    let calls = sent(&mock, "plugin_uninstall");
    assert!(calls.len() == 1 && calls[0].ends_with(" postgresql remove_data"), "{calls:?}");
    later("removed", || m.plugins_state().notice.is_some()).await;
    assert_eq!(activity(&app), [ActivityKind::ManagementDone, ActivityKind::ManagementStarted]);
}

#[tokio::test(start_paused = true)]
async fn an_uninstallation_that_would_remove_more_asks_again() {
    let (_app, mock, m) = open(0).await;
    m.run_plugin_command("postgresql".into(), PluginCommand::Uninstall).wait().await;
    mock.edit_plugins(APT, |list| list[0].added.push("other".into()));
    m.answer_plugin_uninstall(removal(&m).ticket, true, true, true, false).wait().await;
    assert!(refused(&m).refresh && sent(&mock, "plugin_uninstall").is_empty());
}

#[tokio::test(start_paused = true)]
async fn uninstall_retry_runs_the_stored_choices() {
    for remove_data in [true, false] {
        let (app, mock, m) = open(0).await;
        mock.set_plugin_scene(APT, PluginScene::UninstallFailed);
        let options = UninstallOptions {
            stop_services: false,
            remove_packages: true,
            remove_data,
        };
        mock.edit_plugins(APT, |list| {
            let p = &mut list[0];
            p.uninstall = Some(options);
            p.step = Some(PluginStep::Uninstall);
            p.failure.as_mut().unwrap().step = PluginStep::Uninstall;
        });
        assert_ne!(mock.plugins(APT)[0].step, Some(PluginStep::StopServices));
        m.refresh_plugins().wait().await;
        m.select_plugin(Some("postgresql".into()));
        let steps = task(&m).steps;
        let expected = [PluginStep::Uninstall, PluginStep::RemovePackages, PluginStep::Remove]
            .map(|step| crate::plugins::errors::step(step, &PluginTask::Uninstall, "en"));
        assert_eq!(steps.iter().map(|s| s.title.clone()).collect::<Vec<_>>(), expected);
        assert_eq!(steps[2].detail.is_some(), remove_data);
        m.run_plugin_command("postgresql".into(), PluginCommand::Retry).wait().await;
        assert_eq!(
            (m.plugin_dialog(), sent(&mock, "plugin_retry").len(), sent(&mock, "plugin_uninstall").len()),
            (None, 1, 0)
        );
        later("removed", || m.plugins_state().notice.is_some()).await;
        assert_eq!(activity(&app), [ActivityKind::ManagementDone, ActivityKind::ManagementStarted]);
    }
    let (_app, mock, m) = open(6).await;
    m.run_plugin_command("redis".into(), PluginCommand::Retry).wait().await;
    later("installed", || task(&m).tone == PluginTone::Done).await;
    assert_eq!((sent(&mock, "plugin_retry").len(), sent(&mock, method::UPLOAD).len()), (1, 0));
    m.run_plugin_command("redis".into(), PluginCommand::Retry).wait().await;
    assert_eq!(sent(&mock, "plugin_retry").len(), 1, "nothing to retry");
}

#[tokio::test(start_paused = true)]
async fn a_retry_of_something_else_is_not_sent() {
    let (_app, mock, m) = open(0).await;
    mock.set_plugin_scene(APT, PluginScene::InstallFailed);
    m.refresh_plugins().wait().await;
    mock.set_plugin_scene(APT, PluginScene::UninstallFailed);
    m.run_plugin_command("postgresql".into(), PluginCommand::Retry).wait().await;
    assert!(refused(&m).refresh && sent(&mock, "plugin_retry").is_empty());
    assert_eq!(m.plugins_state().rows[0].status, PluginStatus::UninstallFailed);
}

#[tokio::test(start_paused = true)]
async fn force_sends_no_other_option() {
    for (scene, data, call) in [
        (PluginScene::Damaged, false, " postgresql force"),
        (PluginScene::UninstallFailed, true, " postgresql remove_data force"),
    ] {
        let (_app, mock, m) = open(0).await;
        mock.set_plugin_scene(APT, scene);
        m.refresh_plugins().wait().await;
        m.run_plugin_command("postgresql".into(), PluginCommand::ForceRemove).wait().await;
        let view = removal(&m);
        let shown = [&view.stop_services, &view.remove_packages, &view.remove_data].map(|c| (c.shown, c.on));
        assert_eq!((view.force, shown), (true, [(false, false), (false, false), (true, false)]));
        assert_eq!(view.message, crate::i18n::t("plugin-force-message"));
        m.answer_plugin_uninstall(view.ticket, true, true, true, data).wait().await;
        let calls = sent(&mock, "plugin_uninstall");
        assert!(calls.len() == 1 && calls[0].ends_with(call), "{calls:?}");
        later("removed", || m.plugins_state().notice.is_some()).await;
        assert!(mock.plugins(APT).is_empty());
    }
}

#[tokio::test(start_paused = true)]
async fn installed_files_can_be_read() {
    let (_app, mock, m) = open(0).await;
    m.run_plugin_command("postgresql".into(), PluginCommand::Files).wait().await;
    let Some(PluginDialog::Files { files }) = m.plugin_dialog() else {
        panic!("{:?}", m.plugin_dialog())
    };
    assert_eq!(files.footer, crate::i18n::t("plugin-confirm-files-installed"));
    let index = files.files.iter().find(|f| f.path == "server.js").unwrap().index;
    assert!(!m.plugin_file(files.ticket, index, 0, 64).bytes.is_empty() && files.files.iter().all(|f| f.mark.is_none()));
    m.run_plugin_command("redis".into(), PluginCommand::Install).wait().await;
    assert!(matches!(m.plugin_dialog(), Some(PluginDialog::Files { .. })), "one dialog at a time");
    m.close_plugin_dialog(files.ticket);
    assert_eq!((m.plugin_dialog(), m.plugin_file(files.ticket, index, 0, 64).bytes.len()), (None, 0));

    mock.edit_plugins(APT, |list| list[0].current.as_mut().unwrap().sha256 = "0".repeat(64));
    m.refresh_plugins().wait().await;
    m.run_plugin_command("postgresql".into(), PluginCommand::Files).wait().await;
    assert_eq!(m.plugin_dialog(), None, "not the embedded package");
}

#[tokio::test(start_paused = true)]
async fn uninstall_sends_the_selected_options_once() {
    for bits in 0..8 {
        let (_app, mock, m) = open(0).await;
        m.run_plugin_command("postgresql".into(), PluginCommand::Uninstall).wait().await;
        let view = removal(&m);
        assert_eq!(view.packages, mock.plugins(APT)[0].added);
        assert_eq!(view.services, ["postgresql.service"]);
        let choices = [bits & 1 != 0, bits & 2 != 0, bits & 4 != 0];
        let [stop, packages, data] = choices;
        let work = m.answer_plugin_uninstall(view.ticket, true, stop, packages, data);
        m.answer_plugin_uninstall(view.ticket, true, true, true, true).wait().await;
        work.wait().await;
        let calls = sent(&mock, "plugin_uninstall");
        assert_eq!(calls.len(), 1);
        assert_eq!(["stop_services", "remove_packages", "remove_data"].map(|name| calls[0].contains(name)), choices);
    }
}

#[tokio::test(start_paused = true)]
async fn a_changed_release_cancels_an_upload_even_if_restored() {
    let (app, mock, m) = open(4).await;
    m.run_plugin_command("redis".into(), PluginCommand::Update).wait().await;
    let ticket = confirm(&m).ticket;
    tokio::time::sleep(Duration::from_secs(3)).await;
    let gate = mock.gate_after(method::UPLOAD, 1);
    let work = m.answer_plugin_install(ticket, true, vec![]);
    gate.entered().await;
    let before = mock.plugins(DNF);
    mock.edit_plugins(DNF, |list| list[0].state = PluginState::Damaged);
    m.refresh_plugins().wait().await;
    mock.edit_plugins(DNF, |list| *list = before);
    m.refresh_plugins().wait().await;
    gate.release();
    work.wait().await;
    assert!(sent(&mock, "plugin_install").is_empty() && activity(&app).is_empty());
    assert!(refused(&m).refresh);
    until("cleanup", || sent(&mock, method::REMOVE_UPLOAD).len() == 1).await;
}

#[tokio::test(start_paused = true)]
async fn new_file_upload_has_a_cancellable_row() {
    let (_app, mock, m) = open(0).await;
    let dir = tempfile::tempdir().unwrap();
    let b = bundle(manifest(json!({})), &[], PluginSource::File);
    m.open_plugin_file(file(&dir, "demo", &b.bytes)).wait().await;
    let gate = mock.gate_after(method::UPLOAD, 1);
    let work = m.answer_plugin_install(confirm(&m).ticket, true, vec![]);
    gate.entered().await;
    m.select_plugin(Some("postgresql".into())).wait().await;
    assert_eq!(m.plugins_state().selected.as_deref(), Some("postgresql"));
    assert!(m.plugins_state().rows.iter().any(|r| r.id == "demo" && r.tab && r.busy && r.icon.is_none()));
    m.select_plugin(Some("demo".into())).wait().await;
    assert_eq!(task(&m).id, "demo");
    m.run_plugin_command("demo".into(), PluginCommand::Cancel).wait().await;
    gate.release();
    work.wait().await;
    assert_eq!(m.plugins_state().selected, None);
    assert!(sent(&mock, "plugin_install").is_empty());
}

#[tokio::test(start_paused = true)]
async fn reviewed_release_must_still_exist_at_registration() {
    let (_app, mock, m) = open(4).await;
    m.run_plugin_command("redis".into(), PluginCommand::Update).wait().await;
    let ticket = confirm(&m).ticket;
    tokio::time::sleep(Duration::from_secs(3)).await;
    let sent = mock.calls().iter().filter(|c| c.starts_with(method::MANAGE)).count() as u32;
    let gate = mock.gate(method::MANAGE, sent + 2);
    let w = m.answer_plugin_install(ticket, true, vec![]);
    gate.entered().await;
    mock.edit_plugins(DNF, Vec::clear);
    gate.release();
    w.wait().await;
    assert!(mock.plugins(DNF).is_empty() && refused(&m).refresh);
}

#[tokio::test(start_paused = true)]
async fn cleanup_does_not_delay_ownership() {
    let (app, mock, m) = open(0).await;
    let ticket = ready(&m).await;
    let gate = mock.gate(method::REMOVE_UPLOAD, 1);
    let w = m.answer_plugin_install(ticket, true, vec![]);
    gate.entered().await;
    assert_eq!(activity(&app), [ActivityKind::ManagementStarted]);
    connect(&app, &m, DNF, 2).await;
    gate.release();
    w.wait().await;
    connect(&app, &m, APT, 3).await;
    later("settled", || activity(&app).len() == 2).await;
}

#[tokio::test(start_paused = true)]
async fn preflight_retries_only_the_read() {
    let (_app, mock, m) = open(0).await;
    let ticket = ready(&m).await;
    let gate = hold(&mock, 1);
    let w = m.answer_plugin_install(ticket, true, vec![]);
    gate.entered().await;
    m.refresh_plugins().wait().await;
    gate.release();
    w.wait().await;
    assert_eq!(sent(&mock, "plugin_install").len(), 1);
}

#[tokio::test(start_paused = true)]
async fn files_need_no_manager() {
    let (_app, _mock, m) = open(0).await;
    m.change(|s| {
        s.page.guard.firewall = None;
        true
    });
    m.run_plugin_command("postgresql".into(), PluginCommand::Files).wait().await;
    assert!(matches!(m.plugin_dialog(), Some(PluginDialog::Files { .. })));
}

#[tokio::test(start_paused = true)]
async fn unknown_manager_is_not_unsupported() {
    let (_app, _mock, m) = open(0).await;
    m.change(|s| {
        s.page.guard.firewall = None;
        true
    });
    let b = bundle(manifest(json!({})), &[], PluginSource::File);
    m.offer_plugin(b, Some("demo".into()), PluginCommand::Install).wait().await;
    assert!(refused(&m).refresh);
}

#[tokio::test(start_paused = true)]
async fn host_failure_is_detail() {
    let (_app, mock, m) = open(0).await;
    mock.refuse_plugin_request(APT, ManageError::Failed { message: "disk full".into() });
    let ticket = ready(&m).await;
    m.answer_plugin_install(ticket, true, vec![]).wait().await;
    let error = refused(&m);
    assert_ne!(error.message, "disk full");
    assert_eq!(error.raw.as_deref(), Some("disk full"));
}

#[tokio::test(start_paused = true)]
async fn local_origin_survives_removal_review() {
    let (_app, mock, m) = open(0).await;
    mock.edit_plugins(APT, |list| list[0].current.as_mut().unwrap().source = PluginSource::File);
    m.refresh_plugins().wait().await;
    m.run_plugin_command("postgresql".into(), PluginCommand::Uninstall).wait().await;
    let msg = removal(&m).message;
    assert!(msg.contains("postgresql") && msg.to_lowercase().contains("local file"), "{msg}");
}

#[tokio::test(start_paused = true)]
async fn removal_choices_before_the_first_list() {
    let (_app, mock, m) = open(0).await;
    m.run_plugin_command("postgresql".into(), PluginCommand::Uninstall).wait().await;
    let gate = hold(&mock, 3);
    let w = m.answer_plugin_uninstall(removal(&m).ticket, true, false, false, true);
    gate.entered().await;
    let steps = task(&m).steps;
    assert_eq!(steps.len(), 2);
    assert!(steps.last().unwrap().detail.is_some());
    gate.release();
    w.wait().await;
}

#[tokio::test(start_paused = true)]
async fn rediscovery_changes_stored_output_stream() {
    let (_app, mock, m) = open(0).await;
    mock.edit_plugins(APT, |list| {
        list[0].output = Some("old".into());
        list[0].state = PluginState::UpdateFailed;
        list[0].failure = Some(rokan_core::collect::plugins::PluginFailure {
            step: PluginStep::Update,
            cause: rokan_core::collect::plugins::PluginCause::Interrupted,
        });
    });
    m.refresh_plugins().wait().await;
    m.select_plugin(Some("postgresql".into()));
    let old = task(&m).stream;
    let ticket = ready(&m).await;
    mock.lose_plugin_reply(APT);
    mock.fail_plugin_views(APT, true);
    m.answer_plugin_install(ticket, true, vec![]).wait().await;
    assert_eq!(task(&m).id, "redis");
    assert_ne!(old, task(&m).stream);
}

#[tokio::test(start_paused = true)]
async fn upload_hides_the_previous_output_with_a_current_empty_block() {
    let (_app, mock, m) = open(4).await;
    mock.edit_plugins(DNF, |list| list[0].output = Some("old".into()));
    m.refresh_plugins().wait().await;
    m.select_plugin(Some("redis".into())).wait().await;
    assert_eq!(m.text_block(OutputSource::Plugin, 0, 64).bytes, b"old");
    m.run_plugin_command("redis".into(), PluginCommand::Update).wait().await;
    let ticket = confirm(&m).ticket;
    tokio::time::sleep(Duration::from_secs(3)).await;
    let gate = mock.gate_after(method::UPLOAD, 1);
    let work = m.answer_plugin_install(ticket, true, vec![]);
    gate.entered().await;
    let version = m.state().plugin_output_version;
    let block = m.text_block(OutputSource::Plugin, 0, 64);
    m.run_plugin_command("redis".into(), PluginCommand::Cancel).wait().await;
    gate.release();
    work.wait().await;
    assert_eq!(block.version, version);
    assert_eq!((block.bytes, block.first, block.next, block.truncated), (vec![], 0, 0, false));
    assert_eq!(m.text_block(OutputSource::Plugin, 0, 64).bytes, b"old");
}

#[tokio::test(start_paused = true)]
async fn file_blocks_render_once_per_open_file() {
    use crate::plugins::confirm::FILE_RENDERS;
    let (_app, _mock, m) = open(0).await;
    for expected in [0, 3] {
        m.run_plugin_command("postgresql".into(), PluginCommand::Files).wait().await;
        let Some(PluginDialog::Files { files }) = m.plugin_dialog() else { panic!() };
        for (n, index) in [0, 1, 0].into_iter().enumerate() {
            let first = m.plugin_file(files.ticket, index, 0, 8);
            let next = m.plugin_file(files.ticket, index, first.next, 8);
            assert_eq!(next.next, 16);
            assert_eq!(FILE_RENDERS.get(), expected + n + 1);
        }
        m.close_plugin_dialog(files.ticket);
        assert!(m.plugin_file(files.ticket, 0, 0, 8).bytes.is_empty());
    }
}

#[tokio::test(start_paused = true)]
async fn upload_selection_survives_refresh_and_follows_navigation() {
    for end in ["cancel", "refused", "started", "lost", "list"] {
        let (_app, mock, m) = open(0).await;
        let ticket = ready(&m).await;
        let gate = mock.gate_after(method::UPLOAD, 1);
        let work = m.answer_plugin_install(ticket, true, vec![]);
        gate.entered().await;
        m.refresh_plugins().wait().await;
        assert_eq!(task(&m).id, "redis");
        m.select_plugin(None).wait().await;
        let list = m.plugins_state();
        assert_eq!((list.selected, list.view, list.task), (None, PluginView::List, None));
        assert!(list.rows.iter().any(|r| r.id == "redis" && r.busy && r.tab));
        m.select_plugin(Some("redis".into())).wait().await;
        assert_eq!(task(&m).id, "redis");
        let selected = (end != "list").then(|| "postgresql".to_string());
        m.select_plugin(selected.clone()).wait().await;
        assert_eq!(m.plugins_state().selected, selected);
        match end {
            "cancel" => {
                m.run_plugin_command("redis".into(), PluginCommand::Cancel).wait().await;
            }
            "refused" => mock.refuse_plugin_request(APT, ManageError::Busy),
            "lost" => mock.lose_plugin_reply(APT),
            _ => {}
        }
        gate.release();
        work.wait().await;
        assert_eq!(m.plugins_state().selected, selected, "{end}");
        assert!(m.plugins_state().task.is_none());
    }
}

#[tokio::test(start_paused = true)]
async fn language_change_withdraws_review_dialogs() {
    for command in [Some(PluginCommand::Install), Some(PluginCommand::Uninstall), Some(PluginCommand::Files), None] {
        let (_app, mock, m) = open(0).await;
        m.state();
        if let Some(command) = command {
            let id = if command == PluginCommand::Install { "redis" } else { "postgresql" };
            m.run_plugin_command(id.into(), command).wait().await;
        } else {
            m.open_plugin_file(String::new()).wait().await;
            refused(&m);
        }
        let dialog = m.plugin_dialog().unwrap();
        let before = m.state().plugin_dialog_version;
        m.inner.state.lock().unwrap().page.locale = "old";
        assert!(m.state().plugin_dialog_version > before, "{command:?}");
        assert!(m.plugin_dialog().is_none());
        if let PluginDialog::Install { confirm } = dialog {
            tokio::time::sleep(Duration::from_secs(3)).await;
            m.answer_plugin_install(confirm.ticket, true, vec![]).wait().await;
            assert!(sent(&mock, method::UPLOAD).is_empty());
        }
    }
}

#[tokio::test(start_paused = true)]
async fn unfinished_updates_restore_the_selected_page() {
    for end in ["cancel", "upload failed", "refused", "return", "list"] {
        let (_app, mock, m) = open(4).await;
        m.run_plugin_command("redis".into(), PluginCommand::Update).wait().await;
        let ticket = confirm(&m).ticket;
        tokio::time::sleep(Duration::from_secs(3)).await;
        if end == "upload failed" {
            mock.fail_next(method::UPLOAD, crate::backend::BackendError::Unavailable);
            m.answer_plugin_install(ticket, true, vec![]).wait().await;
        } else {
            let gate = mock.gate_after(method::UPLOAD, 1);
            let work = m.answer_plugin_install(ticket, true, vec![]);
            gate.entered().await;
            if matches!(end, "return" | "list") {
                m.select_plugin(None).wait().await;
                if end == "return" {
                    m.select_plugin(Some("redis".into())).wait().await;
                }
            }
            if end == "refused" {
                mock.refuse_plugin_request(DNF, ManageError::Busy);
            } else {
                m.run_plugin_command("redis".into(), PluginCommand::Cancel).wait().await;
            }
            gate.release();
            work.wait().await;
        }
        if end == "list" {
            assert_eq!(m.plugins_state().selected, None);
            assert!(sent(&mock, "plugin_query").is_empty());
        } else {
            assert_eq!(m.plugins_state().view, PluginView::Page);
            assert!(m.plugin_page().is_some(), "{end}");
            assert!(sent(&mock, "plugin_query").iter().any(|q| q.ends_with("settings")), "{end}");
        }
    }
}

#[tokio::test(start_paused = true)]
async fn started_install_keeps_its_tab_until_listed() {
    for id in ["demo", "redis"] {
        let (app, mock, m) = open(0).await;
        let ticket = if id == "redis" {
            ready(&m).await
        } else {
            let dir = tempfile::tempdir().unwrap();
            let b = bundle(manifest(json!({})), &[], PluginSource::File);
            m.open_plugin_file(file(&dir, "demo", &b.bytes)).wait().await;
            confirm(&m).ticket
        };
        mock.hold_plugin_run(APT, PluginStep::Prepare);
        let gate = hold(&mock, 2);
        let work = m.answer_plugin_install(ticket, true, vec![]);
        gate.entered().await;
        mock.fail_plugin_lists(APT, true);
        gate.release();
        work.wait().await;
        assert!(task(&m).run.is_some());
        assert!(m.plugins_state().rows.iter().any(|r| r.id == id && r.busy && r.tab), "{id}");
        if id == "demo" {
            assert!(mock.release_plugin_run(APT));
            later("done", || activity(&app).len() == 2).await;
            assert!(m.plugins_state().rows.iter().any(|r| r.id == id && r.tab && r.status == PluginStatus::Checking));
            m.select_plugin(None).wait().await;
            m.select_plugin(Some(id.into())).wait().await;
            assert_eq!(m.plugins_state().selected.as_deref(), Some(id));
        }
        mock.fail_plugin_lists(APT, false);
        m.refresh_plugins().wait().await;
        assert_eq!(m.plugins_state().rows.iter().filter(|r| r.id == id).count(), 1);
        if id == "redis" {
            assert!(mock.release_plugin_run(APT));
        }
    }
}

#[tokio::test(start_paused = true)]
async fn released_upload_is_cleared_even_when_unavailable() {
    let (_app, mock, m) = open(0).await;
    let ticket = ready(&m).await;
    let gate = hold(&mock, 2);
    let work = m.answer_plugin_install(ticket, true, vec![]);
    gate.entered().await;
    assert_eq!(sent(&mock, "plugin_install").len(), 1);
    let before = m.state().plugins_version;
    m.inner.state.lock().unwrap().status = ManageStatus::NeedsUpdate;
    gate.release();
    work.wait().await;
    m.inner.state.lock().unwrap().status = ManageStatus::Available;
    assert!(m.state().plugins_version > before);
    assert!(!m.plugins_state().rows.iter().any(|r| r.busy));
}

#[tokio::test(start_paused = true)]
async fn an_old_install_reply_cannot_take_a_new_upload_after_reset() {
    let (_app, mock, m) = open(0).await;
    let ticket = ready(&m).await;
    mock.refuse_plugin_request(APT, ManageError::Busy);
    let reply = hold(&mock, 2);
    let old = m.answer_plugin_install(ticket, true, vec![]);
    reply.entered().await;
    assert_eq!(sent(&mock, "plugin_install").len(), 1);
    m.inner.state.lock().unwrap().reset_page();
    m.refresh_plugins().wait().await;
    let ticket = ready(&m).await;
    let upload = mock.gate_after(method::UPLOAD, 2);
    let new = m.answer_plugin_install(ticket, true, vec![]);
    upload.entered().await;
    reply.release();
    old.wait().await;
    let pane = m.plugins_state();
    let dialog = m.plugin_dialog();
    m.run_plugin_command("redis".into(), PluginCommand::Cancel).wait().await;
    upload.release();
    new.wait().await;
    assert!(pane.rows.iter().any(|r| r.id == "redis" && r.busy));
    assert_eq!(dialog, None);
    assert_eq!(sent(&mock, "plugin_install").len(), 1);
}
