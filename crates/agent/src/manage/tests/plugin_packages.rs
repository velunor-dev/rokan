//! The plugin package step against fake package managers. One fake serves every program: it records its arguments,
//! answers «installed?» from `$PATH/installed` with the real programs' wording, installs by appending to it and fails
//! a package that has a `$PATH/fail-<name>` file, printing that file's first line. `dpkg-query` reports a package in
//! `$PATH/removed` as removed with its configuration files kept (`rc`); a removal naming a package listed in
//! `$PATH/depended` is refused as the real programs refuse one that another installed package depends on.
//! What `$PATH/meanwhile` lists is installed by someone else during a successful `apt-get update`.
//! `apt-get install` marks `$PATH/installing` and waits while `$PATH/wait` exists, `apt-get update` marks
//! `$PATH/updating` and waits while `$PATH/wait-update` exists, `dpkg --no-act` marks `$PATH/checking` and waits while
//! `$PATH/wait-check` exists (the plugin task tests use them).
use super::*;
use crate::manage::job::Output;
use crate::manage::plugin::packages::{install, installed, remove};
use crate::manage::plugin::store::Stored;
use rokan_collect::plugins::PluginState;
use rokan_collect::quote;
use rokan_collect::sites::{InstallFailure, Installer};

pub(super) const FAKE: &str = r#"
echo "${0##*/} $*" >> "$PATH/args"
has() {
    [ -e "$PATH/${2:-installed}" ] || return 1
    while read -r p; do [ "$p" = "$1" ] && return 0; done < "$PATH/${2:-installed}"
    return 1
}
refuse() {
    for p in "$@"; do has "$p" depended && echo "$1" && exit 1; done
    exit 0
}
pause() { : > "$PATH/$1"; while [ -e "$PATH/$2" ]; do /bin/sleep 0.03; done; }
case "${0##*/} $1" in
"apt-get update") pause updating wait-update ;;
"dpkg --no-act") pause checking wait-check ;;
"apt-get install") pause installing wait ;;
esac
case "${0##*/} $1" in
"dpkg-query -W") [ ! -e "$PATH/broken" ] || exit 2; has "$3" && printf 'ii ' && exit 0; has "$3" removed && printf 'rc ' && exit 0; echo "dpkg-query: no packages found matching $3" >&2; exit 1 ;;
"rpm -q") has "$2" && exit 0; echo "package $2 is not installed"; exit 1 ;;
"pacman -Q") has "$2" && exit 0; echo "error: package '$2' was not found" >&2; exit 1 ;;
"pacman -Qu") [ -e "$PATH/pending" ] && /bin/cat "$PATH/pending" && exit 0; exit 1 ;;
"apt-get update") [ ! -e "$PATH/offline" ] || { /bin/cat "$PATH/offline" >> "$PATH/installed"; echo "E: Unable to locate package"; exit 100; }
    [ ! -e "$PATH/meanwhile" ] || /bin/cat "$PATH/meanwhile" >> "$PATH/installed"
    exit 0 ;;
"dpkg --no-act" | "dpkg --remove") shift; [ "$1" != --remove ] || shift; refuse "dpkg: dependency problems prevent removal of" "$@" ;;
"rpm -e") shift; refuse "error: Failed dependencies:" "$@" ;;
"pacman -R") shift 2; refuse "error: failed to prepare transaction (could not satisfy dependencies)" "$@" ;;
esac
for p in "$@"; do
    case "$p" in -* | install | *::*) continue ;; esac
    if [ -e "$PATH/fail-$p" ]; then read -r line < "$PATH/fail-$p"; echo "$line"; exit 1; fi
    echo "$p" >> "$PATH/installed"
done"#;

fn host(installer: Installer) -> Fixture {
    let f = Fixture::new();
    let programs: &[&str] = match installer {
        Installer::Apt => &["apt-get", "apt-cache", "dpkg", "dpkg-query"],
        Installer::Dnf => &["dnf", "rpm"],
        Installer::Pacman => &["pacman"],
    };
    for name in programs {
        fake(&f.dir, name, FAKE);
    }
    f
}

fn have(f: &Fixture, names: &[&str]) {
    fs::write(f.dir.path().join("installed"), names.iter().map(|n| format!("{n}\n")).collect::<String>()).unwrap();
}

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|n| n.to_string()).collect()
}

fn fresh() -> Stored {
    Stored {
        format: 1,
        id: "demo".into(),
        current: None,
        target: None,
        state: PluginState::Installing,
        step: None,
        failure: None,
        adopted: None,
        added: Vec::new(),
        uninstall: None,
    }
}

fn run_with(
    f: &Fixture,
    installer: Installer,
    list: &[&str],
    stored: &mut Stored,
    mut answer: impl FnMut(usize) -> Result<(), ManageError>,
) -> (Result<bool, InstallFailure>, Vec<(Stored, String)>, String) {
    let mut saves = Vec::new();
    let output = Output::default();
    let result = install(
        &f.server.manager,
        installer,
        &names(list),
        None,
        stored,
        &mut |s| {
            saves.push((s.clone(), args(f)));
            answer(saves.len())
        },
        &output,
    );
    (result, saves, output.since(0))
}

fn run(f: &Fixture, installer: Installer, list: &[&str], stored: &mut Stored) -> (Result<bool, InstallFailure>, Vec<(Stored, String)>) {
    let (result, saves, _) = run_with(f, installer, list, stored, |_| Ok(()));
    (result, saves)
}

fn args(f: &Fixture) -> String {
    fs::read_to_string(f.dir.path().join("args")).unwrap_or_default()
}

fn with(adopted: Option<bool>, added: &[&str]) -> Stored {
    Stored {
        adopted,
        added: names(added),
        ..fresh()
    }
}

#[test]
fn installs_only_missing_packages_per_manager() {
    let q = "-f=${db:Status-Abbrev}";
    for (installer, checks, change, recheck) in [
        (
            Installer::Apt,
            format!("dpkg-query -W {q} redis-server\ndpkg-query -W {q} redis-tools\n"),
            "apt-get update --error-on=any\ndpkg-query -W -f=${db:Status-Abbrev} redis-server\napt-get install -y -o Dpkg::Options::=--force-confdef -o Dpkg::Options::=--force-confold --no-remove -o APT::Cmd::Pattern-Only=true redis-server\n",
            format!("dpkg-query -W {q} redis-server\n"),
        ),
        (
            Installer::Dnf,
            "rpm -q redis-server\nrpm -q redis-tools\n".into(),
            "dnf install -y --setopt=install_weak_deps=False redis-server\n",
            "rpm -q redis-server\n".into(),
        ),
        (
            Installer::Pacman,
            "pacman -Qu\npacman -Q redis-server\npacman -Q redis-tools\n".into(),
            "pacman -S --needed --noconfirm redis-server\n",
            "pacman -Q redis-server\n".into(),
        ),
    ] {
        let f = host(installer);
        have(&f, &["redis-tools"]);
        let mut stored = fresh();
        let (result, saves) = run(&f, installer, &["redis-server", "redis-tools"], &mut stored);
        assert_eq!(result, Ok(true));
        let all = format!("{checks}{change}{recheck}");
        assert_eq!(args(&f), all);
        assert_eq!(stored, with(Some(false), &["redis-server"]));
        assert_eq!(saves, [(with(Some(false), &[]), checks), (stored, all)]);
        let output = Output::default();
        for name in ["redis-server", "redis-tools"] {
            assert_eq!(installed(&f.server.manager, installer, name, &output), Ok(true));
        }
        assert_eq!(installed(&f.server.manager, installer, "nginx", &output), Ok(false));
        assert_eq!(output.since(0), "");
    }
}

#[test]
fn adopted_and_added_survive_a_retry() {
    let f = host(Installer::Apt);
    fs::write(f.dir.path().join("fail-redis-tools"), "E: Unable to locate package redis-tools").unwrap();
    let both = ["redis-server", "redis-tools"];
    let mut stored = fresh();
    let (result, saves) = run(&f, Installer::Apt, &both, &mut stored);
    assert_eq!(result, Err(InstallFailure::StaleMirror));
    assert_eq!(stored, with(Some(false), &["redis-server"]));
    let snapshots: Vec<&Stored> = saves.iter().map(|(s, _)| s).collect();
    assert_eq!(snapshots, [&with(Some(false), &[]), &stored]);
    assert!(!saves[0].1.contains("apt-get install") && saves[1].1.contains("apt-get install"));
    fs::remove_file(f.dir.path().join("fail-redis-tools")).unwrap();
    fs::remove_file(f.dir.path().join("args")).unwrap();
    let (result, saves) = run(&f, Installer::Apt, &both, &mut stored);
    assert_eq!(result, Ok(true));
    assert!(
        args(&f).contains(
            "apt-get install -y -o Dpkg::Options::=--force-confdef -o Dpkg::Options::=--force-confold --no-remove -o APT::Cmd::Pattern-Only=true redis-tools\n"
        ),
        "{}",
        args(&f)
    );
    assert_eq!(stored, with(Some(false), &both));
    let snapshots: Vec<&Stored> = saves.iter().map(|(s, _)| s).collect();
    assert_eq!(snapshots, [&with(Some(false), &["redis-server"]), &stored]);
    fs::remove_file(f.dir.path().join("args")).unwrap();
    assert_eq!(run(&f, Installer::Apt, &both, &mut stored).0, Ok(true));
    assert!(!args(&f).contains("apt-get"), "{}", args(&f));
    assert_eq!(stored, with(Some(false), &both));
}

#[test]
fn a_package_manager_that_installed_nothing_records_nothing() {
    let f = host(Installer::Apt);
    fs::write(f.dir.path().join("offline"), "redis-server\n").unwrap();
    let mut stored = fresh();
    let (result, saves) = run(&f, Installer::Apt, &["redis-server"], &mut stored);
    assert!(result.is_err());
    let installed = fs::read_to_string(f.dir.path().join("installed")).unwrap();
    assert_eq!(installed, "redis-server\n", "someone else did install it");
    assert_eq!(stored, with(Some(false), &[]), "installed by someone else while the index update failed");
    assert_eq!(saves.len(), 1);
    assert!(args(&f).ends_with("apt-get update --error-on=any\n"), "{}", args(&f));
    fs::remove_file(f.dir.path().join("args")).unwrap();
    assert_eq!(remove(&f.server.manager, Installer::Apt, &stored, &Output::default()), Ok(true));
    assert_eq!(args(&f), "");
}

#[test]
fn what_someone_else_installs_during_the_index_update_is_not_the_plugins() {
    for (meanwhile, added) in [("redis-server\n", &["redis-tools"][..]), ("redis-server\nredis-tools\n", &[])] {
        let f = host(Installer::Apt);
        fs::write(f.dir.path().join("meanwhile"), meanwhile).unwrap();
        let mut stored = fresh();
        let (result, _) = run(&f, Installer::Apt, &["redis-server", "redis-tools"], &mut stored);
        assert_eq!((result, &stored), (Ok(true), &with(Some(false), added)));
        let args = args(&f);
        let installs: Vec<&str> = args.lines().filter(|line| line.starts_with("apt-get install")).collect();
        let expected: Vec<String> = added
            .iter()
            .map(|name| {
                format!(
                    "apt-get install -y -o Dpkg::Options::=--force-confdef -o Dpkg::Options::=--force-confold --no-remove -o APT::Cmd::Pattern-Only=true {name}"
                )
            })
            .collect();
        assert_eq!(installs, expected);
    }
}

#[test]
fn a_failed_save_stops_the_step() {
    let f = host(Installer::Apt);
    let mut stored = fresh();
    let failed = |_| Err(ManageError::Failed { message: "disk full".into() });
    let (result, saves, output) = run_with(&f, Installer::Apt, &["redis-server"], &mut stored, failed);
    assert_eq!((result, saves.len()), (Err(InstallFailure::Other), 1));
    assert!(!args(&f).contains("apt-get") && output.contains("Saving the plugin state failed"), "{output}");
    let mut stored = fresh();
    let (result, saves, _) = run_with(&f, Installer::Apt, &["redis-server"], &mut stored, |n| {
        if n == 2 {
            Err(ManageError::Failed { message: "disk full".into() })
        } else {
            Ok(())
        }
    });
    assert_eq!((result, saves.len()), (Err(InstallFailure::Other), 2));
    assert!(args(&f).contains("apt-get install"));
}

#[test]
fn adopted_when_everything_was_there() {
    let f = host(Installer::Dnf);
    have(&f, &["redis"]);
    let mut stored = fresh();
    assert_eq!(run(&f, Installer::Dnf, &["redis"], &mut stored).0, Ok(true));
    assert_eq!(stored, with(Some(true), &[]));
    assert_eq!(args(&f), "rpm -q redis\n");
    let mut none = fresh();
    assert_eq!(run(&f, Installer::Dnf, &[], &mut none).0, Ok(true));
    assert_eq!(none.adopted, Some(false));
}

#[test]
fn installed_has_three_answers() {
    let other = Err(InstallFailure::Other);
    for (installer, program, stdout, stderr, code, expected) in [
        (Installer::Apt, "dpkg-query", "ii ", "", 0, Ok(true)),
        (Installer::Apt, "dpkg-query", "hi ", "", 0, Ok(true)),
        (Installer::Apt, "dpkg-query", "ri ", "", 0, Ok(true)),
        (Installer::Apt, "dpkg-query", "pi ", "", 0, Ok(true)),
        (Installer::Apt, "dpkg-query", "iiR", "", 0, Ok(true)),
        (Installer::Apt, "dpkg-query", "un ii ", "", 0, Ok(true)),
        (Installer::Apt, "dpkg-query", "rc ", "", 0, Ok(false)),
        (Installer::Apt, "dpkg-query", "un ", "", 0, Ok(false)),
        (Installer::Apt, "dpkg-query", "pn ", "", 0, Ok(false)),
        (Installer::Apt, "dpkg-query", "", "dpkg-query: no packages found matching redis\n", 1, Ok(false)),
        (Installer::Apt, "dpkg-query", "iH ", "", 0, other),
        (Installer::Apt, "dpkg-query", "iU ", "", 0, other),
        (Installer::Apt, "dpkg-query", "iF ", "", 0, other),
        (Installer::Apt, "dpkg-query", "iW ", "", 0, other),
        (Installer::Apt, "dpkg-query", "it ", "", 0, other),
        (Installer::Apt, "dpkg-query", "ii uH ", "", 0, other),
        (Installer::Apt, "dpkg-query", "ii", "", 0, other),
        (Installer::Apt, "dpkg-query", "xn?", "", 0, other),
        (Installer::Apt, "dpkg-query", "?i ", "", 0, other),
        (Installer::Apt, "dpkg-query", "ii!", "", 0, other),
        (Installer::Apt, "dpkg-query", "", "", 0, other),
        (
            Installer::Apt,
            "dpkg-query",
            "",
            "dpkg-query: error: parsing file '/var/lib/dpkg/status'\n",
            1,
            other,
        ),
        (Installer::Apt, "dpkg-query", "", "dpkg-query: no packages found matching redis\n", 2, other),
        (Installer::Dnf, "rpm", "redis-7.0.15-1.x86_64\n", "", 0, Ok(true)),
        (Installer::Dnf, "rpm", "package redis is not installed\n", "", 1, Ok(false)),
        (
            Installer::Dnf,
            "rpm",
            "package redis is not installed\n",
            "error: cannot open Packages database in /var/lib/rpm\n",
            1,
            other,
        ),
        (Installer::Dnf, "rpm", "package other is not installed\n", "", 1, other),
        (Installer::Dnf, "rpm", "", "", 1, other),
        (Installer::Pacman, "pacman", "redis 7.2.4-1\n", "", 0, Ok(true)),
        (Installer::Pacman, "pacman", "", "error: package 'redis' was not found\n", 1, Ok(false)),
        (Installer::Pacman, "pacman", "", "error: could not open database\n", 1, other),
        (Installer::Pacman, "pacman", "", "", 1, other),
    ] {
        let f = Fixture::new();
        fake(&f.dir, program, &format!("printf {}; printf {} >&2; exit {code}", quote(stdout), quote(stderr)));
        let output = Output::default();
        let answer = installed(&f.server.manager, installer, "redis", &output);
        assert_eq!(answer, expected, "{program} {stdout:?} {stderr:?} {code}");
        let diagnostic = output.since(0);
        assert_eq!(diagnostic.is_empty(), expected.is_ok(), "{diagnostic}");
        assert!(expected.is_ok() || diagnostic.contains(stdout) && diagnostic.contains(stderr), "{diagnostic}");
    }
    let f = Fixture::new();
    fake(
        &f.dir,
        "dpkg-query",
        r#"printf 'ii '; s=x; for _ in 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22; do s="$s$s"; done; printf '%s' "$s" >&2"#,
    );
    assert_eq!(
        installed(&f.server.manager, Installer::Apt, "redis", &Output::default()),
        Err(InstallFailure::Other)
    );
}

#[test]
fn an_unclear_answer_installs_nothing() {
    let f = host(Installer::Apt);
    fs::write(f.dir.path().join("broken"), "").unwrap();
    let mut stored = with(Some(true), &["redis-tools"]);
    let (result, saves) = run(&f, Installer::Apt, &["redis-server"], &mut stored);
    assert_eq!((result, saves.len()), (Err(InstallFailure::Other), 0));
    assert_eq!(stored, with(Some(true), &["redis-tools"]));
    assert!(!args(&f).contains("apt-get"));
}

#[test]
fn pacman_pending_upgrades_refuse() {
    let f = host(Installer::Pacman);
    fs::write(f.dir.path().join("pending"), "linux 6.1.1-1 -> 6.1.2-1 [ignored]\nzstd 1.5.6-1 -> 1.5.7-1\n").unwrap();
    let mut stored = fresh();
    let (result, saves) = run(&f, Installer::Pacman, &["redis"], &mut stored);
    assert_eq!((result, saves.len(), stored.adopted), (Err(InstallFailure::UpgradeRequired), 0, None));
    assert_eq!(args(&f), "pacman -Qu\n");
}

#[test]
fn pacman_ignored_upgrades_are_not_pending() {
    let f = host(Installer::Pacman);
    fs::write(f.dir.path().join("pending"), "linux 6.1.1-1 -> 6.1.2-1 [ignored]\n").unwrap();
    let mut stored = fresh();
    assert_eq!(run(&f, Installer::Pacman, &["redis"], &mut stored).0, Ok(true));
    assert_eq!(stored, with(Some(false), &["redis"]));
}

#[test]
fn pacman_lock_is_reported() {
    let f = host(Installer::Pacman);
    let lock = f.dir.path().join("var/lib/pacman/db.lck");
    fs::create_dir_all(lock.parent().unwrap()).unwrap();
    fs::write(&lock, "").unwrap();
    let mut stored = fresh();
    let (result, saves) = run(&f, Installer::Pacman, &["redis"], &mut stored);
    assert_eq!((result, saves.len()), (Err(InstallFailure::Locked), 0));
    assert_eq!(args(&f), "");
}

#[test]
fn remove_touches_only_added_and_installed() {
    let q = "-f=${db:Status-Abbrev}";
    for (installer, expected) in [
        (
            Installer::Apt,
            format!(
                "dpkg-query -W {q} redis-server\ndpkg-query -W {q} gone\ndpkg-query -W {q} redis-tools\n\
                 dpkg --no-act --remove redis-server redis-tools\ndpkg --remove redis-server redis-tools\n"
            ),
        ),
        (
            Installer::Dnf,
            "rpm -q redis-server\nrpm -q gone\nrpm -q redis-tools\nrpm -e redis-server redis-tools\n".into(),
        ),
        (
            Installer::Pacman,
            "pacman -Q redis-server\npacman -Q gone\npacman -Q redis-tools\npacman -R --noconfirm redis-server redis-tools\n".into(),
        ),
    ] {
        let f = host(installer);
        have(&f, &["redis-server", "redis-tools", "nginx"]);
        let stored = with(Some(false), &["redis-server", "gone", "redis-tools"]);
        assert_eq!(remove(&f.server.manager, installer, &stored, &Output::default()), Ok(true));
        assert_eq!(args(&f), expected);
    }
    let f = host(Installer::Apt);
    assert_eq!(
        remove(&f.server.manager, Installer::Apt, &with(Some(false), &["gone"]), &Output::default()),
        Ok(true)
    );
    assert!(!args(&f).contains("remove"));
}

#[test]
fn a_package_something_else_depends_on_is_not_removed() {
    for (installer, real, message) in [
        (Installer::Apt, "dpkg --remove", "dpkg: dependency problems prevent removal of"),
        (Installer::Dnf, "rpm -e", "error: Failed dependencies:"),
        (Installer::Pacman, "pacman -R", "could not satisfy dependencies"),
    ] {
        let f = host(installer);
        have(&f, &["redis-server", "redis-tools"]);
        fs::write(f.dir.path().join("depended"), "redis-tools\n").unwrap();
        let output = Output::default();
        let stored = with(Some(false), &["redis-server", "redis-tools"]);
        assert_eq!(remove(&f.server.manager, installer, &stored, &output), Err(InstallFailure::Other), "{real}");
        assert!(output.since(0).contains(message), "{}", output.since(0));
        assert_eq!(args(&f).contains(&format!("{real} ")), installer != Installer::Apt, "{}", args(&f));
    }
}

#[test]
fn failures_are_classified() {
    for (installer, line, expected) in [
        (Installer::Apt, "E: Could not get lock /var/lib/dpkg/lock-frontend", InstallFailure::Locked),
        (Installer::Dnf, "Error: GPG check FAILED", InstallFailure::Signature),
        (Installer::Pacman, "error: target not found: redis", InstallFailure::StaleMirror),
    ] {
        let f = host(installer);
        fs::write(f.dir.path().join("fail-redis"), line).unwrap();
        let mut stored = fresh();
        assert_eq!(run(&f, installer, &["redis"], &mut stored).0, Err(expected), "{line}");
        assert_eq!(stored, with(Some(false), &[]));
    }
}

#[cfg(target_os = "linux")]
#[test]
fn dotted_package_names_are_literal() {
    let f = host(Installer::Apt);
    let _ = run(&f, Installer::Apt, &["libc.bin"], &mut fresh());
    let commands = args(&f);
    let install = commands.lines().find_map(|line| line.strip_prefix("apt-get install ")).unwrap();
    let result = std::process::Command::new("/usr/bin/apt-get")
        .args(["--simulate", "install"])
        .args(install.split_whitespace())
        .env("LC_ALL", "C")
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(100), "{result:?}");
    assert!(
        String::from_utf8_lossy(&result.stderr).contains("Unable to locate package libc.bin"),
        "{result:?}"
    );
}
