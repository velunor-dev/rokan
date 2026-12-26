use std::io::ErrorKind;
use std::net::ToSocketAddrs;
use std::time::{Duration, Instant};

use rokan_ssh::Endpoint;
use rokan_ssh::transport::{Disconnect, Timeouts};
use rokan_ssh_testkit::{ServerConfig, TestServer};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio::sync::{oneshot, watch};
use tokio::time::timeout;
use uuid::Uuid;

use super::*;
use crate::connections::ConnectionError;
use crate::forwards::{Forward, ForwardDraft, ForwardKind};
use crate::ssh::manager_tests::interrupt_root_change;
use crate::ssh::terminal::tests::rest;
use crate::ssh::{ManagerError, Mode, ReconnectPolicy, SessionEvent, Settings};
use crate::testing::{Fixture, WAIT, draft_of, fast, fixture, fixture_with, server_key};

const MIB: u64 = 1024 * 1024;

struct Events(UnboundedReceiver<SessionEvent>);

impl Events {
    async fn next(&mut self) -> SessionEvent {
        timeout(WAIT, self.0.recv()).await.expect("no forward event").expect("events closed")
    }

    async fn until(&mut self, done: impl Fn(&SessionEvent) -> bool) -> Vec<SessionEvent> {
        let mut seen = Vec::new();
        loop {
            let event = self.next().await;
            let last = done(&event);
            seen.push(event);
            if last {
                return seen;
            }
        }
    }

    async fn quiet(&mut self, period: Duration) {
        if let Ok(Some(event)) = timeout(period, self.0.recv()).await {
            panic!("unexpected {event:?}");
        }
    }
}

fn local(env: &Fixture, bind: &str, port: u16, target: u16) -> Forward {
    Forward {
        id: Uuid::from_u128(9),
        draft: ForwardDraft {
            connection: env.id,
            name: "f".to_owned(),
            kind: ForwardKind::Local,
            bind: bind.to_owned(),
            port,
            target_host: "127.0.0.1".to_owned(),
            target_port: target,
            auto_start: false,
        },
        created_at: 0,
        updated_at: 0,
    }
}

fn remote(env: &Fixture, port: u16, target: u16) -> Forward {
    let mut forward = local(env, "127.0.0.1", port, target);
    forward.draft.kind = ForwardKind::Remote;
    forward
}

fn dynamic(env: &Fixture) -> Forward {
    let mut forward = local(env, "127.0.0.1", free_port("127.0.0.1"), 0);
    forward.draft.kind = ForwardKind::Dynamic;
    forward
}

async fn socks_connect(port: u16, host: &[u8], target: u16) -> (TcpStream, [u8; 10]) {
    let mut client = connect(("127.0.0.1", port)).await;
    let request = [&[5, 1, 0, 5, 1, 0, 3, host.len() as u8][..], host, &target.to_be_bytes()].concat();
    timeout(WAIT, client.write_all(&request)).await.unwrap().unwrap();
    let mut chosen = [0; 2];
    let mut reply = [0; 10];
    timeout(WAIT, async {
        client.read_exact(&mut chosen).await?;
        client.read_exact(&mut reply).await
    })
    .await
    .expect("no SOCKS answer")
    .unwrap();
    assert_eq!(chosen, [5, 0]);
    (client, reply)
}

async fn refused_while_pipelining(running: &RunningForward, host: &[u8], target: u16) -> Vec<u8> {
    let mut client = connect(("127.0.0.1", running.port())).await;
    timeout(WAIT, client.write_all(&[5, 1, 0])).await.unwrap().unwrap();
    let mut chosen = [0; 2];
    timeout(WAIT, client.read_exact(&mut chosen)).await.expect("no method selection").unwrap();
    assert_eq!(chosen, [5, 0]);
    let request = [&[5, 1, 0, 3, host.len() as u8][..], host, &target.to_be_bytes(), b"GET / HTTP/1.1\r\n\r\n"].concat();
    timeout(WAIT, client.write_all(&request)).await.unwrap().unwrap();
    client.shutdown().await.unwrap();
    until(|| running.stats().open == 0, "the refused connection stayed open").await;
    let mut got = Vec::new();
    timeout(WAIT, client.read_to_end(&mut got))
        .await
        .expect("the refused connection was left open")
        .expect("the reply was lost to a reset");
    got
}

fn free_port(ip: &str) -> u16 {
    std::net::TcpListener::bind((ip, 0)).unwrap().local_addr().unwrap().port()
}

fn port_taken(port: u16) -> bool {
    std::net::TcpListener::bind(("127.0.0.1", port)).is_err_and(|error| error.kind() == ErrorKind::AddrInUse)
}

async fn echo_on(port: u16) -> u16 {
    let listener = TcpListener::bind(("127.0.0.1", port)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            tokio::spawn(async move {
                let (mut read, mut write) = socket.split();
                let _ = tokio::io::copy(&mut read, &mut write).await;
            });
        }
    });
    port
}

async fn echo() -> u16 {
    echo_on(0).await
}

async fn start_local(env: &Fixture, target: u16) -> (RunningForward, Events) {
    start(env, &local(env, "127.0.0.1", free_port("127.0.0.1"), target)).await.unwrap()
}

async fn start(env: &Fixture, forward: &Forward) -> Result<(RunningForward, Events), ManagerError> {
    let (tx, events) = unbounded_channel();
    let sink = Box::new(move |event| {
        let _ = tx.send(event);
    });
    let running = env.manager.start_forward(forward, Mode::Interactive, sink).await?;
    Ok((running, Events(events)))
}

async fn connect(addr: impl ToSocketAddrs) -> TcpStream {
    let addr = addr.to_socket_addrs().unwrap().next().unwrap();
    timeout(WAIT, TcpStream::connect(addr)).await.unwrap().unwrap()
}

async fn roundtrip(client: &mut TcpStream) {
    timeout(WAIT, client.write_all(b"ping")).await.unwrap().unwrap();
    let mut got = [0; 4];
    timeout(WAIT, client.read_exact(&mut got)).await.expect("no echo").unwrap();
    assert_eq!(&got, b"ping");
}

async fn echo_exchange(client: &mut TcpStream, len: usize) {
    let data = pattern(len);
    let mut back = vec![0; len];
    let (mut read, mut write) = client.split();
    timeout(WAIT, async { tokio::try_join!(write.write_all(&data), read.read_exact(&mut back)) })
        .await
        .expect("the echo did not come back")
        .unwrap();
    assert!(back == data, "the echo differs");
}

async fn roundtrip_to(addr: impl ToSocketAddrs) {
    roundtrip(&mut connect(addr).await).await;
}

async fn assert_closed(client: &mut TcpStream) {
    let mut buf = [0; 64];
    match timeout(WAIT, client.read(&mut buf)).await.expect("connection left hanging") {
        Ok(0) => {}
        Err(error) if error.kind() == ErrorKind::ConnectionReset => {}
        other => panic!("expected the connection to end, got {other:?}"),
    }
}

pub(crate) async fn until(condition: impl Fn() -> bool, what: &str) {
    let deadline = Instant::now() + WAIT;
    while !condition() {
        assert!(Instant::now() < deadline, "{what}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

pub(crate) fn pattern(len: usize) -> Vec<u8> {
    (0..len).map(|i| (i % 251) as u8).collect()
}

fn closing() -> ServerConfig {
    ServerConfig {
        close_after_target: true,
        ..ServerConfig::default()
    }
}

async fn replying(reply: Vec<u8>) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let reply = reply.clone();
            tokio::spawn(async move { socket.write_all(&reply).await });
        }
    });
    port
}

async fn read_slowly(read: &mut (impl AsyncRead + Unpin)) -> std::io::Result<Vec<u8>> {
    let mut got = Vec::new();
    let mut buf = vec![0; 64 * 1024];
    loop {
        match read.read(&mut buf).await? {
            0 => return Ok(got),
            n => got.extend_from_slice(&buf[..n]),
        }
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
}

fn edit_user_on_recheck(env: &Fixture, also: impl FnOnce() + Send + 'static) {
    let (vault, id) = (env.manager.vault.clone(), env.id);
    *env.manager.before_commit.lock().unwrap() = Some(Box::new(move || {
        {
            let vault = vault.lock().unwrap();
            let mut draft = draft_of(&vault.get_connection(id).unwrap().unwrap());
            draft.user = "v".to_owned();
            vault.update_connection(id, draft).unwrap();
        }
        also();
    }));
}

fn endpoint(port: u16) -> Endpoint {
    Endpoint {
        host: "127.0.0.1".to_owned(),
        port,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn bridge_delivers_what_arrived_after_an_end_or_an_upload_error() {
    for ended in [true, false] {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut client = connect(listener.local_addr().unwrap()).await;
        let (socket, _) = listener.accept().await.unwrap();
        let (channel, mut peer) = tokio::io::duplex(8 * MIB as usize);
        let data: Vec<u8> = (0..4 * MIB).map(|i| (i % 251) as u8).collect();
        peer.write_all(&data).await.unwrap();
        drop(peer);
        let (_end, closed) = watch::channel(ended.then_some(CloseReason::Remote));
        if !ended {
            client.write_all(b"x").await.unwrap();
        }
        let counters = Counters::default();
        let open = Open::new(&counters, "::1", 1);
        let mut got = Vec::new();
        let reading = async {
            client.read_to_end(&mut got).await?;
            client.shutdown().await
        };
        let (_, read) = timeout(WAIT, async { tokio::join!(bridge(socket, channel, closed, &counters, &open.channel), reading) })
            .await
            .expect("the bridge never ended");
        read.unwrap();
        assert!(got == data, "ended {ended}: {} of {} bytes", got.len(), data.len());
        assert_eq!(counters.received.load(Ordering::Relaxed), 4 * MIB);
        assert_eq!(open.channel.received.load(Ordering::Relaxed), 4 * MIB);
        assert_eq!(open.channel.client, "[::1]:1");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn local_forward_tracks_clients_and_keeps_serving_when_locked() {
    let env = fixture(ServerConfig::default(), false, fast()).await;
    let target = echo().await;
    let (running, _events) = start_local(&env, target).await;
    let before = SystemTime::now();
    let mut client = connect(("127.0.0.1", running.port())).await;
    echo_exchange(&mut client, MIB as usize).await;
    until(|| running.stats().sent == MIB && running.stats().received == MIB, "stats never reached 1 MiB").await;
    assert_eq!(running.stats().open, 1);
    let channels = running.channels();
    assert_eq!(channels.len(), 1);
    assert_eq!(channels[0].client, client.local_addr().unwrap().to_string());
    assert_eq!((channels[0].sent, channels[0].received), (MIB, MIB));
    assert!(channels[0].opened >= before && channels[0].opened <= SystemTime::now());
    let second = connect(("127.0.0.1", running.port())).await;
    until(|| running.channels().len() == 2, "the second connection was never listed").await;
    assert_eq!(running.channels()[1].client, second.local_addr().unwrap().to_string());
    drop(client);
    until(|| running.stats().open == 1, "the connection stayed open").await;
    assert_eq!(
        running.channels().iter().map(|channel| channel.client.clone()).collect::<Vec<_>>(),
        [second.local_addr().unwrap().to_string()]
    );
    drop(second);
    until(|| running.stats().open == 0, "the connection stayed open").await;
    assert!(running.channels().is_empty());
    assert_eq!(running.stats().total, 2);
    assert_eq!(env.server.forwards(), vec![("127.0.0.1".to_owned(), u32::from(target)); 2]);

    env.manager.set_locked(true);
    roundtrip_to(("127.0.0.1", running.port())).await;
    roundtrip_to(("127.0.0.1", running.port())).await;
    running.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn forward_shares_the_pool_and_keeps_an_idle_transport() {
    let settings = Settings {
        timeouts: Timeouts {
            idle: Duration::from_millis(200),
            ..Timeouts::default()
        },
        reconnect: fast(),
    };
    let env = fixture_with(ServerConfig::default(), true, settings).await;

    let session = env.open().await;
    let (running, _events) = start_local(&env, echo().await).await;
    roundtrip_to(("127.0.0.1", running.port())).await;
    assert_eq!(env.relay().connections(), 1);
    session.ssh.close();
    tokio::time::sleep(Duration::from_secs(1)).await;
    roundtrip_to(("127.0.0.1", running.port())).await;
    assert_eq!(env.relay().connections(), 1);
    running.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn bind_rejections_precede_dial_and_lock_takes_precedence() {
    let env = fixture(ServerConfig::default(), true, fast()).await;
    let target = echo().await;
    let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = taken.local_addr().unwrap().port();
    let refused = start(&env, &local(&env, "127.0.0.1", port, target)).await;
    assert!(matches!(refused, Err(ManagerError::Forward(ForwardError::PortInUse))), "{:?}", refused.err());
    assert_eq!(env.relay().connections(), 0);

    env.manager.set_locked(true);
    let refused = start(&env, &local(&env, "127.0.0.1", port, target)).await;
    assert!(matches!(refused, Err(ManagerError::Locked)), "{:?}", refused.err());
    env.manager.set_locked(false);

    let port = free_port("127.0.0.1");
    let refused = start(&env, &local(&env, "0.0.0.0", port, target)).await;
    assert!(
        matches!(refused, Err(ManagerError::Profile(ConnectionError::Invalid(ConnectionField::Bind)))),
        "{:?}",
        refused.err()
    );
    let probe = TcpStream::connect(("127.0.0.1", port)).await;
    assert_eq!(probe.unwrap_err().kind(), ErrorKind::ConnectionRefused);
    assert_eq!(env.relay().connections(), 0);

    let (running, _events) = start_local(&env, target).await;
    roundtrip_to(("127.0.0.1", running.port())).await;
    running.stop().await;
    let (running, _events) = start(&env, &local(&env, "::1", free_port("::1"), target)).await.unwrap();
    roundtrip_to(("::1", running.port())).await;
    running.stop().await;
    let taken_port = taken.local_addr().unwrap().port();
    drop(taken);
    let (running, _events) = start(&env, &local(&env, "127.0.0.1", taken_port, target)).await.unwrap();
    roundtrip_to(("127.0.0.1", taken_port)).await;
    running.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn interrupted_root_change_then_lock_refuses_new_forward_clients() {
    let env = fixture(ServerConfig::default(), false, fast()).await;
    let target = replying(b"forwarded".to_vec()).await;
    let (local, _local_events) = start_local(&env, target).await;
    let (dynamic, _dynamic_events) = start(&env, &dynamic(&env)).await.unwrap();

    interrupt_root_change(&mut env.manager.vault.lock().unwrap());
    env.manager.lock_vault();
    assert_closed(&mut connect(("127.0.0.1", local.port())).await).await;
    let mut client = connect(("127.0.0.1", dynamic.port())).await;
    let request = [&[5, 1, 0, 5, 1, 0, 1, 127, 0, 0, 1][..], &target.to_be_bytes()].concat();
    timeout(WAIT, client.write_all(&request)).await.unwrap().unwrap();
    let mut got = Vec::new();
    let _ = timeout(WAIT, client.read_to_end(&mut got)).await.expect("the refused client was left open");
    assert!(got.is_empty() || got == [5, 0, 5, 1, 0, 1, 0, 0, 0, 0, 0, 0], "{got:?}");
    assert!(env.server.forwards().is_empty());
    local.stop().await;
    dynamic.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn interrupted_root_change_during_forward_recheck_refuses_client() {
    let env = fixture(ServerConfig::default(), false, fast()).await;
    let target = replying(b"forwarded".to_vec()).await;
    let (running, _events) = start_local(&env, target).await;
    let manager = env.manager.clone();
    *env.manager.before_commit.lock().unwrap() = Some(Box::new(move || {
        interrupt_root_change(&mut manager.vault.lock().unwrap());
        manager.lock_vault();
    }));

    assert_closed(&mut connect(("127.0.0.1", running.port())).await).await;
    assert!(env.manager.is_locked());
    assert!(env.server.forwards().is_empty());
    running.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn peer_close_ends_a_half_open_connection() {
    let env = fixture(closing(), false, fast()).await;
    let reply = pattern(8 * MIB as usize);
    let target = replying(reply.clone()).await;
    let (running, _events) = start_local(&env, target).await;
    let mut client = connect(("127.0.0.1", running.port())).await;
    let got = timeout(WAIT, read_slowly(&mut client)).await.expect("the connection stayed half-open").unwrap();
    assert!(got == reply, "{} of {} bytes", got.len(), reply.len());
    until(|| running.stats().open == 0, "the connection stayed open").await;
    assert_eq!(running.stats().received, 8 * MIB);
    drop(client);
    running.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn large_reply_reaches_a_slow_reader_that_is_still_uploading() {
    let env = fixture(closing(), false, fast()).await;
    let reply = pattern(8 * MIB as usize);
    let target = replying(reply.clone()).await;
    let (running, _events) = start_local(&env, target).await;
    let (mut read, mut write) = connect(("127.0.0.1", running.port())).await.into_split();
    let upload = tokio::spawn(async move {
        while write.write_all(&[1; 1024]).await.is_ok() {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    });
    let got = timeout(WAIT, read_slowly(&mut read)).await.expect("the reply never ended");
    let got = got.expect("the reply was cut off");
    assert!(got == reply, "{} of {} bytes", got.len(), reply.len());
    upload.abort();
    until(|| running.stats().open == 0, "the connection stayed open").await;
    running.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn local_reset_ends_the_connection() {
    let env = fixture(ServerConfig::default(), false, fast()).await;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let target = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let _held = listener.accept().await;
        std::future::pending::<()>().await
    });
    let (running, _events) = start_local(&env, target).await;
    let client = connect(("127.0.0.1", running.port())).await;
    until(|| env.server.forwards().len() == 1, "the open never reached the server").await;
    client.set_zero_linger().unwrap();
    drop(client);
    until(|| running.stats().open == 0, "the reset connection stayed open").await;
    until(|| !env.server.client_closes().is_empty(), "the channel was never closed").await;
    running.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn early_reply_survives_an_upload_error() {
    let env = fixture(ServerConfig::default(), false, fast()).await;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let target = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        socket.write_all(&[5; 1024]).await.unwrap();
    });
    let (running, _events) = start_local(&env, target).await;
    let client = connect(("127.0.0.1", running.port())).await;
    let (mut read, mut write) = client.into_split();
    let upload = tokio::spawn(async move {
        let chunk = vec![1; 64 * 1024];
        for _ in 0..128 {
            if write.write_all(&chunk).await.is_err() {
                return;
            }
        }
    });
    let mut got = Vec::new();
    let end = timeout(WAIT, read.read_to_end(&mut got)).await.expect("the reply never ended");
    assert!(got == [5; 1024], "{} bytes", got.len());
    assert!(
        end.is_ok() || end.as_ref().is_err_and(|error| error.kind() == ErrorKind::ConnectionReset),
        "{end:?}"
    );
    upload.abort();
    running.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn host_key_revocation_blocks_new_clients_but_preserves_existing_forwards() {
    for remote_listener in [false, true] {
        let policy = ReconnectPolicy {
            initial: Duration::from_millis(10),
            attempts: 1,
            ..ReconnectPolicy::default()
        };
        let env = fixture(ServerConfig::default(), false, policy).await;
        let target = echo().await;
        let port = free_port("127.0.0.1");
        let forward = if remote_listener {
            remote(&env, port, target)
        } else {
            local(&env, "127.0.0.1", port, target)
        };
        let (running, mut events) = start(&env, &forward).await.unwrap();
        let mut first = connect(("127.0.0.1", port)).await;
        roundtrip(&mut first).await;
        env.manager
            .vault
            .lock()
            .unwrap()
            .remove_host_key(&endpoint(env.server.port()), &server_key())
            .unwrap();
        if !remote_listener {
            roundtrip(&mut first).await;
        }
        assert_closed(&mut connect(("127.0.0.1", port)).await).await;
        if remote_listener {
            until(|| !env.server.remote_cancels().is_empty(), "the remote forward was never withdrawn").await;
            assert_eq!(env.server.remote_cancels(), [("127.0.0.1".to_owned(), u32::from(port))]);
        } else {
            assert_eq!(env.server.forwards().len(), 1);
        }
        assert!(matches!(events.next().await, SessionEvent::Disconnected(Disconnect::Local)));
        let seen = events.until(|event| matches!(event, SessionEvent::ReconnectFailed(_))).await;
        assert!(
            matches!(seen.last(), Some(SessionEvent::ReconnectFailed(ManagerError::HostKey { .. }))),
            "remote={remote_listener}: {seen:?}"
        );
        roundtrip(&mut first).await;
        running.stop().await;
        if remote_listener {
            assert_eq!(env.server.remote_cancels().len(), 1);
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn route_edit_moves_new_connections() {
    let env = fixture(ServerConfig::default(), false, fast()).await;
    let target = echo().await;
    let (running, mut events) = start_local(&env, target).await;
    roundtrip_to(("127.0.0.1", running.port())).await;
    let other = TestServer::start(ServerConfig::default()).await;
    {
        let vault = env.manager.vault.lock().unwrap();
        assert!(vault.trust_host_key_if_unknown(&endpoint(other.port()), &server_key()).unwrap());
        let mut draft = draft_of(&vault.get_connection(env.id).unwrap().unwrap());
        draft.port = other.port();
        vault.update_connection(env.id, draft).unwrap();
    }
    let mut moved = connect(("127.0.0.1", running.port())).await;
    assert_closed(&mut moved).await;
    assert!(matches!(events.next().await, SessionEvent::Disconnected(Disconnect::Local)));
    events.until(|event| matches!(event, SessionEvent::Reconnected)).await;
    roundtrip_to(("127.0.0.1", running.port())).await;
    assert_eq!(other.forwards(), [("127.0.0.1".to_owned(), u32::from(target))]);
    assert_eq!(env.server.forwards().len(), 1);
    running.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn route_edits_during_recheck_only_move_unlocked_forwards() {
    for lock in [false, true] {
        let env = fixture(ServerConfig::default(), false, fast()).await;
        let (running, mut events) = start_local(&env, echo().await).await;
        let manager = env.manager.clone();
        edit_user_on_recheck(&env, move || {
            if lock {
                manager.set_locked(true)
            }
        });
        if !lock {
            assert_closed(&mut connect(("127.0.0.1", running.port())).await).await;
            assert_eq!(env.server.forwards().len(), 0);
            assert!(matches!(events.next().await, SessionEvent::Disconnected(Disconnect::Local)));
            events.until(|event| matches!(event, SessionEvent::Reconnected)).await;
        }
        roundtrip_to(("127.0.0.1", running.port())).await;
        if lock {
            assert!(env.manager.is_locked());
            events.quiet(Duration::from_millis(500)).await;
        }
        running.stop().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn old_transport_idles_while_its_last_connection_lingers() {
    let settings = Settings {
        timeouts: Timeouts {
            idle: Duration::from_millis(200),
            ..Timeouts::default()
        },
        reconnect: fast(),
    };
    let env = fixture_with(closing(), false, settings).await;
    let other = TestServer::start(closing()).await;
    let target = replying(b"hi".to_vec()).await;
    let (running, mut events) = start_local(&env, target).await;
    let mut lingering = connect(("127.0.0.1", running.port())).await;
    let mut hi = [0; 2];
    timeout(WAIT, lingering.read_exact(&mut hi)).await.unwrap().unwrap();
    assert_closed(&mut lingering).await;
    {
        let vault = env.manager.vault.lock().unwrap();
        assert!(vault.trust_host_key_if_unknown(&endpoint(other.port()), &server_key()).unwrap());
        let mut draft = draft_of(&vault.get_connection(env.id).unwrap().unwrap());
        draft.port = other.port();
        vault.update_connection(env.id, draft).unwrap();
    }
    assert_closed(&mut connect(("127.0.0.1", running.port())).await).await;
    events.until(|event| matches!(event, SessionEvent::Reconnected)).await;
    until(|| env.server.open_connections() == 0, "the old transport never idled").await;
    assert_eq!(running.stats().open, 1, "the lingering connection ended before the old transport idled");
    drop(lingering);
    running.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn forward_closes_new_clients_until_reconnected() {
    let env = fixture(ServerConfig::default(), true, fast()).await;
    let (running, mut events) = start_local(&env, echo().await).await;
    env.manager.set_locked(true);
    env.relay().cut();
    assert!(matches!(events.next().await, SessionEvent::Disconnected(_)));
    env.relay().restore();
    events.quiet(Duration::from_secs(1)).await;
    assert_eq!(env.relay().connections(), 1);
    env.manager.set_locked(false);
    assert!(matches!(events.next().await, SessionEvent::Reconnecting { attempt: 0, .. }));
    events.until(|event| matches!(event, SessionEvent::Reconnected)).await;
    roundtrip_to(("127.0.0.1", running.port())).await;

    env.relay().cut();
    assert!(matches!(events.next().await, SessionEvent::Disconnected(_)));
    let mut client = connect(("127.0.0.1", running.port())).await;
    assert_closed(&mut client).await;
    assert!(port_taken(running.port()));

    assert!(matches!(events.next().await, SessionEvent::Reconnecting { attempt: 0, .. }));
    env.relay().restore();
    let seen = events.until(|event| matches!(event, SessionEvent::Reconnected)).await;
    assert!(
        seen.iter()
            .all(|event| matches!(event, SessionEvent::Reconnecting { .. } | SessionEvent::Reconnected)),
        "{seen:?}"
    );
    roundtrip_to(("127.0.0.1", running.port())).await;
    running.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn reconnect_gives_up_and_a_restart_recovers() {
    let policy = ReconnectPolicy {
        initial: Duration::from_millis(10),
        attempts: 2,
        ..ReconnectPolicy::default()
    };
    let env = fixture(ServerConfig::default(), true, policy).await;
    let target = echo().await;
    let forward = local(&env, "127.0.0.1", free_port("127.0.0.1"), target);
    let (running, mut events) = start(&env, &forward).await.unwrap();
    env.relay().cut();
    events.until(|event| matches!(event, SessionEvent::ReconnectFailed(_))).await;
    assert!(port_taken(running.port()));
    assert_closed(&mut connect(("127.0.0.1", running.port())).await).await;
    running.stop().await;
    env.relay().restore();
    let (running, _events) = start(&env, &forward).await.unwrap();
    roundtrip_to(("127.0.0.1", running.port())).await;
    running.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn stop_releases_everything_before_returning() {
    let (gate, open_gate) = watch::channel(true);
    let config = ServerConfig {
        open_gate: Some(open_gate),
        ..ServerConfig::default()
    };
    let env = fixture(config, false, fast()).await;
    let target = echo().await;
    let (running, events) = start_local(&env, target).await;
    let port = running.port();
    let mut copying = connect(("127.0.0.1", port)).await;
    roundtrip(&mut copying).await;
    gate.send_replace(false);
    let mut opening = connect(("127.0.0.1", port)).await;
    until(|| env.server.forwards().len() == 2, "the second open never reached the server").await;
    assert!(env.server.client_closes().is_empty());
    running.stop().await;
    assert!(std::net::TcpListener::bind(("127.0.0.1", port)).is_ok(), "the port is still taken");
    assert_closed(&mut copying).await;
    assert_closed(&mut opening).await;
    until(|| env.server.client_closes().len() == 1, "the copying channel was never closed").await;
    gate.send_replace(true);
    until(|| env.server.client_closes().len() == 2, "the late open was never closed").await;
    let Events(mut events) = events;
    assert!(rest(&mut events).await.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn dropped_start_leaves_nothing() {
    let env = fixture(ServerConfig::default(), true, fast()).await;
    env.relay().blackhole();
    let target = echo().await;
    let port = free_port("127.0.0.1");
    let forward = local(&env, "127.0.0.1", port, target);
    {
        let starting = start(&env, &forward);
        tokio::pin!(starting);
        tokio::select! {
            started = &mut starting => panic!("started through a black hole: {:?}", started.err()),
            () = until(|| env.relay().connections() == 1, "the dial never began") => {}
        }
        assert!(port_taken(port));
    }
    until(|| std::net::TcpListener::bind(("127.0.0.1", port)).is_ok(), "the port was never released").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn unreachable_target_closes_only_that_connection() {
    let env = fixture(ServerConfig::default(), false, fast()).await;
    let target = free_port("127.0.0.1");
    let (running, _events) = start_local(&env, target).await;
    assert_closed(&mut connect(("127.0.0.1", running.port())).await).await;
    until(|| running.stats().open == 0 && running.stats().total == 1, "the refused connection stayed open").await;
    echo_on(target).await;
    roundtrip_to(("127.0.0.1", running.port())).await;
    assert_eq!(running.stats().total, 2);
    running.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn remote_forward_reaches_local_target_until_cancelled() {
    let env = fixture(ServerConfig::default(), false, fast()).await;
    let target = echo().await;
    let port = free_port("127.0.0.1");
    let (running, _events) = start(&env, &remote(&env, port, target)).await.unwrap();
    assert_eq!(running.port(), port);
    assert_eq!(env.server.remote_forwards(), [("127.0.0.1".to_owned(), u32::from(port))]);
    let mut client = connect(("127.0.0.1", port)).await;
    echo_exchange(&mut client, MIB as usize).await;
    until(|| running.stats().sent == MIB && running.stats().received == MIB, "stats never reached 1 MiB").await;
    assert_eq!(running.stats().total, 1);
    let channels = running.channels();
    assert_eq!(
        channels
            .iter()
            .map(|channel| (channel.client.clone(), channel.sent, channel.received))
            .collect::<Vec<_>>(),
        [(client.local_addr().unwrap().to_string(), MIB, MIB)]
    );

    assert_eq!(env.server.forward_listeners(), 1);
    running.stop().await;
    assert_eq!(env.server.remote_cancels(), [("127.0.0.1".to_owned(), u32::from(port))]);
    assert_eq!(env.server.forward_listeners(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn remote_forward_refused_by_server() {
    let config = ServerConfig {
        reject_forward: true,
        ..ServerConfig::default()
    };
    let env = fixture(config, false, fast()).await;
    let target = echo().await;
    let refused = start(&env, &remote(&env, free_port("127.0.0.1"), target)).await;
    assert!(matches!(refused, Err(ManagerError::Channel(ChannelError::Rejected(_)))), "{:?}", refused.err());
    assert_eq!(env.server.remote_forwards().len(), 1);
    assert_eq!(env.server.forward_listeners(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn remote_forward_registers_again_after_reconnect() {
    let env = fixture(ServerConfig::default(), true, fast()).await;
    let target = echo().await;
    let port = free_port("127.0.0.1");
    let (running, mut events) = start(&env, &remote(&env, port, target)).await.unwrap();
    roundtrip_to(("127.0.0.1", port)).await;
    env.relay().cut();
    assert!(matches!(events.next().await, SessionEvent::Disconnected(_)));
    env.relay().restore();
    events.until(|event| matches!(event, SessionEvent::Reconnected)).await;
    let registered = env.server.remote_forwards();
    assert!(registered.len() >= 2, "{registered:?}");
    assert!(
        registered.iter().all(|forward| *forward == ("127.0.0.1".to_owned(), u32::from(port))),
        "{registered:?}"
    );
    roundtrip_to(("127.0.0.1", port)).await;
    running.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn remote_forward_local_target_down() {
    let env = fixture(ServerConfig::default(), false, fast()).await;
    let target = free_port("127.0.0.1");
    let port = free_port("127.0.0.1");
    let (running, _events) = start(&env, &remote(&env, port, target)).await.unwrap();
    assert_closed(&mut connect(("127.0.0.1", port)).await).await;
    until(|| running.stats().open == 0 && running.stats().total == 1, "the refused connection stayed open").await;
    echo_on(target).await;
    roundtrip_to(("127.0.0.1", port)).await;
    assert_eq!(env.server.remote_forwards().len(), 1);
    assert_eq!(running.stats().total, 2);
    running.stop().await;
}

#[cfg(target_os = "linux")]
async fn silent_target() -> (&'static str, u16, impl Sized) {
    let socket = tokio::net::TcpSocket::new_v4().unwrap();
    socket.bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let listener = socket.listen(0).unwrap();
    let addr = listener.local_addr().unwrap();
    let mut queued = Vec::new();
    while let Ok(client) = timeout(Duration::from_millis(200), TcpStream::connect(addr)).await {
        queued.push(client.unwrap());
    }
    ("127.0.0.1", addr.port(), (listener, queued))
}

#[cfg(not(target_os = "linux"))]
async fn silent_target() -> (&'static str, u16, impl Sized) {
    ("127.0.0.2", 9, ())
}

#[tokio::test(flavor = "multi_thread")]
async fn stop_during_a_target_connect_leaves_no_connection() {
    let settings = Settings {
        timeouts: Timeouts {
            connect: Duration::from_secs(300),
            ..Timeouts::default()
        },
        reconnect: fast(),
    };
    let env = fixture_with(ServerConfig::default(), false, settings).await;
    let port = free_port("127.0.0.1");
    let (host, target, _queued) = silent_target().await;
    let mut forward = remote(&env, port, target);
    forward.draft.target_host = host.to_owned();
    let (running, _events) = start(&env, &forward).await.unwrap();
    let mut client = connect(("127.0.0.1", port)).await;
    until(|| running.stats().open == 1, "the forwarded channel never arrived").await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(running.stats().open, 1, "the target connect ended on its own");
    timeout(WAIT, running.stop()).await.expect("stop waited for the target connect");
    assert_closed(&mut client).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn slow_local_target_holds_the_server_back() {
    let env = fixture(ServerConfig::default(), false, fast()).await;
    let len = 64 * MIB as usize;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let target = listener.local_addr().unwrap().port();
    let (go, read_now) = oneshot::channel::<()>();
    let reader = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await?;
        let _ = read_now.await;
        let mut got = vec![0; len];
        socket.read_exact(&mut got).await?;
        Ok::<_, std::io::Error>(got)
    });
    let port = free_port("127.0.0.1");
    let (running, _events) = start(&env, &remote(&env, port, target)).await.unwrap();
    let mut probe = local(&env, "127.0.0.1", free_port("127.0.0.1"), echo().await);
    probe.id = Uuid::from_u128(10);
    let (probe, _probe_events) = start(&env, &probe).await.unwrap();
    let data = pattern(len);
    let mut client = connect(("127.0.0.1", port)).await;
    let writer = tokio::spawn({
        let data = data.clone();
        async move { client.write_all(&data).await.map(|()| client) }
    });
    until(|| running.stats().received > 0, "nothing reached the target").await;
    let mut roundtrips = connect(("127.0.0.1", probe.port())).await;
    for _ in 0..50 {
        roundtrip(&mut roundtrips).await;
    }
    assert!(!writer.is_finished(), "64 MiB went into a target that does not read");
    assert_eq!(running.stats().open, 1);
    go.send(()).unwrap();
    let got = timeout(Duration::from_secs(120), reader).await.expect("the target never got 64 MiB");
    let got = got.unwrap().expect("the target connection failed");
    assert!(got == data, "the target got different bytes");
    let _client = timeout(WAIT, writer).await.expect("the write never ended").unwrap().unwrap();
    probe.stop().await;
    running.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn early_channel_of_a_new_registration_survives_its_install() {
    let config = ServerConfig {
        early_open: true,
        ..ServerConfig::default()
    };
    let env = fixture(config, true, fast()).await;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let target = listener.local_addr().unwrap().port();
    let (reached, mut arrived) = unbounded_channel();
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            let _ = reached.send(socket);
        }
    });
    let (running, mut events) = start(&env, &remote(&env, free_port("127.0.0.1"), target)).await.unwrap();
    let _first = timeout(WAIT, arrived.recv())
        .await
        .expect("the first early channel never reached the target")
        .unwrap();
    env.manager.wait_for_arrival.store(true, Ordering::SeqCst);
    env.relay().cut();
    assert!(matches!(events.next().await, SessionEvent::Disconnected(_)));
    env.relay().restore();
    events.until(|event| matches!(event, SessionEvent::Reconnected)).await;
    let _second = timeout(WAIT, arrived.recv())
        .await
        .expect("the new registration's early channel was dropped")
        .unwrap();
    running.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn stale_notice_withdraws_the_remote_forward_at_once() {
    let env = fixture(ServerConfig::default(), false, fast()).await;
    let target = echo().await;
    let port = free_port("127.0.0.1");
    let (running, mut events) = start(&env, &remote(&env, port, target)).await.unwrap();
    let (entered, inside) = std::sync::mpsc::channel();
    let (release, held) = std::sync::mpsc::channel::<()>();
    *env.manager.before_commit.lock().unwrap() = Some(Box::new(move || {
        let _ = entered.send(());
        let _ = held.recv();
    }));
    let _lingering = connect(("127.0.0.1", port)).await;
    until(|| inside.try_recv().is_ok(), "the first re-check never reached its trust read").await;
    env.manager
        .vault
        .lock()
        .unwrap()
        .remove_host_key(&endpoint(env.server.port()), &server_key())
        .unwrap();
    assert_closed(&mut connect(("127.0.0.1", port)).await).await;
    assert!(matches!(events.next().await, SessionEvent::Disconnected(Disconnect::Local)));
    until(|| !env.server.remote_cancels().is_empty(), "the registration outlived the detach").await;
    drop(release);
    running.stop().await;
}

const SUCCEEDED: [u8; 10] = [5, 0, 0, 1, 0, 0, 0, 0, 0, 0];

#[tokio::test(flavor = "multi_thread")]
async fn dynamic_forward_rejects_nul_and_recovers_after_target_refusal() {
    let env = fixture(ServerConfig::default(), true, fast()).await;
    let target = echo().await;
    let (running, mut events) = start(&env, &dynamic(&env)).await.unwrap();
    let (mut refused, reply) = socks_connect(running.port(), b"local\0host", target).await;
    assert_eq!(reply[..2], [5, 8], "{reply:?}");
    assert_closed(&mut refused).await;
    assert!(env.server.forwards().is_empty(), "{:?}", env.server.forwards());
    let (mut client, reply) = socks_connect(running.port(), b"localhost", target).await;
    assert_eq!(reply, SUCCEEDED);
    roundtrip(&mut client).await;
    assert_eq!(env.server.forwards(), [("localhost".to_owned(), u32::from(target))]);
    assert_eq!(env.relay().connections(), 1);
    events.quiet(Duration::from_millis(100)).await;

    echo_exchange(&mut client, 64 * 1024).await;

    let (mut refused, reply) = socks_connect(running.port(), b"localhost", free_port("127.0.0.1")).await;
    assert_eq!(reply[1], 5, "{reply:?}");
    assert_closed(&mut refused).await;
    let (mut client, reply) = socks_connect(running.port(), b"localhost", echo().await).await;
    assert_eq!(reply, SUCCEEDED);
    roundtrip(&mut client).await;
    running.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn dynamic_refusals_reach_a_pipelining_client() {
    let env = fixture(ServerConfig::default(), false, fast()).await;
    let (running, _events) = start(&env, &dynamic(&env)).await.unwrap();
    let refused = refused_while_pipelining(&running, b"local\0host", echo().await).await;
    assert_eq!(refused, [5, 8, 0, 1, 0, 0, 0, 0, 0, 0]);
    let refused = refused_while_pipelining(&running, b"localhost", free_port("127.0.0.1")).await;
    assert_eq!(refused, [5, 5, 0, 1, 0, 0, 0, 0, 0, 0]);
    running.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn stale_attachment_answers_a_general_failure() {
    let env = fixture(ServerConfig::default(), false, fast()).await;
    let target = echo().await;
    let (running, mut events) = start(&env, &dynamic(&env)).await.unwrap();
    edit_user_on_recheck(&env, || {});
    let (mut refused, reply) = socks_connect(running.port(), b"localhost", target).await;
    assert_eq!(reply, [5, 1, 0, 1, 0, 0, 0, 0, 0, 0]);
    assert_closed(&mut refused).await;
    assert!(env.server.forwards().is_empty(), "{:?}", env.server.forwards());
    assert!(matches!(events.next().await, SessionEvent::Disconnected(Disconnect::Local)));
    events.until(|event| matches!(event, SessionEvent::Reconnected)).await;
    let (mut client, reply) = socks_connect(running.port(), b"localhost", target).await;
    assert_eq!(reply, SUCCEEDED);
    roundtrip(&mut client).await;
    running.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn stalled_negotiation_times_out() {
    let deadline = Duration::from_secs(2);
    let settings = Settings {
        timeouts: Timeouts {
            connect: deadline,
            ..Timeouts::default()
        },
        reconnect: fast(),
    };
    let env = fixture_with(ServerConfig::default(), false, settings).await;
    let target = echo().await;
    let (running, _events) = start(&env, &dynamic(&env)).await.unwrap();
    let began = Instant::now();
    let mut stalled = connect(("127.0.0.1", running.port())).await;
    timeout(WAIT, stalled.write_all(&[5])).await.unwrap().unwrap();
    let closing = tokio::spawn(async move {
        let mut buf = [0; 8];
        let end = stalled.read(&mut buf).await;
        (end, began.elapsed())
    });
    let (mut client, reply) = socks_connect(running.port(), b"localhost", target).await;
    assert_eq!(reply, SUCCEEDED);
    roundtrip(&mut client).await;
    let served = began.elapsed();
    drop(client);
    let (end, closed) = timeout(WAIT, closing).await.expect("the stalled connection was never closed").unwrap();
    assert!(
        matches!(&end, Ok(0)) || end.as_ref().is_err_and(|error| error.kind() == ErrorKind::ConnectionReset),
        "{end:?}"
    );
    assert!(
        served < closed,
        "the other connection finished after {served:?}, the stalled one closed after {closed:?}"
    );
    assert!(closed >= deadline && closed < deadline + Duration::from_secs(1), "closed after {closed:?}");
    until(|| running.stats().open == 0, "a connection stayed open").await;
    assert_eq!(running.stats().total, 2);
    running.stop().await;
}
