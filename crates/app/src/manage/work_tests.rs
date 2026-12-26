use super::*;

fn package(package: Package) -> ManageAction {
    ManageAction::Package { package }
}
fn service(unit: &str, action: ServiceAction) -> ManageAction {
    ManageAction::Service {
        scope: ManageScope::System,
        unit: unit.into(),
        action,
    }
}

#[test]
fn every_kind_of_work_refuses_what_the_agent_would() {
    use ManageAction as A;
    use Package::*;
    let cert = |id: &str| A::Certificate { id: Some(id.into()) };
    let fail2ban = Fail2ban { epel: false };
    let plugin = |id: &str| A::Plugin { id: id.into() };
    let timer = |unit: &str| A::Timer {
        scope: ManageScope::User,
        unit: unit.into(),
    };
    let wanted = [
        ("site", A::Site),
        ("cert", cert("a")),
        ("order", A::Issue { staging: false }),
        ("staging", A::Issue { staging: true }),
        ("renew", A::Renew),
        ("nginx", package(Nginx)),
        ("ufw", package(Ufw)),
        ("firewalld", package(Firewalld)),
        ("fail2ban", package(Fail2ban { epel: true })),
        ("firewall", A::Firewall),
        ("revert", A::Revert),
        ("ssh", A::Ssh),
        ("security", A::Security),
        ("agent stop", service("rokan-agent.service", ServiceAction::Stop)),
        ("agent start", service("rokan-agent.service", ServiceAction::Start)),
        ("ssh stop", service("ssh.service", ServiceAction::Stop)),
        ("ssh start", service("ssh.service", ServiceAction::Start)),
        ("timer", timer("a")),
        ("cron", A::Cron { source: CronSource::Root }),
        ("statistics", A::Statistics),
        ("dns", A::Dns { cert: "a".into() }),
        ("plugin", plugin("a")),
        ("plugin action", A::PluginAction { id: "a".into() }),
    ];
    let locked = ["site", "cert", "order", "nginx", "ufw", "firewalld", "fail2ban", "plugin"];
    let with = |more: &[&'static str]| locked.iter().chain(more).copied().collect::<Vec<_>>();
    let check = |name: &str, state: &State, mut expected: Vec<&str>| {
        let mut refused: Vec<_> = wanted.iter().filter(|(_, a)| state.refused(a)).map(|(n, _)| *n).collect();
        refused.sort_unstable();
        expected.sort_unstable();
        assert_eq!(refused, expected, "{name}");
    };
    let idle = || State {
        host: Some(SHOWCASE_HOSTS[0]),
        ..Default::default()
    };
    check("idle", &idle(), vec![]);
    for (running, expected) in [
        (package(Nginx), with(&["agent stop"])),
        (package(Ufw), with(&["agent stop", "firewall", "revert", "ssh"])),
        (package(Firewalld), with(&["agent stop", "firewall", "revert", "ssh"])),
        (package(fail2ban), with(&["agent stop", "security", "ssh"])),
        (A::Site, with(&["security"])),
        (cert("b"), locked.to_vec()),
        (A::Issue { staging: true }, vec!["order", "staging"]),
        (A::Issue { staging: false }, vec!["order", "staging", "plugin"]),
        (A::Renew, vec!["renew", "plugin"]),
        (plugin("a"), with(&["renew", "agent stop", "plugin action"])),
        (plugin("b"), with(&["renew", "agent stop"])),
        (A::PluginAction { id: "a".into() }, vec!["plugin", "plugin action"]),
        (A::PluginAction { id: "b".into() }, vec![]),
        (A::Firewall, vec!["firewall", "revert", "ssh", "ufw", "firewalld"]),
        (A::Revert, vec!["firewall", "revert", "ssh", "ufw", "firewalld"]),
        (A::Ssh, vec!["firewall", "revert", "ssh", "ufw", "firewalld"]),
        (A::Security, vec!["site", "security", "ssh", "fail2ban"]),
        (service("ssh.service", ServiceAction::Restart), vec!["ssh stop", "ssh start"]),
        (timer("a"), vec!["timer"]),
        (timer("b"), vec![]),
        (A::Cron { source: CronSource::Root }, vec!["cron"]),
        (A::Cron { source: CronSource::User }, vec!["cron"]),
        (A::Statistics, vec!["statistics"]),
        (A::Dns { cert: "a".into() }, vec!["dns"]),
        (A::Dns { cert: "b".into() }, vec![]),
    ] {
        let mut s = idle();
        let name = format!("{running:?}");
        s.work.push(work::Work { id: 1, action: running });
        check(&name, &s, expected);
    }
    let start = |package, action| InstallChunk::Started {
        package,
        installer: Installer::Apt,
        action,
    };
    let mut s = idle();
    s.jobs.install(None, start(Nginx, PackageAction::Check));
    check("a check on the server", &s, with(&["agent stop"]));
    s.jobs.install(None, InstallChunk::Idle);
    s.order_event(IssueState::Running { step: IssueStep::Order }, false, true);
    check("an order on the server", &s, vec!["order", "staging", "plugin"]);
    s.order_event(IssueState::Failed { reason: IssueFault::Aborted }, false, true);
    let mode = RenewMode::Test;
    s.renew(RenewChunk::Started { name: "a".into(), mode }, None, None);
    check("a renewal on the server", &s, vec!["renew", "plugin"]);
    let mut s = idle();
    s.page.guard.control.retry_id = Some("change".into());
    check("an unconfirmed change", &s, vec!["firewall", "ssh", "ufw", "firewalld"]);
    let mut s = idle();
    s.inventory(&[PendingCert {
        cert: "a".into(),
        domains: vec!["a.test".into()],
        deploy: DeployFault::Download,
        validation: Validation::Http,
    }]);
    check("a certificate waiting for its deployment", &s, vec!["cert"]);
    for (staging, renewed, expected) in [
        (false, "a", vec!["order", "staging", "plugin", "cert"]),
        (true, "a", vec!["order", "staging"]),
        (false, "b", vec!["order", "staging", "plugin"]),
    ] {
        let mut s = idle();
        let request = order_request("a.test".into(), String::new(), staging, false, DnsMode::Manual, Some(renewed.into()), None);
        let ticket = s.site_order(request).unwrap();
        s.orders.get_mut(&SHOWCASE_HOSTS[0]).unwrap().task = Some(ticket.to_string());
        s.order_event(IssueState::Running { step: IssueStep::Order }, false, true);
        check("a renewal through an order", &s, expected);
    }
}

#[tokio::test(start_paused = true)]
async fn work_reports_its_end_on_another_page() {
    let (_app, mock, m) = available(0).await;
    m.refresh(false).wait().await;
    let nginx = m.service_rows(0, 200).rows.into_iter().find(|r| r.unit == "nginx.service").unwrap();
    let restart = service(&nginx.unit, ServiceAction::Restart);
    let gate = hold(&mock, 1);
    let work = m.request_service(nginx.clone(), ServiceAction::Restart);
    gate.entered().await;
    assert!(m.refusal(&restart).is_some() && m.refusal(&service("ssh.service", ServiceAction::Restart)).is_none());
    m.show_service_logs(&nginx);
    assert_eq!(m.state().section, ManageSection::Logs);
    m.select_section(ManageSection::Cron);
    m.refresh(false).wait().await;
    assert!(m.refusal(&restart).is_some());
    let version = m.state().work_version;
    gate.release();
    work.wait().await;
    assert!(m.refusal(&restart).is_none() && m.state().work_version != version);
    let issue = m.state().issue.unwrap();
    assert!(issue.action.contains(&nginx.unit) && issue.message == "Permission denied");
}

#[tokio::test(start_paused = true)]
async fn two_jobs_run_and_end_beside_each_other() {
    let (_app, mock, m) = cert::ready(0).await;
    m.select_section(ManageSection::Certs);
    m.refresh(false).wait().await;
    m.renew("example.com".into(), RenewMode::Force).wait().await;
    m.select_section(ManageSection::Sites);
    m.refresh(false).wait().await;
    let output = hold(&mock, 2);
    m.request_package(Package::Nginx, PackageAction::Update).wait().await;
    let both = [ManageAction::Renew, package(Package::Nginx)];
    assert!(both.iter().all(|a| m.refusal(a).is_some()));
    m.select_section(ManageSection::Services);
    m.refresh(false).wait().await;
    assert!(both.iter().all(|a| m.refusal(a).is_some()) && m.package_state().job.is_none());
    output.release();
    later("both ended", || both.iter().all(|a| m.refusal(a).is_none())).await;
    assert_eq!(m.renewal_state().job.unwrap().outcome, Some(RenewOutcome::Renewed));
    m.select_section(ManageSection::Sites);
    assert!(m.package_state().job.unwrap().done.is_some());
}

#[tokio::test(start_paused = true)]
async fn a_failed_start_leaves_no_job_and_no_lock() {
    let (_app, mock, m) = cert::ready(0).await;
    m.select_section(ManageSection::Certs);
    m.refresh(false).wait().await;
    m.renew("example.com".into(), RenewMode::Force).wait().await;
    m.select_section(ManageSection::Sites);
    m.refresh(false).wait().await;
    mock.fail_next(method::MANAGE, crate::backend::BackendError::Unavailable);
    m.request_package(Package::Nginx, PackageAction::Update).wait().await;
    assert_eq!(m.state().issue.unwrap().action, crate::i18n::t("manage-package-update"));
    assert!(m.package_state().job.is_none() && m.refusal(&package(Package::Nginx)).is_none());
    later("renewal seen", || {
        m.renewal_state().job.is_some_and(|j| j.outcome == Some(RenewOutcome::Renewed))
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn a_lost_output_stream_is_opened_again_while_the_job_runs() {
    let (_app, mock, m) = available(0).await;
    m.select_section(ManageSection::Sites);
    m.refresh(false).wait().await;
    let gate = hold(&mock, 1);
    let work = m.request_package(Package::Nginx, PackageAction::Update);
    gate.entered().await;
    mock.fail_next(method::MANAGE, crate::backend::BackendError::Unavailable);
    gate.release();
    work.wait().await;
    until("stream lost", || m.state().issue.is_some()).await;
    let job = m.package_state().job.unwrap();
    assert!(job.done.is_none() && m.refusal(&ManageAction::Site).is_some());
    later("job ended", || m.package_state().job.is_some_and(|j| j.done.is_some())).await;
    assert!(m.refusal(&ManageAction::Site).is_none());
}

#[tokio::test(start_paused = true)]
async fn an_answer_slower_than_the_poll_is_still_accepted() {
    let (_app, mock, m) = available(0).await;
    let gate = hold(&mock, 1);
    let slow = m.refresh(true);
    gate.entered().await;
    let sent = mock.calls().len();
    for _ in 0..3 {
        m.refresh(true).wait().await;
    }
    assert_eq!(mock.calls().len(), sent);
    gate.release();
    slow.wait().await;
    assert!(m.service_state().count > 0);
    m.refresh(true).wait().await;
    assert!(mock.calls().len() > sent + 1);
}

#[tokio::test(start_paused = true)]
async fn another_host_starts_without_the_work_of_the_last() {
    let (app, mock, m) = available(0).await;
    m.refresh(false).wait().await;
    let nginx = m.service_rows(0, 200).rows.into_iter().find(|r| r.unit == "nginx.service").unwrap();
    m.sample_install(InstallChunk::Started {
        package: Package::Ufw,
        installer: Installer::Apt,
        action: PackageAction::Install,
    });
    let gate = hold(&mock, 1);
    let work = m.request_service(nginx, ServiceAction::Restart);
    gate.entered().await;
    let id = SHOWCASE_HOSTS[4];
    app.monitor().sessions(2, [(id, Watched { token: 2, line: Line(2) })].into());
    m.watch(id.to_string());
    until("second host", || m.state().status == ManageStatus::Available).await;
    gate.release();
    work.wait().await;
    let free = [service("nginx.service", ServiceAction::Restart), ManageAction::Firewall, ManageAction::Site];
    assert!(free.iter().all(|a| m.refusal(a).is_none()) && m.state().issue.is_none());
}
