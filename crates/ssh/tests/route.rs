//! Proxies, jump chains and disconnect detection against in-process servers, proxies and relays.
//! A jump hop grants window on receipt, so the target hop's channels carry more than one window
//! through it.

mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use common::{Script, hop, id, local, route};
use rokan_ssh::Endpoint;
use rokan_ssh::auth::{AuthError, AuthKind};
use rokan_ssh::channel::{ChannelError, ChannelOwner};
use rokan_ssh::stream::StreamTarget;
use rokan_ssh::transport::{ConnectError, ConnectSpec, Disconnect, ProxyKind, ProxySpec, Transport, connect};
use rokan_ssh_testkit::{HttpProxy, HttpReply, RawKexServer, Relay, ServerConfig, Socks5Proxy, SocksRequest, SocksTarget, TestServer, ed25519_key};
use russh::MethodKind::Password;
use tokio::io::AsyncReadExt;
use tokio::net::TcpListener;

const TARGET: &str = "target.test";
const MIB: usize = 1024 * 1024;

async fn server(seed: u8) -> TestServer {
    TestServer::start(ServerConfig {
        host_key: ed25519_key(seed),
        methods: vec![vec![Password]],
        ..ServerConfig::default()
    })
    .await
}

fn via(kind: ProxyKind, proxy_port: u16, user: Option<&str>, host: &str, port: u16) -> ConnectSpec {
    ConnectSpec {
        proxy: Some(ProxySpec {
            kind,
            endpoint: Endpoint {
                host: "127.0.0.1".to_owned(),
                port: proxy_port,
            },
            user: user.map(str::to_owned),
        }),
        ..route(vec![hop(host, port, "alice", vec![AuthKind::Password])])
    }
}

fn jump_route(jump: u16, host: &str, port: u16) -> ConnectSpec {
    route(vec![
        hop("127.0.0.1", jump, "jumper", vec![AuthKind::Password]),
        hop(host, port, "alice", vec![AuthKind::Password]),
    ])
}

async fn closed_within(transport: &Transport, limit: Duration) -> Disconnect {
    let mut closed = transport.closed();
    let reason = tokio::time::timeout(limit, closed.wait_for(Option::is_some))
        .await
        .expect("transport did not report a disconnect in time")
        .unwrap()
        .clone();
    assert!(transport.is_closed());
    reason.unwrap()
}

#[tokio::test]
async fn via_socks5() {
    let server = server(0xA0).await;
    let proxy = Socks5Proxy::start(None).await;
    let script = Arc::new(Script::default());
    connect(via(ProxyKind::Socks5, proxy.port(), None, TARGET, server.port()), script.clone())
        .await
        .unwrap();
    connect(via(ProxyKind::Socks5, proxy.port(), None, "::1", server.port()), script.clone())
        .await
        .unwrap();
    let targets = proxy.requests().into_iter().map(|r| r.target).collect::<Vec<_>>();
    assert_eq!(
        targets,
        [
            SocksTarget::Domain(TARGET.to_owned(), server.port()),
            SocksTarget::Ip(format!("[::1]:{}", server.port()).parse().unwrap())
        ]
    );
    assert_eq!(script.log().proxy_passwords, 0);
}

#[tokio::test]
async fn via_socks5_with_password() {
    let server = server(0xA0).await;
    let credentials = ("puser".to_owned(), "ppass".to_owned());
    let proxy = Socks5Proxy::start(Some(credentials.clone())).await;
    let script = Arc::new(Script {
        proxy_password: Ok(Some("ppass".to_owned())),
        ..Script::default()
    });
    let spec = via(ProxyKind::Socks5, proxy.port(), Some("puser"), TARGET, server.port());
    connect(spec.clone(), script.clone()).await.unwrap();
    assert_eq!(
        proxy.requests(),
        [SocksRequest {
            credentials: Some(credentials),
            target: SocksTarget::Domain(TARGET.to_owned(), server.port())
        }]
    );
    assert_eq!(script.log().proxy_passwords, 1);

    let cancelled = Arc::new(Script::default());
    let result = connect(spec, cancelled).await;
    assert_eq!(
        result.err(),
        Some(ConnectError::Auth {
            hop: 0,
            error: AuthError::Cancelled
        })
    );
    assert_eq!(proxy.requests().len(), 1);
}

#[tokio::test]
async fn via_http_connect() {
    let server = server(0xA0).await;
    for target in [TARGET, "[::1]"] {
        let proxy = HttpProxy::start(HttpReply::Established).await;
        connect(via(ProxyKind::Http, proxy.port(), None, target, server.port()), Arc::new(Script::default()))
            .await
            .unwrap();
        let request = &proxy.requests()[0];
        let authority = format!("{target}:{}", server.port());
        assert_eq!(request.request_line, format!("CONNECT {authority} HTTP/1.1"));
        assert_eq!(request.header("Host"), Some(authority.as_str()));
        assert_eq!(request.header("Proxy-Authorization"), None);
    }
}

#[tokio::test]
async fn http_connect_with_credentials() {
    let server = server(0xA0).await;
    let proxy = HttpProxy::start(HttpReply::Established).await;
    let script = Arc::new(Script {
        proxy_password: Ok(Some("ppass".to_owned())),
        ..Script::default()
    });
    connect(via(ProxyKind::Http, proxy.port(), Some("puser"), TARGET, server.port()), script.clone())
        .await
        .unwrap();
    let header = proxy.requests()[0].header("Proxy-Authorization").unwrap().to_owned();
    let encoded = header.strip_prefix("Basic ").unwrap();
    assert_eq!(STANDARD.decode(encoded).unwrap(), b"puser:ppass");

    let body = "private-body-text";
    let refusing = HttpProxy::start(HttpReply::Refuse {
        status: 407,
        body: body.to_owned(),
    })
    .await;
    let error = connect(via(ProxyKind::Http, refusing.port(), Some("puser"), TARGET, server.port()), script)
        .await
        .err()
        .unwrap();
    let ConnectError::Proxy { error: text } = &error else {
        panic!("unexpected error {error:?}");
    };
    assert!(text.contains("407"), "{text}");
    for text in [error.to_string(), format!("{error:?}")] {
        assert!(!text.contains("ppass") && !text.contains(encoded) && !text.contains(body), "{text}");
    }
}

#[tokio::test]
async fn http_response_with_trailing_bytes_or_split_across_reads() {
    let server = server(0xA0).await;
    for reply in [HttpReply::ServerBytesInHeaderPacket, HttpReply::HeaderInPieces] {
        let proxy = HttpProxy::start(reply).await;
        let transport = connect(via(ProxyKind::Http, proxy.port(), None, TARGET, server.port()), Arc::new(Script::default()))
            .await
            .unwrap();
        assert!(!transport.is_closed());
    }
}

#[tokio::test]
async fn proxy_timeout() {
    let silent = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = silent.local_addr().unwrap().port();
    for kind in [ProxyKind::Socks5, ProxyKind::Http] {
        let mut spec = via(kind, port, None, TARGET, 22);
        spec.timeouts.connect = Duration::from_millis(200);
        let started = Instant::now();
        let result = connect(spec, Arc::new(Script::default())).await;
        let elapsed = started.elapsed();
        assert_eq!(result.err(), Some(ConnectError::Timeout { hop: 0 }), "{kind:?}");
        assert!(
            elapsed >= Duration::from_millis(200) && elapsed < Duration::from_secs(2),
            "{kind:?} {elapsed:?}"
        );
    }
}

#[tokio::test]
async fn two_hops() {
    let jump = server(0xA1).await;
    let target = server(0xA2).await;
    let script = Arc::new(Script {
        trusted: vec![ed25519_key(0xA1).public_key().clone(), ed25519_key(0xA2).public_key().clone()],
        ..Script::default()
    });
    let transport = connect(jump_route(jump.port(), TARGET, target.port()), script.clone()).await.unwrap();
    assert_eq!(jump.forwards(), [(TARGET.to_owned(), u32::from(target.port()))]);
    assert_eq!(jump.methods_tried(), ["none", "password"]);
    assert_eq!(target.methods_tried(), ["none", "password"]);
    assert_eq!(jump.attempts()[0].user, "jumper");
    assert_eq!(target.attempts()[0].user, "alice");
    let hops = script.log().verified.iter().map(|(hop, _)| *hop).collect::<Vec<_>>();
    assert_eq!(hops, [0, 1]);
    assert_eq!(script.log().passwords, 2);
    assert!(!transport.is_closed());
    transport.close();
    assert!(transport.is_closed());
    assert_eq!(*transport.closed().borrow(), Some(Disconnect::Local));
}

#[tokio::test]
async fn transfer_through_a_jump_exceeds_a_window() {
    let jump = server(0xA1).await;
    let target = server(0xA2).await;
    let transport = connect(jump_route(jump.port(), TARGET, target.port()), Arc::new(Script::default()))
        .await
        .unwrap();
    let mut flood = transport
        .open_stream(ChannelOwner::Forward(id(1)), StreamTarget::Subsystem("flood".to_owned()))
        .await
        .unwrap();
    let mut buffer = vec![0u8; 64 * 1024];
    let mut total = 0;
    while total < 16 * MIB {
        let n = tokio::time::timeout(Duration::from_secs(5), flood.read(&mut buffer))
            .await
            .expect("timed out")
            .unwrap();
        assert!(n > 0 && buffer[..n].iter().all(|byte| *byte == 0), "read {n} bytes after {total}");
        total += n;
    }
    assert_eq!(flood.ended(), None);
}

#[tokio::test]
async fn rejected_jump_sends_no_credentials() {
    let jump = server(0xA1).await;
    let target = server(0xA2).await;
    let script = Arc::new(Script {
        reject_hops: vec![0],
        ..Script::default()
    });
    let result = connect(jump_route(jump.port(), TARGET, target.port()), script.clone()).await;
    assert_eq!(result.err(), Some(ConnectError::HostKeyRejected { hop: 0 }));
    assert!(jump.attempts().is_empty());
    assert!(target.attempts().is_empty());
    assert!(jump.forwards().is_empty());
    let log = script.log();
    assert_eq!(log.passwords, 0);
    assert_eq!(log.verified.iter().map(|(hop, _)| *hop).collect::<Vec<_>>(), [0]);
}

#[tokio::test]
async fn rejected_target_after_jump_auth() {
    let jump = server(0xA1).await;
    let target = server(0xA2).await;
    let script = Arc::new(Script {
        reject_hops: vec![1],
        ..Script::default()
    });
    let result = connect(jump_route(jump.port(), TARGET, target.port()), script.clone()).await;
    assert_eq!(result.err(), Some(ConnectError::HostKeyRejected { hop: 1 }));
    assert_eq!(jump.methods_tried(), ["none", "password"]);
    assert!(target.attempts().is_empty());
    assert_eq!(script.log().passwords, 1);
}

#[tokio::test]
async fn second_hop_timeout() {
    let jump = server(0xA1).await;
    let stalled = RawKexServer::start("ssh-ed25519").await;
    let mut spec = jump_route(jump.port(), TARGET, stalled.port());
    spec.timeouts.handshake = Duration::from_millis(300);
    let started = Instant::now();
    let result = connect(spec, Arc::new(Script::default())).await;
    assert_eq!(result.err(), Some(ConnectError::Timeout { hop: 1 }));
    assert!(started.elapsed() < Duration::from_secs(3));
    assert_eq!(jump.methods_tried(), ["none", "password"]);
}

#[tokio::test]
async fn relay_cut_reports_io() {
    let server = server(0xA0).await;
    let relay = Relay::start(server.port()).await;
    let transport = connect(local(relay.port(), vec![AuthKind::Password]), Arc::new(Script::default()))
        .await
        .unwrap();
    relay.cut();
    let reason = closed_within(&transport, Duration::from_secs(2)).await;
    assert!(matches!(reason, Disconnect::Io(_)), "{reason:?}");
}

async fn blackholed(keepalive: Option<Duration>) -> (TestServer, Relay, Transport, Instant) {
    let server = server(0xA0).await;
    let relay = Relay::start(server.port()).await;
    let mut spec = local(relay.port(), vec![AuthKind::Password]);
    spec.timeouts.keepalive = keepalive;
    spec.timeouts.keepalive_max = 3;
    let transport = connect(spec, Arc::new(Script::default())).await.unwrap();
    relay.blackhole();
    (server, relay, transport, Instant::now())
}

#[tokio::test]
async fn no_keepalive_timeout_when_off() {
    let (_server, _relay, control, silent) = blackholed(Some(Duration::from_millis(100))).await;
    assert_eq!(closed_within(&control, Duration::from_secs(1)).await, Disconnect::KeepaliveTimeout);
    let took = silent.elapsed();
    let (_server, _relay, transport, _) = blackholed(None).await;
    let mut closed = transport.closed();
    if let Ok(reason) = tokio::time::timeout(2 * took, closed.wait_for(Option::is_some)).await {
        panic!("transport closed with keepalives off: {:?}", reason.map(|reason| reason.clone()));
    }
    assert!(!transport.is_closed());
}

async fn drained(server: &TestServer, limit: Duration) {
    let started = Instant::now();
    while server.open_connections() > 0 {
        assert!(started.elapsed() < limit, "server still has {} open connections", server.open_connections());
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn target_disconnect_closes_jump() {
    let jump = server(0xA1).await;
    let target = server(0xA2).await;
    let transport = connect(jump_route(jump.port(), TARGET, target.port()), Arc::new(Script::default()))
        .await
        .unwrap();
    assert_eq!(jump.open_connections(), 1);
    target.disconnect_all("maintenance").await;
    let reason = closed_within(&transport, Duration::from_secs(1)).await;
    assert_eq!(reason, Disconnect::ByServer("maintenance".to_owned()));
    drained(&jump, Duration::from_secs(1)).await;
    drained(&target, Duration::from_secs(1)).await;
}

#[tokio::test]
async fn jump_relay_cut_closes_target() {
    let jump = server(0xA1).await;
    let target = server(0xA2).await;
    let relay = Relay::start(jump.port()).await;
    let transport = connect(jump_route(relay.port(), TARGET, target.port()), Arc::new(Script::default()))
        .await
        .unwrap();
    assert_eq!(target.open_connections(), 1);
    relay.cut();
    let reason = closed_within(&transport, Duration::from_secs(2)).await;
    assert!(matches!(reason, Disconnect::Io(_)), "{reason:?}");
    drained(&target, Duration::from_secs(1)).await;
    drained(&jump, Duration::from_secs(1)).await;
}

#[tokio::test]
async fn ping_measures_a_round_trip() {
    let server = server(0xA0).await;
    let direct = connect(local(server.port(), vec![AuthKind::Password]), Arc::new(Script::default()))
        .await
        .unwrap();
    assert!(direct.ping().await.unwrap() > Duration::ZERO);

    let relay = Relay::start(server.port()).await;
    let mut spec = local(relay.port(), vec![AuthKind::Password]);
    (spec.timeouts.handshake, spec.timeouts.keepalive) = (Duration::from_millis(300), None);
    let silent = connect(spec, Arc::new(Script::default())).await.unwrap();
    relay.blackhole();
    let started = Instant::now();
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(3), silent.ping()).await.unwrap(),
        Err(ChannelError::Timeout)
    );
    assert!(started.elapsed() >= Duration::from_millis(300), "{:?}", started.elapsed());

    let relay = Relay::start(server.port()).await;
    let cut = connect(local(relay.port(), vec![AuthKind::Password]), Arc::new(Script::default()))
        .await
        .unwrap();
    relay.pass_one_then_cut();
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(5), cut.ping()).await.unwrap(),
        Err(ChannelError::TransportLost)
    );
}

#[tokio::test]
async fn the_greeting_of_the_target_decides() {
    let start = |windows: bool| {
        TestServer::start(ServerConfig {
            server_id: windows.then(|| "SSH-2.0-OpenSSH_for_Windows_9.5".to_owned()),
            ..ServerConfig::default()
        })
    };
    let (windows, linux) = (start(true).await, start(false).await);
    for (jump, target, expected) in [
        (None, &windows, true),
        (None, &linux, false),
        (Some(&windows), &linux, false),
        (Some(&linux), &windows, true),
    ] {
        let spec = match jump {
            Some(jump) => jump_route(jump.port(), TARGET, target.port()),
            None => local(target.port(), vec![AuthKind::Password]),
        };
        let transport = connect(spec, Arc::new(Script::default())).await.unwrap();
        assert_eq!(transport.windows(), expected, "jump {}", jump.is_some());
    }
}
