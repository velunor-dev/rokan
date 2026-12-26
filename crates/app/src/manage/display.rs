//! View indices refer to the original snapshot. A collapsed group keeps its rows
//! but contributes nothing to keyboard navigation. Manual sites can share a file.

use super::*;
use crate::format::{self, DateStyle};
use crate::i18n::{Arg, current_tag, t, tf};
use crate::text::TextQuery;
use jiff::{Timestamp, tz::TimeZone};
use rokan_core::zone;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum ManageDot {
    Ok,
    Warn,
    Alert,
    Offline,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum ServiceFilter {
    All,
    Running,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct RunLabel {
    pub time: String,
    pub day: String,
}

fn local(stamp: u64, tz: &TimeZone) -> Option<jiff::ZonedDateTime> {
    Some(Timestamp::from_second(stamp.try_into().ok()?).ok()?.to_zoned_datetime(tz.clone()))
}

#[cfg_attr(feature = "uniffi", uniffi::export(default(seconds = false)))]
pub fn manage_time(stamp: u64, seconds: bool) -> String {
    manage_time_in(stamp, seconds, &zone::system())
}

pub(super) fn manage_time_in(stamp: u64, seconds: bool, tz: &TimeZone) -> String {
    local(stamp, tz).map_or_else(
        || "—".into(),
        |date| date.strftime(if seconds { "%m-%d %H:%M:%S" } else { "%m-%d %H:%M" }).to_string(),
    )
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn run_label(stamp: u64, now: i64) -> RunLabel {
    run_label_in(stamp, now, &zone::system(), current_tag())
}

pub(super) fn run_label_in(stamp: u64, now: i64, tz: &TimeZone, lang: &str) -> RunLabel {
    let Some(date) = local(stamp, tz) else {
        return RunLabel {
            time: "—".into(),
            day: "—".into(),
        };
    };
    let today = Timestamp::from_second(now).ok().map(|ts| ts.to_zoned_datetime(tz.clone()).date());
    let day = if today == Some(date.date()) {
        Text::new("ui-manage-today").render(lang)
    } else if today.and_then(|d| d.tomorrow().ok()) == Some(date.date()) {
        Text::new("ui-manage-tomorrow").render(lang)
    } else {
        date.strftime("%m-%d").to_string()
    };
    RunLabel {
        time: date.strftime("%H:%M").to_string(),
        day,
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn revert_time(stamp: u64, now: i64) -> String {
    revert_time_in(stamp, now, &zone::system(), current_tag())
}

pub(super) fn revert_time_in(stamp: u64, now: i64, tz: &TimeZone, lang: &str) -> String {
    let Some(date) = local(stamp, tz) else { return "—".into() };
    if Timestamp::from_second(now).is_ok_and(|ts| ts.to_zoned_datetime(tz.clone()).date() == date.date()) {
        format!("{} {}", Text::new("ui-manage-today").render(lang), date.strftime("%H:%M"))
    } else {
        date.strftime("%m-%d %H:%M").to_string()
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn manage_started(stamp: u64, now: i64) -> String {
    manage_started_in(stamp, now, &zone::system(), current_tag())
}

pub(super) fn manage_started_in(stamp: u64, now: i64, tz: &TimeZone, lang: &str) -> String {
    let minutes = ((now.max(0) as u64).saturating_sub(stamp) / 60).max(1);
    let (id, n) = match minutes {
        1..60 => ("ui-session-age-minutes", minutes),
        60..1440 => ("ui-session-age-hours", minutes / 60),
        _ => ("ui-session-age-days", minutes / 1440),
    };
    let age = Text::new(id).arg("n", Arg::Num(n.min(u32::MAX as u64) as i64)).render(lang);
    format!("{} · {age}", manage_time_in(stamp, false, tz))
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn security_duration(seconds: u32) -> String {
    security_duration_in(seconds, current_tag())
}

pub(super) fn security_duration_in(mut seconds: u32, lang: &str) -> String {
    let mut first = None;
    for (size, id) in [
        (604800, "duration-short-week"),
        (86400, "duration-short-day"),
        (3600, "duration-short-hour"),
        (60, "duration-short-minute"),
        (1, "duration-short-second"),
    ] {
        let n = seconds / size;
        seconds %= size;
        if n == 0 && (size != 1 || first.is_some()) {
            continue;
        }
        let part = Text::new(id).arg("n", Arg::Num(n.into())).render(lang);
        if let Some(first) = first {
            return Text::new("duration-short-pair")
                .arg("first", Arg::Str(first))
                .arg("second", Arg::Str(part))
                .render(lang);
        }
        first = Some(part);
    }
    first.unwrap_or_default()
}

pub(crate) fn service_running(service: &Service) -> bool {
    service.active == "active" && service.sub == "running"
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn service_dot(service: &Service) -> ManageDot {
    if service_running(service) {
        ManageDot::Ok
    } else if service.active == "failed" {
        ManageDot::Alert
    } else {
        ManageDot::Offline
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn service_status(service: &Service) -> String {
    match service.active.as_str() {
        _ if service_running(service) => t("ui-manage-running"),
        _ if service.sub == "exited" => t("ui-manage-exited"),
        "failed" => t("ui-manage-failed"),
        "inactive" => t("ui-manage-stopped"),
        other => other.into(),
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn service_startup(service: &Service) -> String {
    match service.unit_file_state.as_str() {
        "enabled" => t("ui-manage-enabled"),
        "disabled" => t("ui-manage-disabled"),
        "static" => t("ui-manage-static"),
        "manual" => t("ui-manage-manual"),
        "" => "—".into(),
        other => other.into(),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ServiceGroup {
    pub scope: ManageScope,
    pub rows: Vec<u32>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ServiceView {
    pub counts: Vec<u32>,
    pub groups: Vec<ServiceGroup>,
    pub order: Vec<u32>,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn service_view(rows: &[Service], filter: ServiceFilter, search: &str, collapsed: &[ManageScope], user_issue: bool) -> ServiceView {
    use ManageScope::*;
    let query = TextQuery::new(search);
    let mut counts = vec![rows.len() as u32, 0, 0];
    let mut groups = vec![ServiceGroup { scope: System, rows: vec![] }, ServiceGroup { scope: User, rows: vec![] }];
    for (i, row) in rows.iter().enumerate() {
        let running = service_running(row);
        let failed = row.active == "failed";
        counts[1] += u32::from(running);
        counts[2] += u32::from(failed);
        let included = match filter {
            ServiceFilter::All => true,
            ServiceFilter::Running => running,
            ServiceFilter::Failed => failed,
        };
        if included && (query.matches(&row.unit) || query.matches(&row.description)) {
            groups[usize::from(row.scope == User)].rows.push(i as u32);
        }
    }
    groups.retain(|g| !g.rows.is_empty() || g.scope == User && user_issue);
    let order = groups
        .iter()
        .filter(|g| !collapsed.contains(&g.scope))
        .flat_map(|g| g.rows.iter().copied())
        .collect();
    ServiceView { counts, groups, order }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn job_title(job: &ScheduleJob) -> String {
    match job {
        ScheduleJob::Cron(_, e) if e.comment.is_empty() => e.command.clone(),
        ScheduleJob::Cron(_, e) => e.comment.clone(),
        ScheduleJob::Timer(_, t) => t.unit.clone(),
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn job_command(job: &ScheduleJob) -> String {
    match job {
        ScheduleJob::Cron(_, e) => e.command.clone(),
        ScheduleJob::Timer(_, t) => t.command.clone(),
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn job_state(job: &ScheduleJob) -> ScheduleState {
    match job {
        ScheduleJob::Cron(_, e) => e.state,
        ScheduleJob::Timer(_, t) => t.state,
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn job_expression(job: &ScheduleJob) -> String {
    match job {
        ScheduleJob::Cron(_, e) => e.expression.clone(),
        ScheduleJob::Timer(_, t) => t.expression.clone(),
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn job_schedule(job: &ScheduleJob) -> String {
    match job {
        ScheduleJob::Cron(_, e) if !e.summary.is_empty() => e.summary.clone(),
        ScheduleJob::Timer(_, t) if !t.summary.is_empty() => t.summary.clone(),
        _ => job_expression(job),
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn job_status(job: &ScheduleJob) -> String {
    t(match job_state(job) {
        ScheduleState::Enabled => "ui-manage-enabled",
        ScheduleState::Paused => "ui-manage-paused",
        ScheduleState::Disabled => "ui-manage-disabled",
    })
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn job_user(job: &ScheduleJob, account: &str) -> String {
    match job {
        ScheduleJob::Cron(source, e) => e.user.as_deref().unwrap_or(if *source == CronSource::Root { "root" } else { account }),
        ScheduleJob::Timer(ManageScope::System, _) => "root",
        ScheduleJob::Timer(ManageScope::User, _) => account,
    }
    .into()
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn job_next(job: &ScheduleJob, now: i64) -> String {
    job_next_in(job, now, &zone::system(), current_tag())
}

pub(super) fn job_next_in(job: &ScheduleJob, now: i64, tz: &TimeZone, lang: &str) -> String {
    let stamp = match job {
        ScheduleJob::Cron(_, e) if e.state == ScheduleState::Paused || e.expression == "@reboot" => None,
        ScheduleJob::Cron(_, e) => e.next_runs.first().copied(),
        ScheduleJob::Timer(_, t) => t.next,
    };
    stamp
        .and_then(|v| v.try_into().ok())
        .map_or_else(|| "—".into(), |s| format::display_date_in(s, now, tz, lang, DateStyle::Scheduled))
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn cron_source_description(source: &CronSource, account: &str) -> String {
    match source {
        CronSource::User if !account.is_empty() => tf("ui-manage-user-cron", &[("user", Arg::Str(account.into()))]),
        CronSource::Root => t("ui-manage-root-cron"),
        _ => cron_source_title(source.clone()),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CronViewGroup {
    pub title: String,
    pub source: Option<CronSource>,
    pub jobs: Vec<ScheduleJob>,
    pub error: Option<ManageFailure>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CronView {
    pub groups: Vec<CronViewGroup>,
    pub visible: Vec<ScheduleJob>,
    pub paused: u32,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn cron_view(list: &CronList, account: &str, search: &str, paused: bool, collapsed: &[String]) -> CronView {
    let query = TextQuery::new(search);
    let matches = |state, command: &str| (!paused || state == ScheduleState::Paused) && query.matches(command);
    let title = |mut title: String, user: bool| {
        if user {
            title.push_str("  ");
            title.push_str(account);
        }
        title
    };
    let mut groups = Vec::new();
    let mut count = 0;
    for g in &list.groups {
        let jobs = g
            .entries
            .iter()
            .filter(|e| {
                count += u32::from(e.state == ScheduleState::Paused);
                matches(e.state, &e.command)
            })
            .map(|e| ScheduleJob::Cron(g.source.clone(), e.clone()))
            .collect();
        groups.push(CronViewGroup {
            title: title(g.source_title.clone(), g.source == CronSource::User),
            source: Some(g.source.clone()),
            jobs,
            error: g.error.clone(),
        });
    }
    for g in &list.timers {
        if g.timers.is_empty() && g.error.is_none() {
            continue;
        }
        let jobs = g
            .timers
            .iter()
            .filter(|timer| matches(timer.state, &timer.command))
            .map(|timer| ScheduleJob::Timer(g.scope, timer.clone()))
            .collect();
        groups.push(CronViewGroup {
            title: title(t("ui-manage-timers"), g.scope == ManageScope::User),
            source: None,
            jobs,
            error: g.error.clone(),
        });
    }
    groups.retain(|g| !g.jobs.is_empty() || !paused && search.is_empty());
    let visible = groups
        .iter()
        .filter(|g| !collapsed.contains(&g.title))
        .flat_map(|g| g.jobs.iter().cloned())
        .collect();
    CronView {
        groups,
        visible,
        paused: count,
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn journal_time(entry: &JournalEntry, compact: bool) -> String {
    entry.timestamp.map_or_else(|| "—".into(), |ts| manage_time(ts / 1_000_000, !compact))
}

const LEVELS: [&str; 8] = ["emerg", "alert", "crit", "err", "warning", "notice", "info", "debug"];

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn journal_levels() -> Vec<String> {
    LEVELS.map(String::from).into()
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn journal_level(entry: &JournalEntry) -> String {
    entry.priority.and_then(|p| LEVELS.get(p as usize)).copied().unwrap_or("—").into()
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn journal_origin(entry: &JournalEntry) -> String {
    match entry.pid {
        Some(pid) => format!("{}[{pid}]", entry.identifier),
        None => entry.identifier.clone(),
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn log_file_modified(file: &LogFile, now: i64) -> String {
    format::display_date(i64::try_from(file.modified).unwrap_or(i64::MAX), DateStyle::LogFile, Some(now))
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn log_file_group(file: &LogFile) -> String {
    file.path.split_once('/').map_or_else(|| "/var/log".into(), |(dir, _)| format!("{dir}/"))
}

pub(super) fn indices<T>(rows: &[T], matches: impl Fn(&T) -> bool) -> Vec<u32> {
    rows.iter().enumerate().filter(|(_, r)| matches(r)).map(|(i, _)| i as u32).collect()
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn log_files_view(files: &[LogFile], search: &str) -> Vec<u32> {
    let query = TextQuery::new(search);
    indices(files, |f| query.matches(&f.path))
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn rule_action_title(action: RuleAction) -> String {
    t(firewall::action_key(action))
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn rule_action_help(action: RuleAction) -> String {
    t(match action {
        RuleAction::Allow => "ui-tip-fw-allow",
        RuleAction::Deny => "ui-tip-fw-deny",
        RuleAction::Reject => "ui-tip-fw-reject",
        RuleAction::Limit => "ui-tip-fw-limit",
        RuleAction::Drop => "ui-tip-fw-drop",
    })
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn root_login_title(login: RootLogin) -> String {
    t(match login {
        RootLogin::Yes => "manage-firewall-allow",
        RootLogin::ProhibitPassword => "ui-sec-keys",
        RootLogin::No => "ui-sec-deny",
    })
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn rule_ports(rule: &Rule) -> String {
    firewall::port_text(&rule.ports)
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn logins_warning(logins: &Logins) -> Option<String> {
    logins
        .truncated
        .then(|| tf("ui-sec-truncated", &[("n", Arg::Str(format::count(logins.scanned.into())))]))
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn site_domain(site: &SiteItem) -> String {
    site.domains.first().filter(|s| *s != "_").cloned().unwrap_or_else(|| t("ui-site-default"))
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn site_target_label(site: &SiteItem) -> String {
    t(match site.kind {
        Some(SiteType::Proxy) => "ui-site-forward-target",
        Some(SiteType::Redirect) => "ui-site-target",
        None if site.target.as_ref().is_some_and(|s| s.starts_with("http://") || s.starts_with("https://")) => "ui-site-forward-target",
        _ => "ui-site-root",
    })
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn site_dot(site: &SiteItem) -> ManageDot {
    match site.condition {
        SiteCondition::Enabled => ManageDot::Ok,
        SiteCondition::Disabled => ManageDot::Offline,
        _ => ManageDot::Warn,
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn site_row_id(site: &SiteItem) -> String {
    format!("{}:{}", site.file, site.line)
}

pub(super) fn names_match(names: &[String], search: &str, query: &TextQuery) -> bool {
    search.is_empty() || names.iter().any(|n| query.matches(n))
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn cert_row_id(cert: &CertItem) -> String {
    match &cert.binding {
        Some(CertRef::Rokan { id }) => id.clone(),
        _ => cert.fingerprint.clone(),
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn cert_primary_name(cert: &CertItem) -> String {
    cert.names
        .first()
        .or_else(|| cert.certbot.as_ref().map(|c| &c.name))
        .or_else(|| cert.paths.first())
        .unwrap_or(&cert.fingerprint)
        .clone()
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn cert_dot(cert: &CertItem) -> ManageDot {
    match cert.status {
        CertStatus::Ok => ManageDot::Ok,
        CertStatus::Soon | CertStatus::NotYet => ManageDot::Warn,
        CertStatus::Urgent | CertStatus::Expired => ManageDot::Alert,
    }
}

pub(super) fn visible_for_attention(cert: &CertItem, renewal: Option<&str>) -> bool {
    cert.status.attention() || cert.certbot.as_ref().is_some_and(|bot| Some(bot.name.as_str()) == renewal)
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn cert_renewal_note(cert: &CertItem) -> Option<String> {
    cert.hooks_note.then(|| {
        t(if cert.certbot.as_ref().is_some_and(|bot| bot.hooks) {
            "ui-cert-hooks-note"
        } else {
            "ui-cert-standalone-note"
        })
    })
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn cert_expiry(status: CertStatus, days: i64, detail: bool) -> String {
    use CertStatus::*;
    let days_label = |id| tf(id, &[("days", Arg::Str(days.unsigned_abs().to_string()))]);
    let prefix = match status {
        Expired if days == 0 => return t("ui-cert-expired"),
        Expired => return days_label("ui-cert-overdue"),
        NotYet => return t("ui-cert-future"),
        Ok if !detail => return days_label("ui-cert-days"),
        Ok => "ui-state-ok",
        Soon => "ui-cert-soon",
        Urgent => "ui-cert-urgent",
    };
    format!("{} · {}", t(prefix), days_label(if detail { "ui-cert-left" } else { "ui-cert-days" }))
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn cert_site_expiry(cert: &CertItem) -> String {
    let days_label = |id| tf(id, &[("days", Arg::Str(cert.days.to_string()))]);
    match cert.status {
        CertStatus::Ok => days_label("ui-cert-left"),
        CertStatus::Urgent | CertStatus::Soon => format!("{} · {}", t("ui-cert-soon"), days_label("ui-site-expires")),
        _ => cert_expiry(cert.status, cert.days, false),
    }
}
