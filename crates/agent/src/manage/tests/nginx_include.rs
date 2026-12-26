//! Exercise the main configuration through management frames with an isolated PATH.
use super::*;
use crate::manage::nginx;
use rokan_collect::sites::*;

const LINE: &str = "include /etc/nginx/conf.d/*.conf;";
fn host(config: &str) -> Fixture {
    let f = apply::host();
    fs::remove_dir(f.root().join("conf.d")).unwrap();
    fs::write(f.root().join("nginx.conf"), config).unwrap();
    f
}
fn list(f: &Fixture) -> SiteOverview {
    let ManageReply::Data { data, .. } = ManageReply::decode(&f.ask("manage.site_list", "")).unwrap() else {
        panic!()
    };
    data
}
fn include(f: &Fixture) -> IncludeResult {
    let reply = ManageReply::decode(&f.ask("manage.nginx_include", "")).unwrap();
    let ManageReply::Data { data, .. } = reply else { panic!("{reply:?}") };
    data
}

#[test]
fn include_states() {
    for glob in ["conf.d/*.conf", "sites-enabled/*"] {
        let f = host(&format!("http {{ include {glob}; }}"));
        assert_eq!(list(&f).include, IncludeState::Present);
    }
    let f = host("http {server {listen 80; server_name localhost;}}");
    assert_eq!(
        list(&f).include,
        IncludeState::Needed {
            path: f.root().join("nginx.conf").display().to_string(),
            line: LINE.into()
        }
    );
    let f = host("include http.conf;");
    fs::write(f.root().join("http.conf"), "http {}").unwrap();
    assert_eq!(
        list(&f).include,
        IncludeState::Manual {
            line: LINE.into(),
            reason: IncludeManual::NoHttpBlock
        }
    );
    let f = host("http {}");
    fake(&f.dir, "nginx", r#"echo '--conf-path=/opt/nginx.conf --user=http' >&2"#);
    assert_eq!(
        list(&f).include,
        IncludeState::Manual {
            line: LINE.into(),
            reason: IncludeManual::OtherMainConfig
        }
    );
    assert_eq!(error(&f.request(ManageRequest::NginxInclude)), ManageError::Invalid);
    assert_eq!(fs::read_to_string(f.root().join("nginx.conf")).unwrap(), "http {}");
}

#[test]
fn include_line_placement() {
    for (before, after, nl) in [
        ("http {\n", "} # end\n", "\n"),
        ("http { sendfile on; ", "} events {}", "\n"),
        ("http {\r\n", "  }\r\n", "\r\n"),
        ("http {\n", "}", "\n"),
        ("http { map $a $b { default x; }\n", "}\n", "\n"),
        ("http { # }\n server { return 200 '中}'; }\n", "}", "\n"),
    ] {
        let f = host(&format!("{before}{after}"));
        include(&f);
        let sep = if before.ends_with('\n') { "" } else { nl };
        assert_eq!(
            fs::read_to_string(f.root().join("nginx.conf")).unwrap(),
            format!("{before}{sep}    {LINE}{nl}{after}")
        );
    }
}

#[test]
fn include_applies_and_reloads() {
    let original = "events {}\nhttp {}\n";
    let f = host(original);
    let result = include(&f);
    let backup = PathBuf::from(result.backup);
    assert_eq!(backup.parent().unwrap(), f.root().join("rokan/backup"));
    let name = backup.file_name().unwrap().to_str().unwrap();
    name.strip_prefix("nginx.conf.").unwrap().parse::<u64>().unwrap();
    assert_eq!(fs::read_to_string(backup).unwrap(), original);
    assert_eq!(fs::metadata(f.root().join("conf.d")).unwrap().permissions().mode() & 0o777, 0o755);
    assert_eq!(f.args().matches("reload nginx").count(), 1);
    let overview = list(&f);
    assert_eq!(overview.include, IncludeState::Present);
    assert!(overview.directory.is_some());
}

#[test]
fn include_reverts_on_failed_test() {
    for existing in [true, false] {
        let f = host("http {}");
        if existing {
            fs::create_dir(f.root().join("conf.d")).unwrap();
        }
        fs::write(f.dir.path().join("reject"), "").unwrap();
        let err = error(&f.request(ManageRequest::NginxInclude));
        assert!(matches!(err, ManageError::Rejected { output } if output.contains("test failed")));
        assert_eq!(fs::read_to_string(f.root().join("nginx.conf")).unwrap(), "http {}");
        assert!(!f.args().contains("reload"));
        assert_eq!(f.root().join("conf.d").exists(), existing);
    }
}

#[test]
fn fresh_install_adds_include() {
    for fresh in [true, false] {
        let f = host("http {}");
        if fresh {
            fs::remove_file(f.root().join("nginx.conf")).unwrap();
            fs::rename(f.dir.path().join("nginx"), f.dir.path().join("new")).unwrap();
        }
        fake(
            &f.dir,
            "pacman",
            r#"test "$1" != -Qu || exit 1
printf 'http {}' > "$PATH/etc/nginx/nginx.conf"
/bin/mv "$PATH/new" "$PATH/nginx""#,
        );
        fake(&f.dir, "systemctl", r#"echo "$*" >> "$PATH/args"; echo active"#);
        packages::start(&f).unwrap();
        let (out, done) = packages::result(&f);
        assert!(
            matches!(
                done,
                InstallChunk::Done {
                    started: true,
                    failure: None,
                    ..
                }
            ),
            "{out} {done:?}"
        );
        assert_eq!(fs::read_to_string(f.root().join("nginx.conf")).unwrap().contains(LINE), fresh);
    }
}

#[test]
fn fresh_install_reports_include_backup() {
    let f = host("http {}");
    fs::remove_file(f.root().join("nginx.conf")).unwrap();
    fs::rename(f.dir.path().join("nginx"), f.dir.path().join("new")).unwrap();
    fake(
        &f.dir,
        "pacman",
        r#"test "$1" != -Qu || exit 1
printf 'http {}' > "$PATH/etc/nginx/nginx.conf"
/bin/mv "$PATH/new" "$PATH/nginx""#,
    );
    fake(&f.dir, "systemctl", "echo active");
    packages::start(&f).unwrap();
    let InstallChunk::Done { notes, .. } = packages::result(&f).1 else { panic!() };
    let [InstallNote::IncludeAdded { backup }] = notes.as_slice() else { panic!() };
    assert_eq!(fs::read_to_string(backup).unwrap(), "http {}");
}

#[test]
fn worker_user_fallbacks() {
    for (config, flags, user) in [
        ("user www-data; http {}", "--user=http", "www-data"),
        ("http {}", "--user=http", "http"),
        ("http {}", "", "nobody"),
    ] {
        let f = host(config);
        fake(&f.dir, "nginx", &format!("echo '{flags}' >&2"));
        let m = &f.server.manager;
        assert_eq!(nginx::worker_user(&nginx::scan(m), &m.limits), user);
    }
}

#[test]
fn existing_configuration_survives_new_binary() {
    let f = host("http {}");
    fs::rename(f.dir.path().join("nginx"), f.dir.path().join("new")).unwrap();
    fake(
        &f.dir,
        "pacman",
        r#"test "$1" != -Qu || exit 1
/bin/mv "$PATH/new" "$PATH/nginx""#,
    );
    fake(&f.dir, "systemctl", r#"echo "$*" >> "$PATH/args"; echo active"#);
    packages::start(&f).unwrap();
    let InstallChunk::Done { notes, failure, .. } = packages::result(&f).1 else {
        panic!()
    };
    assert_eq!(failure, None);
    assert_eq!(fs::read(f.root().join("nginx.conf")).unwrap(), b"http {}");
    assert!(notes.is_empty() && !f.args().contains("reload"));
}
