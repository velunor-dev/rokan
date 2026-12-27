//! The thread of a connection lets go of the server a moment after the client has seen its end, so `server_mut` waits
//! for that.

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rokan_collect::Head;
use rokan_collect::manage::*;
use tempfile::TempDir;

use super::*;
use crate::exec::tests::fake;
use crate::serve::{Server, admit};

struct Fixture {
    dir: TempDir,
    logs: PathBuf,
    server: Arc<Server>,
    uid: u32,
    gid: u32,
}

impl Fixture {
    fn new() -> Self {
        Self::with_limits(crate::LIMITS)
    }

    fn with_limits(limits: crate::Limits) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let logs = dir.path().join("log");
        fs::create_dir(&logs).unwrap();
        let layout = crate::Layout { root: dir.path().into() };
        fs::create_dir(layout.data()).unwrap();
        let ring = Arc::new(crate::Ring::open(&layout.data().join("history"), crate::now()).unwrap());
        let proc = dir.path().join("proc");
        fs::create_dir(&proc).unwrap();
        fs::create_dir_all(dir.path().join("run/user/12345")).unwrap();
        let mut server = Server::new(&layout, proc, ring, limits, Vec::new, |_| {});
        let manager = &mut Arc::get_mut(&mut server).unwrap().manager;
        manager.etc = dir.path().join("etc");
        manager.www = dir.path().join("www");
        manager.selinux = dir.path().join("selinux");
        manager.logs = logs.clone();
        manager.cron_dir = dir.path().join("cron.d");
        fs::create_dir(&manager.cron_dir).unwrap();
        manager.limits.path = dir.path().into();
        manager.ping = |addresses, _| {
            let answers = |address: &std::net::IpAddr| *address != std::net::IpAddr::from(wireguard::SILENT);
            addresses.iter().map(|address| answers(address).then_some(Duration::from_micros(700))).collect()
        };
        manager.limits.drop_privileges = |_, user| {
            let mut file = fs::OpenOptions::new().create(true).append(true).open(user.home.with_file_name("drops"))?;
            writeln!(file, "{} {} {}", user.name, user.gid, user.uid)
        };
        Self {
            dir,
            logs,
            server,
            uid: 12345,
            gid: 99,
        }
    }

    fn server_mut(&mut self) -> &mut Server {
        let deadline = Instant::now() + Duration::from_secs(10);
        while Arc::get_mut(&mut self.server).is_none() {
            assert!(Instant::now() < deadline, "a connection still holds the server");
            std::thread::yield_now();
        }
        Arc::get_mut(&mut self.server).unwrap()
    }

    fn stream(&self, name: &str, json: &str) -> BufReader<UnixStream> {
        let (mut client, agent) = UnixStream::pair().unwrap();
        client.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        crate::serve::admit_with(&self.server, agent, |_, _| {
            Some((
                crate::access::Role::Admin,
                crate::access::Caller {
                    uid: self.uid,
                    gid: self.gid,
                    name: format!("user{}", self.uid),
                    home: self.dir.path().join(self.uid.to_string()),
                },
            ))
        });
        write!(client, "{name} {}\n{json}", json.len()).unwrap();
        BufReader::new(client)
    }

    fn ask(&self, name: &str, json: &str) -> Vec<u8> {
        frame(&mut self.stream(name, json))
    }

    fn args(&self) -> String {
        fs::read_to_string(self.dir.path().join("args")).unwrap()
    }
}

fn frame(stream: &mut BufReader<UnixStream>) -> Vec<u8> {
    let mut header = String::new();
    stream.read_line(&mut header).unwrap();
    let Some(Head::Ok(len)) = Head::parse(header.trim_end().as_bytes()) else {
        panic!("{header:?}")
    };
    let mut body = vec![0; len];
    stream.read_exact(&mut body).unwrap();
    body
}

fn error(body: &[u8]) -> ManageError {
    let ManageReply::Error(error) = ManageReply::<()>::decode(body).unwrap() else {
        panic!("unexpected success")
    };
    error
}

#[test]
fn system_commands_run_without_sudo() {
    let f = Fixture::new();
    for name in ["systemctl", "journalctl", "crontab", "sudo"] {
        fake(&f.dir, name, r#"echo "${0##*/} $*" >> "$PATH/args""#);
    }
    fs::write(f.logs.join("messages"), "ok").unwrap();
    f.ask("manage.service_action", r#"{"scope":"system","unit":"ssh.service","action":"stop"}"#);
    f.ask("manage.journal_query", r#"{"filter":{"scope":"system"}}"#);
    f.ask("manage.log_read", r#"{"path":"messages","length":2}"#);
    let request = ManageRequest::CronRead { source: CronSource::Root }.encode().unwrap();
    f.ask(request.name(), std::str::from_utf8(&request.body()).unwrap());
    let args = f.args();
    assert!(args.starts_with("systemctl --no-pager stop -- ssh.service\njournalctl "), "{args}");
    assert!(args.ends_with("\ncrontab -u root -l\n"), "{args}");
    assert!(!args.contains("sudo"));
    assert!(!f.dir.path().join("drops").exists());
}

#[test]
fn user_scope_runs_as_caller() {
    let mut f = Fixture::new();
    let me = unsafe { libc::geteuid() };
    let other = if me == 12345 { 12346 } else { 12345 };
    for name in ["systemctl", "journalctl", "crontab"] {
        fake(
            &f.dir,
            name,
            r#"printf '%s|%s|%s|%s|%s\n' "$PATH" "$LC_ALL" "$HOME" "$XDG_RUNTIME_DIR" "$TZ$USER$LANG" >> "$PATH/args""#,
        );
    }
    for uid in [other, me] {
        f.uid = uid;
        fs::create_dir_all(f.dir.path().join(format!("run/user/{uid}"))).unwrap();
        f.ask("manage.service_action", r#"{"scope":"user","unit":"app.service","action":"start"}"#);
        f.ask("manage.journal_query", r#"{"filter":{"scope":"user"}}"#);
        f.ask("manage.journal_follow", r#"{"filter":{"scope":"user"}}"#);
        let request = ManageRequest::CronRead { source: CronSource::User }.encode().unwrap();
        f.ask(request.name(), std::str::from_utf8(&request.body()).unwrap());
        let root = f.dir.path().display();
        let runtime = if cfg!(target_os = "linux") {
            format!("/run/user/{uid}")
        } else {
            String::new()
        };
        assert!(f.args().ends_with(&format!("{root}|C|{root}/{uid}|{runtime}|\n").repeat(4)), "{}", f.args());
        assert_eq!(
            fs::read_to_string(f.dir.path().join("drops")).unwrap(),
            format!("user{other} 99 {other}\n").repeat(4)
        );
    }
}

#[test]
fn unit_names_validated() {
    for name in ["demo@1.service", "dbus-org.test_a:b.service", "daily.timer"] {
        assert_eq!(services::validate(name).is_ok(), name.ends_with(".service"));
    }
    for name in [
        "",
        ".service",
        "--x",
        "--x.service",
        "x/y.service",
        "bad\n.service",
        "a*.service",
        "a.xyz",
        "a.service\n",
    ] {
        assert!(services::validate(name).is_err(), "{name:?}");
    }
    let f = Fixture::new();
    assert_eq!(
        error(&f.ask("manage.timer_action", r#"{"scope":"system","unit":"x.service","action":"enable"}"#)),
        ManageError::Invalid
    );
    assert_eq!(
        error(&f.ask("manage.service_action", r#"{"scope":"system","unit":"x.timer","action":"stop"}"#)),
        ManageError::Invalid
    );
}

#[cfg(target_os = "macos")]
#[test]
fn mac_services_are_unavailable() {
    let mut f = Fixture::new();
    f.server_mut().manager.proc.clear();
    for program in ["systemctl", "journalctl", "ss"] {
        fake(&f.dir, program, r#"echo called >> "$PATH/args""#);
    }
    for (name, json) in [
        ("manage.service_list", r#"{"scope":"system"}"#),
        ("manage.journal_query", r#"{"filter":{"scope":"user"}}"#),
        ("manage.timer_action", r#"{"scope":"system","unit":"x.timer","action":"enable"}"#),
        ("manage.tunnel_list", ""),
        ("manage.tunnel_prepare", r#"{"peer":null}"#),
        ("manage.listen_list", ""),
    ] {
        assert_eq!(error(&f.ask(name, json)), ManageError::UNAVAILABLE);
    }
    assert!(!f.dir.path().join("args").exists());
}

#[test]
fn service_list_parses_system_and_user() {
    let f = Fixture::new();
    fake(
        &f.dir,
        "systemctl",
        r#"case "$*" in
  *--user*) name=personal ;;
  *) name=web ;;
esac
case "$*" in
  *list-unit-files*) echo "$name.service enabled enabled"; echo 'off.service disabled enabled'; echo 'getty@.service enabled enabled' ;;
  *list-units*)
    echo "$name.service loaded active running A long description"; echo 'other.socket loaded inactive dead No'
    echo 'ghost.service not-found inactive dead ghost.service'; echo 'removed.service not-found active running Removed' ;;
  *) exit 1 ;;
esac"#,
    );
    for (scope, name) in [("system", "web.service"), ("user", "personal.service")] {
        let body = f.ask("manage.service_list", &format!(r#"{{"scope":"{scope}"}}"#));
        let ManageReply::Data { data, truncated: false } = ManageReply::<Vec<Service>>::decode(&body).unwrap() else {
            panic!()
        };
        let units = data.iter().map(|row| &*row.unit).collect::<Vec<_>>();
        assert_eq!(
            units,
            if scope == "system" {
                ["off.service", "removed.service", name]
            } else {
                ["off.service", name, "removed.service"]
            }
        );
        let row = data.iter().find(|row| row.unit == name).unwrap();
        assert_eq!(row.scope, if scope == "system" { Scope::System } else { Scope::User });
        assert_eq!(
            (&*row.active, &*row.sub, &*row.unit_file_state, &*row.description),
            ("active", "running", "enabled", "A long description")
        );
        assert!(data.iter().any(|row| row.unit == "off.service" && row.unit_file_state == "disabled"));
    }
}

#[test]
fn user_scope_unavailable_without_runtime_dir() {
    let f = Fixture::new();
    fs::remove_dir(f.dir.path().join("run/user/12345")).unwrap();
    fake(&f.dir, "systemctl", "exit 0");
    fake(&f.dir, "journalctl", "exit 0");
    for (name, json) in [
        ("manage.service_list", r#"{"scope":"user"}"#),
        ("manage.journal_query", r#"{"filter":{"scope":"user"}}"#),
    ] {
        assert_eq!(error(&f.ask(name, json)).word(), "user_unavailable");
    }
}

#[test]
fn service_actions_map_to_systemctl_args() {
    let f = Fixture::new();
    fake(&f.dir, "systemctl", r#"printf '%s\n' "$@" > "$PATH/args""#);
    for action in ["start", "stop", "restart", "reload", "enable", "disable"] {
        let body = f.ask(
            "manage.service_action",
            &format!(r#"{{"scope":"system","unit":"ssh.service","action":"{action}"}}"#),
        );
        assert_eq!(body, br#"{"data":null,"truncated":false}"#);
        assert_eq!(f.args(), format!("--no-pager\n{action}\n--\nssh.service\n"));
    }
    f.ask("manage.service_action", r#"{"scope":"user","unit":"app.service","action":"start"}"#);
    assert_eq!(f.args(), "--no-pager\n--user\nstart\n--\napp.service\n");
    fake(&f.dir, "systemctl", "echo 'Permission denied' >&2; exit 1");
    let body = f.ask("manage.service_action", r#"{"scope":"system","unit":"ssh.service","action":"stop"}"#);
    assert!(matches!(error(&body), ManageError::Failed {message} if message == "Permission denied\n"));
}

#[test]
fn service_detail_includes_process_and_last_hundred_lines() {
    let f = Fixture::new();
    fs::create_dir(f.dir.path().join("proc/1184")).unwrap();
    fs::write(f.dir.path().join("proc/1184/cmdline"), b"nginx\0-g\0daemon on;\0").unwrap();
    fake(
        &f.dir,
        "systemctl",
        "[ \"$TZ\" = UTC ] || exit 1; printf 'ActiveState=active\nSubState=running\nMainPID=1184\nMemoryCurrent=1024\nActiveEnterTimestamp=Sun 2026-11-29 14:00:00 UTC\nFragmentPath=/etc/systemd/system/nginx.service\nUnitFileState=enabled\nDescription=Web\n'",
    );
    fake(
        &f.dir,
        "journalctl",
        r#"printf '%s\n' "$@" > "$PATH/args"
i=101
while [ "$i" -gt 0 ]; do
  printf '{"__CURSOR":"c%d","MESSAGE":"line %d"}\n' "$i" "$i"
  i=$((i-1))
done"#,
    );
    let body = f.ask("manage.service_detail", r#"{"scope":"system","unit":"nginx.service"}"#);
    let ManageReply::Data { data, .. } = ManageReply::<ServiceDetail>::decode(&body).unwrap() else {
        panic!()
    };
    assert_eq!((&*data.service.active, &*data.service.sub), ("active", "running"));
    assert_eq!(data.main_pid, Some(1184));
    assert_eq!(data.command, "nginx -g daemon on;");
    assert_eq!(data.started, "Sun 2026-11-29 14:00:00 UTC");
    assert_eq!(data.memory, Some(1024));
    assert_eq!(data.fragment_path, "/etc/systemd/system/nginx.service");
    assert!(f.args().lines().any(|arg| arg == "--unit=nginx.service"));
    assert_eq!(data.recent.len(), 100);
    assert_eq!(data.recent[0].message, "line 2");
    assert_eq!(data.recent[99].message, "line 101");
    fake(&f.dir, "systemctl", "printf 'LoadState=not-found\nActiveState=active\nMainPID=1184\n'");
    let body = f.ask("manage.service_detail", r#"{"scope":"system","unit":"removed.service"}"#);
    let ManageReply::Data { data, .. } = ManageReply::<ServiceDetail>::decode(&body).unwrap() else {
        panic!()
    };
    assert_eq!(data.main_pid, Some(1184));
    fake(&f.dir, "systemctl", "printf 'LoadState=not-found\nActiveState=inactive\n'");
    assert_eq!(
        error(&f.ask("manage.service_detail", r#"{"scope":"system","unit":"ghost.service"}"#)),
        ManageError::NotFound
    );
}

#[test]
fn journal_query_builds_args_and_caps() {
    let f = Fixture::new();
    fake(
        &f.dir,
        "journalctl",
        r#"printf '%s\n' "$@" > "$PATH/args"
/bin/cat "$PATH/rows""#,
    );
    let rows = f.dir.path().join("rows");
    let line = |i: usize| {
        format!(r#"{{"__CURSOR":"c{i}","PRIORITY":"3","MESSAGE":"line {i}","__REALTIME_TIMESTAMP":"10000000","SYSLOG_IDENTIFIER":"web","_PID":"42"}}"#) + "\n"
    };
    fs::write(
        &rows,
        r#"{"__CURSOR":"b","MESSAGE":[104,255]}
{"__CURSOR":"a","MESSAGE":["one",[116,119,111]]}
"#,
    )
    .unwrap();
    let body = f.ask("manage.journal_query", r#"{"filter":{"scope":"system"}}"#);
    let ManageReply::Data { data, truncated: false } = ManageReply::<JournalPage>::decode(&body).unwrap() else {
        panic!("every row must be readable")
    };
    assert_eq!(data.entries.iter().map(|e| e.message.as_str()).collect::<Vec<_>>(), ["one\ntwo", "h\u{fffd}"]);
    fs::write(&rows, (0..=1000).rev().map(line).collect::<String>()).unwrap();
    let body = f.ask(
        "manage.journal_query",
        r#"{"filter":{"scope":"system","unit":"web.service","priority":3,"since":10,"until":99,"keyword":"a.b"}}"#,
    );
    let ManageReply::Data { data, truncated: true } = ManageReply::<JournalPage>::decode(&body).unwrap() else {
        panic!()
    };
    assert_eq!(data.entries.len(), 1000);
    assert_eq!(data.cursor.as_deref(), Some("c1"));
    assert_eq!(data.entries[0].message, "line 1");
    assert_eq!(data.entries[999].priority, Some(3));
    for arg in [
        "--unit=web.service",
        "--priority=3",
        "--since=@10",
        "--until=@99",
        r"--grep=a\.b",
        "--reverse",
        "--no-pager",
        "--output=json",
    ] {
        assert!(f.args().lines().any(|a| a == arg), "{arg}");
    }
    fs::write(&rows, line(1) + &line(0) + &line(9).replace("10000000", "9999999")).unwrap();
    let body = f.ask(
        "manage.journal_query",
        r#"{"filter":{"scope":"system","unit":"web.service","priority":3,"since":10,"until":99,"keyword":"a.b"},"cursor":"c1"}"#,
    );
    assert!(f.args().contains("--cursor=c1"));
    assert!(!f.args().contains("--since"));
    let ManageReply::Data { data, .. } = ManageReply::<JournalPage>::decode(&body).unwrap() else {
        panic!()
    };
    assert_eq!(data.entries.len(), 1);
    assert_eq!(data.entries[0].message, "line 0");
    assert_eq!(data.cursor, None);
    fs::write(&rows, format!("{{\"__CURSOR\":\"c\",\"MESSAGE\":\"{}\"}}\n", "x".repeat(600_000)).repeat(2)).unwrap();
    let body = f.ask("manage.journal_query", r#"{"filter":{"scope":"system"}}"#);
    assert!(body.len() <= 1_048_576);
    let ManageReply::Data { data, truncated: true } = ManageReply::<JournalPage>::decode(&body).unwrap() else {
        panic!()
    };
    assert_eq!(data.entries.len(), 1);
    assert_eq!(
        error(&f.ask("manage.journal_query", r#"{"filter":{"scope":"system","unit":"--bad.service"}}"#)),
        ManageError::Invalid
    );
}

#[test]
fn log_files_listed_under_var_log_only() {
    let f = Fixture::new();
    fs::create_dir_all(f.logs.join("nginx/sub")).unwrap();
    for path in ["messages", "nginx/web.log", "nginx/sub/skip", "old.gz", "private"] {
        fs::write(f.logs.join(path), b"hello").unwrap();
    }
    fs::set_permissions(f.logs.join("private"), fs::Permissions::from_mode(0o000)).unwrap();
    symlink(f.dir.path(), f.logs.join("escape")).unwrap();
    let body = f.ask("manage.log_list", "");
    let ManageReply::Data { data, .. } = ManageReply::<Vec<LogFile>>::decode(&body).unwrap() else {
        panic!()
    };
    assert_eq!(data.len(), 4);
    assert!(data.iter().all(|item| item.size == 5 && item.modified > 0));
    assert!(data.iter().any(|item| item.path == "old.gz" && item.compressed));
    assert!(
        data.iter()
            .any(|item| item.path == "private" && item.readable == fs::File::open(f.logs.join("private")).is_ok())
    );
    assert_eq!(error(&f.ask("manage.log_read", r#"{"path":"old.gz","length":10}"#)), ManageError::Invalid);
}

#[test]
fn log_read_rejects_symlink_escape_and_dotdot() {
    let f = Fixture::new();
    fs::write(f.dir.path().join("outside"), "forbidden").unwrap();
    symlink("../outside", f.logs.join("escape")).unwrap();
    symlink("..", f.logs.join("dir")).unwrap();
    fs::write(f.logs.join("inside"), "allowed").unwrap();
    symlink("inside", f.logs.join("link")).unwrap();
    for path in [
        "escape",
        "dir/outside",
        "../outside",
        "/outside",
        "/var/log/messages",
        "inside/../inside",
        "--x",
        "a/b/c",
        "",
    ] {
        let body = f.ask("manage.log_read", &format!(r#"{{"path":"{path}","length":10}}"#));
        assert_eq!(error(&body), ManageError::Invalid, "{path}");
    }
    assert!(
        matches!(ManageReply::<LogRange>::decode(&f.ask("manage.log_read", r#"{"path":"link","length":10}"#)),Ok(ManageReply::Data{data,..}) if data.bytes==b"allowed")
    );
}

#[test]
fn log_read_range_capped_256k() {
    let f = Fixture::new();
    fs::write(f.logs.join("messages"), [b"abc".as_slice(), &vec![b'x'; 300_000], b"end"].concat()).unwrap();
    let body = f.ask("manage.log_read", r#"{"path":"messages","offset":2,"length":300000}"#);
    let ManageReply::Data { data, truncated: true } = ManageReply::<LogRange>::decode(&body).unwrap() else {
        panic!()
    };
    assert_eq!((data.offset, data.bytes.len(), data.bytes[0]), (2, 262144, b'c'));
    let body = f.ask("manage.log_read", r#"{"path":"messages","length":3}"#);
    let ManageReply::Data { data, .. } = ManageReply::<LogRange>::decode(&body).unwrap() else {
        panic!()
    };
    assert_eq!(data.bytes, b"end");
}

#[test]
fn log_search_finds_lines() {
    let f = Fixture::new();
    fs::write(f.logs.join("messages"), format!("{}\nneedle one\nother\nneedle two", "x".repeat(262140))).unwrap();
    let body = f.ask("manage.log_search", r#"{"path":"messages","keyword":"needle"}"#);
    let ManageReply::Data { data, .. } = ManageReply::<Vec<String>>::decode(&body).unwrap() else {
        panic!()
    };
    assert_eq!(data, ["needle one", "needle two"]);
}

#[test]
fn follow_streams_chunks_and_ends() {
    let f = Fixture::new();
    fake(
        &f.dir,
        "journalctl",
        r#"printf '%s\n' "$@" > "$PATH/args"
echo '{"__CURSOR":"a","MESSAGE":"first"}'
echo '{"__CURSOR":"b","MESSAGE":"second"}'"#,
    );
    let mut stream = f.stream(
        "manage.journal_follow",
        r#"{"filter":{"scope":"system","since":1,"until":2,"unit":"ssh.service","priority":3,"keyword":"test"}}"#,
    );
    for expected in ["first", "second"] {
        let body = frame(&mut stream);
        let ManageReply::Data { data, .. } = ManageReply::<JournalPage>::decode(&body).unwrap() else {
            panic!()
        };
        assert_eq!(data.entries[0].message, expected);
    }
    assert!(frame(&mut stream).is_empty());
    for arg in ["--follow", "--lines=0", "--system", "--unit=ssh.service", "--priority=3", "--grep=test"] {
        assert!(f.args().contains(arg), "{arg}");
    }
    assert!(!f.args().contains("--since") && !f.args().contains("--until"));
}

#[test]
fn readable_file_follow_only_sends_new_bytes() {
    let f = Fixture::new();
    let path = f.logs.join("messages");
    fs::write(&path, b"old\n").unwrap();
    let mut stream = f.stream("manage.log_follow", r#"{"path":"messages"}"#);
    let mut file = fs::OpenOptions::new().append(true).open(&path).unwrap();
    let until = Instant::now() + Duration::from_secs(3);
    stream.get_ref().set_nonblocking(true).unwrap();
    loop {
        assert!(Instant::now() < until);
        file.write_all(b"new\n").unwrap();
        std::thread::sleep(Duration::from_millis(40));
        if stream.fill_buf().is_ok() {
            break;
        }
    }
    stream.get_ref().set_nonblocking(false).unwrap();
    let ManageReply::Data { data, .. } = ManageReply::<LogRange>::decode(&frame(&mut stream)).unwrap() else {
        panic!()
    };
    assert!(data.offset >= 4 && data.bytes.starts_with(b"new\n"));
}

#[test]
fn journal_follow_reaps_the_group_on_disconnect() {
    let f = Fixture::new();
    fake(
        &f.dir,
        "journalctl",
        r#"/bin/sleep 20 &
echo "$$ $!" > "$PATH/pids"
echo '{"__CURSOR":"c","MESSAGE":"ready"}'
wait"#,
    );
    let mut stream = f.stream("manage.journal_follow", r#"{"filter":{"scope":"system"}}"#);
    assert!(!frame(&mut stream).is_empty());
    drop(stream);
    crate::exec::tests::assert_gone(&f.dir);
}

#[test]
fn follow_stops_without_heartbeat() {
    let f = Fixture::with_limits(crate::Limits {
        heartbeat: Duration::from_secs(3),
        ..crate::LIMITS
    });
    fake(
        &f.dir,
        "journalctl",
        r#"/bin/sleep 20 &
echo "$$ $!" > "$PATH/pids"
wait"#,
    );
    let mut stream = f.stream("manage.journal_follow", r#"{"filter":{"scope":"system"}}"#);
    assert_eq!(error(&frame(&mut stream)), ManageError::Timeout);
    assert!(frame(&mut stream).is_empty());
    crate::exec::tests::assert_gone(&f.dir);
}

mod apply;
mod certs;
mod cron;
mod firewall;
mod sites;

#[test]
fn journal_failure_includes_service_detail() {
    let f = Fixture::new();
    fake(&f.dir, "systemctl", "echo ActiveState=active");
    fake(&f.dir, "journalctl", r#"echo "$*" > "$PATH/args"; echo 'insufficient permissions' >&2; exit 1"#);
    let detail = f.ask("manage.service_detail", r#"{"scope":"system","unit":"nginx.service"}"#);
    let text = String::from_utf8(detail).unwrap();
    assert!(text.contains("insufficient permissions") && text.contains("active"));
    assert!(f.args().contains("--system"));
    for op in ["manage.journal_query", "manage.journal_follow"] {
        assert!(matches!(error(&f.ask(op, r#"{"filter":{"scope":"system"}}"#)), ManageError::Failed { .. }));
    }
}

#[test]
fn journal_empty_grep_is_not_a_failure() {
    let f = Fixture::new();
    let query = r#"{"filter":{"scope":"system","keyword":"missing"}}"#;
    fake(&f.dir, "journalctl", "exit 1");
    assert!(matches!(ManageReply::<JournalPage>::decode(&f.ask("manage.journal_query", query)),Ok(ManageReply::Data{data,..}) if data.entries.is_empty()));
    assert!(matches!(
        error(&f.ask("manage.journal_query", r#"{"filter":{"scope":"system"}}"#)),
        ManageError::Failed { .. }
    ));
    fake(&f.dir, "journalctl", "echo diagnostic >&2; exit 1");
    assert!(matches!(error(&f.ask("manage.journal_query", query)), ManageError::Failed { .. }));
}

#[test]
fn stop_reaps_idle_follow_before_exit() {
    let f = Fixture::new();
    fake(
        &f.dir,
        "journalctl",
        r#"/bin/sleep 20 &
echo "$$ $!" > "$PATH/pids"
echo '{"__CURSOR":"c","MESSAGE":"ready"}'
wait"#,
    );
    let mut follow = f.stream("manage.journal_follow", r#"{"filter":{"scope":"system"}}"#);
    assert!(!frame(&mut follow).is_empty());
    let (mut client, agent) = UnixStream::pair().unwrap();
    client.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    admit(&f.server, agent);
    client.write_all(b"agent.stop 0\n").unwrap();
    let mut answer = String::new();
    client.read_to_string(&mut answer).unwrap();
    assert_eq!(answer, "ok 0\n");
    let (mut rejected, server) = UnixStream::pair().unwrap();
    rejected.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
    admit(&f.server, server);
    assert_eq!(rejected.read(&mut [0; 1]).unwrap(), 0);
    crate::exec::tests::assert_gone(&f.dir);
}

#[test]
fn logs_in_directories_others_can_write_are_read() {
    let f = Fixture::new();
    let dir = f.logs.join("postgresql");
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("main.log"), "ready").unwrap();
    fs::set_permissions(&f.logs, fs::Permissions::from_mode(0o775)).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o1777)).unwrap();
    let body = f.ask("manage.log_read", r#"{"path":"postgresql/main.log","length":10}"#);
    assert!(matches!(ManageReply::<LogRange>::decode(&body), Ok(ManageReply::Data { data, .. }) if data.bytes == b"ready"));
}

#[test]
fn log_read_opens_hard_links_but_no_fifo() {
    let f = Fixture::new();
    fs::write(f.logs.join("access.1766620800"), "line").unwrap();
    fs::hard_link(f.logs.join("access.1766620800"), f.logs.join("access")).unwrap();
    let body = f.ask("manage.log_read", r#"{"path":"access","length":10}"#);
    assert!(matches!(ManageReply::<LogRange>::decode(&body), Ok(ManageReply::Data { data, .. }) if data.bytes == b"line"));
    let fifo = std::ffi::CString::new(f.logs.join("fifo").as_os_str().as_encoded_bytes()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
    assert_eq!(error(&f.ask("manage.log_read", r#"{"path":"fifo","length":10}"#)), ManageError::Invalid);
}

#[test]
fn file_follow_reports_gap_before_more_output() {
    let f = Fixture::with_limits(crate::Limits {
        heartbeat: Duration::from_millis(500),
        ..crate::LIMITS
    });
    fs::write(f.logs.join("messages"), "more").unwrap();
    let mut stream = f.stream("manage.log_follow", r#"{"path":"messages","offset":2}"#);
    assert!(matches!(ManageReply::<LogRange>::decode(&frame(&mut stream)),Ok(ManageReply::Data{data,..}) if data.offset==4 && data.bytes.is_empty()));
    let mut stream = f.stream("manage.log_follow", r#"{"path":"messages","offset":4,"identity":"old"}"#);
    assert!(matches!(ManageReply::<LogRange>::decode(&frame(&mut stream)),Ok(ManageReply::Data{data,..}) if data.bytes.is_empty()));
}

mod issue;
mod nginx_include;
mod nginx_repo;
mod packages;
mod plugin_calls;
mod plugin_faults;
mod plugin_packages;
mod plugin_source;
mod plugin_tasks;
mod plugins;
mod repository;
mod security;
mod tunnel;
mod wireguard;

impl Fixture {
    fn start_stats(&mut self) -> PathBuf {
        let layout = crate::Layout { root: self.dir.path().into() };
        let manager = &mut Arc::get_mut(&mut self.server).unwrap().manager;
        manager.stats_handle = Some(Arc::new(stats::start(&layout, manager).unwrap()));
        layout.root.join("run/rokan-agent/stats.sock")
    }

    fn stop_stats(&self) {
        let manager = &self.server.manager;
        manager.limits.stopping.store(true, std::sync::atomic::Ordering::Release);
        manager.stats_handle.as_ref().unwrap().flush();
    }
}
