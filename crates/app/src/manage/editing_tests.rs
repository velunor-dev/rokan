use super::*;
use crate::i18n::t;

#[tokio::test(start_paused = true)]
async fn fields_and_original_revision_gate_submission() {
    let (_app, _, m) = available(0).await;
    m.select_section(ManageSection::Sites);
    m.refresh(false).wait().await;
    let row = m.site_list().sites.into_iter().find(|r| r.kind == Some(SiteType::Static)).unwrap();
    m.select_site(&row).wait().await;
    let detail = m.sites_pane(0).detail.unwrap();
    assert_eq!(removable_root(detail.clone()), Some("/var/www/docs.example.com".into()));
    let editor = site_editor(Some(detail.clone()));
    editor.edit(SiteEdit::Domains { text: "local.test".into() });
    assert_eq!(editor.settings().domains, ["local.test"]);
    editor.edit(SiteEdit::Custom { text: "x".repeat(16385) });
    assert_eq!(m.check_draft(editor.clone())[0].field, SiteField::Custom);
    editor.edit(SiteEdit::Custom { text: String::new() });
    assert!(m.check_draft(editor.clone()).is_empty());
    m.bind_site(Some(editor.clone()));
    m.sample_failure(ManageFailure::Conflict { message: "sample".into() });
    let file = m.site_list().sites[0].file.clone();
    m.open_config(file).wait().await;
    let file = m.config_file().unwrap();
    let other = m.save_config(file.path, file.digest, FileChange::Save { content: file.content + "\n" });
    other.wait().await;
    assert!(m.edit_result(other).saved.is_some());
    let rejected = m.save_site(editor.clone(), vec![]);
    rejected.wait().await;
    assert!(m.edit_result(rejected).failure.unwrap().conflict);
    let work = m.save_site(editor.clone(), vec![]);
    work.wait().await;
    assert!(m.edit_result(work).saved.is_some());
    let work = m.save_site(
        editor.clone(),
        vec![SiteUser {
            name: "unexpected".into(),
            password: None,
        }],
    );
    work.wait().await;
    let rejected = m.edit_result(work);
    assert!(rejected.saved.is_none() && rejected.failure.is_some_and(|f| !f.conflict));
    let work = m.save_site(editor.clone(), vec![]);
    work.wait().await;
    assert!(m.edit_result(work).failure.unwrap().conflict);
    assert_eq!(editor.settings().domains, ["local.test"]);
    let mut custom = detail;
    custom.settings.root = Some("/srv/docs".into());
    assert_eq!(removable_root(custom), None);
}

#[tokio::test(start_paused = true)]
async fn config_revision_and_site_options() {
    let (_app, _, m) = available(0).await;
    m.select_section(ManageSection::Sites);
    m.refresh(false).wait().await;
    let path = m.site_list().sites[0].file.clone();
    m.open_config(path.clone()).wait().await;
    let file = m.config_file().unwrap();
    m.site_file_write(
        path.clone(),
        file.digest.clone(),
        FileChange::Save {
            content: file.content.clone() + "\n",
        },
    )
    .await
    .unwrap();
    let work = m.save_config(path.clone(), file.digest.clone(), FileChange::Save { content: "# local".into() });
    work.wait().await;
    assert_eq!(m.edit_result(work).failure.unwrap().message, t("ui-site-conflict"));
    assert_eq!(m.config_file().unwrap().digest, file.digest);
    m.open_config(path.clone()).wait().await;
    let fresh = m.config_file().unwrap();
    assert_eq!(fresh.content, file.content + "\n");
    let work = m.save_config(path.clone(), fresh.digest, FileChange::Save { content: fresh.content + "\n" });
    work.wait().await;
    assert!(m.config_file().is_none());
    assert!(m.edit_result(work).saved.is_some());
    let work = m.save_config(path.clone(), file.digest, FileChange::Save { content: "unsaved".into() });
    work.wait().await;
    let rejected = m.edit_result(work);
    assert!(rejected.saved.is_none() && rejected.failure.is_some_and(|f| f.conflict));
}
#[test]
fn order_validation_and_renewal_boundaries() {
    for (domains, email, ok) in [
        ("bad", "", false),
        ("127.0.0.1", "", false),
        ("same.test\nSame.test.", "", false),
        ("*.Example.test.", "invalid", false),
        ("*.Example.test.", "ops@example.test", true),
    ] {
        let c = check_order(domains.into(), email.into());
        assert_eq!(c.problem.is_none(), ok);
        if ok {
            assert!(c.wildcard);
            assert_eq!(c.names, ["*.example.test"]);
        }
    }
    assert!(early_renewal(100, 190, 160));
    assert!(!early_renewal(100, 190, 161));
}

#[tokio::test(start_paused = true)]
async fn manual_dns_is_owned_and_order_close_is_not_a_global_abort() {
    let (_app, _, m) = cert::ready(0).await;
    m.select_section(ManageSection::Certs);
    m.refresh(false).wait().await;
    m.request_certificate();
    let ticket = m.order_state().current.unwrap().ticket;
    let input = order_request(
        "example.test\n*.example.test".into(),
        "ops@example.test".into(),
        true,
        false,
        DnsMode::Manual,
        None,
        None,
    );
    assert_eq!(input.dns, Some(DnsMode::Manual));
    drop(m.start_order(ticket, input));
    until("manual records", || m.order_state().current.is_some_and(|o| o.records.len() == 2)).await;
    let o = m.order_state().current.unwrap();
    assert_eq!(o.records[0].name, o.records[1].name);
    m.close_order(ticket);
    m.select_section(ManageSection::Services);
    m.select_section(ManageSection::Certs);
    m.watch_job(Stream::Order, true);
    until("owned abort", || {
        m.order_state()
            .current
            .is_some_and(|o| matches!(o.state, Some(IssueState::Failed { reason: IssueFault::Aborted })))
    })
    .await;
    assert!(!m.order_state().visible);
}

#[tokio::test(start_paused = true)]
async fn upload_tickets_are_single_use_and_select_the_returned_binding() {
    let (_app, _, m) = cert::ready(0).await;
    m.select_section(ManageSection::Certs);
    m.refresh(false).wait().await;
    let stale = m.begin_upload(None);
    m.cancel_upload(stale);
    m.submit_upload(stale, "first".into(), "fixture".into(), false).wait().await;
    assert!(m.upload_state().is_none());
    let ticket = m.begin_upload(None);
    let other = m.cert_upload(None, "first".into(), "fixture".into(), false).await.unwrap();
    m.submit_upload(ticket, "second".into(), "fixture".into(), false).wait().await;
    let id = m.upload_state().unwrap().saved.unwrap();
    assert_ne!(id, other.id);
    assert!(m.cert_list().certs.iter().any(|c| c.binding == Some(CertRef::Rokan { id: id.clone() })));
    let home = tempfile::tempdir().unwrap();
    let file = home.path().join("chain.pem");
    let read = |path: &std::path::Path| read_upload(path.to_string_lossy().into()).map_err(|e| e.to_string());
    for (bytes, refused) in [
        (vec![b'a'; 65536], None),
        (vec![b'a'; 65537], Some("manage-cert-too-large")),
        (vec![0xff], Some("manage-cert-unreadable")),
    ] {
        std::fs::write(&file, &bytes).unwrap();
        let expected = refused.map_or_else(|| Ok(String::from_utf8(bytes).unwrap()), |key| Err(crate::i18n::t(key)));
        assert_eq!(read(&file), expected);
    }
    assert_eq!(read(home.path()), Err(crate::i18n::t("ui-cert-regular")));
    assert!(private_pem("-----BEGIN CERTIFICATE-----\n-----BEGIN EC PRIVATE KEY-----\nmock"));
    assert!(!private_pem("-----BEGIN CERTIFICATE-----\nmock"));
}

#[tokio::test(start_paused = true)]
async fn remote_frames_and_inventory_keep_retry_identity() {
    let (_app, _, m) = available(0).await;
    for state in [
        IssueState::Done {
            cert: "saved".into(),
            staging: false,
            bound: None,
        },
        IssueState::Failed {
            reason: IssueFault::Probe {
                domain: "example.test".into(),
                status: Some(404),
                body: String::new(),
            },
        },
    ] {
        let mut s = State {
            host: Some(SHOWCASE_HOSTS[0]),
            ..Default::default()
        };
        assert!(!s.order_event(state.clone(), false, false));
        let o = s.orders.get(&SHOWCASE_HOSTS[0]).unwrap();
        assert!(o.pane.current.is_none());
        assert!(s.order_event(state.clone(), false, true));
        let j = s.orders[&SHOWCASE_HOSTS[0]].pane.current.as_ref().unwrap();
        assert!(j.observing && j.state == Some(state));
    }
    m.inner.state.lock().unwrap().inventory(&[PendingCert {
        cert: "A".into(),
        domains: vec!["a.example.test".into()],
        deploy: DeployFault::Download,
        validation: Validation::Http,
    }]);
    let pane = m.order_state();
    assert!(pane.current.is_none());
    let j = &pane.retries["A"];
    assert_eq!(j.request.as_ref().unwrap().domains, ["a.example.test"]);
    assert_eq!(j.flags().undeployed.as_deref(), Some("A"));
    assert_eq!(m.deployment_failure(DeployFault::Download, false), t("manage-issue-download"));
    for (renewal, key) in [(false, "ui-issue-undeployed"), (true, "ui-issue-renew-not-deployed")] {
        assert_eq!(
            m.deployment_failure(DeployFault::Config, renewal),
            crate::i18n::tf(key, &[("reason", crate::i18n::Arg::Str(t("ui-issue-config")))])
        );
    }
    m.inner.state.lock().unwrap().inventory(&[]);
    assert!(m.order_state().retries.is_empty());
}

#[tokio::test(start_paused = true)]
async fn retry_key_challenge_expires_and_failures_keep_their_kind() {
    let (_app, _, m) = cert::ready(0).await;
    m.select_section(ManageSection::Certs);
    m.refresh(false).wait().await;
    let ticket = m.begin_upload(None);
    for confirm in [false, true] {
        m.sample_failure(ManageFailure::Certificate {
            fault: UploadProblem::Other,
            message: "uncovered".into(),
            uncovered: vec!["api.example.com".into()],
        });
        m.submit_upload(ticket, "chain".into(), "fixture".into(), confirm).wait().await;
        assert_eq!(m.upload_state().unwrap().uncovered.is_empty(), confirm);
    }
    m.submit_upload(ticket, "chain".into(), "fixture".into(), true).wait().await;
    assert!(m.upload_state().unwrap().saved.is_none());
    m.cancel_upload(ticket);
    assert!(m.upload_state().is_none());
    use rokan_core::collect::sites::CertFault::*;
    for (fault, problem) in [
        (Order, UploadProblem::Order),
        (Expired, UploadProblem::Expired),
        (NotYetValid, UploadProblem::Early),
        (Mismatch, UploadProblem::Key),
        (KeyEncrypted, UploadProblem::Key),
        (KeyKind, UploadProblem::Key),
        (Key, UploadProblem::Key),
    ] {
        assert!(matches!(ManageFailure::agent(wire::ManageError::Cert{fault}),ManageFailure::Certificate{fault:kind,..} if kind==problem));
    }
}

#[tokio::test(start_paused = true)]
async fn cloud_orders_reuse_the_confirmed_account() {
    use crate::backend::Backend;
    let (_app, mock, m) = cert::ready(0).await;
    m.select_section(ManageSection::Certs);
    m.refresh(false).wait().await;
    let secret = mock
        .platform_secrets()
        .await
        .unwrap()
        .into_iter()
        .find(|(s, _)| s.platform == rokan_core::platform_secrets::Platform::Cloudflare)
        .unwrap()
        .0
        .id;
    let provider = DnsMode::Cloudflare {
        secret: secret.to_string(),
        variable: "CLOUDFLARE_API_TOKEN".into(),
    };
    let input = order_request("*.Example.test.".into(), String::new(), false, false, provider.clone(), None, None);
    m.request_certificate();
    let ticket = m.order_state().current.unwrap().ticket;
    m.start_order(ticket, input).wait().await;
    until("issued", || m.cert_list().certs.iter().any(|c| c.dns.as_ref() == Some(&provider))).await;
    let cert = m.cert_list().certs.into_iter().find(|c| c.dns.as_ref() == Some(&provider)).unwrap();
    m.close_order(ticket);
    m.request_renewal(cert.clone(), false).wait().await;
    assert!(m.order_state().current.is_none());
    m.request_renewal(cert.clone(), true).wait().await;
    let req = m.order_state().current.unwrap().request.unwrap();
    assert_eq!(req.domains, ["*.example.test"]);
    assert_eq!(req.dns, Some(provider));
    let Some(CertRef::Rokan { id }) = cert.binding else { panic!() };
    assert_eq!(req.renew.as_ref(), Some(&id));
    until(
        "renewed",
        || matches!(m.order_state().current.unwrap().state,Some(IssueState::Done{cert,staging:false,bound:None})if cert==id),
    )
    .await;
}

#[tokio::test(start_paused = true)]
async fn pending_http_orders_stay_with_their_host_and_site_revision() {
    let (_app, _, m) = available(0).await;
    m.select_section(ManageSection::Sites);
    let name = "shop.example.test".to_string();
    let site = IssueSite {
        name: name.clone(),
        revision: 7,
        port: 8443,
        redirect: true,
        hsts: true,
        http2: true,
    };
    let req = order_request(name.clone(), String::new(), false, false, DnsMode::Manual, None, Some(site));
    m.sample_order(IssueState::Running { step: IssueStep::Probe }, false, Some(req));
    let ticket = m.order_state().current.unwrap().ticket;
    m.close_order(ticket);
    m.resume_order(name.clone(), 8).wait().await;
    assert!(!m.order_state().visible);
    let before = m.streaming(Stream::Order);
    m.resume_order(name.clone(), 7).wait().await;
    assert_eq!(m.streaming(Stream::Order), before);
    assert!(m.inner.state.lock().unwrap().orders[&SHOWCASE_HOSTS[0]].task.is_none());
    assert!(m.order_state().visible);
    m.sample_order(
        IssueState::Done {
            cert: "saved".into(),
            staging: false,
            bound: None,
        },
        false,
        None,
    );
    let job = m.order_state().sites[&name].clone();
    assert!(job.flags().kept);
    assert_eq!(job.request.unwrap().site.unwrap().port, 8443);
    m.watch(SHOWCASE_HOSTS[1].to_string());
    assert!(m.order_state().sites.is_empty());
    m.watch(SHOWCASE_HOSTS[0].to_string());
    until("first host", || m.state().status == ManageStatus::Available).await;
    assert_eq!(m.order_state().sites[&name].ticket, ticket);
    m.sample_order(
        IssueState::WaitingDns {
            records: vec![],
            deadline: 999,
        },
        false,
        None,
    );
    let observed = m.order_state().current.unwrap();
    assert!(observed.observing);
    m.close_order(observed.ticket);
    assert!(!m.order_state().current.unwrap().checking);
}

#[tokio::test(start_paused = true)]
async fn report_windows_and_retention() {
    let (_app, mock, m) = available(0).await;
    m.select_section(ManageSection::Sites);
    m.refresh(false).wait().await;
    m.set_sample_time(Some(1000));
    let rows = m.site_list().sites;
    let api = rows.iter().find(|r| r.kind == Some(SiteType::Proxy)).unwrap().clone();
    m.select_site(&api).wait().await;
    let calls = || mock.calls().iter().filter(|c| c.contains("manage.")).count();
    let start = calls();
    m.show_stats(None, StatsRange::Last7).wait().await;
    assert_eq!(m.current_report().unwrap().series.len(), 7);
    assert_eq!(calls(), start + 1);
    m.show_stats(None, StatsRange::Today).wait().await;
    assert!(m.current_report().unwrap().hourly);
    assert_eq!(calls(), start + 2);
    m.show_stats(Some(api.clone()), StatsRange::Today).wait().await;
    assert!(m.stats_state().visible && m.stats_state().row == Some(api.clone()));
    assert_eq!(calls(), start + 3);
    m.set_sample_time(Some(1029));
    m.show_stats(None, StatsRange::Last7).wait().await;
    assert_eq!(m.current_report().unwrap().series.len(), 7);
    assert_eq!(calls(), start + 3);
    m.set_sample_time(Some(1030));
    m.show_stats(None, StatsRange::Last7).wait().await;
    assert_eq!(calls(), start + 4);
    m.show_stats(Some(api.clone()), StatsRange::Today).wait().await;
    m.show_stats_detail(StatsDetail::Errors).wait().await;
    assert!(!m.current_errors().unwrap().is_empty());
    let count = calls();
    m.show_stats(Some(api), StatsRange::Today).wait().await;
    assert_eq!(calls(), count);
    m.refresh(false).wait().await;
    assert!(m.sites_pane(0).detail.is_some() && calls() > count + 1);
    m.hide_stats();
    assert!(!m.stats_state().visible);
    for (kind, key, disabled) in [(None, "ui-stats-manual", false), (Some(SiteType::Redirect), "ui-stats-empty", true)] {
        let row = rows.iter().find(|r| r.kind == kind).unwrap();
        m.show_stats(Some(row.clone()), StatsRange::Today).wait().await;
        let pane = m.stats_state();
        assert_eq!(pane.message, Some(t(key)));
        assert_eq!(pane.disabled, disabled);
    }
    m.open_stats_settings().wait().await;
    assert_eq!(m.stats_state().retention, "30");
    m.save_stats_settings("365".into()).wait().await;
    m.open_stats_settings().wait().await;
    assert_eq!(m.stats_state().retention, "365");
    m.unwatch();
    assert!(!m.stats_state().visible && m.current_report().is_none() && m.current_errors().is_none());
    for (days, valid) in [("0", false), ("366", false), ("", false), ("365", true)] {
        assert_eq!(check_retention(days.into()).is_some(), valid);
    }
}

#[tokio::test(start_paused = true)]
async fn stats_reads_are_independent_and_explicit_refresh_invalidates_same_list() {
    let (_app, mock, m) = available(0).await;
    m.select_section(ManageSection::Sites);
    m.refresh(false).wait().await;
    let row = m.site_list().sites.into_iter().find(|r| r.kind == Some(SiteType::Proxy)).unwrap();
    m.select_site(&row).wait().await;
    let version = m.state().stats_version;
    drop(m.show_stats(Some(row.clone()), StatsRange::Today));
    m.open_stats_settings().wait().await;
    until("report while opening settings", || m.current_report().is_some()).await;
    assert!(m.stats_state().editing && m.state().stats_version > version);
    let version = m.state().stats_version;
    m.open_stats_settings().wait().await;
    assert_eq!(m.state().stats_version, version);
    drop(m.show_stats_detail(StatsDetail::Errors));
    m.open_stats_settings().wait().await;
    until("errors while opening settings", || m.current_errors().is_some()).await;
    let version = m.state().stats_version;
    m.refresh(false).wait().await;
    assert!(m.sites_pane(0).detail.is_some() && m.current_report().is_some() && m.current_errors().is_some());
    assert!(m.state().stats_version > version);
    let calls = || mock.calls().iter().filter(|c| c.contains("manage.")).count();
    let count = calls();
    m.show_stats(Some(row), StatsRange::Today).wait().await;
    assert_eq!(calls(), count);
    let shown = m.stats_state();
    m.inner.state.lock().unwrap().page.locale = "old";
    m.state();
    let renewed = m.stats_state();
    assert!(renewed.report_version > shown.report_version && renewed.errors_version > shown.errors_version);
}

#[tokio::test(start_paused = true)]
async fn site_order_can_be_withdrawn_before_http_save_finishes() {
    for (late, back) in [(false, false), (true, false), (true, true)] {
        let (_app, mock, m) = available(0).await;
        m.select_section(ManageSection::Sites);
        m.refresh(false).wait().await;
        let editor = site_editor(None);
        let name = "pending.example.test".to_string();
        for change in [
            SiteEdit::Name { text: name.clone() },
            SiteEdit::Domains { text: name.clone() },
            SiteEdit::Routes {
                kind: SiteType::Proxy,
                proxies: vec![SiteProxy {
                    path: "/".into(),
                    target: "http://localhost:8080".into(),
                    websocket: false,
                }],
                rules: vec![],
                root: String::new(),
                index: String::new(),
                redirect: SiteRedirect {
                    target: String::new(),
                    permanent: true,
                    keep_path: true,
                },
            },
            SiteEdit::Listen {
                http: "80".into(),
                https: true,
                port: "443".into(),
                binding: None,
                issue: true,
                redirect: true,
                hsts: false,
                http2: true,
            },
        ] {
            editor.edit(change);
        }
        m.bind_site(Some(editor.clone()));
        assert!(m.check_draft(editor.clone()).is_empty());
        let action = ManageAction::Issue { staging: true };
        m.inner.state.lock().unwrap().work.push(work::Work { id: 0, action });
        assert!(m.save_site(editor.clone(), vec![]).ticket.is_none());
        assert!(m.order_state().current.is_none());
        m.inner.state.lock().unwrap().work.clear();
        m.sample_failure(ManageFailure::invalid());
        let rejected = m.save_site(editor.clone(), vec![]);
        rejected.wait().await;
        assert!(m.edit_result(rejected).failure.is_some());
        assert!(m.order_state().current.is_none() && m.order_state().sites.is_empty());
        let gate = hold(&mock, if late { 2 } else { 1 });
        let save = m.save_site(editor.clone(), vec![]);
        let job = m.order_state().current.unwrap();
        assert_eq!(job.state, Some(IssueState::Idle));
        gate.entered().await;
        m.close_order(job.ticket);
        m.select_section(ManageSection::Services);
        if back {
            m.select_section(ManageSection::Sites);
            m.refresh(false).wait().await;
            until("server without an order", || !m.streaming(Stream::Order)).await;
            assert_eq!(m.order_state().current.unwrap().ticket, job.ticket);
            m.select_section(ManageSection::Services);
        }
        gate.release();
        drop(save);
        until("late task", || m.inner.state.lock().unwrap().orders[&SHOWCASE_HOSTS[0]].task.is_some()).await;
        assert!(!m.streaming(Stream::Order) && !m.working());
        m.select_section(ManageSection::Sites);
        m.watch_job(Stream::Order, true);
        tokio::time::advance(std::time::Duration::from_secs(1)).await;
        until("issued without binding", || m.order_state().current.is_some_and(|j| j.flags().kept)).await;
        let j = m.order_state().sites[&name].clone();
        assert_eq!(j.ticket, job.ticket);
        assert_ne!(j.request.unwrap().site.unwrap().revision, 0);
    }
}

#[tokio::test(start_paused = true)]
async fn certbot_and_orders_run_beside_each_other() {
    let (_app, _, m) = available(4).await;
    m.select_section(ManageSection::Certs);
    m.refresh(false).wait().await;
    let name = m.cert_list().certs.into_iter().find_map(|c| c.certbot.map(|b| b.name)).unwrap();
    m.sample_order(IssueState::Running { step: IssueStep::Account }, false, None);
    let renewal = m.renew(name, RenewMode::Normal);
    assert!(renewal.ticket.is_some());
    renewal.wait().await;
    m.sample_order(IssueState::Idle, false, None);
    m.request_certificate();
    let ticket = m.order_state().current.unwrap().ticket;
    let input = order_request("new.example.test".into(), String::new(), false, false, DnsMode::Manual, None, None);
    assert!(m.start_order(ticket, input).ticket.is_some());
}

#[tokio::test(start_paused = true)]
async fn an_order_whose_stream_is_lost_is_only_observed() {
    let (_app, mock, m) = available(0).await;
    m.select_section(ManageSection::Certs);
    m.refresh(false).wait().await;
    m.request_certificate();
    let ticket = m.order_state().current.unwrap().ticket;
    let gate = hold(&mock, 1);
    let input = order_request("lost.example.test".into(), String::new(), false, true, DnsMode::Manual, None, None);
    let work = m.start_order(ticket, input);
    gate.entered().await;
    mock.fail_next(method::MANAGE, crate::backend::BackendError::Unavailable);
    gate.release();
    work.wait().await;
    later("the order again", || {
        matches!(m.order_state().current.unwrap().state, Some(IssueState::WaitingDns { .. }))
    })
    .await;
    let job = m.order_state().current.unwrap();
    assert!(job.ticket == ticket && job.observing);
    assert!(m.continue_order(ticket, true, false).ticket.is_none());
}

#[tokio::test(start_paused = true)]
async fn detached_site_never_adopts_an_unrelated_order() {
    for (remote, failed) in [(false, false), (true, false), (false, true)] {
        let (_app, mock, m) = available(0).await;
        let name = "first.example.test".to_string();
        let site = IssueSite {
            name: name.clone(),
            revision: 7,
            port: 443,
            redirect: true,
            hsts: false,
            http2: true,
        };
        let req = order_request(name.clone(), String::new(), false, false, DnsMode::Manual, None, Some(site));
        m.sample_order(IssueState::Running { step: IssueStep::Probe }, false, Some(req));
        let ticket = m.order_state().current.unwrap().ticket;
        {
            let mut s = m.inner.state.lock().unwrap();
            s.orders.get_mut(&SHOWCASE_HOSTS[0]).unwrap().task = Some("old".into());
            s.detach_order();
        }
        if failed {
            m.sample_order(IssueState::Failed { reason: IssueFault::Aborted }, false, None);
            assert!(m.order_state().sites[&name].observing);
            let work = m.resume_order(name, 7);
            assert!(work.ticket.is_some());
            work.wait().await;
            assert!(!m.order_state().current.unwrap().observing);
            continue;
        }
        let other = if remote {
            Some(
                m.cert_issue(order_request(
                    "other.example.test".into(),
                    String::new(),
                    true,
                    true,
                    DnsMode::Manual,
                    None,
                    None,
                ))
                .await
                .unwrap(),
            )
        } else {
            None
        };
        let lookups = || mock.calls().iter().filter(|c| c.ends_with("manage.cert_issue_view")).count();
        if remote {
            until("other client", || lookups() > 0).await;
        }
        let n = lookups();
        m.watch_job(Stream::Order, true);
        if let Some(id) = other {
            until("other order", || {
                m.order_state()
                    .current
                    .is_some_and(|j| j.observing && matches!(j.state, Some(IssueState::WaitingDns { .. })))
            })
            .await;
            let j = m.order_state().current.unwrap();
            assert_ne!(j.ticket, ticket);
            assert!(j.request.is_none());
            m.cert_issue_continue(id, true).await.unwrap();
        }
        until("idle or aborted", || !m.streaming(Stream::Order)).await;
        assert_eq!(lookups(), n + 2);
        let old = m.order_state().sites[&name].clone();
        assert_eq!(old.state, Some(IssueState::Idle));
        let work = m.resume_order(name, 7);
        assert!(work.ticket.is_some());
        work.wait().await;
        let retry = m.order_state().current.unwrap();
        assert!(!retry.observing && retry.ticket == ticket);
    }
}

#[test]
fn order_progress_follows_the_state() {
    use StepMark::*;
    let site = IssueSite {
        name: "shop".into(),
        revision: 1,
        port: 443,
        redirect: true,
        hsts: false,
        http2: true,
    };
    let job = |state, dns: Option<DnsMode>, site| OrderJob {
        state: Some(state),
        request: Some(order_request(
            "a.test\nb.test".into(),
            String::new(),
            false,
            dns.is_some(),
            dns.unwrap_or(DnsMode::Manual),
            None,
            site,
        )),
        records: vec![DnsRecord {
            name: "_acme-challenge.a.test".into(),
            value: "v".into(),
        }],
        ..Default::default()
    };
    let cloud = || {
        Some(DnsMode::Cloudflare {
            secret: "s".into(),
            variable: "v".into(),
        })
    };
    let marks = |job: &OrderJob| order_progress(job, None, false).steps.iter().map(|s| s.mark).collect::<Vec<_>>();
    let running = |step| IssueState::Running { step };
    let waiting = || IssueState::WaitingDns { records: vec![], deadline: 9 };
    let failed = |status| IssueState::Failed {
        reason: IssueFault::Probe {
            domain: "a.test".into(),
            status,
            body: String::new(),
        },
    };

    let mut http = job(running(IssueStep::Account), None, None);
    assert_eq!(marks(&http), [Complete, Running, Next, Next, Next, Next, Next]);
    assert!(order_progress(&http, None, false).steps[0].detail.as_ref().unwrap().contains("b.test"));
    http.deploying = Some("c".into());
    http.state = Some(running(IssueStep::Deploy));
    assert_eq!(marks(&http), [Running]);
    assert_eq!(marks(&job(running(IssueStep::Account), cloud(), None)).len(), 6);

    let manual = order_progress(&job(waiting(), Some(DnsMode::Manual), None), None, false);
    assert_eq!(manual.steps.len(), 3);
    assert_eq!(manual.steps[2].deadline, Some(9));
    assert_eq!(manual.steps[2].title, t("ui-issue-waiting"));
    assert!(manual.records_title.is_some());
    let automatic = order_progress(&job(waiting(), cloud(), None), None, false);
    assert_eq!(
        automatic.steps.iter().map(|s| s.mark).collect::<Vec<_>>(),
        [Complete, Complete, Complete, Running, Next, Next, Next]
    );
    assert_eq!(automatic.steps[3].title, t("ui-issue-checking"));
    assert!(automatic.records_title.is_none());

    for (status, advice) in [
        (Some(404), "ui-issue-probe-missing"),
        (Some(301), "ui-issue-probe-note"),
        (None, "ui-issue-probe-note"),
    ] {
        let failure = order_progress(&job(failed(status), None, None), None, false).failure.unwrap();
        assert_eq!(failure.title, t("ui-issue-no-order"));
        assert!(failure.detail.unwrap().ends_with(&t(advice)));
    }
    let issued = |deploy| {
        let state = IssueState::Issued { cert: "c".into(), deploy };
        order_progress(&job(state, None, None), None, false).failure.unwrap().detail
    };
    assert_eq!(issued(DeployFault::Download), None);
    assert_eq!(issued(DeployFault::Reload), Some(t("ui-issue-undeployed-note")));
    assert!(issued(DeployFault::Config).unwrap().ends_with(&t("ui-issue-no-output")));

    let done = |bound| IssueState::Done {
        cert: "c".into(),
        staging: false,
        bound,
    };
    for (state, expected) in [
        (IssueState::Idle, [Running, Next, Next]),
        (running(IssueStep::Order), [Complete, Running, Next]),
        (running(IssueStep::Deploy), [Complete, Complete, Running]),
        (failed(Some(404)), [Complete, Failed, Next]),
        (
            IssueState::Issued {
                cert: "c".into(),
                deploy: DeployFault::Bind,
            },
            [Complete, Complete, Failed],
        ),
        (done(None), [Complete, Complete, Next]),
        (done(Some(BindOutcome::Conflict)), [Complete, Complete, Failed]),
        (done(Some(BindOutcome::Bound)), [Complete, Complete, Complete]),
    ] {
        assert_eq!(marks(&job(state, None, Some(site.clone()))), expected);
    }
    let mut stopped = job(running(IssueStep::Order), None, Some(site));
    stopped.message = Some("lost".into());
    assert_eq!(marks(&stopped), [Complete, Failed, Next]);
}

#[test]
fn a_failed_renewal_names_the_reason_and_the_next_attempt() {
    let meta = |ok, reason, next_attempt| IssuedMeta {
        validation: Validation::Http,
        staging_account: false,
        auto_renew: true,
        last_attempt: Some(Attempt { at: 1, ok, reason }),
        next_attempt,
    };
    assert!(renewal_failure(&meta(true, None, None)).is_none());
    let plain = renewal_failure(&meta(false, None, None)).unwrap();
    assert!(plain.title.contains(&t("ui-failed")));
    assert_eq!(plain.detail, Some(t("ui-issue-previous")));
    let reason = IssueFault::Authorization { detail: "404".into() };
    let detail = renewal_failure(&meta(false, Some(reason), Some(9))).unwrap().detail.unwrap();
    assert!(detail.starts_with("404 ") && detail.contains(&manage_time(9, false)));
}

#[tokio::test(start_paused = true)]
async fn a_config_names_its_sites_and_its_error_line() {
    let (_app, _, m) = available(0).await;
    let mut site = m.sites().await.unwrap().sites.remove(0);
    site.file = "/a".into();
    site.domains = vec!["mail.test".into()];
    site.ports = "80, 443".into();
    let mut file = SiteFile {
        path: "/a".into(),
        content: String::new(),
        digest: String::new(),
        sites: vec!["mail.test".into()],
        backups: vec![],
    };
    assert_eq!(site_impact(&file, std::slice::from_ref(&site)), None);
    let mut first = site.clone();
    (first.domains, first.ports) = (vec!["z.test".into()], "8443".into());
    site.line = first.line + 9;
    file.sites = ["z.test", "mail.test", "_ (8080)", "odd (x)"].map(String::from).into();
    let text = site_impact(&file, &[site, first]).unwrap();
    for (name, port) in [("mail.test", "80, 443"), ("z.test", "8443"), ("_", "8080")] {
        let named = crate::i18n::tf(
            "ui-site-port-name",
            &[("name", crate::i18n::Arg::Str(name.into())), ("port", crate::i18n::Arg::Str(port.into()))],
        );
        assert!(text.contains(&named), "{text}");
    }
    assert!(text.contains("odd (x)"));
    let error = |file: &str, line: u32| format!("nginx: [emerg] unknown directive \"x\" in {file}:{line}\n");
    let warning = "nginx: [warn] conflicting server name \"b\" on 0.0.0.0:80, ignored in /etc/nginx/conf.d/a b.conf:4\n";
    for (detail, line) in [
        (
            error("/etc/nginx/conf.d/a b.conf", 12) + "nginx: configuration file /etc/nginx/nginx.conf test failed",
            Some(12),
        ),
        (error("/etc/nginx/b.conf", 4) + &error("/etc/nginx/conf.d/a b.conf", 20), Some(20)),
        (
            error("/etc/nginx/sites-enabled/a b.conf", 7) + &error("/etc/nginx/conf.d/a b.conf", 20),
            Some(20),
        ),
        (error("/etc/nginx/sites-enabled/a b.conf", 7), Some(7)),
        (warning.to_owned() + &error("/etc/nginx/b.conf", 4), None),
        ("timeout".into(), None),
        ("nginx: [emerg] bind() to 0.0.0.0:80 failed (98: Address already in use)".into(), None),
    ] {
        let failure = ManageFailure::agent(wire::ManageError::Rejected { output: detail.clone() });
        let failure = DraftFailure::new(failure, None, Some("/etc/nginx/conf.d/a b.conf"));
        assert_eq!(failure.line, line, "{detail}");
    }
}

#[test]
fn switching_the_frequency_keeps_a_usable_schedule() {
    let schedule = parse_cron("*/45 * * * *".into());
    assert_eq!(schedule.every, 45);
    let hours = switch_frequency(schedule.clone(), CronFrequency::Hours);
    assert_eq!((hours.frequency, hours.every), (CronFrequency::Hours, 1));
    let mut custom = switch_frequency(schedule, CronFrequency::Custom);
    assert_eq!(custom.original, "*/45 * * * *");
    custom.original = "30 4 * * *".into();
    let daily = switch_frequency(custom, CronFrequency::Daily);
    assert_eq!((daily.hour, daily.minute), (4, 30));
}

#[tokio::test(start_paused = true)]
async fn opening_the_order_of_a_site_decides_what_is_left() {
    let (_app, mock, m) = available(0).await;
    m.select_section(ManageSection::Sites);
    m.refresh(false).wait().await;
    let row = m.site_list().sites.into_iter().find(|s| s.name.as_deref() == Some("old.example.net")).unwrap();
    m.select_site(&row).wait().await;
    let detail = m.sites_pane(0).detail.unwrap();
    assert!(detail.settings.https.is_none());
    assert_eq!(m.open_site_order(), SiteOrder::Shown);
    let fresh = m.order_state().current.unwrap();
    assert!(fresh.state.is_none() && fresh.request.unwrap().domains == detail.settings.domains);
    m.close_order(fresh.ticket);

    let site = |revision| IssueSite {
        name: detail.settings.name.clone(),
        revision,
        port: 443,
        redirect: true,
        hsts: false,
        http2: true,
    };
    let order = |state, revision| {
        let domains = detail.settings.domains.join("\n");
        let request = order_request(domains, String::new(), false, false, DnsMode::Manual, None, Some(site(revision)));
        m.sample_order(state, false, Some(request));
        m.close_order(m.order_state().current.unwrap().ticket);
        m.open_site_order()
    };
    let done = |bound| IssueState::Done {
        cert: "c".into(),
        staging: false,
        bound,
    };
    let issued = || IssueState::Issued {
        cert: "c".into(),
        deploy: DeployFault::Download,
    };
    let now = detail.revision;
    let sent = |name: &str| mock.calls().iter().filter(|c| c.ends_with(name)).count();
    let bind = SiteOrder::Bind {
        cert: "c".into(),
        site: site(now),
    };
    assert_eq!(order(done(None), now), bind);
    assert_eq!(order(done(None), now + 1), SiteOrder::Edit);
    assert_eq!(order(done(Some(BindOutcome::Conflict)), now), SiteOrder::Edit);
    assert_eq!(order(issued(), now + 1), SiteOrder::Edit);
    assert_eq!((sent("cert_issue_deploy"), sent("cert_issue")), (0, 0));
    assert_eq!(order(issued(), now), SiteOrder::Shown);
    until("deployed", || sent("cert_issue_deploy") == 1).await;
}

#[tokio::test(start_paused = true)]
async fn an_order_checks_the_site_again_when_it_starts() {
    let (_app, mock, m) = available(0).await;
    m.select_section(ManageSection::Sites);
    m.refresh(false).wait().await;
    let row = m.site_list().sites.into_iter().find(|s| s.name.as_deref() == Some("old.example.net")).unwrap();
    let site = IssueSite {
        name: row.name.unwrap(),
        revision: row.revision.unwrap() + 1,
        port: 443,
        redirect: true,
        hsts: false,
        http2: true,
    };
    let request = order_request(row.domains.join("\n"), String::new(), false, false, DnsMode::Manual, None, Some(site));
    let failed = IssueState::Failed { reason: IssueFault::Aborted };
    m.sample_order(failed, false, Some(request.clone()));
    let ticket = m.order_state().current.unwrap().ticket;
    let before = mock.calls().len();
    assert!(m.start_order(ticket, request.clone()).ticket.is_none());
    assert_eq!(mock.calls().len(), before);
    assert_eq!(m.order_state().current.unwrap().message, Some(t("ui-site-conflict")));
    m.revise_order(ticket);
    let next = m.order_state().current.unwrap();
    assert!(next.ticket != ticket && next.state.is_none() && next.request == Some(request));
}

#[tokio::test(start_paused = true)]
async fn another_language_reads_the_lists_again() {
    let (_app, _, m) = available(0).await;
    m.refresh(false).wait().await;
    let (sites, certs) = (m.site_list(), m.cert_list());
    {
        let mut s = m.inner.state.lock().unwrap();
        s.sites.as_mut().unwrap().sites[0].type_text = "old".into();
        s.certs.as_mut().unwrap().certs.clear();
        s.page.locale = "old";
    }
    m.state();
    until("sites", || {
        m.site_list().sites[0].type_text == sites.sites[0].type_text && m.cert_list().certs.len() == certs.certs.len()
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn a_failed_start_is_not_replaced_by_an_older_order() {
    let (_app, mock, m) = available(0).await;
    m.select_section(ManageSection::Certs);
    m.refresh(false).wait().await;
    let order = |name: &str| order_request(name.into(), String::new(), true, false, DnsMode::Manual, None, None);
    let current = || m.order_state().current.unwrap();
    m.request_certificate();
    m.start_order(current().ticket, order("a.example.test")).wait().await;
    until("the first order", || current().flags().finished && !m.streaming(Stream::Order)).await;

    m.request_certificate();
    let ticket = current().ticket;
    mock.fail_next(method::MANAGE, crate::backend::BackendError::Unavailable);
    let gate = hold(&mock, 1);
    let start = m.start_order(ticket, order("b.example.test"));
    gate.entered().await;
    gate.release();
    start.wait().await;
    let failed = current();
    assert!(failed.ticket == ticket && failed.message.is_some());
    m.refresh(false).wait().await;
    until("the answer", || !m.streaming(Stream::Order)).await;
    assert!(current() == failed);
}

#[tokio::test(start_paused = true)]
async fn an_idle_server_does_not_end_an_order_that_is_starting() {
    let (_app, mock, m) = available(0).await;
    m.select_section(ManageSection::Sites);
    m.refresh(false).wait().await;
    until("no order", || !m.streaming(Stream::Order)).await;
    let row = m.site_list().sites.into_iter().find(|s| s.name.as_deref() == Some("old.example.net")).unwrap();
    let site = IssueSite {
        name: row.name.unwrap(),
        revision: row.revision.unwrap(),
        port: 443,
        redirect: true,
        hsts: false,
        http2: true,
    };
    let request = order_request(row.domains.join("\n"), String::new(), true, false, DnsMode::Manual, None, Some(site));
    let ticket = m.inner.state.lock().unwrap().site_order(request.clone()).unwrap();
    let sent = mock.calls().iter().filter(|c| c.starts_with(method::MANAGE)).count() as u32;
    let gate = mock.gate(method::MANAGE, sent + 1);
    let start = m.start_order(ticket, request);
    gate.entered().await;
    m.watch_job(Stream::Order, true);
    until("an idle server", || !m.streaming(Stream::Order)).await;
    assert_eq!(m.order_state().current.map(|j| j.ticket), Some(ticket));
    gate.release();
    start.wait().await;
    assert!(m.inner.state.lock().unwrap().orders[&SHOWCASE_HOSTS[0]].task.is_some());
}

#[tokio::test(start_paused = true)]
async fn a_failed_request_leaves_a_waiting_order_open() {
    let (_app, mock, m) = cert::ready(0).await;
    m.select_section(ManageSection::Certs);
    m.refresh(false).wait().await;
    m.request_certificate();
    let current = || m.order_state().current.unwrap();
    let ticket = current().ticket;
    let input = order_request("wait.example.test".into(), String::new(), true, true, DnsMode::Manual, None, None);
    drop(m.start_order(ticket, input));
    until("records", || current().records.len() == 1).await;
    m.sample_order(current().state.unwrap(), true, None);
    let fail = || mock.fail_next(method::MANAGE, crate::backend::BackendError::Unavailable);
    let open = || {
        let job = current();
        assert!(matches!(job.state, Some(IssueState::WaitingDns { .. })) && job.message.is_some());
        assert!(job.active() && !job.checking && m.order_state().visible);
        assert!(m.refusal(&ManageAction::Issue { staging: true }).is_some());
        assert!(!order_progress(&job, None, false).steps.is_empty());
    };
    fail();
    m.continue_order(ticket, true, false).wait().await;
    open();
    assert!(current().pending);
    fail();
    m.close_order(ticket);
    until("a failed cancellation", || !current().checking).await;
    open();

    fail();
    let gate = hold(&mock, 1);
    let work = m.continue_order(ticket, true, false);
    gate.entered().await;
    assert_eq!(current().message, None);
    assert!(m.inner.state.lock().unwrap().observe_order());
    let observed = current();
    gate.release();
    work.wait().await;
    assert!(current() == observed);

    m.sample_order(observed.state.unwrap(), false, None);
    m.inner.state.lock().unwrap().order_failed("ended".into());
    assert!(current().flags().finished && current().message.is_some());
}
