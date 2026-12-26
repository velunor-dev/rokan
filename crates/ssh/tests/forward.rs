//! Remote forwarding lifecycle and flow control against TestServer. Use early_open to order a
//! server channel open before the forward reply on the wire without relying on timing.

mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use common::{Script, id, local};
use rokan_ssh::auth::AuthKind;
use rokan_ssh::channel::{ChannelError, ChannelOwner};
use rokan_ssh::forward::{Forwarded, RemoteForward};
use rokan_ssh::stream::StreamChannel;
use rokan_ssh::transport::{ConnectSpec, Transport, connect};
use rokan_ssh_testkit::{ServerConfig, Solicited, TestServer, Unsolicited};
use russh::MethodKind::Password;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, watch};

type Accept = Box<dyn FnMut(Forwarded) + Send>;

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

fn collect() -> (Accept, mpsc::UnboundedReceiver<Forwarded>) {
    let (tx, rx) = mpsc::unbounded_channel();
    let accept = Box::new(move |forwarded| {
        let _ = tx.send(forwarded);
    });
    (accept, rx)
}

fn ignore() -> Accept {
    Box::new(|_| {})
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

fn prohibited() -> Solicited {
    Solicited::Rejected("AdministrativelyProhibited".to_owned())
}

async fn until(what: &str, limit: Duration, done: impl Fn() -> bool) {
    let started = Instant::now();
    while !done() {
        assert!(started.elapsed() < limit, "{what}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

async fn within<T>(future: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(5), future).await.expect("timed out")
}

fn already_forwarded() -> ChannelError {
    ChannelError::Rejected("port already forwarded".to_owned())
}

async fn register_once_released(transport: &Transport, port: u16) -> RemoteForward {
    let started = Instant::now();
    loop {
        match within(transport.forward_remote(owner(), "localhost", port, ignore())).await {
            Ok(forward) => return forward,
            Err(error) => assert_eq!(error, already_forwarded()),
        }
        assert!(started.elapsed() < Duration::from_secs(1), "port never released");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

async fn exchange(tcp: &mut TcpStream, stream: &mut StreamChannel, text: &[u8]) {
    within(tcp.write_all(text)).await.unwrap();
    let mut got = vec![0u8; text.len()];
    within(stream.read_exact(&mut got)).await.unwrap();
    assert_eq!(got, text);
    within(stream.write_all(text)).await.unwrap();
    within(tcp.read_exact(&mut got)).await.unwrap();
    assert_eq!(got, text);
}

async fn arrive(port: u16, accepted: &mut mpsc::UnboundedReceiver<Forwarded>) -> (TcpStream, Forwarded) {
    let tcp = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let forwarded = within(accepted.recv()).await.unwrap();
    (tcp, forwarded)
}

#[tokio::test]
async fn remote_forward_delivers_connections() {
    let server = server(ServerConfig::default()).await;
    let transport = transport(spec(&server)).await;
    let (accept, mut accepted) = collect();
    let forward = transport.forward_remote(owner(), "127.0.0.1", 0, accept).await.unwrap();
    let port = forward.port();
    assert_ne!(port, 0);
    let (mut first, mut one) = arrive(port, &mut accepted).await;
    let (mut second, mut two) = arrive(port, &mut accepted).await;
    exchange(&mut first, &mut one.stream, b"first").await;
    exchange(&mut second, &mut two.stream, b"second").await;
    assert_eq!(server.remote_forwards(), [("127.0.0.1".to_owned(), 0)]);
}

#[tokio::test]
async fn forwarded_channel_carries_more_than_a_window() {
    let server = server(ServerConfig::default()).await;
    let transport = transport(spec(&server)).await;
    let (accept, mut accepted) = collect();
    let forward = transport.forward_remote(owner(), "127.0.0.1", 0, accept).await.unwrap();
    let (mut tcp, mut forwarded) = arrive(forward.port(), &mut accepted).await;
    let data = (0..16 * 1024 * 1024).map(|i| (i % 251) as u8).collect::<Vec<_>>();
    let sending = tokio::spawn({
        let data = data.clone();
        async move {
            tcp.write_all(&data).await.unwrap();
            tcp
        }
    });
    let mut got = vec![0u8; data.len()];
    tokio::time::timeout(Duration::from_secs(30), forwarded.stream.read_exact(&mut got))
        .await
        .expect("timed out")
        .unwrap();
    assert!(got == data, "forwarded bytes differ");
    let _tcp = within(sending).await.unwrap();
}

#[tokio::test]
async fn remote_forward_rejected() {
    let server = server(ServerConfig {
        reject_forward: true,
        ..ServerConfig::default()
    })
    .await;
    let transport = transport(spec(&server)).await;
    let port = free_port();
    for requested in [0, port, port] {
        let result = transport.forward_remote(owner(), "127.0.0.1", requested, ignore()).await;
        assert_eq!(result.err(), Some(ChannelError::Rejected("tcpip-forward request rejected".to_owned())));
    }
    assert_eq!(server.remote_forwards().len(), 3);
    assert_eq!(transport.channel_count(), 0);
    assert_eq!(server.forward_listeners(), 0);
}

#[tokio::test]
async fn same_port_twice_is_refused_locally() {
    let server = server(ServerConfig::default()).await;
    let transport = transport(spec(&server)).await;
    let first = transport.forward_remote(owner(), "127.0.0.1", 0, ignore()).await.unwrap();
    let second = transport.forward_remote(owner(), "127.0.0.1", first.port(), ignore()).await;
    assert_eq!(second.err(), Some(ChannelError::Rejected("port already forwarded".to_owned())));
    assert_eq!(server.remote_forwards().len(), 1);
}

#[tokio::test]
async fn colliding_port_grant_is_cancelled() {
    let port = free_port();
    let server = server(ServerConfig {
        forward_port: Some(port.into()),
        ..ServerConfig::default()
    })
    .await;
    let transport = transport(spec(&server)).await;
    let (accept, mut accepted) = collect();
    let first = transport.forward_remote(owner(), "127.0.0.1", port, accept).await.unwrap();
    assert_eq!(first.port(), port);
    let second = transport.forward_remote(owner(), "localhost", 0, ignore()).await;
    assert_eq!(second.err(), Some(ChannelError::Rejected("port already forwarded".to_owned())));
    assert_eq!(server.remote_cancels(), [("localhost".to_owned(), u32::from(port))]);
    assert_eq!(server.forward_listeners(), 1);
    let (mut tcp, mut forwarded) = arrive(port, &mut accepted).await;
    exchange(&mut tcp, &mut forwarded.stream, b"first").await;
}

#[tokio::test]
async fn forward_request_timeout_leaves_no_listener() {
    let (gate, forward_gate) = watch::channel(false);
    let server = server(ServerConfig {
        forward_gate: Some(forward_gate),
        ..ServerConfig::default()
    })
    .await;
    let mut spec = spec(&server);
    spec.timeouts.handshake = Duration::from_millis(200);
    let transport = transport(spec).await;
    let port = free_port();
    let result = transport.forward_remote(owner(), "127.0.0.1", port, ignore()).await;
    assert_eq!(result.err(), Some(ChannelError::Timeout));
    until("server did not listen", Duration::from_secs(1), || server.forward_listeners() == 1).await;
    gate.send(true).unwrap();
    until("listener left behind", Duration::from_secs(1), || server.forward_listeners() == 0).await;
    assert_eq!(server.open_unsolicited(Unsolicited::ForwardedTcpip(port.into())).await, prohibited());
    assert_eq!(transport.channel_count(), 0);
}

#[tokio::test]
async fn a_timed_out_cancel_keeps_the_port_reserved() {
    let (gate, forward_gate) = watch::channel(false);
    let server = server(ServerConfig {
        forward_gate: Some(forward_gate),
        ..ServerConfig::default()
    })
    .await;
    let mut spec = spec(&server);
    let wait = Duration::from_millis(200);
    spec.timeouts.handshake = wait;
    let transport = transport(spec).await;
    let port = free_port();
    let result = transport.forward_remote(owner(), "127.0.0.1", port, ignore()).await;
    assert_eq!(result.err(), Some(ChannelError::Timeout));
    tokio::time::sleep(wait * 3).await;
    let again = transport.forward_remote(owner(), "localhost", port, ignore()).await;
    assert_eq!(again.err(), Some(already_forwarded()));
    gate.send(true).unwrap();
    until("listener left behind", Duration::from_secs(1), || server.forward_listeners() == 0).await;
    assert_eq!(server.remote_cancels(), [("127.0.0.1".to_owned(), port.into())]);
    assert_eq!(
        transport.forward_remote(owner(), "localhost", port, ignore()).await.err(),
        Some(already_forwarded())
    );
    assert_eq!(server.remote_forwards().len(), 1);
}

#[tokio::test]
async fn late_dynamic_grant_is_cancelled_at_the_assigned_port() {
    let (gate, forward_gate) = watch::channel(false);
    let server = server(ServerConfig {
        forward_gate: Some(forward_gate),
        forward_port: Some(45678),
        ..ServerConfig::default()
    })
    .await;
    let mut spec = spec(&server);
    let wait = Duration::from_millis(200);
    spec.timeouts.handshake = wait;
    let transport = transport(spec).await;
    let result = within(transport.forward_remote(owner(), "localhost", 0, ignore())).await;
    assert_eq!(result.err(), Some(ChannelError::Timeout));
    assert_eq!(transport.channel_count(), 0);
    until("server did not listen", Duration::from_secs(1), || server.forward_listeners() == 1).await;
    tokio::time::sleep(wait * 2).await;
    assert!(!transport.is_closed());
    assert!(server.remote_cancels().is_empty());
    gate.send(true).unwrap();
    until("listener left behind", Duration::from_secs(1), || server.forward_listeners() == 0).await;
    within(transport.ping()).await.unwrap();
    assert_eq!(server.remote_cancels(), [("localhost".to_owned(), 45678)]);
}

#[tokio::test]
async fn refused_cancel_of_a_late_dynamic_grant_reserves_its_actual_port() {
    let (gate, forward_gate) = watch::channel(false);
    let (refuse, cancel_gate) = watch::channel(false);
    drop(refuse);
    let server = server(ServerConfig {
        forward_gate: Some(forward_gate),
        cancel_gate: Some(cancel_gate),
        forward_port: Some(45678),
        ..ServerConfig::default()
    })
    .await;
    let mut spec = spec(&server);
    spec.timeouts.handshake = Duration::from_millis(200);
    let transport = transport(spec).await;
    let result = within(transport.forward_remote(owner(), "localhost", 0, ignore())).await;
    assert_eq!(result.err(), Some(ChannelError::Timeout));
    gate.send(true).unwrap();
    until("cancel not sent", Duration::from_secs(1), || server.remote_cancels().len() == 1).await;
    within(transport.ping()).await.unwrap();
    let again = transport.forward_remote(owner(), "127.0.0.1", 45678, ignore()).await;
    assert_eq!(again.err(), Some(already_forwarded()));
    assert_eq!(server.remote_forwards().len(), 1);
}

#[tokio::test]
async fn dropped_forward_request_leaves_no_listener() {
    let (gate, forward_gate) = watch::channel(false);
    let server = server(ServerConfig {
        forward_gate: Some(forward_gate),
        ..ServerConfig::default()
    })
    .await;
    let transport = transport(spec(&server)).await;
    let port = free_port();
    let request = transport.forward_remote(owner(), "127.0.0.1", port, ignore());
    assert!(tokio::time::timeout(Duration::from_millis(200), request).await.is_err());
    until("server did not listen", Duration::from_secs(1), || server.forward_listeners() == 1).await;
    gate.send(true).unwrap();
    until("listener left behind", Duration::from_secs(1), || server.forward_listeners() == 0).await;
    assert_eq!(server.open_unsolicited(Unsolicited::ForwardedTcpip(port.into())).await, prohibited());
    until("abandoned request still counted", Duration::from_secs(1), || transport.channel_count() == 0).await;
}

#[tokio::test]
async fn timed_out_port_stays_reserved_until_its_cancel_resolves() {
    let (gate, forward_gate) = watch::channel(false);
    let server = server(ServerConfig {
        forward_gate: Some(forward_gate),
        ..ServerConfig::default()
    })
    .await;
    let mut spec = spec(&server);
    spec.timeouts.handshake = Duration::from_millis(200);
    let transport = transport(spec).await;
    let port = free_port();
    let result = transport.forward_remote(owner(), "127.0.0.1", port, ignore()).await;
    assert_eq!(result.err(), Some(ChannelError::Timeout));
    let again = within(transport.forward_remote(owner(), "localhost", port, ignore())).await;
    assert_eq!(again.err(), Some(already_forwarded()));
    assert_eq!(server.remote_forwards().len(), 1);
    gate.send(true).unwrap();
    let forward = register_once_released(&transport, port).await;
    assert_eq!(forward.port(), port);
    assert_eq!(server.remote_cancels(), [("127.0.0.1".to_owned(), u32::from(port))]);
    assert_eq!(server.remote_forwards().len(), 2);
    assert_eq!(server.forward_listeners(), 1);
}

#[tokio::test]
async fn withdrawn_port_stays_reserved_until_its_cancel_resolves() {
    let (gate, cancel_gate) = watch::channel(false);
    let server = server(ServerConfig {
        cancel_gate: Some(cancel_gate),
        ..ServerConfig::default()
    })
    .await;
    let transport = transport(spec(&server)).await;
    let port = free_port();
    let forward = transport.forward_remote(owner(), "127.0.0.1", port, ignore()).await.unwrap();
    drop(forward);
    until("cancel not sent", Duration::from_secs(1), || server.remote_cancels().len() == 1).await;
    let again = within(transport.forward_remote(owner(), "localhost", port, ignore())).await;
    assert_eq!(again.err(), Some(already_forwarded()));
    assert_eq!(server.remote_forwards().len(), 1);
    assert_eq!(server.forward_listeners(), 1);
    gate.send(true).unwrap();
    let forward = register_once_released(&transport, port).await;
    assert_eq!(forward.port(), port);
    assert_eq!(server.remote_forwards().len(), 2);
    assert_eq!(server.forward_listeners(), 1);
}

#[tokio::test]
async fn cancel_stops_new_connections_only() {
    let server = server(ServerConfig::default()).await;
    let transport = transport(spec(&server)).await;
    let (accept, mut accepted) = collect();
    let forward = transport.forward_remote(owner(), "127.0.0.1", 0, accept).await.unwrap();
    let port = forward.port();
    let (mut tcp, mut forwarded) = arrive(port, &mut accepted).await;
    within(forward.cancel()).await.unwrap();
    exchange(&mut tcp, &mut forwarded.stream, b"still open").await;
    assert_eq!(server.forward_listeners(), 0);
    assert_eq!(server.open_unsolicited(Unsolicited::ForwardedTcpip(port.into())).await, prohibited());
    assert_eq!(transport.channel_count(), 1);
}

#[tokio::test]
async fn cancel_then_register_again() {
    let server = server(ServerConfig::default()).await;
    let transport = transport(spec(&server)).await;
    let (accept, mut old) = collect();
    let first = transport.forward_remote(owner(), "127.0.0.1", 0, accept).await.unwrap();
    let port = first.port();
    within(first.cancel()).await.unwrap();
    let (accept, mut accepted) = collect();
    let second = transport.forward_remote(owner(), "127.0.0.1", port, accept).await.unwrap();
    assert_eq!(second.port(), port);
    let (mut tcp, mut forwarded) = arrive(port, &mut accepted).await;
    exchange(&mut tcp, &mut forwarded.stream, b"again").await;
    assert!(old.try_recv().is_err());
}

#[tokio::test]
async fn dropped_forward_is_unregistered() {
    let server = server(ServerConfig::default()).await;
    let transport = transport(spec(&server)).await;
    let forward = transport.forward_remote(owner(), "127.0.0.1", 0, ignore()).await.unwrap();
    let port = forward.port();
    assert_eq!(server.forward_listeners(), 1);
    drop(forward);
    assert_eq!(server.open_unsolicited(Unsolicited::ForwardedTcpip(port.into())).await, prohibited());
    until("listener left behind", Duration::from_secs(1), || server.forward_listeners() == 0).await;
    assert_eq!(transport.channel_count(), 0);
}

#[tokio::test]
async fn forward_keeps_transport_from_idling() {
    let server = server(ServerConfig::default()).await;
    let mut spec = spec(&server);
    spec.timeouts.idle = Duration::from_millis(200);
    let transport = transport(spec).await;
    let forward = transport.forward_remote(owner(), "127.0.0.1", 0, ignore()).await.unwrap();
    assert_eq!(transport.channel_count(), 1);
    let mut closed = transport.closed();
    let idled = tokio::time::timeout(Duration::from_millis(600), closed.wait_for(Option::is_some)).await.is_ok();
    assert!(!idled, "transport closed with a forward registered");
    within(forward.cancel()).await.unwrap();
    tokio::time::timeout(Duration::from_secs(1), closed.wait_for(Option::is_some))
        .await
        .expect("transport did not idle out")
        .unwrap();
}

#[tokio::test]
async fn transport_loss_drops_the_callback() {
    let server = server(ServerConfig::default()).await;
    let transport = transport(spec(&server)).await;
    let held = Arc::new(());
    let captured = held.clone();
    let accept: Accept = Box::new(move |_| {
        let _ = &captured;
    });
    let forward = transport.forward_remote(owner(), "127.0.0.1", 0, accept).await.unwrap();
    assert_eq!(Arc::strong_count(&held), 2);
    server.disconnect_all("bye").await;
    until("callback kept after transport loss", Duration::from_secs(1), || Arc::strong_count(&held) == 1).await;
    until("listener outlived its session", Duration::from_secs(1), || server.forward_listeners() == 0).await;
    drop(forward);
}

#[tokio::test]
async fn early_forwarded_channel_is_delivered_after_the_grant() {
    let server = server(ServerConfig {
        early_open: true,
        ..ServerConfig::default()
    })
    .await;
    let transport = transport(spec(&server)).await;
    for round in 0..20 {
        let port = free_port();
        let (accept, mut accepted) = collect();
        let forward = within(transport.forward_remote(owner(), "127.0.0.1", port, accept)).await.unwrap();
        let forwarded = tokio::time::timeout(Duration::from_secs(5), accepted.recv()).await;
        let mut forwarded = forwarded
            .unwrap_or_else(|_| panic!("round {round}: the early channel never reached accept"))
            .unwrap();
        until("the server never saw the confirmation", Duration::from_secs(5), || {
            server.early_confirmed() == round + 1
        })
        .await;
        within(forwarded.stream.write_all(b"early")).await.unwrap();
        let mut got = [0u8; 5];
        within(forwarded.stream.read_exact(&mut got)).await.unwrap();
        assert_eq!(&got, b"early");
        within(forward.cancel()).await.unwrap();
    }
}

#[tokio::test]
async fn early_channel_is_dropped_when_the_request_is_refused() {
    let server = server(ServerConfig {
        early_open: true,
        reject_forward: true,
        ..ServerConfig::default()
    })
    .await;
    let transport = transport(spec(&server)).await;
    let (accept, mut accepted) = collect();
    let result = within(transport.forward_remote(owner(), "127.0.0.1", free_port(), accept)).await;
    assert_eq!(result.err(), Some(ChannelError::Rejected("tcpip-forward request rejected".to_owned())));
    until("the early channel was never admitted", Duration::from_secs(5), || server.early_confirmed() == 1).await;
    until("the early channel was never closed", Duration::from_secs(5), || {
        server.client_closes().len() == 1
    })
    .await;
    assert!(within(accepted.recv()).await.is_none(), "accept was called");
    until("channel still counted", Duration::from_secs(5), || transport.channel_count() == 0).await;
}

#[tokio::test]
async fn a_refused_cancel_reserves_the_port_until_disconnect() {
    let (gate, cancel_gate) = watch::channel(false);
    drop(gate);
    let server = server(ServerConfig {
        cancel_gate: Some(cancel_gate),
        ..ServerConfig::default()
    })
    .await;
    let transport = transport(spec(&server)).await;
    let port = free_port();
    let forward = transport.forward_remote(owner(), "127.0.0.1", port, ignore()).await.unwrap();
    let cancelled = within(forward.cancel()).await;
    assert!(matches!(cancelled, Err(ChannelError::Rejected(_))), "{cancelled:?}");
    for bind in ["127.0.0.1", "localhost"] {
        let again = within(transport.forward_remote(owner(), bind, port, ignore())).await;
        assert_eq!(again.err(), Some(already_forwarded()));
    }
    assert_eq!(server.remote_forwards().len(), 1);
    assert_eq!(server.forward_listeners(), 1);
    assert_eq!(server.open_unsolicited(Unsolicited::ForwardedTcpip(port.into())).await, prohibited());
    let other = free_port();
    let forward = within(transport.forward_remote(owner(), "127.0.0.1", other, ignore())).await.unwrap();
    assert_eq!(forward.port(), other);
    server.disconnect_all("bye").await;
    until("listeners outlived disconnect", Duration::from_secs(1), || server.forward_listeners() == 0).await;
    let fresh = self::transport(spec(&server)).await;
    let forward = fresh.forward_remote(owner(), "localhost", port, ignore()).await.unwrap();
    assert_eq!(forward.port(), port);
}
