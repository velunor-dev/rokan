//! Exercise isolated writers against real files. A separate lock holder stalls the worker
//! without tying queue pressure to filesystem speed.

use super::*;
use log::{Level, Log, Record};
use std::time::SystemTime;
use tempfile::tempdir;

fn write(writer: &Writer, message: &str) {
    writer.log(
        &Record::builder()
            .target("ssh.connect")
            .level(Level::Info)
            .args(format_args!("{message}"))
            .build(),
    );
}

fn current(dir: &Path) -> String {
    fs::read_to_string(dir.join("rokan.log")).unwrap()
}

#[test]
fn records_have_utc_milliseconds_and_cannot_forge_lines() {
    let dir = tempdir().unwrap();
    let writer = Writer::open(dir.path(), "version=1\nmock=false").unwrap();
    write(&writer, "hello\nERROR fake\r\x1b\t\u{85}\u{2028}");
    writer.log(&Record::builder().target("ui\n\x1b").level(Level::Error).args(format_args!("failed")).build());
    writer.flush();
    let log = current(dir.path());
    let lines: Vec<_> = log.lines().collect();
    assert_eq!(lines.len(), 3);
    assert!(lines[0].contains(r"version=1\nmock=false offset="));
    assert!(lines[1][..24].parse::<jiff::Timestamp>().is_ok());
    assert_eq!(&lines[1][19..20], ".");
    assert_eq!(&lines[1][23..], r"Z INFO  ssh.connect hello\nERROR fake\r\u{1b}\t\u{85}\u{2028}");
    assert!(lines[2].ends_with(r"ERROR ui\n\u{1b} failed"));
}

#[test]
fn rotation_discards_only_the_oldest_file() {
    let dir = tempdir().unwrap();
    let writer = Writer::open(dir.path(), "start").unwrap();
    let large = "x".repeat(FILE_MAX as usize);
    for n in 0..FILES {
        write(&writer, &format!("{n} {large}"));
        writer.flush();
    }
    assert!(current(dir.path()).is_empty());
    write(&writer, "last");
    writer.flush();
    assert!(current(dir.path()).ends_with(" last\n"));
    for i in 1..FILES {
        let log = fs::read_to_string(dir.path().join(format!("rokan.{i}.log"))).unwrap();
        assert!(log.contains(&format!("ssh.connect {} xxx", FILES - i)));
    }
    assert_eq!(
        fs::read_dir(dir.path())
            .unwrap()
            .filter(|e| e.as_ref().unwrap().path().extension().is_some_and(|x| x == "log"))
            .count(),
        FILES
    );
}

#[test]
fn startup_prunes_only_expired_logs_and_filters_dependency_messages() {
    let dir = tempdir().unwrap();
    for (name, days) in [("rokan.1.log", 13), ("rokan.2.log", 15), ("other.log", 15)] {
        File::create(dir.path().join(name))
            .unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(days * 86400))
            .unwrap();
    }
    let writer = Writer::open(dir.path(), "start").unwrap();
    assert!(dir.path().join("rokan.1.log").exists());
    assert!(!dir.path().join("rokan.2.log").exists());
    assert!(dir.path().join("other.log").exists());
    for source in ["russh::client", "rokan_ssh::auth"] {
        writer.log(
            &Record::builder()
                .level(Level::Warn)
                .module_path(Some(source))
                .target("ssh.connect")
                .args(format_args!("{source}"))
                .build(),
        );
    }
    writer.flush();
    let log = current(dir.path());
    assert!(!log.contains("russh::client"));
    assert!(log.contains("rokan_ssh::auth"));
}

#[cfg(unix)]
#[test]
fn failed_pruning_does_not_disable_logging() {
    let dir = tempdir().unwrap();
    let old = dir.path().join("rokan.4.log");
    fs::create_dir(&old).unwrap();
    File::open(old)
        .unwrap()
        .set_modified(SystemTime::now() - MAX_AGE - Duration::from_secs(1))
        .unwrap();
    let writer = Writer::open(dir.path(), "start").unwrap();
    write(&writer, "ready");
    writer.flush();
    assert!(current(dir.path()).ends_with(" ready\n"));
}

#[test]
fn flush_times_out_on_a_locked_file() {
    let dir = tempdir().unwrap();
    let writer = Writer::open(dir.path(), "start").unwrap();
    let guard = lock(dir.path()).unwrap();
    write(&writer, "waiting");
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        writer.flush();
        let _ = tx.send(writer);
    });
    let result = rx.recv_timeout(Duration::from_secs(3));
    drop(guard);
    result.unwrap().flush();
    assert!(current(dir.path()).ends_with(" waiting\n"));
}

#[test]
fn flush_times_out_on_a_full_queue_without_losing_drop_counts() {
    let (tx, queue) = mpsc::sync_channel(1);
    let writer = Writer {
        tx,
        dropped: AtomicUsize::new(0),
    };
    write(&writer, "queued");
    write(&writer, "lost");
    let (done, wait) = mpsc::channel();
    thread::spawn(move || {
        writer.flush();
        let _ = done.send(writer.dropped.load(Ordering::Relaxed));
    });
    assert_eq!(wait.recv_timeout(Duration::from_secs(3)), Ok(1));
    drop(queue);
}

#[test]
fn stalled_worker_drops_new_records_without_blocking() {
    let dir = tempdir().unwrap();
    let writer = Writer::open(dir.path(), "start").unwrap();
    let lock = File::options().write(true).open(dir.path().join("rokan.lock")).unwrap();
    lock.lock().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    thread::spawn(move || {
        for _ in 0..10_000 {
            write(&writer, "busy");
        }
        tx.send(writer).unwrap();
    });
    let result = rx.recv_timeout(Duration::from_secs(1));
    lock.unlock().unwrap();
    let writer = result.unwrap();
    writer.flush();
    let log = current(dir.path());
    let count = log.matches(" busy\n").count();
    assert!(count < 10_000);
    let dropped: usize = log
        .lines()
        .filter_map(|line| line.split_once("dropped="))
        .map(|(_, n)| n.parse::<usize>().unwrap())
        .sum();
    assert_eq!(dropped + count, 10_000);
    write(&writer, "after");
    writer.flush();
    let log = current(dir.path());
    assert!(log.find("dropped=").unwrap() < log.find(" after").unwrap());
}

#[test]
fn missing_directory_recovers_and_accounts_for_lost_records() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path().join("logs");
    let writer = Writer::start(&dir, "start", Duration::from_secs(2)).unwrap();
    fs::remove_dir_all(&dir).unwrap();
    fs::write(&dir, "unavailable").unwrap();
    write(&writer, "lost");
    writer.flush();
    fs::remove_file(&dir).unwrap();
    fs::create_dir(&dir).unwrap();
    write(&writer, "too soon");
    writer.flush();
    assert!(!dir.join("rokan.log").exists());
    let deadline = Instant::now() + Duration::from_secs(6);
    let mut dropped = 2;
    loop {
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(50));
        write(&writer, "back");
        writer.flush();
        if dir.join("rokan.log").exists() {
            break;
        }
        dropped += 1;
    }
    let log = current(&dir);
    assert!(log.contains(&format!("dropped={dropped}\n")));
    assert!(log.ends_with(" back\n"));
}

#[test]
fn writers_share_rotations_without_splitting_or_losing_lines() {
    let dir = tempdir().unwrap();
    let a = Writer::open(dir.path(), "first").unwrap();
    let b = Writer::open(dir.path(), "second").unwrap();
    let mut expected = Vec::new();
    for i in 0..48 {
        let writer = if i % 2 == 0 { &a } else { &b };
        let message = format!("{i} {}", "a".repeat(100_000));
        write(writer, &message);
        writer.flush();
        expected.push(message);
    }
    let mut actual = Vec::new();
    for name in ["rokan.2.log", "rokan.1.log", "rokan.log"] {
        let log = fs::read_to_string(dir.path().join(name)).unwrap();
        actual.extend(log.lines().filter_map(|line| line.split_once("ssh.connect ").map(|(_, s)| s.to_owned())));
    }
    assert_eq!(actual.len(), expected.len());
    assert!(actual == expected);
}

#[test]
fn concurrent_writers_preserve_complete_batches_across_rotation() {
    let dir = tempdir().unwrap();
    let start = std::sync::Barrier::new(2);
    let writers = [Writer::open(dir.path(), "a").unwrap(), Writer::open(dir.path(), "b").unwrap()];
    let payload = "x".repeat(12_000);
    let mut expected: Vec<_> = (0..200).map(|i| format!("{i} {payload}")).collect();
    thread::scope(|scope| {
        for (writer, messages) in writers.iter().zip(expected.chunks(100)) {
            let start = &start;
            scope.spawn(move || {
                start.wait();
                for message in messages {
                    write(writer, message);
                }
                writer.flush();
            });
        }
    });
    let log = fs::read_to_string(dir.path().join("rokan.1.log")).unwrap() + &current(dir.path());
    assert_eq!(log.lines().count(), expected.len() + 2);
    let mut actual: Vec<_> = log.lines().skip(2).map(|line| line.split_once("Z INFO  ssh.connect ").unwrap().1).collect();
    actual.sort_unstable();
    expected.sort_unstable();
    assert!(actual == expected);
}

#[cfg(unix)]
#[test]
fn files_and_directory_are_private_even_when_reused() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempdir().unwrap();
    let path = dir.path().join("rokan.log");
    fs::write(&path, "").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    let _writer = Writer::open(dir.path(), "start").unwrap();
    for (path, mode) in [(dir.path().to_owned(), 0o700), (path, 0o600), (dir.path().join("rokan.lock"), 0o600)] {
        assert_eq!(fs::metadata(path).unwrap().permissions().mode() & 0o777, mode);
    }
}

#[cfg(target_os = "macos")]
#[test]
fn macos_log_directories_separate_development_from_release() {
    let home = Path::new("/fixture");
    assert_eq!(default_dir(home, false), home.join("Library/Logs/Rokan"));
    assert_eq!(default_dir(home, true), home.join("Library/Logs/Rokan Dev"));
}

#[test]
fn platform_paths_ignore_relative_state_directories() {
    for (os, state, development, expected) in [
        ("macos", None, false, "/home/me/Library/Logs/Rokan"),
        ("windows", Some("/local"), false, "/local/Rokan/Logs"),
        ("windows", Some("/local"), true, "/local/Rokan Dev/Logs"),
        ("windows", Some("relative"), false, "/home/me/AppData/Local/Rokan/Logs"),
        ("linux", Some("/state"), false, "/state/rokan/logs"),
        ("linux", Some("relative"), false, "/home/me/.local/state/rokan/logs"),
        ("linux", None, false, "/home/me/.local/state/rokan/logs"),
    ] {
        let root = if cfg!(windows) { Path::new("C:/") } else { Path::new("/") };
        let absolute = |s: &str| {
            if let Some(path) = s.strip_prefix('/') {
                root.join(path)
            } else {
                PathBuf::from(s)
            }
        };
        assert_eq!(platform_dir(&absolute("/home/me"), os, state.map(absolute), development), absolute(expected));
    }
}

#[test]
fn a_failed_file_open_counts_each_lost_line_once() {
    let dir = tempdir().unwrap();
    let writer = Writer::start(dir.path(), "start", Duration::ZERO).unwrap();
    let path = dir.path().join("rokan.log");
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    write(&writer, "one");
    write(&writer, "two");
    writer.flush();
    fs::remove_dir(&path).unwrap();
    write(&writer, "restored");
    writer.flush();
    let log = current(dir.path());
    assert!(log.contains("dropped=2\n"));
    assert!(log.ends_with(" restored\n"));
}

#[test]
fn raw_export_replaces_the_destination_atomically_in_age_order() {
    let dir = tempdir().unwrap();
    let out = dir.path().join("export.txt");
    let old = dir.path().join("old");
    fs::write(&out, "previous").unwrap();
    fs::hard_link(&out, &old).unwrap();
    fs::write(dir.path().join("rokan.4.log"), "host=db\n").unwrap();
    fs::write(dir.path().join("rokan.1.log"), "user=alice\n").unwrap();
    fs::write(dir.path().join("rokan.log"), "10.0.0.1\n").unwrap();
    export(dir.path(), &out, None).unwrap();
    assert_eq!(fs::read_to_string(&out).unwrap(), "host=db\nuser=alice\n10.0.0.1\n");
    assert_eq!(fs::read_to_string(old).unwrap(), "previous");
    fs::create_dir(dir.path().join("rokan.2.log")).unwrap();
    assert!(export(dir.path(), &out, None).is_err());
    assert_eq!(fs::read_to_string(&out).unwrap(), "host=db\nuser=alice\n10.0.0.1\n");
}

fn redacted(log: &str, known: &Known) -> String {
    let dir = tempdir().unwrap();
    let out = dir.path().join("out");
    fs::write(dir.path().join("rokan.log"), log).unwrap();
    export(dir.path(), &out, Some(known)).unwrap();
    fs::read_to_string(out).unwrap()
}

#[test]
fn aliases_follow_first_use_across_files_and_respect_longest_names_and_boundaries() {
    let dir = tempdir().unwrap();
    let out = dir.path().join("out");
    fs::write(dir.path().join("rokan.2.log"), "db-10 db db.local _db db1 db-11 édb db-10:22\n").unwrap();
    fs::write(
        dir.path().join("rokan.log"),
        "host=db host=\"db-10\" user=db user=amy amy-qa xamy amy_x amy.abc\n",
    )
    .unwrap();
    let known = Known {
        hosts: vec!["host-1".into(), "db".into()],
        ..Known::default()
    };
    export(dir.path(), &out, Some(&known)).unwrap();
    assert_eq!(
        fs::read_to_string(out).unwrap(),
        "host-1 host-2 db.local _db db1 db-11 édb host-1:22\nhost=host-2 host=\"host-1\" user=host-2 user=user-1 amy-qa xamy amy_x amy.abc\n"
    );
}

#[test]
fn redaction_respects_identifier_boundaries_and_quoted_fields() {
    let known = Known {
        hosts: vec!["db.example.com".into()],
        users: vec!["alice".into()],
        ..Known::default()
    };
    assert_eq!(
        redacted("db.example.com. alice.\ndb.example.com.cn alice.dev db.example.com.", &known),
        "host-1. user-1.\ndb.example.com.cn alice.dev host-1."
    );

    let name = "Jane = \"A\"\\dev";
    let log = format!("error {name} user={name:?} user=\"bob smith=x\" again bob smith=x user=\"a\\u{{1b}}b\"\n");
    assert_eq!(
        redacted(&log, &Known::default()),
        "error user-1 user=\"user-1\" user=\"user-2\" again user-2 user=\"user-3\"\n"
    );
}

#[test]
fn address_redaction_preserves_ports_brackets_and_module_paths() {
    let known = Known {
        addrs: vec!["10.0.0.1".into()],
        ..Known::default()
    };
    let log = "2026-12-15T02:23:22.123Z error 10.0.0.1:22 10.0.0.10 addr=\"db.lan\" db.lan:443\n192.0.2.4 192.0.2.4:22 2001:db8::1 [2001:db8::1]:80 ::1 [::ffff:192.0.2.4] 999.0.0.1\n";
    assert_eq!(
        redacted(log, &known),
        "2026-12-15T02:23:22.123Z error addr-1:22 ip-1 addr=\"addr-2\" addr-2:443\nip-2 ip-2:22 ip-3 [ip-3]:80 ip-4 [ip-5] 999.0.0.1\n"
    );

    let log = "rokan_core::ssh::connect std::net bind [::]:22 ::1 2001:db8::9\n";
    assert_eq!(redacted(log, &Known::default()), "rokan_core::ssh::connect std::net bind [ip-1]:22 ip-2 ip-3\n");
}

#[test]
fn export_refuses_active_and_future_log_paths() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("rokan.log");
    fs::write(&path, "host=db").unwrap();
    assert!(export(dir.path(), &path, Some(&Known::default())).is_err());
    assert_eq!(current(dir.path()), "host=db");

    let out = dir.path().join("rokan.4.log");
    fs::write(dir.path().join("rokan.log"), "host=db").unwrap();
    assert!(export(dir.path(), &out, None).is_err());
    assert!(!out.exists());
}

#[test]
fn diagnostic_hot_paths_only_use_reviewed_log_calls() {
    assert_eq!(log::STATIC_MAX_LEVEL, LevelFilter::Debug);
    fn check(path: &Path) {
        if path.is_dir() {
            for entry in fs::read_dir(path).unwrap() {
                check(&entry.unwrap().path());
            }
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            let source = fs::read_to_string(path).unwrap();
            for (i, line) in source.lines().enumerate() {
                if ["info!", "debug!", "warn!"].iter().any(|level| line.contains(level)) {
                    assert!(
                        matches!(
                            line.trim(),
                            r#"debug!("Term::resize dimensions unchanged");"#
                                | r#"debug!("New num_cols is {num_cols} and num_lines is {num_lines}");"#
                                | r#"warn!("Regex exceeded complexity limit");"#
                                | r#"log::warn!(target: "ssh.channel", "kept session unavailable conn={}", self.connection);"#
                        ),
                        "unreviewed diagnostic at {}:{}",
                        path.display(),
                        i + 1
                    );
                }
            }
        }
    }
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    for path in [
        "term/src/term",
        "vte/src",
        "term/src/pty.rs",
        "ssh/src/stream.rs",
        "ssh/src/relay.rs",
        "core/src/ssh/terminal",
        "ssh/src/sftp.rs",
    ] {
        check(&crates.join(path));
    }
}
