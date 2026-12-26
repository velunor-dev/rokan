use super::*;
use crate::activity::ActivityKind;
use crate::app::App;
use crate::backend::mock::{MockBackend, MockScenario, SHOWCASE_HOSTS, method};
use crate::monitor::Watched;
use crate::testing::{make, settle, until};
use rokan_core::ssh::Line;
use std::sync::Arc;

pub(super) async fn available(index: usize) -> (Arc<App>, Arc<MockBackend>, Arc<ManageModel>) {
    let result = setup(index, false).await;
    until("agent", || result.2.state().status == ManageStatus::Available).await;
    result
}

async fn setup(index: usize, monitor: bool) -> (Arc<App>, Arc<MockBackend>, Arc<ManageModel>) {
    let (app, mock, model, _) = recorded(index, monitor).await;
    (app, mock, model)
}

async fn recorded(index: usize, monitor: bool) -> (Arc<App>, Arc<MockBackend>, Arc<ManageModel>, Arc<crate::testing::Recorder>) {
    let (app, mock, rec) = make(MockScenario::Management).await;
    app.hosts().reload().await.unwrap();
    let host = SHOWCASE_HOSTS[index];
    if !monitor {
        app.monitor().set_enabled(false).await.unwrap();
    }
    app.monitor().sessions(1, [(host, Watched { token: 1, line: Line(1) })].into());
    let model = app.manage();
    model.watch(host.to_string());
    (app, mock, model, rec)
}

async fn later(what: &str, done: impl Fn() -> bool) {
    for _ in 0..60 {
        if done() {
            return;
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    panic!("{what}");
}
fn hold(mock: &MockBackend, nth: u32) -> crate::backend::mock::Gate {
    let sent = mock.calls().iter().filter(|c| c.starts_with(method::MANAGE)).count() as u32;
    mock.gate_after(method::MANAGE, sent + nth)
}

impl ManageModel {
    async fn sites(&self) -> Result<SitesView, ManageFailure> {
        self.refresh_sites().await?.ok_or_else(ManageFailure::unavailable)?;
        Ok(self.site_list())
    }
    async fn certs(&self) -> Result<CertView, ManageFailure> {
        self.refresh_certs(self.access()?).await?.ok_or_else(ManageFailure::unavailable)
    }
    fn site_list(&self) -> SitesView {
        self.sites_pane(0).list.unwrap()
    }
    fn cert_list(&self) -> CertView {
        self.certs_pane(0).list.unwrap()
    }
    fn follow_log(&self, path: &str, offset: u64, identity: String) {
        let request = ManageRequest::LogFollow {
            path: path.into(),
            offset: Some(offset),
            identity: Some(identity),
        };
        self.follow(Stream::Log, request).unwrap();
    }
    fn working(&self) -> bool {
        !self.inner.state.lock().unwrap().work.is_empty()
    }
}

#[test]
fn default_log_skips_binary_files_in_list_order() {
    let file = |name: &str| LogFile {
        path: name.into(),
        size: 42,
        modified: 0,
        readable: true,
        compressed: false,
    };
    let mut files = [
        "DiagnosticMessages/2026.12.08.asl",
        "a.gz",
        "a.bz2",
        "a.xz",
        "a.zst",
        "a.journal",
        "a.db",
        "wtmp",
        "btmp",
        "lastlog",
        "faillog",
        "wtmp.1",
        "old/btmp.15",
        "lastlog.2",
        "faillog.0",
    ]
    .map(file)
    .to_vec();
    assert!(default_logs(&files).is_empty());
    files.push(LogFile {
        readable: false,
        ..file("private.log")
    });
    files.push(LogFile {
        compressed: true,
        ..file("archive")
    });
    files.extend([file("nginx/error.log"), file("system.log")]);
    assert_eq!(default_logs(&files), ["nginx/error.log", "system.log"]);
    assert_eq!(default_logs(&[file("wtmp.log")]), ["wtmp.log"]);
    assert!(default_logs(&[]).is_empty());
}

fn probes(mock: &MockBackend) -> usize {
    mock.calls().iter().filter(|s| s.starts_with(method::AGENT_PROBE)).count()
}

#[tokio::test(start_paused = true)]
async fn manage_uses_monitor_agent_state() {
    let (app, mock, model) = setup(0, true).await;
    advance_monitor().await;
    assert_eq!(model.state().status, ManageStatus::Available);
    assert_eq!(probes(&mock), 1);
    assert_eq!(model.state().name, "prod-web-01");
    let gate = mock.gate_after(method::MANAGE, 1);
    let clone = model.clone();
    let pending = tokio::spawn(async move { clone.log_list().await });
    gate.entered().await;
    model.watch(SHOWCASE_HOSTS[4].to_string());
    gate.release();
    assert!(pending.await.unwrap().is_err());
    model.watch(SHOWCASE_HOSTS[0].to_string());
    app.monitor().sessions(2, Default::default());
    assert_eq!(model.state().status, ManageStatus::Disconnected);
    assert!(model.services(ManageScope::System).await.is_err());
}

async fn advance_monitor() {
    for _ in 0..8 {
        tokio::time::advance(std::time::Duration::from_secs(1)).await;
        for _ in 0..15 {
            tokio::task::yield_now().await;
        }
    }
}

#[tokio::test(start_paused = true)]
async fn old_agent_reports_needs_update() {
    let (_app, mock, model) = setup(2, false).await;
    until("old agent", || model.state().status == ManageStatus::NeedsUpdate).await;
    assert!(model.services(ManageScope::System).await.is_err());
    assert_eq!(probes(&mock), 2);
    assert!(!mock.calls().iter().any(|s| s.starts_with(method::MANAGE)));
    let (_app, _, old) = setup(2, true).await;
    advance_monitor().await;
    assert_eq!(old.state().status, ManageStatus::NeedsUpdate);
    let (_app, _, exec_only) = setup(3, true).await;
    advance_monitor().await;
    assert_eq!(exec_only.state().status, ManageStatus::Unsupported);
    for (i, status) in [(1, ManageStatus::NotInstalled), (3, ManageStatus::Unsupported)] {
        let (_app, _, model) = setup(i, false).await;
        until("agent state", || model.state().status == status).await;
    }
}

#[tokio::test(start_paused = true)]
async fn service_and_log_reads_are_silent_and_failed_writes_redact_diagnostics() {
    let (app, _, model) = available(0).await;
    let system = model.services(ManageScope::System).await.unwrap().services;
    assert_eq!(system.len(), 12);
    assert_eq!(model.services(ManageScope::User).await.unwrap().services.len(), 2);
    assert_eq!(system.iter().filter(|s| s.active == "failed").count(), 1);
    let d = model.service_detail(ManageScope::System, "nginx.service".into()).await.unwrap();
    assert_eq!(d.main_pid, Some(1184));

    let detail = model.service_detail(ManageScope::System, "ssh.service".into()).await.unwrap();
    assert!(!detail.command.is_empty());
    assert_eq!(detail.started, Some(1795396320));
    let failed = model.service_detail(ManageScope::System, "fail2ban.service".into()).await.unwrap();
    let message = failed.recent_error.as_ref().unwrap();
    assert!(message.message.contains("Permission denied"));

    let table = model.cron_read(CronSource::User).await.unwrap();
    assert_eq!(table.entries.len(), 4);
    assert_eq!(model.log_list().await.unwrap().files.len(), 3);
    let schedule = model.cron_list().await.unwrap();
    assert_eq!(schedule.timers[0].timers.len(), 4);
    assert!(schedule.groups[1].error.is_none());
    assert_eq!(schedule.timers[0].timers[0].next, Some(1795968000));
    let path = "nginx/error.log".to_owned();
    let result = model.log_read(path.clone(), None, 8).await.unwrap();
    assert_eq!(result.range.bytes.len(), 8);
    assert_eq!(model.log_search(path.clone(), "upstream".into()).await.unwrap().lines.len(), 2);
    model.follow_log(&path, result.range.offset + 8, result.range.identity);
    until("log chunk", || matches!(model.take_follow().first(), Some(FollowUpdate::File { range }) if range.offset==result.range.offset+8 && range.bytes.ends_with(b"recovered\n"))).await;
    let filter = JournalFilter {
        scope: ManageScope::System,
        unit: Some("nginx.service".into()),
        keyword: None,
        priority: None,
        since: None,
        until: None,
    };
    assert!(!model.journal_query(filter.clone(), None).await.unwrap().page.entries.is_empty());
    model.follow(Stream::Log, ManageRequest::JournalFollow { filter }).unwrap();
    until("journal chunk", || matches!(model.take_follow().first(), Some(FollowUpdate::Journal { .. }))).await;
    assert!(app.activity().state().entries.is_empty());
    model
        .service_action(ManageScope::System, "fail2ban.service".into(), ServiceAction::Start)
        .await
        .unwrap();

    let err = model
        .service_action(ManageScope::System, "nginx.service".into(), ServiceAction::Restart)
        .await
        .unwrap_err();
    assert!(matches!(err, ManageFailure::Failed {message} if message == "Permission denied"));
    let entries = app.activity().state().entries;
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].kind, ActivityKind::ManagementFailed);
    assert!(entries[0].alert);
    assert!(entries[0].text.contains("nginx.service") && entries[0].text.contains(&crate::i18n::t("manage-restart")));
    assert!(entries[1].text.contains("fail2ban.service"));
    assert_eq!(entries[0].detail, crate::i18n::t("ui-manage-failed"));
    assert!(!entries[0].detail.contains("Permission denied"));
    assert_eq!(entries[1].kind, ActivityKind::ManagementDone);
    app.set_password(None, "local fixture".into()).await.unwrap();
    app.lock().await;
    assert!(model.state().connection.is_empty());
    assert!(model.log_list().await.is_err());
}

#[tokio::test(start_paused = true)]
async fn system_cron_files_can_be_edited_and_restored() {
    let (_app, _, model) = available(0).await;
    let source = CronSource::File("app-cleanup".into());
    let table = model.cron_read(source.clone()).await.unwrap();
    let before = table.content.clone();
    model.cron_save(table, CronEdit::Pause { line: 0, paused: true }).await.unwrap();
    assert_ne!(model.cron_read(source.clone()).await.unwrap().content, before);
    let backups = model.cron_backups(source.clone()).await.unwrap();
    model.cron_rollback(source.clone(), backups[0].id.clone()).await.unwrap();
    assert_eq!(model.cron_read(source).await.unwrap().content, before);
}

#[test]
fn ssh_service_stop_flags_disconnect_warning() {
    for unit in ["ssh.service", "sshd.service"] {
        assert!(disconnect_warning(ManageScope::System, unit, ServiceAction::Stop));
        assert!(!disconnect_warning(ManageScope::System, unit, ServiceAction::Start));
    }
    assert!(!disconnect_warning(ManageScope::System, "nginx.service", ServiceAction::Stop));
}

#[tokio::test(start_paused = true)]
async fn cron_preview_and_validation_preserve_the_table_before_edit_and_rollback() {
    let (app, mock, model) = available(0).await;
    let t = model.cron_read(CronSource::User).await.unwrap();

    let preview = |expression: &str| model.preview_on(model.access().unwrap(), expression.into());
    assert_eq!(preview("*/15 * * * *").await.unwrap(), t.entries[0].next_runs);
    assert!(preview("@reboot").await.unwrap().is_empty());
    for expression in ["0 0 * 13 *", "* *\n* * *"] {
        assert!(matches!(preview(expression).await, Err(ManageFailure::Invalid { .. })));
    }
    assert_eq!(model.cron_read(CronSource::User).await.unwrap().digest, t.digest);
    assert!(app.activity().state().entries.is_empty());
    let mut table = t.clone();
    for comment in ["0 1 * * * backup", "Daily jobs", "note"] {
        let prefix = format!("  #   {comment}  \n");
        table.content = format!("{prefix}@daily current\n");
        table.entries[0].comment = comment.into();
        let line = table.entries[0].line;
        assert_eq!(cron::edit(&table, CronEdit::Delete { line }).unwrap(), prefix, "delete beside {comment}");
        let update = CronEdit::Upsert {
            line: Some(line),
            expression: "@daily".into(),
            command: "changed".into(),
            comment: comment.into(),
            user: None,
        };
        assert_eq!(cron::edit(&table, update).unwrap(), format!("{prefix}@daily changed\n"));
    }
    assert_eq!(model.cron_backups(CronSource::User).await.unwrap().len(), 5);
    let before = mock.calls();
    for (command, comment) in [("a\n@daily injected", ""), ("ok", "x\r\n@daily injected"), ("ok", "x\ry")] {
        let edit = CronEdit::Upsert {
            line: None,
            expression: "@daily".into(),
            command: command.into(),
            comment: comment.into(),
            user: None,
        };
        assert!(matches!(model.cron_save(t.clone(), edit).await, Err(ManageFailure::Invalid { .. })));
    }
    assert_eq!(mock.calls(), before);
    let line = t.entries[0].line;
    model.cron_save(t.clone(), CronEdit::Pause { line, paused: true }).await.unwrap();
    let saved = model.cron_read(CronSource::User).await.unwrap();
    assert!(saved.content.contains("#rokan-paused# */15"));
    let backups = model.cron_backups(CronSource::User).await.unwrap();
    model.cron_rollback(CronSource::User, backups[0].id.clone()).await.unwrap();
    let current = model.cron_read(CronSource::User).await.unwrap();
    assert_eq!(current.content, t.content);
    let other = SHOWCASE_HOSTS[4];
    app.monitor().sessions(2, [(other, Watched { token: 2, line: Line(2) })].into());
    model.watch(other.to_string());
    until("second host", || model.state().status == ManageStatus::Available).await;
    assert!(!model.cron_read(CronSource::Root).await.unwrap().entries.is_empty());
    let before = mock.calls();
    assert!(model.cron_save(current, CronEdit::Delete { line }).await.is_err());
    assert_eq!(mock.calls(), before);
    model.unwatch();
    assert!(model.access().is_err());
}

#[tokio::test(start_paused = true)]
async fn cron_activity_names_source_and_reports_a_conflict() {
    let (app, _, model) = available(0).await;
    let table = model.cron_read(CronSource::File("app-cleanup".into())).await.unwrap();
    model.cron_save(table.clone(), CronEdit::Pause { line: 0, paused: true }).await.unwrap();
    assert!(model.cron_save(table, CronEdit::Delete { line: 0 }).await.is_err());
    let entry = app.activity().state().entries.remove(0);
    assert!(entry.text.contains("/etc/cron.d/app-cleanup"));
    assert_eq!(entry.detail, crate::i18n::t("manage-conflict"));
    assert!(!entry.text.contains("find") && !entry.detail.contains("sudo"));
}

#[tokio::test(start_paused = true)]
async fn missing_user_runtime_is_scoped_to_user_services() {
    let (_app, _, model) = available(4).await;
    assert!(!model.services(ManageScope::System).await.unwrap().services.is_empty());
    assert_eq!(
        model.services(ManageScope::User).await.unwrap_err().to_string(),
        crate::i18n::t("manage-user-unavailable")
    );
}

#[test]
fn cron_expressions_round_trip_and_reflect_schedule_edits() {
    use CronFrequency::*;
    for (expression, frequency, zh, en) in [
        ("*/30 * * * *", Minutes, "每 30 分钟", "Every 30 minutes"),
        ("5 */1 * * *", Hours, "每小时第 5 分", "5 minutes past every hour"),
        ("0 */2 * * *", Hours, "每 2 小时第 0 分", "Every 2 hours on the hour"),
        ("0 3 * * *", Daily, "每天 03:00", "Daily at 03:00"),
        ("0 9 * * 1-5", Weekly, "每周一至周五 09:00", "Mon–Fri at 09:00"),
        ("0 9 * * 1,3,5", Weekly, "每周一、三、五 09:00", "Mon, Wed, Fri at 09:00"),
        ("0 3 1 * *", Monthly, "每月 1 日 03:00", "Day 1 of every month at 03:00"),
        ("@reboot", Reboot, "开机时", "At startup"),
        ("@hourly", Hours, "每小时第 0 分", "Every hour on the hour"),
        ("@daily", Daily, "每天 00:00", "Daily at 00:00"),
        ("@weekly", Weekly, "每周日 00:00", "Sun at 00:00"),
        ("@monthly", Monthly, "每月 1 日 00:00", "Day 1 of every month at 00:00"),
        ("@yearly", Yearly, "每年 1 月 1 日 00:00", "January 1 at 00:00 every year"),
    ] {
        let schedule = parse_cron(expression.into());
        assert_eq!(schedule.frequency, frequency, "{expression}");
        assert_eq!(schedule.summary("zh-Hans"), zh);
        assert_eq!(schedule.summary("en"), en);
        assert_eq!(cron_expression(schedule), expression);
    }

    for expression in [
        "@other",
        "0 9 * * MON",
        "0 9 1 * 1",
        "0 9 * * 5-1",
        "0 9 * * 8",
        "0 24 * * *",
        "60 4 * * *",
        "*/0 * * * *",
        "0 3 32 * *",
        "5 4 * 2 *",
        "0 1 * * * extra",
    ] {
        let schedule = parse_cron(expression.into());
        assert_eq!(schedule.frequency, CronFrequency::Custom, "{expression}");
        assert!(schedule.summary("en").is_empty());
        assert_eq!(cron_expression(schedule), expression);
    }

    let mut weekly = parse_cron("0 9 * * 1-5,7".into());
    assert_eq!(weekly.weekdays, [1, 2, 3, 4, 5, 0]);
    weekly.weekdays = vec![2, 4];
    weekly.minute = 15;
    assert_eq!(cron_expression(weekly), "15 9 * * 2,4");
    let mut hourly = parse_cron("@hourly".into());
    hourly.every = 3;
    hourly.minute = 7;
    assert_eq!(cron_expression(hourly), "7 */3 * * *");
}

#[test]
fn cron_range_diagnostics_identify_the_rejected_field() {
    use super::schedule::range_error;
    assert_eq!(
        range_error("*/15 * * 13 *", "zh-Hans").unwrap(),
        "第 4 段（月）的取值范围为 1–12，当前值为 13。"
    );
    assert!(range_error("0 1,2 1 * 1-8", "en").unwrap().contains("0–7"));
    assert!(range_error("*/0 * * * *", "zh-Hans").unwrap().contains("第 1 段"));
    assert!(range_error("0 12-4 * * *", "en").unwrap().contains("Field 2"));
    assert!(range_error("0 0 * * FRI-MON", "en").unwrap().contains("Field 5"));
    assert!(range_error("*/15 23 31 JAN 7", "en").is_none());
}

#[test]
fn systemd_calendars_read_as_plain_text() {
    let summary = |expression: &str| super::schedule::calendar_summary(expression, "zh-Hans");
    assert_eq!(summary("daily"), "每天 00:00");
    assert_eq!(summary("weekly"), "每周一 00:00");
    assert_eq!(summary("*-*-* 6,18:00"), "每天 06:00、18:00");
    assert_eq!(summary("*-*-* 00,12:00:00"), "每天 00:00、12:00");
    assert_eq!(summary("Mon..Fri *-*-* 09:00"), "");
    assert_eq!(summary("*-*-* 03:00:30"), "");
}

#[tokio::test(start_paused = true)]
async fn manage_snapshot_reports_mac() {
    crate::i18n::tests::assert_complete(&crate::i18n::Text::new("manage-mac-unsupported"));
    for monitored in [true, false] {
        let (_app, _, model) = setup(12, monitored).await;
        advance_monitor().await;
        assert_eq!(model.state().system, ManageSystem::Mac);
        assert_eq!(model.state().status, ManageStatus::NotInstalled);
    }
}

#[tokio::test(start_paused = true)]
async fn windows_manages_services_only() {
    let (app, mock, _) = make(MockScenario::Management).await;
    app.hosts().reload().await.unwrap();
    let host = SHOWCASE_HOSTS[0];
    mock.set_windows(host, true);
    app.monitor().set_enabled(false).await.unwrap();
    app.monitor().sessions(1, [(host, Watched { token: 1, line: Line(1) })].into());
    let model = app.manage();
    model.watch(host.to_string());
    until("agent", || model.state().status == ManageStatus::Available).await;
    for section in [ManageSection::Cron, ManageSection::Logs, ManageSection::Plugins] {
        model.select_section(section);
    }
    for periodic in [false, true] {
        model.refresh(periodic).wait().await;
    }
    let state = model.state();
    assert_eq!((state.system, state.section), (ManageSystem::Windows, ManageSection::Services));
    assert_eq!((state.sections, state.detail_shown), (vec![ManageSection::Services], false));
    assert_eq!((state.issue, state.user_issue), (None, None));
    let rows = model.service_rows(0, 10).rows;
    assert_eq!(rows.iter().map(|row| row.unit.as_str()).collect::<Vec<_>>(), ["Spooler", "sshd", "wuauserv"]);
    for action in [ServiceAction::Start, ServiceAction::Stop] {
        model.request_service(rows[0].clone(), action).wait().await;
    }
    model.select_service(rows[0].clone()).wait().await;
    model.show_service_logs(&rows[0]);
    model.show_nginx();
    model.refresh_plugins().wait().await;
    model.relabel();
    settle(&app).await;
    let pane = model.service_state();
    assert_eq!((pane.selected, pane.detail, pane.pending), (None, None, None));
    let asked = mock
        .calls()
        .into_iter()
        .filter(|call| call.starts_with("manage") || call.starts_with("ssh_link"));
    let asked: std::collections::BTreeSet<_> = asked.collect();
    assert_eq!(
        asked.into_iter().collect::<Vec<_>>(),
        [format!("{} {host} manage.service_list", method::MANAGE)]
    );
    assert_eq!(model.state().section, ManageSection::Services);
}

#[tokio::test(start_paused = true)]
async fn empty_state_matches_probe_without_monitoring() {
    let (app, _, _) = make(MockScenario::Showcase).await;
    app.hosts().reload().await.unwrap();
    app.monitor().set_enabled(false).await.unwrap();
    let manage = app.manage();
    for (index, action) in [(12, "Install agent"), (14, "Authorize this account"), (16, "Open terminal")] {
        let host = SHOWCASE_HOSTS[index];
        manage.watch(host.to_string());
        assert_eq!(manage.state().empty.unwrap().action, "Connect");
        app.monitor().sessions(index as u64, [(host, Watched { token: 1, line: Line(1) })].into());
        advance_monitor().await;
        let empty = manage.state().empty.unwrap();
        assert_eq!(empty.action, action);
        if index == 16 {
            assert!(empty.detail.contains("systemd"));
        } else {
            assert!(empty.detail.contains("root"));
        }
    }
}

async fn firewall_host(index: usize) -> (Arc<App>, Arc<MockBackend>, Arc<ManageModel>) {
    let (app, mock, model) = setup(index, false).await;
    until("firewall", || model.state().status == ManageStatus::Available).await;
    (app, mock, model)
}

fn firewall_calls(mock: &MockBackend) -> Vec<String> {
    mock.calls()
        .iter()
        .filter_map(|s| s.split_whitespace().last()?.strip_prefix("manage.guarded_").map(String::from))
        .collect()
}

fn tcp_rule(port: u16) -> Rule {
    Rule {
        direction: Direction::In,
        action: RuleAction::Allow,
        ports: vec![PortRange { from: port, to: port }],
        protocol: Some(RuleProtocol::Tcp),
        source: None,
        label: None,
        comment: None,
    }
}

fn add_rule() -> FirewallChange {
    FirewallChange::Add {
        rule: tcp_rule(8443),
        first: true,
    }
}

#[tokio::test(start_paused = true)]
async fn firewall_rules_and_confirmed_edits_on_ufw_and_firewalld() {
    let (_app, mock, model) = firewall_host(0).await;
    let view = model.firewall().await.unwrap();
    assert_eq!(view.kind, Some(FirewallKind::Ufw));
    assert_eq!(view.entries.len(), 8);
    assert_eq!(view.ssh_port, Some(22));
    assert!(matches!(&view.entries[1], FirewallEntry::Rule { rule, current: true, sole: true, .. } if rule == &tcp_rule(22)));
    assert!(!view.can_allow_ssh);

    assert_eq!(model.firewall_apply(add_rule(), false).await.unwrap(), FirewallOutcome::Applied);
    assert_eq!(firewall_calls(&mock), ["apply", "confirm"]);
    let view = model.firewall().await.unwrap();
    assert!(view.pending.is_none());
    assert!(matches!(&view.entries[0], FirewallEntry::Rule { rule, .. } if rule == &tcp_rule(8443)));
    model
        .firewall_apply(
            FirewallChange::Replace {
                old: tcp_rule(8443),
                new: tcp_rule(9443),
                first: false,
            },
            false,
        )
        .await
        .unwrap();
    assert!(matches!(model.firewall().await.unwrap().entries.last(), Some(FirewallEntry::Rule { rule, .. }) if rule == &tcp_rule(9443)));
    model.firewall_apply(FirewallChange::Disable, false).await.unwrap();
    assert!(!model.firewall().await.unwrap().enabled);
    model.firewall_apply(FirewallChange::Enable { allow_ssh: false }, false).await.unwrap();
    assert!(model.firewall().await.unwrap().enabled);
    let (_app, _, model) = firewall_host(4).await;
    let view = model.firewall().await.unwrap();
    assert_eq!(view.kind, Some(FirewallKind::Firewalld));
    assert_eq!(view.zone.as_deref(), Some("public"));
    assert_eq!(view.other_zones, ["docker"]);
    assert_eq!(view.entries.len(), 7);
    assert!(matches!(
        view.entries[0],
        FirewallEntry::Rule {
            current: false,
            sole: false,
            ..
        }
    ));
    assert_eq!(view.forwards.len(), 2);
    model.firewall_apply(FirewallChange::Disable, false).await.unwrap();
    let disabled = model.firewall().await.unwrap();
    assert!(!disabled.enabled && !disabled.can_allow_ssh && disabled.entries.is_empty());
    model.firewall_apply(FirewallChange::Enable { allow_ssh: false }, false).await.unwrap();
    assert_eq!(model.firewall().await.unwrap().entries.len(), 7);
}

#[tokio::test(start_paused = true)]
async fn firewall_retries_before_confirm_or_revert() {
    for (reachable, step, outcome) in [
        (true, "confirm", FirewallOutcome::Applied),
        (false, "revert", FirewallOutcome::Reverted { other_changes: false }),
    ] {
        let (_app, mock, model) = firewall_host(0).await;
        mock.set_reachable(SHOWCASE_HOSTS[0], vec![false, reachable]);
        let start = tokio::time::Instant::now();
        assert_eq!(model.firewall_apply(add_rule(), false).await.unwrap(), outcome, "{step}");
        assert!(start.elapsed() >= Duration::from_secs(3));
        assert_eq!(firewall_calls(&mock), ["apply", step]);
        assert_eq!(mock.calls().iter().filter(|v| v.starts_with("reachable")).count(), 2);
        if !reachable {
            assert_eq!(model.firewall().await.unwrap().entries.len(), 8);
        }
    }
}

#[tokio::test(start_paused = true)]
async fn confirm_failure_is_not_applied() {
    let (app, mock, model) = firewall_host(4).await;
    mock.fail_firewall(SHOWCASE_HOSTS[4], wire::ManageError::Failed { message: "permanent".into() });
    let err = model.firewall_apply(add_rule(), false).await.unwrap_err();
    assert!(matches!(err, ManageFailure::Diagnostic { message, detail, .. } if !message.contains("permanent") && detail=="permanent"));
    assert_eq!(firewall_calls(&mock), ["apply", "confirm"]);
    assert_eq!(model.firewall().await.unwrap().entries.len(), 7);
    assert!(app.monitor().uninstall_agent(SHOWCASE_HOSTS[4].to_string(), false).await.is_ok());
}

#[tokio::test(start_paused = true)]
async fn ssh_lockout_requires_force_then_reverts_or_confirms_based_on_reachability() {
    let (_app, mock, model) = firewall_host(0).await;

    let change = FirewallChange::Delete { rule: tcp_rule(22) };

    let err = model.firewall_apply(change.clone(), false).await.unwrap_err();
    assert!(matches!(err, ManageFailure::Lockout { message } if message.contains("22")));
    assert_eq!(firewall_calls(&mock), ["apply"]);
    assert!(!mock.calls().iter().any(|v| v.starts_with("reachable")));
    mock.set_reachable(SHOWCASE_HOSTS[0], vec![false, false]);
    assert_eq!(
        model.firewall_apply(change.clone(), true).await.unwrap(),
        FirewallOutcome::Reverted { other_changes: false }
    );
    assert_eq!(model.firewall_apply(change, true).await.unwrap(), FirewallOutcome::Applied);
    assert_eq!(
        firewall_calls(&mock),
        ["apply", "apply", "revert", "apply", "confirm"],
        "lockout, unreachable, reachable"
    );
    assert_eq!(model.firewall().await.unwrap().entries.len(), 7);
}

#[tokio::test(start_paused = true)]
async fn revert_failure_is_not_reported_as_reverted() {
    let (app, mock, model) = firewall_host(0).await;
    mock.set_reachable(SHOWCASE_HOSTS[0], vec![false, false]);
    mock.fail_firewall(SHOWCASE_HOSTS[0], wire::ManageError::RevertFailed { message: "reload".into() });
    let err = model.firewall_apply(add_rule(), false).await.unwrap_err();
    assert!(matches!(err, ManageFailure::Diagnostic { message, detail, .. } if !message.contains("reload") && detail=="reload"));
    let last = model.firewall().await.unwrap().last.unwrap();
    assert!(matches!(last.kind, LastKind::RevertFailed { .. }));
    tokio::time::advance(Duration::from_secs(61)).await;
    assert!(app.monitor().uninstall_agent(SHOWCASE_HOSTS[0].to_string(), false).await.is_err());
    assert!(matches!(
        model.firewall_revert(last.id).await.unwrap(),
        FirewallOutcome::Reverted { other_changes: true }
    ));
    assert!(
        app.activity().state().entries[0]
            .text
            .contains(&firewall::summary(&add_rule(), &crate::i18n::current()))
    );
    assert_eq!(model.firewall().await.unwrap().entries.len(), 8);
}

#[tokio::test(start_paused = true)]
async fn apply_stops_when_the_line_changes() {
    let (app, mock, model) = firewall_host(0).await;
    let gate = mock.gate_after("reachable", 1);
    let pending = tokio::spawn(async move { model.firewall_apply(add_rule(), false).await });
    gate.entered().await;
    let host = SHOWCASE_HOSTS[0];
    assert!(app.monitor().uninstall_agent(host.to_string(), false).await.is_err());
    app.monitor().sessions(2, [(host, Watched { token: 2, line: Line(2) })].into());
    gate.release();
    assert!(pending.await.unwrap().is_err());
    assert_eq!(firewall_calls(&mock), ["apply"]);
    assert!(!mock.calls().iter().any(|v| v.starts_with(method::AGENT_UNINSTALL)));
}

#[test]
fn summary_texts() {
    let deny = Rule {
        direction: Direction::In,
        action: RuleAction::Deny,
        ports: vec![],
        protocol: None,
        source: Some("203.0.113.0/24".into()),
        label: None,
        comment: None,
    };
    let db = Rule {
        source: Some("10.0.0.0/8".into()),
        ..tcp_rule(5432)
    };
    for (change, expected) in [
        (
            FirewallChange::Add {
                rule: deny.clone(),
                first: true,
            },
            "拒绝 · 来源 203.0.113.0/24",
        ),
        (FirewallChange::Delete { rule: db.clone() }, "允许 · 5432/TCP · 来源 10.0.0.0/8"),
        (
            FirewallChange::Replace {
                old: deny,
                new: db,
                first: false,
            },
            "拒绝 · 来源 203.0.113.0/24 → 允许 · 5432/TCP · 来源 10.0.0.0/8",
        ),
        (FirewallChange::Enable { allow_ssh: true }, "启用防火墙"),
        (FirewallChange::Disable, "停用防火墙"),
    ] {
        assert_eq!(firewall::summary(&change, "zh-Hans"), expected);
    }
}

#[tokio::test(start_paused = true)]
async fn can_allow_ssh_rules() {
    let (_app, mock, model) = firewall_host(0).await;
    model.firewall_apply(FirewallChange::Disable, false).await.unwrap();
    mock.edit_firewall(SHOWCASE_HOSTS[0], |s| {
        s.entries.retain(|e| !matches!(e, FirewallEntry::Rule { current: true, .. }))
    });
    assert!(!model.firewall().await.unwrap().can_allow_ssh);
    mock.edit_firewall(SHOWCASE_HOSTS[0], |s| s.entries.retain(|e| !matches!(e, FirewallEntry::Raw { .. })));
    assert!(model.firewall().await.unwrap().can_allow_ssh);
    let (_app, mock, model) = firewall_host(0).await;
    mock.set_ssh_link(SHOWCASE_HOSTS[0], None);
    mock.edit_firewall(SHOWCASE_HOSTS[0], |s| {
        s.entries.clear();
        s.enabled = false;
    });
    let view = model.firewall().await.unwrap();
    assert_eq!(view.ssh_port, None);
    assert!(!view.can_allow_ssh);
    model.firewall().await.unwrap();
    assert_eq!(mock.calls().iter().filter(|v| v.starts_with("ssh_link")).count(), 1);
}

#[tokio::test(start_paused = true)]
async fn only_firewall_changes_record_activity() {
    let (app, mock, model) = firewall_host(0).await;

    model.firewall().await.unwrap();
    assert!(app.activity().state().entries.is_empty());
    model.firewall_apply(add_rule(), false).await.unwrap();
    let entries = app.activity().state().entries;
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].kind, ActivityKind::ManagementDone);
    assert!(entries[0].text.contains(&firewall::summary(&add_rule(), &crate::i18n::current())));
    mock.set_reachable(SHOWCASE_HOSTS[0], vec![false, false]);
    model.firewall_apply(FirewallChange::Disable, false).await.unwrap();
    let entries = app.activity().state().entries;
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].kind, ActivityKind::ManagementFailed);
    assert_eq!(entries[0].detail, crate::i18n::t("manage-firewall-reverted"));
}

mod cert {
    use super::*;
    use crate::testing::set_clock;
    use std::time::Duration;
    const DAY: u64 = 86400;
    const NOW: u64 = 1_800_000_000;

    pub(super) async fn ready(index: usize) -> (Arc<App>, Arc<MockBackend>, Arc<ManageModel>) {
        set_clock(NOW * 1000);
        available(index).await
    }

    #[test]
    fn status_boundaries() {
        use CertStatus::*;
        use certs::cert_status;
        for (total, left, status) in [
            (90, 23, Ok),
            (90, 22, Soon),
            (90, 8, Soon),
            (90, 7, Urgent),
            (365, 31, Ok),
            (365, 30, Soon),
            (365, 7, Urgent),
            (6, 2, Ok),
            (6, 1, Soon),
        ] {
            assert_eq!(cert_status(0, total * DAY, (total - left) * DAY), (status, left as i64));
        }
        assert_eq!(cert_status(0, 6 * DAY, 6 * DAY - 14 * 3600), (Urgent, 0));
        assert_eq!(cert_status(0, NOW, NOW + 1), (Expired, 0));
        assert_eq!(cert_status(0, NOW, NOW + 3 * DAY + 1), (Expired, -3));
        assert_eq!(cert_status(NOW + 1, NOW + DAY, NOW), (NotYet, 1));
        assert_eq!(cert_status(10, 10, 1).0, Expired);
        assert_eq!(cert_status(10, 9, 1).0, Expired);
    }

    #[tokio::test(start_paused = true)]
    async fn certs_sort_by_expiry_and_flag_hooks_or_standalone_renewals() {
        let (_app, mock, model) = ready(0).await;
        mock.edit_certs(SHOWCASE_HOSTS[0], |list| list.certs.reverse());
        let view = model.certs().await.unwrap();
        assert_eq!(view.attention, 2);
        assert_eq!(view.certbot.as_deref(), Some("2.11.0"));
        assert_eq!(view.certs.iter().map(|c| c.days).collect::<Vec<_>>(), [-3, 9, 62, 71, 218]);
        assert!(view.certs[1].certbot.is_none());
        assert_eq!(view.certs[2].names, ["example.com", "www.example.com", "static.example.com"]);
        assert_eq!(view.certs[2].sites.len(), 3);
        assert!(!view.certs[2].hooks_note);

        mock.edit_certs(SHOWCASE_HOSTS[0], |list| {
            let mut bots = list.certs.iter_mut().filter_map(|c| c.certbot.as_mut());
            bots.next().unwrap().hooks = true;
            bots.next().unwrap().authenticator = "standalone".into();
        });
        assert_eq!(
            model.certs().await.unwrap().certs.iter().filter(|c| c.hooks_note).count(),
            2,
            "hook and standalone warnings"
        );
        model.cert_renew("example.com".into(), RenewMode::Test).await.unwrap();
    }

    pub(super) async fn follow(model: &ManageModel) -> Vec<RenewChunk> {
        model.watch_job(Stream::Renewal, true);
        let mut chunks = vec![];
        loop {
            for update in model.take_follow() {
                match update {
                    FollowUpdate::Renew { chunk, .. } => chunks.push(chunk),
                    FollowUpdate::Ended => return chunks,
                    other => panic!("{other:?}"),
                }
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
            assert!(crate::monitor::now() / 1000 < NOW + 10);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn reload_failure_makes_the_activity_record_a_failure() {
        let (app, mock, model) = ready(0).await;
        mock.fail_reload(SHOWCASE_HOSTS[0], "bad config");
        model.cert_renew("example.com".into(), RenewMode::Force).await.unwrap();
        follow(&model).await;
        let entry = app.activity().state().entries.remove(0);
        assert_eq!(entry.kind, ActivityKind::ManagementFailed);
        assert!(entry.detail.contains("nginx") && entry.detail.contains("bad config"));
    }

    #[test]
    fn reload_result_texts() {
        for (reload, expected) in [
            (Reload::Done, "nginx 已重新加载，站点开始使用新证书。"),
            (Reload::NotRunning, "nginx 未运行，下次启动时使用新证书。"),
            (
                Reload::Failed { message: "bad config".into() },
                "nginx 重新加载失败：bad config。站点仍在使用旧证书，请检查 nginx 配置后在「服务」中重新加载。",
            ),
        ] {
            assert_eq!(certs::reload_text(&reload).render("zh-Hans"), expected);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn renew_follow_delivers_output_then_done() {
        let (_app, _, model) = ready(0).await;
        assert_eq!(follow(&model).await, [RenewChunk::Idle]);
        model.cert_renew("example.com".into(), RenewMode::Force).await.unwrap();
        let chunks = follow(&model).await;
        assert!(matches!(chunks.first(), Some(RenewChunk::Started { .. })));
        assert!(matches!(&chunks[1], RenewChunk::Output { text } if text.contains("Saving debug log")));
        assert!(matches!(
            chunks.last(),
            Some(RenewChunk::Done {
                outcome: RenewOutcome::Renewed,
                reload: Some(Reload::Done),
                ..
            })
        ));
        for (mode, expected) in [(RenewMode::Normal, RenewOutcome::NotDue), (RenewMode::Test, RenewOutcome::Passed)] {
            model.cert_renew("example.com".into(), mode).await.unwrap();
            let done = follow(&model).await.pop().unwrap();
            assert!(matches!(done, RenewChunk::Done {outcome, reload:None, ..} if outcome==expected));
            assert_eq!(certs::renew_result(done, None).lines().count(), 1);
        }
    }

    fn checks(mock: &MockBackend) -> usize {
        mock.calls().iter().filter(|s| s.ends_with("manage.cert_list")).count()
    }

    #[tokio::test(start_paused = true)]
    async fn renewal_clears_attention_despite_unreadable_files() {
        let (app, mock, model) = ready(4).await;

        let view = model.certs().await.unwrap();
        assert_eq!(view.unreadable[0].path, "/etc/nginx/ssl/legacy.pem");
        assert_eq!(view.unreadable[0].problem, CertProblem::NotCertificate);
        assert!(matches!(view.nginx, NginxRead::Failed { line: 14, .. }));
        assert_eq!(view.attention, 1);
        assert_eq!(app.cert_alerts().len(), 1);
        model.cert_renew("shop.example.com".into(), RenewMode::Normal).await.unwrap();
        assert!(app.activity().state().entries.is_empty());
        follow(&model).await;
        assert_eq!(checks(&mock), 2);
        assert!(app.cert_alerts().is_empty());
        let entries = app.activity().state().entries;
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].kind, ActivityKind::ManagementDone);
        assert!(entries[0].text.contains("shop.example.com"));
        assert_eq!(model.cert_list().attention, 0);
        follow(&model).await;
        assert_eq!(app.activity().state().entries.len(), 1);
        for count in [2, 3] {
            model.cert_renew("shop.example.com".into(), RenewMode::Test).await.unwrap();
            follow(&model).await;
            assert_eq!(app.activity().state().entries.len(), count);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn interrupted_renewal_is_not_idle() {
        let (app, _, model) = ready(0).await;
        model.cert_renew("example.com".into(), RenewMode::Force).await.unwrap();
        model.watch_job(Stream::Renewal, true);
        until("renewal started", || {
            matches!(
                model.take_follow().first(),
                Some(FollowUpdate::Renew {
                    chunk: RenewChunk::Started { .. },
                    ..
                })
            )
        })
        .await;
        app.monitor().sessions(2, Default::default());
        tokio::time::advance(Duration::from_secs(1)).await;
        assert!(model.take_follow().is_empty());
        assert!(app.activity().state().entries.is_empty());
        tokio::time::advance(Duration::from_secs(2)).await;
        app.monitor().sessions(3, [(SHOWCASE_HOSTS[0], Watched { token: 2, line: Line(2) })].into());
        tokio::time::advance(Duration::from_secs(1)).await;
        until("reconnected agent", || model.state().status == ManageStatus::Available).await;
        assert!(matches!(
            follow(&model).await.last(),
            Some(RenewChunk::Done {
                outcome: RenewOutcome::Renewed,
                ..
            })
        ));
    }

    #[tokio::test(start_paused = true)]
    async fn unavailable_view_is_not_idle() {
        let (_app, mock, model) = ready(0).await;
        mock.fail_next(method::MANAGE, crate::backend::BackendError::Unavailable);
        model.watch_job(Stream::Renewal, true);
        until("view error", || {
            let updates = model.take_follow();
            if updates.is_empty() {
                return false;
            }
            assert!(matches!(updates.first(), Some(FollowUpdate::Lost { .. })), "{updates:?}");
            true
        })
        .await;
    }

    #[tokio::test(start_paused = true)]
    async fn refresh_error_travels_with_completed_renewal() {
        let (_app, mock, model) = ready(0).await;
        model.certs().await.unwrap();
        model.cert_renew("example.com".into(), RenewMode::Force).await.unwrap();
        model.watch_job(Stream::Renewal, true);
        until("started", || !model.take_follow().is_empty()).await;
        mock.fail_next(method::MANAGE, crate::backend::BackendError::Unavailable);
        tokio::time::advance(Duration::from_secs(3)).await;
        until("done", || {
            model.take_follow().iter().any(|update| {
                if let FollowUpdate::Renew {
                    chunk: RenewChunk::Done { .. },
                    refreshed,
                    refresh_error,
                } = update
                {
                    assert!(refreshed.is_none() && refresh_error.is_some());
                    return true;
                }
                false
            })
        })
        .await;
    }

    #[tokio::test(start_paused = true)]
    async fn retry_incomplete_daily_check() {
        let (app, mock, _) = ready(0).await;
        mock.fail_next(method::MANAGE, crate::backend::BackendError::Unavailable);
        app.check_certs().await;
        assert!(app.cert_alerts().is_empty());
        set_clock((NOW + 61) * 1000);
        app.check_certs().await;
        assert_eq!(app.cert_alerts().len(), 2);
    }

    #[tokio::test(start_paused = true)]
    async fn renew_busy_is_reported() {
        let (_app, _, model) = ready(0).await;
        model.cert_renew("example.com".into(), RenewMode::Normal).await.unwrap();
        let err = model.cert_renew("example.com".into(), RenewMode::Force).await.unwrap_err();
        assert_eq!(err.to_string(), crate::i18n::t("manage-busy"));
    }

    #[tokio::test(start_paused = true)]
    async fn watch_checks_each_available_host_once_a_day() {
        let (app, mock, _) = ready(0).await;
        mock.edit_certs(SHOWCASE_HOSTS[4], |list| {
            list.unreadable.clear();
            list.nginx = NginxRead::Read;
        });
        app.monitor()
            .sessions(2, [0, 4].map(|i| (SHOWCASE_HOSTS[i], Watched { token: 1, line: Line(1) })).into());
        tokio::time::advance(Duration::from_secs(60)).await;
        until("first daily check", || checks(&mock) == 1).await;
        until("second probe", || {
            matches!(app.monitor().management(SHOWCASE_HOSTS[4]), Some((_, Some(ManageStatus::Available))))
        })
        .await;
        app.check_certs().await;
        assert_eq!(checks(&mock), 2);
        set_clock((NOW + DAY) * 1000);
        app.check_certs().await;
        assert_eq!(checks(&mock), 2);
        set_clock((NOW + DAY + 60) * 1000);
        app.check_certs().await;
        assert_eq!(checks(&mock), 4);
    }

    #[tokio::test(start_paused = true)]
    async fn watch_skips_unavailable_and_locked() {
        let (app, mock, model) = setup(1, false).await;
        until("probe", || model.state().status != ManageStatus::Checking).await;
        app.check_certs().await;
        assert_eq!(checks(&mock), 0);
        app.set_password(None, "local fixture".into()).await.unwrap();
        app.lock().await;
        app.check_certs().await;
        assert_eq!(checks(&mock), 0);
        assert!(app.cert_alerts().is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn alerts_survive_partial_scans_and_replacements_until_resolved() {
        let (app, mock, model) = ready(0).await;
        app.check_certs().await;
        let first = app.cert_alerts();
        assert_eq!(first.len(), 2);

        let mut saved = None;
        mock.edit_certs(SHOWCASE_HOSTS[0], |list| {
            saved = Some(list.clone());
            list.certs.clear();
            list.unreadable.push(("missing".into(), CertProblem::NotCertificate));
        });
        model.certs().await.unwrap();
        assert_eq!(first, app.cert_alerts(), "unreadable certificate");
        mock.edit_certs(SHOWCASE_HOSTS[0], |list| {
            list.unreadable.clear();
            list.nginx = NginxRead::Failed {
                file: "nginx.conf".into(),
                line: 1,
                problem: NginxProblem::Syntax,
            };
        });
        model.certs().await.unwrap();
        assert_eq!(first, app.cert_alerts(), "invalid nginx config");
        mock.edit_certs(SHOWCASE_HOSTS[0], |list| *list = saved.unwrap());
        model.certs().await.unwrap();
        assert_eq!(first, app.cert_alerts());
        mock.edit_certs(SHOWCASE_HOSTS[0], |l| {
            for c in &mut l.certs {
                c.fingerprint = "replacement".into();
            }
        });
        model.certs().await.unwrap();
        assert_eq!(first, app.cert_alerts());
        mock.edit_certs(SHOWCASE_HOSTS[0], |l| {
            l.certs.retain(|c| c.names[0] != "old.example.net");
            for c in &mut l.certs {
                c.not_before = NOW;
                c.not_after = NOW + DAY * 90;
            }
        });
        model.certs().await.unwrap();
        assert!(app.cert_alerts().is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn late_refresh_cannot_restore_a_cleared_alert() {
        let (app, mock, model) = ready(0).await;
        let gate = mock.gate_after(method::MANAGE, 1);
        let pending = tokio::spawn({
            let model = model.clone();
            async move { model.certs().await }
        });
        gate.entered().await;
        mock.edit_certs(SHOWCASE_HOSTS[0], |list| list.certs.clear());
        model.certs().await.unwrap();
        gate.release();
        assert!(pending.await.unwrap().is_err());
        assert!(app.cert_alerts().is_empty());
        assert!(model.cert_list().certs.is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn alert_again_on_upgrade() {
        let (app, _, model) = ready(0).await;
        let serial = || app.cert_alerts().into_iter().find(|a| a.id.ends_with("-api.example.com")).unwrap().serial;
        model.certs().await.unwrap();
        let soon = serial();
        set_clock((NOW + 3 * DAY) * 1000);
        model.certs().await.unwrap();
        let urgent = serial();
        assert!(urgent > soon);
        set_clock((NOW + 10 * DAY) * 1000);
        model.certs().await.unwrap();
        assert!(serial() > urgent);
    }

    #[tokio::test(start_paused = true)]
    async fn alert_details_survive_disconnect() {
        let (app, mock, _) = ready(0).await;
        app.check_certs().await;
        app.monitor().sessions(2, Default::default());
        set_clock((NOW + DAY) * 1000);
        app.check_certs().await;
        assert_eq!(checks(&mock), 1);
        assert_eq!(app.cert_alerts().len(), 2);
        let host = SHOWCASE_HOSTS[0].to_string();
        for (domain, body) in [
            ("api.example.com", "「api.example.com」的证书将在 9 天后到期。"),
            ("old.example.net", "「old.example.net」的证书已过期。"),
        ] {
            let id = format!("cert-{host}-{domain}");
            let a = app.cert_alerts().into_iter().find(|a| a.id == id).unwrap();
            assert_eq!(a.connection, host);
            assert_eq!(a.title, "prod-web-01");
            assert_eq!(
                crate::cert_watch::alert_body(domain, if domain.starts_with("api") { CertStatus::Soon } else { CertStatus::Expired }, 9).render("zh-Hans"),
                body
            );
        }
    }

    #[tokio::test(start_paused = true)]
    async fn turning_the_setting_off_clears_and_stops() {
        let (app, mock, model) = ready(0).await;
        app.check_certs().await;
        assert_eq!(app.cert_alerts().len(), 2);
        let diff = || app.notice_diff(crate::app::NoticeSource::Cert, false);
        let notices = diff().post;
        let mut ids = Vec::new();
        for (notice, alert) in notices.iter().zip(app.cert_alerts()) {
            assert_eq!(
                (&notice.id, notice.serial, &notice.title, &notice.body),
                (&alert.id, alert.serial, &alert.title, &alert.body)
            );
            assert!(notice.subtitle.is_empty());
            ids.push(alert.id);
        }
        assert_eq!(ids.len(), 2);
        ids.sort();
        app.settings().set_cert_notice(false).await.unwrap();
        assert!(app.cert_alerts().is_empty());
        assert_eq!(diff().withdraw, ids);
        set_clock((NOW + DAY) * 1000);
        app.check_certs().await;
        assert_eq!(checks(&mock), 1);
        assert_eq!(model.certs().await.unwrap().attention, 2);
        assert!(app.cert_alerts().is_empty());
    }
}

#[test]
fn management_sentences_and_runtime_warning() {
    for lang in ["en", "zh-Hans", "ja", "ko", "ru"] {
        for key in [
            "manage-firewall-invalid",
            "manage-cert-exit",
            "manage-cert-failed",
            "manage-cert-timeout",
            "ui-fw-firewalld-disable-detail",
        ] {
            let text = Text::new(key).arg("code", crate::i18n::Arg::Num(1)).render(lang);
            assert!(text.ends_with(['.', '。']), "{lang}: {text}");
        }
    }
}

mod site_tests {
    use super::*;
    use rokan_core::collect::sites::{CertFault, NginxStatus, Pending, Selinux, SiteFault};

    #[tokio::test(start_paused = true)]
    async fn sites_cover_running_absent_and_read_only_hosts() {
        let (_app, _, model) = firewall_host(0).await;
        let view = model.sites().await.unwrap();
        assert_eq!(view.sites.len(), 4);
        assert!(view.running && view.permissions.form);
        let proxy = view.sites.iter().find(|s| s.kind == Some(SiteType::Proxy)).unwrap();
        assert_eq!(proxy.ports, "80, 443");
        assert_eq!(proxy.type_text, crate::i18n::t("manage-site-proxy"));
        assert_eq!(proxy.days, Some(9));
        assert_eq!(proxy.cert_status, Some(CertStatus::Soon));
        assert_eq!(model.site_list().sites.len(), 4);
        let (_absent_app, _, absent) = firewall_host(4).await;
        assert!(matches!(absent.sites().await.unwrap().state, SitesState::Absent { installable: true }));
        absent.package(Package::Nginx, PackageAction::Install).await.unwrap();
        absent.watch_job(Stream::Package, true);
        let collected = std::cell::RefCell::new(Vec::new());
        until("installation", || {
            let mut updates = collected.borrow_mut();
            updates.extend(absent.take_follow());
            matches!(updates.last(), Some(FollowUpdate::Ended))
        })
        .await;
        let updates = collected.into_inner();
        assert!(updates.iter().any(|u| matches!(
            u,
            FollowUpdate::Install {
                chunk: InstallChunk::Done { started: true, .. }
            }
        )));
        assert!(absent.sites().await.unwrap().running);
        let (_ro_app, _, read_only) = firewall_host(5).await;
        let view = read_only.sites().await.unwrap();
        assert!(!view.permissions.form);
        assert!(matches!(view.state,SitesState::Unmanaged{reason} if reason.contains("/usr/local/nginx")));
    }

    #[tokio::test(start_paused = true)]
    async fn notices_and_recovery() {
        let (_app, mock, model) = firewall_host(0).await;
        let host = SHOWCASE_HOSTS[0];
        let mut overview = mock.sites(host);
        overview.directory = None;
        overview.status = NginxStatus::Stopped;
        overview.pending = Pending::RestoreFailed { message: "file".into() };
        overview.selinux = Selinux::Blocked;
        overview.broken = Some("diagnostic".into());
        overview.read = NginxRead::Failed {
            file: "shop".into(),
            line: 41,
            problem: NginxProblem::Syntax,
        };
        mock.set_sites(host, overview);
        let view = model.sites().await.unwrap();
        assert!(!view.permissions.files && !view.permissions.form && !view.running);
        assert_eq!(view.notices.len(), 6);
        assert!(
            view.notices
                .iter()
                .any(|n| n.kind == SiteNoticeKind::ReadIncomplete && n.detail.as_deref() == Some("shop"))
        );
        assert!(
            view.notices
                .iter()
                .any(|n| n.kind == SiteNoticeKind::Broken && n.detail.as_deref() == Some("diagnostic"))
        );
        model.site_restore().await.unwrap();
        let view = model.sites().await.unwrap();
        assert!(view.permissions.files && !view.permissions.form);
        assert!(view.notices.iter().any(|n| n.kind == SiteNoticeKind::Restored));
        model.selinux_allow().await.unwrap();
        assert!(!model.sites().await.unwrap().notices.iter().any(|n| n.kind == SiteNoticeKind::Selinux));
        let mut overview = mock.sites(host);
        overview.include = IncludeState::Manual {
            line: "include".into(),
            reason: IncludeManual::NoHttpBlock,
        };
        mock.set_sites(host, overview);
        let reason = ("reason", crate::i18n::Arg::Str(crate::i18n::t("ui-include-no-http")));
        assert_eq!(model.sites().await.unwrap().include_text, Some(crate::i18n::tf("ui-include-manual", &[reason])));
    }

    #[tokio::test(start_paused = true)]
    async fn site_writes_use_safe_activity_and_advisory_firewall_checks() {
        let (app, mock, model) = firewall_host(0).await;
        let host = SHOWCASE_HOSTS[0];
        let detail = model.site("api.example.com".into()).await.unwrap();
        let mut site = detail.settings;
        assert!(draft::issues(&site, rokan_core::collect::sites::SitePart::All).is_empty());
        let mut bad = site.clone();
        bad.https.as_mut().unwrap().port = 80;
        bad.domains.clear();
        bad.proxies[0].target.clear();
        let fields: Vec<_> = draft::issues(&bad, rokan_core::collect::sites::SitePart::All)
            .into_iter()
            .map(|issue| issue.field)
            .collect();
        assert_eq!(fields, [SiteField::Domains, SiteField::Https, SiteField::ProxyTarget { row: 0 }]);
        site.users.push(SiteUser {
            name: "ops".into(),
            password: Some("SENTINEL-ACCESS".to_string().into()),
        });
        mock.edit_firewall(host, |f| {
            f.entries = vec![FirewallEntry::Rule {
                rule: tcp_rule(80),
                current: false,
                sole: false,
                listener: None,
            }]
        });
        let result = model.site_save(site.clone(), Some(detail.revision)).await.unwrap();
        assert_eq!(result.closed_ports, [443]);
        let entries = app.activity().state().entries;
        assert_eq!(entries.len(), 1);
        assert!(entries[0].text.contains(&site.name));
        assert_eq!(entries[0].detail, result.message);
        assert!(model.site(site.name.clone()).await.unwrap().settings.users[0].password.is_none());
        mock.edit_firewall(host, |f| f.enabled = false);
        let result = model.site_save(site.clone(), result.revision).await.unwrap();
        assert!(result.closed_ports.is_empty());
        mock.fail_site(
            host,
            wire::ManageError::Rejected {
                output: "SENTINEL-NGINX-LINE".into(),
            },
        );
        let error = model.site_save(site, result.revision).await.unwrap_err();
        assert!(matches!(error,ManageFailure::Diagnostic{detail,..} if detail=="SENTINEL-NGINX-LINE"));
        let entries = app.activity().state().entries;
        assert_eq!(entries[0].kind, ActivityKind::ManagementFailed);
        assert!(entries.iter().all(|e| !e.text.contains("SENTINEL") && !e.detail.contains("SENTINEL")));
    }

    #[tokio::test(start_paused = true)]
    async fn changes_files_and_uploads_round_trip() {
        let (app, mock, model) = firewall_host(0).await;
        let host = SHOWCASE_HOSTS[0];
        let site = model.site("old.example.net".into()).await.unwrap();
        let name = site.settings.name;
        let r = model.site_change(name.clone(), site.revision, SiteChange::Enable).await.unwrap();
        assert!(model.site(name.clone()).await.unwrap().enabled);
        assert!(matches!(
            model.site_change(name.clone(), site.revision, SiteChange::Disable).await,
            Err(ManageFailure::Conflict { .. })
        ));
        model.site_change(name, r.revision.unwrap(), SiteChange::Delete { root: false }).await.unwrap();
        let file = model.sites().await.unwrap().sites.into_iter().find(|s| s.name.is_none()).unwrap().file;
        let old = model.site_file(file.clone()).await.unwrap();
        model
            .site_file_write(file.clone(), old.digest, FileChange::Save { content: "server {}".into() })
            .await
            .unwrap();
        let edited = model.site_file(file.clone()).await.unwrap();
        assert_eq!(edited.content, "server {}");
        model
            .site_file_write(
                file.clone(),
                edited.digest,
                FileChange::Restore {
                    backup: edited.backups[0].id.clone(),
                },
            )
            .await
            .unwrap();
        assert_eq!(model.site_file(file).await.unwrap().content, old.content);
        let uploaded = model.cert_upload(None, "chain".into(), "SENTINEL-PRIVATE".into(), false).await.unwrap();
        assert!(!mock.site_debug(host).contains("SENTINEL-PRIVATE"));
        let cert = model
            .certs()
            .await
            .unwrap()
            .certs
            .into_iter()
            .find(|c| c.origin == Some(CertOrigin::Uploaded) && c.used_by.is_empty())
            .unwrap();
        assert!(cert.can_bind);
        assert!(app.activity().state().entries[0].text.contains(&cert.names[0]));
        let Some(CertRef::Rokan { id }) = cert.binding else { panic!() };
        assert_eq!(id, uploaded.id);
        assert_eq!(model.cert_uploaded_at(id.clone()).await, None);
        assert_eq!(model.cert_uploaded_at("unknown".into()).await, None);
        model.cert_delete(id).await.unwrap();
        assert!(app.activity().state().entries[0].text.contains(&cert.names[0]));
    }

    #[tokio::test(start_paused = true)]
    async fn renewal_keeps_the_same_binding() {
        let (_app, _, model) = cert::ready(4).await;
        let old = model
            .certs()
            .await
            .unwrap()
            .certs
            .into_iter()
            .find(|c| c.names[0] == "shop.example.com")
            .unwrap();
        model.cert_renew("shop.example.com".into(), RenewMode::Normal).await.unwrap();
        cert::follow(&model).await;
        let new = model.cert_list().certs.into_iter().find(|c| c.binding == old.binding).unwrap();
        assert_ne!(old.fingerprint, new.fingerprint);
        assert!(matches!(new.binding, Some(CertRef::Certbot { .. })));
    }

    #[test]
    fn bilingual_faults() {
        use SiteFault::*;
        let value = || "sample".to_string();
        let check = |text: Text| {
            crate::i18n::tests::assert_complete(&text);
            assert_ne!(text.render("en"), text.render("zh-Hans"), "{}", text.id);
        };
        for fault in [
            Name,
            NameTaken,
            Domains,
            Domain { value: value() },
            DomainTaken {
                domain: value(),
                port: 80,
                site: value(),
            },
            Listen,
            Port { port: 0 },
            PortBusy { port: 80, process: value() },
            Proxies,
            Path { value: value() },
            PathRepeated { value: value() },
            Target { value: value() },
            Root,
            RootMissing,
            Index,
            Redirect,
            User { value: value() },
            UserPassword { value: value() },
            NoWorkerGroup,
            OriginUnsupported,
            BanNeedsLimit,
            OriginRange { value: value() },
            Limit,
            Custom,
            Cert,
            NoDirectory,
            TooMany,
        ] {
            let (field, text) = errors::site_fault(&fault);
            check(text);
            assert!(matches!(ManageFailure::agent(wire::ManageError::Site{fault}),ManageFailure::Site{issue} if issue.field==field));
        }
        use CertFault::*;
        for fault in [
            Chain,
            Order,
            NotYetValid,
            Expired,
            Key,
            KeyEncrypted,
            KeyKind,
            Mismatch,
            Uncovered { domains: vec![value()] },
        ] {
            check(errors::cert_fault(&fault));
        }
        use wire::ManageError as E;
        for e in [
            E::Rejected { output: value() },
            E::Broken { output: value() },
            E::ReloadFailed { message: value() },
            E::SiteCommand { output: value() },
            E::RevertFailed { message: value() },
            E::InUse { sites: vec![value()] },
            E::InUse { sites: vec![] },
        ] {
            check(errors::site_error(&e).unwrap());
        }
    }
}

mod issuance {
    use super::*;
    use crate::backend::Backend;
    #[test]
    fn every_issue_error_has_local_text() {
        use IssueFault::*;
        for reason in [
            Probe {
                domain: "example.org".into(),
                status: Some(404),
                body: "".into(),
            },
            WildcardNeedsDns,
            RateLimited { next: 10 },
            Authorization { detail: "detail".into() },
            DnsTimeout,
            CaUnreachable,
            CaResponse,
            OrderTimeout,
            Aborted,
            Busy,
            Restarted,
            Storage,
            Deployment,
        ] {
            let text = errors::issue_text(&reason);
            assert!(!text.is_empty() && !text.starts_with("manage-"));
        }
    }
    fn request() -> IssueRequest {
        IssueRequest {
            domains: vec!["example.org".into(), "*.example.org".into()],
            dns: Some(DnsMode::Manual),
            email: None,
            staging: false,
            renew: None,
            site: None,
        }
    }
    #[tokio::test(start_paused = true)]
    async fn duplicate_dns_frame_then_changed_batch_aborts_and_cleans_once() {
        let (app, mock, model) = available(0).await;
        mock.pending_dns();
        let mut req = request();
        let secret = mock
            .platform_secrets()
            .await
            .unwrap()
            .into_iter()
            .find(|(s, _)| s.platform == rokan_core::platform_secrets::Platform::Cloudflare)
            .unwrap()
            .0
            .id;
        req.dns = Some(DnsMode::Cloudflare {
            secret: secret.to_string(),
            variable: String::new(),
        });
        model.cert_issue(req).await.unwrap();
        model.watch_job(Stream::Order, true);
        until("created", || {
            model.take_follow().iter().any(|v| {
                matches!(
                    v,
                    FollowUpdate::Issue {
                        state: IssueState::WaitingDns { .. },
                        ..
                    }
                )
            })
        })
        .await;
        let count = || app.activity().state().entries.len();
        let before = count();
        mock.replay_dns(SHOWCASE_HOSTS[0], false);
        for _ in 0..50 {
            tokio::task::yield_now().await;
        }
        assert_eq!(count(), before);
        mock.replay_dns(SHOWCASE_HOSTS[0], true);
        until("aborted", || model.take_follow().iter().any(|v| matches!(v, FollowUpdate::Failed { .. }))).await;
        assert!(mock.calls().iter().any(|s| s.ends_with("manage.cert_issue_continue")));
        assert_eq!(count(), before + 2);
    }
    #[tokio::test(start_paused = true)]
    async fn wrong_record_aborts_and_never_creates() {
        let (_app, mock, model) = available(0).await;
        mock.wrong_dns(SHOWCASE_HOSTS[0]);
        model.cert_issue(request()).await.unwrap();
        model.watch_job(Stream::Order, true);
        until("mismatch", || model.take_follow().iter().any(|v| matches!(v, FollowUpdate::Failed { .. }))).await;
        assert!(mock.calls().iter().any(|s| s.ends_with("manage.cert_issue_continue")));
        assert!(model.inner.core.settings.dns_renewals().is_empty());
    }
    #[tokio::test(start_paused = true)]
    async fn manual_wait_can_continue_and_deletion_invalidates_renewal() {
        let (app, mock, model) = available(0).await;
        let id = model.cert_issue(request()).await.unwrap();
        model.watch_job(Stream::Order, true);
        until("two TXT", || {
            model
                .take_follow()
                .iter()
                .any(|v| matches!(v,FollowUpdate::Issue{state:IssueState::WaitingDns{records,..},..} if records.len()==2))
        })
        .await;
        let records = vec!["example-0", "example-1"]
            .into_iter()
            .map(|v| DnsRecord {
                name: "_acme-challenge.example.org".into(),
                value: v.into(),
            })
            .collect::<Vec<_>>();
        mock.pending_dns();
        let start = tokio::time::Instant::now();
        for _ in 0..2 {
            let mut check = std::pin::pin!(model.dns_check(records.clone()));
            std::thread::scope(|scope| {
                scope
                    .spawn(|| {
                        let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
                        assert!(check.as_mut().poll(&mut cx).is_pending());
                    })
                    .join()
                    .unwrap();
            });
            assert_eq!(check.await.unwrap(), DnsCheck::Pending);
        }
        assert!(start.elapsed() >= Duration::from_secs(600));
        model.cert_issue_continue(id, false).await.unwrap();
        until("saved", || !model.inner.core.settings.dns_renewals().is_empty()).await;
        let cert = model.inner.core.settings.dns_renewals()[0].cert.clone();
        let list = model.certs().await.unwrap();
        assert!(list.certs.iter().any(|c| c.dns == Some(DnsMode::Manual)));
        mock.edit_certs(SHOWCASE_HOSTS[0], |list| {
            let c = list.certs.iter_mut().find(|c| c.rokan.as_ref().is_some_and(|r| r.id == cert)).unwrap();
            c.not_before = 100;
            c.not_after = 190;
        });
        model.check_dns(SHOWCASE_HOSTS[0], Line(1), 185).await;
        assert!(app.cert_alerts().iter().any(|a| a.body.contains("example.org")));
        assert_eq!(mock.calls().iter().filter(|s| s.ends_with("manage.cert_issue")).count(), 1);
        model.cert_delete(cert).await.unwrap();
        assert!(model.inner.core.settings.dns_renewals().is_empty());
    }
    #[tokio::test(start_paused = true)]
    async fn dns_renewals_survive_local_save_retry_until_names_change() {
        for fail_save in [false, true] {
            let (_app, mock, model) = available(0).await;
            let id = model.cert_issue(request()).await.unwrap();
            model.watch_job(Stream::Order, true);
            until("records", || {
                model.take_follow().iter().any(|u| {
                    matches!(
                        u,
                        FollowUpdate::Issue {
                            state: IssueState::WaitingDns { .. },
                            ..
                        }
                    )
                })
            })
            .await;
            if fail_save {
                mock.fail_next(method::SAVE_SETTINGS, crate::backend::BackendError::Unavailable);
            }
            model.cert_issue_continue(id, false).await.unwrap();
            until("done", || {
                model.take_follow().iter().any(|u| {
                    matches!(
                        u,
                        FollowUpdate::Issue {
                            state: IssueState::Done { .. },
                            ..
                        }
                    )
                })
            })
            .await;
            if fail_save {
                let list = model.certs().await.unwrap();
                assert_eq!(list.unsaved.len(), 1);
                model.retry_dns_save(list.unsaved[0].clone()).await.unwrap();
                assert!(model.certs().await.unwrap().unsaved.is_empty());
                assert_eq!(mock.calls().iter().filter(|s| s.ends_with("manage.cert_issue")).count(), 1);
            }
            assert_eq!(model.inner.core.settings.dns_renewals().len(), 1, "save failure: {fail_save}");
            mock.edit_certs(SHOWCASE_HOSTS[0], |l| {
                let cert = l.certs.iter_mut().find(|c| c.rokan.as_ref().is_some_and(|r| r.issued.is_some())).unwrap();
                cert.dns_names = Some(vec!["other.org".into()]);
            });
            assert!(model.certs().await.unwrap().certs.iter().all(|c| c.dns.is_none()));
            assert!(model.inner.core.settings.dns_renewals().is_empty());
        }
    }

    #[tokio::test(start_paused = true)]
    async fn renew_only_unlocked_due_cloudflare_even_without_notices() {
        let (app, mock, model) = available(0).await;
        app.settings().set_cert_notice(false).await.unwrap();
        let mut req = request();
        let id = mock
            .platform_secrets()
            .await
            .unwrap()
            .into_iter()
            .find(|(s, _)| s.platform == rokan_core::platform_secrets::Platform::Cloudflare)
            .unwrap()
            .0
            .id;
        req.dns = Some(DnsMode::Cloudflare {
            secret: id.to_string(),
            variable: "".into(),
        });
        model.cert_issue(req).await.unwrap();
        model.watch_job(Stream::Order, true);
        until("finished", || {
            model.take_follow().iter().any(|u| {
                matches!(
                    u,
                    FollowUpdate::Issue {
                        state: IssueState::Done { .. },
                        ..
                    }
                )
            })
        })
        .await;
        assert_eq!(model.inner.core.settings.dns_renewals().len(), 1);
        let host = SHOWCASE_HOSTS[0];
        let count = || mock.calls().iter().filter(|s| s.ends_with("manage.cert_issue")).count();
        mock.edit_certs(host, |l| {
            let cert = l.certs.iter_mut().find(|c| c.rokan.as_ref().is_some_and(|r| r.issued.is_some())).unwrap();
            cert.not_before = 100;
            cert.not_after = 190;
        });
        model.check_dns(host, Line(1), 160).await;
        assert_eq!(count(), 1);
        model.check_dns(host, Line(1), 161).await;
        assert_eq!(count(), 2);
        mock.edit_certs(host, |l| {
            let c = l.certs.iter().find(|c| c.rokan.as_ref().is_some_and(|r| r.issued.is_some())).unwrap();
            l.pending.push(PendingCert {
                cert: c.rokan.as_ref().unwrap().id.clone(),
                domains: c.names.clone(),
                deploy: DeployFault::Reload,
                validation: Validation::Dns,
            });
        });
        let list = model.certs().await.unwrap();
        let issued = list.certs.iter().find(|c| c.issued.is_some()).unwrap();
        assert!(issued.can_bind);
        mock.edit_certs(host, |l| {
            let cert = l.certs.iter_mut().find(|c| c.rokan.as_ref().is_some_and(|r| r.issued.is_some())).unwrap();
            cert.paths[0] = cert.paths[0].replace("/fullchain.pem", "/pending/fullchain.pem");
        });
        assert!(!model.certs().await.unwrap().certs.iter().find(|c| c.issued.is_some()).unwrap().can_bind);
        model.check_dns(host, Line(1), u64::MAX).await;
        assert!(mock.calls().iter().any(|s| s.ends_with("manage.cert_issue_deploy")));
        assert_eq!(count(), 2);
        app.set_password(None, "local fixture".into()).await.unwrap();
        app.lock().await;
        assert!(model.inner.core.unlocked().is_none());
        let before = mock.calls().len();
        model.check_dns(host, Line(1), u64::MAX).await;
        assert_eq!(mock.calls().len(), before);
        assert_eq!(count(), 2);
    }
}

#[tokio::test(start_paused = true)]
async fn security_saves_only_a_confirmed_port() {
    use crate::backend::Backend;
    for ok in [false, true] {
        let (_app, mock, model) = firewall_host(0).await;
        let id = SHOWCASE_HOSTS[0];
        let before = mock.connection(id).await.unwrap().unwrap().port;
        let mut settings = model.security().await.unwrap().ssh.unwrap().effective;
        settings.ports.push(2223);
        mock.set_reachable(id, vec![ok, ok]);
        let result = model
            .ssh_apply(
                SshChange {
                    settings,
                    open: vec![2223],
                    close: vec![],
                },
                None,
            )
            .await
            .unwrap();
        assert_eq!(matches!(result, SshOutcome::Applied { new_port: Some(2223), .. }), ok);
        assert_eq!(mock.connection(id).await.unwrap().unwrap().port, if ok { 2223 } else { before });
        assert_eq!(firewall_calls(&mock), ["apply", if ok { "confirm" } else { "revert" }]);
    }
}

#[test]
fn security_errors_are_specific() {
    use wire::{BanReason as B, ManageError as E, SettingLockout as L};
    for e in [
        E::SshSettingLockout { reason: L::Root },
        E::SshSettingLockout { reason: L::Password },
        E::SshSettingLockout { reason: L::Pubkey },
        E::RuntimeDiffers,
        E::SecurityRestoreFailed { message: "output".into() },
        E::SshOverridden {
            setting: "password".into(),
            files: vec!["first.conf".into()],
        },
        E::BanRefused { reason: B::Current },
        E::BanRefused { reason: B::Allowed },
    ] {
        let body = ManageReply::<()>::Error(e).encode().unwrap();
        let (failure, key) = decode::<()>(&body).unwrap_err();
        assert_ne!(key, "manage-unavailable");
        assert_ne!(failure.to_string(), ManageFailure::unavailable().to_string());
    }
}

#[tokio::test(start_paused = true)]
async fn security_writes_record_targets_without_login_details() {
    let (app, _, model) = firewall_host(0).await;
    let client = model.security_link().await.unwrap().client;
    assert!(matches!(model.security_ban(client.clone(), 1).await, Err(ManageFailure::Invalid { .. })));
    let peer = "2001:db8::5".to_string();
    model.security_allow(vec![client]).await.unwrap();
    model
        .security_jail(
            JailKind::Sshd,
            SiteBan {
                maxretry: 4,
                findtime: 120,
                bantime: 3600,
            },
            true,
        )
        .await
        .unwrap();
    model.security_ban(peer.clone(), 24).await.unwrap();
    assert_eq!(model.security_bans(None).await.unwrap().bans[0].address, peer);
    model.security_unban(peer.clone()).await.unwrap();
    assert_eq!(model.security_bans(None).await.unwrap().total, 0);
    model.package(Package::Fail2ban { epel: false }, PackageAction::Install).await.unwrap();
    model.watch_job(Stream::Package, true);
    until("fail2ban stream", || {
        model.take_follow().iter().any(|u| {
            matches!(
                u,
                FollowUpdate::Install {
                    chunk: InstallChunk::Started {
                        package: Package::Fail2ban { .. },
                        ..
                    }
                }
            )
        })
    })
    .await;
    let entries = app.activity().state().entries;
    for target in ["sshd", "fail2ban", &peer] {
        assert!(entries.iter().any(|e| e.text.contains(target)));
    }
}

#[test]
fn package_requests_encode() {
    for (action, word) in [
        (PackageAction::Install, "install"),
        (PackageAction::InstallWithUpgrade, "install_with_upgrade"),
        (PackageAction::Check, "check"),
        (PackageAction::Update, "update"),
    ] {
        let req = ManageRequest::Package {
            package: Package::Ufw,
            action,
            link: None,
        }
        .encode()
        .unwrap();
        assert_eq!(req.name(), "manage.package");
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&req.body()).unwrap(),
            serde_json::json!({"action":word,"package":"ufw","link":null})
        );
    }
    assert_eq!(ManageRequest::PackageView.encode().unwrap().name(), "manage.package_view");
}

async fn check_package(model: &ManageModel, package: Package) {
    model.package(package, PackageAction::Check).await.unwrap();
    model.watch_job(Stream::Package, true);
    until("package checked", || model.package_check(package).is_some()).await;
}

#[tokio::test(start_paused = true)]
async fn check_result_cached_per_host() {
    let (app, _, model) = firewall_host(0).await;
    let view = model.sites().await.unwrap();
    assert_eq!(view.nginx_source, Some(PackageSource::Official));
    assert_eq!(view.installer, Some(Installer::Apt));
    check_package(&model, Package::Nginx).await;
    let check = model.package_check(Package::Nginx).unwrap();
    assert_eq!(check.version.available.as_deref(), Some("1.30.9"));
    let watch = |seq, index| {
        let id = SHOWCASE_HOSTS[index];
        app.monitor().sessions(seq, [(id, Watched { token: seq, line: Line(seq) })].into());
        model.watch(id.to_string());
    };
    watch(2, 6);
    until("arch", || model.state().status == ManageStatus::Available).await;
    assert!(model.package_check(Package::Nginx).is_none());
    let view = model.sites().await.unwrap();
    assert!(matches!(view.include, IncludeState::Needed { .. }));
    assert_eq!(view.nginx_source, Some(PackageSource::System));
    assert_eq!(view.installer, Some(Installer::Pacman));
    assert_eq!(model.firewall().await.unwrap().kind, None);
    assert_eq!(model.security().await.unwrap().installer, Some(Installer::Pacman));
    assert!(model.nginx_include().await.unwrap().starts_with("/etc/nginx/rokan/backup/"));
    assert_eq!(model.sites().await.unwrap().include, IncludeState::Present);
    model.package(Package::Ufw, PackageAction::Install).await.unwrap();
    let fw = model.firewall().await.unwrap();
    assert_eq!(fw.kind, Some(FirewallKind::Ufw));
    assert!(!fw.enabled);
    check_package(&model, Package::Nginx).await;
    let current = model.package_check(Package::Nginx).unwrap();
    assert_eq!(
        current.version,
        PackageVersion {
            installed: None,
            available: None
        }
    );
    assert!(view.version.is_some());
    watch(3, 0);
    assert_eq!(model.package_check(Package::Nginx), Some(check));
}

#[tokio::test(start_paused = true)]
async fn package_cache_invalidated_on_acceptance_and_follow() {
    let (_app, _, model) = firewall_host(0).await;
    for package in [Package::Nginx, Package::Ufw] {
        check_package(&model, package).await;
    }
    model.package(Package::Ufw, PackageAction::Install).await.unwrap();
    assert!(model.package_check(Package::Ufw).is_none());
    assert!(model.package_check(Package::Nginx).is_some());
    model
        .inner
        .exchange::<()>(
            model.inner.access().unwrap(),
            ManageRequest::Package {
                package: Package::Ufw,
                action: PackageAction::Update,
                link: None,
            },
        )
        .await
        .unwrap();
    model.watch_job(Stream::Package, true);
    until("external update", || model.package_check(Package::Nginx).is_none()).await;
    check_package(&model, Package::Nginx).await;
    model.package(Package::Ufw, PackageAction::Update).await.unwrap();
    assert!(model.package_check(Package::Nginx).is_none());
}

#[tokio::test(start_paused = true)]
async fn package_activity_starts_and_finishes_once() {
    let (app, _, model) = firewall_host(6).await;
    model.firewall().await.unwrap();
    model.package(Package::Ufw, PackageAction::InstallWithUpgrade).await.unwrap();
    let entries = || {
        app.activity()
            .state()
            .entries
            .into_iter()
            .filter(|e| e.text.contains("ufw"))
            .collect::<Vec<_>>()
    };
    assert_eq!(entries().len(), 1);
    assert!(entries()[0].text.contains(&crate::i18n::t("manage-package-upgrade-install")));
    assert!(entries()[0].text.contains("已开始") || entries()[0].text.to_ascii_lowercase().contains("started"));
    for _ in 0..2 {
        model.watch_job(Stream::Package, true);
        until("done", || model.take_follow().iter().any(|u| matches!(u, FollowUpdate::Ended))).await;
        assert_eq!(entries().len(), 2);
        assert_eq!(entries()[0].kind, ActivityKind::ManagementDone);
    }
}

#[test]
fn package_other_failure_in_both_languages() {
    for (action, zh, en) in [
        (PackageAction::Install, "安装失败", "Installation failed"),
        (PackageAction::Check, "检查更新失败", "Could not check for updates"),
        (PackageAction::Update, "更新失败", "Update failed"),
    ] {
        let message = Text::new(follow::other_failure(action));
        assert!(message.render("zh-Hans").starts_with(zh));
        assert!(message.render("en").starts_with(en));
    }
}

#[tokio::test(start_paused = true)]
async fn package_failure_is_final_and_does_not_restore_checks() {
    let (app, mock, model) = firewall_host(6).await;
    model.sites().await.unwrap();
    check_package(&model, Package::Nginx).await;
    model.package(Package::Nginx, PackageAction::Update).await.unwrap();
    assert!(model.package_check(Package::Nginx).is_none());
    let start = app.activity().state().entries.remove(0);
    assert_eq!(start.kind, ActivityKind::ManagementStarted);
    assert!(start.text.contains(&crate::i18n::t("manage-package-upgrade")));
    mock.fail_package_result(SHOWCASE_HOSTS[6]);
    model.take_follow();
    for _ in 0..2 {
        model.watch_job(Stream::Package, true);
        until("failed update", || model.take_follow().iter().any(|u| matches!(u, FollowUpdate::Ended))).await;
        assert!(model.package_check(Package::Nginx).is_none());
        let entries = app.activity().state().entries;
        assert_eq!(entries[0].kind, ActivityKind::ManagementFailed);
        assert_eq!(entries[1].id, start.id);
    }
}

#[test]
fn site_stats_requests_encode() {
    use rokan_core::collect::stats::SiteStatsQuery;
    let site = Some("api.example.com".to_string());
    let check = |req: ManageRequest, name: &str, body: &str| {
        let wire = req.encode().unwrap();
        assert_eq!(wire.name(), name);
        assert_eq!(wire.body(), body.as_bytes());
    };
    check(
        ManageRequest::SiteStats {
            query: SiteStatsQuery {
                site: site.clone(),
                range: StatsRange::Last30,
            },
        },
        "manage.site_stats",
        r#"{"query":{"site":"api.example.com","range":"last30"}}"#,
    );
    check(
        ManageRequest::SiteStatsErrors { site, limit: 200 },
        "manage.site_stats_errors",
        r#"{"site":"api.example.com","limit":200}"#,
    );
    check(ManageRequest::SiteStatsSettings, "manage.site_stats_settings", "");
    check(
        ManageRequest::SiteStatsSettingsSave {
            settings: StatsSettings { retention_days: 7 },
        },
        "manage.site_stats_settings_save",
        r#"{"settings":{"retention_days":7}}"#,
    );
}

#[tokio::test(start_paused = true)]
async fn mock_showcase_has_stats() {
    for (scenario, index) in [(MockScenario::Showcase, 11), (MockScenario::Management, 0)] {
        let (app, _, _) = make(scenario).await;
        app.hosts().reload().await.unwrap();
        app.monitor().set_enabled(false).await.unwrap();
        let host = SHOWCASE_HOSTS[index];
        app.monitor().sessions(1, [(host, Watched { token: 1, line: Line(1) })].into());
        let model = app.manage();
        model.watch(host.to_string());
        until("agent", || model.state().status == ManageStatus::Available).await;
        let month = model.site_stats(None, StatsRange::Last30).await.unwrap();
        assert!(!month.hourly);
        assert_eq!(month.series.len(), 30);
        assert_eq!(month.series[0].label, month.from);
        assert_eq!(month.series[29].label, month.to);
        assert!(month.series.iter().all(|p| p.pv > 0));
        assert!(month.referrers.iter().any(|r| r.key == StatsKey::Direct));
        assert!(month.paths.iter().any(|r| r.key == StatsKey::Other));
        assert!(!month.spiders.is_empty() && !month.slow.is_empty());
        assert!(month.countries.len() >= 11 && month.countries.iter().any(|r| r.code.is_none()));
        let week = model.site_stats(None, StatsRange::Last7).await.unwrap();
        let today = model.site_stats(Some("api.example.com".into()), StatsRange::Today).await.unwrap();
        assert!((40_000..60_000).contains(&week.totals.pv));
        assert!((190_000..230_000).contains(&week.totals.requests));
        for (report, rate) in [(&week, 18), (&today, 24)] {
            let t = &report.totals;
            let errors = t.s4xx + t.s5xx;
            assert_eq!((errors * 1000 + t.requests / 2) / t.requests, rate);
            assert_eq!(report.series.iter().map(|p| p.errors).sum::<u64>(), errors);
            assert_eq!(report.series.iter().map(|p| p.requests).sum::<u64>(), t.requests);
            assert_eq!(report.series.iter().map(|p| p.pv).sum::<u64>(), t.pv);
            assert_eq!(report.series.iter().map(|p| p.bytes_out).sum::<u64>(), t.bytes_out);
            assert!(report.paths.len() >= 8 && report.referrers.len() >= 5 && report.ips.len() >= 6);
            assert!(report.clients.len() >= 4 && report.spiders.len() >= 4 && report.slow.len() >= 4);
            assert!(report.paths.iter().all(|p| p.count < t.requests && p.count != t.pv));
            assert!(report.paths.iter().any(|p| p.key == StatsKey::Other && p.count >= t.requests / 10));
            for rows in [&report.paths, &report.statuses] {
                assert_eq!(rows.iter().map(|r| r.count).sum::<u64>(), t.requests);
                assert_eq!(rows.iter().map(|r| r.bytes).sum::<u64>(), t.bytes_out);
            }
            assert_eq!(report.spiders.iter().map(|r| r.count).sum::<u64>(), t.spiders);
            assert_eq!(report.clients.iter().map(|r| r.count).sum::<u64>(), t.requests - t.spiders);
            assert_eq!(report.countries.iter().map(|r| r.visitors).sum::<u64>(), t.uv);
            assert_eq!(report.countries.iter().map(|r| r.pv).sum::<u64>(), t.pv);
            for slow in &report.slow {
                let key = StatsKey::Value { text: slow.path.clone() };
                assert!(report.paths.iter().any(|p| p.key == key && p.count == slow.count));
            }
        }
        assert!(!model.site_stats_errors(None).await.unwrap().is_empty());
        let mut pv = 0;
        for name in ["api.example.com", "docs.example.com"] {
            let stats = model.site_stats(Some(name.into()), StatsRange::Last30).await.unwrap();
            assert!(stats.totals.pv > 0);
            pv += stats.totals.pv;
        }
        assert_eq!(pv, month.totals.pv);
        for range in [StatsRange::Today, StatsRange::Yesterday] {
            let day = model.site_stats(None, range).await.unwrap();
            assert!(day.hourly);
            assert_eq!(day.series.len(), 24);
            assert_eq!(day.series[0].label, "00");
            assert_eq!(day.series[23].label, "23");
            assert!(day.series.iter().all(|p| p.uv >= p.ips && p.ips > 0));
            assert_eq!(day.series.iter().map(|p| p.pv).sum::<u64>(), day.totals.pv);
            assert_eq!(day.totals.pv, month.series.iter().find(|p| p.label == day.from).unwrap().pv);
        }
        assert!(!model.site("old.example.net".into()).await.unwrap().settings.stats);
        assert_eq!(
            model
                .site_stats(Some("old.example.net".into()), StatsRange::Last7)
                .await
                .unwrap()
                .totals
                .requests,
            0
        );
        assert!(model.sites().await.unwrap().sites.iter().any(|s| s.name.is_none()));
    }
}

#[tokio::test(start_paused = true)]
async fn stats_settings_save_rejects_out_of_range() {
    let (_app, _, model) = firewall_host(0).await;
    assert_eq!(model.site_stats_settings().await.unwrap().retention_days, 30);
    for retention_days in [1, 365] {
        let settings = StatsSettings { retention_days };
        model.site_stats_settings_save(settings).await.unwrap();
        assert_eq!(model.site_stats_settings().await.unwrap(), settings);
    }
    for retention_days in [0, 366] {
        assert!(matches!(
            model.site_stats_settings_save(StatsSettings { retention_days }).await,
            Err(ManageFailure::Invalid { .. })
        ));
    }
    assert_eq!(model.site_stats_settings().await.unwrap().retention_days, 365);
}

#[test]
fn stats_unavailable_preserves_reason_and_legacy_wire_format() {
    use rokan_core::collect::manage::{ManageError, ManageReply};
    let legacy = br#"{"error":"unavailable"}"#;
    assert_eq!(ManageReply::<()>::Error(ManageError::UNAVAILABLE).encode().unwrap(), legacy);
    assert_eq!(ManageReply::<()>::decode(legacy).unwrap(), ManageReply::Error(ManageError::UNAVAILABLE));
    let reply = ManageReply::<()>::decode(br#"{"error":"unavailable","reason":"bind failed"}"#).unwrap();
    let ManageReply::Error(error) = reply else { panic!() };
    assert!(matches!(ManageFailure::agent(error), ManageFailure::Diagnostic { detail, .. } if detail == "bind failed"));
}

#[tokio::test(start_paused = true)]
async fn completed_follow_survives_coalesced_notifications() {
    let (_app, mock, model, rec) = recorded(0, false).await;
    until("available", || model.state().status == ManageStatus::Available).await;
    model.select_section(ManageSection::Certs);
    model.refresh(false).wait().await;
    let count = || rec.changed().iter().filter(|id| **id == ModelId::Manage).count();
    model.sample_order(
        IssueState::Issued {
            cert: "missing".into(),
            deploy: DeployFault::Download,
        },
        false,
        None,
    );
    let before = count();
    model.certs().await.unwrap();
    assert!(model.order_state().retries.is_empty());
    assert_eq!(count() - before, 1);
    let frame = |chunk| FollowUpdate::Renew {
        chunk,
        refreshed: None,
        refresh_error: None,
    };
    let size = 2 * 1024 * 1024 + 1;
    let output = || (size, frame(RenewChunk::Output { text: "x".repeat(size) }));
    let n = mock.calls().len();
    model.renew("example.com".into(), RenewMode::Test).wait().await;
    model.consume_batch(Stream::Renewal, [output()]);
    later("renewed", || !model.streaming(Stream::Renewal)).await;
    let calls = mock.calls();
    let sent: Vec<_> = calls[n..]
        .iter()
        .filter_map(|c| c.split_whitespace().last())
        .filter(|s| s.starts_with("manage."))
        .collect();
    assert_eq!(sent, ["manage.cert_renew", "manage.cert_renew_view", "manage.cert_list"]);
    let job = model.renewal_state().job.unwrap();
    assert!(!job.running && job.outcome == Some(RenewOutcome::Passed));
    model.watch_job(Stream::Renewal, true);
    let name = "example.com".to_string();
    let mode = RenewMode::Force;
    let done = RenewChunk::Done {
        name: name.clone(),
        mode,
        outcome: RenewOutcome::Renewed,
        code: Some(0),
        reload: None,
    };
    let updates = [
        (0, frame(RenewChunk::Started { name, mode })),
        output(),
        (0, frame(done)),
        (0, FollowUpdate::Ended),
    ];
    let before = count();
    model.consume_batch(Stream::Renewal, updates);
    assert_eq!(count() - before, 1);
    assert!(!model.streaming(Stream::Renewal));
    assert_eq!(model.renewal_state().job.unwrap().outcome, Some(RenewOutcome::Renewed));
}

#[path = "page_tests.rs"]
mod page_tests;

#[path = "guard_tests.rs"]
mod guard_tests;

#[path = "job_tests.rs"]
mod job_tests;

#[path = "editing_tests.rs"]
mod editing_tests;

#[path = "display_tests.rs"]
mod display_tests;

#[path = "work_tests.rs"]
mod work_tests;

#[path = "plugin_tests.rs"]
mod plugin_tests;

#[path = "plugin_dialog_tests.rs"]
mod plugin_dialog_tests;

#[path = "select_tests.rs"]
mod select_tests;

#[path = "plugin_page_tests.rs"]
mod plugin_page_tests;
