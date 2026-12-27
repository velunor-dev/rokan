use super::plugin_tests::{APT, DNF, activity, connect, open, task};
use super::*;
use crate::backend::mock::PluginScene;
use crate::plugins::list::{PluginCommand, PluginStatus};
use crate::plugins::task::PluginTone;
use rokan_core::collect::manage::ManageError;
use rokan_core::collect::plugins::{PluginFault, PluginSource, PluginState, PluginStep, PluginTask, UninstallOptions};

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

async fn ask(m: &ManageModel) -> u64 {
    m.run_plugin_command("postgresql".into(), PluginCommand::Uninstall).wait().await;
    removal(m).ticket
}

async fn uninstall(m: &ManageModel, ticket: u64) {
    m.answer_plugin_uninstall(ticket, true, true, false, false).wait().await;
}

#[tokio::test(start_paused = true)]
async fn a_dialog_dies_with_its_page_or_release() {
    for how in ["host", "reconnect", "lock", "section", "language"] {
        let (app, mock, m) = open(0).await;
        m.state();
        let ticket = ask(&m).await;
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
            "section" => m.select_section(ManageSection::Services),
            _ => {
                let before = m.state().plugin_dialog_version;
                m.inner.state.lock().unwrap().page.locale = "old";
                assert!(m.state().plugin_dialog_version > before);
            }
        }
        assert_eq!(m.plugin_dialog(), None, "{how}");
        uninstall(&m, ticket).await;
        assert!(sent(&mock, "plugin_uninstall").is_empty(), "{how}");
    }

    let (_app, mock, m) = open(0).await;
    let ticket = ask(&m).await;
    m.refresh_plugins().wait().await;
    assert_eq!(removal(&m).ticket, ticket, "the same list changes nothing");
    mock.edit_plugins(APT, |list| list[0].current.as_mut().unwrap().sha256 = "0".repeat(64));
    m.refresh_plugins().wait().await;
    let view = refused(&m);
    assert_eq!(view.title, crate::i18n::t("plugin-dialog-changed"));
    assert!(view.refresh && view.message.contains("PostgreSQL") && view.ticket != ticket);
    uninstall(&m, ticket).await;
    m.close_plugin_dialog(ticket);
    assert_eq!((sent(&mock, "plugin_uninstall").len(), refused(&m).ticket), (0, view.ticket));
    m.close_plugin_dialog(view.ticket);
    assert_eq!(m.plugin_dialog(), None);
}

#[tokio::test(start_paused = true)]
async fn a_refusal_says_why_and_leaves_the_page() {
    let fault = |fault| ManageError::Plugin { fault };
    let state = |state| fault(PluginFault::State { state: Some(state) });
    for (error, title, raw, refresh) in [
        (ManageError::Busy, "manage-busy", None, false),
        (state(PluginState::UninstallFailed), "plugin-dialog-changed", None, true),
        (ManageError::NotFound, "plugin-dialog-changed", None, true),
        (
            ManageError::Failed { message: "disk full".into() },
            "plugin-dialog-failed",
            Some("disk full"),
            false,
        ),
        (ManageError::Invalid, "plugin-dialog-failed", None, false),
    ] {
        let (app, mock, m) = open(0).await;
        let ticket = ask(&m).await;
        mock.refuse_plugin_request(APT, error.clone());
        uninstall(&m, ticket).await;
        let words = [
            ("task", crate::i18n::Arg::Str("uninstall".into())),
            ("name", crate::i18n::Arg::Str("PostgreSQL".into())),
        ];
        let view = refused(&m);
        assert_eq!((view.title, view.refresh), (crate::i18n::tf(title, &words), refresh), "{error:?}");
        assert_eq!(view.raw.as_deref(), raw);
        assert!(!view.message.is_empty() && !view.message.contains("plugin-"), "{error:?}");
        assert!(activity(&app).is_empty() && m.refusal(&ManageAction::Site).is_none());
        assert_eq!(m.plugins_state().view, Some(PluginView::Page));
    }
}

#[tokio::test(start_paused = true)]
async fn a_lost_reply_is_not_sent_again() {
    let (_app, mock, m) = open(0).await;
    let ticket = ask(&m).await;
    mock.lose_plugin_reply(APT);
    uninstall(&m, ticket).await;
    later("gone", || m.plugins_state().rows.is_empty()).await;
    assert_eq!((sent(&mock, "plugin_uninstall").len(), m.state().issue), (1, None));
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
    later("removed", || m.plugins_state().rows.is_empty()).await;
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
        later("removed", || m.plugins_state().rows.is_empty()).await;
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
        later("removed", || m.plugins_state().rows.is_empty()).await;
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
    m.run_plugin_command("postgresql".into(), PluginCommand::Uninstall).wait().await;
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
