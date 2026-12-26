//! Stream channel lifecycle and flow control against TestServer. Its peer respects SSH windows,
//! so channel.rs tests queue overflow directly. Keep the shared handshake deadline for late
//! confirmations since it also bounds connection setup.

mod common;

use std::io::ErrorKind;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::task::{Context, Poll, Waker};
use std::time::{Duration, Instant};

use common::{Script, id, local};
use rokan_ssh::auth::AuthKind;
use rokan_ssh::channel::{ChannelError, ChannelOwner, CloseReason};
use rokan_ssh::stream::{StreamChannel, StreamTarget};
use rokan_ssh::transport::{ConnectSpec, Transport, connect};
use rokan_ssh_testkit::{ServerConfig, TestServer};
use russh::MethodKind::Password;
use tokio::io::{AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpListener;
#[cfg(unix)]
use tokio::net::UnixListener;
use tokio::sync::{mpsc, watch};

const MIB: usize = 1024 * 1024;
const WINDOW: u64 = rokan_ssh::transport::WINDOW as u64;

async fn server(config: ServerConfig) -> TestServer {
    TestServer::start(ServerConfig {
        methods: vec![vec![Password]],
        ..config
    })
    .await
}

fn spec(server: &TestServer) -> ConnectSpec {
    local(server.port(), vec![AuthKind::Password])
}

async fn transport(spec: ConnectSpec) -> Transport {
    connect(spec, Arc::new(Script::default())).await.unwrap()
}

fn owner() -> ChannelOwner {
    ChannelOwner::Forward(id(1))
}

async fn subsystem(transport: &Transport, name: &str) -> Result<StreamChannel, ChannelError> {
    transport.open_stream(owner(), StreamTarget::Subsystem(name.to_owned())).await
}

async fn until(what: &str, limit: Duration, done: impl Fn() -> bool) {
    let started = Instant::now();
    while !done() {
        assert!(started.elapsed() < limit, "{what}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

async fn client_closed(server: &TestServer, count: usize) {
    until("client did not close the channel", Duration::from_secs(5), || {
        server.client_closes().len() >= count
    })
    .await;
}

async fn within<T>(future: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(5), future).await.expect("timed out")
}

async fn roundtrip(stream: &mut StreamChannel) {
    within(stream.write_all(b"ping")).await.unwrap();
    let mut got = [0u8; 4];
    within(stream.read_exact(&mut got)).await.unwrap();
    assert_eq!(&got, b"ping");
}

#[tokio::test]
async fn subsystem_echo_roundtrip() {
    let server = server(ServerConfig::default()).await;
    let transport = transport(spec(&server)).await;
    let mut stream = subsystem(&transport, "echo").await.unwrap();
    let data = (0..200 * 1024).map(|i| (i % 251) as u8).collect::<Vec<_>>();
    stream.write_all(&data).await.unwrap();
    stream.shutdown().await.unwrap();
    let mut back = Vec::new();
    within(stream.read_to_end(&mut back)).await.unwrap();
    assert!(back == data, "echoed {} bytes differ", back.len());
    assert_eq!(within(stream.read(&mut [0u8; 16])).await.unwrap(), 0);
    until("stream did not end", Duration::from_secs(1), || stream.ended() == Some(CloseReason::Remote)).await;
}

#[tokio::test]
async fn reply_after_our_eof_is_read() {
    let server = server(ServerConfig::default()).await;
    let transport = transport(spec(&server)).await;
    let mut stream = subsystem(&transport, "count").await.unwrap();
    stream.write_all(&vec![7u8; 100_000]).await.unwrap();
    stream.shutdown().await.unwrap();
    let mut reply = String::new();
    within(stream.read_to_string(&mut reply)).await.unwrap();
    assert_eq!(reply, "100000");
    assert_eq!(within(stream.read(&mut [0u8; 16])).await.unwrap(), 0);
}

#[tokio::test]
async fn write_after_peer_eof() {
    let server = server(ServerConfig::default()).await;
    let transport = transport(spec(&server)).await;
    let mut stream = subsystem(&transport, "hello").await.unwrap();
    let mut got = Vec::new();
    within(stream.read_to_end(&mut got)).await.unwrap();
    assert_eq!(got, b"hello");
    for _ in 0..2 {
        let read = tokio::time::timeout(Duration::from_secs(1), stream.read(&mut [0u8; 16])).await;
        assert_eq!(read.expect("read after the peer's EOF waited").unwrap(), 0);
    }
    assert_eq!(stream.ended(), None);
    assert_eq!(transport.channel_count(), 1);
    stream.write_all(b"still here").await.unwrap();
    stream.shutdown().await.unwrap();
    until("input not recorded", Duration::from_secs(5), || {
        server.inputs().contains(&b"still here".to_vec())
    })
    .await;
    until("stream did not end", Duration::from_secs(5), || stream.ended() == Some(CloseReason::Remote)).await;
    assert_eq!(transport.channel_count(), 0);
}

#[tokio::test]
async fn write_after_shutdown_is_broken_pipe() {
    let server = server(ServerConfig::default()).await;
    let transport = transport(spec(&server)).await;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (eof_tx, mut eof_rx) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut input = Vec::new();
        let _ = socket.read_to_end(&mut input).await;
        let _ = eof_tx.send(());
        std::future::pending::<()>().await;
    });
    let target = StreamTarget::DirectTcpip {
        host: "127.0.0.1".to_owned(),
        port,
        originator: "127.0.0.1:0".parse().unwrap(),
    };
    let mut stream = transport.open_stream(owner(), target).await.unwrap();
    within(stream.shutdown()).await.unwrap();
    within(stream.shutdown()).await.unwrap();
    within(eof_rx.recv()).await.unwrap();
    assert_eq!(within(stream.write(b"late")).await.unwrap_err().kind(), ErrorKind::BrokenPipe);
    assert_eq!(stream.ended(), None);
}

#[tokio::test]
async fn completed_shutdown_survives_peer_close() {
    let server = server(ServerConfig::default()).await;
    let transport = transport(spec(&server)).await;
    let mut stream = subsystem(&transport, "echo").await.unwrap();
    let mut cx = Context::from_waker(Waker::noop());
    assert!(Pin::new(&mut stream).poll_shutdown(&mut cx).is_pending());
    until("peer did not close", Duration::from_secs(5), || stream.ended() == Some(CloseReason::Remote)).await;
    assert!(matches!(Pin::new(&mut stream).poll_shutdown(&mut cx), Poll::Ready(Ok(()))));
}

#[tokio::test]
async fn subsystem_rejected() {
    let server = server(ServerConfig::default()).await;
    let transport = transport(spec(&server)).await;
    let result = subsystem(&transport, "nope").await;
    assert_eq!(result.err(), Some(ChannelError::Rejected("subsystem request rejected".to_owned())));
    client_closed(&server, 1).await;
    assert_eq!(transport.channel_count(), 0);
}

#[tokio::test]
async fn direct_tcpip_reaches_target() {
    let server = server(ServerConfig::default()).await;
    let transport = transport(spec(&server)).await;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let (mut read, mut write) = socket.split();
        let _ = tokio::io::copy(&mut read, &mut write).await;
    });
    let target = StreamTarget::DirectTcpip {
        host: "localhost".to_owned(),
        port,
        originator: "127.0.0.1:0".parse().unwrap(),
    };
    let mut stream = transport.open_stream(owner(), target).await.unwrap();
    roundtrip(&mut stream).await;
    assert!(
        server.forwards().contains(&("localhost".to_owned(), u32::from(port))),
        "{:?}",
        server.forwards()
    );
}

#[tokio::test]
async fn direct_tcpip_refused() {
    let server = server(ServerConfig::default()).await;
    let transport = transport(spec(&server)).await;
    let target = StreamTarget::DirectTcpip {
        host: "127.0.0.1".to_owned(),
        port: 0,
        originator: "127.0.0.1:0".parse().unwrap(),
    };
    match transport.open_stream(owner(), target).await.err() {
        Some(ChannelError::Refused(reason)) => assert!(reason.contains("ConnectFailed"), "{reason}"),
        other => panic!("{other:?}"),
    }
}

#[cfg(unix)]
#[tokio::test]
async fn direct_streamlocal_reaches_socket() {
    let server = server(ServerConfig::default()).await;
    let transport = transport(spec(&server)).await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("echo.sock").to_str().unwrap().to_owned();
    let listener = UnixListener::bind(&path).unwrap();
    tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let (mut read, mut write) = socket.split();
        let _ = tokio::io::copy(&mut read, &mut write).await;
    });
    let mut stream = transport.open_stream(owner(), StreamTarget::DirectStreamlocal(path.clone())).await.unwrap();
    roundtrip(&mut stream).await;
    assert_eq!(server.streamlocals(), [path]);
}

#[cfg(unix)]
#[tokio::test]
async fn direct_streamlocal_outside_its_root_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("root");
    std::fs::create_dir(&root).unwrap();
    let server = server(ServerConfig {
        streamlocal_root: Some(root.clone()),
        ..ServerConfig::default()
    })
    .await;
    let transport = transport(spec(&server)).await;
    let inside = root.join("echo.sock").to_str().unwrap().to_owned();
    let outside = dir.path().join("echo.sock").to_str().unwrap().to_owned();
    let climbing = format!("{}/../echo.sock", root.to_str().unwrap());
    let mut listeners = Vec::new();
    for path in [&inside, &outside] {
        let listener = UnixListener::bind(path).unwrap();
        listeners.push(tokio::spawn(async move {
            loop {
                let (mut socket, _) = listener.accept().await.unwrap();
                tokio::spawn(async move {
                    let (mut read, mut write) = socket.split();
                    let _ = tokio::io::copy(&mut read, &mut write).await;
                });
            }
        }));
    }
    for path in [&outside, &climbing] {
        match transport.open_stream(owner(), StreamTarget::DirectStreamlocal(path.clone())).await.err() {
            Some(ChannelError::Refused(reason)) => assert!(reason.contains("AdministrativelyProhibited"), "{reason}"),
            other => panic!("{path}: {other:?}"),
        }
    }
    let mut stream = transport.open_stream(owner(), StreamTarget::DirectStreamlocal(inside.clone())).await.unwrap();
    roundtrip(&mut stream).await;
    assert_eq!(server.streamlocals(), [outside, climbing, inside]);
    listeners.iter().for_each(|listener| listener.abort());
}

#[tokio::test]
async fn unread_stream_holds_one_window() {
    let server = server(ServerConfig::default()).await;
    let transport = transport(spec(&server)).await;
    let mut flood = subsystem(&transport, "flood").await.unwrap();
    until("flood did not start", Duration::from_secs(5), || server.flooded() >= WINDOW / 2).await;
    let mut echo = subsystem(&transport, "echo").await.unwrap();
    for _ in 0..50 {
        roundtrip(&mut echo).await;
        assert!(server.flooded() <= WINDOW, "server sent {} bytes", server.flooded());
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(flood.ended(), None);
    let mut buffer = vec![0u8; 64 * 1024];
    let mut total = 0;
    while total < 80 * MIB {
        let n = within(flood.read(&mut buffer)).await.unwrap();
        assert!(n > 0 && buffer[..n].iter().all(|byte| *byte == 0), "read {n} bytes after {total}");
        total += n;
    }
    assert_eq!(flood.ended(), None);
}

#[tokio::test]
async fn discarded_data_beyond_a_window_is_granted() {
    let server = server(ServerConfig::default()).await;
    let transport = transport(spec(&server)).await;
    let mut stream = subsystem(&transport, "noise").await.unwrap();
    let mut got = Vec::new();
    tokio::time::timeout(Duration::from_secs(10), stream.read_to_end(&mut got))
        .await
        .expect("server stalled on discarded data")
        .unwrap();
    assert_eq!(got, b"done");
}

#[tokio::test]
async fn stalled_echo_resumes_intact() {
    let server = server(ServerConfig::default()).await;
    let transport = transport(spec(&server)).await;
    let (mut read, mut write) = tokio::io::split(subsystem(&transport, "echo").await.unwrap());
    let data = (0..16 * MIB).map(|i| (i % 251) as u8).collect::<Vec<_>>();
    let written = Arc::new(AtomicUsize::new(0));
    let writing = tokio::spawn({
        let (data, written) = (data.clone(), written.clone());
        async move {
            for chunk in data.chunks(64 * 1024) {
                write.write_all(chunk).await.unwrap();
                written.fetch_add(chunk.len(), Ordering::SeqCst);
            }
            write.shutdown().await.unwrap();
            write
        }
    });
    until("writer did not get ahead of the reader", Duration::from_secs(10), || {
        written.load(Ordering::SeqCst) >= 4 * MIB
    })
    .await;
    let mut back = Vec::new();
    tokio::time::timeout(Duration::from_secs(30), read.read_to_end(&mut back))
        .await
        .expect("timed out")
        .unwrap();
    assert!(back == data, "echoed {} bytes differ", back.len());
    let _write = within(writing).await.unwrap();
}

#[tokio::test]
async fn dropped_stream_closes() {
    let server = server(ServerConfig::default()).await;
    let transport = transport(spec(&server)).await;
    let stream = subsystem(&transport, "echo").await.unwrap();
    assert_eq!(transport.channel_count(), 1);
    drop(stream);
    client_closed(&server, 1).await;
    assert_eq!(transport.channel_count(), 0);
}

#[tokio::test]
async fn late_stream_confirmation_is_closed() {
    let (gate, open_gate) = watch::channel(false);
    let server = server(ServerConfig {
        open_gate: Some(open_gate),
        ..ServerConfig::default()
    })
    .await;
    let transport = transport(spec(&server)).await;
    assert_eq!(subsystem(&transport, "echo").await.err(), Some(ChannelError::Timeout));
    gate.send(true).unwrap();
    client_closed(&server, 1).await;
    assert!(server.subsystems().is_empty(), "{:?}", server.subsystems());
    assert_eq!(transport.channel_count(), 0);
}

#[tokio::test]
async fn cancelled_stream_open_is_closed() {
    let (gate, open_gate) = watch::channel(false);
    let server = server(ServerConfig {
        open_gate: Some(open_gate),
        ..ServerConfig::default()
    })
    .await;
    let transport = transport(spec(&server)).await;
    assert!(tokio::time::timeout(Duration::from_millis(200), subsystem(&transport, "echo")).await.is_err());
    gate.send(true).unwrap();
    client_closed(&server, 1).await;
    assert!(server.subsystems().is_empty(), "{:?}", server.subsystems());
    until("cancelled open still counted", Duration::from_secs(2), || transport.channel_count() == 0).await;
}

#[tokio::test]
async fn transport_loss_ends_stream() {
    let server = server(ServerConfig::default()).await;
    let transport = transport(spec(&server)).await;
    let mut stream = subsystem(&transport, "echo").await.unwrap();
    let mut closed = stream.closed();
    server.disconnect_all("bye").await;
    assert_eq!(*within(closed.wait_for(Option::is_some)).await.unwrap(), Some(CloseReason::TransportLost));
    let read = within(stream.read(&mut [0u8; 16])).await;
    assert_eq!(read.unwrap_err().kind(), ErrorKind::ConnectionAborted);
    assert_eq!(stream.write(b"x").await.unwrap_err().kind(), ErrorKind::BrokenPipe);
    assert_eq!(stream.ended(), Some(CloseReason::TransportLost));
}

#[tokio::test]
async fn hold_keeps_an_idle_transport_open() {
    let server = server(ServerConfig::default()).await;
    let mut spec = spec(&server);
    spec.timeouts.idle = Duration::from_millis(200);
    let transport = transport(spec).await;
    let hold = transport.hold(owner()).unwrap();
    let mut closed = transport.closed();
    let idled = tokio::time::timeout(Duration::from_secs(1), closed.wait_for(Option::is_some)).await.is_ok();
    assert!(!idled, "transport closed while held");
    let mut stream = subsystem(&transport, "echo").await.unwrap();
    roundtrip(&mut stream).await;
    drop(stream);
    drop(hold);
    within(closed.wait_for(Option::is_some)).await.expect("transport did not idle out");
}

#[tokio::test]
async fn hold_on_a_closed_transport_is_refused() {
    let server = server(ServerConfig::default()).await;
    let transport = transport(spec(&server)).await;
    transport.close();
    assert_eq!(transport.hold(owner()).err(), Some(ChannelError::TransportLost));
    assert_eq!(transport.channel_count(), 0);
}

#[tokio::test]
async fn closed_reports_the_peer_close_without_a_read() {
    let server = server(ServerConfig::default()).await;
    let transport = transport(spec(&server)).await;
    let mut stream = subsystem(&transport, "hello").await.unwrap();
    within(stream.shutdown()).await.unwrap();
    let mut closed = stream.closed();
    let reason = *within(closed.wait_for(Option::is_some)).await.unwrap();
    assert_eq!(reason, Some(CloseReason::Remote));
}

#[tokio::test]
async fn an_exec_stream_carries_bytes_and_closes_when_dropped() {
    let server = server(ServerConfig::default()).await;
    let transport = transport(spec(&server)).await;
    let mut stream = within(transport.open_stream(owner(), StreamTarget::Exec("cat".to_owned()))).await.unwrap();
    roundtrip(&mut stream).await;
    assert_eq!(server.commands(), [b"cat"]);
    drop(stream);
    client_closed(&server, 1).await;
}
