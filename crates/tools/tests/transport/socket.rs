//! The timeout tests pause Tokio's clock once the connection is waiting, so the server's real 10 s
//! IO_TIMEOUT elapses at once. A request that stalls is cut off within [10 s, 11 s); a reply nobody reads is
//! cut off by 11 s, and a reader that resumes after 9.5 s still gets all of it.

use super::*;
use rokan_tools::serve_socket;
use rokan_tools_proto::Reply;
use std::io::ErrorKind;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;

const IO_TIMEOUT: Duration = Duration::from_secs(10);

async fn exchange(path: &Path, data: &[u8]) -> Vec<u8> {
    let mut stream = UnixStream::connect(path).await.unwrap();
    stream.write_all(data).await.unwrap();
    let mut response = Vec::new();
    timeout(Duration::from_secs(12), stream.read_to_end(&mut response)).await.unwrap().unwrap();
    response
}

#[tokio::test]
async fn secret_env_over_socket_with_read_only_key() {
    let e = env().await;
    let id = e.platform_secret("ok", &[("X", "socket-value")]);
    let (key, token) = e
        .v()
        .create_access_key("read", Tier::ReadOnly, DesktopTier::None, Scope::Groups(vec![]), None)
        .unwrap();
    e.v().set_key_secrets(key.id, &[id]).unwrap();
    let path = e._local.path().join("tools.sock");
    let _server = serve_socket(e.tools.clone(), path.clone()).await.unwrap();
    let request = json!({"key":*token,"tool":"secret_env","args":{"names":["ok"],"command":"test"}});
    let bytes = exchange(&path, format!("{request}\n").as_bytes()).await;
    assert!(serde_json::from_slice::<Value>(&bytes).unwrap() == json!({"ok":{"vars":[{"name":"X","value":"socket-value"}]}}));
}

#[tokio::test]
async fn socket_roundtrip_and_permissions() {
    let e = env().await;
    let path = e._local.path().join("tools.sock");
    let server = serve_socket(e.tools.clone(), path.clone()).await.unwrap();
    assert_eq!(server.path(), Some(path.as_path()));
    assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    let request = json!({"key":*e.secret,"tool":"hosts","args":{}});
    let reply = exchange(&path, format!("{request}\n{request}\n").as_bytes()).await;
    assert!(reply.ends_with(b"\n"));
    let Reply::Ok(value) = serde_json::from_slice(&reply).unwrap() else {
        panic!("expected hosts")
    };
    assert_eq!(value[0]["id"], json!(e.id));
    assert_eq!(e.rows().len(), 1);
    server.stop();
    assert!(!path.exists());
}

#[tokio::test]
async fn socket_rejects_slow_partial_oversized_and_garbage() {
    let e = env().await;
    let path = e._local.path().join("tools.sock");
    let _server = serve_socket(e.tools.clone(), path.clone()).await.unwrap();
    for bad in ["bad\n", "{}\n", "{\"key\":\"bad\",\"tool\":\"hosts\"}\n"] {
        let Reply::Error(error) = serde_json::from_slice(&exchange(&path, bad.as_bytes()).await).unwrap() else {
            panic!("expected error")
        };
        assert_eq!(error.code, InvalidArguments);
    }
    let valid = json!({"key":*e.secret,"tool":"hosts","args":{}}).to_string();
    let mut partial = UnixStream::connect(&path).await.unwrap();
    partial.write_all(valid.as_bytes()).await.unwrap();
    partial.shutdown().await.unwrap();
    assert_eq!(partial.read_u8().await.unwrap_err().kind(), ErrorKind::UnexpectedEof);
    let mut oversized = UnixStream::connect(&path).await.unwrap();
    let mut line = valid.as_bytes().to_vec();
    line.resize(16 * 1024 * 1024 + 1, b' ');
    line.push(b'\n');
    let _ = oversized.write_all(&line).await;
    let end = timeout(Duration::from_secs(3), oversized.read_u8()).await.unwrap().unwrap_err();
    assert!(matches!(end.kind(), ErrorKind::UnexpectedEof | ErrorKind::ConnectionReset));
    tokio::time::pause();
    let start = tokio::time::Instant::now();
    assert!(exchange(&path, valid.as_bytes()).await.is_empty());
    assert!((IO_TIMEOUT..IO_TIMEOUT + Duration::from_secs(1)).contains(&start.elapsed()));
    assert!(e.rows().is_empty());
}

#[tokio::test]
async fn socket_cleans_stale_file() {
    let e = env().await;
    let path = e._local.path().join("tools.sock");
    drop(std::os::unix::net::UnixListener::bind(&path).unwrap());
    let server = serve_socket(e.tools.clone(), path.clone()).await.unwrap();
    let error = serve_socket(e.tools.clone(), path.clone()).await.err().unwrap();
    assert_eq!(error.kind(), ErrorKind::AddrInUse);
    drop(server);
    assert!(!path.exists());
    fs::write(&path, b"stale").unwrap();
    assert_eq!(serve_socket(e.tools.clone(), path.clone()).await.err().unwrap().kind(), ErrorKind::AddrInUse);
    assert_eq!(fs::read(&path).unwrap(), b"stale");
    fs::remove_file(&path).unwrap();
    std::os::unix::fs::symlink("missing", &path).unwrap();
    assert_eq!(serve_socket(e.tools.clone(), path.clone()).await.err().unwrap().kind(), ErrorKind::AddrInUse);
    assert!(path.is_symlink());
    fs::remove_file(&path).unwrap();
    let server = serve_socket(e.tools.clone(), path.clone()).await.unwrap();
    fs::remove_file(&path).unwrap();
    let replacement = std::os::unix::net::UnixListener::bind(&path).unwrap();
    drop(server);
    assert!(path.exists());
    drop(replacement);
}

#[tokio::test]
async fn socket_caps_the_encoded_reply() {
    let e = env().await;
    let path = e._local.path().join("tools.sock");
    let _server = serve_socket(e.tools.clone(), path.clone()).await.unwrap();
    fs::write(e.remote.path().join("controls"), vec![1_u8; 3 * 1024 * 1024]).unwrap();
    let request = json!({"key":*e.secret,"tool":"cat","args":{"connection":"web","path":"controls"}});
    let bytes = exchange(&path, format!("{request}\n").as_bytes()).await;
    assert!(bytes.len() <= 16 * 1024 * 1024 + 1);
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    let Reply::Ok(value) = serde_json::from_slice(&bytes).unwrap() else {
        panic!("expected a complete file")
    };
    assert_eq!(value["encoding"], "base64");
    assert_eq!(value["truncated"], false);
    assert!(STANDARD.decode(value["content"].as_str().unwrap()).unwrap() == vec![1_u8; 3 * 1024 * 1024]);
}

#[tokio::test]
async fn socket_caps_live_clients() {
    let e = env().await;
    let path = e._local.path().join("tools.sock");
    let _server = serve_socket(e.tools.clone(), path.clone()).await.unwrap();
    let mut clients = Vec::new();
    for _ in 0..16 {
        clients.push(UnixStream::connect(&path).await.unwrap());
        tokio::task::yield_now().await;
    }
    let mut extra = UnixStream::connect(&path).await.unwrap();
    assert_eq!(
        timeout(Duration::from_secs(1), extra.read_u8()).await.unwrap().unwrap_err().kind(),
        ErrorKind::UnexpectedEof
    );
    drop(clients);
    sleep(Duration::from_millis(100)).await;
    assert!(!exchange(&path, b"{}\n").await.is_empty());
}

async fn reply_read_after(wait: Duration) -> Vec<u8> {
    let e = env().await;
    let path = e._local.path().join("tools.sock");
    let _server = serve_socket(e.tools.clone(), path.clone()).await.unwrap();
    fs::write(e.remote.path().join("big"), vec![b'a'; 3 * 1024 * 1024]).unwrap();
    let req = json!({"key":*e.secret,"tool":"cat","args":{"connection":"web","path":"big"}});
    let mut stream = UnixStream::connect(&path).await.unwrap();
    stream.write_all(format!("{req}\n").as_bytes()).await.unwrap();
    stream.readable().await.unwrap();
    tokio::time::pause();
    sleep(wait).await;
    let mut data = Vec::new();
    stream.read_to_end(&mut data).await.unwrap();
    data
}

#[tokio::test]
async fn socket_abandons_blocked_reply() {
    let data = reply_read_after(IO_TIMEOUT + Duration::from_secs(1)).await;
    assert!(!data.is_empty() && !data.ends_with(b"\n"));
}

#[tokio::test]
async fn socket_waits_for_a_slow_reader() {
    let data = reply_read_after(IO_TIMEOUT - Duration::from_millis(500)).await;
    assert!(data.ends_with(b"\n"));
    assert!(matches!(serde_json::from_slice(&data).unwrap(), Reply::Ok(_)));
}

#[tokio::test]
async fn socket_disconnect_cancels_pending_and_started_commands() {
    for started in [false, true] {
        let (_gate, wait) = tokio::sync::watch::channel(false);
        let e = with_gate(true, true, (!started).then_some(wait), false).await;
        let path = e._local.path().join("tools.sock");
        let _server = serve_socket(e.tools.clone(), path.clone()).await.unwrap();
        let _release = e.answers.hold("");
        let req = json!({"key":*e.secret,"tool":"exec","args":{"connection":"web","command":"example"}});
        let mut stream = UnixStream::connect(&path).await.unwrap();
        stream.write_all(format!("{req}\n").as_bytes()).await.unwrap();
        if started {
            e.started(1).await;
        } else {
            timeout(Duration::from_secs(5), async {
                while e.server.session_opens() == 0 {
                    sleep(Duration::from_millis(5)).await;
                }
            })
            .await
            .unwrap();
        }
        drop(stream);
        timeout(Duration::from_secs(2), async {
            while e.rows().is_empty() {
                sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(e.rows()[0].result, if started { CallResult::RemoteStateUnknown } else { CallResult::Cancelled });
        assert_eq!(!e.answers.requests().is_empty(), started);
    }
}
