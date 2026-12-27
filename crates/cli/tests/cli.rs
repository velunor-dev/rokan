//! Run the CLI against one in-process Unix listener per request. Short relative
//! paths fit sockaddr_un even in a deeply nested checkout. No inherited Rokan settings.

use std::fs;
use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use rokan_tools_proto::{
    CHUNK, Candidate, Entry,
    ErrorCode::*,
    Reply, Request, ToolError,
    ToolName::{self, *},
    tools,
};
use serde_json::{Value, json};

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = PathBuf::from(format!("../../target/cli-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_rokan"));
        command
            .args(args)
            .env_clear()
            .env("HOME", &self.0)
            .env("ROKAN_SOCKET", self.0.join("test.sock"));
        command
    }

    fn connect(&self, args: &[&str], input: &[u8], default_path: bool) -> (Child, UnixStream, Request) {
        let path = if default_path {
            self.0.join(match (cfg!(target_os = "macos"), cfg!(debug_assertions)) {
                (true, true) => "Library/Application Support/Rokan Dev/tools.sock",
                (true, false) => "Library/Application Support/Rokan/tools.sock",
                (false, true) => ".local/share/rokan-dev/tools.sock",
                (false, false) => ".local/share/rokan/tools.sock",
            })
        } else {
            self.0.join("test.sock")
        };
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let listener = UnixListener::bind(&path).unwrap();
        listener.set_nonblocking(true).unwrap();
        let mut command = self.command(args);
        if default_path {
            command.env_remove("ROKAN_SOCKET");
        }
        let key = format!("test-{}", self.0.display());
        let mut child = command
            .env("ROKAN_KEY", &key)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        if !input.is_empty() {
            child.stdin.take().unwrap().write_all(input).unwrap();
        }
        let start = Instant::now();
        let socket = loop {
            match listener.accept() {
                Ok((socket, _)) => break socket,
                Err(e) if e.kind() == ErrorKind::WouldBlock => {
                    if let Some(status) = child.try_wait().unwrap() {
                        panic!("CLI exited before connecting: {status}");
                    }
                    assert!(start.elapsed() < Duration::from_secs(5));
                    std::thread::sleep(Duration::from_millis(2));
                }
                Err(e) => panic!("{e}"),
            }
        };
        socket.set_nonblocking(false).unwrap();
        socket.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut line = String::new();
        BufReader::new(&socket).read_line(&mut line).unwrap();
        assert!(line.ends_with('\n'));
        let request: Request = serde_json::from_str(&line).unwrap();
        assert!(request.key == key);
        (child, socket, request)
    }

    fn serve(&self, args: &[&str], input: &[u8], reply: &[u8], default_path: bool) -> (Request, Output) {
        let (mut child, mut socket, request) = self.connect(args, input, default_path);
        drop(child.stdin.take());
        let output = std::thread::scope(|scope| {
            scope.spawn(move || socket.write_all(reply).unwrap());
            finished(child, &request)
        });
        (request, output)
    }

    fn exchange(&self, args: &[&str], input: &[u8], reply: Reply) -> (Request, Output) {
        self.serve(args, input, &line(&reply), false)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn finished(child: Child, request: &Request) -> Output {
    let output = child.wait_with_output().unwrap();
    assert!(!String::from_utf8_lossy(&output.stderr).contains(&request.key));
    assert!(!String::from_utf8_lossy(&output.stdout).contains(&request.key));
    output
}

fn line(reply: &Reply) -> Vec<u8> {
    let mut bytes = serde_json::to_vec(reply).unwrap();
    bytes.push(b'\n');
    bytes
}

fn failure(code: rokan_tools_proto::ErrorCode) -> Reply {
    Reply::Error(ToolError {
        code,
        message: "failure".into(),
        candidates: vec![],
    })
}

fn file(content: &[u8], result: &Reply) -> Vec<u8> {
    let mut bytes = line(&Reply::Ok(json!({"size":content.len()})));
    for chunk in content.chunks(CHUNK) {
        bytes.extend((chunk.len() as u32).to_be_bytes());
        bytes.extend(chunk);
    }
    bytes.extend([0; 4]);
    bytes.extend(line(result));
    bytes
}

fn chunk(reader: &mut impl Read) -> Vec<u8> {
    let mut size = [0; 4];
    reader.read_exact(&mut size).unwrap();
    let mut content = vec![0; u32::from_be_bytes(size) as usize];
    assert!(content.len() <= CHUNK);
    reader.read_exact(&mut content).unwrap();
    content
}

fn run(args: &[&str], result: Value) -> (Request, Output) {
    Fixture::new().exchange(args, b"", Reply::Ok(result))
}

fn execution(status: Value) -> Value {
    json!({"exit_code":status,"stdout":"out\n","stderr":"err","stdout_truncated":false,"stderr_truncated":false})
}

#[test]
fn parses_every_subcommand() {
    let cases: &[(&[&str], ToolName, Value, Value)] = &[
        (&["hosts"], Hosts, json!({}), json!([])),
        (&["stats", "web"], Stats, json!({"connection":"web"}), json!({"uptime":123,"load":[1,2,3]})),
        (&["ls", r"pc:C:\a"], Ls, json!({"connection":"pc","path":r"C:\a"}), json!([])),
        (&["ls", "web:/tmp"], Ls, json!({"connection":"web","path":"/tmp"}), json!([])),
        (
            &["cat", "web:/a", "--json"],
            Cat,
            json!({"connection":"web","path":"/a"}),
            json!({"content":"text","encoding":"text","truncated":false}),
        ),
        (&["services", "web"], Services, json!({"connection":"web"}), json!([])),
        (
            &["logs", "web", "a.service", "-n", "5000"],
            ServiceLogs,
            json!({"connection":"web","unit":"a.service","lines":5000}),
            json!({"text":"one","truncated":false}),
        ),
        (&["docker", "ps", "web"], Containers, json!({"connection":"web"}), json!([])),
        (
            &["docker", "logs", "web", "api", "-n", "1"],
            ContainerLogs,
            json!({"connection":"web","container":"api","lines":1}),
            json!({"text":"log","truncated":false}),
        ),
        (
            &["exec", "web", "--timeout", "600", "--", "printf", "two words", "--json"],
            Exec,
            json!({"connection":"web","command":"printf two words --json","timeout_secs":600}),
            execution(json!(0)),
        ),
    ];
    for (argv, tool, args, result) in cases {
        let (request, output) = run(argv, result.clone());
        assert_eq!(request.tool, *tool);
        assert_eq!(&request.args, args);
        assert_eq!(output.status.code(), Some(0), "{argv:?}");
    }
}

#[test]
fn host_path_splits_on_first_colon() {
    let (request, _) = run(&["ls", "my host:relative:a:b"], json!([]));
    assert_eq!(request.args, json!({"connection":"my host","path":"relative:a:b"}));
}

#[test]
fn secrets_prints_table_and_json() {
    let rows = json!([{"name":"cloud","platform":"aws","vars":["USER_ID","TOKEN"],"note":"test note"}]);
    let (request, out) = run(&["secrets"], rows.clone());
    assert_eq!(request.tool, Secrets);
    assert_eq!(request.args, json!({}));
    assert!(out.status.success());
    let table = String::from_utf8(out.stdout).unwrap();
    let mut lines = table.lines();
    assert_eq!(lines.next().unwrap().split_whitespace().collect::<Vec<_>>(), ["NAME", "PLATFORM", "VARS"]);
    let row = lines.next().unwrap();
    assert!(row.contains("cloud") && row.contains("aws") && row.contains("USER_ID, TOKEN"));
    assert!(!table.contains("test note"));
    let (_, out) = run(&["secrets", "--json"], rows.clone());
    assert!(out.status.success());
    assert_eq!(serde_json::from_slice::<Value>(&out.stdout).unwrap(), rows);
}

#[test]
fn run_injects_vars_and_passes_exit_code() {
    let (_, out) = run(
        &["run", "a", "--", "sh", "-c", r#"test "$X" = v && exit 7"#],
        json!({"vars":[{"name":"X","value":"v"}]}),
    );
    assert_eq!(out.status.code(), Some(7));
    assert!(out.stdout.is_empty() && out.stderr.is_empty());
}

#[test]
fn run_strips_rokan_key_from_child() {
    for vars in [json!([]), json!([{"name":"ROKAN_KEY","value":"injected"}])] {
        let (_, out) = run(
            &["run", "a", "--", "sh", "-c", r#"test -z "${ROKAN_KEY+x}" && test -n "$HOME""#],
            json!({"vars":vars}),
        );
        assert!(out.status.success());
        assert!(out.stdout.is_empty() && out.stderr.is_empty());
    }
}

#[test]
fn run_conflicting_var_names_exit_64() {
    let (_, out) = run(
        &["run", "a,b", "--", "sh", "-c", "exit 9"],
        json!({"vars":[{"name":"X","value":"first-marker"},{"name":"X","value":"second-marker"}]}),
    );
    assert_eq!(out.status.code(), Some(64));
    assert!(out.stdout.is_empty());
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert!(!stderr.is_empty() && !stderr.contains("marker"));
}

#[test]
fn run_missing_program_exit_127() {
    let (_, out) = run(
        &["run", "a", "--", "./no-such-program"],
        json!({"vars":[{"name":"X","value":"private-marker"}]}),
    );
    assert_eq!(out.status.code(), Some(127));
    assert!(out.stdout.is_empty() && !String::from_utf8_lossy(&out.stderr).contains("private-marker"));
}

#[test]
fn run_signal_exit_128_plus_signal() {
    let (_, out) = run(&["run", "a", "--", "sh", "-c", "kill -TERM $$"], json!({"vars":[]}));
    assert_eq!(out.status.code(), Some(143));
}

#[test]
fn run_sends_command_for_audit() {
    let script = r#"read line && test "$1" = "two words" && test "$2" = --json && echo "$line" && echo err >&2"#;
    let (request, out) = Fixture::new().exchange(
        &["run", "a,b", "--", "sh", "-c", script, "sh", "two words", "--json"],
        b"input\n",
        Reply::Ok(json!({"vars":[]})),
    );
    assert_eq!(request.tool, SecretEnv);
    assert_eq!(request.args, json!({"names":["a","b"],"command":format!("sh -c {script} sh two words --json")}));
    assert!(out.status.success());
    assert_eq!(out.stdout, b"input\n");
    assert_eq!(out.stderr, b"err\n");
}

#[test]
fn run_rejects_json_flag() {
    let f = Fixture::new();
    for argv in [["--json", "run", "a", "--", "true"], ["run", "a", "--json", "--", "true"]] {
        let out = f.command(&argv).env("ROKAN_KEY", "example").output().unwrap();
        assert_eq!(out.status.code(), Some(64));
        assert!(out.stdout.is_empty());
    }
}

#[test]
fn run_rejects_invalid_vars_without_printing_or_starting_child() {
    for bad in [
        json!({"name":"X=Y","value":"private-marker"}),
        json!({"name":"Y","value":"private-marker\u{0}"}),
        json!({"name":"Y"}),
    ] {
        let (_, out) = run(
            &["run", "a", "--", "sh", "-c", "exit 9"],
            json!({"vars":[bad,{"name":"Z","value":"private-marker"}]}),
        );
        assert_eq!(out.status.code(), Some(71));
        assert!(out.stdout.is_empty() && !String::from_utf8_lossy(&out.stderr).contains("private-marker"));
    }
}

#[test]
fn run_propagates_tool_errors_without_starting_child() {
    for (code, expected) in [(Locked, 66), (Denied, 68)] {
        let (_, out) = Fixture::new().exchange(
            &["run", "a", "--", "sh", "-c", "exit 9"],
            b"",
            Reply::Error(ToolError {
                code,
                message: "failure".into(),
                candidates: vec![],
            }),
        );
        assert_eq!(out.status.code(), Some(expected));
        assert!(out.stdout.is_empty());
    }
}

#[test]
fn exec_secrets_flag_splits_names() {
    let (request, out) = run(&["exec", "web", "--secrets", "a,b", "--", "test"], execution(json!(0)));
    assert!(out.status.success());
    assert_eq!(request.tool, Exec);
    assert_eq!(request.args, json!({"connection":"web","command":"test","secrets":["a","b"]}));
    let (request, _) = run(&["exec", "web", "--timeout", "12", "--secrets", "a,b", "--", "test"], execution(json!(0)));
    assert_eq!(request.args, json!({"connection":"web","command":"test","secrets":["a","b"],"timeout_secs":12}));
}

#[test]
fn exit_code_per_error() {
    let cases = [
        (InvalidArguments, 64),
        (Unavailable, 71),
        (Locked, 66),
        (InvalidKey, 67),
        (Denied, 68),
        (Timeout, 69),
        (RemoteStateUnknown, 70),
        (UnknownConnection, 71),
        (AmbiguousConnection, 71),
        (NeedsInteractiveLogin, 71),
        (HostKeyUntrusted, 71),
        (Cancelled, 71),
        (TooLarge, 71),
        (Busy, 71),
        (RemoteError, 71),
        (Unsupported, 71),
        (NeedsAgent, 71),
        (Internal, 71),
    ];
    for (code, status) in cases {
        let candidates = if code == AmbiguousConnection {
            vec![Candidate {
                id: "id-one".into(),
                name: "web".into(),
            }]
        } else {
            vec![]
        };
        let (_, output) = Fixture::new().exchange(
            &["stats", "web"],
            b"",
            Reply::Error(ToolError {
                code,
                message: "failure".into(),
                candidates,
            }),
        );
        assert_eq!(output.status.code(), Some(status), "{code:?}");
        assert!(output.stdout.is_empty());
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(stderr.contains("failure"));
        if code == AmbiguousConnection {
            assert!(stderr.contains("id-one") && stderr.contains("web"));
        }
    }
}

#[test]
fn exec_returns_remote_exit_code() {
    for (remote, expected) in [(json!(23), 23), (json!(0), 0), (Value::Null, 71)] {
        let (_, out) = run(&["exec", "web", "--", "test"], execution(remote));
        assert_eq!(out.status.code(), Some(expected));
        assert_eq!(out.stdout, b"out\n");
        assert_eq!(out.stderr, b"err");
    }
}

#[test]
fn a_job_can_be_read_without_waiting() {
    let (request, _) = run(
        &["job", "k3f9a2", "--wait", "0"],
        json!({"job":"k3f9a2","state":"running","exit_code":null,"output":"","next":0,"missed":0,"more":false}),
    );
    assert_eq!(request.args, json!({"job":"k3f9a2","wait_secs":0}));
}

#[test]
fn job_exit_codes() {
    let job = |state: &str, code: Value| json!({"job":"k3f9a2","state":state,"exit_code":code,"output":"out","next":3,"missed":0,"more":false});
    for (state, code, exit) in [
        ("running", Value::Null, 75),
        ("exited", json!(3), 3),
        ("exited", json!(0), 0),
        ("exited", Value::Null, 71),
        ("stopped", Value::Null, 71),
        ("lost", Value::Null, 71),
    ] {
        let (request, output) = run(&["job", "k3f9a2", "--after", "0", "--wait", "45", "--stop"], job(state, code.clone()));
        assert_eq!(request.tool, Job);
        assert_eq!(request.args, json!({"job":"k3f9a2","after":0,"wait_secs":45,"stop":true}));
        assert_eq!((output.status.code(), &output.stdout[..]), (Some(exit), &b"out"[..]), "{state}");
        assert_eq!(String::from_utf8(output.stderr).unwrap(), format!("rokan: {state}, next 3.\n"));
        let (_, output) = run(&["job", "k3f9a2", "--json"], job(state, code));
        assert_eq!(output.status.code(), Some(exit));
    }
    let mut last = job("stopped", Value::Null);
    (last["missed"], last["more"], last["note"]) = (json!(5), json!(true), json!("the command may still be running"));
    let (_, output) = run(&["job", "k3f9a2"], last);
    let told = "rokan: 5 bytes before this were dropped.\nrokan: stopped, next 3, more to read.\nrokan: the command may still be running.\n";
    assert_eq!(String::from_utf8(output.stderr).unwrap(), told);

    let started = json!({"job":"k3f9a2","state":"running"});
    let (request, output) = run(&["exec", "web", "--background", "--", "make", "all"], started);
    assert_eq!(request.args, json!({"connection":"web","command":"make all","background":true}));
    assert_eq!((output.status.code(), &output.stdout[..]), (Some(0), &b"k3f9a2\n"[..]));
    let (request, output) = run(&["job"], json!([{"job":"k3f9a2","state":"lost","exit_code":null,"connection":"id"}]));
    assert_eq!((request.args, output.status.code()), (json!({}), Some(0)));
    assert!(String::from_utf8(output.stdout).unwrap().ends_with("k3f9a2  lost   -          id\n"));
}

#[test]
fn missing_key_and_socket_messages() {
    let f = Fixture::new();
    let output = f.command(&["hosts"]).output().unwrap();
    assert_eq!(output.status.code(), Some(64));
    let message = String::from_utf8(output.stderr).unwrap();
    assert!(message.contains("ROKAN_KEY") && message.contains("AI"));
    let output = f.command(&["hosts"]).env("ROKAN_KEY", "example").output().unwrap();
    assert_eq!(output.status.code(), Some(65));
    let message = String::from_utf8(output.stderr).unwrap();
    assert!(message.contains("Rokan") && message.contains("command-line"));
}

#[test]
fn json_flag_prints_raw_reply() {
    let value = execution(json!(17));
    let (_, output) = run(&["--json", "exec", "web", "--", "test"], value.clone());
    assert_eq!(output.status.code(), Some(17));
    assert_eq!(serde_json::from_slice::<Value>(&output.stdout).unwrap(), value);
    assert!(output.stderr.is_empty());
}

#[test]
fn help_and_version_are_local() {
    let f = Fixture::new();
    let help = f.command(&["--help"]).output().unwrap();
    assert!(help.status.success());
    let help = String::from_utf8(help.stdout).unwrap();
    assert!(help.contains("rokan run ") && !help.contains("secret_env"));
    for info in tools() {
        if let Some(cli) = &info.cli {
            assert_eq!(help.contains(cli.usage), info.entry == Entry::Both);
            assert_eq!(help.contains(cli.description), info.entry == Entry::Both);
        }
    }
    let version = f.command(&["--version"]).output().unwrap();
    assert!(version.status.success());
    assert!(String::from_utf8(version.stdout).unwrap().starts_with("rokan "));
}

#[test]
fn invalid_syntax_fails_before_connecting() {
    let f = Fixture::new();
    for argv in [
        &["hosts", "extra"][..],
        &["logs", "web", ""],
        &["stats", ""],
        &["ls", "web"],
        &["cat", ":x"],
        &["put", "-", "web:"],
        &["exec", "web", "test"],
        &["exec", "web", "--"],
        &["exec", "web", "--timeout", "601", "--", "test"],
        &["exec", "web", "--secrets", "a,", "--", "test"],
        &["exec", "web", "--secrets", "a", "--secrets", "b", "--", "test"],
        &["run", "a", "--"],
        &["run", "a", "test"],
        &["run", "a,,b", "--", "test"],
        &["secret_env", "a"],
        &["logs", "web", "unit", "-n", "0"],
        &["docker", "logs", "web", "api", "-n", "5001"],
        &["docker", "ps"],
        &["exec", "web", "--background", "--background", "--", "test"],
        &["job", "--stop"],
        &["job", "a", "b"],
        &["job", "a", "--wait", "46"],
        &["job", "a", "--after", "-1"],
    ] {
        let output = f.command(argv).env("ROKAN_KEY", "example").output().unwrap();
        assert_eq!(output.status.code(), Some(64), "{argv:?}");
    }
}

#[test]
fn default_socket_and_readable_table() {
    let rows =
        json!([{"name":"primary","host":"host-one","user":"u","id":"alpha","group":null},{"name":"二","host":"host-two","user":"v","id":"beta","group":null}]);
    let reply = format!("{}\n", serde_json::to_string(&Reply::Ok(rows)).unwrap());
    let (_, output) = Fixture::new().serve(&["hosts"], b"", reply.as_bytes(), true);
    assert!(output.status.success());
    let text = String::from_utf8(output.stdout).unwrap();
    let lines: Vec<_> = text.lines().collect();
    assert!(lines[0].contains("NAME") && lines[0].contains("HOST"));
    assert!(lines[1].contains("alpha") && lines[2].contains("beta"));
    assert_eq!(
        lines[1].split_once("host-one").unwrap().0.chars().count(),
        lines[2].split_once("host-two").unwrap().0.chars().count()
    );
}

#[test]
fn put_sends_a_file_of_any_size() {
    let large: Vec<u8> = (0..9 * 1024 * 1024u32).map(|n| (n % 251) as u8).collect();
    for content in [&b""[..], &[0, 255, 1], &large] {
        let f = Fixture::new();
        let path = f.0.join("file");
        fs::write(&path, content).unwrap();
        for json in [false, true] {
            let mut args = vec!["put", path.to_str().unwrap(), "web:/out"];
            if json {
                args.push("--json");
            }
            let (child, mut socket, request) = f.connect(&args, b"", false);
            assert_eq!((request.tool, &request.args), (Upload, &json!({"connection":"web","path":"/out"})));
            socket.write_all(&line(&Reply::Ok(json!({"ready":true})))).unwrap();
            let mut received = Vec::new();
            loop {
                let chunk = chunk(&mut socket);
                if chunk.is_empty() {
                    break;
                }
                received.extend(chunk);
            }
            assert!(received == content);
            socket.write_all(&line(&Reply::Ok(json!({"bytes":content.len()})))).unwrap();
            let out = finished(child, &request);
            assert!(out.status.success());
            let text = String::from_utf8(out.stdout).unwrap();
            if json {
                assert_eq!(serde_json::from_str::<Value>(&text).unwrap(), json!({"bytes":content.len()}));
            } else {
                assert_eq!(text, format!("Uploaded {} bytes.\n", content.len()));
            }
            fs::remove_file(f.0.join("test.sock")).unwrap();
        }
    }
}

#[test]
fn put_reads_standard_input_only_when_the_server_is_ready() {
    let f = Fixture::new();
    let (mut child, mut socket, request) = f.connect(&["put", "-", "web:/out"], b"", false);
    socket.write_all(&line(&failure(Denied))).unwrap();
    let stdin = child.stdin.take();
    let out = finished(child, &request);
    assert_eq!(out.status.code(), Some(68));
    drop(stdin);

    let f = Fixture::new();
    let (child, mut socket, request) = f.connect(&["put", "-", "web:/out"], b"abc\n", false);
    socket.write_all(&line(&Reply::Ok(json!({"ready":true})))).unwrap();
    assert_eq!(chunk(&mut socket), b"abc\n");
    assert!(chunk(&mut socket).is_empty());
    socket.write_all(&line(&Reply::Ok(json!({"bytes":4})))).unwrap();
    assert!(finished(child, &request).status.success());
}

#[test]
fn put_shows_why_the_server_stopped() {
    let f = Fixture::new();
    let path = f.0.join("file");
    fs::File::create(&path).unwrap().set_len(9 * 1024 * 1024).unwrap();
    let (child, mut socket, request) = f.connect(&["put", path.to_str().unwrap(), "web:/out"], b"", false);
    socket.write_all(&line(&Reply::Ok(json!({"ready":true})))).unwrap();
    chunk(&mut socket);
    socket.write_all(&line(&failure(Timeout))).unwrap();
    drop(socket);
    let out = finished(child, &request);
    assert_eq!(out.status.code(), Some(69));
    assert_eq!(String::from_utf8(out.stderr).unwrap(), "rokan: failure\n");
}

#[test]
fn put_does_not_finish_a_file_that_became_shorter() {
    for (size, complete) in [(0, false), (10 * 1024 * 1024, true)] {
        let f = Fixture::new();
        let path = f.0.join("file");
        let local = fs::File::create(&path).unwrap();
        local.set_len(9 * 1024 * 1024).unwrap();
        let (child, mut socket, request) = f.connect(&["put", path.to_str().unwrap(), "web:/out"], b"", false);
        local.set_len(size).unwrap();
        socket.write_all(&line(&Reply::Ok(json!({"ready":true})))).unwrap();
        if complete {
            while !chunk(&mut socket).is_empty() {}
            socket.write_all(&line(&Reply::Ok(json!({"bytes":size})))).unwrap();
        } else {
            let mut rest = Vec::new();
            socket.read_to_end(&mut rest).unwrap();
            assert!(rest.is_empty());
        }
        let out = finished(child, &request);
        assert_eq!(out.status.success(), complete);
        if !complete {
            assert_eq!(
                String::from_utf8(out.stderr).unwrap(),
                "rokan: The file became shorter while it was being sent.\n"
            );
        }
    }
}

#[test]
fn put_checks_the_local_file_before_connecting() {
    let out = Fixture::new()
        .command(&["put", "no-such-file", "web:/out"])
        .env("ROKAN_KEY", "example")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(71));
}

#[test]
fn cat_writes_a_file_of_any_size() {
    let large: Vec<u8> = (0..9 * 1024 * 1024u32).map(|n| (n % 251) as u8).collect();
    for (content, truncated) in [(&b""[..], false), (b"text", true), (&large, false)] {
        let reply = file(content, &Reply::Ok(json!({"bytes":content.len(),"truncated":truncated})));
        let (request, out) = Fixture::new().serve(&["cat", "web:/a"], b"", &reply, false);
        assert_eq!((request.tool, request.args), (Download, json!({"connection":"web","path":"/a"})));
        assert!(out.status.success() && out.stdout == content);
        assert_eq!(out.stderr, if truncated { &b"rokan: Output truncated.\n"[..] } else { b"" });
    }
}

#[test]
fn an_incomplete_file_fails_cat() {
    let complete = file(b"text", &failure(Timeout));
    let (_, out) = Fixture::new().serve(&["cat", "web:/a"], b"", &complete, false);
    assert_eq!(out.status.code(), Some(69));
    assert_eq!(out.stdout, b"text");
    let content = line(&Reply::Ok(json!({"size":4}))).len();
    for end in [content, content + 2, content + 6, content + 8, content + 12] {
        let (_, out) = Fixture::new().serve(&["cat", "web:/a"], b"", &complete[..end], false);
        assert_eq!(out.status.code(), Some(71), "{end}");
    }
}

#[test]
fn rejects_incomplete_replies() {
    for bad in [b"not-json\n".as_slice(), br#"{"Ok":[]}"#] {
        let (_, out) = Fixture::new().serve(&["hosts"], b"", bad, false);
        assert_eq!(out.status.code(), Some(71));
    }
}

#[test]
fn json_errors_retain_code_and_candidates_on_stderr() {
    let error = ToolError {
        code: AmbiguousConnection,
        message: "choose".into(),
        candidates: vec![Candidate {
            id: "one".into(),
            name: "web".into(),
        }],
    };
    let (_, output) = Fixture::new().exchange(&["--json", "stats", "web"], b"", Reply::Error(error.clone()));
    assert_eq!(output.status.code(), Some(71));
    assert!(output.stdout.is_empty());
    assert_eq!(serde_json::from_slice::<ToolError>(&output.stderr).unwrap(), error);
}

#[test]
fn exec_reports_each_truncated_stream() {
    for stream in ["stdout", "stderr"] {
        let mut result = execution(json!(9));
        result[format!("{stream}_truncated")] = json!(true);
        let (_, out) = run(&["exec", "web", "--", "test"], result);
        assert_eq!(out.status.code(), Some(9));
        assert_eq!(out.stdout, b"out\n");
        assert_eq!(String::from_utf8(out.stderr).unwrap(), format!("err\nrokan: {stream} truncated.\n"));
    }
}

#[test]
fn ls_marks_only_unaddressable_entries() {
    let (_, out) = run(&["ls", "web:."], json!([{"name":"a","addressable":true},{"name":"a","addressable":false}]));
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.lines().nth(1).unwrap().ends_with("  a"));
    assert!(text.lines().nth(2).unwrap().ends_with("  a [not addressable]"));
}
