//! The issue wizard shows the same steps on both clients. Only the DNS countdown
//! is left to them, as `deadline`. Site binding replaces the detailed steps with
//! three, and its conflict or kept result belongs to the last of them.
//! A step may have both a detail and a deadline. Then the detail is shown, and beside it `tunnel_countdown` of the
//! seconds left.

use super::*;
use crate::i18n::{self, Arg, t, tf};
use StepMark::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum StepMark {
    Complete,
    Running,
    Next,
    Failed,
}
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct OrderStep {
    pub title: String,
    pub mark: StepMark,
    pub detail: Option<String>,
    pub deadline: Option<u64>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct OrderFailure {
    pub title: String,
    pub detail: Option<String>,
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct OrderProgress {
    pub steps: Vec<OrderStep>,
    pub failure: Option<OrderFailure>,
    pub records_title: Option<String>,
}

fn step(title: String, mark: StepMark, detail: Option<String>) -> OrderStep {
    OrderStep {
        title,
        mark,
        detail,
        deadline: None,
    }
}
fn label(step: IssueStep) -> String {
    t(match step {
        IssueStep::Probe => "ui-issue-probe",
        IssueStep::Account => "ui-issue-account",
        IssueStep::Order => "ui-issue-order",
        IssueStep::Validate => "ui-issue-validate",
        IssueStep::Finalize => "ui-issue-finalize",
        IssueStep::Download => "ui-issue-download",
        IssueStep::Deploy => "ui-issue-deploy",
    })
}
fn authorization_detail(fault: &IssueFault) -> Option<String> {
    match fault {
        IssueFault::Authorization { detail } if !detail.is_empty() => Some(detail.clone()),
        _ => None,
    }
}
fn fault_text(reason: &IssueFault, manual: bool) -> String {
    let text = |s: &str| Arg::Str(s.to_owned());
    match reason {
        IssueFault::Probe {
            domain, status: Some(status), ..
        } => tf("ui-issue-probe-error", &[("domain", text(domain)), ("status", text(&status.to_string()))]),
        IssueFault::Probe { domain, .. } => tf("ui-issue-probe-unreachable", &[("domain", text(domain))]),
        IssueFault::RateLimited { next } => tf("ui-issue-limit", &[("time", Arg::Str(manage_time(*next, false)))]),
        IssueFault::DnsTimeout if manual => t("ui-issue-dns-timeout"),
        _ => errors::issue_text(reason),
    }
}
fn failure(reason: &IssueFault, manual: bool, dns: bool) -> OrderFailure {
    let text = fault_text(reason, manual);
    match reason {
        IssueFault::Probe { status, .. } => {
            let advice = t(if *status == Some(404) {
                "ui-issue-probe-missing"
            } else {
                "ui-issue-probe-note"
            });
            OrderFailure {
                title: t("ui-issue-no-order"),
                detail: Some(format!("{text} {advice}")),
            }
        }
        IssueFault::Authorization { .. } => {
            let advice = t(if dns { "ui-issue-auth-dns" } else { "ui-issue-auth-note" });
            let lines: Vec<_> = authorization_detail(reason).into_iter().chain([advice]).collect();
            OrderFailure {
                title: text,
                detail: Some(lines.join("\n")),
            }
        }
        _ => OrderFailure { title: text, detail: None },
    }
}
fn site_steps(job: &OrderJob, site: &IssueSite, state: &IssueState, issued: Option<&CertItem>, manual: bool) -> Vec<OrderStep> {
    let flags = job.flags();
    let (issue, detail, bind, note) = match state {
        IssueState::Idle => (Next, None, Next, None),
        IssueState::Done { .. } => {
            let detail = issued.map(|c| format!("{} · {}", c.issuer, cert_expiry(c.status, c.days, false)));
            let (bind, note) = if flags.kept {
                (Next, Some("ui-issue-kept"))
            } else if flags.conflict {
                (Failed, Some("ui-issue-site-conflict"))
            } else {
                (Complete, site.redirect.then_some("ui-issue-redirected"))
            };
            (Complete, detail, bind, note.map(t))
        }
        IssueState::Issued { deploy, .. } => (Complete, None, Failed, Some(issue::deploy_text(*deploy))),
        IssueState::Failed { reason } => {
            let mut text = fault_text(reason, manual);
            if let Some(detail) = authorization_detail(reason) {
                text = format!("{text} {detail}")
            }
            (Failed, Some(text), Next, None)
        }
        _ => {
            let mark = if flags.finished { Failed } else { Running };
            if *state == (IssueState::Running { step: IssueStep::Deploy }) || flags.undeployed.is_some() {
                (Complete, None, mark, None)
            } else {
                let current = if let IssueState::Running { step } = state { Some(label(*step)) } else { None };
                (mark, current, Next, None)
            }
        }
    };
    let idle = *state == IssueState::Idle;
    let ready = tf("ui-issue-http-ready", &[("name", Arg::Str(site.name.clone()))]);
    vec![
        step(t("ui-issue-site-http"), if idle { Running } else { Complete }, (!idle).then_some(ready)),
        step(t("manage-issue-start") + "…", issue, detail),
        step(t("ui-issue-site-bind"), bind, note),
    ]
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn renewal_failure(meta: &IssuedMeta) -> Option<OrderFailure> {
    let attempt = meta.last_attempt.as_ref().filter(|a| !a.ok)?;
    let reason = attempt.reason.as_ref();
    let next = meta
        .next_attempt
        .map(|at| tf("ui-issue-next-note", &[("time", Arg::Str(manage_time(at, false)))]));
    let lines: Vec<_> = [reason.and_then(authorization_detail), Some(t("ui-issue-previous")), next]
        .into_iter()
        .flatten()
        .collect();
    Some(OrderFailure {
        title: tf(
            "ui-issue-failed",
            &[("reason", Arg::Str(reason.map_or_else(|| t("ui-failed"), errors::issue_text)))],
        ),
        detail: Some(lines.join(" ")),
    })
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn order_progress(job: &OrderJob, issued: Option<CertItem>, unsaved: bool) -> OrderProgress {
    let Some(state) = &job.state else { return OrderProgress::default() };
    let request = job.request.as_ref();
    let dns = request.and_then(|r| r.dns.as_ref());
    let staging = request.is_some_and(|r| r.staging);
    let names = request.map(|r| r.domains.as_slice()).unwrap_or_default();
    let manual = dns == Some(&DnsMode::Manual) && !job.observing;
    let waiting = matches!(state, IssueState::WaitingDns { .. });
    let count = || [("count", Arg::Str(job.records.len().to_string()))];
    let finished = job.flags().finished;
    let mut view = OrderProgress {
        records_title: (manual && !job.records.is_empty() && (finished || waiting))
            .then(|| if finished { t("ui-issue-cleanup") } else { tf("ui-issue-records", &count()) }),
        ..Default::default()
    };
    if let Some(site) = job.site() {
        view.steps = site_steps(job, site, state, issued.as_ref(), manual);
        return view;
    }
    if finished && job.message.is_some() {
        return view;
    }
    use IssueStep::*;
    match state {
        IssueState::Running { step: current } => {
            for next in [Probe, Account, Order, Validate, Finalize, Download, Deploy] {
                if next == Probe && dns.is_some() || next == Deploy && staging || job.deploying.is_some() && next != Deploy {
                    continue;
                }
                let mark = match (next as u8).cmp(&(*current as u8)) {
                    std::cmp::Ordering::Less => Complete,
                    std::cmp::Ordering::Equal => StepMark::Running,
                    std::cmp::Ordering::Greater => Next,
                };
                let probed = next == Probe && mark == Complete && !job.observing;
                let detail = probed.then(|| tf("ui-issue-probed", &[("domains", Arg::Str(i18n::list(names, &i18n::current())))]));
                view.steps.push(step(label(next), mark, detail))
            }
        }
        IssueState::WaitingDns { deadline, .. } => {
            view.steps = vec![
                step(label(Account), Complete, None),
                step(label(Order), Complete, job.observing.then(|| t("ui-issue-remote"))),
            ];
            if !manual && !job.observing {
                let record = job.records.first().map(|r| r.name.clone());
                view.steps.push(step(tf("ui-issue-created", &count()), Complete, record))
            }
            let title = t(if manual && !job.checking { "ui-issue-waiting" } else { "ui-issue-checking" });
            view.steps.push(OrderStep {
                deadline: Some(*deadline),
                ..step(title, StepMark::Running, None)
            });
            if !manual {
                let rest = [Validate, Finalize, Deploy].into_iter().filter(|s| *s != Deploy || !staging);
                view.steps.extend(rest.map(|s| step(label(s), Next, None)))
            }
        }
        IssueState::Done { staging: true, .. } => view.steps.push(step(t("ui-issue-test-done"), Complete, Some(t("ui-issue-test-note")))),
        IssueState::Done { .. } => {
            let title = issued.map_or_else(|| t("ui-issue-done"), |c| tf("ui-issue-done-days", &[("days", Arg::Str(c.days.to_string()))]));
            let detail = (!job.observing && !names.is_empty() && !unsaved).then(|| {
                t(match dns {
                    Some(DnsMode::Manual) => "ui-issue-manual-renew",
                    Some(_) => "ui-issue-cloud-saved",
                    None => "ui-issue-saved",
                })
            });
            view.steps.push(step(title, Complete, detail))
        }
        IssueState::Issued { deploy, .. } => {
            let mut lines = vec![];
            if *deploy != DeployFault::Download {
                lines.push(t("ui-issue-undeployed-note"))
            }
            if *deploy == DeployFault::Config {
                lines.push(t("ui-issue-no-output"))
            }
            view.failure = Some(OrderFailure {
                title: orders::deployment_text(*deploy, false),
                detail: (!lines.is_empty()).then(|| lines.join("\n")),
            })
        }
        IssueState::Failed { reason } => view.failure = Some(failure(reason, manual, dns.is_some())),
        IssueState::Idle => {}
    }
    view
}
