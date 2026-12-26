//! Exercise the real management frames with a private configuration tree and PATH.

use super::*;
use crate::manage::nginx;
use rokan_collect::REPLY_LIMIT;
use rokan_collect::sites::*;
use sha2::{Digest, Sha256};

fn put(f: &Fixture, path: &str, data: &str) -> PathBuf {
    let file = f.server.manager.etc.join("nginx").join(path);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, data).unwrap();
    file
}

fn host(config: &str) -> Fixture {
    let f = Fixture::new();
    put(&f, "nginx.conf", config);
    fake(
        &f.dir,
        "systemctl",
        r#"case "$*" in
    "cat nginx") exit 0 ;;
    "is-active nginx") echo active ;;
    *) exit 1 ;;
esac"#,
    );
    fake(
        &f.dir,
        "nginx",
        r#"case "$*" in
    -v) echo 'nginx version: nginx/1.24.0' >&2 ;;
    -t) echo "nginx: configuration file $PATH/etc/nginx/nginx.conf test is successful" >&2 ;;
    *) exit 1 ;;
esac"#,
    );
    f
}

fn list(f: &Fixture) -> SiteOverview {
    let reply = ManageReply::<SiteOverview>::decode(&f.ask("manage.site_list", "")).unwrap();
    let ManageReply::Data { data, truncated: false } = reply else {
        panic!("{reply:?}")
    };
    data
}

#[test]
fn http_servers_keep_locations_and_source_across_includes() {
    let f = host(include_str!("../../../tests/fixtures/nginx/http.conf"));
    let target = put(
        &f,
        "sites-available/x",
        "\nserver\n{ server_name a.test; include shared; }\nserver { server_name b.test; root /b; }",
    );
    let link = f.server.manager.etc.join("nginx/sites-enabled/x");
    fs::create_dir_all(link.parent().unwrap()).unwrap();
    symlink("../sites-available/x", &link).unwrap();
    put(&f, "shared", "location / { proxy_pass http://backend; } access_log /logs/a; error_log /logs/b;");
    let data = list(&f);
    assert_eq!(data.status, NginxStatus::Running);
    assert_eq!(data.version.as_deref(), Some("1.24.0"));
    assert_eq!(data.read, NginxRead::Read);
    assert_eq!(data.sites.len(), 2);
    let row = &data.sites[0];
    assert_eq!(row.file, target.canonicalize().unwrap().display().to_string());
    assert_eq!(row.line, 2);
    assert_eq!(row.domains, ["a.test"]);
    assert_eq!(row.siblings, ["b.test"]);
    assert_eq!(row.listen, ["80"]);
    assert_eq!(row.target.as_deref(), Some("http://backend"));
    assert_eq!(row.access_log.as_deref(), Some("/logs/a"));
    assert!(row.tls.is_none());
    assert_eq!(data.sites[1].target.as_deref(), Some("/b"));
    let scan = nginx::scan(&f.server.manager);
    assert!(scan.files.contains(&target.canonicalize().unwrap()));
    assert_eq!(scan.servers[0].error_log.as_deref(), Some(std::path::Path::new("/logs/b")));
}

#[test]
fn broken_include_keeps_other_servers_and_first_error() {
    let f = host("http { include conf.d/*.conf; }");
    put(&f, "conf.d/1.conf", "server { server_name a; }");
    let broken = put(&f, "conf.d/2.conf", "server {\n server_name bad;");
    put(&f, "conf.d/3.conf", "server {server_name b;}");
    put(&f, "conf.d/4.conf", "}");
    let data = list(&f);
    assert_eq!(data.sites.iter().map(|r| r.domains[0].as_str()).collect::<Vec<_>>(), ["a", "b"]);
    let NginxRead::Failed {
        file,
        line: 2,
        problem: NginxProblem::Syntax,
    } = data.read
    else {
        panic!("{:?}", data.read)
    };
    assert_eq!(fs::canonicalize(file).unwrap(), broken.canonicalize().unwrap());
}

#[test]
fn only_direct_http_globs_select_existing_directories() {
    let f = host("http { include sites-enabled/*; include conf.d/*.conf; }");
    let root = f.server.manager.etc.join("nginx");
    assert!(list(&f).directory.is_none());
    fs::create_dir(root.join("sites-enabled")).unwrap();
    assert_eq!(list(&f).directory, Some(root.join("sites-enabled").display().to_string()));
    fs::create_dir(root.join("conf.d")).unwrap();
    assert_eq!(list(&f).directory, Some(root.join("conf.d").display().to_string()));
    put(&f, "nginx.conf", "http {include sites-enabled/*; server {include conf.d/*.conf;} }");
    assert_eq!(list(&f).directory, Some(root.join("sites-enabled").display().to_string()));
    put(&f, "nginx.conf", "stream { include conf.d/*.conf; }");
    assert_eq!(list(&f).directory, None);
}

#[test]
fn inherited_http_certificate_and_worker_group() {
    let f = host("user root; http { server {listen 443 ssl;} ssl_certificate cert; ssl_certificate_key key; }");
    put(&f, "cert", include_str!("../../../tests/fixtures/certs/rsa.pem"));
    let scan = nginx::scan(&f.server.manager);
    assert_eq!(scan.user.as_deref(), Some("root"));
    assert_eq!(scan.servers[0].key, Some(f.server.manager.etc.join("nginx/key")));
    let data = list(&f);
    assert!(data.worker_group);
    assert_eq!(data.sites[0].tls.as_ref().unwrap().not_after, Some(1798761600));
    assert_eq!(data.sites[0].listen, ["443 ssl"]);
}

#[test]
fn installation_and_service_status_are_independent() {
    let f = Fixture::new();
    fake(&f.dir, "apt-get", "exit 1");
    fake(&f.dir, "systemctl", "exit 1");
    assert_eq!(
        list(&f).status,
        NginxStatus::Absent {
            installer: Some(Installer::Apt)
        }
    );
    fake(&f.dir, "systemctl", "exit 0");
    assert_eq!(list(&f).status, NginxStatus::Unmanaged { reason: Unmanaged::NoBinary });
    let f = host("http {}");
    fake(&f.dir, "systemctl", r#"[ "$1" = cat ] && exit 0; echo inactive; exit 3"#);
    assert_eq!(list(&f).status, NginxStatus::Stopped);
    fake(&f.dir, "systemctl", r#"[ "$1" = cat ] && exit 0; exit 1"#);
    assert_eq!(
        list(&f).status,
        NginxStatus::Unmanaged {
            reason: Unmanaged::StatusUnknown
        }
    );
    fake(&f.dir, "systemctl", "exit 1");
    assert!(matches!(list(&f).status, NginxStatus::Unmanaged { .. }));
}

#[test]
fn foreign_config_and_bounded_diagnostics() {
    let f = host("http {}");
    fake(
        &f.dir,
        "nginx",
        r#"echo 'nginx: configuration file /usr/local/nginx/conf/nginx.conf test is successful' >&2"#,
    );
    assert_eq!(
        list(&f).status,
        NginxStatus::Unmanaged {
            reason: Unmanaged::OtherConfig {
                path: "/usr/local/nginx/conf/nginx.conf".into()
            }
        }
    );
    fake(&f.dir, "nginx", r#"printf 'broken %05000d' 1 >&2; exit 1"#);
    let data = list(&f);
    let broken = data.broken.unwrap();
    assert!(broken.starts_with("broken "));
    assert!(broken.len() <= 4096);
    assert_eq!(nginx::test(&f.server.manager.limits), Ok(Err(broken)));
}

#[test]
fn selinux_requires_both_enforcement_and_a_proxy() {
    let f = host("http {}");
    let m = &f.server.manager;
    assert_eq!(nginx::selinux(m, true), Selinux::Off);
    fs::create_dir_all(m.selinux.join("booleans")).unwrap();
    let boolean = m.selinux.join("booleans/httpd_can_network_connect");
    fs::write(&boolean, "0 1").unwrap();
    fs::write(m.selinux.join("enforce"), "0").unwrap();
    assert_eq!(nginx::selinux(m, true), Selinux::Off);
    fs::write(m.selinux.join("enforce"), "1").unwrap();
    assert_eq!(nginx::selinux(m, true), Selinux::Blocked);
    assert_eq!(nginx::selinux(m, false), Selinux::Allowed);
    fs::write(boolean, "1 0").unwrap();
    assert_eq!(nginx::selinux(m, true), Selinux::Allowed);
}

#[test]
fn tcp_listeners_keep_all_owners_and_unknown_processes() {
    let f = Fixture::new();
    fake(
        &f.dir,
        "ss",
        r#"[ "$*" = "-H -ltnp" ] || exit 1
echo 'LISTEN 0 128 0.0.0.0:80 0.0.0.0:* users:(("nginx",pid=4,fd=6),("nginx",pid=2,fd=6))'
echo 'LISTEN 0 128 [::]:80 [::]:* users:(("other",pid=5,fd=7))'
echo 'LISTEN 0 128 *:22 *:*'"#,
    );
    let ports = nginx::listeners(&f.server.manager.limits).unwrap();
    assert_eq!(ports[&80], ["nginx", "other"]);
    assert!(ports[&22].is_empty());
}

#[test]
fn saved_settings_determine_condition_without_duplicate_rows() {
    let f = host("http {include conf.d/*.conf;}");
    let conf = "server {server_name example.org;}";
    let file = put(&f, "conf.d/rokan-web.conf", conf);
    let save = |enabled| {
        put(
            &f,
            "rokan/sites/web.json",
            &format!(
                r#"{{
            "settings":{{"name":"web","kind":"static","domains":["example.org"],"http":80,
            "proxies":[],"root":"/var/www/web","index":["index.html"],"rules":[],"users":[],"custom":""}},
            "revision":7,"enabled":{enabled},"directory":"{}","digest":"{}","owns_root":true
        }}"#,
                file.parent().unwrap().display(),
                hex::encode(Sha256::digest(conf))
            ),
        );
    };
    save(true);
    let condition = || {
        let mut data = list(&f);
        assert_eq!(data.sites.len(), 1);
        let row = data.sites.remove(0);
        assert_eq!(row.name.as_deref(), Some("web"));
        assert_eq!(row.revision, Some(7));
        assert_eq!(row.target.as_deref(), Some("/var/www/web"));
        row.condition
    };
    assert_eq!(condition(), SiteCondition::Enabled);
    fs::write(&file, "server {} server {}").unwrap();
    assert_eq!(condition(), SiteCondition::Edited);
    fs::write(&file, conf).unwrap();
    put(&f, "nginx.conf", "stream { include conf.d/*.conf; }");
    assert_eq!(condition(), SiteCondition::Unloaded);
    put(&f, "nginx.conf", "http {}");
    assert_eq!(condition(), SiteCondition::Unloaded);
    put(&f, "nginx.conf", "http {include conf.d/*.conf;}");
    fs::remove_file(&file).unwrap();
    assert_eq!(condition(), SiteCondition::Missing);
    save(false);
    assert_eq!(condition(), SiteCondition::Disabled);
}

#[test]
fn bounded_reply_does_not_truncate_scan() {
    let f = host("http { include conf.d/*.conf; }");
    for i in 0..300 {
        let names = (0..50)
            .map(|j| format!("s{i:03}-{j}.{}.{}.example", "a".repeat(50), "b".repeat(50)))
            .collect::<Vec<_>>()
            .join(" ");
        put(
            &f,
            &format!("conf.d/{i:03}.conf"),
            &format!("server {{ server_name {names}; ssl_certificate {i}.pem; }}"),
        );
    }
    let body = f.ask("manage.site_list", "");
    assert!(body.len() <= REPLY_LIMIT);
    let ManageReply::Data { data, truncated: true } = ManageReply::<SiteOverview>::decode(&body).unwrap() else {
        panic!()
    };
    assert_eq!(data.read, NginxRead::Read);
    assert!((200..300).contains(&data.sites.len()));
    assert!(data.sites.last().unwrap().domains[0].starts_with(&format!("s{:03}-", data.sites.len() - 1)));
    let scan = nginx::scan(&f.server.manager);
    assert_eq!(scan.servers.len(), 300);
    assert_eq!(scan.servers[299].names.len(), 50);
    assert!(scan.servers[299].certificate.as_ref().unwrap().ends_with("299.pem"));
}

#[test]
fn explicit_overrides_suppress_http_defaults() {
    let f = host(
        "http {
        access_log /logs/http;
        ssl_certificate public.pem;
        ssl_certificate_key private.pem;
        server { server_name a; access_log off; ssl_certificate $host.pem; ssl_certificate_key $host.key; }
        server { server_name b; }
    }",
    );
    let data = list(&f);
    assert!(data.sites[0].access_log.is_none());
    assert!(data.sites[0].tls.is_none());
    assert_eq!(data.sites[1].access_log.as_deref(), Some("/logs/http"));
    assert!(data.sites[1].tls.as_ref().unwrap().path.ends_with("/public.pem"));
}

#[cfg(target_os = "macos")]
#[test]
fn mac_rejects_site_queries_and_install_follow_ends_after_error() {
    let mut f = host("http {}");
    f.server_mut().manager.proc.clear();
    assert_eq!(error(&f.ask("manage.site_list", "")), ManageError::UNAVAILABLE);
    let mut reader = f.stream("manage.package_view", "");
    assert_eq!(error(&frame(&mut reader)), ManageError::UNAVAILABLE);
    assert!(frame(&mut reader).is_empty());
}

#[test]
fn sibling_domains_identify_other_blocks_even_with_the_same_name() {
    let f = host("http { server { server_name shared; } server { server_name shared; listen 8080; } }");
    let data = list(&f);
    assert_eq!(data.sites.len(), 2);
    for row in data.sites {
        assert_eq!(row.siblings, ["shared"]);
    }
}

use std::os::unix::fs::MetadataExt;
use std::path::Path;

pub(super) fn writable() -> Fixture {
    let mut f = super::apply::host();
    f.uid = unsafe { libc::geteuid() };
    f.gid = unsafe { libc::getegid() };
    fs::create_dir(&f.server.manager.www).unwrap();
    fs::create_dir_all(f.server.manager.proc.join("self")).unwrap();
    fs::write(f.server.manager.proc.join("self/mountinfo"), "1 0 0:1 / / rw - ext4 root rw\n").unwrap();
    f
}

pub(super) fn proxy() -> SiteSettings {
    SiteSettings {
        name: "web".into(),
        kind: SiteType::Proxy,
        domains: vec!["example.org".into()],
        http: Some(80),
        https: None,
        proxies: vec![
            SiteProxy {
                path: "/".into(),
                target: "http://127.0.0.1:3000".into(),
                websocket: true,
            },
            SiteProxy {
                path: "/api".into(),
                target: "https://backend".into(),
                websocket: false,
            },
        ],
        root: None,
        index: vec![],
        redirect: None,
        rules: vec![],
        users: vec![],
        limit: None,
        origin: None,
        ban: None,
        custom: String::new(),
        stats: true,
    }
}

fn static_site(root: &Path) -> SiteSettings {
    SiteSettings {
        kind: SiteType::Static,
        proxies: vec![],
        root: Some(root.display().to_string()),
        index: vec!["index.html".into(), "index.htm".into()],
        ..proxy()
    }
}

fn user(name: &str) -> SiteUser {
    SiteUser {
        name: name.into(),
        password: Some(Secret::from("password-sentinel".to_string())),
    }
}

fn applied(body: Vec<u8>) -> Result<u64, ManageError> {
    match ManageReply::<SiteApplied>::decode(&body).unwrap() {
        ManageReply::Error(e) => Err(e),
        ManageReply::Data { data, .. } => Ok(data.revision.unwrap_or_default()),
    }
}

pub(super) fn save(f: &Fixture, site: SiteSettings, revision: Option<u64>) -> Result<u64, ManageError> {
    applied(f.request(ManageRequest::SiteSave { link: None, site, revision }))
}

pub(super) fn change(f: &Fixture, revision: u64, change: SiteChange) -> Result<u64, ManageError> {
    applied(f.request(ManageRequest::SiteState {
        link: None,
        name: "web".into(),
        revision,
        change,
    }))
}

fn detail(f: &Fixture) -> SiteDetail {
    let body = f.request(ManageRequest::SiteGet { name: "web".into() });
    let ManageReply::Data { data, .. } = ManageReply::<SiteDetail>::decode(&body).unwrap() else {
        panic!()
    };
    data
}

#[test]
fn lifecycle_checks_revisions_and_limits_history() {
    let f = writable();
    let path = f.root().join("conf.d/rokan-web.conf");
    assert_eq!(save(&f, proxy(), None), Ok(1));
    assert!(path.exists());
    assert_eq!(list(&f).sites[0].condition, SiteCondition::Enabled);
    assert_eq!(detail(&f).history.len(), 1);
    assert!(!detail(&f).config.contains("[::]"));
    assert_eq!(save(&f, proxy(), Some(1)), Ok(2));
    assert_eq!(save(&f, proxy(), Some(1)), Err(ManageError::Conflict));
    for i in 2..6 {
        assert_eq!(save(&f, proxy(), Some(i)), Ok(i + 1));
    }
    assert_eq!(detail(&f).history.len(), 5);
    assert_eq!(change(&f, 6, SiteChange::Disable), Ok(7));
    assert!(!detail(&f).enabled && !path.exists());
    assert_eq!(change(&f, 7, SiteChange::Enable), Ok(8));
    assert!(path.exists());
    fs::write(&path, "server {}").unwrap();
    assert_eq!(list(&f).sites[0].condition, SiteCondition::Edited);
    assert_eq!(change(&f, 8, SiteChange::Overwrite), Ok(9));
    assert_eq!(list(&f).sites[0].condition, SiteCondition::Enabled);
    change(&f, 9, SiteChange::Detach).unwrap();
    assert!(list(&f).sites[0].name.is_none());
    assert!(!f.root().join("rokan/sites/web.json").exists());
}

#[test]
fn conflicts_use_all_domains_including_disabled_and_manual() {
    let f = writable();
    let mut other = proxy();
    other.name = "other".into();
    other.domains = vec!["EXAMPLE.org.".into()];
    save(&f, proxy(), None).unwrap();
    let conflict = |site: SiteSettings| match save(&f, site, None) {
        Err(ManageError::Site {
            fault: SiteFault::DomainTaken { site, port: 80, .. },
        }) => site,
        result => panic!("{result:?}"),
    };
    assert_eq!(conflict(other.clone()), "web");
    change(&f, 1, SiteChange::Disable).unwrap();
    assert_eq!(conflict(other.clone()), "web");
    put(&f, "conf.d/local.conf", "server {listen [::]:80; server_name Local.Test.;}");
    other.domains = vec!["local.test".into()];
    assert_eq!(conflict(other.clone()), "Local.Test.");
    other.domains = vec!["*.example.org".into()];
    save(&f, other, None).unwrap();
    save(
        &f,
        SiteSettings {
            name: "a".into(),
            domains: vec!["a.example.org".into()],
            ..proxy()
        },
        None,
    )
    .unwrap();
}

#[test]
fn ports_names_and_unloaded_files() {
    let f = writable();
    let ss = f.dir.path().join("listeners");
    let nginx = fs::read(&ss).unwrap();
    fs::write(&ss, "LISTEN 0 128 *:80 *:* users:((\"sshd\",pid=2,fd=1))\n").unwrap();
    assert!(matches!(
        save(&f, proxy(), None),
        Err(ManageError::Site {
            fault: SiteFault::PortBusy { port: 80, .. }
        })
    ));
    fs::write(ss, nginx).unwrap();
    let file = put(&f, "conf.d/rokan-web.conf", "server {}");
    assert_eq!(save(&f, proxy(), None), Err(ManageError::Site { fault: SiteFault::NameTaken }));
    assert_eq!(fs::read(&file).unwrap(), b"server {}");
    fs::remove_file(&file).unwrap();
    save(&f, proxy(), None).unwrap();
    put(&f, "nginx.conf", "http {}");
    assert_eq!(list(&f).sites[0].condition, SiteCondition::Unloaded);
    assert!(file.exists());
}

#[test]
fn access_requires_worker_and_keeps_current_hash_on_restore() {
    let f = writable();
    put(&f, "nginx.conf", "user rokan-nonexistent-worker; http { include conf.d/*.conf; }");
    let mut site = proxy();
    site.users = vec![user("alice"), user("bob")];
    assert_eq!(
        save(&f, site.clone(), None),
        Err(ManageError::Site {
            fault: SiteFault::NoWorkerGroup
        })
    );
    let account = std::env::var("USER").unwrap();
    put(&f, "nginx.conf", &format!("user {}; http {{ include conf.d/*.conf; }}", account));
    let mut missing = site.clone();
    missing.users[0].password = None;
    assert!(matches!(
        save(&f, missing, None),
        Err(ManageError::Site {
            fault: SiteFault::UserPassword { .. }
        })
    ));
    save(&f, site, None).unwrap();
    let auth = f.root().join("rokan/htpasswd/web");
    let meta = auth.metadata().unwrap();
    assert_eq!((meta.mode() & 0o777, meta.gid()), (0o640, f.gid));
    assert_eq!(auth.parent().unwrap().metadata().unwrap().mode() & 0o777, 0o750);
    assert_eq!(f.root().join("rokan").metadata().unwrap().mode() & 0o777, 0o755);
    let hashes = fs::read(&auth).unwrap();
    assert!(hashes.starts_with(b"alice:$6$"));
    assert!(!fs::read_to_string(f.root().join("rokan/sites/web.json")).unwrap().contains("password-sentinel"));
    let mut current = detail(&f);
    let version = current.history.remove(0).id;
    assert!(current.settings.users.iter().all(|u| u.password.is_none()));
    save(&f, current.settings.clone(), Some(1)).unwrap();
    assert!(fs::read(&auth).unwrap() == hashes);
    current.settings.domains = vec!["new.test".into()];
    current.settings.users.remove(0);
    save(&f, current.settings, Some(2)).unwrap();
    let remaining = fs::read(&auth).unwrap();
    assert!(remaining.starts_with(b"bob:") && !remaining.windows(6).any(|w| w == b"alice:"));
    change(&f, 3, SiteChange::Restore { version }).unwrap();
    assert_eq!(detail(&f).settings.domains, ["example.org"]);
    assert!(fs::read(&auth).unwrap() == remaining);
}

#[test]
fn static_creation_cleanup_and_safe_deletion() {
    for case in ["owned", "link", "shared"] {
        let f = writable();
        let root = f.server.manager.www.join("web");
        let site = static_site(&root);
        assert_eq!(
            save(&f, static_site(&root.join("missing")), None),
            Err(ManageError::Site { fault: SiteFault::RootMissing })
        );
        fs::write(f.dir.path().join("reject"), "").unwrap();
        assert!(matches!(save(&f, site.clone(), None), Err(ManageError::Rejected { .. })));
        assert!(!root.exists());
        fs::remove_file(f.dir.path().join("reject")).unwrap();
        save(&f, site, None).unwrap();
        let meta = root.metadata().unwrap();
        assert_eq!((meta.mode() & 0o777, meta.uid(), meta.gid()), (0o755, f.uid, f.gid));
        assert_eq!(root.join("index.html").metadata().unwrap().mode() & 0o777, 0o644);
        assert!(!fs::read(root.join("index.html")).unwrap().is_empty());
        if case == "link" {
            fs::rename(&root, root.with_file_name("target")).unwrap();
            symlink("target", &root).unwrap();
        }
        if case == "shared" {
            fs::create_dir(root.join("shared")).unwrap();
            save(
                &f,
                SiteSettings {
                    name: "shared".into(),
                    domains: vec!["shared.test".into()],
                    ..static_site(&root.join("shared"))
                },
                None,
            )
            .unwrap();
        }
        change(&f, 1, SiteChange::Delete { root: true }).unwrap();
        assert_eq!(root.exists(), case != "owned");
        assert!(!f.root().join("rokan/sites/web.json").exists());
    }
}

#[test]
fn rendering_matches_configuration_fixtures() {
    use crate::manage::sites::render::{Context, render};
    let mut ctx = Context {
        ipv6: true,
        acme_root: Path::new("/var/www/rokan-acme"),
        logs: Path::new("/logs"),
        certificate: None,
        htpasswd: None,
    };
    let static_site = static_site(Path::new("/var/www/web"));
    let check = |site: &SiteSettings, ctx: &Context<'_>, fixture: &str| {
        let file = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/sites")
            .join(format!("{fixture}.conf"));
        assert_eq!(render(site, ctx), fs::read_to_string(file).unwrap(), "{fixture}");
    };
    check(&proxy(), &ctx, "proxy");
    check(&static_site, &ctx, "static");
    ctx.ipv6 = false;
    check(&static_site, &ctx, "ipv4");
    ctx.ipv6 = true;
    let redirect = SiteSettings {
        kind: SiteType::Redirect,
        proxies: vec![],
        redirect: Some(SiteRedirect {
            target: "https://target".into(),
            permanent: false,
            keep_path: true,
        }),
        ..proxy()
    };
    check(&redirect, &ctx, "redirect");
    let mut custom = static_site.clone();
    custom.rules.push(SiteRule {
        path: "/old".into(),
        target: "https://target".into(),
        permanent: true,
    });
    custom.custom = "    client_max_body_size 20m;".into();
    check(&custom, &ctx, "custom");
    let mut auth = static_site.clone();
    auth.users.push(user("alice"));
    auth.limit = Some(SiteLimit { rate: 5, burst: 10 });
    ctx.htpasswd = Some(Path::new("/auth"));
    check(&auth, &ctx, "auth");
    let mut protected = proxy();
    protected.name = "a-b".into();
    protected.limit = auth.limit;
    protected.users.clone_from(&auth.users);
    check(&protected, &ctx, "protected");
    ctx.htpasswd = None;
    ctx.certificate = Some((Path::new("/cert"), Path::new("/key")));
    for (name, port) in [("https", 443), ("port", 8443), ("hsts", 443)] {
        let tls = SiteTls {
            port,
            cert: CertRef::Certbot { name: "web".into() },
            redirect: true,
            http2: true,
            hsts: name == "hsts",
        };
        check(
            &SiteSettings {
                https: Some(tls),
                ..static_site.clone()
            },
            &ctx,
            name,
        );
    }
}

#[test]
fn retain_mounted_or_unverifiable_tree() {
    for suffix in [Some(""), Some("/uploads"), None] {
        let f = writable();
        let root = f.server.manager.www.join("web");
        save(&f, static_site(&root), None).unwrap();
        let info = f.server.manager.proc.join("self/mountinfo");
        if let Some(suffix) = suffix {
            fs::write(info, format!("5 1 0:1 / {}{suffix} rw - tmpfs tmpfs rw\n", root.display())).unwrap();
        } else {
            fs::remove_file(info).unwrap();
        }
        let reply = f.request(ManageRequest::SiteState {
            link: None,
            name: "web".into(),
            revision: 1,
            change: SiteChange::Delete { root: true },
        });
        assert!(root.join("index.html").exists());
        assert!(String::from_utf8(reply).unwrap().contains("root_mounted"));
    }
}

#[test]
fn retain_included_nested_roots_and_unknown_aliases() {
    for directive in ["alias ROOT/images/", "root ROOT", "alias $unknown", "root ROOT/../web"] {
        let f = writable();
        let root = f.server.manager.www.join("web");
        save(&f, static_site(&root), None).unwrap();
        put(&f, "conf.d/other.conf", "server { location /img/ { include alias; } }");
        put(&f, "alias", &format!("{};", directive.replace("ROOT", root.to_str().unwrap())));
        let reply = f.request(ManageRequest::SiteState {
            link: None,
            name: "web".into(),
            revision: 1,
            change: SiteChange::Delete { root: true },
        });
        assert!(root.exists());
        assert!(String::from_utf8(reply).unwrap().contains("root_referenced"));
    }
}

#[test]
fn refuse_linked_ancestors_for_publish_detach_and_www() {
    let f = writable();
    let outside = f.dir.path().join("outside");
    fs::create_dir_all(outside.join("web")).unwrap();
    fs::create_dir_all(f.root().join("rokan/history")).unwrap();
    let history = f.root().join("rokan/history/sites");
    symlink(&outside, &history).unwrap();
    assert!(save(&f, proxy(), None).is_err());
    assert_eq!(fs::read_dir(outside.join("web")).unwrap().count(), 0);
    fs::remove_file(&history).unwrap();
    save(&f, proxy(), None).unwrap();
    fs::rename(&history, history.with_file_name("previous")).unwrap();
    symlink(&outside, &history).unwrap();
    assert!(change(&f, 1, SiteChange::Detach).is_err());
    assert!(outside.join("web").exists());
    assert!(f.root().join("rokan/sites/web.json").exists());
    let f = writable();
    fs::remove_dir(&f.server.manager.www).unwrap();
    symlink(&outside, &f.server.manager.www).unwrap();
    fs::remove_dir(outside.join("web")).unwrap();
    assert!(save(&f, static_site(&f.server.manager.www.join("web")), None).is_err());
    assert!(!outside.join("web").exists());
}

#[test]
fn retry_after_failed_publication_preserves_snapshot_parent() {
    let f = writable();
    fake(
        &f.dir,
        "nginx",
        r#"
if [ "$1" = -t ] && [ -e "$PATH/etc/nginx/rokan/pending.json" ]; then
    echo third > "$PATH/etc/nginx/conf.d/rokan-web.conf"
    exit 1
fi
echo "nginx: configuration file $PATH/etc/nginx/nginx.conf test is successful" >&2"#,
    );
    assert!(matches!(save(&f, proxy(), None), Err(ManageError::RevertFailed { .. })));
    fs::remove_file(f.root().join("conf.d/rokan-web.conf")).unwrap();
    fs::remove_file(f.dir.path().join("nginx")).unwrap();
    fake(
        &f.dir,
        "nginx",
        r#"echo "nginx: configuration file $PATH/etc/nginx/nginx.conf test is successful" >&2"#,
    );
    crate::manage::sites::apply::retry(&f.server.manager).unwrap();
}

#[test]
fn custom_listen_conflicts_before_reload() {
    let f = writable();
    fs::write(f.dir.path().join("listeners"), "LISTEN 0 128 *:8081 *:* users:((\"other\",pid=1,fd=2))\n").unwrap();
    let mut site = proxy();
    site.custom = "listen 8081;".into();
    assert!(matches!(
        save(&f, site, None),
        Err(ManageError::Site {
            fault: SiteFault::PortBusy { port: 8081, .. }
        })
    ));
    assert!(!f.args().contains("reload"));
}

#[test]
fn long_warnings_keep_final_config_identity() {
    let f = writable();
    fake(
        &f.dir,
        "nginx",
        r#"i=0; while [ "$i" -lt 500 ]; do echo deprecated >&2; i=$((i+1)); done
echo "nginx: configuration file $PATH/etc/nginx/nginx.conf test is successful" >&2"#,
    );
    assert_eq!(list(&f).status, NginxStatus::Running);
}

#[test]
fn access_guards_upstream_redirects_and_distinct_zones() {
    use crate::manage::sites::render::{Context, render};
    let mut ctx = Context {
        ipv6: false,
        acme_root: Path::new("/acme"),
        logs: Path::new("/logs"),
        certificate: None,
        htpasswd: Some(Path::new("/auth")),
    };
    let mut site = proxy();
    site.name = "a-b".into();
    site.limit = Some(SiteLimit { rate: 1, burst: 0 });
    site.rules.push(SiteRule {
        path: "/old".into(),
        target: "https://target".into(),
        permanent: true,
    });
    let text = render(&site, &ctx);
    let headers = text.matches("proxy_set_header Authorization \"\";").count();
    let guarded = text.contains("try_files") && text.contains("location @");
    site.name = "a.b".into();
    ctx.htpasswd = None;
    let other = render(&site, &ctx);
    assert!(!other.contains("proxy_set_header Authorization"));
    assert_eq!((headers, guarded, text.lines().nth(1) != other.lines().nth(1)), (2, true, true));
}

#[test]
fn preserves_original_include_when_priority_changes() {
    let f = writable();
    fs::create_dir(f.root().join("sites-enabled")).unwrap();
    put(&f, "nginx.conf", "http {include sites-enabled/*;}");
    save(&f, proxy(), None).unwrap();
    put(&f, "nginx.conf", "http {include conf.d/*.conf; include sites-enabled/*;}");
    save(&f, proxy(), Some(1)).unwrap();
    change(&f, 2, SiteChange::Disable).unwrap();
    change(&f, 3, SiteChange::Enable).unwrap();
    assert!(f.root().join("sites-enabled/rokan-web.conf").exists());
}

#[test]
fn conflicts_with_edited_generated_domains() {
    let f = writable();
    save(&f, proxy(), None).unwrap();
    put(&f, "conf.d/rokan-web.conf", "server { server_name changed.test; }");
    let mut other = proxy();
    other.name = "other".into();
    other.domains = vec!["changed.test".into()];
    assert!(matches!(
        save(&f, other, None),
        Err(ManageError::Site {
            fault: SiteFault::DomainTaken { .. }
        })
    ));
}

#[test]
fn command_failure_has_separate_bounded_detail() {
    let f = writable();
    fake(
        &f.dir,
        "ss",
        r#"i=0; while [ "$i" -lt 500 ]; do echo "failure detail" >&2; i=$((i+1)); done; exit 1"#,
    );
    let error = save(&f, proxy(), None).unwrap_err();
    assert_eq!(error.word(), "site_command");
    assert!(matches!(error,ManageError::SiteCommand{output} if output.starts_with("failure") && output.len()<=4096));
}

#[test]
fn broken_symlinked_include_reports_editable_target() {
    let f = writable();
    let path = put(&f, "available/shop", "server {");
    symlink(&path, f.root().join("conf.d/shop.conf")).unwrap();
    let NginxRead::Failed { file, .. } = list(&f).read else { panic!() };
    assert_eq!(file, path.canonicalize().unwrap().display().to_string());
    let body = f.request(ManageRequest::SiteFileRead { path: file });
    assert!(matches!(ManageReply::<SiteFile>::decode(&body), Ok(ManageReply::Data { .. })));
}

#[test]
fn origin_ban_and_cleanup() {
    let f = writable();
    let mut s = proxy();
    s.ban = Some(SiteBan {
        maxretry: 30,
        findtime: 60,
        bantime: 3600,
    });
    assert_eq!(s.validate(), Err(SiteFault::BanNeedsLimit));
    s.limit = Some(SiteLimit { rate: 1, burst: 0 });
    s.origin = Some(SiteOrigin::Custom {
        ranges: vec!["127.0.0.1;".into()],
    });
    assert!(matches!(s.validate(), Err(SiteFault::OriginRange { .. })));
    s.origin = Some(SiteOrigin::Cloudflare);
    assert_eq!(
        save(&f, s.clone(), None),
        Err(ManageError::Site {
            fault: SiteFault::OriginUnsupported
        })
    );
    fake(
        &f.dir,
        "nginx",
        r#"case "$1" in -t) echo "nginx: configuration file $PATH/etc/nginx/nginx.conf test is successful" >&2;;-V) echo 'configure arguments: --with-http_realip_module' >&2;;-v) echo 'nginx version: nginx/1.24.0' >&2;; esac"#,
    );
    let jail = f.dir.path().join("etc/fail2ban/jail.d/rokan.local");
    fs::create_dir_all(jail.parent().unwrap()).unwrap();
    fs::create_dir_all(f.dir.path().join("etc/fail2ban/action.d")).unwrap();
    fs::write(f.dir.path().join("empty"), "").unwrap();
    fake(&f.dir, "fail2ban-client", super::security::CLIENT);
    let send = |site, revision| {
        let reply = f.request(ManageRequest::SiteSave {
            site,
            revision,
            link: Some(SshLink {
                port: 22,
                user: "alice".into(),
                client: "192.0.2.99".into(),
                method: LoginMethod::Publickey,
            }),
        });
        let ManageReply::Data { data, .. } = ManageReply::<SiteApplied>::decode(&reply).unwrap() else {
            panic!("{}", String::from_utf8_lossy(&reply))
        };
        data
    };
    let flag = f.dir.path().join("reject-ban");
    fs::write(&flag, "").unwrap();
    assert!(send(s.clone(), None).ban_pending);
    let config = f.root().join("conf.d/rokan-web.conf");
    let out = fs::read_to_string(&config).unwrap();
    for snippet in [
        "real_ip_header CF-Connecting-IP;",
        "set_real_ip_from 173.245.48.0/20;",
        "geo $rokan_ban_web",
        "if ($rokan_ban_web) { return 403; }",
    ] {
        assert!(out.contains(snippet), "{out}");
    }
    fs::remove_file(&flag).unwrap();
    s.origin = Some(SiteOrigin::Custom {
        ranges: vec!["2001:db8::/32".into()],
    });
    let applied = send(s, Some(1));
    assert!(!applied.ban_pending);
    assert_eq!(applied.added_self.as_deref(), Some("192.0.2.99"));
    let out = fs::read_to_string(&config).unwrap();
    assert!(out.contains("set_real_ip_from 2001:db8::/32;") && out.contains("real_ip_recursive on;"));
    assert!(fs::read_to_string(&jail).unwrap().contains("[rokan-site-web]"));
    let bans = f.root().join("rokan/bans/web.conf");
    assert!(bans.exists());
    fs::write(&bans, "192.0.2.3 1;\n192.0.2.3 1;\n").unwrap();
    let _ = f.ask("manage.security_state", "");
    assert_eq!(fs::read_to_string(&bans).unwrap(), "");
    fs::write(&flag, "").unwrap();
    change(&f, 2, SiteChange::Delete { root: false }).unwrap();
    fs::remove_file(&flag).unwrap();
    for _ in 0..2 {
        let result = f.ask("manage.site_ban_cleanup", r#"{"name":"web"}"#);
        let Ok(ManageReply::Data { data, .. }) = ManageReply::<SiteApplied>::decode(&result) else {
            panic!("cleanup failed")
        };
        assert!(!data.ban_pending);
        fs::write(&flag, "").unwrap();
    }
    assert!(!bans.exists());
    assert!(!fs::read_to_string(&jail).unwrap().contains("[rokan-site-web]"));
}

#[test]
fn resave_retries_stale_direct_site_jail() {
    let f = writable();
    let path = f.dir.path().join("etc/fail2ban/jail.d/rokan.local");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, "[rokan-site-web]\nenabled = true\n").unwrap();
    fs::write(f.dir.path().join("empty"), "").unwrap();
    fake(&f.dir, "fail2ban-client", super::security::CLIENT);
    save(&f, proxy(), None).unwrap();
    assert!(!fs::read_to_string(path).unwrap().contains("[rokan-site-web]"));
}

#[test]
fn stale_cleanup_cannot_touch_recreated_site() {
    let f = writable();
    save(&f, proxy(), None).unwrap();
    let path = put(&f, "rokan/bans/web.conf", "192.0.2.77 1;\n");
    let result = f.request(ManageRequest::SiteBanCleanup { name: "web".into() });
    assert!(matches!(
        ManageReply::<SiteApplied>::decode(&result),
        Ok(ManageReply::Error(ManageError::Conflict))
    ));
    assert_eq!(fs::read_to_string(path).unwrap(), "192.0.2.77 1;\n");
}

#[test]
fn first_default_root() {
    let f = writable();
    let www = &f.server.manager.www;
    fs::remove_dir(www).unwrap();
    save(&f, static_site(&www.join("web")), None).unwrap();
    assert_eq!(www.metadata().unwrap().mode() & 0o777, 0o755);
    assert!(www.join("web/index.html").is_file());
    let f = writable();
    let www = &f.server.manager.www;
    fs::remove_dir(www).unwrap();
    std::os::unix::fs::symlink(f.dir.path(), www).unwrap();
    assert!(save(&f, static_site(&www.join("web")), None).is_err());
}

fn stats_off() -> SiteSettings {
    SiteSettings { stats: false, ..proxy() }
}

#[test]
fn render_site_logs() {
    for (enabled, site) in [(true, proxy()), (false, stats_off())] {
        println!("stats={enabled}");
        let f = writable();
        save(&f, site, None).unwrap();
        let text = detail(&f).config;
        assert!(text.contains("/nginx/rokan-web.access.log;"), "stats={enabled}");
        if enabled {
            assert!(text.contains(r#"set $rokan_site "web";"#), "stats enabled");
            assert!(
                text.contains("access_log syslog:server=unix:/run/rokan-agent/stats.sock,nohostname,tag=rokan rokan_stats;"),
                "stats enabled"
            );
        } else {
            assert!(!text.contains("$rokan_site") && !text.contains("syslog:"), "stats disabled");
        }
    }
}

#[test]
fn stats_format_file_sorts_before_sites_and_is_not_a_site() {
    let f = writable();
    save(&f, proxy(), None).unwrap();
    let format = f.root().join("conf.d/00-rokan-stats.conf");
    assert!(format.exists() && format < f.root().join("conf.d/rokan-a.conf"));
    assert_eq!(list(&f).sites.len(), 1);
    assert_eq!(
        error(&f.request(ManageRequest::SiteFileRead {
            path: format.canonicalize().unwrap().display().to_string()
        })),
        ManageError::NotFound
    );
}

#[test]
fn stats_format_file_follows_sites() {
    let f = writable();
    let format = f.root().join("conf.d/00-rokan-stats.conf");
    let reject = f.dir.path().join("reject");
    fs::write(&reject, "").unwrap();
    assert!(matches!(save(&f, proxy(), None), Err(ManageError::Rejected { .. })));
    assert!(!format.exists());
    fs::remove_file(&reject).unwrap();
    save(&f, proxy(), None).unwrap();
    assert!(format.exists());
    let version = detail(&f).history[0].id.clone();
    fs::write(&reject, "").unwrap();
    assert!(matches!(save(&f, stats_off(), Some(1)), Err(ManageError::Rejected { .. })));
    assert!(format.exists());
    fs::remove_file(reject).unwrap();
    save(&f, stats_off(), Some(1)).unwrap();
    assert!(!format.exists());
    change(&f, 2, SiteChange::Restore { version }).unwrap();
    assert!(format.exists());
    change(&f, 3, SiteChange::Disable).unwrap();
    assert!(!format.exists());
    change(&f, 4, SiteChange::Enable).unwrap();
    assert!(format.exists());
    change(&f, 5, SiteChange::Delete { root: false }).unwrap();
    assert!(!format.exists());
}

#[test]
fn stats_format_fields() {
    let f = writable();
    save(&f, proxy(), None).unwrap();
    let text = fs::read_to_string(f.root().join("conf.d/00-rokan-stats.conf")).unwrap();
    assert!(text.starts_with("log_format rokan_stats escape=json"));
    let fields = text.split_once('\'').unwrap().1.split_once('\'').unwrap().0;
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(fields).unwrap(),
        serde_json::json!({
            "t":"$msec","s":"$status","b":"$body_bytes_sent","in":"$request_length","m":"$request_method","u":"$request_uri",
            "ip":"$remote_addr","r":"$http_referer","ua":"$http_user_agent","ct":"$sent_http_content_type","rt":"$request_time","site":"$rokan_site"
        })
    );
}

#[test]
fn site_delete_removes_stats_but_detach_keeps() {
    for change_kind in [SiteChange::Detach, SiteChange::Delete { root: false }] {
        let f = writable();
        save(&f, proxy(), None).unwrap();
        let path = f.server.manager.directory.join("stats/web");
        fs::create_dir_all(&path).unwrap();
        let keep = change_kind == SiteChange::Detach;
        change(&f, 1, change_kind).unwrap();
        assert_eq!(path.exists(), keep);
    }
}

#[test]
fn stats_bind_failure_reports_unavailable() {
    let f = Fixture::new();
    let layout = crate::Layout { root: f.dir.path().into() };
    fs::create_dir_all(layout.root.join("run/rokan-agent/stats.sock")).unwrap();
    assert!(stats::start(&layout, &f.server.manager).is_err());
    for (method, body) in [
        ("manage.site_stats", r#"{"query":{"site":null,"range":"today"}}"#),
        ("manage.site_stats_errors", r#"{"site":null,"limit":10}"#),
    ] {
        let reply: serde_json::Value = serde_json::from_slice(&f.ask(method, body)).unwrap();
        assert_eq!(reply["error"], "unavailable");
        assert!(reply["reason"].as_str().is_some_and(|s| !s.is_empty()));
    }
}

#[test]
fn stats_socket_follows_explicit_worker_group_on_apply() {
    let mut f = writable();
    let groups = std::process::Command::new("id").arg("-Gn").output().unwrap();
    let mut groups = std::str::from_utf8(&groups.stdout).unwrap().split_whitespace();
    let primary = groups.next().unwrap();
    let previous = groups.find(|&name| name != primary);
    let configure = |f: &Fixture, group: &str| put(f, "nginx.conf", &format!("user root {group}; http {{ include conf.d/*.conf; }}"));
    configure(&f, previous.unwrap_or("unknown-rokan-group"));
    let path = f.start_stats();
    let before = path.metadata().unwrap();
    configure(&f, primary);
    save(&f, stats_off(), None).unwrap();
    let after = path.metadata().unwrap();
    f.stop_stats();
    if previous.is_some() {
        assert_ne!(before.gid(), after.gid());
    } else {
        assert_eq!(before.mode() & 0o777, 0o600);
    }
    assert_eq!(before.ino(), after.ino());
    assert_eq!((after.mode() & 0o777, after.gid()), (0o660, f.gid));
}

#[test]
fn stats_rename_failure_keeps_site_deletion_retryable() {
    let f = writable();
    let revision = save(&f, proxy(), None).unwrap();
    let root = f.server.manager.directory.join("stats");
    fs::write(&root, "blocked").unwrap();
    assert!(change(&f, revision, SiteChange::Delete { root: false }).is_err());
    fs::remove_file(root).unwrap();
    change(&f, revision, SiteChange::Delete { root: false }).unwrap();
}
