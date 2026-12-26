use super::*;

#[tokio::test(start_paused = true)]
async fn service_actions_bind_confirmation_and_keep_write_errors() {
    for index in [0, 4] {
        let (_app, _, m) = available(index).await;
        m.refresh(false).wait().await;
        let rows = m.service_rows(0, 200).rows;
        assert!(m.state().issue.is_none() && !rows.is_empty());
        if index == 4 {
            assert_eq!(m.state().user_issue.unwrap().message, crate::i18n::t("manage-user-unavailable"));
        } else {
            let ssh = rows.iter().find(|s| s.unit == "ssh.service").unwrap();
            for action in [ServiceAction::Stop, ServiceAction::Restart, ServiceAction::Disable] {
                m.request_service(ssh.clone(), action).wait().await;
                let q = m.service_state().pending.unwrap();
                assert_eq!(q.disconnect, action != ServiceAction::Disable);
                m.answer_service(q.ticket + 1, true).wait().await;
                assert_eq!(m.service_state().pending, Some(q.clone()));
                m.answer_service(q.ticket, false).wait().await;
            }
            assert!(m.service_rows(0, 200).rows.contains(ssh));
            let failed = rows.iter().find(|s| s.active == "failed").unwrap();
            drop(m.request_service(failed.clone(), ServiceAction::Start));
            assert!(m.working());
            until("start completed", || {
                !m.working() && m.service_rows(0, 200).rows.iter().any(|s| s.unit == failed.unit && s.active == "active")
            })
            .await;
        }
        let nginx = rows.iter().find(|s| s.unit == "nginx.service").unwrap();
        m.request_service(nginx.clone(), ServiceAction::Restart).wait().await;
        assert!(m.service_state().pending.is_none());
        let issue = m.state().issue.unwrap();
        assert_eq!(issue.message, "Permission denied");
        assert!(issue.action.contains(&nginx.unit));
        let version = m.service_state().version;
        for _ in 0..2 {
            m.refresh(true).wait().await;
        }
        assert_eq!(m.service_state().version, version);
        assert_eq!(m.state().issue, Some(issue));
        m.select_section(ManageSection::Sites);
        let work = m.request_service(nginx.clone(), ServiceAction::Start);
        assert!(m.working());
        work.wait().await;
        assert_eq!(m.state().section, ManageSection::Sites);
        assert!(!m.working());
        m.watch(SHOWCASE_HOSTS[4].to_string());
        assert!(m.service_rows(0, 200).rows.is_empty() && m.service_state().detail.is_none() && m.state().issue.is_none());
    }
}

#[tokio::test(start_paused = true)]
async fn schedule_edits_preview_history_and_stale_input() {
    let (_app, _, m) = available(0).await;
    m.select_section(ManageSection::Cron);
    m.refresh(false).wait().await;
    let groups = m.cron_state().list.unwrap().groups;
    let entry = groups[0].entries[0].clone();
    assert_eq!(entry.next_runs.len(), 3);
    m.edit_cron(CronSource::User, None, None).wait().await;
    let editor = m.cron_state().editor.unwrap();
    assert_eq!(editor.table.source, CronSource::User);
    assert_eq!(m.preview_cron(editor.ticket, "*/15 * * * *".into()).await.unwrap(), entry.next_runs);
    assert!(m.preview_cron(editor.ticket, "@reboot".into()).await.unwrap().is_empty());
    assert!(m.preview_cron(editor.ticket, "*/15 * * 13 *".into()).await.is_err());
    m.close_editor(editor.ticket);
    assert!(m.preview_cron(editor.ticket, "@daily".into()).await.is_err());
    for group in groups.iter().filter(|g| g.source != CronSource::Root && !g.entries.is_empty()) {
        let e = group.entries[0].clone();
        m.edit_cron(group.source.clone(), Some(e.clone()), None).wait().await;
        let id = m.cron_state().editor.unwrap().ticket;
        m.refresh(true).wait().await;
        assert_eq!(m.cron_state().editor.unwrap().ticket, id);
        m.save_cron(id, CronEdit::Pause { line: e.line, paused: true }).wait().await;
        assert!(m.cron_state().editor.is_none() && m.state().issue.is_none());
        if group.source == CronSource::User {
            let state = || m.cron_state().list.unwrap().groups[0].entries[0].state;
            assert_eq!(state(), ScheduleState::Paused);
            m.edit_cron(CronSource::User, Some(e), None).wait().await;
            assert!(m.cron_state().editor.is_none() && m.state().issue.is_some());
            m.open_history(CronSource::User).wait().await;
            let history = m.cron_state().history.unwrap();
            assert_eq!(m.last_backup(CronSource::User).await, history.items.iter().map(|b| b.time).max());
            m.rollback_cron(history.ticket, history.items[0].clone()).wait().await;
            assert_eq!(state(), ScheduleState::Enabled);
        }
    }
}

#[tokio::test(start_paused = true)]
async fn logs_filter_follow_recover_a_gap_and_clear_on_leave() {
    crate::testing::set_clock(1_795_932_120_000);
    let (_app, _, m) = available(0).await;
    m.select_section(ManageSection::Logs);
    m.refresh(false).wait().await;
    assert!(m.log_state().journal_count > 0);
    let mut filter = m.log_state().filter;
    filter.unit = Some("nginx.service".into());
    m.set_journal_filter(JournalInterval::Hour, filter.clone());
    m.query_journal(false).wait().await;
    let rows = m.journal_rows(0, 200).entries;
    assert!(!rows.is_empty() && rows.iter().all(|e| e.identifier == "nginx"));
    filter.until = Some(1);
    m.set_journal_filter(JournalInterval::Hour, filter);
    assert_eq!(m.log_state().journal_count, 0);
    m.set_following(true);
    until("journal", || m.log_state().journal_count > 0).await;
    let next = m.journal_rows(0, 200).entries;
    assert_eq!(next.len(), 1);
    assert_eq!(next.last().unwrap().message, "Connection restored");
    for tick in 1..=2 {
        tokio::time::advance(Duration::from_secs(1)).await;
        until("next journal entry", || m.log_state().journal_count as usize == next.len() + tick).await;
        let latest = m.journal_rows(0, 200).entries.pop().unwrap();
        assert_eq!(latest.identifier, "nginx");
        assert_eq!(latest.timestamp.unwrap(), next.last().unwrap().timestamp.unwrap() + tick as u64 * 1_000_000);
    }
    m.set_following(false);
    tokio::time::advance(Duration::from_secs(2)).await;
    assert_eq!(m.log_state().journal_count as usize, next.len() + 2);
    m.set_files_mode(true);
    m.refresh(false).wait().await;
    let text = || String::from_utf8(m.text_block(OutputSource::File, 0, 262144).bytes).unwrap();
    let initial = text();
    assert!(initial.contains("upstream"));
    let stale = m.search_file("upstream".into());
    m.invalidate_search();
    stale.wait().await;
    assert!(m.log_state().match_count.is_none());
    m.search_file("upstream".into()).wait().await;
    assert_eq!(m.match_rows(0, 200).lines.len(), 2);
    for n in 1..=2 {
        m.set_following(true);
        let expected = initial.clone() + &"2026/11/29 14:02:01 [info] connection recovered\n".repeat(n);
        until("followed", || text() == expected).await;
        if n == 1 {
            m.set_following(false);
        }
    }
    m.follow_log("nginx/error.log", 0, "rotated".into());
    until("gap", || m.state().issue.is_some_and(|i| i.message == crate::i18n::t("ui-manage-file-gap"))).await;
    assert!(text().starts_with(&initial) && !m.log_state().earlier && m.state().following);
    m.read_file("btmp".into(), false).wait().await;
    assert!(!m.state().following && text().is_empty());
    assert_eq!(m.state().issue.unwrap().message, "Permission denied");
    m.unwatch();
    assert!(m.cron_state().list.is_none() && m.log_files().is_empty() && m.journal_rows(0, 200).entries.is_empty() && !m.state().following);
}

#[tokio::test(start_paused = true)]
async fn page_keeps_only_supported_sections_and_isolates_the_watch() {
    use ManageSection::*;
    let (app, _, model) = setup(12, false).await;
    advance_monitor().await;
    assert_eq!(model.state().sections, [Cron, Logs]);
    model.select_section(Services);
    assert_eq!(model.state().section, Cron);
    app.monitor().install_agent(SHOWCASE_HOSTS[12].to_string()).await.unwrap();
    until("mac agent", || model.state().status == ManageStatus::Available).await;
    model.refresh(false).wait().await;
    assert_eq!(model.state().counts[0].count, Some(2));
    assert!(model.cron_state().list.unwrap().timers.is_empty());
    assert_eq!(model.service_state().count, 0);
    model.select_section(Logs);
    model.set_files_mode(false);
    model.refresh(false).wait().await;
    let logs = model.log_state();
    assert!(logs.files_mode && logs.journal_count == 0);
    assert_eq!(logs.path.as_deref(), Some("system.log"));
    assert_eq!(
        model.log_files().iter().map(|f| f.path.as_str()).collect::<Vec<_>>(),
        ["DiagnosticMessages/2026.12.08.asl", "current", "system.log"]
    );
    for path in ["current", "DiagnosticMessages/2026.12.08.asl", "system.log"] {
        model.read_file(path.into(), false).wait().await;
        assert_eq!(
            model.log_state().binary_message,
            (path != "system.log").then(|| crate::i18n::t("ui-manage-binary-log"))
        );
    }
    let message = Text::new("ui-manage-binary-log");
    assert_eq!(message.render("en"), "This file is binary and cannot be displayed.");
    assert_eq!(message.render("zh-Hans"), "此文件为二进制格式，无法显示。");
    model.watch(SHOWCASE_HOSTS[0].to_string());
    assert_eq!(model.state().sections, [Services, Cron, Logs, Firewall, Security, Sites, Certs, Plugins]);
    assert!(!model.log_state().files_mode);
    assert!(model.cron_state().list.is_none() && model.log_files().is_empty());
}

#[tokio::test(start_paused = true)]
async fn preview_and_writes_cannot_cross_an_editor_or_watch() {
    let (_app, mock, m) = available(0).await;
    m.select_section(ManageSection::Cron);
    m.edit_cron(CronSource::User, None, None).wait().await;
    let editor = m.cron_state().editor.unwrap();
    let gate = hold(&mock, 1);
    let preview = tokio::spawn({
        let m = m.clone();
        async move { m.preview_cron(editor.ticket, "@daily".into()).await }
    });
    gate.entered().await;
    m.edit_cron(CronSource::User, None, None).wait().await;
    gate.release();
    assert!(preview.await.unwrap().is_err());
    let current = m.cron_state().editor.unwrap();
    let before = mock.calls();
    m.save_cron(editor.ticket, CronEdit::Delete { line: 0 }).wait().await;
    assert_eq!(mock.calls(), before);
    let pending = m.save_cron(current.ticket, CronEdit::Delete { line: 0 });
    assert!(m.working());
    m.watch(SHOWCASE_HOSTS[0].to_string());
    pending.wait().await;
    assert_eq!(mock.calls(), before);
    assert!(!m.working() && m.state().issue.is_none() && m.cron_state().editor.is_none());
}

#[tokio::test(start_paused = true)]
async fn timer_actions_keep_selection_and_versions_track_real_changes() {
    let (_app, _, m) = available(0).await;
    m.select_section(ManageSection::Cron);
    m.refresh(false).wait().await;
    let pane = m.cron_state();
    let timers = &pane.list.as_ref().unwrap().timers[0];
    let scope = timers.scope;
    let mut timer = timers.timers[1].clone();
    let before = m.state();
    m.select_job(Some(ScheduleJob::Timer(scope, timer.clone())));
    assert_eq!(m.state().cron_version, before.cron_version);
    assert_ne!(m.state().job_version, before.job_version);
    let version = m.state().job_version;
    m.select_job(m.selected_job());
    assert_eq!(m.state().job_version, version);
    for action in [TimerAction::Disable, TimerAction::Enable, TimerAction::Run] {
        m.run_timer(scope, timer.clone(), action).wait().await;
        let Some(ScheduleJob::Timer(selected, row)) = m.selected_job() else {
            panic!()
        };
        assert_eq!((selected, &row.unit), (scope, &timer.unit));
        match action {
            TimerAction::Disable => assert_eq!(row.state, ScheduleState::Disabled),
            TimerAction::Enable => assert_eq!(row.state, ScheduleState::Enabled),
            TimerAction::Run => assert_eq!(row.last_result, "success"),
        }
        timer = row;
    }
    assert_eq!(m.state().certs_version, before.certs_version);
    assert_eq!(m.state().sites_version, before.sites_version);
}

#[test]
fn journal_eviction_marks_truncation_and_ignores_empty_pages() {
    let mut page = Page::default();
    let row = JournalEntry {
        timestamp: None,
        priority: None,
        identifier: String::new(),
        message: "line".into(),
        pid: None,
    };
    assert!(page.append_journal(JournalPage {
        cursor: None,
        entries: vec![row; 5001]
    }));
    assert!(page.truncated);
    assert!(!page.append_journal(JournalPage { cursor: None, entries: vec![] }));
}

#[tokio::test(start_paused = true)]
async fn disconnect_while_reloading_a_gap_cancels_the_pending_resume() {
    let (app, mock, m) = available(0).await;
    m.select_section(ManageSection::Logs);
    m.set_files_mode(true);
    m.refresh(false).wait().await;
    let gate = hold(&mock, 2);
    m.follow_log("nginx/error.log", 0, "rotated".into());
    gate.entered().await;
    assert!(m.state().following);
    app.monitor().sessions(2, Default::default());
    tokio::time::advance(Duration::from_secs(1)).await;
    until("disconnected watch", || m.inner.state.lock().unwrap().line.is_none()).await;
    gate.release();
    app.monitor().sessions(3, [(SHOWCASE_HOSTS[0], Watched { token: 2, line: Line(2) })].into());
    advance_monitor().await;
    until("second line", || m.state().status == ManageStatus::Available).await;
    assert!(!m.state().following);
    assert!(m.log_state().path.is_none());
}

#[tokio::test(start_paused = true)]
async fn a_follow_stopped_while_it_catches_up_stays_stopped() {
    let (_app, mock, m) = available(0).await;
    m.select_section(ManageSection::Logs);
    m.set_files_mode(true);
    m.refresh(false).wait().await;
    let gate = hold(&mock, 2);
    m.follow_log("nginx/error.log", 0, "rotated".into());
    gate.entered().await;
    m.set_following(false);
    assert!(!m.state().following);
    gate.release();
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(!m.state().following && !m.streaming(Stream::Log));
    m.set_following(true);
    assert!(m.state().following);
}

#[tokio::test(start_paused = true)]
async fn the_detail_column_shows_only_for_sections_with_a_selection() {
    let (_app, mock, m) = available(0).await;
    let shown = || m.state().detail_shown;
    for (section, expected) in [
        (ManageSection::Services, true),
        (ManageSection::Cron, true),
        (ManageSection::Security, true),
        (ManageSection::Certs, true),
        (ManageSection::Logs, false),
        (ManageSection::Firewall, false),
    ] {
        m.select_section(section);
        assert_eq!(shown(), expected, "{section:?}");
    }
    m.inner.state.lock().unwrap().sites = None;
    m.select_section(ManageSection::Sites);
    assert!(!shown());
    m.refresh(false).wait().await;
    assert!(shown());
    m.inner.state.lock().unwrap().page.stats.pane.visible = true;
    assert!(!shown());
    m.inner.state.lock().unwrap().page.stats.pane.visible = false;
    let mut data = mock.sites(SHOWCASE_HOSTS[0]);
    data.sites.clear();
    mock.set_sites(SHOWCASE_HOSTS[0], data);
    m.sites().await.unwrap();
    assert!(!shown());
}

#[tokio::test(start_paused = true)]
async fn service_logs_open_the_last_hour_of_the_unit() {
    crate::testing::set_clock(1_795_932_120_000);
    let (_app, _, m) = available(0).await;
    m.refresh(false).wait().await;
    let rows = m.service_rows(0, 200).rows;
    let unit = |name: &str| rows.iter().find(|r| r.unit == name).unwrap();
    m.show_service_logs(unit("nginx.service"));
    m.set_journal_filter(JournalInterval::Today, m.log_state().filter);
    m.query_journal(false).wait().await;
    let old = m.log_state();
    assert!(old.journal_count > 0);
    m.select_section(ManageSection::Services);
    m.show_service_logs(unit("ssh.service"));
    let logs = m.log_state();
    assert_eq!(m.state().section, ManageSection::Logs);
    assert!(!logs.files_mode && logs.interval == JournalInterval::Hour);
    assert_eq!((logs.filter.scope, logs.filter.unit.as_deref()), (ManageScope::System, Some("ssh.service")));
    assert!(logs.journal_count == 0 && !logs.earlier && logs.version != old.version);
    assert_ne!(logs.journal_revision, old.journal_revision);
}
