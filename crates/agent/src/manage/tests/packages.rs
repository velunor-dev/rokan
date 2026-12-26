//! Install and SELinux commands only see a temporary PATH. Fake package managers
//! create a binary marker so retries have to resume at the failed service action.
use super::*;
use rokan_collect::sites::{InstallChunk, Installer};

fn host() -> Fixture {
    let f = Fixture::new();
    fake(
        &f.dir,
        "systemctl",
        r#"
case "$*" in
"is-enabled nginx") [ -e "$PATH/enabled" ] && echo enabled || exit 1 ;;
"is-active nginx") [ -e "$PATH/active" ] && echo active || exit 3 ;;
"enable nginx") echo "$*" >> "$PATH/args"; : > "$PATH/enabled" ;;
"start nginx") echo "$*" >> "$PATH/args"; [ ! -e "$PATH/fail" ] || exit 7; : > "$PATH/active" ;;
*) exit 99 ;;
esac"#,
    );
    f
}

pub(super) fn package(f: &Fixture, name: &str) {
    fake(
        &f.dir,
        name,
        r#"
test "$1" != -t || exit 0
echo "${0##*/} $* $LC_ALL $DEBIAN_FRONTEND" >> "$PATH/args"
/usr/bin/env > "$PATH/env"
echo begun
echo progress >&2
case "$*" in "install -y "*nginx)
    while [ -e "$PATH/wait" ]; do /bin/sleep 0.03; done
    /bin/cp "$0" "$PATH/nginx" ;;
esac"#,
    );
}
pub(super) fn start(f: &Fixture) -> Result<(), ManageError> {
    match ManageReply::decode(&f.ask("manage.package", r#"{"action":"install","package":"nginx"}"#)).unwrap() {
        ManageReply::Data { data, .. } => Ok(data),
        ManageReply::Error(e) => Err(e),
    }
}
fn view(f: &Fixture) -> BufReader<UnixStream> {
    f.stream("manage.package_view", "")
}
fn next(reader: &mut BufReader<UnixStream>) -> InstallChunk {
    let ManageReply::Data { data, .. } = ManageReply::decode(&frame(reader)).unwrap() else {
        panic!()
    };
    data
}
pub(super) fn result(f: &Fixture) -> (String, InstallChunk) {
    let mut reader = view(f);
    assert!(matches!(next(&mut reader), InstallChunk::Started { .. }));
    let mut output = String::new();
    loop {
        match next(&mut reader) {
            InstallChunk::Output { text } => output += &text,
            InstallChunk::Slow => {}
            done @ InstallChunk::Done { .. } => {
                assert!(frame(&mut reader).is_empty());
                return (output, done);
            }
            _ => panic!(),
        }
    }
}
#[test]
fn apt_and_dnf_use_fixed_commands_and_private_environments() {
    for (name, expected) in [
        (
            "apt-get",
            "apt-get update --error-on=any C noninteractive\napt-get install -y -o Dpkg::Options::=--force-confdef -o Dpkg::Options::=--force-confold nginx C noninteractive\n",
        ),
        ("dnf", "dnf install -y nginx C \n"),
    ] {
        let f = host();
        package(&f, name);
        start(&f).unwrap();
        let (output, done) = result(&f);
        assert!(matches!(
            done,
            InstallChunk::Done {
                installed: true,
                enabled: true,
                started: true,
                ..
            }
        ));
        assert!(output.contains("begun\nprogress\n"));
        assert_eq!(f.args(), format!("{expected}enable nginx\nstart nginx\n"));
        let env = fs::read_to_string(f.dir.path().join("env")).unwrap();
        for line in env.lines() {
            let key = line.split_once('=').unwrap().0;
            assert!(matches!(key, "PATH" | "LC_ALL" | "PWD" | "SHLVL" | "_") || (name == "apt-get" && key == "DEBIAN_FRONTEND"));
        }
    }
}
#[test]
fn a_process_left_behind_with_the_output_does_not_hold_the_install() {
    let f = host();
    package(&f, "apt-get");
    let script = fs::read_to_string(f.dir.path().join("apt-get")).unwrap();
    fs::write(
        f.dir.path().join("apt-get"),
        format!("{script}\n[ \"$1\" != install ] || {{ /bin/sleep 20 & echo $! > \"$PATH/left\"; echo last words; }}"),
    )
    .unwrap();
    start(&f).unwrap();
    let (output, done) = result(&f);
    let left = fs::read_to_string(f.dir.path().join("left")).unwrap().trim().parse().unwrap();
    assert_eq!(unsafe { libc::kill(left, libc::SIGKILL) }, 0, "it outlived the package manager");
    assert!(output.contains("last words\n"), "{output}");
    assert!(
        matches!(
            done,
            InstallChunk::Done {
                installed: true,
                started: true,
                ..
            }
        ),
        "{done:?}"
    );
}
#[test]
fn no_installer_and_idle_view() {
    let f = host();
    assert_eq!(start(&f), Err(ManageError::UNAVAILABLE));
    let mut reader = view(&f);
    assert_eq!(next(&mut reader), InstallChunk::Idle);
    assert!(frame(&mut reader).is_empty());
}
#[test]
fn installed_skips_packages_and_retries_only_start() {
    let f = host();
    package(&f, "apt-get");
    fake(&f.dir, "nginx", "exit 99");
    let fail = f.dir.path().join("fail");
    fs::write(&fail, "").unwrap();
    start(&f).unwrap();
    assert_eq!(
        result(&f).1,
        InstallChunk::Done {
            installed: true,
            enabled: true,
            started: false,
            code: Some(7),
            failure: Some(InstallFailure::Other),
            notes: vec![],
            version: None
        }
    );
    fs::remove_file(fail).unwrap();
    start(&f).unwrap();
    assert!(matches!(result(&f).1, InstallChunk::Done { started: true, .. }));
    assert_eq!(f.args(), "enable nginx\nstart nginx\nstart nginx\n");
}
#[test]
fn allow_is_limited_to_a_blocked_proxy() {
    let f = host();
    let main = f.root().join("nginx.conf");
    fs::create_dir_all(f.root()).unwrap();
    fs::write(&main, "http {server {location / {proxy_pass http://backend;}}}").unwrap();
    let root = &f.server.manager.selinux;
    fs::create_dir_all(root.join("booleans")).unwrap();
    fs::write(root.join("booleans/httpd_can_network_connect"), "0 0").unwrap();
    fake(&f.dir, "setsebool", r#"echo "$*" >> "$PATH/args""#);
    assert_eq!(error(&f.ask("manage.selinux_allow", "")), ManageError::Invalid);
    assert!(!f.dir.path().join("args").exists());
    fs::write(root.join("enforce"), "1").unwrap();
    assert!(matches!(
        ManageReply::<()>::decode(&f.ask("manage.selinux_allow", "")).unwrap(),
        ManageReply::Data { .. }
    ));
    assert_eq!(f.args(), "-P httpd_can_network_connect on\n");
    fake(&f.dir, "setsebool", "exit 1");
    assert_eq!(error(&f.ask("manage.selinux_allow", "")), ManageError::SiteCommand { output: String::new() });
}
#[test]
fn job_survives_viewer_disconnect() {
    let mut f = host();
    package(&f, "dnf");
    let wait = f.dir.path().join("wait");
    fs::write(&wait, "").unwrap();
    Arc::get_mut(&mut f.server_mut().manager.install).unwrap().slow = Some(Duration::from_millis(100));
    start(&f).unwrap();
    let mut reader = view(&f);
    assert_eq!(
        next(&mut reader),
        InstallChunk::Started {
            package: Package::Nginx,
            installer: Installer::Dnf,
            action: PackageAction::Install
        }
    );
    while next(&mut reader) != InstallChunk::Slow {}
    drop(reader);
    let reserved = !crate::flock(&fs::File::open(&f.server.manager.directory).unwrap()).unwrap();
    assert!(f.server.manager.install.running());
    assert_eq!(start(&f), Err(ManageError::Busy));
    assert_eq!(error(&f.ask("manage.site_restore", "")), ManageError::Busy);
    let mut header = String::new();
    f.stream("agent.upgrade", "{}").read_line(&mut header).unwrap();
    assert_eq!(header, "error busy\n");
    let replies = ["system", "user"].map(|scope| {
        ["stop", "restart"].map(|action| {
            f.ask(
                "manage.service_action",
                &format!(r#"{{"scope":"{scope}","unit":"rokan-agent.service","action":"{action}"}}"#),
            )
        })
    });
    fs::remove_file(wait).unwrap();
    for reply in replies.into_iter().flatten() {
        assert_eq!(error(&reply), ManageError::Busy);
    }
    let (text, done) = result(&f);
    assert!(text.contains("begun") && matches!(done, InstallChunk::Done { started: true, .. }));
    assert_eq!(result(&f), (text, done));
    assert!(reserved);
    assert!(crate::flock(&fs::File::open(&f.server.manager.directory).unwrap()).unwrap());
}

#[test]
fn fail2ban_install_uses_the_shared_job() {
    for (program, expected) in [
        (
            "apt-get",
            "install -y -o Dpkg::Options::=--force-confdef -o Dpkg::Options::=--force-confold fail2ban python3-systemd nftables",
        ),
        ("dnf", "install -y fail2ban nftables"),
        ("pacman", "-S --needed --noconfirm fail2ban python-systemd nftables"),
    ] {
        let f = Fixture::new();
        fake(&f.dir, "client", super::security::CLIENT);
        fake(
            &f.dir,
            program,
            r#"test "$1" != -Qu || exit 1
test -s "$PATH/etc/fail2ban/jail.d/rokan.local" || exit 4
/bin/mv "$PATH/client" "$PATH/fail2ban-client"
echo "$*" >> "$PATH/args""#,
        );
        fake(&f.dir, "systemctl", r#"echo "$*" >> "$PATH/args""#);
        let reply = f.ask(
            "manage.package",
            r#"{"action":"install","package":{"fail2ban":{"epel":false}},"link":{"port":22,"user":"abc","method":"password","client":"192.0.2.4"}}"#,
        );
        assert!(matches!(ManageReply::<()>::decode(&reply), Ok(ManageReply::Data { .. })));
        assert!(matches!(result(&f).1, InstallChunk::Done { started: true, .. }));
        let text = fs::read_to_string(f.dir.path().join("etc/fail2ban/jail.d/rokan.local")).unwrap();
        assert!(text.contains("backend = systemd") && text.contains("192.0.2.4") && text.contains("[recidive]\nenabled = true"));
        assert_eq!(f.args(), format!("{expected}\nenable fail2ban\nstart fail2ban\n"));
    }
}

#[test]
fn wireguard_brings_all_its_tools_and_starts_nothing() {
    for (program, expected) in [
        (
            "apt-get",
            "update --error-on=any\ninstall -y -o Dpkg::Options::=--force-confdef -o Dpkg::Options::=--force-confold wireguard-tools --no-install-recommends nftables iproute2\n",
        ),
        ("dnf", "install -y wireguard-tools nftables iproute\n"),
        ("pacman", "-Qu\n-S --needed --noconfirm wireguard-tools nftables iproute2\n"),
    ] {
        let f = Fixture::new();
        record(&f, "systemctl", "");
        for tool in ["wg", "wg-quick", "ip"] {
            fake(&f.dir, tool, "");
        }
        record(
            &f,
            program,
            r#"case "$1" in -Qu) exit 1 ;; update) exit ;; esac
/bin/cp "$PATH/wg" "$PATH/nft""#,
        );
        for _ in 0..2 {
            request(&f, Package::WireGuard, PackageAction::Install).unwrap();
            let done = result(&f).1;
            assert!(
                matches!(
                    done,
                    InstallChunk::Done {
                        installed: true,
                        enabled: false,
                        started: false,
                        failure: None,
                        ..
                    }
                ),
                "{done:?}"
            );
            assert_eq!(f.args(), expected, "one tool was missing, then none");
        }
    }
}

#[test]
fn existing_fail2ban_install_preserves_configuration() {
    let f = Fixture::new();
    fake(&f.dir, "apt-get", "exit 9");
    fake(&f.dir, "fail2ban-client", "exit 9");
    fake(&f.dir, "systemctl", r#"echo "$*" >> "$PATH/args""#);
    let path = f.dir.path().join("etc/fail2ban/jail.d/rokan.local");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, "[sshd]\nmaxretry=2\n").unwrap();
    let reply = f.ask("manage.package", r#"{"action":"install","package":{"fail2ban":{"epel":false}}}"#);
    assert!(matches!(ManageReply::<()>::decode(&reply), Ok(ManageReply::Data { .. })));
    assert!(matches!(result(&f).1, InstallChunk::Done { started: true, .. }));
    assert_eq!(fs::read_to_string(path).unwrap(), "[sshd]\nmaxretry=2\n");
}

use super::super::packages::{classify, parse_apt_policy, parse_dnf_list, parse_pacman_qu};
use rokan_collect::sites::{InstallFailure, PackageVersion};

fn request(f: &Fixture, package: Package, action: PackageAction) -> Result<(), ManageError> {
    let req = ManageRequest::Package { package, action, link: None }.encode().unwrap();
    match ManageReply::decode(&f.ask(req.name(), std::str::from_utf8(&req.body()).unwrap())).unwrap() {
        ManageReply::Data { data, .. } => Ok(data),
        ManageReply::Error(e) => Err(e),
    }
}

fn record(f: &Fixture, name: &str, body: &str) {
    fake(&f.dir, name, &format!("echo \"$*\" >> \"$PATH/args\"\n{body}"))
}

#[test]
fn pacman_install_args() {
    for (action, flag) in [(PackageAction::Install, "-Qu\n-S"), (PackageAction::InstallWithUpgrade, "-Syu")] {
        let f = host();
        record(
            &f,
            "pacman",
            r#"test "$1" != -Qu || exit 1
test "$LC_ALL" = C"#,
        );
        request(&f, Package::Nginx, action).unwrap();
        assert!(matches!(result(&f).1, InstallChunk::Done { started: true, .. }));
        assert_eq!(f.args(), format!("{flag} --needed --noconfirm nginx\nenable nginx\nstart nginx\n"));
    }
}

#[test]
fn upgrade_only_on_pacman() {
    for name in ["apt-get", "dnf"] {
        let f = host();
        package(&f, name);
        assert_eq!(request(&f, Package::Nginx, PackageAction::InstallWithUpgrade), Err(ManageError::Invalid));
        assert_eq!(next(&mut view(&f)), InstallChunk::Idle);
    }
}

#[test]
fn classify_failures() {
    use InstallFailure::*;
    use Installer::*;
    for (installer, output, expected) in [
        (Pacman, "error: failed retrieving file", Other),
        (Pacman, "target not found", StaleMirror),
        (Pacman, "unable to lock database", Locked),
        (Pacman, "signature from unknown is invalid", Signature),
        (Pacman, "invalid or corrupted package (PGP signature)", Signature),
        (Apt, "Could not get lock", Locked),
        (Apt, "NO_PUBKEY", Signature),
        (Apt, "EXPKEYSIG", Signature),
        (Apt, "Unable to locate package", StaleMirror),
        (Dnf, "GPG check FAILED", Signature),
        (Dnf, "other", Other),
    ] {
        assert_eq!(classify(installer, output), expected);
    }
}

#[test]
fn pacman_lock_is_reported_not_removed() {
    let f = host();
    record(&f, "pacman", "exit 0");
    let path = f.dir.path().join("var/lib/pacman/db.lck");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, "locked").unwrap();
    start(&f).unwrap();
    assert!(matches!(
        result(&f).1,
        InstallChunk::Done {
            failure: Some(InstallFailure::Locked),
            ..
        }
    ));
    assert_eq!(fs::read_to_string(path).unwrap(), "locked");
    assert!(!f.dir.path().join("args").exists());
}

#[test]
fn update_args() {
    for (name, expected) in [
        (
            "apt-get",
            "update --error-on=any\ninstall -y -o Dpkg::Options::=--force-confdef -o Dpkg::Options::=--force-confold --only-upgrade nginx",
        ),
        ("dnf", "upgrade -y nginx"),
        ("pacman", "-Syu --noconfirm"),
    ] {
        let f = host();
        for program in [name, "nginx", "systemctl"] {
            record(&f, program, "exit 0");
        }
        request(&f, Package::Nginx, PackageAction::Update).unwrap();
        assert!(matches!(result(&f).1, InstallChunk::Done { failure: None, .. }));
        assert_eq!(f.args(), format!("is-active nginx\n{expected}\n"));
    }
}

#[test]
fn nginx_update_restarts_only_after_test() {
    let f = host();
    record(&f, "dnf", r#"case "$*" in *nginx) echo >> "$PATH/nginx";; esac"#);
    record(&f, "systemctl", "exit 0");
    record(&f, "nginx", "echo 'nginx -t failed' >&2; exit 1");
    request(&f, Package::Nginx, PackageAction::Update).unwrap();
    let (out, done) = result(&f);
    assert!(out.contains("nginx -t failed"));
    assert!(matches!(
        done,
        InstallChunk::Done {
            failure: Some(InstallFailure::Other),
            ..
        }
    ));
    assert_eq!(f.args(), "is-active nginx\nupgrade -y nginx\n-t\n");
    fake(&f.dir, "fail2ban-client", "exit 0");
    request(&f, Package::Fail2ban { epel: false }, PackageAction::Update).unwrap();
    assert!(matches!(result(&f).1, InstallChunk::Done { started: true, .. }));
    assert!(f.args().ends_with("upgrade -y fail2ban\nrestart fail2ban\n"));
}

fn versions(installed: &str, available: Option<&str>) -> PackageVersion {
    PackageVersion {
        installed: Some(installed.into()),
        available: available.map(String::from),
    }
}
#[test]
fn apt_policy() {
    assert_eq!(parse_apt_policy("  Installed: 1\n  Candidate: 1").unwrap(), versions("1", None));
}
#[test]
fn dnf_list() {
    assert_eq!(
        parse_dnf_list("Installed Packages\nnginx.x86_64  1  @base", Some("nginx.x86_64  2  base"), "nginx").unwrap(),
        versions("1", Some("2"))
    );
}
#[test]
fn pacman_qu() {
    assert_eq!(parse_pacman_qu("nginx 1 -> 2", "nginx").unwrap(), versions("1", Some("2")));
}

#[test]
fn check_versions() {
    for name in ["apt-get", "dnf", "pacman"] {
        let f = host();
        let db = f.server.manager.directory.join("pacman-check");
        let sync = f.dir.path().join("var/lib/pacman/sync");
        fs::create_dir_all(sync.parent().unwrap().join("local")).unwrap();
        fs::write(&sync, "original").unwrap();
        record(&f, "apt-cache", "echo 'Installed: 1\nCandidate: 2'");
        record(
            &f,
            name,
            r#"
case "$*" in
 "-q list --installed nginx") echo "nginx.x86_64 1 @base";;
 "-q --refresh list --upgrades nginx") echo "nginx.x86_64 2 base";;
 "-Sy "*) test -L "$3/local" && test -d "$3/local";;
 "-Qu "*) echo "nginx 1 -> 2";;
esac"#,
        );
        request(&f, Package::Nginx, PackageAction::Check).unwrap();
        let InstallChunk::Done { version, failure, .. } = result(&f).1 else {
            panic!()
        };
        assert_eq!(failure, None);
        assert_eq!(version, Some(versions("1", Some("2"))));
        let expected = match name {
            "apt-get" => "update --error-on=any\npolicy nginx\n".into(),
            "dnf" => "-q list --installed nginx\n-q --refresh list --upgrades nginx\n".into(),
            _ => format!("-Sy --dbpath {0} --logfile /dev/null\n-Qu --dbpath {0} nginx\n", db.display()),
        };
        assert_eq!(f.args(), expected);
        assert!(!db.exists());
        assert_eq!(fs::read_to_string(sync).unwrap(), "original");
    }
}

#[test]
fn firewall_package_not_enabled() {
    for (name, valid, invalid, expected) in [
        ("pacman", Package::Ufw, Package::Firewalld, "-Qu\n-S --needed --noconfirm ufw"),
        (
            "apt-get",
            Package::Ufw,
            Package::Firewalld,
            "install -y -o Dpkg::Options::=--force-confdef -o Dpkg::Options::=--force-confold ufw",
        ),
        ("dnf", Package::Firewalld, Package::Ufw, "install -y firewalld"),
    ] {
        let f = host();
        record(&f, name, r#"test "$1" != -Qu"#);
        record(&f, "systemctl", "exit 1");
        assert_eq!(request(&f, invalid, PackageAction::Install), Err(ManageError::Invalid));
        request(&f, valid, PackageAction::Install).unwrap();
        assert!(matches!(
            result(&f).1,
            InstallChunk::Done {
                installed: true,
                enabled: false,
                started: false,
                failure: None,
                ..
            }
        ));
        assert_eq!(f.args(), format!("{expected}\n"));
    }
}

#[test]
fn nginx_changes_across_transactions() {
    for (package, action, changed, running, valid) in [
        (Package::Nginx, PackageAction::Update, true, true, true),
        (Package::Ufw, PackageAction::Update, true, true, true),
        (Package::Ufw, PackageAction::InstallWithUpgrade, true, true, false),
        (Package::Ufw, PackageAction::Update, true, false, true),
        (Package::Nginx, PackageAction::Update, false, true, true),
    ] {
        let f = host();
        record(&f, "systemctl", if running { "echo active" } else { "exit 3" });
        record(&f, "nginx", if valid { "exit 0" } else { "exit 1" });
        record(&f, "pacman", if changed { r#"echo >> "$PATH/nginx""# } else { "exit 0" });
        request(&f, package, action).unwrap();
        let InstallChunk::Done { failure, .. } = result(&f).1 else { panic!() };
        assert_eq!(failure.is_none(), valid);
        assert_eq!(f.args().contains("-t\n"), changed);
        assert_eq!(f.args().contains("restart nginx"), changed && valid && running);
    }
}

#[test]
fn pacman_pending_updates_block_install() {
    let f = host();
    record(&f, "pacman", r#"if [ "$*" = "-Qu" ]; then echo "linux 1 -> 2"; fi"#);
    request(&f, Package::Ufw, PackageAction::Install).unwrap();
    let done = result(&f).1;
    assert!(matches!(
        done,
        InstallChunk::Done {
            failure: Some(InstallFailure::UpgradeRequired),
            ..
        }
    ));
    assert_eq!(f.args(), "-Qu\n");
}

#[test]
fn pacman_ignored_updates_do_not_block_install() {
    let f = host();
    record(&f, "pacman", r#"if [ "$*" = "-Qu" ]; then echo "linux 1 -> 2 [ignored]"; fi"#);
    request(&f, Package::Nginx, PackageAction::Install).unwrap();
    assert!(matches!(result(&f).1, InstallChunk::Done { failure: None, .. }));
    assert_eq!(f.args(), "-Qu\n-S --needed --noconfirm nginx\nenable nginx\nstart nginx\n");
}

#[test]
fn apt_partial_refresh_stops_check_install_and_update() {
    for action in [PackageAction::Check, PackageAction::Install, PackageAction::Update] {
        for old in [false, true] {
            let f = host();
            let fallback = if old {
                r#"case "$*" in *--error-on=any*) echo "E: Command line option --error-on=any is not understood" >&2; exit 100;; esac"#
            } else {
                ""
            };
            record(
                &f,
                "apt-get",
                &format!("{fallback}\necho 'Hit:1 http://deb.debian.org bookworm'\necho 'W: Failed to fetch https://nginx.org/packages/debian' >&2"),
            );
            record(&f, "apt-cache", "echo 'Installed: 1\nCandidate: 1'");
            request(&f, Package::Nginx, action).unwrap();
            assert!(matches!(
                result(&f).1,
                InstallChunk::Done {
                    failure: Some(InstallFailure::Other),
                    version: None,
                    ..
                }
            ));
            assert_eq!(f.args(), if old { "update --error-on=any\nupdate\n" } else { "update --error-on=any\n" });
        }
    }
}

#[test]
fn final_package_diagnostics() {
    use InstallFailure::*;
    use Installer::*;
    for (tool, text, expected) in [
        (
            Pacman,
            "Packages (2) archlinux-keyring-1 nginx-1\nwarning: old database\nerror: not enough free disk space",
            Other,
        ),
        (
            Pacman,
            ":: Retrieving packages...\nwarning: slow\nerror: failed retrieving file 'nginx' : Could not resolve host",
            Other,
        ),
        (Pacman, "error: failed retrieving file 'nginx' : Connection timed out", Other),
        (
            Pacman,
            "error: failed retrieving file 'nginx' : 404\nerror: failed to commit transaction (failed to retrieve some files)",
            StaleMirror,
        ),
        (Pacman, "error: failed retrieving file 'nginx'\nHTTP status: 404 Not Found", StaleMirror),
        (Pacman, "error: required key missing from keyring", Signature),
        (
            Apt,
            "Hit:1 debian\nW: warning\nErr:2 invalid signatures: BADSIG 123\nE: The repository is not signed.",
            Signature,
        ),
        (Dnf, "Downloading Packages:\nwarning: rpm\nPublic key for nginx.rpm is not installed", Signature),
    ] {
        assert_eq!(classify(tool, text), expected, "{text}");
    }
}

#[test]
fn version_queries_reject_malformed_stdout() {
    for (tool, body) in [
        ("apt-cache", "echo 'Installed: 1'"),
        ("apt-cache", "echo 'Candidate: 2'"),
        ("pacman", "echo 'warning: config file missing'"),
        ("pacman", "echo 'ufw 1 -> 2'"),
        ("pacman", "echo 'nginx 1 -> 2 extra'"),
        ("dnf", "echo 'nginx 1 @base'"),
        ("dnf", "echo 'Installed Packages'"),
        (
            "dnf",
            r#"case "$*" in *installed*) echo 'nginx.x86_64 1 @base';; *) echo 'nginx.i686 2 base';; esac"#,
        ),
    ] {
        let f = host();
        if tool == "apt-cache" {
            fake(&f.dir, "apt-get", "exit 0");
        }
        fake(&f.dir, tool, body);
        request(&f, Package::Nginx, PackageAction::Check).unwrap();
        assert!(
            matches!(
                result(&f).1,
                InstallChunk::Done {
                    failure: Some(_),
                    version: None,
                    ..
                }
            ),
            "{body}"
        );
    }
}

#[test]
fn version_queries_separate_diagnostics() {
    for (tool, body, expected) in [
        (
            "pacman",
            r#"echo 'warning: config file ignored' >&2; echo 'nginx 1 -> 2'"#,
            versions("1", Some("2")),
        ),
        (
            "pacman",
            r#"if [ "$1" = -Qu ]; then echo 'warning: config file ignored' >&2; exit 1; fi"#,
            PackageVersion {
                installed: None,
                available: None,
            },
        ),
        ("apt-cache", "echo 'Installed: 1\nCandidate: (none)'", versions("1", None)),
        (
            "dnf",
            r#"case "$*" in *installed*) echo 'nginx.x86_64 1 @base';; *) echo 'Error: No matching packages to list' >&2; exit 1;; esac"#,
            versions("1", None),
        ),
    ] {
        let f = host();
        if tool == "apt-cache" {
            fake(&f.dir, "apt-get", "exit 0");
        }
        fake(&f.dir, tool, body);
        request(&f, Package::Nginx, PackageAction::Check).unwrap();
        let InstallChunk::Done { failure, version, .. } = result(&f).1 else {
            panic!()
        };
        assert_eq!(failure, None);
        assert_eq!(version, Some(expected));
    }
}

#[test]
fn changed_nginx_checked_after_failed_transaction() {
    let f = host();
    record(&f, "systemctl", "echo active");
    record(&f, "nginx", "exit 0");
    record(&f, "pacman", r#"echo >> "$PATH/nginx"; exit 7"#);
    request(&f, Package::Ufw, PackageAction::Update).unwrap();
    let (_, done) = result(&f);
    assert!(matches!(
        done,
        InstallChunk::Done {
            code: Some(7),
            failure: Some(InstallFailure::Other),
            ..
        }
    ));
    assert!(f.args().ends_with("-t\nrestart nginx\n"));
}

#[test]
fn fresh_nginx_checked_before_start() {
    let f = host();
    fake(&f.dir, "new", "exit 4");
    record(&f, "dnf", r#"/bin/mv "$PATH/new" "$PATH/nginx""#);
    start(&f).unwrap();
    assert!(matches!(
        result(&f).1,
        InstallChunk::Done {
            failure: Some(InstallFailure::Other),
            ..
        }
    ));
    assert!(!f.args().contains("start nginx"));
}
#[test]
fn version_is_not_parsed_from_the_display_tail() {
    let f = host();
    fake(&f.dir, "pacman", r#"echo 'nginx 1 -> 2'; printf '%070000d' 0 >&2"#);
    request(&f, Package::Nginx, PackageAction::Check).unwrap();
    let InstallChunk::Done { version, .. } = result(&f).1 else { panic!() };
    assert_eq!(version, Some(versions("1", Some("2"))));
}

#[test]
fn warnings_do_not_override_final_errors() {
    for (tool, text) in [
        (
            Installer::Pacman,
            "error: failed retrieving file 'nginx': 404\nerror: failed retrieving file 'nginx': Connection timed out",
        ),
        (Installer::Apt, "W: NO_PUBKEY AAA\nE: No space left on device"),
        (Installer::Dnf, "warning: GPG check FAILED\nError: Transaction failed: Disk full"),
        (
            Installer::Pacman,
            "error: failed retrieving file 'nginx-404.pkg.tar.zst': Could not resolve host",
        ),
    ] {
        assert_eq!(classify(tool, text), InstallFailure::Other);
    }
}

#[test]
fn apt_legacy_refresh_only_retries_an_unsupported_option() {
    for unsupported in [true, false] {
        let f = host();
        let message = if unsupported {
            "E: Command line option --error-on=any is not understood in combination with the other options"
        } else {
            "E: The following signatures were invalid: BADSIG 123"
        };
        record(
            &f,
            "apt-get",
            &format!(r#"if [ "$2" = "--error-on=any" ]; then echo "{message}" >&2; exit 100; fi"#),
        );
        record(&f, "apt-cache", "echo 'Installed: 1\nCandidate: 2'");
        request(&f, Package::Nginx, PackageAction::Check).unwrap();
        let InstallChunk::Done { version, failure, .. } = result(&f).1 else {
            panic!()
        };
        if unsupported {
            assert_eq!(version, Some(versions("1", Some("2"))));
            assert_eq!(f.args(), "update --error-on=any\nupdate\npolicy nginx\n");
        } else {
            assert_eq!(failure, Some(InstallFailure::Signature));
            assert_eq!(f.args(), "update --error-on=any\n");
        }
    }
}

#[test]
fn nginx_install_grants_worker_group_access_to_existing_stats_socket() {
    use std::os::unix::fs::MetadataExt;
    let mut f = host();
    let path = f.start_stats();
    let before = path.metadata().unwrap();
    let dir = f.server.manager.etc.join("nginx");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("nginx.conf"), format!("user {};", std::env::var("USER").unwrap())).unwrap();
    package(&f, "apt-get");
    start(&f).unwrap();
    let (_, done) = result(&f);
    f.stop_stats();
    assert!(matches!(
        done,
        InstallChunk::Done {
            started: true,
            failure: None,
            ..
        }
    ));
    let after = path.metadata().unwrap();
    assert_eq!(before.mode() & 0o777, 0o600);
    assert_eq!(before.ino(), after.ino());
    assert_eq!((after.mode() & 0o777, after.gid()), (0o660, unsafe { libc::getegid() }));
}
