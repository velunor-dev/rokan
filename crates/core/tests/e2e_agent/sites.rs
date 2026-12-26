//! Run only on the disposable nginx systemd host. Each reload can briefly leave
//! the old workers serving requests. Check the wire response before proceeding.
//! Credentials travel through stdin and ephemeral key files, never command lines.
//! The country fixture maps only TEST-NET-3 to US. Trust the loopback proxy
//! for X-Forwarded-For so the real IP path determines the lookup. Send the
//! two referrer probes as images to keep the HTML page count independent.
//! Each worker can lose its first datagram when the agent rebinds stats.sock.

use super::{Env, TURN, artefact, fresh};
use rokan_collect::manage::{CertList as Certificates, ManageError, ManageRequest::*};
use rokan_collect::sites::*;
use std::process::Command;
use std::time::{Duration, Instant};

pub(super) fn site(name: &str, kind: SiteType) -> SiteSettings {
    SiteSettings {
        name: name.into(),
        kind,
        domains: vec![name.into()],
        http: Some(80),
        https: None,
        proxies: vec![],
        root: None,
        index: vec![],
        redirect: None,
        rules: vec![],
        users: vec![],
        limit: None,
        origin: None,
        ban: None,
        custom: String::new(),
        stats: false,
    }
}

impl Env {
    pub(super) async fn save_site(&self, site: &SiteSettings, revision: Option<u64>) -> u64 {
        let result: SiteApplied = self
            .request(SiteSave {
                link: None,
                site: site.clone(),
                revision,
            })
            .await
            .unwrap();
        assert!(matches!(result.outcome, ApplyOutcome::Applied));
        result.revision.unwrap()
    }

    async fn change(&self, name: &str, revision: u64, change: SiteChange) -> u64 {
        let result: SiteApplied = self
            .request(SiteState {
                link: None,
                name: name.into(),
                revision,
                change,
            })
            .await
            .unwrap();
        assert!(matches!(result.outcome, ApplyOutcome::Applied));
        result.revision.unwrap()
    }

    pub(super) fn response(&self, url: &str, auth: &str, code: u16, expected: &str) -> String {
        let (scheme, rest) = url.split_once("://").unwrap();
        let host = rest.split('/').next().unwrap();
        let port = if scheme == "https" { 443 } else { 80 };
        let config = if auth.is_empty() { "" } else { "--config -" };
        let command = format!("curl -ksi --max-time 2 --noproxy '*' --resolve {host}:{port}:127.0.0.1 {config} '{url}' || true");
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let reply = self.docker("root", &command, auth.as_bytes());
            let status = reply.split_whitespace().nth(1).and_then(|s| s.parse::<u16>().ok());
            if status == Some(code) && reply.contains(expected) {
                return reply;
            }
            assert!(Instant::now() < deadline, "{url}: expected {code} with {expected}, got {status:?}");
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    async fn upload(&self, id: Option<String>) -> (String, String) {
        let dir = tempfile::tempdir().unwrap();
        let openssl = |args: &[&str]| {
            let result = Command::new("openssl").args(args).current_dir(dir.path()).output().unwrap();
            assert!(result.status.success());
            result.stdout
        };
        openssl(&[
            "req",
            "-x509",
            "-newkey",
            "ec",
            "-pkeyopt",
            "ec_paramgen_curve:prime256v1",
            "-nodes",
            "-days",
            "2",
            "-subj",
            "/CN=a.test",
            "-addext",
            "subjectAltName=DNS:a.test",
            "-keyout",
            "key.pem",
            "-out",
            "cert.pem",
        ]);
        let fingerprint = String::from_utf8(openssl(&["x509", "-in", "cert.pem", "-noout", "-fingerprint", "-sha256"])).unwrap();
        let read = |path: &str| std::fs::read_to_string(dir.path().join(path)).unwrap();
        let stored: CertStored = self
            .request(CertUpload {
                id,
                chain: read("cert.pem"),
                key: read("key.pem").into(),
                confirm: false,
            })
            .await
            .unwrap();
        assert!(matches!(stored.outcome, ApplyOutcome::Applied));
        (stored.id, fingerprint)
    }

    fn check_sni(&self, expected: &str) {
        self.root(&format!(
            r#"for i in $(seq 50); do
            seen=$(openssl s_client -connect 127.0.0.1:443 -servername a.test </dev/null 2>/dev/null | openssl x509 -noout -fingerprint -sha256 2>/dev/null)
            [ "${{seen#*=}}" = '{}' ] && exit 0
            sleep .1
        done; exit 1"#,
            expected.trim().split_once('=').unwrap().1
        ));
    }

    async fn edit_default(&self, path: String) {
        let original: SiteFile = self.request(SiteFileRead { path: path.clone() }).await.unwrap();
        let content = original.content.replacen("server {", "server {\n    add_header X-Rokan checked;", 1);
        let write = |digest, change| SiteFileWrite {
            path: path.clone(),
            digest,
            change,
        };
        let saved: SiteApplied = self.request(write(original.digest, FileChange::Save { content })).await.unwrap();
        assert!(matches!(saved.outcome, ApplyOutcome::Applied));
        self.response("http://default.test/", "", 200, "X-Rokan: checked");
        let current: SiteFile = self.request(SiteFileRead { path: path.clone() }).await.unwrap();
        let restored: SiteApplied = self
            .request(write(
                current.digest,
                FileChange::Restore {
                    backup: current.backups[0].id.clone(),
                },
            ))
            .await
            .unwrap();
        assert!(matches!(restored.outcome, ApplyOutcome::Applied));
        self.root(
            "for i in $(seq 50); do curl -sI --resolve default.test:80:127.0.0.1 http://default.test/ | grep -qi '^X-Rokan:' || exit 0; sleep .1; done; exit 1",
        );
        assert!(!self.response("http://default.test/", "", 200, "Welcome to nginx").contains("X-Rokan:"));
    }

    async fn recover_site(&self) {
        let digest = || self.root("sha256sum /etc/nginx/conf.d/rokan-a.test.conf");
        let before = digest();
        self.root(
            r#"set -eu
            cd /etc/nginx/rokan
            umask 077
            file=/etc/nginx/conf.d/rokan-a.test.conf
            mkdir pending
            cp "$file" pending/0
            echo invalid > "$file"
            printf '{"data":[["%s",[384,0,0,"%s"],"%s"]],"truncated":false}' "$file" \
                "$(sha256sum pending/0 | cut -d' ' -f1)" "$(sha256sum "$file" | cut -d' ' -f1)" > pending.json
            systemctl kill --kill-who=main --signal=KILL rokan-agent
            for i in $(seq 100); do
                if [ ! -e pending.json ] && /opt/rokan-agent/bin/rokan-agent status >/dev/null 2>&1; then exit 0; fi
                sleep .1
            done
            exit 1"#,
        );
        assert_eq!(digest(), before);
        let list: SiteOverview = self.request(SiteList).await.unwrap();
        assert!(matches!(list.pending, Pending::Restored { .. }));
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh --run e2e_sites_real"]
async fn e2e_sites_real() {
    let _turn = TURN.lock().await;
    let (env, _terminal) = fresh("nopass").await;
    env.install(artefact(env.target())).await;
    let list: SiteOverview = env.request(SiteList).await.unwrap();
    assert_eq!(list.status, NginxStatus::Running);
    assert_eq!(list.directory.as_deref(), Some("/etc/nginx/conf.d"));
    let default = list
        .sites
        .iter()
        .find(|s| s.kind.is_none() && s.file == "/etc/nginx/sites-available/default")
        .unwrap();

    let mut a = site("a.test", SiteType::Static);
    a.root = Some("/var/www/a.test".into());
    a.index.push("index.html".into());
    let rev = env.save_site(&a, None).await;
    env.response("http://a.test/", "", 200, "Site ready.");
    assert_eq!(env.root("stat -c %U /var/www/a.test").trim(), env.user);

    env.root(
        "echo 'server {
        listen 127.0.0.1:18080;
        server_name backend;
        location = /api/x { if ($http_authorization) { return 200 header-present; } return 200 backend-ok; }
        location / { return 404; }
    }' > /etc/nginx/conf.d/backend.conf",
    );
    let mut b = site("b.test", SiteType::Proxy);
    b.proxies.push(SiteProxy {
        path: "/api/".into(),
        target: "http://127.0.0.1:18080".into(),
        websocket: false,
    });
    let b_rev = env.save_site(&b, None).await;
    env.response("http://b.test/api/x", "", 200, "backend-ok");

    let mut c = site("c.test", SiteType::Redirect);
    c.redirect = Some(SiteRedirect {
        target: "https://a.test".into(),
        permanent: true,
        keep_path: true,
    });
    let c_rev = env.save_site(&c, None).await;
    let redirect = || env.response("http://c.test/x?q=1", "", 301, "Location: https://a.test/x?q=1\r\n");
    redirect();

    let password = env.root("openssl rand -hex 18").trim().to_owned();
    let auth = format!("user = \"reader:{password}\"\n");
    a.users.push(SiteUser {
        name: "reader".into(),
        password: Some(password.into()),
    });
    env.response("http://b.test/api/x", &auth, 200, "header-present");
    let mut protected = site("rate-a.test", SiteType::Proxy);
    protected.proxies = b.proxies.clone();
    protected.users = a.users.clone();
    protected.rules.push(SiteRule {
        path: "/old".into(),
        target: "https://a.test/new".into(),
        permanent: false,
    });
    protected.limit = Some(SiteLimit { rate: 1, burst: 0 });
    env.save_site(&protected, None).await;
    env.response("http://rate-a.test/api/x", "", 401, "WWW-Authenticate: Basic");
    env.response("http://rate-a.test/api/x", &auth, 200, "backend-ok");
    env.response("http://rate-a.test/old", "", 401, "WWW-Authenticate: Basic");
    env.response("http://rate-a.test/old", &auth, 302, "Location: https://a.test/new");
    env.response("http://rate-a.test/old", &auth, 503, "503");
    let mut jump = site("rate.a.test", SiteType::Redirect);
    jump.redirect = c.redirect.clone();
    jump.users = a.users.clone();
    jump.limit = protected.limit;
    env.save_site(&jump, None).await;
    env.response("http://rate.a.test/x", "", 401, "WWW-Authenticate: Basic");
    env.response("http://rate.a.test/x", &auth, 301, "Location: https://a.test/x");
    env.response("http://rate.a.test/x", &auth, 503, "503");
    let rev = env.save_site(&a, Some(rev)).await;
    env.root(r"grep -q '^reader:\$6\$' /etc/nginx/rokan/htpasswd/a.test");
    env.response("http://a.test/", "", 401, "WWW-Authenticate: Basic");
    env.response("http://a.test/", "user = reader:incorrect\n", 401, "WWW-Authenticate: Basic");
    env.response("http://a.test/", &auth, 200, "Site ready.");
    env.root("mkdir -p /var/www/rokan-acme/.well-known/acme-challenge && echo token-ok > /var/www/rokan-acme/.well-known/acme-challenge/x");
    env.response("http://rate.a.test/.well-known/acme-challenge/x", "", 200, "token-ok");
    let challenge = || env.response("http://a.test/.well-known/acme-challenge/x", "", 200, "token-ok");
    challenge();

    let detail: SiteDetail = env.request(SiteGet { name: a.name.clone() }).await.unwrap();
    let version = detail.history[0].id.clone();
    let (id, first) = env.upload(None).await;
    let cert = CertRef::Rokan { id: id.clone() };
    a.users[0].password = None;
    a.https = Some(SiteTls {
        port: 443,
        cert: cert.clone(),
        redirect: true,
        hsts: false,
        http2: false,
    });
    let rev = env.save_site(&a, Some(rev)).await;
    env.check_sni(&first);
    env.response("http://a.test/x", "", 301, "Location: https://a.test/x\r\n");
    env.response("https://a.test/", &auth, 200, "Site ready.");
    challenge();
    let (replaced, second) = env.upload(Some(id.clone())).await;
    assert_eq!(replaced, id);
    assert_ne!(first, second);
    env.check_sni(&second);

    let digest = || env.root("sha256sum /etc/nginx/conf.d/rokan-b.test.conf");
    let before = digest();
    b.custom = "rokan_invalid_directive on;".into();
    let result = env
        .request::<SiteApplied>(SiteSave {
            link: None,
            site: b,
            revision: Some(b_rev),
        })
        .await;
    assert!(matches!(result, Err(ManageError::Rejected { output }) if output.contains("rokan_invalid_directive")));
    assert_eq!(before, digest());
    env.check_sni(&second);
    env.response("https://a.test/", &auth, 200, "Site ready.");
    env.response("http://b.test/api/x", "", 200, "backend-ok");

    env.root("nc -lk 127.0.0.1 8081 </dev/null >/dev/null 2>&1 & for i in $(seq 50); do ss -lntp | grep 8081 | grep -q nc && exit 0; sleep .1; done; exit 1");
    let mut busy = site("busy.test", SiteType::Redirect);
    busy.redirect.clone_from(&c.redirect);
    busy.http = Some(8081);
    let result = env
        .request::<SiteApplied>(SiteSave {
            link: None,
            site: busy,
            revision: None,
        })
        .await;
    assert!(matches!(
        result,
        Err(ManageError::Site {
            fault: SiteFault::PortBusy { port: 8081, .. }
        })
    ));

    env.edit_default(default.file.clone()).await;
    let c_rev = env.change("c.test", c_rev, SiteChange::Disable).await;
    env.response("http://c.test/", "", 200, "Welcome to nginx");
    env.change("c.test", c_rev, SiteChange::Enable).await;
    redirect();
    let rev = env.change("a.test", rev, SiteChange::Restore { version }).await;
    env.response("http://a.test/", "", 401, "WWW-Authenticate: Basic");
    env.response("http://a.test/", &auth, 200, "Site ready.");

    env.recover_site().await;
    env.uninstall().await;
    env.root(
        r#"set -e
        test -d /etc/nginx/rokan
        for name in a b c; do test -f "/etc/nginx/conf.d/rokan-$name.test.conf"; done
        nginx -t >/dev/null 2>&1"#,
    );
    env.response("http://a.test/", &auth, 200, "Site ready.");
    env.install(artefact(env.target())).await;
    let list: SiteOverview = env.request(SiteList).await.unwrap();
    for name in ["a.test", "b.test", "c.test"] {
        assert!(
            list.sites
                .iter()
                .any(|s| s.name.as_deref() == Some(name) && s.condition == SiteCondition::Enabled)
        );
    }
    let certs: Certificates = env.request(CertList).await.unwrap();
    assert!(certs.certs.iter().any(|c| c.binding.as_ref() == Some(&cert)));
    a.https = None;
    a.users.clear();
    assert_eq!(env.save_site(&a, Some(rev)).await, rev + 1);
    env.response("http://a.test/", "", 200, "Site ready.");
}

fn stats_country_database() -> Vec<u8> {
    fn text(bytes: &mut Vec<u8>, value: &str) {
        bytes.push(0x40 + value.len() as u8);
        bytes.extend_from_slice(value.as_bytes());
    }
    let mut db = Vec::new();
    let prefix = u32::from_be_bytes([0, 203, 0, 113]);
    for bit in (0..24).rev() {
        let next = if bit == 0 { 24 + 16 } else { 24 - bit };
        let mut node = [24u32; 2];
        node[((prefix >> bit) & 1) as usize] = next;
        for child in node {
            db.extend_from_slice(&child.to_be_bytes()[1..]);
        }
    }
    db.extend([0; 16]);
    db.push(0xe1);
    text(&mut db, "country");
    db.push(0xe1);
    text(&mut db, "iso_code");
    text(&mut db, "US");
    db.extend(b"\xab\xcd\xefMaxMind.com");
    db.push(0xe5);
    text(&mut db, "database_type");
    text(&mut db, "Country");
    for (key, n) in [("ip_version", 4), ("record_size", 24), ("node_count", 24), ("binary_format_major_version", 2)] {
        text(&mut db, key);
        db.extend([0xa1, n]);
    }
    db
}

async fn today(env: &Env, name: &str) -> rokan_collect::stats::SiteStats {
    use rokan_collect::stats::{SiteStatsQuery, StatsRange};
    env.request(SiteStats {
        query: SiteStatsQuery {
            site: Some(name.into()),
            range: StatsRange::Today,
        },
    })
    .await
    .unwrap()
}

async fn wait_geo(env: &Env) {
    use rokan_collect::stats::GeoState;
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let state = today(env, "a.test").await.geo;
        if matches!(state, GeoState::Ready { .. }) {
            return;
        }
        assert!(state == GeoState::Pending && Instant::now() < deadline, "country database: {state:?}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh --run e2e_site_stats_real"]
async fn e2e_site_stats_real() {
    use rokan_collect::stats::{CountryRow, StatsError, StatsKey};
    let _turn = TURN.lock().await;
    let (env, _terminal) = fresh("root").await;
    env.docker(
        "root",
        "set -e; umask 022; mkdir -p /opt/rokan-agent/bin; cat >/opt/rokan-agent/bin/rokan-agent; chmod 755 /opt/rokan-agent/bin/rokan-agent",
        &artefact(env.target()),
    );
    env.docker(
        "root",
        "umask 022; gzip -c > /var/www/html/dbip-country-lite-$(date +%Y-%m).mmdb.gz",
        &stats_country_database(),
    );
    env.root(
        r#"set -eu
        umask 022
        openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -days 1 -subj /CN=localhost \
            -addext subjectAltName=IP:127.0.0.1 -addext basicConstraints=CA:FALSE -keyout /run/geo.key -out /run/geo.crt
        cat >/etc/nginx/conf.d/fixture.conf <<'CONF'
server {
    listen 127.0.0.1:18443 ssl;
    ssl_certificate /run/geo.crt;
    ssl_certificate_key /run/geo.key;
    root /var/www/html;
}
server {
    listen 127.0.0.1:18080;
    location = /missing { return 404; }
    location = /style.css { default_type text/css; return 200 'body {}'; }
    location = /ref.png { default_type image/png; return 200 png; }
    location / { default_type text/html; return 200 '<html>ok</html>'; }
}
CONF
        systemctl reload nginx
        systemd-run --unit=rokan-agent --setenv=ROKAN_STATS_FLUSH_SECS=1 \
            --setenv=ROKAN_GEO_URL=https://127.0.0.1:18443 --setenv=ROKAN_ACME_ROOTS=/run/geo.crt \
            /opt/rokan-agent/bin/rokan-agent run"#,
    );
    let ready = || {
        env.root("for i in $(seq 100); do /opt/rokan-agent/bin/rokan-agent status >/dev/null 2>&1 && exit 0; systemctl is-active --quiet rokan-agent || break; sleep .1; done; journalctl --no-pager -n 12 -u rokan-agent >&2; /opt/rokan-agent/bin/rokan-agent status")
    };
    ready();
    let mut a = site("a.test", SiteType::Proxy);
    a.stats = true;
    a.proxies.push(SiteProxy {
        path: "/".into(),
        target: "http://127.0.0.1:18080".into(),
        websocket: false,
    });
    a.origin = Some(SiteOrigin::Custom {
        ranges: vec!["127.0.0.1".into()],
    });
    let mut b = site("b.test", SiteType::Proxy);
    b.proxies.clone_from(&a.proxies);
    let rev = env.save_site(&a, None).await;
    let off = env.save_site(&b, None).await;
    env.root("test -s /etc/nginx/conf.d/00-rokan-stats.conf && nginx -t");
    wait_geo(&env).await;
    env.response("http://b.test/", "", 200, "<html>ok</html>");
    let hit = |path: &str, ua: &str, referer: &str, status: u16| {
        let args = format!("header = \"X-Forwarded-For: 203.0.113.42\"\nuser-agent = \"{ua}\"\nreferer = \"{referer}\"\n");
        env.response(&format!("http://a.test/{path}"), &args, status, "");
    };
    for i in 0..10 {
        hit("page", ["Firefox/1", "Chrome/2", "Safari/3"][i % 3], "", 200);
    }
    for _ in 0..5 {
        hit("style.css", "Firefox/1", "", 200);
    }
    for _ in 0..2 {
        hit("missing", "Chrome/2", "", 404);
    }
    hit("page", "Googlebot", "", 200);
    hit("ref.png", "Firefox/1", "https://a.test/home", 200);
    hit("ref.png", "Firefox/1", "https://news.test/link", 200);
    hit(&"x".repeat(4100), "Firefox/1", "", 200);
    env.root(
        r#"set -e
        dir=/opt/rokan-agent/data/stats/a.test
        for i in $(seq 100); do
            if grep -q '"requests":20' "$dir/$(date +%F).json" 2>/dev/null && test -s "$dir/errors.jsonl"; then exit 0; fi
            sleep .1
        done
        exit 1"#,
    );
    let stats = today(&env, "a.test").await;
    let t = &stats.totals;
    assert_eq!((t.requests, t.pv, t.uv, t.ips, t.spiders, t.s4xx), (20, 10, 3, 1, 1, 2));
    assert!(stats.dropped >= 1);
    assert_eq!(
        stats.countries,
        [CountryRow {
            code: Some("US".into()),
            visitors: 3,
            pv: 10
        }]
    );
    assert_eq!(stats.referrers.len(), 2);
    assert_eq!(stats.referrers[0].key, StatsKey::Direct);
    assert_eq!(stats.referrers[1].key, StatsKey::Value { text: "news.test".into() });
    let errors: Vec<StatsError> = env
        .request(SiteStatsErrors {
            site: Some(a.name.clone()),
            limit: 200,
        })
        .await
        .unwrap();
    assert_eq!(errors.len(), 2);
    assert!(errors.iter().all(|e| e.status == 404 && e.path == "/missing" && e.ip == "203.0.113.42"));
    assert_eq!(today(&env, "b.test").await.totals.requests, 0);
    env.root("systemctl restart rokan-agent");
    ready();
    wait_geo(&env).await;
    let configured = env.root(r#"nginx -T | awk '$1 == "worker_processes" { sub(/;.*/, "", $2); print $2 }'"#);
    let workers: u64 = match configured.trim() {
        "auto" => env.root("nproc").trim().parse().unwrap(),
        count => count.parse().unwrap(),
    };
    let pages = workers + 5;
    for _ in 0..pages {
        hit("page", "Firefox/1", "", 200);
    }
    let deadline = Instant::now() + Duration::from_secs(3);
    let after = loop {
        let report = today(&env, "a.test").await;
        if report.totals.pv >= t.pv + pages || Instant::now() >= deadline {
            break report.totals;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    assert_eq!(env.root("wc -l </var/log/nginx/rokan-a.test.access.log").trim(), (21 + pages).to_string());
    b.stats = true;
    let on = env.save_site(&b, Some(off)).await;
    let deleted: SiteApplied = env
        .request(SiteState {
            name: a.name,
            revision: rev,
            change: SiteChange::Delete { root: false },
            link: None,
        })
        .await
        .unwrap();
    assert_eq!(deleted.outcome, ApplyOutcome::Applied);
    env.root("test ! -e /opt/rokan-agent/data/stats/a.test && test -s /etc/nginx/conf.d/00-rokan-stats.conf && nginx -t");
    b.stats = false;
    env.save_site(&b, Some(on)).await;
    env.root("test ! -e /etc/nginx/conf.d/00-rokan-stats.conf && nginx -t");
    assert_eq!(after.uv, t.uv);
    let increase = after.pv.checked_sub(t.pv).unwrap();
    assert!(
        (5..=pages).contains(&increase),
        "PV {} -> {} with {workers} workers: {}",
        t.pv,
        after.pv,
        env.root("grep -E 'stats.sock|syslog|Connection refused' /var/log/nginx/*error.log | tail -5")
    );
}
