use super::stats::percent_in;
use super::*;
use crate::i18n::{Arg, label_count, t, tf};
use jiff::tz::{TimeZone, offset};

const STAMP: u64 = 1_795_432_329;
const NOW: i64 = STAMP as i64;

#[test]
fn management_clock_formats() {
    let tz = TimeZone::fixed(offset(8));
    assert_eq!(manage_time_in(STAMP, false, &tz), "11-23 19:12");
    assert_eq!(manage_time_in(STAMP, true, &tz), "11-23 19:12:09");
    for (minutes, id, n) in [
        (0, "ui-session-age-minutes", 1),
        (59, "ui-session-age-minutes", 59),
        (60, "ui-session-age-hours", 1),
        (1440, "ui-session-age-days", 1),
        (8640, "ui-session-age-days", 6),
    ] {
        assert_eq!(
            manage_started_in(STAMP, NOW + minutes * 60, &tz, &crate::i18n::current()),
            format!("11-23 19:12 · {}", label_count(id.into(), n))
        );
    }
    assert_eq!(revert_time_in(STAMP, NOW, &tz, "en"), "Today 19:12");
    assert_eq!(revert_time_in(STAMP, NOW + 86400, &tz, "en"), "11-23 19:12");
}

#[test]
fn run_labels_today_tomorrow() {
    let tz = TimeZone::fixed(offset(8));
    for (days, day) in [(0, "Today"), (1, "Tomorrow"), (2, "11-25")] {
        let label = run_label_in(STAMP + days * 86400, NOW, &tz, "en");
        assert_eq!(label.time, "19:12");
        assert_eq!(label.day, day);
    }
}

#[test]
fn security_duration_matches_apple_short_style() {
    for (lang, expected) in [
        ("en", ["45 sec", "1 hr, 30 min", "1 day, 1 hr", "1 wk, 1 day", "2 hr", "2 days", "2 wks"]),
        ("zh-Hans", ["45 秒", "1 小时 30 分钟", "1 天 1 小时", "1 周 1 天", "2 小时", "2 天", "2 周"]),
        ("ja", ["45秒", "1時間 30分", "1日 1時間", "1週間 1日", "2時間", "2日", "2週間"]),
        ("ru", ["45 с", "1 ч 30 мин", "1 дн 1 ч", "1 нед 1 дн", "2 ч", "2 дн", "2 нед"]),
        ("ko", ["45초", "1시간 30분", "1일 1시간", "1주 1일", "2시간", "2일", "2주"]),
    ] {
        for (seconds, label) in [45, 5400, 90061, 694800, 7200, 172800, 1209600].into_iter().zip(expected) {
            assert_eq!(security_duration_in(seconds, lang), label);
        }
    }
}

#[tokio::test(start_paused = true)]
async fn service_labels_and_view() {
    use ManageDot::*;
    use ManageScope::*;
    use ServiceFilter::*;
    let (_app, _, model) = available(0).await;
    let mut rows = model.services(System).await.unwrap().services;
    rows.extend(model.services(User).await.unwrap().services);
    let view = service_view(&rows, All, "", &[System], false);
    assert_eq!(view.counts, [14, 9, 1]);
    assert_eq!(view.order, [12, 13]);
    assert_eq!(view.groups[0].scope, System);
    assert_eq!(service_view(&rows, Running, "", &[], false).order.len(), 9);
    assert_eq!(service_view(&rows, Failed, "", &[], false).order.len(), 1);
    rows[0].unit = "ssh".into();
    rows[1].description = "OpenSSH".into();
    let view = service_view(&rows[..2], All, "SSH", &[], true);
    assert_eq!(view.order, [0, 1]);
    assert_eq!(view.groups[1].scope, User);
    assert!(view.groups[1].rows.is_empty());
    for (active, sub, startup, dot, status, boot) in [
        ("active", "running", "enabled", Ok, "ui-manage-running", "ui-manage-enabled"),
        ("active", "exited", "static", Offline, "ui-manage-exited", "ui-manage-static"),
        ("failed", "failed", "disabled", Alert, "ui-manage-failed", "ui-manage-disabled"),
        ("inactive", "dead", "masked", Offline, "ui-manage-stopped", "masked"),
        ("inactive", "dead", "manual", Offline, "ui-manage-stopped", "ui-manage-manual"),
        ("inactive", "dead", "", Offline, "ui-manage-stopped", "—"),
        ("activating", "start", "unknown", Offline, "activating", "unknown"),
    ] {
        let row = &mut rows[0];
        row.active = active.into();
        row.sub = sub.into();
        row.unit_file_state = startup.into();
        assert_eq!(service_running(row), dot == Ok);
        assert_eq!(service_dot(row), dot);
        assert_eq!(service_status(row), t(status));
        assert_eq!(service_startup(row), t(boot));
    }
}

#[tokio::test(start_paused = true)]
async fn cron_view_groups_search_paused_and_collapsed() {
    let (_app, _, model) = available(0).await;
    let list = model.cron_list().await.unwrap();
    let all = cron_view(&list, "deploy", "", false, &[]);
    assert_eq!(all.visible.len(), 12);
    let first = &all.groups[0];
    let collapsed = cron_view(&list, "deploy", "", false, std::slice::from_ref(&first.title));
    assert_eq!(collapsed.visible.len(), 12 - first.jobs.len());
    assert!(collapsed.visible.iter().all(|j| !first.jobs.contains(j)));
    let paused = cron_view(&list, "deploy", "", true, &[]);
    assert!(paused.paused > 0);
    assert_eq!(paused.visible.len(), all.paused as usize);
    assert!(paused.groups.iter().all(|g| !g.jobs.is_empty()));
    assert!(cron_view(&list, "deploy", "nothing matches this", false, &[]).groups.is_empty());
    let mut entry = list.groups[0].entries[0].clone();
    assert_eq!(entry.next_runs.len(), 3);
    let found = cron_view(&list, "deploy", &entry.command.to_uppercase(), false, &[]);
    assert!(found.visible.contains(&first.jobs[0]));
    entry.next_runs = vec![STAMP];
    let job = ScheduleJob::Cron(CronSource::User, entry);
    for (now, key) in [(NOW, "time-today"), (NOW - 86400, "time-tomorrow")] {
        assert_eq!(
            job_next_in(&job, now, &TimeZone::fixed(offset(8)), "en"),
            Text::new(key).arg("time", Arg::Str("19:12".into())).render("en")
        );
    }
    assert_eq!(
        cron_source_description(&CronSource::User, "deploy"),
        tf("ui-manage-user-cron", &[("user", Arg::Str("deploy".into()))])
    );
    assert_eq!(cron_source_description(&CronSource::Root, "deploy"), t("ui-manage-root-cron"));
    assert_eq!(cron_source_description(&CronSource::File("app".into()), "deploy"), "/etc/cron.d/app");
}

#[tokio::test(start_paused = true)]
async fn job_labels() {
    let (_app, _, model) = available(0).await;
    let list = model.cron_list().await.unwrap();
    let mut e = list.groups[0].entries[0].clone();
    e.comment.clear();
    e.summary.clear();
    e.state = ScheduleState::Paused;
    let job = ScheduleJob::Cron(CronSource::Root, e.clone());
    assert_eq!(job_title(&job), e.command);
    assert_eq!(job_command(&job), e.command);
    assert_eq!(job_user(&job, "deploy"), "root");
    assert_eq!(job_state(&job), ScheduleState::Paused);
    assert_eq!(job_status(&job), t("ui-manage-paused"));
    assert_eq!(job_next(&job, NOW), "—");
    e.state = ScheduleState::Enabled;
    e.expression = "@reboot".into();
    assert_eq!(job_next(&ScheduleJob::Cron(CronSource::User, e), NOW), "—");
    let timer = &list.timers[0].timers[0];
    let job = ScheduleJob::Timer(ManageScope::User, timer.clone());
    assert_eq!(job_title(&job), timer.unit);
    assert_eq!(job_user(&job, "deploy"), "deploy");
    assert_eq!(job_command(&job), timer.command);
}

#[test]
fn journal_and_log_file_labels() {
    let mut entry = JournalEntry {
        timestamp: Some(STAMP * 1_000_000 + 999999),
        priority: Some(4),
        identifier: "ssh".into(),
        pid: Some(42),
        message: String::new(),
    };
    assert_eq!(journal_time(&entry, true), manage_time(STAMP, false));
    assert_eq!(journal_time(&entry, false), manage_time(STAMP, true));
    assert_eq!(journal_level(&entry), "warning");
    assert_eq!(journal_origin(&entry), "ssh[42]");
    entry.timestamp = None;
    entry.priority = Some(8);
    entry.pid = None;
    assert_eq!(journal_time(&entry, false), "—");
    assert_eq!(journal_level(&entry), "—");
    assert_eq!(journal_origin(&entry), "ssh");
    let files = ["syslog", "nginx/access.log", "Café/app.log"].map(|path| LogFile {
        path: path.into(),
        size: 0,
        modified: STAMP,
        readable: true,
        compressed: false,
    });
    assert_eq!(
        log_file_modified(&files[0], NOW),
        crate::format::display_date(NOW, crate::format::DateStyle::LogFile, Some(NOW))
    );
    assert_eq!(log_file_group(&files[0]), "/var/log");
    assert_eq!(log_file_group(&files[1]), "nginx/");
    assert_eq!(log_files_view(&files, "NGINX"), [1]);
    assert_eq!(log_files_view(&files, "cafe"), [2]);
}

#[test]
fn firewall_and_security_labels() {
    let mut rule = tcp_rule(22);
    rule.ports.push(PortRange { from: 80, to: 90 });
    assert_eq!(rule_ports(&rule), "22, 80:90");
    assert_eq!(rule_action_title(RuleAction::Allow), t("manage-firewall-allow"));
    assert_eq!(rule_action_help(RuleAction::Drop), t("ui-tip-fw-drop"));
    assert_eq!(root_login_title(RootLogin::ProhibitPassword), t("ui-sec-keys"));
    let mut log = Logins {
        days: vec![],
        attackers: vec![],
        recent: vec![],
        scanned: 12345,
        truncated: false,
    };
    assert_eq!(logins_warning(&log), None);
    log.truncated = true;
    assert_eq!(
        logins_warning(&log),
        Some(tf("ui-sec-truncated", &[("n", Arg::Str(crate::format::count(12345)))]))
    );
}

#[tokio::test(start_paused = true)]
async fn site_labels_and_filter() {
    let (_app, _, model) = firewall_host(0).await;
    let mut sites = model.sites().await.unwrap().sites;
    assert_eq!(
        sites.iter().map(site_domain).collect::<Vec<_>>(),
        [
            t("ui-site-default"),
            "api.example.com".into(),
            "docs.example.com".into(),
            "old.example.net".into()
        ]
    );
    assert_eq!(site_target_label(&sites[0]), t("ui-site-root"));
    sites[0].target = Some("http://127.0.0.1:8025".into());
    assert_eq!(site_target_label(&sites[0]), t("ui-site-forward-target"));
    assert_eq!(site_target_label(&sites[2]), t("ui-site-root"));
    assert_eq!(site_target_label(&sites[3]), t("ui-site-target"));
    assert_eq!(site_dot(&sites[1]), ManageDot::Ok);
    assert_eq!(site_row_id(&sites[0]), format!("{}:{}", sites[0].file, sites[0].line));
}

#[tokio::test(start_paused = true)]
async fn cert_labels_and_filter() {
    let (_app, _, model) = cert::ready(0).await;
    let mut view = model.certs().await.unwrap();
    let cert = &mut view.certs[2];
    assert_eq!(cert_primary_name(cert), "example.com");
    cert.binding = Some(CertRef::Rokan { id: "id".into() });
    assert_eq!(cert_row_id(cert), "id");
    assert!(!cert.status.attention());
    assert_eq!(cert_dot(cert), ManageDot::Ok);
    assert_eq!(cert_renewal_note(cert), None);
    cert.hooks_note = true;
    for (hooks, key) in [(true, "ui-cert-hooks-note"), (false, "ui-cert-standalone-note")] {
        cert.certbot.as_mut().unwrap().hooks = hooks;
        assert_eq!(cert_renewal_note(cert), Some(t(key)));
    }
    assert_eq!(cert_site_expiry(cert), tf("ui-cert-left", &[("days", Arg::Str("62".into()))]));
    assert_eq!(
        cert_expiry(CertStatus::Expired, -3, false),
        tf("ui-cert-overdue", &[("days", Arg::Str("3".into()))])
    );
    assert_eq!(cert_expiry(CertStatus::Expired, 0, true), t("ui-cert-expired"));
}

#[test]
fn statistics_share_one_scale_and_text() {
    let point = |pv, requests, errors| StatsPoint {
        label: String::new(),
        requests,
        pv,
        uv: 0,
        ips: 0,
        bytes_out: pv * 1000,
        errors,
    };
    let totals = StatsTotals {
        requests: 2000,
        pv: 12345,
        uv: 0,
        ips: 0,
        bytes_out: 1_500_000,
        bytes_in: 0,
        s2xx: 0,
        s3xx: 0,
        s4xx: 20,
        s5xx: 6,
        spiders: 0,
    };
    let views = stats_metrics(&totals, &[point(37, 100, 3), point(5, 0, 0)]);
    let of = |metric| views.iter().find(|v| v.metric == metric).unwrap();
    let pv = of(StatsMetric::Pv);
    assert_eq!((pv.total.as_str(), pv.ceiling, pv.values.as_slice()), ("12,345", 40., [37., 5.].as_slice()));
    assert_eq!(pv.ticks, ["40", "20", "0"]);
    assert_eq!(of(StatsMetric::Uv).ticks, ["2", "1", "0"]);
    assert_eq!(of(StatsMetric::Bytes).total, crate::format::file_bytes(1_500_000));
    let rate = of(StatsMetric::ErrorRate);
    assert_eq!((rate.total.as_str(), rate.values.as_slice()), ("1.3%", [0.03, 0.].as_slice()));
    assert_eq!(rate.ticks[2], "0%");
    for (part, total, text) in [(1, 2, "50%"), (123, 1000, "12.3%"), (29, 2000, "1.5%"), (0, 0, "0%"), (7, 7, "100%")] {
        assert_eq!(percent_in(fraction(part, total), false, "en"), text);
    }
    for (value, text) in [(0., "0%"), (0.018, "1.8%"), (0.02, "2.0%"), (0.024, "2.4%")] {
        assert_eq!(StatsMetric::ErrorRate.text(value, "en"), text);
    }
    assert_eq!(StatsMetric::Pv.text(10000.5, "en"), "10,000.5");
    assert_eq!(StatsMetric::Pv.text(10000.5, "ru"), "10\u{a0}000,5");
    assert_eq!(StatsMetric::ErrorRate.text(0.024, "ru"), "2,4\u{a0}%");
    for (peak, top) in [(7830, 8000.), (8000, 8000.), (439_830, 500_000.)] {
        assert_eq!(stats_metrics(&totals, &[point(peak, 0, 0)])[0].ceiling, top);
    }
}
