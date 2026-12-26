use super::*;
use rokan_core::collect::sites::SiteRow;

type Row<'a> = (Option<&'a str>, &'a str, u32);

fn set(mock: &MockBackend, rows: &[Row]) {
    let mut data = mock.sites(SHOWCASE_HOSTS[0]);
    let mut row = data.sites[0].clone();
    row.condition = SiteCondition::Unloaded;
    data.sites = rows
        .iter()
        .map(|&(domain, file, line)| SiteRow {
            name: domain.map(|d| format!("{d}-{line}")),
            domains: domain.map(str::to_owned).into_iter().collect(),
            file: file.into(),
            line,
            ..row.clone()
        })
        .collect();
    mock.set_sites(SHOWCASE_HOSTS[0], data);
}
fn selected(m: &ManageModel) -> Option<(String, u32)> {
    let pane = m.sites_pane(0);
    let row = &pane.list?.sites[pane.selected? as usize];
    Some((row.file.clone(), row.line))
}
fn at(file: &str, line: u32) -> Option<(String, u32)> {
    Some((file.into(), line))
}

#[tokio::test(start_paused = true)]
async fn sites_have_one_order_and_keep_the_selection() {
    let (_app, mock, m) = firewall_host(0).await;
    m.select_section(ManageSection::Sites);
    let rows = [
        (Some("b.test"), "/z.conf", 1),
        (Some("a.test"), "/y.conf", 9),
        (None, "/x.conf", 3),
        (Some("a.test"), "/y.conf", 2),
        (Some("a.test"), "/x.conf", 7),
    ];
    set(&mock, &rows);
    let view = m.sites().await.unwrap();
    assert_eq!(
        view.sites.iter().map(|s| (s.file.as_str(), s.line)).collect::<Vec<_>>(),
        [("/x.conf", 3), ("/x.conf", 7), ("/y.conf", 2), ("/y.conf", 9), ("/z.conf", 1)]
    );
    let count = [("path", crate::i18n::Arg::Str("/".into())), ("count", crate::i18n::Arg::Str("5".into()))];
    assert_eq!(view.unloaded, Some(crate::i18n::tf("ui-site-not-included", &count)));
    assert_eq!(selected(&m), at("/x.conf", 3));
    m.select_site(&view.sites[3]).wait().await;
    assert_eq!(selected(&m), at("/y.conf", 9));
    for (rows, expected) in [
        (vec![(Some("0.test"), "/0.conf", 1), rows[1]], at("/y.conf", 9)),
        (vec![(Some("0.test"), "/0.conf", 1), (Some("a.test"), "/moved.conf", 9)], at("/moved.conf", 9)),
        (vec![(Some("0.test"), "/0.conf", 1), (Some("c.test"), "/z.conf", 1)], at("/0.conf", 1)),
        (vec![], None),
    ] {
        set(&mock, &rows);
        m.sites().await.unwrap();
        assert_eq!(selected(&m), expected, "{rows:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn a_filter_moves_the_selection_to_a_visible_row() {
    let (_app, mock, m) = firewall_host(0).await;
    m.select_section(ManageSection::Sites);
    let rows = [(None, "/x.conf", 3), (Some("a.test"), "/y.conf", 2), (Some("b.test"), "/z.conf", 1)];
    set(&mock, &rows);
    m.sites().await.unwrap();
    m.filter_sites(Some(false), String::new()).wait().await;
    let pane = m.sites_pane(0);
    assert_eq!((pane.rows, pane.handwritten, pane.selected), (vec![1, 2], 1, Some(1)));
    m.filter_sites(Some(false), "B.TEST".into()).wait().await;
    assert_eq!(selected(&m), at("/z.conf", 1));
    set(&mock, &rows[..2]);
    m.sites().await.unwrap();
    let pane = m.sites_pane(0);
    assert!(pane.rows.is_empty() && pane.selected.is_none() && pane.detail.is_none());
    m.filter_sites(Some(true), String::new()).wait().await;
    assert_eq!(selected(&m), at("/x.conf", 3));
}

#[tokio::test(start_paused = true)]
async fn a_jump_waits_for_the_list_and_names_one_row() {
    let (_app, mock, m) = firewall_host(0).await;
    let row = (Some("b.test"), "/z.conf", 1);
    set(&mock, &[(Some("a.test"), "/y.conf", 2), row]);
    m.select_section(ManageSection::Certs);
    let block = |names: &[&str], listen: &[&str]| SiteTarget::Block {
        names: names.iter().map(|n| (*n).into()).collect(),
        listen: listen.iter().map(|n| (*n).into()).collect(),
    };
    m.show_site(SiteTarget::Named { name: "b.test-1".into() });
    assert!(m.state().section == ManageSection::Sites && m.sites_pane(0).list.is_none());
    m.refresh(false).wait().await;
    let reveal = m.sites_pane(0).reveal;
    assert!(selected(&m) == at("/z.conf", 1) && reveal > 0);
    m.refresh(false).wait().await;
    assert_eq!(m.sites_pane(0).reveal, reveal);

    m.filter_sites(None, "a.test".into()).wait().await;
    m.show_site(SiteTarget::Named { name: "b.test-1".into() });
    assert_eq!((selected(&m), m.sites_pane(0).query.as_str()), (at("/z.conf", 1), ""));

    let mut data = mock.sites(SHOWCASE_HOSTS[0]);
    let mut other = data.sites[1].clone();
    (other.file, other.listen) = ("/other.conf".into(), vec!["8443 ssl".into()]);
    let listen = data.sites[1].listen.clone();
    let listen: Vec<_> = listen.iter().map(String::as_str).collect();
    data.sites.push(other);
    mock.set_sites(SHOWCASE_HOSTS[0], data);
    m.refresh(false).wait().await;
    m.show_site(block(&["b.test"], &["8443 ssl"]));
    assert_eq!(selected(&m), at("/other.conf", 1));
    m.show_site(block(&["b.test"], &listen));
    assert_eq!(selected(&m), at("/z.conf", 1));
    let mut data = mock.sites(SHOWCASE_HOSTS[0]);
    data.sites[2].listen = data.sites[1].listen.clone();
    mock.set_sites(SHOWCASE_HOSTS[0], data);
    m.show_site(block(&["b.test"], &listen));
    m.refresh(false).wait().await;
    for target in [block(&["b.test"], &listen), SiteTarget::Named { name: "gone".into() }] {
        m.show_site(target);
        m.refresh(false).wait().await;
        assert!(m.sites_pane(0).selected.is_none());
        m.filter_sites(None, "a".into()).wait().await;
        m.filter_sites(None, String::new()).wait().await;
    }
}

#[tokio::test(start_paused = true)]
async fn a_saved_site_is_selected_even_when_the_filter_hides_it() {
    let (_app, _, m) = firewall_host(0).await;
    m.select_section(ManageSection::Sites);
    m.refresh(false).wait().await;
    m.filter_sites(Some(false), "docs".into()).wait().await;
    let editor = site_editor(m.sites_pane(0).detail);
    editor.edit(SiteEdit::Domains { text: "local.test".into() });
    m.bind_site(Some(editor.clone()));
    let save = m.save_site(editor, vec![]);
    save.wait().await;
    let result = m.edit_result(save);
    assert!(result.saved.is_some(), "{:?}", result.failure);
    m.refresh(false).wait().await;
    let pane = m.sites_pane(0);
    assert_eq!((pane.manual, pane.query.as_str()), (None, ""));
    assert_eq!(
        pane.list.unwrap().sites[pane.selected.unwrap() as usize].name.as_deref(),
        Some("docs.example.com")
    );
    assert_eq!(pane.detail.unwrap().settings.name, "docs.example.com");
    assert_eq!(pane.saved.unwrap().name, "docs.example.com");
}

#[tokio::test(start_paused = true)]
async fn the_detail_stays_while_its_site_is_unchanged() {
    let (_app, mock, m) = firewall_host(0).await;
    m.select_section(ManageSection::Sites);
    m.refresh(false).wait().await;
    let row = m.site_list().sites.into_iter().find(|s| s.name.as_deref() == Some("docs.example.com")).unwrap();
    m.select_site(&row).wait().await;
    let detail = m.sites_pane(0).detail.unwrap();
    let gate = hold(&mock, 1);
    let refresh = m.refresh(false);
    gate.entered().await;
    assert_eq!(m.sites_pane(0).detail.as_ref(), Some(&detail));
    gate.release();
    refresh.wait().await;
    assert_eq!(m.sites_pane(0).detail, Some(detail));
    let known = m.state().sites_version;
    assert!(m.sites_pane(known).list.is_none());
}

#[tokio::test(start_paused = true)]
async fn certificates_keep_the_selection_and_name_their_sites() {
    let (_app, mock, m) = cert::ready(0).await;
    m.select_section(ManageSection::Certs);
    let certs = m.certs().await.unwrap().certs;
    let bound = certs.iter().position(|c| !c.used_by.is_empty()).unwrap();
    let unknown = m.cert_sites(&certs[bound]);
    assert!(unknown[0].target == Some(SiteTarget::Named { name: unknown[0].name.clone() }));
    m.sites().await.unwrap();
    let used = m.cert_sites(&certs[bound]);
    assert_eq!(
        used.iter().map(|s| &s.name).collect::<Vec<_>>(),
        certs[bound].used_by.iter().collect::<Vec<_>>()
    );
    let site = m.site_list().sites.into_iter().find(|s| s.name.as_ref() == Some(&used[0].name)).unwrap();
    assert!(used[0].target.is_some() && site.ports == used[0].ports);
    let mut plain = certs[bound].clone();
    plain.used_by.clear();
    plain.sites = vec![rokan_core::collect::manage::Site {
        names: site.domains.clone(),
        listen: site.listen.clone(),
        global: false,
    }];
    assert!(m.cert_sites(&plain)[0].target.is_some());
    plain.sites[0].listen = vec!["8443 ssl".into()];
    let other = m.cert_sites(&plain).remove(0);
    assert!(other.target.is_none() && other.name == site.domains.join(", ") && other.ports == "8443 ssl");
    plain.sites[0].global = true;
    assert!(m.cert_sites(&plain)[0].target.is_none());

    let selected = || {
        let pane = m.certs_pane(0);
        pane.selected.map(|i| pane.list.unwrap().certs[i as usize].fingerprint.clone())
    };
    let old = certs[bound].clone();
    m.select_cert(&old);
    assert_eq!(selected().as_ref(), Some(&old.fingerprint));
    let edit = |from: &str, to: &str| {
        mock.edit_certs(SHOWCASE_HOSTS[0], |list| {
            list.certs.iter_mut().find(|c| c.fingerprint == from).unwrap().fingerprint = to.into();
        })
    };
    edit(&old.fingerprint, "renewed");
    m.certs().await.unwrap();
    assert_eq!(selected().as_deref(), Some("renewed"));
    let file = certs.iter().find(|c| c.binding.is_none()).unwrap();
    m.select_cert(file);
    m.certs().await.unwrap();
    assert_eq!(selected().as_ref(), Some(&file.fingerprint));
    edit(&file.fingerprint, "gone");
    m.certs().await.unwrap();
    assert_eq!(selected(), Some(m.cert_list().certs[0].fingerprint.clone()));
}

#[tokio::test(start_paused = true)]
async fn the_attention_filter_keeps_the_renewed_certificate() {
    let (_app, _, m) = cert::ready(0).await;
    m.select_section(ManageSection::Certs);
    let list = m.certs().await.unwrap();
    let index = |name: &str| list.certs.iter().position(|c| c.certbot.as_ref().is_some_and(|b| b.name == name)).unwrap() as u32;
    let row = index("example.com");
    m.filter_certs(true, String::new());
    assert!(!m.certs_pane(0).rows.contains(&row));
    let started = RenewChunk::Started {
        name: "example.com".into(),
        mode: RenewMode::Force,
    };
    m.sample_renewal(started, None);
    let pane = m.certs_pane(0);
    assert!(pane.attention && pane.rows.contains(&row) && pane.selected == Some(row));
    m.filter_certs(true, "WWW.EXAMPLE".into());
    assert_eq!(m.certs_pane(0).rows, [row]);
    m.filter_certs(false, "no such name".into());
    let pane = m.certs_pane(0);
    assert!(pane.rows.is_empty() && pane.selected.is_none());
}

#[tokio::test(start_paused = true)]
async fn a_site_opens_its_certificate_before_the_list_is_read() {
    let (_app, _, m) = cert::ready(0).await;
    m.select_section(ManageSection::Sites);
    m.sites().await.unwrap();
    let row = m.site_list().sites.into_iter().find(|s| s.name.as_deref() == Some("api.example.com")).unwrap();
    m.select_site(&row).wait().await;
    assert!(m.sites_pane(0).cert.is_none());
    m.show_site_cert();
    assert_eq!(m.state().section, ManageSection::Certs);
    m.filter_certs(false, "docs".into());
    m.refresh(false).wait().await;
    let pane = m.certs_pane(0);
    let cert = &pane.list.unwrap().certs[pane.selected.unwrap() as usize];
    assert!(cert.names.contains(&"api.example.com".to_string()) && pane.query.is_empty());
    m.select_section(ManageSection::Sites);
    assert!(m.sites_pane(0).cert.is_some());
}

#[tokio::test(start_paused = true)]
async fn a_filter_ends_with_the_page_and_the_selection_stays() {
    let (_app, _, m) = available(0).await;
    m.select_section(ManageSection::Sites);
    m.refresh(false).wait().await;
    let all = m.sites_pane(0);
    m.filter_sites(None, "docs".into()).wait().await;
    let shown = m.sites_pane(0);
    assert_eq!(shown.rows.len(), 1);
    m.filter_certs(true, "none".into());
    m.select_section(ManageSection::Certs);
    let left = m.sites_pane(0);
    assert_eq!((left.rows, left.selected, left.query), (all.rows, shown.selected, String::new()));
    assert!(!m.certs_pane(0).attention && !m.certs_pane(0).rows.is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_site_offers_only_a_readable_log_under_the_log_directory() {
    let (_app, _, m) = firewall_host(0).await;
    m.select_section(ManageSection::Sites);
    m.refresh(false).wait().await;
    let log = |path: &str| m.inspect(|s| s.page.logs.site_log(path)).unwrap();
    let traversal = "/var/log/../private.log";
    for path in [
        "",
        "/var/log/",
        "/etc/nginx/nginx.conf",
        traversal,
        "/var/log/btmp",
        "/var/log/syslog.2.gz",
        "/var/log/a/b/c.log",
    ] {
        assert_eq!(log(path), None, "{path}");
    }
    assert_eq!(log("/var/log/nginx/new.log").as_deref(), Some("nginx/new.log"));
    m.select_site(&m.sites_pane(0).list.unwrap().sites[1]).wait().await;
    let path = m.sites_pane(0).log.unwrap();
    m.show_site_log();
    m.refresh(false).wait().await;
    assert!(m.state().section == ManageSection::Logs && m.state().files_mode);
    assert_eq!(m.log_state().path, Some(path));
}
