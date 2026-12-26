use super::*;

#[test]
fn whole_character_windows_match_character_slicing() {
    for cluster in ["🍏", "e\u{301}", "👩‍💻"] {
        let full = cluster.repeat(65536 / cluster.len());
        let end = if cluster == "🍏" {
            "end".to_string()
        } else {
            "x".repeat(65537 - full.len())
        };
        let mut tail = jobs::Tail::default();
        tail.append(&full);
        tail.append(&end);
        assert!(tail.truncated);
        assert_eq!(tail.text, full[cluster.len()..].to_string() + &end);
        assert_eq!(tail.end, (full.len() + end.len()) as u64);
        let mut split = jobs::Tail::default();
        for part in full.chars() {
            split.append(part.encode_utf8(&mut [0; 4]));
        }
        split.append(&end);
        assert_eq!(split.text, tail.text);
    }
}

#[tokio::test(start_paused = true)]
async fn renewal_reattaches_and_restricts_output_to_its_page() {
    let (_app, mock, m) = cert::ready(0).await;
    m.select_section(ManageSection::Certs);
    m.refresh(false).wait().await;
    let name = "example.com".to_owned();
    assert!(m.can_renew(name.clone()));
    {
        let mut s = m.inner.state.lock().unwrap();
        let v = s.certs.as_mut().unwrap();
        v.certbot = None;
    }
    assert!(!m.can_renew(name.clone()));
    m.inner.state.lock().unwrap().certs.as_mut().unwrap().certbot = Some(String::new());
    assert!(m.can_renew(name.clone()));
    mock.fail_next(method::MANAGE, crate::backend::BackendError::Unavailable);
    m.watch_job(Stream::Renewal, true);
    until("failed view", || m.renewal_state().issue.is_some()).await;
    assert!(!m.can_renew(name.clone()) && m.renewal_state().job.is_none());
    m.refresh(false).wait().await;
    until("renewal reattached", || m.can_renew(name.clone()) && !m.streaming(Stream::Renewal)).await;
    m.renew(name.clone(), RenewMode::Force).wait().await;
    m.select_section(ManageSection::Firewall);
    assert!(m.text_block(OutputSource::Renew, 0, 65536).bytes.is_empty());
    later("renewed", || m.renewal_state().job.is_some_and(|j| j.outcome == Some(RenewOutcome::Renewed))).await;
    m.select_section(ManageSection::Certs);
    let result = m.renewal_state().job.unwrap().result.unwrap();
    assert!(result.contains("nginx") && result.contains("90") && m.can_renew(name.clone()));
    assert!(
        String::from_utf8(m.text_block(OutputSource::Renew, 0, 65536).bytes)
            .unwrap()
            .contains("Congratulations")
    );
    assert_eq!(
        m.cert_list()
            .certs
            .iter()
            .find(|c| c.certbot.as_ref().is_some_and(|b| b.name == name))
            .unwrap()
            .days,
        90
    );
}

#[tokio::test(start_paused = true)]
async fn package_consent_is_single_use_and_include_opens_only_after_success() {
    for switch in [false, true] {
        let (_app, _, m) = available(6).await;
        m.select_section(ManageSection::Sites);
        m.refresh(false).wait().await;
        let initial = m.site_list();
        let IncludeState::Needed { line, .. } = &initial.include else { panic!() };
        m.inner.state.lock().unwrap().sites.as_mut().unwrap().include = IncludeState::Manual {
            line: line.clone(),
            reason: IncludeManual::NoHttpBlock,
        };
        assert!(!m.request_new_site() && m.package_state().prompt.is_none());
        m.inner.state.lock().unwrap().sites.as_mut().unwrap().include = initial.include.clone();
        assert!(matches!(initial.include, IncludeState::Needed { .. }));
        m.inner.state.lock().unwrap().complete_include(
            0,
            Err(ManageFailure::Diagnostic {
                message: crate::i18n::t("manage-site-rejected"),
                detail: "nginx: [emerg] invalid directive".into(),
                kind: DiagnosticKind::Rejected,
            }),
        );
        let failed = m.package_state();
        assert!(
            failed.include_backup.is_none() && failed.draft_ticket.is_none() && failed.include_output.as_deref() == Some("nginx: [emerg] invalid directive")
        );
        assert_eq!(m.site_list().include, initial.include);
        assert!(!m.request_new_site());
        let q = m.package_state().prompt.unwrap();
        m.answer_package(q.ticket, false).wait().await;
        m.answer_package(q.ticket, true).wait().await;
        assert_eq!(m.sites().await.unwrap().include, initial.include);
        assert!(!m.request_new_site());
        let q = m.package_state().prompt.unwrap();
        m.answer_package(q.ticket, true).wait().await;
        assert_eq!(m.site_list().include, IncludeState::Present);
        assert!(m.package_state().include_backup.unwrap().starts_with("/etc/nginx/rokan/backup/nginx.conf."));
        m.request_package(Package::Nginx, PackageAction::InstallWithUpgrade).wait().await;
        let q = m.package_state().prompt.unwrap();
        m.answer_package(q.ticket, false).wait().await;
        m.answer_package(q.ticket, true).wait().await;
        assert_eq!(m.sites().await.unwrap().version, initial.version);
        m.request_package(Package::Nginx, PackageAction::Update).wait().await;
        let q = m.package_state().prompt.unwrap();
        assert_eq!(m.sites().await.unwrap().version, initial.version);
        if switch {
            m.select_section(ManageSection::Firewall)
        }
        m.answer_package(q.ticket, true).wait().await;
        assert!(m.package_state().prompt.is_none());
        if switch {
            assert_eq!(m.sites().await.unwrap().version.as_deref(), Some("1.30.8"))
        } else {
            until("new version", || m.site_list().version.as_deref() == Some("1.30.9")).await
        }
    }
}

#[tokio::test(start_paused = true)]
async fn installers_checks_and_dismissal_are_package_specific() {
    let (_app, _, m) = available(6).await;
    m.select_section(ManageSection::Firewall);
    m.refresh(false).wait().await;
    let mut view = m.firewall_state().unwrap();
    assert_eq!(view.install_package, Some(Package::Ufw));
    for (installer, expected) in [
        (Some(Installer::Dnf), Some(Package::Firewalld)),
        (Some(Installer::Apt), Some(Package::Ufw)),
        (None, None),
    ] {
        view.installer = installer;
        view.flags();
        assert_eq!(view.install_package, expected);
        assert_eq!(view.install_title.is_some(), expected.is_some());
    }
    m.request_package(Package::Ufw, PackageAction::Install).wait().await;
    until("ufw", || {
        m.firewall_state()
            .is_some_and(|v| v.kind == Some(FirewallKind::Ufw) && !v.enabled && v.install_package.is_none())
    })
    .await;
    m.select_section(ManageSection::Sites);
    let done = |failure| InstallChunk::Done {
        installed: true,
        enabled: true,
        started: true,
        code: Some(0),
        failure,
        notes: vec![],
        version: None,
    };
    let start = |installer, package| InstallChunk::Started {
        installer,
        package,
        action: PackageAction::Install,
    };
    for installer in [Installer::Apt, Installer::Dnf, Installer::Pacman] {
        for failure in [
            InstallFailure::Locked,
            InstallFailure::Signature,
            InstallFailure::StaleMirror,
            InstallFailure::UpgradeRequired,
            InstallFailure::UntrustedKey,
            InstallFailure::Other,
        ] {
            m.sample_install(start(installer, Package::Nginx));
            m.sample_install(done(Some(failure)));
            let job = m.package_state().job.unwrap();
            assert_eq!(job.failure, Some(failure));
            let Some(InstallBanner::Failed {
                title,
                detail,
                button,
                toggles_output,
                shows_output,
                command,
            }) = m.package_state().banner
            else {
                panic!()
            };
            use InstallFailure::*;
            let pacman = installer == Installer::Pacman;
            let upgrade = pacman && matches!(failure, StaleMirror | UpgradeRequired);
            let key = match failure {
                Signature if !pacman => "ui-site-output",
                _ if upgrade => "ui-package-upgrade-and-install",
                _ => "ui-retry",
            };
            assert_eq!(button, crate::i18n::t(key));
            assert_eq!(toggles_output, failure == Signature && !pacman);
            assert_eq!(command.is_some(), failure == Signature && pacman);
            assert_eq!(shows_output, failure != UntrustedKey && command.is_none());
            let reason = crate::i18n::t(match failure {
                Locked => "manage-install-failed-locked",
                Signature if pacman => "ui-package-signature",
                Signature => "manage-install-failed-signature",
                StaleMirror => "manage-install-failed-stale",
                UpgradeRequired => "manage-install-failed-upgrade-required",
                UntrustedKey => "manage-install-failed-untrusted-key",
                Other => "manage-install-failed-other",
            });
            assert!(title.contains(&reason), "{title}");
            assert_eq!(
                detail,
                match failure {
                    StaleMirror if pacman => Some("ui-package-stale-note"),
                    Signature if pacman => Some("ui-package-keyring"),
                    UntrustedKey => Some("ui-package-untrusted-note"),
                    Other => Some("ui-site-logs-note"),
                    _ => None,
                }
                .map(crate::i18n::t)
            );
            m.retry_package().wait().await;
            assert_eq!(m.package_state().prompt.is_some(), upgrade, "{installer:?} {failure:?}");
            m.inner.state.lock().unwrap().leave_section();
        }
    }
    for replay in [false, true] {
        m.sample_install(start(Installer::Apt, Package::Nginx));
        m.sample_install(done(None));
        assert_eq!(m.package_state().job.is_none(), replay);
        m.dismiss_install();
        assert!(m.package_state().job.is_none())
    }
    m.select_section(ManageSection::Security);
    m.sample_install(start(Installer::Apt, Package::Nginx));
    assert!(m.package_state().job.is_none());
    m.sample_install(start(Installer::Dnf, Package::Fail2ban { epel: true }));
    let stream = m.package_state().stream;
    let restart = start(Installer::Dnf, Package::Fail2ban { epel: true });
    m.sample_install(restart.clone());
    assert_eq!(m.package_state().stream, stream);
    m.sample_install(InstallChunk::Output { text: "previous".into() });
    m.sample_install(restart);
    assert_ne!(m.package_state().stream, stream);
    assert!(m.text_block(OutputSource::Install, 0, 65536).bytes.is_empty());
    m.sample_install(InstallChunk::Slow);
    for text in ["installing", "output"] {
        m.sample_install(InstallChunk::Output { text: text.into() });
    }
    assert_eq!(m.text_block(OutputSource::Install, 0, 65536).bytes, b"installingoutput");
    m.sample_install(done(None));
    let job = m.package_state().job.unwrap();
    assert!(job.slow && job.installed_now && job.done == Some(done(None)));
}

#[tokio::test(start_paused = true)]
async fn package_refresh_uses_the_current_installer_and_host_cache() {
    for (index, section, package) in [
        (0, ManageSection::Sites, Package::Nginx),
        (6, ManageSection::Sites, Package::Nginx),
        (0, ManageSection::Security, Package::Fail2ban { epel: false }),
    ] {
        let (_app, _, m) = available(index).await;
        m.select_section(section);
        m.refresh(false).wait().await;
        assert!(m.package_check(package).is_none());
        m.request_package(package, PackageAction::Check).wait().await;
        until("checked", || m.package_check(package).is_some() && m.package_state().job.is_none()).await;
        let check = m.package_check(package).unwrap();
        let labels = package_labels(
            package,
            if index == 6 { Installer::Pacman } else { Installer::Apt },
            PackageAction::Update,
            Some(check.clone()),
            None,
            PackageSource::System,
            false,
        );
        if index == 6 {
            assert_eq!(labels.update_title, crate::i18n::t("ui-package-upgrade-system"));
            assert_eq!(labels.version, Some(crate::i18n::t("ui-package-latest")));
        } else {
            assert!(labels.version.unwrap().contains(check.version.available.as_ref().unwrap()))
        }
        assert!(m.package_state().job.is_none());
        if package == Package::Nginx {
            assert!(m.site_list().version.is_some());
            assert_eq!(check.version.available.as_deref(), (index == 0).then_some("1.30.9"));
        } else {
            assert_eq!(check.version.available.as_deref(), Some("1.1.1"));
            drop(m.request_package(package, PackageAction::Update));
            assert!(m.package_state().prompt.is_none());
            until("updated", || {
                m.security_state()
                    .state
                    .is_some_and(|s| matches!(s.fail2ban,Fail2banState::Ready{version,..} if version=="1.1.1"))
                    && m.package_check(package).is_none()
            })
            .await;
        }
    }
}

#[tokio::test(start_paused = true)]
async fn renewal_uses_only_fresh_days_and_reports_reload_results() {
    let (_app, _, m) = available(4).await;
    m.select_section(ManageSection::Certs);
    m.refresh(false).wait().await;
    let cert = m.cert_list().certs.into_iter().find(|c| c.hooks_note).unwrap();
    let name = cert.certbot.unwrap().name;
    assert!(m.can_renew(name.clone()));
    m.renew(name.clone(), RenewMode::Test).wait().await;
    later("test", || m.renewal_state().job.is_some_and(|j| !j.running)).await;
    let mut j = jobs::Jobs::default();
    let mode = RenewMode::Normal;
    j.renew(RenewChunk::Started { name: name.clone(), mode }, None, None);
    j.renew(RenewChunk::Output { text: "output".into() }, None, None);
    j.renew(RenewChunk::Idle, None, None);
    assert_eq!(j.renew_output.text, "output");
    assert_eq!(j.renewal.job.as_ref().unwrap().result, Some(crate::i18n::t("ui-cert-interrupted")));
    for reload in [Reload::Done, Reload::NotRunning, Reload::Failed { message: "oops".into() }] {
        let done = RenewChunk::Done {
            name: name.clone(),
            mode,
            outcome: RenewOutcome::Renewed,
            code: Some(0),
            reload: Some(reload.clone()),
        };
        for fresh in [false, true] {
            j.renew(
                done.clone(),
                fresh.then_some(90),
                (!fresh).then(|| ManageFailure::Failed { message: "offline".into() }),
            );
            let job = j.renewal.job.as_ref().unwrap();
            let result = job.result.as_ref().unwrap();
            assert!(result.lines().count() == 2 && result.contains("nginx"));
            assert_eq!(job.reload_failed, matches!(reload, Reload::Failed { .. }));
            assert_eq!(result.contains("oops"), job.reload_failed);
            assert_eq!(job.refresh_issue.as_ref().is_some_and(|v| v.contains("offline")), !fresh);
            assert_eq!(result.contains("90"), fresh);
            if !fresh {
                assert_eq!(result.lines().next().unwrap(), crate::i18n::t("manage-cert-renewed"))
            }
        }
    }
    for (outcome, key) in [(RenewOutcome::TimedOut, "manage-cert-timeout"), (RenewOutcome::NotDue, "manage-cert-not-due")] {
        j.renew(
            RenewChunk::Done {
                name: name.clone(),
                mode,
                outcome,
                code: None,
                reload: None,
            },
            None,
            None,
        );
        assert_eq!(j.renewal.job.as_ref().unwrap().result, Some(crate::i18n::t(key)));
    }
}

#[test]
fn cron_draft_checks() {
    for c in ['\n', '\r', '\u{b}', '\u{c}', '\u{85}', '\u{2028}', '\u{2029}'] {
        let line = format!("a{c}b");
        assert!(check_cron_draft(&line, "", None).newline);
        assert!(check_cron_draft("cmd", &line, None).newline);
    }
    for user in ["", "a b", "a\tb"] {
        assert!(check_cron_draft("cmd", "", Some(user)).invalid_user);
    }
    assert!(check_cron_draft("  ", "", None).blank);
    let check = check_cron_draft("cmd", "note", Some("root"));
    assert!(!check.blank && !check.newline && !check.invalid_user);
}

#[tokio::test(start_paused = true)]
async fn package_banner_names_the_job_and_its_result() {
    use crate::i18n::{Arg, t, tf};
    let (_app, _, m) = available(0).await;
    let done = |failure: Option<InstallFailure>, installed, enabled, started| InstallChunk::Done {
        installed,
        enabled,
        started,
        code: failure.map(|_| 7),
        failure,
        notes: vec![InstallNote::RepoUnreachable, InstallNote::IncludeAdded { backup: "/etc/copy".into() }],
        version: None,
    };
    let title = || match m.package_state().banner {
        Some(InstallBanner::Running { title, .. } | InstallBanner::Done { title, .. } | InstallBanner::Failed { title, .. }) => title,
        None => String::new(),
    };
    let exit = |key: &str| format!("{} · {}", t(key), tf("ui-site-exit", &[("code", Arg::Str("7".into()))]));
    let other = Some(InstallFailure::Other);
    for (section, package, running, installed, broken) in [
        (
            ManageSection::Sites,
            Package::Nginx,
            "ui-site-installing",
            "ui-site-installed",
            ["ui-site-install-failed", "ui-site-enable-failed", "ui-site-start-failed"],
        ),
        (
            ManageSection::Security,
            Package::Fail2ban { epel: false },
            "ui-sec-installing",
            "ui-sec-installed",
            ["ui-sec-install-failed", "ui-sec-enable-failed", "ui-sec-start-failed"],
        ),
    ] {
        m.select_section(section);
        let start = || {
            m.sample_install(InstallChunk::Started {
                package,
                installer: Installer::Apt,
                action: PackageAction::Install,
            })
        };
        start();
        assert_eq!(title(), t(running));
        m.sample_install(InstallChunk::Slow);
        assert_eq!(title(), t("ui-site-slow"));
        m.sample_install(done(None, true, true, true));
        assert_eq!(title(), t(installed));
        let Some(InstallBanner::Done { detail, backup, .. }) = m.package_state().banner else {
            panic!()
        };
        assert_eq!(backup.as_deref(), Some("/etc/copy"));
        assert_eq!(detail.unwrap().lines().count(), 2);
        for (key, [installed, enabled]) in broken.into_iter().zip([[false, false], [true, false], [true, true]]) {
            start();
            m.sample_install(done(other, installed, enabled, false));
            assert_eq!(title(), exit(key));
        }
        start();
        m.sample_install(done(other, true, true, true));
        assert_eq!(title(), exit("manage-install-failed-other"));
    }
    m.sample_install(InstallChunk::Started {
        package: Package::Fail2ban { epel: false },
        installer: Installer::Apt,
        action: PackageAction::Check,
    });
    assert!(m.package_state().banner.is_none() && m.refusal(&ManageAction::Package { package: Package::Ufw }).is_some());
}
