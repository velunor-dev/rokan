//! Session channel lifecycle and backpressure against TestServer. Wait for a full receive
//! window before checking a stalled consumer. Only the OpenSSH fixture in e2e_channel.rs can
//! withhold send-window adjustments.

mod common;

use std::sync::mpsc as std_mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bytes::Bytes;
use common::{Script, echo, id, local};
use rokan_ssh::auth::AuthKind;
use rokan_ssh::channel::{ChannelError, ChannelEvent, ChannelOwner, CloseReason, PtyRequest, SessionChannel};
use rokan_ssh::transport::{ConnectSpec, Disconnect, Transport, connect};
use rokan_ssh_testkit::{ServerConfig, TestServer};
use russh::MethodKind::Password;
use tokio::sync::{mpsc, oneshot, watch};

const MIB: u64 = 1024 * 1024;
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
    ChannelOwner::Command(id(1))
}

fn collector() -> (Box<dyn FnMut(ChannelEvent) + Send>, mpsc::UnboundedReceiver<ChannelEvent>) {
    let (tx, rx) = mpsc::unbounded_channel();
    (
        Box::new(move |event| {
            let _ = tx.send(event);
        }),
        rx,
    )
}

async fn exec(transport: &Transport, command: &str) -> Result<(SessionChannel, mpsc::UnboundedReceiver<ChannelEvent>), ChannelError> {
    let (sink, events) = collector();
    let channel = transport.open_session(owner(), None, Some(command.to_owned()), sink).await?;
    Ok((channel, events))
}

async fn until_closed(events: &mut mpsc::UnboundedReceiver<ChannelEvent>) -> Vec<ChannelEvent> {
    let mut seen = Vec::new();
    loop {
        let event = tokio::time::timeout(Duration::from_secs(10), events.recv())
            .await
            .expect("no Closed event in time")
            .expect("sink dropped before Closed");
        let last = matches!(event, ChannelEvent::Closed(_));
        seen.push(event);
        if last {
            return seen;
        }
    }
}

async fn closed_after(transport: &Transport, from: Instant, limit: Duration) -> Duration {
    let mut closed = transport.closed();
    tokio::time::timeout(limit, closed.wait_for(Option::is_some))
        .await
        .expect("transport did not close in time")
        .unwrap();
    assert_eq!(*transport.closed().borrow(), Some(Disconnect::Local));
    from.elapsed()
}

async fn stays_open(transport: &Transport, period: Duration) {
    tokio::time::sleep(period).await;
    assert!(!transport.is_closed());
}

#[tokio::test]
async fn exec_collects_stdout_stderr_exit() {
    let server = server(ServerConfig::default()).await;
    let transport = transport(spec(&server)).await;
    let (_channel, mut events) = exec(&transport, "greet").await.unwrap();
    assert_eq!(
        until_closed(&mut events).await,
        [
            ChannelEvent::Data(Bytes::from_static(b"hello\n")),
            ChannelEvent::Stderr(Bytes::from_static(b"oops\n")),
            ChannelEvent::ExitStatus(3),
            ChannelEvent::Eof,
            ChannelEvent::Closed(CloseReason::Remote),
        ]
    );
    assert_eq!(transport.channel_count(), 0);
}

#[tokio::test]
async fn a_refused_open_is_not_a_rejected_request() {
    let full = server(ServerConfig {
        max_sessions: Some(0),
        ..ServerConfig::default()
    })
    .await;
    let transport = transport(spec(&full)).await;
    let result = exec(&transport, "greet").await;
    assert!(matches!(result, Err(ChannelError::Refused(_))), "{:?}", result.err());
    assert_eq!(full.session_opens(), 1);

    let rejecting = server(ServerConfig {
        reject_exec: true,
        ..ServerConfig::default()
    })
    .await;
    let transport = self::transport(spec(&rejecting)).await;
    let result = exec(&transport, "greet").await;
    assert!(matches!(result, Err(ChannelError::Rejected(_))), "{:?}", result.err());
    assert_eq!(transport.channel_count(), 0);
    assert!(!transport.is_closed());
}

#[tokio::test]
async fn shell_with_pty_resize() {
    let server = server(ServerConfig::default()).await;
    let transport = transport(spec(&server)).await;
    let (sink, mut events) = collector();
    let pty = PtyRequest {
        term: "xterm-256color".to_owned(),
        cols: 80,
        rows: 24,
        width_px: 640,
        height_px: 480,
        utf8: true,
    };
    let channel = transport.open_session(ChannelOwner::Terminal(id(2)), Some(pty), None, sink).await.unwrap();
    echo(&channel, &mut events).await;
    channel.resize(120, 40, 960, 800).await.unwrap();
    let started = Instant::now();
    while server.window_changes().is_empty() {
        assert!(started.elapsed() < Duration::from_secs(2), "no window change recorded");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(server.window_changes(), [(120, 40)]);
    channel.close().await;
    assert_eq!(until_closed(&mut events).await, [ChannelEvent::Closed(CloseReason::Local)]);
    assert_eq!(transport.channel_count(), 0);
    assert_eq!(channel.write(b"x").await, Err(ChannelError::Closed));
    assert_eq!(channel.resize(1, 1, 0, 0).await, Err(ChannelError::Closed));
}

#[tokio::test]
async fn slow_sink_does_not_stall_other_channels() {
    let server = server(ServerConfig::default()).await;
    let transport = transport(spec(&server)).await;
    let received = Arc::new(Mutex::new(0u64));
    let (done_tx, done_rx) = std_mpsc::channel();
    let total = received.clone();
    let slow: Box<dyn FnMut(ChannelEvent) + Send> = Box::new(move |event| {
        std::thread::sleep(Duration::from_millis(50));
        match event {
            ChannelEvent::Data(data) => *total.lock().unwrap() += data.len() as u64,
            ChannelEvent::Closed(reason) => done_tx.send(reason).unwrap(),
            _ => {}
        }
    });
    let _flood = transport.open_session(owner(), None, Some(format!("flood {}", 4 * MIB)), slow).await.unwrap();
    let (echo_channel, mut echoes) = exec(&transport, "echo").await.unwrap();
    let mut samples = Vec::new();
    while done_rx.try_recv().is_err() {
        samples.push(echo(&echo_channel, &mut echoes).await);
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(*received.lock().unwrap(), 4 * MIB);
    assert!(samples.len() >= 50, "only {} samples", samples.len());
    samples.sort();
    let p99 = samples[samples.len() * 99 / 100];
    assert!(p99 < Duration::from_millis(200), "p99 {p99:?}");
}

type Sink = Box<dyn FnMut(ChannelEvent) + Send>;

struct Blocked {
    entered: oneshot::Receiver<()>,
    release: std_mpsc::Sender<()>,
    events: std_mpsc::Receiver<ChannelEvent>,
}

fn blocked_sink() -> (Sink, Blocked) {
    let (entered_tx, entered) = oneshot::channel();
    let (release, release_rx) = std_mpsc::channel::<()>();
    let (events_tx, events) = std_mpsc::channel();
    let mut entered_tx = Some(entered_tx);
    let sink: Sink = Box::new(move |event| {
        if let Some(entered) = entered_tx.take() {
            let _ = entered.send(());
            let _ = release_rx.recv();
        }
        let _ = events_tx.send(event);
    });
    (sink, Blocked { entered, release, events })
}

async fn until(what: &str, done: impl Fn() -> bool) {
    let started = Instant::now();
    while !done() {
        assert!(started.elapsed() < Duration::from_secs(10), "{what}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

async fn flood_fills_one_window(server: &TestServer) {
    until("flood did not fill the window", || server.flooded() >= WINDOW).await;
}

async fn holds_one_window(
    server: &TestServer,
    transport: &Transport,
    entered: oneshot::Receiver<()>,
) -> (SessionChannel, mpsc::UnboundedReceiver<ChannelEvent>) {
    tokio::time::timeout(Duration::from_secs(10), entered)
        .await
        .expect("sink was never entered")
        .unwrap();
    flood_fills_one_window(server).await;
    let (echo_channel, mut echoes) = exec(transport, "echo").await.unwrap();
    for _ in 0..20 {
        echo(&echo_channel, &mut echoes).await;
    }
    assert_eq!(server.flooded(), WINDOW);
    assert!(server.client_closes().is_empty(), "client closed the flooding channel");
    (echo_channel, echoes)
}

#[tokio::test]
async fn blocked_sink_holds_one_window() {
    let server = server(ServerConfig::default()).await;
    let transport = transport(spec(&server)).await;
    let (sink, blocked) = blocked_sink();
    let flood = transport.open_session(owner(), None, Some("flood".to_owned()), sink).await.unwrap();
    let _echo = holds_one_window(&server, &transport, blocked.entered).await;
    drop(flood);
    client_closed(&server, 1).await;
    assert_eq!(server.client_closes(), [WINDOW]);
    blocked.release.send(()).unwrap();
}

#[tokio::test]
async fn blocked_sink_resumes_without_loss() {
    let server = server(ServerConfig::default()).await;
    let transport = transport(spec(&server)).await;
    let (sink, blocked) = blocked_sink();
    let command = format!("flood {}", 80 * MIB);
    let _flood = transport.open_session(owner(), None, Some(command), sink).await.unwrap();
    let _echo = holds_one_window(&server, &transport, blocked.entered).await;
    blocked.release.send(()).unwrap();
    let events = blocked.events;
    let (closed, received) = tokio::task::spawn_blocking(move || {
        let mut received = 0;
        loop {
            match events.recv_timeout(Duration::from_secs(10)).unwrap() {
                ChannelEvent::Data(data) => received += data.len() as u64,
                ChannelEvent::Closed(reason) => return (reason, received),
                _ => {}
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(closed, CloseReason::Remote);
    assert_eq!(received, 80 * MIB);
}

#[tokio::test]
async fn confirm_timeout() {
    let (_gate, request_gate) = watch::channel(false);
    let server = server(ServerConfig {
        request_gate: Some(request_gate),
        ..ServerConfig::default()
    })
    .await;
    let mut spec = spec(&server);
    spec.timeouts.handshake = Duration::from_millis(200);
    let transport = transport(spec).await;
    let (sink, _events) = collector();
    let started = Instant::now();
    let result = transport.open_session(owner(), None, None, sink).await;
    assert!(matches!(result, Err(ChannelError::Timeout)), "{:?}", result.err());
    assert!(started.elapsed() < Duration::from_secs(1), "{:?}", started.elapsed());
    assert_eq!(transport.channel_count(), 0);
    let started = Instant::now();
    while server.client_closes().is_empty() {
        assert!(started.elapsed() < Duration::from_secs(2), "timed out channel was not closed");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn idle_lifecycle() {
    let idle = Duration::from_millis(200);
    let early = Duration::from_millis(150);
    let limit = Duration::from_secs(2);
    let echoing = server(ServerConfig::default()).await;
    let mut spec = local(echoing.port(), vec![AuthKind::Password]);
    spec.timeouts.idle = idle;

    let before = Instant::now();
    let fresh = transport(spec.clone()).await;
    assert!(closed_after(&fresh, before, limit).await >= idle);

    let used = transport(spec.clone()).await;
    let (channel, mut events) = exec(&used, "echo").await.unwrap();
    stays_open(&used, idle * 2).await;
    channel.close().await;
    let closed_at = Instant::now();
    until_closed(&mut events).await;
    assert!(closed_after(&used, closed_at, limit).await >= early);

    let reused = transport(spec.clone()).await;
    let (first, _events) = exec(&reused, "echo").await.unwrap();
    first.close().await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    let (_second, _more) = exec(&reused, "echo").await.unwrap();
    stays_open(&reused, idle * 2).await;
    assert_eq!(reused.channel_count(), 1);

    let rejecting = server(ServerConfig {
        reject_exec: true,
        ..ServerConfig::default()
    })
    .await;
    let mut spec = local(rejecting.port(), vec![AuthKind::Password]);
    spec.timeouts.idle = idle;
    let failed = transport(spec).await;
    let opened_at = Instant::now();
    assert!(matches!(exec(&failed, "echo").await, Err(ChannelError::Rejected(_))));
    assert_eq!(failed.channel_count(), 0);
    closed_after(&failed, opened_at, limit).await;
    assert!(matches!(exec(&failed, "echo").await, Err(ChannelError::TransportLost)));
}

#[tokio::test]
async fn pending_open_counts_as_channel() {
    let (_gate, request_gate) = watch::channel(false);
    let server = server(ServerConfig {
        request_gate: Some(request_gate),
        ..ServerConfig::default()
    })
    .await;
    let mut spec = spec(&server);
    spec.timeouts.idle = Duration::from_millis(200);
    spec.timeouts.handshake = Duration::from_millis(1000);
    let transport = transport(spec).await;
    let (sink, _events) = collector();
    let opening = transport.open_session(owner(), None, None, sink);
    let watch = async {
        stays_open(&transport, Duration::from_millis(600)).await;
        assert_eq!(transport.channel_count(), 1);
    };
    let (result, ()) = tokio::join!(opening, watch);
    assert!(matches!(result, Err(ChannelError::Timeout)));
    let failed_at = Instant::now();
    assert!(closed_after(&transport, failed_at, Duration::from_secs(2)).await >= Duration::from_millis(150));
}

async fn client_closed(server: &TestServer, count: usize) {
    let started = Instant::now();
    while server.client_closes().len() < count {
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "server saw {} client closes",
            server.client_closes().len()
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn late_open_confirmation_is_closed() {
    let (gate, open_gate) = watch::channel(false);
    let server = server(ServerConfig {
        open_gate: Some(open_gate),
        ..ServerConfig::default()
    })
    .await;
    let mut spec = spec(&server);
    spec.timeouts.handshake = Duration::from_millis(200);
    let transport = transport(spec).await;
    let (sink, _events) = collector();
    let result = transport.open_session(owner(), None, None, sink).await;
    assert!(matches!(result, Err(ChannelError::Timeout)), "{:?}", result.err());
    assert_eq!(transport.channel_count(), 0);
    gate.send(true).unwrap();
    client_closed(&server, 1).await;
    assert_eq!(transport.channel_count(), 0);
}

#[tokio::test]
async fn cancelled_open_is_closed() {
    let (gate, request_gate) = watch::channel(false);
    let server = server(ServerConfig {
        request_gate: Some(request_gate),
        ..ServerConfig::default()
    })
    .await;
    let transport = transport(spec(&server)).await;
    let (sink, _events) = collector();
    let opening = transport.open_session(owner(), None, None, sink);
    assert!(tokio::time::timeout(Duration::from_millis(200), opening).await.is_err());
    gate.send(true).unwrap();
    client_closed(&server, 1).await;
    let started = Instant::now();
    while transport.channel_count() > 0 {
        assert!(started.elapsed() < Duration::from_secs(2), "cancelled open still counted");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn cancelled_before_open_confirmation_sends_no_request() {
    let (gate, open_gate) = watch::channel(false);
    let server = server(ServerConfig {
        open_gate: Some(open_gate),
        ..ServerConfig::default()
    })
    .await;
    let transport = transport(spec(&server)).await;
    let (sink, _events) = collector();
    let opening = transport.open_session(owner(), None, Some("echo".to_owned()), sink);
    assert!(tokio::time::timeout(Duration::from_millis(200), opening).await.is_err());
    gate.send(true).unwrap();
    client_closed(&server, 1).await;
    assert!(server.inputs().is_empty(), "exec ran for a cancelled open");
    let started = Instant::now();
    while transport.channel_count() > 0 {
        assert!(started.elapsed() < Duration::from_secs(2), "cancelled open still counted");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn close_ends_a_write_waiting_for_window() {
    let (_gate, data_gate) = watch::channel(false);
    let server = server(ServerConfig {
        data_gate: Some(data_gate),
        window_size: 64 * 1024,
        ..ServerConfig::default()
    })
    .await;
    let transport = transport(spec(&server)).await;
    let (channel, mut events) = exec(&transport, "drain").await.unwrap();
    let data = vec![0u8; MIB as usize];
    let closing = async {
        tokio::time::sleep(Duration::from_millis(300)).await;
        tokio::time::timeout(Duration::from_secs(1), channel.close())
            .await
            .expect("close waited for the stalled write");
    };
    let (written, ()) = tokio::join!(tokio::time::timeout(Duration::from_secs(5), channel.write(&data)), closing);
    assert_eq!(written.expect("stalled write not ended by close"), Err(ChannelError::Closed));
    assert_eq!(until_closed(&mut events).await, [ChannelEvent::Closed(CloseReason::Local)]);
}

#[tokio::test]
async fn dropped_channel_closes() {
    let server = server(ServerConfig::default()).await;
    let mut spec = spec(&server);
    spec.timeouts.idle = Duration::from_millis(200);
    let transport = transport(spec).await;
    let (channel, mut events) = exec(&transport, "echo").await.unwrap();
    echo(&channel, &mut events).await;
    drop(channel);
    let dropped_at = Instant::now();
    assert_eq!(transport.channel_count(), 0);
    assert_eq!(until_closed(&mut events).await, [ChannelEvent::Closed(CloseReason::Local)]);
    client_closed(&server, 1).await;
    assert!(closed_after(&transport, dropped_at, Duration::from_secs(2)).await >= Duration::from_millis(150));
}

#[tokio::test]
async fn cancelled_writes_keep_the_window() {
    let (gate, data_gate) = watch::channel(false);
    let server = server(ServerConfig {
        data_gate: Some(data_gate),
        window_size: 16 * MIB as u32,
        ..ServerConfig::default()
    })
    .await;
    let transport = transport(spec(&server)).await;
    let (channel, _events) = exec(&transport, "drain").await.unwrap();
    let chunk = vec![0u8; 32 * 1024];
    for _ in 0..600 {
        let _ = tokio::time::timeout(Duration::from_millis(2), channel.write(&chunk)).await;
    }
    gate.send(true).unwrap();
    let data = vec![0u8; 24 * MIB as usize];
    let result = tokio::time::timeout(Duration::from_secs(30), channel.write(&data)).await;
    assert_eq!(result.expect("write stalled after cancelled writes"), Ok(()));
}

#[tokio::test]
async fn unconfirmed_channel_holds_one_window() {
    let (_gate, request_gate) = watch::channel(false);
    let server = server(ServerConfig {
        request_gate: Some(request_gate),
        ..ServerConfig::default()
    })
    .await;
    let mut spec = spec(&server);
    spec.timeouts.handshake = Duration::from_secs(2);
    let transport = transport(spec).await;
    let (sink, mut events) = collector();
    let opening = transport.open_session(owner(), None, Some("flood".to_owned()), sink);
    let (result, ()) = tokio::join!(opening, flood_fills_one_window(&server));
    assert!(matches!(result, Err(ChannelError::Timeout)), "{:?}", result.err());
    let after = tokio::time::timeout(Duration::from_secs(5), events.recv())
        .await
        .expect("sink was never dropped");
    assert_eq!(after, None);
    assert_eq!(transport.channel_count(), 0);
    client_closed(&server, 1).await;
    assert_eq!(server.client_closes(), [WINDOW]);
}
