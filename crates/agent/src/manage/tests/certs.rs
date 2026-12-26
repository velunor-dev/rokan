//! Certificate and renewal fixtures use isolated service paths. Upload keys are
//! generated per test with OpenSSL and never included in failure diagnostics.

use super::*;
use RenewMode::*;
use RenewOutcome::*;
use std::path::Path;
use std::thread::sleep;

const RSA: &str = include_str!("../../../tests/fixtures/certs/rsa.pem");
const P256: &str = include_str!("../../../tests/fixtures/certs/p256.pem");
const P384: &str = include_str!("../../../tests/fixtures/certs/p384.pem");
const NAME: &str = "rsa.example.test";
const LIVE: &str = "letsencrypt/live/rsa.example.test/cert.pem";
const CONF: &str = "letsencrypt/renewal/rsa.example.test.conf";
const SITE: &str = "http {server {ssl_certificate ../letsencrypt/live/rsa.example.test/cert.pem;}}";

fn put(f: &Fixture, path: &str, data: &str) -> PathBuf {
    let file = f.server.manager.etc.join(path);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, data).unwrap();
    file
}

fn nginx(f: &Fixture, config: &str) {
    put(f, "nginx/nginx.conf", config);
}

fn list(f: &Fixture) -> CertList {
    let data = ManageReply::<CertList>::decode(&f.ask("manage.cert_list", "")).unwrap();
    match data {
        ManageReply::Data { data, .. } => data,
        ManageReply::Error(e) => panic!("{e:?}"),
    }
}

fn live() -> Fixture {
    let f = Fixture::new();
    put(&f, LIVE, RSA);
    f
}

fn info(f: &Fixture) -> Certbot {
    list(f).certs.remove(0).certbot.unwrap()
}

#[test]
fn parses_rsa_and_ecdsa() {
    let f = live();
    for (pem, key, from, to) in [
        (RSA, "RSA 2048", 1704067200, 1798761600),
        (P256, "ECDSA P-256", 1609459200, 1640995200),
        (P384, "ECDSA P-384", 2145916800, 2177452800),
    ] {
        put(&f, LIVE, pem);
        let c = list(&f).certs.remove(0);
        assert_eq!((c.key.as_str(), c.not_before, c.not_after), (key, from, to));
    }
}

#[test]
fn names_issuer_validity_serial_fingerprint() {
    let c = list(&live()).certs.remove(0);
    assert_eq!(c.names, [NAME, "www.example.test"]);
    assert_eq!(c.issuer, NAME);
    assert_eq!((c.not_before, c.not_after), (1704067200, 1798761600));
    assert_eq!(c.serial, "12:34:ab:cd");
    assert_eq!(
        c.fingerprint,
        "c7:e3:cc:43:f3:15:79:fa:08:7e:87:be:5d:73:e9:f7:19:72:f1:2d:2c:b9:0b:85:85:84:3b:a2:4b:d0:d5:38"
    );
}

#[test]
fn chain_file_uses_the_first_certificate() {
    let f = live();
    put(&f, LIVE, include_str!("../../../tests/fixtures/certs/chain.pem"));
    let certs = list(&f).certs;
    assert_eq!(certs.len(), 1);
    assert_eq!(certs[0].names, ["leaf.example.test"]);
    assert_eq!(certs[0].issuer, "ca.example.test");
}

#[test]
fn combined_file_never_exposes_the_key() {
    let f = live();
    let expected = f.ask("manage.cert_list", "");
    let path = f.server.manager.etc.join(LIVE);
    assert!(
        std::process::Command::new("openssl")
            .args(["genpkey", "-algorithm", "EC", "-pkeyopt", "ec_paramgen_curve:prime256v1", "-out"])
            .arg(&path)
            .status()
            .unwrap()
            .success()
    );
    fs::OpenOptions::new().append(true).open(path).unwrap().write_all(RSA.as_bytes()).unwrap();
    let body = f.ask("manage.cert_list", "");
    assert!(!String::from_utf8_lossy(&body).contains("PRIVATE KEY"));
    assert!(body == expected);
    assert_eq!(list(&f).certs.len(), 1);
}

#[test]
fn not_a_certificate_is_listed_as_unreadable() {
    let f = Fixture::new();
    let p = put(&f, LIVE, include_str!("../../../tests/fixtures/certs/invalid.pem"));
    assert_eq!(list(&f).unreadable, [(p.display().to_string(), CertProblem::NotCertificate)]);
}

#[test]
fn larger_than_one_mib_is_refused() {
    let f = live();
    fs::File::options()
        .write(true)
        .open(f.server.manager.etc.join(LIVE))
        .unwrap()
        .set_len(1048577)
        .unwrap();
    assert_eq!(list(&f).unreadable[0].1, CertProblem::TooLarge);
}

fn fifo(path: &Path) {
    let path = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);
}

#[test]
fn fifo_and_device_are_refused_without_blocking() {
    let f = Fixture::new();
    nginx(&f, "http {ssl_certificate a;ssl_certificate b;}");
    let dir = f.server.manager.etc.join("nginx");
    fifo(&dir.join("pipe"));
    symlink("pipe", dir.join("a")).unwrap();
    symlink("/dev/zero", dir.join("b")).unwrap();
    let start = Instant::now();
    let data = list(&f);
    assert!(start.elapsed() < Duration::from_secs(1));
    assert_eq!(data.unreadable.len(), 2);
    assert!(data.unreadable.iter().all(|(_, p)| *p == CertProblem::NotRegular));
}

#[test]
fn nginx_servers_and_certificates() {
    let f = Fixture::new();
    nginx(&f, include_str!("../../../tests/fixtures/certs/sites.conf"));
    put(&f, "nginx/rsa.pem", RSA);
    let l = list(&f);
    assert_eq!(l.nginx, NginxRead::Read);
    assert!(l.unreadable.is_empty());
    let c = &l.certs[0];
    assert_eq!(c.paths.len(), 1);
    assert_eq!(c.sites.len(), 2);
    assert_eq!(c.sites[0].names, ["a.example.test", "b.example.test"]);
    assert_eq!(c.sites[0].listen, ["443 ssl"]);
    assert!(!c.sites[0].global);
    assert_eq!(c.sites[1].names, ["c.example.test"]);
    assert_eq!(c.sites[1].listen, ["[::]:443 ssl"]);
}

#[test]
fn nginx_http_level_certificate_is_global() {
    let f = Fixture::new();
    nginx(&f, "http { ssl_certificate rsa; }");
    put(&f, "nginx/rsa", RSA);
    assert!(list(&f).certs[0].sites[0].global);
}

#[test]
fn nginx_variables_and_data_urls_are_skipped() {
    let f = Fixture::new();
    nginx(&f, "http {ssl_certificate $name.pem;ssl_certificate data:base64;}");
    let l = list(&f);
    assert!(l.certs.is_empty() && l.unreadable.is_empty());
    assert_eq!(l.nginx, NginxRead::Read);
}

#[test]
fn nginx_relative_include() {
    let f = Fixture::new();
    nginx(&f, include_str!("../../../tests/fixtures/certs/include.conf"));
    put(&f, "nginx/conf.d/site.conf", "server {include cert.inc;server_name example.test;}");
    put(&f, "nginx/cert.inc", "ssl_certificate cert;");
    put(&f, "nginx/cert", P256);
    assert_eq!(list(&f).certs[0].sites[0].names, ["example.test"]);
}

#[test]
fn nginx_empty_glob_is_not_an_error() {
    let f = Fixture::new();
    nginx(&f, include_str!("../../../tests/fixtures/certs/include.conf"));
    assert_eq!(list(&f).nginx, NginxRead::Read);
}

fn problem(f: &Fixture, expected: NginxProblem) {
    let NginxRead::Failed { problem, .. } = list(f).nginx else { panic!() };
    assert_eq!(problem, expected);
}

#[test]
fn nginx_include_cycle_stops_at_depth() {
    let f = Fixture::new();
    nginx(&f, "include nginx.conf;");
    let start = Instant::now();
    problem(&f, NginxProblem::TooDeep);
    assert!(start.elapsed() < Duration::from_secs(1));
}

#[test]
fn nginx_limits() {
    let f = Fixture::new();
    nginx(&f, include_str!("../../../tests/fixtures/certs/include.conf"));
    for i in 0..501 {
        put(&f, &format!("nginx/conf.d/{i}.conf"), "");
    }
    problem(&f, NginxProblem::TooManyFiles);
    nginx(&f, &" ".repeat(8 * 1024 * 1024 + 1));
    problem(&f, NginxProblem::TooLarge);
}

#[test]
fn nginx_syntax_error_reports_file_and_line() {
    let f = live();
    nginx(&f, include_str!("../../../tests/fixtures/certs/bad.conf"));
    let l = list(&f);
    assert_eq!(l.certs.len(), 1);
    assert_eq!(
        l.nginx,
        NginxRead::Failed {
            file: f.server.manager.etc.join("nginx/nginx.conf").display().to_string(),
            line: 2,
            problem: NginxProblem::Syntax
        }
    );
    assert!(!String::from_utf8_lossy(&f.ask("manage.cert_list", "")).contains("secret_literal"));
}

#[test]
fn nginx_key_file_is_never_opened() {
    let f = live();
    nginx(&f, "http {ssl_certificate_key pipe;}");
    fifo(&f.server.manager.etc.join("nginx/pipe"));
    let l = list(&f);
    assert!(l.unreadable.is_empty());
    assert_eq!(l.nginx, NginxRead::Read);
}

#[test]
fn nginx_absent() {
    assert_eq!(list(&Fixture::new()).nginx, NginxRead::Absent);
}

#[test]
fn certbot_live_and_renewal() {
    let f = live();
    fake(&f.dir, "certbot", "exit 1");
    put(&f, CONF, include_str!("../../../tests/fixtures/certs/renewal.conf"));
    let c = info(&f);
    assert_eq!(c.name, NAME);
    assert_eq!(c.authenticator, "webroot");
    assert!(c.hooks && c.test_available);
    assert!(list(&f).certbot.is_some());
}

#[test]
fn certbot_version_is_reported() {
    let f = live();
    fake(&f.dir, "certbot", r#"[ "$*" = "--version" ] && echo 'certbot 2.11.0'"#);
    assert_eq!(list(&f).certbot.as_deref(), Some("2.11.0"));
    fake(&f.dir, "certbot", "exit 1");
    assert_eq!(list(&f).certbot.as_deref(), Some(""));
}

#[test]
fn certbot_program_missing_still_lists() {
    let f = live();
    let l = list(&f);
    assert_eq!(l.certbot, None);
    assert_eq!(l.certs.len(), 1);
}

#[test]
fn same_fingerprint_merges_sources() {
    let f = live();
    nginx(&f, "http {ssl_certificate other;}");
    put(&f, "nginx/other", RSA);
    let l = list(&f);
    assert_eq!(l.certs.len(), 1);
    let c = &l.certs[0];
    assert_eq!(c.paths.len(), 2);
    assert!(c.certbot.is_some());
    assert_eq!(c.sites.len(), 1);
}

#[test]
fn auto_renew_enabled_by_timer() {
    let f = live();
    fake(&f.dir, "systemctl", r#"[ "$*" = "is-enabled snap.certbot.renew.timer" ] && echo enabled"#);
    assert_eq!(
        info(&f).auto,
        AutoRenew::Enabled {
            by: "snap.certbot.renew.timer".into()
        }
    );
}

#[test]
fn auto_renew_enabled_by_cron_needs_both_words() {
    let f = live();
    let file = f.server.manager.cron_dir.join("test");
    fs::write(&file, "0 1 * * * root certbot certificates\n# certbot renew\n0 2 * * * root certbot renewal\n").unwrap();
    assert_eq!(info(&f).auto, AutoRenew::NotFound);
    fs::write(&file, "0 1 * * * root /snap/bin/certbot -q renew\n").unwrap();
    assert!(matches!(info(&f).auto, AutoRenew::Enabled { .. }));
    fs::remove_file(file).unwrap();
    fake(&f.dir, "crontab", r#"echo '0 2 * * * certbot renew'"#);
    assert!(matches!(info(&f).auto, AutoRenew::Enabled { .. }));
}

#[test]
fn auto_renew_impossible_for_manual_without_hook() {
    let f = live();
    put(&f, CONF, include_str!("../../../tests/fixtures/certs/manual.conf"));
    fake(&f.dir, "systemctl", "echo enabled");
    assert_eq!(info(&f).auto, AutoRenew::Impossible);
    put(&f, CONF, "[renewalparams]\nauthenticator = manual\nmanual_auth_hook = /example");
    assert!(matches!(info(&f).auto, AutoRenew::Enabled { .. }));
}

#[test]
fn auto_renew_not_found() {
    assert_eq!(info(&live()).auto, AutoRenew::NotFound);
}

#[test]
fn test_unavailable_for_other_ca() {
    let f = live();
    for host in [
        "ca.example.test",
        "acme.api.letsencrypt.org.example.test",
        "acme.api.letsencrypt.org@other.test",
    ] {
        put(&f, CONF, &format!("[renewalparams]\nserver = https://{host}/directory\n"));
        assert!(!info(&f).test_available);
        assert_eq!(start(&f, NAME, Test), Err(ManageError::Invalid));
    }
}

fn start(f: &Fixture, name: &str, mode: RenewMode) -> Result<(), ManageError> {
    let r = ManageRequest::CertRenew { name: name.into(), mode }.encode().unwrap();
    let bytes = f.ask(r.name(), std::str::from_utf8(&r.body()).unwrap());
    match ManageReply::<()>::decode(&bytes).unwrap() {
        ManageReply::Data { .. } => Ok(()),
        ManageReply::Error(e) => Err(e),
    }
}

fn view(f: &Fixture) -> BufReader<UnixStream> {
    f.stream("manage.cert_renew_view", "")
}

fn chunk(s: &mut BufReader<UnixStream>) -> RenewChunk {
    match ManageReply::<RenewChunk>::decode(&frame(s)).unwrap() {
        ManageReply::Data { data, .. } => data,
        ManageReply::Error(e) => panic!("{e:?}"),
    }
}

fn result(f: &Fixture, mode: RenewMode) -> (String, RenewOutcome, Option<i32>, Option<Reload>) {
    let mut s = view(f);
    assert_eq!(chunk(&mut s), RenewChunk::Started { name: NAME.into(), mode });
    let mut output = String::new();
    loop {
        match chunk(&mut s) {
            RenewChunk::Output { text } => output.push_str(&text),
            RenewChunk::Done {
                name,
                mode: m,
                outcome,
                code,
                reload,
            } => {
                assert_eq!((name.as_str(), m), (NAME, mode));
                assert!(frame(&mut s).is_empty());
                return (output, outcome, code, reload);
            }
            other => panic!("{other:?}"),
        }
    }
}

fn run(f: &Fixture, mode: RenewMode, script: &str) -> (String, RenewOutcome, Option<i32>, Option<Reload>) {
    fake(&f.dir, "certbot", script);
    start(f, NAME, mode).unwrap();
    result(f, mode)
}
const WAIT: &str = r#"echo first
i=0
while [ ! -f "$PATH/go" ] && [ "$i" -lt 120 ]; do /bin/sleep 0.02; i=$((i+1)); done
echo second"#;
const CHANGE: &str = r#"/bin/cp "$PATH/new" "$PATH/etc/letsencrypt/live/rsa.example.test/cert.pem""#;
fn waiting() -> Fixture {
    let f = live();
    fake(&f.dir, "certbot", WAIT);
    start(&f, NAME, Normal).unwrap();
    f
}

fn release(f: &Fixture) {
    fs::write(f.dir.path().join("go"), "").unwrap();
}

fn wait_done(f: &Fixture) {
    let until = Instant::now() + Duration::from_secs(4);
    while f.server.renewal.running() {
        assert!(Instant::now() < until);
        sleep(Duration::from_millis(10));
    }
}

fn reload_fixture(status: &str) -> Fixture {
    let f = live();
    nginx(&f, SITE);
    fs::write(f.dir.path().join("new"), P256).unwrap();
    fake(&f.dir, "systemctl", &format!("echo \"$*\" >> \"$PATH/args\"\n{status}"));
    f
}
const ACTIVE: &str = r#"if [ "$1" = is-active ]; then echo active; fi"#;
#[test]
fn renew_arguments_for_each_mode() {
    let f = live();
    for (mode, extra) in [(Normal, ""), (Test, " --dry-run"), (Force, " --force-renewal")] {
        let out = run(&f, mode, r#"echo "$*""#);
        assert_eq!(out.0, format!("renew --cert-name {NAME} --non-interactive --no-random-sleep-on-renew{extra}\n"));
    }
}

#[test]
fn renew_rejects_bad_names() {
    let f = live();
    for bad in ["-a", "a/b", "", "..", ".", "a b", "a\n", "a$"] {
        assert_eq!(start(&f, bad, Normal), Err(ManageError::Invalid));
    }
    assert_eq!(start(&f, "missing", Normal), Err(ManageError::NotFound));
    symlink(f.dir.path(), f.server.manager.etc.join("letsencrypt/live/alias")).unwrap();
    assert_eq!(start(&f, "alias", Normal), Err(ManageError::NotFound));
}

#[test]
fn second_renewal_is_busy() {
    let f = waiting();
    assert_eq!(start(&f, NAME, Force), Err(ManageError::Busy));
    release(&f);
    wait_done(&f);
}

#[test]
fn renewal_survives_disconnect() {
    let f = waiting();
    let mut viewer = view(&f);
    assert!(matches!(chunk(&mut viewer), RenewChunk::Started { .. }));
    assert_eq!(chunk(&mut viewer), RenewChunk::Output { text: "first\n".into() });
    drop(viewer);
    release(&f);
    wait_done(&f);
    let out = result(&f, Normal);
    assert_eq!(out, ("first\nsecond\n".into(), NotDue, Some(0), None));
    assert_eq!(result(&f, Normal), out);
}

#[test]
fn view_replays_then_streams() {
    let f = waiting();
    for _ in 0..2 {
        let mut s = view(&f);
        assert!(matches!(chunk(&mut s), RenewChunk::Started { .. }));
        assert_eq!(chunk(&mut s), RenewChunk::Output { text: "first\n".into() });
    }
    let mut s = view(&f);
    chunk(&mut s);
    chunk(&mut s);
    release(&f);
    assert_eq!(chunk(&mut s), RenewChunk::Output { text: "second\n".into() });
    assert!(matches!(chunk(&mut s), RenewChunk::Done { .. }));
    assert!(frame(&mut s).is_empty());
}

#[test]
fn output_keeps_the_last_64_kib() {
    let f = live();
    fake(&f.dir, "certbot", "printf 'prefix%065535d!' 0");
    start(&f, NAME, Normal).unwrap();
    wait_done(&f);
    assert_eq!(result(&f, Normal).0, format!("{}!", "0".repeat(65535)));
    let mut s = view(&f);
    assert!(matches!(chunk(&mut s), RenewChunk::Started { .. }));
    assert!(matches!(
        ManageReply::<RenewChunk>::decode(&frame(&mut s)).unwrap(),
        ManageReply::Data {
            data: RenewChunk::Output { .. },
            truncated: true
        }
    ));
}

#[test]
fn stderr_is_merged() {
    assert_eq!(run(&live(), Normal, "echo out; echo err >&2; echo end").0, "out\nerr\nend\n");
}

#[test]
fn renewed_when_fingerprint_changes() {
    let f = live();
    fs::write(f.dir.path().join("new"), P256).unwrap();
    assert_eq!(run(&f, Force, CHANGE).1, Renewed);
}

#[test]
fn not_due_when_unchanged_and_zero() {
    assert_eq!(run(&live(), Normal, "echo renewed").1, NotDue);
}

#[test]
fn failed_on_nonzero() {
    assert_eq!(run(&live(), Normal, "echo locked >&2; exit 7"), ("locked\n".into(), Failed, Some(7), None));
}

#[test]
fn test_mode_passed_or_failed_by_code() {
    let f = live();
    assert_eq!(run(&f, Test, "exit 0").1, Passed);
    assert_eq!(run(&f, Test, "exit 1").1, Failed);
}

#[test]
fn renewed_cert_reloads_running_nginx() {
    let f = reload_fixture(ACTIVE);
    assert_eq!(run(&f, Normal, CHANGE), ("".into(), Renewed, Some(0), Some(Reload::Done)));
    assert_eq!(f.args(), "is-active nginx\nreload nginx\n");
}

#[test]
fn reload_skipped_when_nginx_is_not_running() {
    let f = reload_fixture("echo inactive; exit 3");
    assert_eq!(run(&f, Normal, CHANGE).3, Some(Reload::NotRunning));
    assert_eq!(f.args(), "is-active nginx\n");
}

#[test]
fn reload_skipped_when_not_referenced() {
    for conf in ["http {}", "http {"] {
        let f = reload_fixture(ACTIVE);
        nginx(&f, conf);
        assert_eq!(run(&f, Normal, CHANGE).3, None);
        assert!(!f.dir.path().join("args").exists());
    }
}

#[test]
fn reload_failure_is_reported() {
    let f = reload_fixture(&format!("{ACTIVE}\nif [ \"$1\" = reload ]; then echo broken >&2;exit 1;fi"));
    let out = run(&f, Normal, CHANGE);
    assert_eq!(out.1, Renewed);
    assert!(matches!(out.3,Some(Reload::Failed{message}) if message.contains("broken")));
}

#[test]
fn test_and_not_due_never_reload() {
    let f = reload_fixture(ACTIVE);
    assert_eq!(run(&f, Normal, "exit 0").3, None);
    assert_eq!(run(&f, Test, CHANGE).3, None);
    assert!(!f.dir.path().join("args").exists());
}

#[test]
fn reload_runs_after_disconnect() {
    let f = reload_fixture(ACTIVE);
    nginx(&f, "http {}");
    fake(&f.dir, "certbot", &format!("{WAIT}\n{CHANGE}"));
    start(&f, NAME, Normal).unwrap();
    let mut viewer = view(&f);
    assert!(matches!(chunk(&mut viewer), RenewChunk::Started { .. }));
    assert_eq!(chunk(&mut viewer), RenewChunk::Output { text: "first\n".into() });
    drop(viewer);
    nginx(&f, SITE);
    release(&f);
    wait_done(&f);
    assert_eq!(result(&f, Normal).3, Some(Reload::Done));
}

#[test]
fn timeout_terminates_then_kills() {
    let mut f = live();
    let r = &mut f.server_mut().renewal;
    r.timeout = Duration::from_secs(1);
    r.grace = Duration::from_secs(1);
    let now = Instant::now();
    let out = run(&f, Normal, "trap 'echo term' TERM; while :; do /bin/sleep 0.05; done");
    assert_eq!(out.1, TimedOut);
    assert!(out.0.contains("term"));
    assert!(now.elapsed() >= Duration::from_secs(2));
}

#[test]
fn renew_view_reports_idle_after_restart() {
    let f = waiting();
    f.server.renewal.stop();
    assert!(!f.server.renewal.running());
    let new = Fixture::new();
    let mut s = view(&new);
    assert_eq!(chunk(&mut s), RenewChunk::Idle);
    assert!(frame(&mut s).is_empty());
}

#[test]
fn upgrade_is_busy_while_renewing() {
    let f = waiting();
    let mut header = String::new();
    f.stream("agent.upgrade", "{}").read_line(&mut header).unwrap();
    assert_eq!(header, "error busy\n");
    release(&f);
    wait_done(&f);
}

#[test]
fn nonzero_with_changed_fingerprint_does_not_reload() {
    let f = reload_fixture(ACTIVE);
    assert_eq!(run(&f, Normal, &format!("{CHANGE}\nexit 7")), ("".into(), Failed, Some(7), None));
    assert!(!f.dir.path().join("args").exists());
}

#[test]
fn timeout_kills_detached_output_hook_after_leader_exits() {
    let mut f = live();
    let r = &mut f.server_mut().renewal;
    r.timeout = Duration::from_secs(3);
    r.grace = Duration::from_millis(250);
    let out = run(
        &f,
        Normal,
        r#"(trap '' TERM; echo ready; /bin/sleep 4; echo survived) > "$PATH/hook" 2>&1 &
wait"#,
    );
    assert_eq!(out.1, TimedOut);
    sleep(Duration::from_secs(2));
    assert_eq!(fs::read_to_string(f.dir.path().join("hook")).unwrap(), "ready\n");
}

mod uploads {
    use super::super::sites::{change, proxy, save, writable};
    use super::*;
    use rokan_collect::sites::*;
    use std::os::unix::fs::MetadataExt;
    use std::process::Command;

    fn openssl(f: &Fixture, args: &[&str]) {
        let output = Command::new("openssl").args(args).current_dir(f.dir.path()).output().unwrap();
        assert!(output.status.success());
    }
    fn generate(f: &Fixture, alg: &str, domain: &str, traditional: bool) -> (String, Secret) {
        let mut args = vec!["req", "-x509", "-newkey"];
        match alg {
            "rsa" => args.push("rsa:2048"),
            "ed" => args.push("ed25519"),
            curve => args.extend(["ec", "-pkeyopt", curve]),
        }
        let subject = format!("/CN={domain}");
        let san = format!("subjectAltName=DNS:{domain}");
        args.extend([
            "-nodes", "-subj", &subject, "-addext", &san, "-days", "2", "-keyout", "temp.key", "-out", "temp.pem",
        ]);
        openssl(f, &args);
        let key = if traditional {
            openssl(f, &["pkey", "-in", "temp.key", "-traditional", "-out", "other.key"]);
            "other.key"
        } else {
            "temp.key"
        };
        let read = |file| fs::read_to_string(f.dir.path().join(file)).unwrap();
        (read("temp.pem"), Secret::from(read(key)))
    }
    fn upload(f: &Fixture, id: Option<&str>, chain: &str, key: &Secret, confirm: bool) -> Result<CertStored, ManageError> {
        let bytes = f.request(ManageRequest::CertUpload {
            id: id.map(String::from),
            chain: chain.into(),
            key: key.clone(),
            confirm,
        });
        match ManageReply::decode(&bytes).unwrap() {
            ManageReply::Data { data, .. } => Ok(data),
            ManageReply::Error(e) => Err(e),
        }
    }
    fn delete(f: &Fixture, id: &str) -> Result<(), ManageError> {
        let bytes = f.request(ManageRequest::CertDelete { id: id.into() });
        match ManageReply::decode(&bytes).unwrap() {
            ManageReply::Data { data, .. } => Ok(data),
            ManageReply::Error(e) => Err(e),
        }
    }
    fn bind(f: &Fixture, id: &str) {
        let mut site = proxy();
        site.https = Some(SiteTls {
            port: 443,
            cert: CertRef::Rokan { id: id.into() },
            redirect: true,
            hsts: false,
            http2: true,
        });
        let mut file = fs::OpenOptions::new().append(true).open(f.dir.path().join("listeners")).unwrap();
        writeln!(file, "LISTEN 0 128 *:443 *:* users:((\"nginx\",pid=1,fd=2))").unwrap();
        save(f, site, None).unwrap();
        let config = fs::read_to_string(f.root().join("conf.d/rokan-web.conf")).unwrap();
        for name in ["fullchain.pem", "privkey.pem"] {
            assert!(config.contains(&format!("rokan/certs/{id}/{name};")));
        }
    }
    #[test]
    fn keys_are_private_and_self_signed_certificates_bind_by_id() {
        for (alg, traditional) in [("rsa", true), ("ec_paramgen_curve:P-256", false), ("ec_paramgen_curve:P-384", true)] {
            let f = writable();
            let (chain, key) = generate(&f, alg, "example.org", traditional);
            let id = upload(&f, None, &chain, &key, false).unwrap().id;
            let dir = f.root().join("rokan/certs").join(&id);
            assert_eq!(dir.metadata().unwrap().mode() & 0o777, 0o700);
            for file in ["fullchain.pem", "privkey.pem", "meta.json"] {
                assert_eq!(dir.join(file).metadata().unwrap().mode() & 0o777, 0o600);
            }
            assert!(!f.dir.path().join("args").exists());
            let cert = list(&f).certs.remove(0);
            assert_eq!(cert.binding, Some(CertRef::Rokan { id: id.clone() }));
            assert_eq!(
                cert.rokan,
                Some(RokanCert {
                    incomplete: false,
                    id: id.clone(),
                    origin: CertOrigin::Uploaded,
                    issued: None,
                    public: false,
                    used_by: vec![]
                })
            );
            delete(&f, &id).unwrap();
            assert!(!dir.exists());
        }
    }

    #[test]
    fn rejects_bad_chains_and_keys_before_writing() {
        use CertFault::*;
        let f = writable();
        let (a, key) = generate(&f, "ec_paramgen_curve:P-256", "example.org", false);
        let (b, other) = generate(&f, "ec_paramgen_curve:P-384", "other.org", false);
        let (ed, ed_key) = generate(&f, "ed", "ed.org", false);
        let reject = |chain: &str, key: &Secret, fault| assert_eq!(upload(&f, None, chain, key, false), Err(ManageError::Cert { fault }));
        reject("bad", &key, Chain);
        reject(&format!("{a}garbage"), &key, Chain);
        reject(&format!("{b}{a}"), &key, Order);
        reject(P256, &key, Expired);
        reject(P384, &key, NotYetValid);
        reject(&a, &"bad".to_string().into(), Key);
        reject(&a, &other, Mismatch);
        reject(&ed, &ed_key, KeyKind);
        for header in ["-----BEGIN ENCRYPTED PRIVATE KEY-----", "Proc-Type: 4,ENCRYPTED"] {
            reject(&a, &header.to_owned().into(), KeyEncrypted);
        }
        let huge = "a".repeat(65537);
        assert_eq!(upload(&f, None, &huge, &key, false), Err(ManageError::Invalid));
        assert_eq!(upload(&f, None, &a, &huge.into(), false), Err(ManageError::Invalid));
        assert!(!f.root().join("rokan/certs").exists());
    }

    #[test]
    fn replacement_checks_coverage_and_rolls_back_both_files() {
        let f = writable();
        let (chain, key) = generate(&f, "ec_paramgen_curve:P-256", "example.org", false);
        let id = upload(&f, None, &chain, &key, false).unwrap().id;
        bind(&f, &id);
        let mut site = proxy();
        site.domains = vec!["one.example.org".into(), "two.one.example.org".into()];
        site.https = Some(SiteTls {
            port: 443,
            cert: CertRef::Rokan { id: id.clone() },
            redirect: false,
            hsts: false,
            http2: false,
        });
        save(&f, site, Some(1)).unwrap();
        let cert = list(&f).certs.remove(0);
        assert_eq!(cert.rokan.unwrap().used_by, ["web"]);
        let (other, other_key) = generate(&f, "ec_paramgen_curve:P-384", "*.example.org", true);
        let replace = |confirm| upload(&f, Some(&id), &other, &other_key, confirm);
        assert_eq!(
            replace(false),
            Err(ManageError::Cert {
                fault: CertFault::Uncovered {
                    domains: vec!["two.one.example.org".into()]
                }
            })
        );
        fs::write(f.dir.path().join("reject"), "").unwrap();
        assert!(matches!(replace(true), Err(ManageError::Rejected { .. })));
        let dir = f.root().join("rokan/certs").join(&id);
        assert!(fs::read_to_string(dir.join("fullchain.pem")).unwrap() == chain);
        assert!(fs::read_to_string(dir.join("privkey.pem")).unwrap() == key.expose());
        fs::remove_file(f.dir.path().join("reject")).unwrap();
        fs::write(f.dir.path().join("args"), "").unwrap();
        assert_eq!(replace(true).unwrap().id, id);
        assert!(f.args().contains("reload nginx"));
        assert_ne!(list(&f).certs.remove(0).fingerprint, cert.fingerprint);
    }

    #[test]
    fn deletion_needs_a_complete_scan_and_no_references() {
        let f = writable();
        let (chain, key) = generate(&f, "ec_paramgen_curve:P-256", "example.org", false);
        let id = upload(&f, None, &chain, &key, false).unwrap().id;
        bind(&f, &id);
        let blocked = |sites: Vec<String>| assert_eq!(delete(&f, &id), Err(ManageError::InUse { sites }));
        blocked(vec!["web".into()]);
        change(&f, 1, SiteChange::Disable).unwrap();
        blocked(vec!["web".into()]);
        change(&f, 2, SiteChange::Delete { root: false }).unwrap();
        nginx(
            &f,
            &format!("http {{server {{server_name manual;ssl_certificate rokan/certs/{id}/fullchain.pem;}}}}"),
        );
        blocked(vec!["manual".into()]);
        nginx(
            &f,
            &format!("http {{server {{server_name key-only;ssl_certificate_key rokan/certs/{id}/privkey.pem;}}}}"),
        );
        blocked(vec!["key-only".into()]);
        nginx(&f, "http {include missing;}");
        blocked(vec![]);
        nginx(&f, "http {}");
        delete(&f, &id).unwrap();
    }

    #[test]
    fn only_managed_sources_have_a_binding() {
        let f = live();
        put(&f, "nginx/local.pem", P256);
        nginx(&f, "http {server {ssl_certificate local.pem;}}");
        let certs = list(&f).certs;
        assert_eq!(certs[0].binding, None);
        assert_eq!(certs[1].binding, Some(CertRef::Certbot { name: NAME.into() }));
    }

    #[test]
    fn all_key_references_protect_uploads() {
        let f = writable();
        let (chain, key) = generate(&f, "ec_paramgen_curve:P-256", "example.org", false);
        let id = upload(&f, None, &chain, &key, false).unwrap().id;
        for config in [
            "http { server { ssl_certificate_key one; ssl_certificate_key KEY; } }",
            "stream { server { ssl_certificate_key KEY; }}",
            "http { ssl_certificate_key KEY; server {} }",
            "http {server {ssl_certificate_key $dynamic;}}",
        ] {
            nginx(&f, &config.replace("KEY", &format!("rokan/certs/{id}/privkey.pem")));
            assert!(matches!(delete(&f, &id), Err(ManageError::InUse { .. })));
        }
    }

    #[test]
    fn upload_reuses_id_but_preserves_certbot_binding() {
        let f = writable();
        let (chain, key) = generate(&f, "ec_paramgen_curve:P-256", "example.org", false);
        let id = upload(&f, None, &chain, &key, false).unwrap().id;
        put(&f, LIVE, &chain);
        assert_eq!(upload(&f, None, &chain, &key, false).unwrap().id, id);
        let certs = list(&f).certs;
        assert_eq!(certs.len(), 2);
        assert!(certs.iter().any(|c| c.certbot.is_some() && c.rokan.is_none()));
        assert_eq!(fs::read_dir(f.root().join("rokan/certs")).unwrap().count(), 1);
    }

    #[test]
    fn san_controls_binding_and_replacement() {
        let f = writable();
        openssl(
            &f,
            &[
                "req",
                "-x509",
                "-newkey",
                "ec",
                "-pkeyopt",
                "ec_paramgen_curve:P-256",
                "-nodes",
                "-subj",
                "/CN=old.test",
                "-addext",
                "subjectAltName=DNS:new.test",
                "-days",
                "2",
                "-keyout",
                "temp.key",
                "-out",
                "temp.pem",
            ],
        );
        let chain = fs::read_to_string(f.dir.path().join("temp.pem")).unwrap();
        let key = Secret::from(fs::read_to_string(f.dir.path().join("temp.key")).unwrap());
        upload(&f, None, &chain, &key, false).unwrap();
        let row = list(&f).certs.remove(0);
        assert_eq!(row.names, ["old.test", "new.test"]);
        assert_eq!(row.dns_names.unwrap(), ["new.test"]);
    }

    #[test]
    fn manual_usage_and_incomplete_inventory_are_visible() {
        let f = writable();
        let (chain, key) = generate(&f, "ec_paramgen_curve:P-256", "example.org", false);
        let id = upload(&f, None, &chain, &key, false).unwrap().id;
        nginx(
            &f,
            &format!("http {{server {{server_name manual;ssl_certificate_key rokan/certs/{id}/privkey.pem;}}}}"),
        );
        assert_eq!(list(&f).certs.remove(0).rokan.unwrap().used_by, ["manual"]);
        nginx(&f, "http {include missing;}");
        assert!(String::from_utf8(f.ask("manage.cert_list", "")).unwrap().contains("\"incomplete\":true"));
    }

    #[test]
    fn cert_store_rejects_linked_parents() {
        let f = writable();
        let (chain, key) = generate(&f, "ec_paramgen_curve:P-256", "example.org", false);
        let id = upload(&f, None, &chain, &key, false).unwrap().id;
        let dir = f.root().join("rokan/certs");
        let moved = f.dir.path().join("other");
        fs::rename(&dir, &moved).unwrap();
        symlink(&moved, &dir).unwrap();
        assert!(delete(&f, &id).is_err());
        assert!(upload(&f, None, &chain, &key, false).is_err());
        assert!(moved.join(id).join("meta.json").exists());
    }
}
