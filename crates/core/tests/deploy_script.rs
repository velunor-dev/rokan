//! Exercise the embedded deployment and revocation scripts as sent by deploy.rs,
//! with a cleared environment and private temporary HOME. PATH shims force races,
//! including successful duplicate removal on APFS. Repeat concurrent stale-lock
//! reclamation because the competing age checks do not always overlap. The rounds use separate
//! homes, so they run four at a time, and every child in a batch is reaped before any assertion.

use std::fs::{self, File};
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant, SystemTime};

use rokan_collect::{COMMAND, sh_input};

const SCRIPT: &str = concat!(include_str!("../src/ssh/deploy_lock.sh"), include_str!("../src/ssh/deploy_append.sh"));
const REVOKE: &str = concat!(include_str!("../src/ssh/deploy_lock.sh"), include_str!("../src/ssh/deploy_revoke.sh"));
const LINE: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOv4q1o4uMLeKqHsCwvMbMXjCdJfGQ5s9vNf6Q9Hk2bA rokan";
const TAGGED: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOv4q1o4uMLeKqHsCwvMbMXjCdJfGQ5s9vNf6Q9Hk2bA rokan-0123abcd";
const KEY: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOv4q1o4uMLeKqHsCwvMbMXjCdJfGQ5s9vNf6Q9Hk2bA";
const PATH: &str = "/usr/bin:/bin:/usr/sbin:/sbin";
const OTHER: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIB1nU9yCq5R2cJx7Wm0lYpZ8a3Kf4Tg6Hs1Dd2Ee3Ff4 other";

fn spawn_with_path(home: &Path, path: &str) -> Child {
    spawn_script(&Shell::default(), home, path, SCRIPT, LINE)
}

fn spawn_script(shell: &Shell, home: &Path, path: &str, script: &str, line: &str) -> Child {
    let mut child = Command::new(&shell.program)
        .args(&shell.args)
        .args(["-c", COMMAND.strip_prefix("/bin/sh -c '").unwrap().strip_suffix('\'').unwrap()])
        .env_clear()
        .env("HOME", home)
        .env("PATH", path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let script = script.replacen("@ROKAN_KEY@", line, 1);
    child.stdin.take().unwrap().write_all(&sh_input(&[script.as_bytes()])).unwrap();
    child
}

fn run(home: &Path) -> Output {
    spawn_with_path(home, PATH).wait_with_output().unwrap()
}

fn stdout(output: &Output) -> String {
    String::from_utf8(output.stdout.clone()).unwrap()
}

fn assert_failed(output: &Output, home: &Path) {
    assert!(!output.status.success());
    assert_eq!(stdout(output), "ROKAN-DEPLOY error\n");
    assert!(!authorized(home).exists());
}

fn mode(path: &Path) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

fn authorized(home: &Path) -> PathBuf {
    home.join(".ssh/authorized_keys")
}

fn prepare(home: &Path, content: &str, file_mode: u32) {
    let ssh = home.join(".ssh");
    fs::create_dir(&ssh).unwrap();
    fs::set_permissions(&ssh, fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(authorized(home), content).unwrap();
    fs::set_permissions(authorized(home), fs::Permissions::from_mode(file_mode)).unwrap();
}

#[test]
fn deploy_preserves_existing_modes_and_key_restrictions() {
    let content = format!("{OTHER}\nfrom=\"10.0.0.1\" {KEY} laptop\n");
    let appended = format!("{OTHER}\n{LINE}\n");
    for (case, initial, mode_before, status, want) in [
        ("new", None, 0o600, "written", format!("{LINE}\n")),
        ("missing newline", Some(OTHER.to_owned()), 0o600, "written", appended.clone()),
        ("restricted", Some(content.clone()), 0o600, "present", content),
        ("existing mode", Some(format!("{OTHER}\n")), 0o644, "written", appended),
    ] {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path();
        if let Some(text) = &initial {
            prepare(dir, text, mode_before);
        }
        let output = run(dir);
        assert!(output.status.success(), "{case}");
        assert_eq!(stdout(&output), format!("ROKAN-DEPLOY {status}\n"), "{case}");
        if initial.is_none() {
            assert_eq!(mode(&dir.join(".ssh")), 0o700);
            assert!(!dir.join(".ssh/.rokan-lock").exists());
        }
        assert_eq!(mode(&authorized(dir)), mode_before, "{case}");
        assert_eq!(fs::read_to_string(authorized(dir)).unwrap(), want, "{case}");
    }
}

#[test]
fn concurrent_runs_append_once_even_when_reclaiming_stale_locks() {
    for (stale, rounds, writers) in [(false, 1, 2), (true, 12, 3)] {
        for first in (0..rounds).step_by(4) {
            let started: Vec<_> = (first..rounds.min(first + 4))
                .map(|round| {
                    let home = tempfile::tempdir().unwrap();
                    if stale {
                        lock_dir(home.path(), Duration::from_secs(120));
                    }
                    let runs: Vec<Child> = (0..writers).map(|_| spawn_with_path(home.path(), PATH)).collect();
                    (round, home, runs)
                })
                .collect();
            let finished: Vec<(usize, _, Vec<Output>)> = started
                .into_iter()
                .map(|(round, home, runs)| (round, home, runs.into_iter().map(|run| run.wait_with_output().unwrap()).collect()))
                .collect();
            for (round, home, outputs) in finished {
                let mut markers: Vec<String> = outputs.iter().map(stdout).collect();
                markers.sort();
                let mut expected = vec!["ROKAN-DEPLOY present\n"; writers - 1];
                expected.push("ROKAN-DEPLOY written\n");
                assert_eq!(markers, expected, "stale={stale} round {round}");
                assert!(outputs.iter().all(|output| output.status.success()), "stale={stale} round {round}");
                assert_eq!(
                    fs::read_to_string(authorized(home.path())).unwrap(),
                    format!("{LINE}\n"),
                    "stale={stale} round {round}"
                );
                if stale {
                    assert_eq!(ssh_entries(home.path()), ["authorized_keys"], "round {round}");
                }
            }
        }
    }
}

#[test]
fn unwritable_ssh_dir_reports_error() {
    let home = tempfile::tempdir().unwrap();
    let ssh = home.path().join(".ssh");
    fs::create_dir(&ssh).unwrap();
    fs::set_permissions(&ssh, fs::Permissions::from_mode(0o500)).unwrap();
    let output = run(home.path());
    fs::set_permissions(&ssh, fs::Permissions::from_mode(0o700)).unwrap();
    assert_failed(&output, home.path());
}

fn lock_dir(home: &Path, age: Duration) -> PathBuf {
    let lock = home.join(".ssh/.rokan-lock");
    fs::create_dir_all(&lock).unwrap();
    fs::write(lock.join("1"), "").unwrap();
    File::open(&lock).unwrap().set_modified(SystemTime::now() - age).unwrap();
    lock
}

fn ssh_entries(home: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(home.join(".ssh"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

#[test]
fn only_stale_locks_are_reclaimed_with_or_without_an_owner() {
    for (age, owned) in [(120, true), (120, false), (30, true)] {
        let home = tempfile::tempdir().unwrap();
        let lock = lock_dir(home.path(), Duration::from_secs(age));
        if !owned {
            fs::remove_file(lock.join("1")).unwrap();
            File::open(&lock).unwrap().set_modified(SystemTime::now() - Duration::from_secs(120)).unwrap();
        }
        let started = Instant::now();
        let output = run(home.path());
        if age == 30 {
            assert_failed(&output, home.path());
            assert!(lock.join("1").exists());
            continue;
        }
        assert!(output.status.success(), "owner={owned}");
        if owned {
            assert!(started.elapsed() < Duration::from_secs(2));
        }
        assert_eq!(stdout(&output), "ROKAN-DEPLOY written\n");
        assert_eq!(fs::read_to_string(authorized(home.path())).unwrap(), format!("{LINE}\n"));
        assert!(!lock.exists());
        assert_eq!(ssh_entries(home.path()), ["authorized_keys"]);
    }
}

fn shim(home: &Path, name: &str, body: &str) -> String {
    let bin = home.join("bin");
    fs::create_dir_all(&bin).unwrap();
    let file = bin.join(name);
    fs::write(&file, format!("#!/bin/sh\n{body}")).unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
    format!("{}:{PATH}", bin.display())
}

const SWAP: &str =
    r#"mkdir "$HOME/swapped" 2>/dev/null && rm -r "$HOME/.ssh/.rokan-lock" && mkdir "$HOME/.ssh/.rokan-lock" && : > "$HOME/.ssh/.rokan-lock/999""#;

#[test]
fn lock_replaced_after_age_check_is_kept() {
    for check in 1..=2 {
        let home = tempfile::tempdir().unwrap();
        lock_dir(home.path(), Duration::from_secs(120));
        let count = format!(r#"c=$(($(cat "$HOME/checks" 2>/dev/null || echo 0) + 1)); echo "$c" > "$HOME/checks"; [ "$c" -ne {check} ] || {{ {SWAP}; }}"#);
        let body = format!("out=$(/usr/bin/find \"$@\")\ns=$?\n[ -z \"$out\" ] || {{ {count}; printf '%s\\n' \"$out\"; }}\nexit $s\n");
        let path = shim(home.path(), "find", &body);
        let output = spawn_with_path(home.path(), &path).wait_with_output().unwrap();
        let swapped = home.path().join("swapped").exists();
        assert!(swapped || check > 1, "check {check}");
        if swapped {
            assert!(!output.status.success(), "check {check}");
            assert_eq!(stdout(&output), "ROKAN-DEPLOY error\n", "check {check}");
            assert!(home.path().join(".ssh/.rokan-lock/999").exists(), "check {check}");
        } else {
            assert_eq!(stdout(&output), "ROKAN-DEPLOY written\n", "check {check}");
        }
    }
}

#[test]
fn reclaim_lost_to_another_run_keeps_that_runs_lock() {
    let home = tempfile::tempdir().unwrap();
    lock_dir(home.path(), Duration::from_secs(120));
    let won = r#"[ "$1" = "$HOME/.ssh/.rokan-lock/1" ] && mkdir "$HOME/swapped" 2>/dev/null && /bin/rm "$1" && /bin/rmdir "$HOME/.ssh/.rokan-lock" && mkdir "$HOME/.ssh/.rokan-lock""#;
    shim(home.path(), "rm", &format!("{won} && exit 0\nexec /bin/rm \"$@\"\n"));
    let path = shim(home.path(), "mv", &format!("{won}\nexec /bin/mv \"$@\"\n"));
    let output = spawn_with_path(home.path(), &path).wait_with_output().unwrap();
    assert!(home.path().join("swapped").exists());
    assert_failed(&output, home.path());
    assert_eq!(ssh_entries(home.path()), [".rokan-lock"]);
}

#[test]
fn owner_whose_lock_was_reclaimed_reports_only_error() {
    let home = tempfile::tempdir().unwrap();
    let path = shim(home.path(), "tail", &format!("{SWAP}\nexec /usr/bin/tail \"$@\"\n"));
    prepare(home.path(), OTHER, 0o600);
    let output = spawn_with_path(home.path(), &path).wait_with_output().unwrap();
    assert!(!output.status.success());
    assert_eq!(stdout(&output), "ROKAN-DEPLOY error\n");
    assert_eq!(ssh_entries(home.path()), [".rokan-lock", "authorized_keys"]);
    assert_eq!(fs::read_dir(home.path().join(".ssh/.rokan-lock")).unwrap().count(), 1);
    assert!(home.path().join(".ssh/.rokan-lock/999").exists());
}

#[test]
fn owner_entry_is_unique_per_run() {
    let home = tempfile::tempdir().unwrap();
    prepare(home.path(), &format!("{OTHER}\n"), 0o600);
    let path = shim(
        home.path(),
        "grep",
        "ls -A \"$HOME/.ssh/.rokan-lock\" >> \"$HOME/entries\"\nexec /usr/bin/grep \"$@\"\n",
    );
    let mut suffixes = Vec::new();
    for _ in 0..2 {
        let child = spawn_with_path(home.path(), &path);
        let pid = child.id().to_string();
        assert!(child.wait_with_output().unwrap().status.success());
        let entries = fs::read_to_string(home.path().join("entries")).unwrap();
        let entry = entries.lines().last().unwrap().to_owned();
        let suffix = entry.strip_prefix(&format!("{pid}.")).unwrap().to_owned();
        assert!(!suffix.is_empty());
        suffixes.push(suffix);
    }
    assert_ne!(suffixes[0], suffixes[1]);
}

#[test]
fn run_sharing_its_lock_directory_backs_off() {
    let home = tempfile::tempdir().unwrap();
    let body =
        "if [ -d \"$HOME/.ssh/.rokan-lock\" ] && mkdir \"$HOME/swapped\" 2>/dev/null; then : > \"$HOME/.ssh/.rokan-lock/999\"; fi\nexec /bin/ls \"$@\"\n";
    let path = shim(home.path(), "ls", body);
    let output = spawn_with_path(home.path(), &path).wait_with_output().unwrap();
    assert_failed(&output, home.path());
    assert_eq!(ssh_entries(home.path()), [".rokan-lock"]);
    let lock: Vec<String> = fs::read_dir(home.path().join(".ssh/.rokan-lock"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(lock, ["999"]);
}

#[test]
fn retried_acquisition_uses_a_fresh_entry() {
    let home = tempfile::tempdir().unwrap();
    prepare(home.path(), OTHER, 0o600);
    shim(
        home.path(),
        "ls",
        "if [ -d \"$HOME/.ssh/.rokan-lock\" ] && mkdir \"$HOME/swapped\" 2>/dev/null; then /bin/ls -A \"$HOME/.ssh/.rokan-lock\" > \"$HOME/first\"; : > \"$HOME/.ssh/.rokan-lock/999\"; fi\nexec /bin/ls \"$@\"\n",
    );
    shim(
        home.path(),
        "sleep",
        "if mkdir \"$HOME/released\" 2>/dev/null; then rm \"$HOME/.ssh/.rokan-lock/999\" && rmdir \"$HOME/.ssh/.rokan-lock\"; fi\nexec /bin/sleep \"$@\"\n",
    );
    let path = shim(
        home.path(),
        "grep",
        "rm \"$HOME/.ssh/.rokan-lock/$(cat \"$HOME/first\")\" 2>/dev/null && rmdir \"$HOME/.ssh/.rokan-lock\"\nexec /usr/bin/grep \"$@\"\n",
    );
    let output = spawn_with_path(home.path(), &path).wait_with_output().unwrap();
    assert!(!fs::read_to_string(home.path().join("first")).unwrap().trim().is_empty());
    assert!(home.path().join("released").exists());
    assert!(output.status.success());
    assert_eq!(stdout(&output), "ROKAN-DEPLOY written\n");
    assert_eq!(fs::read_to_string(authorized(home.path())).unwrap(), format!("{OTHER}\n{LINE}\n"));
    assert_eq!(ssh_entries(home.path()), ["authorized_keys"]);
}

#[test]
fn young_empty_lock_is_kept() {
    let home = tempfile::tempdir().unwrap();
    let lock = lock_dir(home.path(), Duration::from_secs(120));
    fs::remove_file(lock.join("1")).unwrap();
    File::open(&lock).unwrap().set_modified(SystemTime::now() - Duration::from_secs(120)).unwrap();
    let body = "out=$(/usr/bin/find \"$@\")\ns=$?\nif [ -n \"$out\" ] && mkdir \"$HOME/swapped\" 2>/dev/null; then rmdir \"$HOME/.ssh/.rokan-lock\" && mkdir \"$HOME/.ssh/.rokan-lock\"; fi\n[ -z \"$out\" ] || printf '%s\\n' \"$out\"\nexit $s\n";
    let path = shim(home.path(), "find", body);
    let output = spawn_with_path(home.path(), &path).wait_with_output().unwrap();
    assert!(home.path().join("swapped").exists());
    assert_failed(&output, home.path());
    assert_eq!(ssh_entries(home.path()), [".rokan-lock"]);
    assert_eq!(fs::read_dir(&lock).unwrap().count(), 0);
}

#[test]
fn missing_randomness_reports_error() {
    for od in ["exit 1\n", "printf ' 00\\n'\nexit 1\n"] {
        let home = tempfile::tempdir().unwrap();
        let path = shim(home.path(), "od", od);
        let output = spawn_with_path(home.path(), &path).wait_with_output().unwrap();
        assert!(!output.status.success(), "{od}");
        assert_eq!(stdout(&output), "ROKAN-DEPLOY error\n", "{od}");
        assert!(!authorized(home.path()).exists(), "{od}");
        assert!(ssh_entries(home.path()).is_empty(), "{od}");
    }
}

struct Shell {
    program: PathBuf,
    args: Vec<&'static str>,
}

impl Default for Shell {
    fn default() -> Self {
        Shell {
            program: PathBuf::from("/bin/sh"),
            args: Vec::new(),
        }
    }
}

fn shells() -> Vec<Shell> {
    let mut found = vec![Shell::default()];
    let wanted: [(&str, &[&'static str]); 6] = [
        ("dash", &[]),
        ("bash", &["--posix"]),
        ("busybox", &["sh"]),
        ("ksh", &[]),
        ("mksh", &[]),
        ("zsh", &["--emulate", "sh"]),
    ];
    for (name, args) in wanted {
        let program = ["/bin", "/usr/bin", "/usr/local/bin", "/opt/homebrew/bin"]
            .iter()
            .map(|dir| Path::new(dir).join(name))
            .find(|path| path.exists());
        match program {
            Some(program) => found.push(Shell { program, args: args.to_vec() }),
            None => println!("skipping {name}: not installed"),
        }
    }
    found
}

// busybox may run its own awk and dd, whatever the PATH says.
fn shells_that_take_a_shim() -> impl Iterator<Item = Shell> {
    shells().into_iter().filter(|shell| !shell.program.ends_with("busybox"))
}

fn revoke_with_path(shell: &Shell, home: &Path, path: &str) -> Output {
    spawn_script(shell, home, path, REVOKE, TAGGED).wait_with_output().unwrap()
}

fn revoke(shell: &Shell, home: &Path) -> Output {
    revoke_with_path(shell, home, PATH)
}

fn commented(line: &str) -> String {
    format!("{:<1$}", "#", line.len())
}

fn revoked(shell: &Shell, before: &str, after: &str) {
    let home = tempfile::tempdir().unwrap();
    prepare(home.path(), before, 0o600);
    let output = revoke(shell, home.path());
    assert!(output.status.success(), "{:?}", shell.program);
    assert_eq!(stdout(&output), "ROKAN-REVOKE removed\n", "{:?}", shell.program);
    assert_eq!(fs::read_to_string(authorized(home.path())).unwrap(), after, "{:?}", shell.program);
    assert_eq!(ssh_entries(home.path()), ["authorized_keys"], "{:?}", shell.program);
}

fn kept(shell: &Shell, before: &str, marker: &str) {
    let home = tempfile::tempdir().unwrap();
    prepare(home.path(), before, 0o600);
    let output = revoke(shell, home.path());
    assert!(output.status.success(), "{:?}", shell.program);
    assert_eq!(stdout(&output), format!("ROKAN-REVOKE {marker}\n"), "{:?}", shell.program);
    assert_eq!(fs::read_to_string(authorized(home.path())).unwrap(), before, "{:?}", shell.program);
}

#[test]
fn revoke_comments_only_the_recorded_line_and_preserves_line_endings() {
    let before = format!("{OTHER}\nfrom=\"10.0.0.1\" {TAGGED}\n# old: {TAGGED}\n {TAGGED}\n{TAGGED} \n{LINE}\n{TAGGED}\n{TAGGED}x\n");
    let after = before.replacen(&format!("{LINE}\n{TAGGED}\n"), &format!("{LINE}\n{}\n", commented(TAGGED)), 1);
    assert_eq!(after.len(), before.len());
    assert_ne!(after, before);

    let comment = commented(TAGGED);
    for shell in shells() {
        revoked(&shell, &before, &after);
        revoked(
            &shell,
            &format!("{OTHER}\r\n{TAGGED}\r\n{LINE}\r\n"),
            &format!("{OTHER}\r\n{comment}\r\n{LINE}\r\n"),
        );
        revoked(&shell, &format!("{OTHER}\n{TAGGED}"), &format!("{OTHER}\n{comment}"));
        revoked(&shell, TAGGED, &comment);
    }
}

#[test]
fn revoke_keeps_mode_owner_inode_and_symlink() {
    use std::os::unix::fs::MetadataExt;
    for shell in shells() {
        let home = tempfile::tempdir().unwrap();
        prepare(home.path(), &format!("{OTHER}\n{TAGGED}\n"), 0o640);
        let plain = fs::metadata(authorized(home.path())).unwrap();
        let output = revoke(&shell, home.path());
        assert_eq!(stdout(&output), "ROKAN-REVOKE removed\n", "{:?}", shell.program);
        let now = fs::metadata(authorized(home.path())).unwrap();
        assert_eq!(
            (now.ino(), now.uid(), now.gid(), now.mode()),
            (plain.ino(), plain.uid(), plain.gid(), plain.mode())
        );

        let home = tempfile::tempdir().unwrap();
        prepare(home.path(), "", 0o600);
        fs::remove_file(authorized(home.path())).unwrap();
        let real = home.path().join("dotfiles/keys");
        fs::create_dir(home.path().join("dotfiles")).unwrap();
        fs::write(&real, format!("{TAGGED}\n{OTHER}\n")).unwrap();
        fs::set_permissions(&real, fs::Permissions::from_mode(0o644)).unwrap();
        std::os::unix::fs::symlink("../dotfiles/keys", authorized(home.path())).unwrap();
        let target = fs::metadata(&real).unwrap();
        let output = revoke(&shell, home.path());
        assert_eq!(stdout(&output), "ROKAN-REVOKE removed\n", "{:?}", shell.program);
        assert!(fs::symlink_metadata(authorized(home.path())).unwrap().file_type().is_symlink());
        assert_eq!(fs::read_link(authorized(home.path())).unwrap(), Path::new("../dotfiles/keys"));
        let now = fs::metadata(&real).unwrap();
        assert_eq!((now.ino(), now.uid(), now.mode()), (target.ino(), target.uid(), target.mode()));
        assert_eq!(fs::read_to_string(&real).unwrap(), format!("{}\n{OTHER}\n", commented(TAGGED)));
    }
}

#[test]
fn revoke_preserves_absent_ambiguous_and_misaligned_files() {
    for shell in shells() {
        let home = tempfile::tempdir().unwrap();
        let output = revoke(&shell, home.path());
        assert_eq!(stdout(&output), "ROKAN-REVOKE absent\n", "{:?}", shell.program);
        assert!(fs::read_dir(home.path()).unwrap().next().is_none());

        fs::create_dir(home.path().join(".ssh")).unwrap();
        let output = revoke(&shell, home.path());
        assert!(output.status.success());
        assert_eq!(stdout(&output), "ROKAN-REVOKE absent\n", "{:?}", shell.program);
        assert!(ssh_entries(home.path()).is_empty());

        kept(&shell, &format!("{OTHER}\n{LINE}\nfrom=\"x\" {TAGGED}\n"), "none");
        kept(&shell, &format!("{TAGGED}\n{OTHER}\n{TAGGED}\n"), "ambiguous");
        kept(&shell, &format!("{TAGGED}\r\n{TAGGED}"), "ambiguous");
    }
}

#[test]
fn revoke_with_a_nul_removes_the_right_line_or_nothing() {
    let before = format!("ab\0cdef\n{TAGGED}\n");
    let after = format!("ab\0cdef\n{}\n", commented(TAGGED));
    for shell in shells() {
        let home = tempfile::tempdir().unwrap();
        prepare(home.path(), &before, 0o600);
        let output = revoke(&shell, home.path());
        assert!(output.status.success(), "{:?}", shell.program);
        let now = fs::read_to_string(authorized(home.path())).unwrap();
        match stdout(&output).as_str() {
            "ROKAN-REVOKE changed\n" => assert_eq!(now, before, "{:?}", shell.program),
            "ROKAN-REVOKE removed\n" => assert_eq!(now, after, "{:?}", shell.program),
            other => panic!("{:?}: {other}", shell.program),
        }
    }
}

#[test]
fn revoke_denied_on_read_only_file() {
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    for shell in shells() {
        let home = tempfile::tempdir().unwrap();
        let before = format!("{OTHER}\n{TAGGED}\n");
        prepare(home.path(), &before, 0o400);
        let output = revoke(&shell, home.path());
        fs::set_permissions(authorized(home.path()), fs::Permissions::from_mode(0o600)).unwrap();
        assert!(output.status.success());
        assert_eq!(stdout(&output), "ROKAN-REVOKE denied\n", "{:?}", shell.program);
        assert_eq!(fs::read_to_string(authorized(home.path())).unwrap(), before);
        assert_eq!(ssh_entries(home.path()), ["authorized_keys"]);
    }
}

#[test]
fn revoke_reports_changed_when_the_line_changes_before_writing() {
    let cases = [
        format!("{LINE}\n{OTHER}\n{TAGGED}\n"),
        format!("{OTHER}\n{TAGGED} extra\n"),
        format!("{OTHER}\n{TAGGED}\n{TAGGED}\n"),
    ];
    for shell in shells_that_take_a_shim() {
        for swapped in &cases {
            let home = tempfile::tempdir().unwrap();
            prepare(home.path(), &format!("{OTHER}\n{TAGGED}\n"), 0o600);
            fs::write(home.path().join("swap"), swapped).unwrap();
            let path = shim(
                home.path(),
                "awk",
                "mkdir \"$HOME/scanned\" 2>/dev/null || { mkdir \"$HOME/swapped\" 2>/dev/null && cp \"$HOME/swap\" \"$HOME/.ssh/authorized_keys\"; }\nexec /usr/bin/awk \"$@\"\n",
            );
            let output = revoke_with_path(&shell, home.path(), &path);
            assert!(output.status.success(), "{:?} {swapped:?}", shell.program);
            assert_eq!(stdout(&output), "ROKAN-REVOKE changed\n", "{:?} {swapped:?}", shell.program);
            assert!(home.path().join("swapped").exists(), "{:?} {swapped:?}", shell.program);
            assert_eq!(&fs::read_to_string(authorized(home.path())).unwrap(), swapped, "{:?}", shell.program);
            assert_eq!(ssh_entries(home.path()), ["authorized_keys"]);
        }
    }
}

#[test]
fn concurrent_append_survives_revoke() {
    for shell in shells_that_take_a_shim() {
        let home = tempfile::tempdir().unwrap();
        prepare(home.path(), &format!("{OTHER}\n{TAGGED}\n"), 0o600);
        let path = shim(
            home.path(),
            "dd",
            &format!("case \"$*\" in *of=*) printf '%s\\n' '{LINE}' >> \"$HOME/.ssh/authorized_keys\" ;; esac\nexec /bin/dd \"$@\"\n"),
        );
        let output = revoke_with_path(&shell, home.path(), &path);
        assert_eq!(stdout(&output), "ROKAN-REVOKE removed\n", "{:?}", shell.program);
        assert_eq!(
            fs::read_to_string(authorized(home.path())).unwrap(),
            format!("{OTHER}\n{}\n{LINE}\n", commented(TAGGED))
        );
    }
}

#[test]
fn revoke_shares_the_deploy_lock() {
    let shell = Shell::default();
    let home = tempfile::tempdir().unwrap();
    let before = format!("{TAGGED}\n");
    prepare(home.path(), &before, 0o600);
    let lock = lock_dir(home.path(), Duration::from_secs(30));
    let output = revoke(&shell, home.path());
    assert!(!output.status.success());
    assert_eq!(stdout(&output), "ROKAN-REVOKE error\n");
    assert_eq!(fs::read_to_string(authorized(home.path())).unwrap(), before);
    assert!(lock.join("1").exists());

    File::open(&lock).unwrap().set_modified(SystemTime::now() - Duration::from_secs(120)).unwrap();
    let output = revoke(&shell, home.path());
    assert_eq!(stdout(&output), "ROKAN-REVOKE removed\n");
    assert_eq!(ssh_entries(home.path()), ["authorized_keys"]);

    let home = tempfile::tempdir().unwrap();
    prepare(home.path(), &before, 0o600);
    let (deploying, revoking) = (
        spawn_script(&shell, home.path(), PATH, SCRIPT, LINE),
        spawn_script(&shell, home.path(), PATH, REVOKE, TAGGED),
    );
    let deployed = stdout(&deploying.wait_with_output().unwrap());
    assert_eq!(stdout(&revoking.wait_with_output().unwrap()), "ROKAN-REVOKE removed\n");
    let after = match deployed.as_str() {
        "ROKAN-DEPLOY present\n" => format!("{}\n", commented(TAGGED)),
        _ => format!("{}\n{LINE}\n", commented(TAGGED)),
    };
    assert_eq!(fs::read_to_string(authorized(home.path())).unwrap(), after, "{deployed}");
    assert_eq!(ssh_entries(home.path()), ["authorized_keys"]);
}

#[test]
fn deploy_writes_a_tagged_line() {
    let shell = Shell::default();
    let home = tempfile::tempdir().unwrap();
    let deploy = |line: &str| stdout(&spawn_script(&shell, home.path(), PATH, SCRIPT, line).wait_with_output().unwrap());
    assert_eq!(deploy(TAGGED), "ROKAN-DEPLOY written\n");
    assert_eq!(fs::read_to_string(authorized(home.path())).unwrap(), format!("{TAGGED}\n"));
    assert_eq!(deploy(&TAGGED.replace("0123abcd", "89abcdef")), "ROKAN-DEPLOY present\n");
    assert_eq!(deploy(LINE), "ROKAN-DEPLOY present\n");
    assert_eq!(fs::read_to_string(authorized(home.path())).unwrap(), format!("{TAGGED}\n"));

    fs::write(authorized(home.path()), format!("{}\n", commented(TAGGED))).unwrap();
    assert_eq!(deploy(TAGGED), "ROKAN-DEPLOY written\n");
    assert_eq!(
        fs::read_to_string(authorized(home.path())).unwrap(),
        format!("{}\n{TAGGED}\n", commented(TAGGED))
    );
}

#[test]
fn uninstall_checks_pending_before_and_after_stop_and_preserves_sites() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let config = home.join("etc/nginx");
    fs::create_dir_all(config.join("rokan/sites")).unwrap();
    fs::create_dir_all(home.join("opt/rokan-agent/data")).unwrap();
    fs::write(config.join("rokan/sites/web.json"), "settings").unwrap();
    fs::write(config.join("rokan-web.conf"), "config").unwrap();
    let pending = config.join("rokan/pending.json");
    let script = include_str!("../src/ssh/agent_uninstall.sh")
        .replace("@TRUST@", "trusted_agent() { return 0; }")
        .replace("/etc/", "$HOME/etc/")
        .replace("/opt/", "$HOME/opt/")
        .replace("/Library/", "$HOME/Library/")
        .replace("/var/lib/", "$HOME/var/lib/")
        .replace("PATH=/usr/sbin:/usr/bin:/sbin:/bin", "PATH=$HOME/bin:/bin:/usr/bin");
    shim(home, "uname", "echo Linux");
    shim(home, "flock", r#"[ "$*" = "-n 9" ] && [ ! -e "$HOME/locked" ]"#);
    let (unit, private) = (home.join("etc/systemd/system/rokan-tunnel.service"), home.join("var/lib/private/rokan-tunnel"));
    let link = home.join("var/lib/rokan-tunnel");
    let tunnel = |content: Option<&str>| {
        fs::create_dir_all(unit.parent().unwrap()).unwrap();
        if let Some(content) = content {
            fs::write(&unit, content).unwrap();
        }
        fs::create_dir_all(&private).unwrap();
        fs::write(private.join("key"), "secret").unwrap();
        std::os::unix::fs::symlink("private/rokan-tunnel", &link).unwrap();
    };
    tunnel(Some("# rokan-agent managed\n[Unit]\n"));
    shim(
        home,
        "systemctl",
        r#"echo "$*" >> "$HOME/args"
if [ "$1" = stop ] && [ -f "$HOME/race" ]; then : > "$HOME/etc/nginx/rokan/pending.json"; fi
if [ "$*" = "stop rokan-tunnel" ]; then [ ! -e "$HOME/stopped" ]; exit; fi
if [ "$1" = is-active ]; then
  [ -e "$HOME/state" ] || { echo "no bus" >&2; exit 1; }
  read -r state < "$HOME/state"; echo "$state"; [ "$state" = active ]; exit
fi
exit 0"#,
    );
    let run = || stdout(&spawn_script(&Shell::default(), home, PATH, &script, "").wait_with_output().unwrap());
    fs::write(&pending, "").unwrap();
    assert!(run().ends_with("error pending_sites\n"));
    assert!(!home.join("args").exists());
    fs::remove_file(&pending).unwrap();
    fs::write(home.join("locked"), "").unwrap();
    assert!(run().ends_with("error busy\n"));
    assert!(!home.join("args").exists());
    fs::remove_file(home.join("bin/flock")).unwrap();
    if !["/bin/flock", "/usr/bin/flock"].iter().any(|path| Path::new(path).exists()) {
        assert!(run().ends_with("error missing_flock\n"));
        assert!(!home.join("args").exists());
    }
    shim(home, "flock", r#"[ "$*" = "-n 9" ] && [ ! -e "$HOME/locked" ]"#);
    fs::remove_file(home.join("locked")).unwrap();
    fs::write(home.join("race"), "").unwrap();
    assert!(run().ends_with("error pending_sites\n"));
    assert!(fs::read_to_string(home.join("args")).unwrap().ends_with("start rokan-agent\n"));
    fs::remove_file(home.join("race")).unwrap();
    fs::remove_file(&pending).unwrap();
    assert!(unit.exists() && private.join("key").exists());
    fs::remove_file(home.join("args")).unwrap();
    let (state, wireguard) = (home.join("opt/rokan-agent/data/tunnels"), home.join("etc/wireguard"));
    let direct = r#"{"revision":1,"peers":[{"name":"\"wire_guard\":{","host":"wire_guard","kind":{"direct":{"transport":"tcp"}}}]}"#;
    let mixed = r#"{"revision":1,"peers":[{"kind":{"wire_guard":{}}},{"kind":{"direct":{"transport":"tcp"}}}]}"#;
    let leave = |content: &str| {
        fs::create_dir_all(&state).unwrap();
        for (name, content) in [("key", "secret"), ("wireguard", "secret too"), ("state.json", content)] {
            fs::write(state.join(name), content).unwrap();
            fs::set_permissions(state.join(name), fs::Permissions::from_mode(0o600)).unwrap();
        }
    };
    fs::create_dir_all(&wireguard).unwrap();
    fs::write(wireguard.join("rokan0.conf"), "# rokan-agent managed\n").unwrap();
    leave(mixed);
    assert!(run().ends_with("uninstall ok\n"));
    let mode = |path: &Path| path.metadata().unwrap().permissions().mode() & 0o777;
    let left = wireguard.join("rokan0");
    assert_eq!(mode(&left), 0o700);
    for (name, content) in [("key", "secret"), ("wireguard", "secret too"), ("state.json", mixed)] {
        assert_eq!(fs::read_to_string(left.join(name)).unwrap(), content);
        assert_eq!(mode(&left.join(name)), 0o600);
    }
    assert!(wireguard.join("rokan0.conf").exists(), "the interface goes on");
    fs::remove_dir_all(&left).unwrap();
    assert_eq!(
        fs::read_to_string(home.join("args")).unwrap(),
        "stop rokan-agent\ndisable --now rokan-tunnel\ndaemon-reload\n"
    );
    assert!(!home.join("opt/rokan-agent").exists() && !unit.exists() && !private.exists() && link.symlink_metadata().is_err());
    leave(direct);
    assert!(run().ends_with("uninstall ok\n"));
    assert!(!left.exists() && !state.exists(), "direct tunnels end with the agent");
    let kept = |unit: Option<&str>| {
        tunnel(unit);
        assert!(run().ends_with("uninstall ok\n"));
        assert!(link.join("key").exists());
        fs::remove_file(&link).unwrap();
    };
    kept(None);
    kept(Some("[Unit]\n# rokan-agent managed\n"));
    assert!(unit.exists());
    fs::remove_file(&unit).unwrap();

    let used = home.join("opt/rokan-agent/data/tunnels");
    fs::create_dir_all(&used).unwrap();
    tunnel(None);
    fs::write(home.join("stopped"), "").unwrap();
    for state in [None, Some("active\n"), Some("deactivating\n")] {
        if let Some(state) = state {
            fs::write(home.join("state"), state).unwrap();
        }
        assert!(run().ends_with("error stop\n"), "{state:?}");
        assert!(private.join("key").exists() && used.exists());
    }
    fs::write(home.join("state"), "inactive\n").unwrap();
    fs::remove_file(home.join("args")).unwrap();
    assert!(run().ends_with("uninstall ok\n"));
    assert!(
        fs::read_to_string(home.join("args"))
            .unwrap()
            .contains("stop rokan-tunnel\nis-active rokan-tunnel\n")
    );
    assert!(!private.exists() && link.symlink_metadata().is_err());
    assert_eq!(fs::read(config.join("rokan/sites/web.json")).unwrap(), b"settings");
    assert_eq!(fs::read(config.join("rokan-web.conf")).unwrap(), b"config");
}
