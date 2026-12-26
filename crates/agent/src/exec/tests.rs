use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::thread::sleep;

use tempfile::TempDir;

use super::*;

pub(crate) fn fake(dir: &TempDir, name: &str, script: &str) {
    let file = dir.path().join(name);
    fs::write(&file, format!("#!/bin/sh\n{script}\n")).unwrap();
    fs::set_permissions(file, fs::Permissions::from_mode(0o700)).unwrap();
}

fn limits(dir: &TempDir) -> Limits<'static> {
    Limits {
        path: dir.path().into(),
        ..Limits::default()
    }
}

#[test]
fn only_whitelisted_programs_run() {
    let dir = tempfile::tempdir().unwrap();
    let argument = OsStr::new("demo; echo injected");
    for (program, name) in [
        (Program::Systemctl, "systemctl"),
        (Program::Journalctl, "journalctl"),
        (Program::Crontab, "crontab"),
        (Program::NvidiaSmi, "nvidia-smi"),
        (Program::Ufw, "ufw"),
        (Program::FirewallCmd, "firewall-cmd"),
        (Program::IptablesRestore, "iptables-restore"),
        (Program::Nft, "nft"),
        (Program::Ip, "ip"),
        (Program::Wg, "wg"),
        (Program::WgQuick, "wg-quick"),
        (Program::Ss, "ss"),
        (Program::Certbot, "certbot"),
        (Program::Nginx, "nginx"),
        (Program::AptGet, "apt-get"),
        (Program::Dnf, "dnf"),
        (Program::Setsebool, "setsebool"),
        (Program::Docker, "docker"),
        (Program::Dpkg, "dpkg"),
        (Program::DpkgQuery, "dpkg-query"),
        (Program::Rpm, "rpm"),
    ] {
        fake(&dir, name, r#"printf '%s:%s:%s' "${0##*/}" "$#" "$1""#);
        let result = run(program, &[argument], limits(&dir)).unwrap();
        assert!(result.status.success());
        assert_eq!(result.stdout, format!("{name}:1:demo; echo injected").as_bytes());
    }
}

#[test]
fn environment_is_reduced() {
    let dir = tempfile::tempdir().unwrap();
    fake(
        &dir,
        "systemctl",
        r#"if read -r input; then exit 1; fi
printf '%s\n%s\n%s\n%s' "$PATH" "$LC_ALL" "$XDG_RUNTIME_DIR" "$HOME$USER$LANG$TMPDIR""#,
    );
    let result = run(Program::Systemctl, &[], limits(&dir)).unwrap();
    assert!(result.status.success());
    assert_eq!(result.stdout, format!("{}\nC\n\n", dir.path().display()).as_bytes());
}

pub(crate) fn assert_gone(dir: &TempDir) {
    let ids = fs::read_to_string(dir.path().join("pids")).unwrap();
    let pids = ids.split_whitespace().map(|s| s.parse::<i32>().unwrap()).collect::<Vec<_>>();
    assert_eq!(pids.len(), 2);
    for pid in pids {
        let until = Instant::now() + Duration::from_secs(2);
        while unsafe { libc::kill(pid, 0) } == 0 {
            assert!(Instant::now() < until, "process {pid} survived");
            sleep(Duration::from_millis(10));
        }
        assert_eq!(io::Error::last_os_error().raw_os_error(), Some(libc::ESRCH));
    }
}

fn sleeping() -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    fake(
        &dir,
        "journalctl",
        r#"/bin/sleep 30 &
echo "$$ $!" > "$PATH/pids"
wait"#,
    );
    dir
}

#[test]
fn timeout_kills_process_group() {
    let dir = sleeping();
    let mut limits = limits(&dir);
    limits.timeout = Duration::from_secs(1);
    assert!(matches!(run(Program::Journalctl, &[], limits), Err(ManageError::Timeout)));
    assert_gone(&dir);
}

#[test]
fn disconnect_kills_process_group() {
    let dir = sleeping();
    let (client, server) = UnixStream::pair().unwrap();
    let mut limits = limits(&dir);
    limits.peer = Some(&server);
    limits.timeout = Duration::from_secs(4);
    let started = Instant::now();
    std::thread::scope(|scope| {
        let worker = scope.spawn(|| run(Program::Journalctl, &[], limits));
        while fs::read(dir.path().join("pids")).unwrap_or_default().is_empty() {
            assert!(started.elapsed() < Duration::from_secs(2));
            sleep(Duration::from_millis(10));
        }
        drop(client);
        assert!(matches!(worker.join().unwrap(), Err(ManageError::UNAVAILABLE)));
    });
    assert!(started.elapsed() < Duration::from_secs(3));
    assert_gone(&dir);
}

#[test]
fn output_truncated_and_marked() {
    let dir = tempfile::tempdir().unwrap();
    fake(&dir, "crontab", "printf '1234'; printf 'abcd' >&2");
    let mut exact = limits(&dir);
    exact.bytes = 8;
    let result = run(Program::Crontab, &[], exact).unwrap();
    assert_eq!(result.stdout, b"1234");
    assert_eq!(result.stderr, b"abcd");
    assert!(!result.truncated);
    fake(&dir, "crontab", "printf '%0200000d' 1; printf '%0200000d' 2 >&2");
    let mut small = limits(&dir);
    small.bytes = 64;
    let result = run(Program::Crontab, &[], small).unwrap();
    assert!(result.status.success());
    assert_eq!(result.stdout.len() + result.stderr.len(), 64);
    assert!(result.truncated);
}

#[test]
fn fixed_production_path() {
    let limits = Limits::default();
    if cfg!(target_os = "macos") {
        assert_eq!(limits.path, "/usr/bin:/bin:/usr/sbin:/sbin");
    } else {
        assert_eq!(limits.path, "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin:/snap/bin");
    }
}

#[test]
fn linux_keeps_all_supplementary_groups() {
    let groups: Vec<_> = (1..=20).collect();
    assert_eq!(resolved_groups(groups.clone(), 20, 20, 20, false).unwrap(), groups);
    assert!(resolved_groups(groups, 20, -1, 20, false).is_err());
}

#[test]
fn macos_limits_groups_and_keeps_the_primary_gid_first() {
    let groups = resolved_groups((1..=20).collect(), 20, 0, 20, true).unwrap();
    assert_eq!(groups, [20, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15]);
}

#[test]
fn macos_accepts_a_full_group_buffer_on_overflow() {
    for count in [16, 20] {
        let groups: Vec<_> = (20..36).collect();
        assert_eq!(resolved_groups(groups.clone(), 20, -1, count, true).unwrap(), groups);
    }
    assert!(resolved_groups(vec![20; 16], 20, -1, 0, true).is_err());
}

#[test]
fn failed_drop_never_launches_the_program() {
    let dir = tempfile::tempdir().unwrap();
    fake(&dir, "crontab", r#"echo ran > "$PATH/ran""#);
    let user = Caller {
        uid: unsafe { libc::geteuid() } ^ 1,
        gid: 20,
        name: "test".into(),
        home: dir.path().into(),
    };
    let limits = Limits {
        user: Some(&user),
        drop_privileges: |_, _| Err(io::ErrorKind::PermissionDenied.into()),
        ..limits(&dir)
    };
    assert!(matches!(crontab(None, limits), Err(ManageError::Failed { .. })));
    assert!(!dir.path().join("ran").exists());
}
