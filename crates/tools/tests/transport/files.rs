//! Files of any size over the local socket. What one side holds back bounds the memory of the
//! service: bytes taken from the sender minus bytes given to the receiver. A reader that stops near
//! the end leaves the socket full, which takes a file that exactly fills the buffer macOS gives it.
//! These also run on Windows, over a named pipe: scripts/win-tools-tests.sh.

use super::*;
#[cfg(unix)]
use rokan_ssh_testkit::{fifo, regroup};
use rokan_tools::{ServerHandle, serve_socket};
use rokan_tools_proto::CHUNK;
use sha2::{Digest, Sha256};
use std::io::ErrorKind;
#[cfg(unix)]
use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt, symlink};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
#[cfg(unix)]
use tokio::net::UnixStream as Socket;
#[cfg(windows)]
use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeClient as Socket};
use tokio::process::Command;

const MIB: usize = 1024 * 1024;
const HELD: usize = 8 * MIB;
const MACOS_SOCKET: usize = 8192;

struct Client(BufReader<Socket>);

fn endpoint(e: &Env) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    if cfg!(windows) {
        format!(r"\\.\pipe\rokan-tools-test-{}-{n}", e.id).into()
    } else {
        e._local.path().join(format!("{n}.sock"))
    }
}

impl Client {
    async fn start(e: &Env, key: &str, tool: ToolName, path: &str) -> (Self, ServerHandle) {
        Self::start_with(e, key, tool, path, b"").await
    }

    async fn start_with(e: &Env, key: &str, tool: ToolName, path: &str, early: &[u8]) -> (Self, ServerHandle) {
        let socket = endpoint(e);
        let server = serve_socket(e.tools.clone(), socket.clone()).await.unwrap();
        #[cfg(unix)]
        let mut stream = Socket::connect(&socket).await.unwrap();
        #[cfg(windows)]
        let mut stream = ClientOptions::new().open(&socket).unwrap();
        let request = json!({"key":key,"tool":tool,"args":{"connection":"web","path":path}});
        let mut request = format!("{request}\n").into_bytes();
        request.extend(early);
        stream.write_all(&request).await.unwrap();
        (Self(BufReader::new(stream)), server)
    }

    async fn line(&mut self) -> Value {
        let mut line = String::new();
        timeout(Duration::from_secs(20), self.0.read_line(&mut line)).await.unwrap().unwrap();
        serde_json::from_str(&line).unwrap()
    }

    async fn ready(&mut self) {
        assert_eq!(self.line().await, json!({"ok":{"ready":true}}));
    }

    async fn send(&mut self, content: &[u8]) {
        for chunk in content.chunks(CHUNK) {
            self.0.write_u32(chunk.len() as u32).await.unwrap();
            self.0.write_all(chunk).await.unwrap();
        }
    }

    async fn receive(&mut self) -> Vec<u8> {
        let mut content = Vec::new();
        loop {
            let size = self.0.read_u32().await.unwrap() as usize;
            if size == 0 {
                return content;
            }
            assert!(size <= CHUNK);
            let start = content.len();
            content.resize(start + size, 0);
            self.0.read_exact(&mut content[start..]).await.unwrap();
        }
    }
}

async fn until(mut done: impl FnMut() -> bool) {
    timeout(Duration::from_secs(5), async {
        while !done() {
            sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
}

async fn recorded(e: &Env) -> CallRow {
    until(|| !e.rows().is_empty()).await;
    e.rows().remove(0)
}

fn args(e: &Env, row: &CallRow) -> Value {
    serde_json::from_str(&e.v().call_args(row.id).unwrap()).unwrap()
}

fn pattern(size: usize) -> Vec<u8> {
    (0..size as u32 / 4).flat_map(|n| n.wrapping_mul(2_654_435_761).to_le_bytes()).collect()
}

async fn only(e: &Env, name: &str, content: &[u8]) {
    until(|| fs::read_dir(e.remote.path()).unwrap().count() == 1).await;
    assert!(fs::read(e.remote.path().join(name)).unwrap() == content);
}

async fn settled(e: &Env) -> usize {
    let mut moved = e.server.sftp().moved();
    loop {
        sleep(Duration::from_millis(300)).await;
        let now = e.server.sftp().moved();
        if now == moved {
            return now as usize;
        }
        moved = now;
    }
}

#[cfg(unix)]
fn mode(path: &std::path::Path) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[cfg(unix)]
async fn store(e: &Env, tool: ToolName, path: &str) -> Value {
    if tool == Put {
        let args = json!({"connection":"web","path":path,"encoding":"text","content":"new"});
        return match e.call(Put, args).await {
            Ok(value) => json!({"ok":value}),
            Err(error) => json!({"error":error}),
        };
    }
    let (mut client, _server) = Client::start(e, &e.secret, tool, path).await;
    let first = client.line().await;
    if first["error"].is_object() {
        return first;
    }
    client.send(b"new").await;
    client.0.write_u32(0).await.unwrap();
    client.line().await
}

fn revoke(e: &Env) {
    e.v().revoke_access_key(e.key.id).unwrap();
    e.tools.revoked(e.key.id);
}

#[tokio::test]
async fn forty_megabytes_go_both_ways() {
    let e = env().await;
    let content = pattern(40 * MIB);
    let gate = e.server.sftp().hold_after(MIB as u64);
    let (mut client, server) = Client::start(&e, &e.secret, Upload, "large").await;
    client.ready().await;
    let mut chunks = content.chunks(CHUNK);
    let mut taken = 0;
    for chunk in chunks.by_ref() {
        let mut sending = std::pin::pin!(client.send(chunk));
        if timeout(Duration::from_millis(500), &mut sending).await.is_err() {
            assert!(taken - e.server.sftp().moved() as usize <= HELD, "{taken}");
            gate.send_replace(true);
            sending.await;
        }
        taken += chunk.len();
    }
    assert!(*gate.borrow());
    client.0.write_u32(0).await.unwrap();
    assert_eq!(client.line().await, json!({"ok":{"bytes":content.len()}}));
    assert!(fs::read(e.remote.path().join("large")).unwrap() == content);
    drop((client, server));

    let before = e.server.sftp().moved();
    let (mut client, _server) = Client::start(&e, &e.secret, Download, "large").await;
    assert_eq!(client.line().await, json!({"ok":{"size":content.len()}}));
    assert!(settled(&e).await - before as usize <= HELD);
    assert!(client.receive().await == content);
    assert_eq!(client.line().await, json!({"ok":{"bytes":content.len(),"truncated":false}}));
    assert_eq!(e.rows()[0].out_bytes, content.len() as u64);
}

#[cfg(unix)]
#[tokio::test]
async fn windows_paths_go_both_ways() {
    let e = drive().await;
    let (mut client, _server) = Client::start(&e, &e.secret, Upload, r"C:\docs\b").await;
    client.ready().await;
    client.send(b"new").await;
    client.0.write_u32(0).await.unwrap();
    assert_eq!(client.line().await, json!({"ok":{"bytes":3}}));
    assert_eq!(fs::read(e.remote.path().join("docs/b")).unwrap(), b"new");
    let (mut client, _server) = Client::start(&e, &e.secret, Download, "C:/docs/b").await;
    assert_eq!(client.line().await, json!({"ok":{"size":3}}));
    assert_eq!(client.receive().await, b"new");
    for path in [r"C:\docs\b:c", "/", "C:", r"C:\", "/b", r"C:\docs\..\..\b"] {
        let (mut client, _server) = Client::start(&e, &e.secret, Upload, path).await;
        assert_eq!(client.line().await["error"]["code"], "invalid_arguments", "{path}");
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_replaced_file_keeps_its_permissions_and_links() {
    for tool in [Put, Upload] {
        let e = env().await;
        let file = |name: &str| e.remote.path().join(name);
        for want in [0o644, 0o755, 0o600, 0o664, 0o444] {
            fs::write(file("data"), "old").unwrap();
            fs::set_permissions(file("data"), fs::Permissions::from_mode(want)).unwrap();
            assert_eq!(store(&e, tool, "data").await, json!({"ok":{"bytes":3}}));
            assert_eq!((mode(&file("data")), &fs::read(file("data")).unwrap()[..]), (want, &b"new"[..]), "{tool:?}");
            fs::remove_file(file("data")).unwrap();
        }
        fs::write(file("plain"), "").unwrap();
        store(&e, tool, "made").await;
        assert_eq!(mode(&file("made")), mode(&file("plain")) & 0o644, "{tool:?}");

        fs::create_dir(file("site")).unwrap();
        fs::write(file("site/page"), "old").unwrap();
        fs::set_permissions(file("site/page"), fs::Permissions::from_mode(0o640)).unwrap();
        symlink("site/page", file("link")).unwrap();
        assert_eq!(store(&e, tool, "link").await, json!({"ok":{"bytes":3}}));
        assert!(fs::symlink_metadata(file("link")).unwrap().is_symlink(), "{tool:?}");
        assert_eq!((mode(&file("site/page")), &fs::read(file("site/page")).unwrap()[..]), (0o640, &b"new"[..]));
    }
}

#[cfg(unix)]
#[tokio::test]
async fn an_unfinished_upload_is_no_more_open_than_the_file_it_replaces() {
    let e = env().await;
    let file = e.remote.path().join("data");
    for want in [0o600, 0o640, 0o444] {
        let _ = fs::remove_file(&file);
        fs::write(&file, "old").unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(want)).unwrap();
        let (mut client, _server) = Client::start(&e, &e.secret, Upload, "data").await;
        client.ready().await;
        let mut names = fs::read_dir(e.remote.path()).unwrap().map(|entry| entry.unwrap().path());
        let part = names.find(|path| *path != file).unwrap();
        assert_eq!(mode(&part), 0o600, "{want:o}");
        client.0.write_u32(0).await.unwrap();
        client.line().await;
        assert_eq!(mode(&file), want);
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_replaced_file_keeps_its_group_or_opens_to_nobody_new() {
    for (want, refused, narrowed) in [
        (0o640, false, 0o640),
        (0o440, false, 0o440),
        (0o640, true, 0o600),
        (0o664, true, 0o644),
        (0o604, true, 0o600),
    ] {
        let e = env().await;
        let file = e.remote.path().join("data");
        fs::write(&file, "old").unwrap();
        let old = regroup(&file);
        fs::set_permissions(&file, fs::Permissions::from_mode(want)).unwrap();
        if refused {
            e.server.sftp().fail("fsetstat", 1);
        }
        assert_eq!(store(&e, Put, "data").await, json!({"ok":{"bytes":3}}));
        let kept = fs::metadata(&file).unwrap().gid() == old;
        assert_eq!((mode(&file), kept), (narrowed, !refused), "{want:o}");
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_file_changes_hands_before_it_opens() {
    let e = env().await;
    let file = e.remote.path().join("data");
    fs::write(&file, "old").unwrap();
    let old = regroup(&file);
    fs::set_permissions(&file, fs::Permissions::from_mode(0o440)).unwrap();
    e.server.sftp().hang_up("fsetstat", 2, true);
    store(&e, Put, "data").await;
    let mut names = fs::read_dir(e.remote.path()).unwrap().map(|entry| entry.unwrap().path());
    let part = names.find(|path| *path != file).unwrap();
    assert_eq!((mode(&part), fs::metadata(&part).unwrap().gid()), (0o400, old));
}

#[cfg(unix)]
#[tokio::test]
async fn an_upload_replaces_nothing_but_files() {
    for tool in [Put, Upload] {
        let e = env().await;
        fs::create_dir(e.remote.path().join("dir")).unwrap();
        symlink("dir", e.remote.path().join("link")).unwrap();
        fifo(&e.remote.path().join("fifo"));
        for path in ["dir", "link", "fifo"] {
            assert_eq!(store(&e, tool, path).await["error"]["code"], "remote_error", "{tool:?} {path}");
        }
        assert_eq!(store(&e, tool, "dir/").await["error"]["code"], "invalid_arguments", "{tool:?}");
        assert_eq!(fs::read_dir(e.remote.path()).unwrap().count(), 3);
        assert!(fs::symlink_metadata(e.remote.path().join("fifo")).unwrap().file_type().is_fifo());
    }
}

#[cfg(unix)]
#[tokio::test]
async fn permissions_are_left_alone_on_windows() {
    for tool in [Put, Upload] {
        let e = drive().await;
        assert_eq!(store(&e, tool, r"C:\a").await, json!({"ok":{"bytes":3}}));
        assert_eq!(mode(&e.remote.path().join("a")), 0o600);
        assert!(!e.server.sftp().ops().iter().any(|op| op == "fsetstat"));
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_fifo_is_refused_without_opening_it() {
    let mut opened = Vec::new();
    for tool in [Cat, Download] {
        let e = env().await;
        fifo(&e.remote.path().join("fifo"));
        symlink("fifo", e.remote.path().join("link")).unwrap();
        let (mut client, _server) = Client::start(&e, &e.secret, tool, "link").await;
        assert_eq!(client.line().await["error"]["code"], "remote_error");
        opened.push(e.server.sftp().ops().iter().any(|op| op.starts_with("open ")));
        fs::write(e.remote.path().join("empty"), "").unwrap();
        let empty = e.call(Cat, json!({"connection":"web","path":"empty"})).await.unwrap();
        assert_eq!(empty, json!({"content":"","encoding":"text","truncated":false}));
    }
    assert_eq!(opened, [false, false]);
}

#[tokio::test]
async fn an_interrupted_upload_changes_nothing() {
    for tail in [&[][..], &[0, 0], &[0, 0, 0, 9, 1, 2], &[0, 1, 0, 1]] {
        let e = env().await;
        fs::write(e.remote.path().join("data"), "old").unwrap();
        let (mut client, _server) = Client::start(&e, &e.secret, Upload, "data").await;
        client.ready().await;
        client.send(b"new").await;
        client.0.write_all(tail).await.unwrap();
        if tail != [0, 1, 0, 1] {
            drop(client);
        }
        let row = recorded(&e).await;
        assert_eq!((row.result, row.error.as_deref()), (CallResult::Cancelled, Some("cancelled")), "{tail:?}");
        only(&e, "data", b"old").await;
        assert_eq!(args(&e, &row), json!({"path":"data"}));
    }
}

#[tokio::test]
async fn a_refused_upload_reads_no_input() {
    let e = env().await;
    let (_, read) = e
        .v()
        .create_access_key("read", Tier::ReadOnly, DesktopTier::None, e.key.scope.clone(), None)
        .unwrap();
    let (mut client, _server) = Client::start(&e, &read, Upload, "data").await;
    assert_eq!(client.line().await["error"]["code"], "denied");
    let end = client.0.read_u8().await.unwrap_err().kind();
    assert!(matches!(end, ErrorKind::UnexpectedEof | ErrorKind::BrokenPipe), "{end}");
    assert_eq!(e.rows()[0].result, CallResult::Denied);
    assert_eq!(e.server.accepted_connections(), 0);
}

#[tokio::test]
async fn a_client_that_leaves_while_connecting_cancels() {
    let (_gate, wait) = tokio::sync::watch::channel(false);
    let e = with_gate(true, true, Some(wait), false).await;
    let (client, _server) = Client::start(&e, &e.secret, Upload, "data").await;
    while e.server.session_opens() == 0 {
        sleep(Duration::from_millis(5)).await;
    }
    drop(client);
    assert_eq!(recorded(&e).await.result, CallResult::Cancelled);
}

#[tokio::test]
async fn a_slow_reader_is_waited_for() {
    let e = env().await;
    let content = vec![b'a'; 12 * MIB];
    fs::write(e.remote.path().join("log"), &content).unwrap();
    let (mut client, _server) = Client::start(&e, &e.secret, Download, "log").await;
    client.line().await;
    settled(&e).await;
    let put = e.call(Put, json!({"connection":"web","path":"other","encoding":"text","content":"x"}));
    timeout(Duration::from_secs(5), put).await.unwrap().unwrap();
    tokio::time::pause();
    sleep(Duration::from_secs(12)).await;
    tokio::time::resume();
    assert!(client.receive().await == content);
    assert_eq!(client.line().await["ok"]["bytes"], content.len());
}

#[tokio::test]
async fn a_reader_that_stops_near_the_end_gets_the_result() {
    let e = env().await;
    let size = MACOS_SOCKET - 4 - "{'ok':{'size':1234}}\n".len();
    fs::write(e.remote.path().join("log"), vec![b'a'; size]).unwrap();
    let (mut client, _server) = Client::start(&e, &e.secret, Download, "log").await;
    recorded(&e).await;
    tokio::time::pause();
    sleep(Duration::from_secs(12)).await;
    tokio::time::resume();
    client.line().await;
    client.receive().await;
    assert_eq!(client.line().await["ok"]["bytes"], size);
}

#[tokio::test]
async fn revoking_the_key_or_locking_stops_a_transfer() {
    for (tool, lock) in [(Upload, false), (Upload, true), (Download, false), (Download, true)] {
        let e = env().await;
        let old = vec![b'a'; 12 * MIB];
        fs::write(e.remote.path().join("data"), &old).unwrap();
        let (mut client, _server) = Client::start(&e, &e.secret, tool, "data").await;
        client.line().await;
        if tool == Upload {
            client.send(b"new").await;
        } else {
            settled(&e).await;
        }
        if lock {
            e.engine.ready().unwrap().manager.lock_vault();
        } else {
            revoke(&e);
        }
        let row = recorded(&e).await;
        assert_eq!(row.result, CallResult::Cancelled);
        if tool == Download {
            let received = client.receive().await;
            assert!(received.len() < old.len() && old.starts_with(&received));
        }
        assert_eq!(client.line().await["error"]["code"], "cancelled");
        only(&e, "data", &old).await;
    }
}

#[tokio::test]
async fn a_host_that_fails_midway_is_reported() {
    let e = env().await;
    fs::write(e.remote.path().join("data"), vec![b'a'; 3 * MIB]).unwrap();
    e.server.sftp().fail("read", 80);
    let (mut client, _server) = Client::start(&e, &e.secret, Download, "data").await;
    client.line().await;
    client.receive().await;
    assert_eq!(client.line().await["error"]["code"], "remote_error");
}

#[tokio::test]
async fn files_that_misreport_their_size_are_read_to_the_end() {
    let e = env().await;
    let large = vec![b'a'; 8 * MIB + 1];
    for (path, content, sent) in [("proc/kallsyms", &large[..], 8 * MIB), ("sys/enabled", b"1\n", 2)] {
        let file = e.remote.path().join(path);
        fs::create_dir(file.parent().unwrap()).unwrap();
        fs::write(file, content).unwrap();
        let (mut client, _server) = Client::start(&e, &e.secret, Download, &format!("/{path}")).await;
        assert_eq!(client.line().await, json!({"ok":{"size":sent}}));
        assert!(client.receive().await == content[..sent]);
        let truncated = sent < content.len();
        assert_eq!(client.line().await, json!({"ok":{"bytes":sent,"truncated":truncated}}));
    }
}

#[tokio::test]
async fn an_upload_records_its_digest() {
    let e = env().await;
    let (mut client, _server) = Client::start(&e, &e.secret, Upload, "data").await;
    client.ready().await;
    client.send(b"new").await;
    client.0.write_u32(0).await.unwrap();
    client.line().await;
    only(&e, "data", b"new").await;
    let row = e.rows().remove(0);
    assert_eq!((row.tool.as_str(), row.result, row.out_bytes), ("upload", CallResult::Completed, 0));
    assert_eq!(args(&e, &row), json!({"path":"data","bytes":3,"sha256":hex::encode(Sha256::digest("new"))}));
}

#[tokio::test]
async fn a_failed_rename_tells_whether_the_file_may_have_changed() {
    for lost in [false, true] {
        let e = env().await;
        fs::write(e.remote.path().join("data"), "old").unwrap();
        let (code, content) = if lost {
            e.server.sftp().hang_up("posix-rename", 1, true);
            ("remote_state_unknown", "new")
        } else {
            e.server.sftp().fail("posix-rename", 1);
            ("remote_error", "old")
        };
        let (mut client, _server) = Client::start(&e, &e.secret, Upload, "data").await;
        client.ready().await;
        client.send(b"new").await;
        client.0.write_u32(0).await.unwrap();
        assert_eq!(client.line().await["error"]["code"], code);
        only(&e, "data", content.as_bytes()).await;
        let row = recorded(&e).await;
        assert_eq!(row.error.as_deref(), Some(code));
        assert_eq!(args(&e, &row), json!({"path":"data","bytes":3,"sha256":hex::encode(Sha256::digest("new"))}));
    }
}

#[tokio::test]
async fn a_file_that_cannot_be_synced_is_not_published() {
    let e = env().await;
    fs::write(e.remote.path().join("data"), "old").unwrap();
    e.server.sftp().fail("fsync", 1);
    let put = e.call(Put, json!({"connection":"web","path":"data","encoding":"text","content":"new"}));
    assert_eq!(put.await.unwrap_err().code, RemoteError);
    only(&e, "data", b"old").await;
}

#[tokio::test]
async fn content_sent_before_the_answer_is_refused() {
    let e = env().await;
    let (mut client, _server) = Client::start_with(&e, &e.secret, Upload, "data", &[0, 0, 0, 1, b'x', 0, 0, 0, 0]).await;
    assert_eq!(client.line().await["error"]["code"], "invalid_arguments");
    assert_eq!(e.server.accepted_connections(), 0);
}

#[tokio::test]
#[ignore = "needs the rokan program beside the test program: scripts/win-tools-tests.sh"]
async fn the_command_line_moves_files() {
    let e = env().await;
    let socket = endpoint(&e);
    let _server = serve_socket(e.tools.clone(), socket.clone()).await.unwrap();
    let content = pattern(50 * MIB);
    let file = e._local.path().join("large");
    fs::write(&file, &content).unwrap();
    let program = std::env::current_exe()
        .unwrap()
        .with_file_name(format!("rokan{}", std::env::consts::EXE_SUFFIX));
    let rokan = |args: &[&str]| {
        let mut command = Command::new(&program);
        command.args(args).env("ROKAN_SOCKET", &socket).env("ROKAN_KEY", e.secret.as_str());
        command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        command
    };
    let put = || rokan(&["put", file.to_str().unwrap(), "web:large"]);

    let sent = put().output().await.unwrap();
    assert!(sent.status.success(), "{}", String::from_utf8_lossy(&sent.stderr));
    only(&e, "large", &content).await;
    let read = rokan(&["cat", "web:large"]).output().await.unwrap();
    assert!(read.status.success() && read.stdout == content, "{}", String::from_utf8_lossy(&read.stderr));

    e.server.sftp().fail("write", 100);
    let refused = put().output().await.unwrap();
    assert_eq!(refused.status.code(), Some(71));
    assert_eq!(String::from_utf8_lossy(&refused.stderr), "rokan: The remote operation failed.\n");
    only(&e, "large", &content).await;

    let begun = e.server.sftp().moved() + MIB as u64;
    let gate = e.server.sftp().hold_after(begun);
    let mut child = put().spawn().unwrap();
    until(|| e.server.sftp().moved() >= begun).await;
    child.kill().await.unwrap();
    gate.send_replace(true);
    until(|| e.rows().len() == 4).await;
    assert_eq!(e.rows()[0].result, CallResult::Cancelled);
    only(&e, "large", &content).await;
}
