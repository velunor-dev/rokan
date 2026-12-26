use super::*;

#[test]
fn rule_boundaries_and_directions() {
    let mut d = rule_draft(FirewallKind::Ufw, None);
    assert!(!d.first && check_rule(d.clone(), d.action).change.is_some());
    for action in [RuleAction::Deny, RuleAction::Reject, RuleAction::Limit, RuleAction::Allow] {
        let previous = d.action;
        d.action = action;
        d = check_rule(d, previous).draft;
        assert_eq!(d.first, action != RuleAction::Allow);
    }
    d.direction = Direction::Out;
    d.action = RuleAction::Limit;
    assert_eq!(check_rule(d.clone(), d.action).draft.action, RuleAction::Allow);
    d.action = RuleAction::Allow;
    for bad in ["0", "65536", "80,,443", "20:20", "100:1", "1:2:3", "+22", &["80"; 16].join(",")] {
        d.ports = bad.into();
        let check = check_rule(d.clone(), d.action);
        assert!(check.port_error.is_some() && check.change.is_none());
    }
    d.ports = "80,443,8000:8010".into();
    for bad in ["bad", "10.0.0.0/33", "::1/129", "fe80::1%en0", "::1\0"] {
        d.source = bad.into();
        let check = check_rule(d.clone(), d.action);
        assert!(check.source_error.is_some() && check.change.is_none());
    }
    d.source = "2001:db8::/32".into();
    for bad in ["-bad", "'", "\"", "\\", "a\n", &"c".repeat(81)] {
        d.comment = bad.into();
        let check = check_rule(d.clone(), d.action);
        assert!(check.comment_error.is_some() && check.change.is_none());
    }
    d.comment = "test".into();
    assert!(matches!(
        check_rule(d.clone(), d.action).change,
        Some(FirewallChange::Add {
            rule: Rule { direction: Direction::Out, .. },
            ..
        })
    ));
    let check = check_rule(rule_draft(FirewallKind::Firewalld, None), RuleAction::Allow);
    assert!(!check.position && check.actions == [RuleAction::Allow, RuleAction::Reject, RuleAction::Drop]);
}

#[tokio::test(start_paused = true)]
async fn guarded_questions_are_single_use_and_bound_to_the_watch() {
    for delete in [true, false] {
        let (_app, mock, m) = firewall_host(0).await;
        m.select_section(ManageSection::Firewall);
        m.refresh(false).wait().await;
        let fw = m.firewall_state().unwrap();
        assert_eq!(fw.entries.len(), 8);
        let mut revised = fw.clone();
        revised.entries.push(fw.entries[0].clone());
        revised.forwards = vec![Forward {
            protocol: RuleProtocol::Tcp,
            port: 8000,
            source: None,
            to_address: None,
            to_port: 80,
        }];
        m.sample_firewall(revised);
        let next = m.firewall_state().unwrap();
        assert_eq!((next.entries.len(), next.forwards.len()), (9, 1));
        m.sample_firewall(fw.clone());
        m.request_rule_delete(fw.entries.last().unwrap().clone());
        assert!(m.guard_state().question.is_none());
        let FirewallEntry::Rule {
            rule,
            listener,
            current: true,
            sole: true,
        } = &fw.entries[1]
        else {
            panic!()
        };
        assert_eq!(listener.as_deref(), Some("sshd"));
        assert_eq!(rule.ports[0].from, 22);
        let FirewallEntry::Rule { rule: db, .. } = &fw.entries[3] else { panic!() };
        let d = rule_draft(FirewallKind::Ufw, Some(db.clone()));
        assert!(d.ports == "5432" && d.source == "10.0.0.0/8" && d.comment == db.comment.clone().unwrap_or_default());
        assert_eq!(
            check_rule(d, db.action).change,
            Some(FirewallChange::Replace {
                old: db.clone(),
                new: db.clone(),
                first: false
            })
        );
        if delete {
            m.request_rule_delete(fw.entries[1].clone());
        } else {
            let mut d = rule_draft(FirewallKind::Ufw, Some(rule.clone()));
            d.source = "10.0.0.0/8".into();
            m.submit_rule(d).wait().await;
            assert_eq!(m.firewall_state().unwrap().entries[1], fw.entries[1]);
        }
        let q = m.guard_state().question.unwrap();
        assert!(q.warning.unwrap().contains("22"));
        let calls = mock.calls();
        m.answer_firewall(q.ticket + 1, true, true).wait().await;
        assert_eq!(mock.calls(), calls);
        m.answer_firewall(q.ticket, true, true).wait().await;
        let entries = m.firewall_state().unwrap().entries;
        if delete {
            assert_eq!(entries.len(), 7)
        } else {
            assert!(matches!(entries.last(),Some(FirewallEntry::Rule{rule,..}) if rule.source.as_deref()==Some("10.0.0.0/8")));
        }
        assert!(m.state().issue.is_none());
        let calls = mock.calls();
        m.answer_firewall(q.ticket, true, true).wait().await;
        assert_eq!(mock.calls(), calls);
        m.toggle_firewall();
        let q = m.guard_state().question.unwrap();
        m.watch(SHOWCASE_HOSTS[0].to_string());
        m.answer_firewall(q.ticket, true, true).wait().await;
        assert!(m.guard_state().question.is_none());
    }
}

#[tokio::test(start_paused = true)]
async fn security_protects_sources_and_releases_login_details() {
    let (_app, _, m) = available(0).await;
    m.select_section(ManageSection::Security);
    m.refresh(false).wait().await;
    let sec = m.security_state();
    let client = sec.link.unwrap().client;
    assert!(sec.clients.contains(&client));
    assert!(sec.allow.contains(&client));
    let check = |address: &str, ban| m.check_address(address.into(), ban);
    for (address, ban, valid, problem) in [
        (client.as_str(), true, false, Some("manage-ban-current")),
        ("192.0.2.0/24", true, false, Some("manage-ban-current")),
        (" 192.0.3.0/24\u{a0}", true, true, None),
        ("  ", true, false, None),
        (client.as_str(), false, false, None),
        ("192.0.3.1", false, true, None),
    ] {
        let check = check(address, ban);
        assert_eq!((check.valid, check.problem), (valid, problem.map(crate::i18n::t)), "{address}");
        assert_eq!(check.address, address.trim());
    }
    assert!(contains("2001:db8::/32", "2001:db8:1::2") && !contains("2001:db8::/64", "2001:db8:1::2"));
    m.remove_allow(client.clone()).wait().await;
    assert_eq!(m.guard_state().sheet, Some(SecuritySheet::Remove { address: client.clone() }));
    m.remove_allow(client.clone()).wait().await;
    assert!(!m.security_state().allow.contains(&client) && m.guard_state().added_self.is_none());
    assert!(m.current_logins().is_none());
    m.show_logins().wait().await;
    assert_eq!(m.current_logins().unwrap().recent.len(), 1);
    m.inner.state.lock().unwrap().page.guard.receive_logins(Err(ManageFailure::Diagnostic {
        message: "summary".into(),
        detail: "login output".into(),
        kind: DiagnosticKind::Rejected,
    }));
    let version = m.state().login_version;
    assert!(m.state().issue.is_none());
    assert!(m.login_failure(version + 1).is_none());
    assert_eq!(m.login_failure(version).unwrap().detail.as_deref(), Some("login output"));
    m.set_security_sheet(None);
    assert!(m.current_logins().is_none() && m.login_failure(version).is_none());
}

#[tokio::test(start_paused = true)]
async fn policy_forward_and_revert_prompts_track_changes() {
    let (_app, _, m) = firewall_host(4).await;
    m.select_section(ManageSection::Firewall);
    m.refresh(false).wait().await;
    let forward = Forward {
        protocol: RuleProtocol::Tcp,
        port: 8443,
        source: Some("10.0.0.0/8".into()),
        to_address: None,
        to_port: 443,
    };
    for change in [
        FirewallChange::AddForward { forward: forward.clone() },
        FirewallChange::DeleteForward { forward },
        FirewallChange::Policy {
            direction: Direction::In,
            action: PolicyAction::Deny,
        },
        FirewallChange::Ping { block: true },
    ] {
        m.request_firewall(change.clone());
        let q = m.guard_state().question.unwrap();
        assert!(q.change == change && q.warning.is_none());
        if matches!(change, FirewallChange::AddForward { .. } | FirewallChange::DeleteForward { .. }) {
            let source = crate::i18n::tf("manage-firewall-source", &[("source", crate::i18n::Arg::Str("10.0.0.0/8".into()))]);
            assert_eq!(q.text.message, format!("8443/Tcp → 443 · {source}"));
        }
        m.answer_firewall(q.ticket, false, false).wait().await;
    }
    m.toggle_firewall();
    m.answer_firewall(m.guard_state().question.unwrap().ticket, true, true).wait().await;
    let fw = m.firewall_state().unwrap();
    assert!(fw.kind == Some(FirewallKind::Firewalld) && !fw.enabled && fw.can_switch && !fw.can_edit_rules);
    m.toggle_firewall();
    let q = m.guard_state().question.unwrap();
    assert_eq!(q.change, FirewallChange::Enable { allow_ssh: false });
    m.answer_firewall(q.ticket, true, true).wait().await;
    let mut fw = m.firewall_state().unwrap();
    assert!(fw.enabled);
    fw.notes = vec![FirewallNote::ManageBuiltins, FirewallNote::RuntimeDiffers];
    fw.enabled = false;
    fw.can_allow_ssh = true;
    fw.ssh_port = Some(22);
    m.sample_firewall(fw.clone());
    assert_eq!(m.firewall_state().unwrap().allow_port, Some(22));
    fw.ssh_port = None;
    let change = GuardedChange::Firewall {
        change: FirewallChange::Disable,
    };
    fw.pending = Some(PendingChange {
        id: "p".into(),
        seconds: 30,
        change: change.clone(),
    });
    m.sample_firewall(fw.clone());
    let f = m.firewall_state().unwrap();
    assert!(f.allow_port.is_none() && !f.can_edit_rules && !f.can_switch && m.guard_state().verifying.is_some());
    m.toggle_firewall();
    assert!(m.guard_state().question.is_none());
    fw.kind = None;
    fw.last = Some(LastOutcome {
        id: "p".into(),
        at: 1,
        change,
        kind: LastKind::RevertFailed { message: "reload".into() },
    });
    m.sample_firewall(fw.clone());
    let c = m.guard_state();
    assert!(c.retry_id.as_deref() == Some("p") && c.verifying.is_none() && c.notice.is_none());
    fw.pending = None;
    for (id, kind) in [
        ("a", LastKind::AutoReverted { other_changes: false }),
        ("b", LastKind::Unconfirmed { other_changes: true }),
    ] {
        let last = fw.last.as_mut().unwrap();
        last.id = id.into();
        last.kind = kind;
        m.sample_firewall(fw.clone());
        assert!(m.guard_state().notice.is_some());
        if id == "b" {
            break;
        }
        m.dismiss_firewall_notice();
        m.sample_firewall(fw.clone());
        assert!(m.guard_state().notice.is_none());
    }
    fw.last = None;
    m.sample_firewall(fw);
    assert!(m.guard_state().notice.is_none());
}

#[tokio::test(start_paused = true)]
async fn ssh_login_checks_and_migration() {
    let (_app, _, m) = firewall_host(0).await;
    m.select_section(ManageSection::Security);
    m.refresh(false).wait().await;
    let sec = m.security_state();
    let mut link = sec.link.unwrap();
    let current = sec.state.as_ref().unwrap().ssh.as_ref().unwrap().effective.clone();
    assert_eq!(current.ports, [22]);
    let mut draft = SshDraft {
        ports: "2222".into(),
        password: true,
        pubkey: true,
        root: RootLogin::Yes,
    };
    for (method, root, key, password, problem) in [
        (LoginMethod::Publickey, RootLogin::Yes, false, true, "manage-ssh-pubkey"),
        (LoginMethod::Publickey, RootLogin::No, true, true, "manage-ssh-root"),
        (LoginMethod::KeyboardInteractive, RootLogin::Yes, true, false, "manage-ssh-password"),
        (LoginMethod::KeyboardInteractive, RootLogin::ProhibitPassword, true, true, "manage-ssh-root"),
    ] {
        link.method = method;
        draft.root = root;
        draft.pubkey = key;
        draft.password = password;
        assert_eq!(
            check_ssh(draft.clone(), current.clone(), link.clone(), true).problem,
            Some(crate::i18n::t(problem))
        );
    }
    for (space, valid) in [
        ("\t", true),
        ("\u{a0}", true),
        ("\u{2002}", true),
        ("\n", false),
        ("\r", false),
        ("\u{2028}", false),
    ] {
        let mut d = draft.clone();
        d.ports = format!("22,{space}2222");
        assert_eq!(check_ssh(d, current.clone(), link.clone(), true).change.is_some(), valid, "{space:?}");
    }
    let change = check_ssh(draft, current, link.clone(), true).change.unwrap();
    assert_eq!(change.settings.ports, [22, 2222]);
    m.sample_ssh(SshOutcome::Reverted { other_changes: false }, change.clone());
    assert!(matches!(m.guard_state().sheet,Some(SecuritySheet::Report{hint,..}) if hint.contains("22")&&hint.contains("2222")&&hint.contains("sshd")));
    m.apply_ssh(change.clone()).wait().await;
    assert_eq!(m.security_state().state.unwrap().ssh.unwrap().effective.ports, [22, 2222]);
    assert!(m.close_old(true).is_none());
    link.port = 2222;
    m.sample_security(m.security_state().state, Some(link.clone()), None);
    let close = m.close_old(false).unwrap();
    assert!(close.settings.ports == [2222] && close.close.is_empty());
    assert_eq!(m.close_old(true).unwrap().close[0].ports, [PortRange { from: 22, to: 22 }]);
    m.sample_ssh(SshOutcome::Applied { old_port: 22, new_port: None }, change.clone());
    m.sample_security(m.security_state().state, Some(link), None);
    assert!(m.close_old(true).is_none());
    assert_eq!(m.guard_state().ssh_notice, Some(crate::i18n::t("ui-sec-keep")));
    m.inner.state.lock().unwrap().ssh_result(
        Err(ManageFailure::Diagnostic {
            message: crate::i18n::t("manage-override-port"),
            detail: "00.conf".into(),
            kind: DiagnosticKind::Overridden,
        }),
        &change,
    );
    assert_eq!(
        m.guard_state().sheet,
        Some(SecuritySheet::Diagnostic {
            title: crate::i18n::t("manage-override-port"),
            detail: "00.conf".into(),
            overridden: true
        })
    );
    m.set_security_sheet(Some(SecuritySheet::Logins));
    for result in [
        Ok(SshOutcome::Reverted { other_changes: false }),
        Err(ManageFailure::Diagnostic {
            message: "failed".into(),
            detail: "00.conf".into(),
            kind: DiagnosticKind::Other,
        }),
    ] {
        let mut s = m.inner.state.lock().unwrap();
        s.page.guard.edit(|c| c.notice = None);
        s.ssh_result(result, &change);
        drop(s);
        let state = m.guard_state();
        assert_eq!(state.sheet, Some(SecuritySheet::Logins));
        assert!(matches!(state.notice, Some(FirewallNotice::Failed { .. })));
    }
}

#[tokio::test(start_paused = true)]
async fn an_ssh_change_waits_for_the_running_security_read() {
    let (_app, mock, m) = available(0).await;
    m.select_section(ManageSection::Security);
    m.refresh(false).wait().await;
    let mut settings = m.security_state().state.unwrap().ssh.unwrap().effective;
    settings.ports.push(2222);
    let change = SshChange {
        settings,
        open: vec![],
        close: vec![],
    };
    let reads = || mock.calls().iter().filter(|c| c.ends_with("manage.security_state")).count();
    let before = reads();
    let gate = hold(&mock, 1);
    let poll = m.refresh(true);
    gate.entered().await;
    assert_eq!(reads(), before + 1);
    let work = m.apply_ssh(change);
    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    assert_eq!(reads(), before + 1);
    gate.release();
    poll.wait().await;
    work.wait().await;
    assert_eq!(m.security_state().state.unwrap().ssh.unwrap().effective.ports, [22, 2222]);
}

#[tokio::test(start_paused = true)]
async fn manual_jails_and_protected_ranges() {
    let (_app, _, m) = available(0).await;
    m.select_section(ManageSection::Security);
    m.refresh(false).wait().await;
    assert!(m.security_state().manual_rules.iter().any(|r| r == "rokan-manual-alt"));
    let link = m.security_link().await.unwrap();
    let mut state = m.security().await.unwrap();
    for epel in [EpelNeed::None, EpelNeed::Available, EpelNeed::Unsupported] {
        state.fail2ban = Fail2banState::Missing { epel };
        m.sample_security(Some(state.clone()), Some(link.clone()), None);
        let p = m.security_state();
        assert!(p.install_need == Some(epel) && p.ban_unavailable.is_some());
    }
    state.fail2ban = Fail2banState::TooOld { version: "0.10".into() };
    m.sample_security(Some(state.clone()), Some(link.clone()), None);
    assert!(m.security_state().install_need.is_none() && m.security_state().ban_unavailable.is_some());
    for running in [false, true] {
        let rules = ["rokan-manual", "rokan-manual-alt"]
            .into_iter()
            .enumerate()
            .map(|(i, name)| JailInfo {
                name: name.into(),
                kind: JailKind::Manual,
                managed: true,
                enabled: true,
                settings: None,
                banned: i as u32 + 1,
            })
            .collect();
        state.fail2ban = Fail2banState::Ready {
            version: "1".into(),
            running,
            rules,
            allow: vec!["198.51.100.0/24".into(), "2001:db8::/48".into()],
            banned: 3,
        };
        m.sample_security(Some(state.clone()), Some(link.clone()), None);
        let sec = m.security_state();
        assert!(sec.rules.len() == 1 && sec.rules[0].banned == 3);
        assert_eq!(sec.ban_unavailable, (!running).then(|| crate::i18n::t("ui-sec-not-running")));
        for ip in [link.client.as_str(), "198.51.100.42", "2001:db8::1", "198.51.0.0/16"] {
            assert!(!m.check_address(ip.into(), true).valid)
        }
        assert_eq!(m.check_address("198.51.101.42".into(), true).valid, running);
    }
}

#[tokio::test(start_paused = true)]
async fn site_bans_validate_trusted_ranges_and_clean_up_only_removed_sites() {
    let (_app, _, m) = available(0).await;
    let name = "api.example.com".to_string();
    let mut site = m.site(name.clone()).await.unwrap().settings;
    site.limit = Some(SiteLimit { rate: 20, burst: 20 });
    site.ban = Some(SiteBan {
        maxretry: 30,
        findtime: 60,
        bantime: 3600,
    });
    for origin in [
        SiteOrigin::Cloudflare,
        SiteOrigin::Custom {
            ranges: vec!["10.0.0.0/8".into(), "192.0.2.10".into()],
        },
    ] {
        site.origin = Some(origin);
        assert!(draft::issues(&site, rokan_core::collect::sites::SitePart::All).is_empty());
    }
    site.ban.as_mut().unwrap().maxretry = 0;
    let issues = draft::issues(&site, rokan_core::collect::sites::SitePart::All);
    assert_eq!(issues.len(), 1);
    assert_eq!(issues[0].field, SiteField::Ban);
    assert_eq!(issues[0].message, crate::i18n::t("manage-ban-positive"));
    let result = m.site_ban_cleanup("removed".into()).await.unwrap();
    assert!(!result.ban_pending && result.revision.is_none());
    assert!(m.site_ban_cleanup(name).await.is_err());
}

#[test]
fn diagnostics_never_enter_shared_page_errors() {
    let mut page = page::Page::default();
    page.error(ManageFailure::Diagnostic {
        message: "summary".into(),
        detail: "private login output".into(),
        kind: DiagnosticKind::Rejected,
    });
    assert!(page.issue.unwrap().detail.is_none());
}

#[test]
fn forwards_need_two_ports_and_a_reachable_address() {
    use FirewallKind::*;
    for (address, kind, problem) in [
        ("", Ufw, None),
        ("10.0.3.8", Ufw, None),
        ("127.0.0.1", Ufw, Some("ui-sec-loopback")),
        ("::1", Ufw, Some("ui-sec-loopback")),
        ("fe80::1", Ufw, Some("ui-fw-source-error")),
        ("fe80::1", Firewalld, None),
        ("1.2.3", Ufw, Some("ui-fw-source-error")),
        ("a\0", Firewalld, Some("ui-fw-source-error")),
    ] {
        let check = check_forward(Some(kind), RuleProtocol::Udp, "8443", "", address, "443");
        assert_eq!(check.problem, problem.map(crate::i18n::t));
        assert!(check.source_problem.is_none());
        let forward = Forward {
            protocol: RuleProtocol::Udp,
            port: 8443,
            source: None,
            to_address: (!address.is_empty()).then(|| address.into()),
            to_port: 443,
        };
        assert_eq!(check.change, problem.is_none().then_some(FirewallChange::AddForward { forward }));
    }
    for (from, to) in [("", "443"), ("8443", ""), ("0", "443"), ("8443", "65536")] {
        let check = check_forward(Some(Ufw), RuleProtocol::Tcp, from, "", "", to);
        assert!(check.change.is_none() && check.problem.is_none());
    }
}

#[test]
fn a_forward_source_matches_the_firewall_and_the_destination() {
    use FirewallKind::*;
    for (source, address, kind, valid) in [
        ("10.0.0.0/8", "10.0.3.8", Ufw, true),
        ("203.0.113.45", "", Ufw, true),
        ("10.0.0", "", Ufw, false),
        ("10.0.0.0/33", "", Firewalld, false),
        ("2001:db8::/32", "", Ufw, false),
        ("2001:db8::/32", "", Firewalld, true),
        ("2001:db8::/32", "2001:db8::1", Firewalld, true),
        ("2001:db8::/32", "10.0.3.8", Firewalld, false),
        ("10.0.0.0/8", "2001:db8::1", Firewalld, false),
    ] {
        let check = check_forward(Some(kind), RuleProtocol::Tcp, "2201", source, address, "22");
        assert_eq!(
            check.source_problem,
            (!valid).then(|| crate::i18n::t("ui-fw-source-error")),
            "{source} {address}"
        );
        assert!(check.problem.is_none());
        let sent = check.change.map(|change| match change {
            FirewallChange::AddForward { forward } => forward.source,
            _ => None,
        });
        assert_eq!(sent, valid.then(|| Some(source.into())));
    }
    let check = check_forward(Some(Firewalld), RuleProtocol::Tcp, "2201", "2001:db8::/32", "10.0.3", "22");
    assert!(check.source_problem.is_none() && check.problem.is_some() && check.change.is_none());
}

#[test]
fn ban_durations_include_the_current_value() {
    let seconds = |v| ban_durations(v).into_iter().map(|d| d.seconds).collect::<Vec<_>>();
    assert_eq!(seconds(3600), [60, 300, 600, 1800, 3600, 21600, 86400, 604800]);
    assert_eq!(seconds(7200), [60, 300, 600, 1800, 3600, 7200, 21600, 86400, 604800]);
    assert_eq!(ban_durations(60)[0].title, security_duration(60));
}

#[tokio::test(start_paused = true)]
async fn policies_offer_what_the_firewall_accepts() {
    use PolicyAction::*;
    let (_app, _, m) = firewall_host(0).await;
    let mut fw = m.firewall().await.unwrap();
    fw.incoming = Some(RuleAction::Deny);
    fw.outgoing = Some(RuleAction::Allow);
    let rows = policy_rows(&fw);
    let actions = |row: &PolicyRow| row.choices.iter().map(|c| c.action).collect::<Vec<_>>();
    assert_eq!(
        rows.iter().map(|r| (r.direction, r.current)).collect::<Vec<_>>(),
        [(Direction::In, Some(Deny)), (Direction::Out, Some(Allow))]
    );
    assert_eq!(actions(&rows[1]), [Allow, Deny, Reject]);
    fw.kind = Some(FirewallKind::Firewalld);
    for (target, current) in [(None, Default), (Some(RuleAction::Drop), Deny), (Some(RuleAction::Reject), Reject)] {
        fw.incoming = target;
        let rows = policy_rows(&fw);
        assert_eq!((rows.len(), rows[0].current), (1, Some(current)));
        assert_eq!(actions(&rows[0]), [Default, Allow, Deny, Reject]);
        assert_eq!(rows[0].choices[2].title, rule_action_title(RuleAction::Drop));
    }
}

#[tokio::test(start_paused = true)]
async fn the_added_address_shows_only_while_it_is_allowed() {
    let (_app, _, m) = available(0).await;
    m.select_section(ManageSection::Sites);
    m.refresh(false).wait().await;
    let sec = m.security_state();
    let client = sec.link.as_ref().unwrap().client.clone();
    assert!(sec.allow.contains(&client));
    m.sample_added_self(client.clone());
    assert_eq!(m.guard_state().added_self.as_ref(), Some(&client));
    let version = m.state().guard_version;
    m.sample_security(None, sec.link.clone(), None);
    assert!(m.guard_state().added_self.is_none() && m.state().guard_version != version);
    m.sample_security(sec.state, sec.link, None);
    assert_eq!(m.guard_state().added_self.as_ref(), Some(&client));
    m.remove_allow(client.clone()).wait().await;
    assert_eq!(m.guard_state().sheet, Some(SecuritySheet::Remove { address: client.clone() }));
    m.remove_allow(client.clone()).wait().await;
    assert!(m.guard_state().added_self.is_none());
}

#[tokio::test(start_paused = true)]
async fn the_guard_poll_keeps_errors_and_running_reads_and_jobs() {
    let (_app, mock, m) = firewall_host(0).await;
    m.select_section(ManageSection::Security);
    m.refresh(false).wait().await;
    let gate = hold(&mock, 1);
    let install = m.request_package(Package::Ufw, PackageAction::Install);
    gate.entered().await;
    let logins = hold(&mock, 1);
    let read = m.show_logins();
    logins.entered().await;
    m.inner.state.lock().unwrap().page.issue = Some(manage_issue(ManageFailure::unavailable(), "write".into()));
    m.refresh(true).wait().await;
    logins.release();
    read.wait().await;
    assert!(m.current_logins().is_some());
    assert_eq!(m.state().issue.unwrap().action, "write");
    gate.release();
    install.wait().await;
    m.refresh(true).wait().await;
    until("installed", || {
        m.inner.state.lock().unwrap().jobs.packages.job.as_ref().is_some_and(|j| j.done.is_some())
    })
    .await;
    m.select_section(ManageSection::Sites);
    let before = mock.calls().len();
    m.refresh(true).wait().await;
    assert_eq!(mock.calls().len(), before);
}

#[tokio::test(start_paused = true)]
async fn one_allowed_address_changes_the_list_on_the_server() {
    let (_app, mock, m) = available(0).await;
    m.select_section(ManageSection::Security);
    let list = ["192.0.2.1", "198.51.100.7", "203.0.113.0/24"].map(String::from);
    m.security_allow(list.to_vec()).await.unwrap();
    m.refresh(false).wait().await;
    let known = m.security_state();
    let fail = || mock.fail_next(method::MANAGE, crate::backend::BackendError::Unavailable);
    fail();
    m.load_security().await;
    assert!(m.state().issue.is_some());
    assert_eq!(m.security_state(), known);
    let now = || async { m.fail2ban().await.unwrap().1 };
    m.remove_allow(list[1].clone()).wait().await;
    assert_eq!(now().await, [list[0].as_str(), &list[2]]);
    m.security_allow(list.to_vec()).await.unwrap();
    m.add_allow(" 198.51.100.9 ".into()).wait().await;
    let all = [list[0].as_str(), &list[1], &list[2], "198.51.100.9"];
    assert_eq!(now().await, all);
    fail();
    m.add_allow("198.51.100.10".into()).wait().await;
    assert_eq!(m.state().issue.unwrap().action, crate::i18n::t("manage-security-allow"));
    m.set_security_sheet(Some(SecuritySheet::Allow));
    assert!(m.state().issue.is_none());
    m.set_security_sheet(None);
    fail();
    m.remove_allow(list[2].clone()).wait().await;
    assert_eq!(now().await, all);
}

#[tokio::test(start_paused = true)]
async fn a_form_stops_when_the_server_changed_under_it() {
    let (_app, _, m) = firewall_host(0).await;
    m.select_section(ManageSection::Security);
    m.refresh(false).wait().await;
    let sec = m.security_state();
    let rule = sec.rules.iter().find(|r| r.kind == JailKind::Sshd).unwrap().clone();
    let other = SiteBan {
        maxretry: 9,
        ..rule.settings.unwrap()
    };
    m.security_jail(JailKind::Sshd, other, true).await.unwrap();
    m.edit_jail(rule.clone(), rule.settings.unwrap(), false).wait().await;
    let now = m.security_state().rules.into_iter().find(|r| r.kind == JailKind::Sshd).unwrap();
    assert_eq!((now.settings, now.enabled), (Some(other), true));
    assert_eq!(m.state().issue.unwrap().message, crate::i18n::t("manage-security-conflict"));
    let initial = sec.state.unwrap().ssh.unwrap().effective;
    let change = |password| SshChange {
        settings: SshSettings { password, ..initial.clone() },
        open: vec![],
        close: vec![],
    };
    m.set_security_sheet(Some(SecuritySheet::Ssh { initial: initial.clone() }));
    m.ssh_apply(change(false), None).await.unwrap();
    m.apply_ssh(change(true)).wait().await;
    assert!(!m.security_state().state.unwrap().ssh.unwrap().effective.password);
    assert!(matches!(m.guard_state().notice, Some(FirewallNotice::Failed { .. })));
}

#[tokio::test(start_paused = true)]
async fn a_security_conflict_names_the_security_settings() {
    let (app, mock, m) = firewall_host(0).await;
    let host = SHOWCASE_HOSTS[0];
    m.select_section(ManageSection::Security);
    m.refresh(false).wait().await;
    let initial = m.security_state().state.unwrap().ssh.unwrap().effective;
    let change = SshChange {
        settings: SshSettings { password: false, ..initial },
        open: vec![],
        close: vec![],
    };
    let conflict = crate::i18n::t("manage-security-conflict");
    mock.refuse(host, "manage.security_ban", wire::ManageError::Conflict);
    m.ban_address("198.51.100.20".into(), 1).wait().await;
    let ban = m.state().issue.unwrap().message;
    let detail = app.activity().state().entries.remove(0).detail;
    let mut ssh = vec![];
    mock.refuse(host, "manage.guarded_apply", wire::ManageError::Conflict);
    m.apply_ssh(change.clone()).wait().await;
    ssh.push(m.guard_state().notice);
    mock.fail_firewall(host, wire::ManageError::Conflict);
    m.apply_ssh(change).wait().await;
    ssh.push(m.guard_state().notice);
    let ssh = ssh.into_iter().map(|notice| match notice {
        Some(FirewallNotice::Failed { issue }) => issue.message,
        other => panic!("{other:?}"),
    });
    let shown: Vec<_> = [ban, detail].into_iter().chain(ssh).collect();
    assert_eq!(shown, vec![conflict; 4]);
}

#[tokio::test(start_paused = true)]
async fn only_scheduled_tasks_say_that_they_changed() {
    use ManageRequest as R;
    let (_app, mock, m) = firewall_host(0).await;
    let access = m.access().unwrap();
    let source = CronSource::User;
    let text = String::new;
    let site = || "a".to_owned();
    for (request, key) in [
        (
            R::CronSave {
                source: source.clone(),
                content: text(),
                digest: text(),
            },
            "manage-conflict",
        ),
        (R::CronRollback { source, backup: text() }, "manage-conflict"),
        (R::SecurityUnban { address: text() }, "manage-security-conflict"),
        (R::SecurityAllow { addresses: vec![] }, "manage-security-conflict"),
        (
            R::SiteState {
                name: site(),
                revision: 1,
                change: SiteChange::Enable,
                link: None,
            },
            "manage-changed",
        ),
        (R::SiteBanCleanup { name: site() }, "manage-changed"),
        (R::SiteRestore, "manage-changed"),
        (R::NginxInclude, "manage-changed"),
        (R::CertDelete { id: site() }, "manage-changed"),
        (R::CertIssueContinue { id: site(), abort: true }, "manage-changed"),
        (R::SelinuxAllow, "manage-changed"),
    ] {
        let name = request.encode().unwrap().name();
        mock.refuse(SHOWCASE_HOSTS[0], name, wire::ManageError::Conflict);
        let (failure, shown) = m.inner.exchange::<()>(access, request).await.unwrap_err();
        assert_eq!((failure.to_string(), shown), (crate::i18n::t(key), key), "{name}");
    }
}

#[tokio::test(start_paused = true)]
async fn ssh_settings_stay_open_while_fail2ban_is_installed() {
    let (_app, _, m) = firewall_host(0).await;
    m.select_section(ManageSection::Security);
    m.refresh(false).wait().await;
    let initial = m.security_state().state.unwrap().ssh.unwrap().effective;
    let sheet = SecuritySheet::Ssh { initial: initial.clone() };
    m.set_security_sheet(Some(sheet.clone()));
    let action = ManageAction::Package {
        package: Package::Fail2ban { epel: false },
    };
    m.inner.state.lock().unwrap().work.push(work::Work { id: 0, action });
    let change = SshChange {
        settings: SshSettings { password: false, ..initial },
        open: vec![],
        close: vec![],
    };
    assert!(m.apply_ssh(change).ticket.is_none());
    let state = m.guard_state();
    assert!(state.sheet == Some(sheet) && state.verifying.is_none());
}

#[tokio::test(start_paused = true)]
async fn a_guarded_change_ends_as_a_notice_on_another_page() {
    let (_app, mock, m) = firewall_host(0).await;
    for leave in [false, true] {
        m.select_section(ManageSection::Firewall);
        m.refresh(false).wait().await;
        let gate = hold(&mock, 1);
        let work = m.submit_rule(RuleDraft {
            ports: "2222".into(),
            ..rule_draft(FirewallKind::Ufw, Some(tcp_rule(22)))
        });
        gate.entered().await;
        assert!(m.refusal(&ManageAction::Firewall).is_some());
        if leave {
            m.select_section(ManageSection::Services);
            assert!(m.guard_state().verifying.is_some());
        }
        gate.release();
        work.wait().await;
        let state = m.guard_state();
        assert!(state.verifying.is_none() && m.refusal(&ManageAction::Firewall).is_none());
        assert_eq!(state.question.is_some(), !leave);
        assert_eq!(matches!(state.notice, Some(FirewallNotice::Failed { .. })), leave);
        m.select_section(ManageSection::Cron);
    }
}

#[tokio::test(start_paused = true)]
async fn a_finished_write_closes_only_the_sheet_it_came_from() {
    let (_app, mock, m) = available(0).await;
    m.select_section(ManageSection::Security);
    m.refresh(false).wait().await;
    let address = "203.0.113.77".to_string();
    m.set_security_sheet(Some(SecuritySheet::Ban { address: address.clone() }));
    let gate = hold(&mock, 1);
    let work = m.ban_address(address, 24);
    gate.entered().await;
    m.set_security_sheet(Some(SecuritySheet::Logins));
    gate.release();
    work.wait().await;
    assert_eq!(m.guard_state().sheet, Some(SecuritySheet::Logins));
}
