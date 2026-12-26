//! Agent forwarding with TestServer and a temporary Unix agent. Use explicit refusals and
//! follow forbidden requests with a permitted one to prove non-delivery. The unit test in
//! handler.rs forces grant replacement before an old bridge observes revocation.

#![cfg(unix)]

mod common;

use std::io::{ErrorKind, Read};
use std::os::unix::net::UnixStream as Held;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::{Script, echo, hop, id, local, route};
use rokan_ssh::auth::{AgentProbe, AgentSource, AuthKind, probe_agent};
use rokan_ssh::channel::{ChannelError, ChannelEvent, ChannelOwner, PtyRequest, SessionChannel};
use rokan_ssh::stream::StreamTarget;
use rokan_ssh::transport::{ConnectSpec, Disconnect, Timeouts, Transport, connect};
use rokan_ssh_testkit::{AgentOpen, Output, ServerConfig, Solicited, TestServer};
use russh::MethodKind::Password;
use russh::server::Msg;
use russh::{Channel, ChannelMsg};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{mpsc, watch};
use tokio::time::timeout;

const WAIT: Duration = Duration::from_secs(5);
const AGENT_REQUEST: &str = "auth-agent-req@openssh.com";
const IDENTITIES: u8 = 11;
const SIGN: u8 = 13;
const FAILURE: [u8; 5] = [0, 0, 0, 1, 5];
const OVER_CAP: [u8; 4] = [0, 4, 0, 1];

#[derive(Debug, PartialEq, Eq)]
enum Seen {
    Connected(usize),
    Request(usize, Vec<u8>),
    Closed(usize),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Answering,
    Empty,
    Oversized,
    Silent,
}

struct LocalAgent {
    _dir: tempfile::TempDir,
    path: PathBuf,
    seen: mpsc::UnboundedReceiver<Seen>,
    held: Arc<Mutex<Vec<Held>>>,
}

impl LocalAgent {
    fn start(kind: Kind) -> LocalAgent {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("agent.sock");
        let listener = UnixListener::bind(&path).unwrap();
        let (seen_tx, seen) = mpsc::unbounded_channel();
        let held = Arc::<Mutex<Vec<Held>>>::default();
        let keep = held.clone();
        tokio::spawn(async move {
            let mut n = 0;
            while let Ok((stream, _)) = listener.accept().await {
                if kind == Kind::Silent {
                    keep.lock().unwrap().push(stream.into_std().unwrap());
                    let _ = seen_tx.send(Seen::Connected(n));
                } else {
                    let _ = seen_tx.send(Seen::Connected(n));
                    let seen_tx = seen_tx.clone();
                    tokio::spawn(async move {
                        serve(stream, n, kind, &seen_tx).await;
                        let _ = seen_tx.send(Seen::Closed(n));
                    });
                }
                n += 1;
            }
        });
        LocalAgent { _dir: dir, path, seen, held }
    }

    fn closed(&self, n: usize) -> bool {
        let held = self.held.lock().unwrap();
        let mut buffer = vec![0; 64 * 1024];
        loop {
            match (&held[n]).read(&mut buffer) {
                Ok(0) => return true,
                Ok(_) => {}
                Err(error) if error.kind() == ErrorKind::WouldBlock => return false,
                Err(error) => panic!("reading agent connection {n}: {error}"),
            }
        }
    }

    fn source(&self) -> Option<AgentSource> {
        Some(AgentSource::Path(self.path.clone()))
    }

    async fn next(&mut self) -> Seen {
        timeout(WAIT, self.seen.recv()).await.expect("nothing seen by the local agent").unwrap()
    }
}

async fn serve(mut stream: UnixStream, n: usize, kind: Kind, seen: &mpsc::UnboundedSender<Seen>) {
    loop {
        let mut length = [0; 4];
        if stream.read_exact(&mut length).await.is_err() {
            return;
        }
        let mut body = vec![0; u32::from_be_bytes(length) as usize];
        if stream.read_exact(&mut body).await.is_err() {
            return;
        }
        let _ = seen.send(Seen::Request(n, [&length[..], &body].concat()));
        let Some((&type_, rest)) = body.split_first() else {
            return;
        };
        let reply = match kind {
            Kind::Empty => frame(IDENTITIES + 1, &0u32.to_be_bytes()),
            Kind::Oversized => [&OVER_CAP[..], &[0; 16]].concat(),
            _ => frame(type_ + 1, rest),
        };
        if stream.write_all(&reply).await.is_err() {
            return;
        }
    }
}

fn frame(type_: u8, body: &[u8]) -> Vec<u8> {
    let length = u32::try_from(body.len() + 1).unwrap().to_be_bytes();
    [&length[..], &[type_], body].concat()
}

fn prohibited() -> Solicited {
    Solicited::Rejected("AdministrativelyProhibited".to_owned())
}

async fn server(config: ServerConfig) -> TestServer {
    TestServer::start(ServerConfig {
        methods: vec![vec![Password]],
        ..config
    })
    .await
}

fn spec(server: &TestServer, agent: Option<AgentSource>) -> ConnectSpec {
    ConnectSpec {
        agent,
        ..local(server.port(), vec![AuthKind::Password])
    }
}

async fn transport(server: &TestServer, agent: Option<AgentSource>) -> Transport {
    connect(spec(server, agent), Arc::new(Script::default())).await.unwrap()
}

fn pty() -> Option<PtyRequest> {
    Some(PtyRequest {
        term: "xterm-256color".to_owned(),
        cols: 80,
        rows: 24,
        width_px: 0,
        height_px: 0,
        utf8: true,
    })
}

type Opened = (SessionChannel, mpsc::UnboundedReceiver<ChannelEvent>);

async fn try_session(transport: &Transport, owner: ChannelOwner, pty: Option<PtyRequest>, command: Option<&str>) -> Result<Opened, ChannelError> {
    let (events, received) = mpsc::unbounded_channel();
    let sink = Box::new(move |event| {
        let _ = events.send(event);
    });
    let channel = transport.open_session(owner, pty, command.map(str::to_owned), sink).await?;
    Ok((channel, received))
}

async fn session(transport: &Transport, owner: ChannelOwner, pty: Option<PtyRequest>, command: Option<&str>) -> Opened {
    try_session(transport, owner, pty, command).await.unwrap()
}

async fn terminal(transport: &Transport) -> Opened {
    session(transport, ChannelOwner::Terminal(id(1)), pty(), None).await
}

async fn until(condition: impl Fn() -> bool, what: &str) {
    let deadline = Instant::now() + WAIT;
    while !condition() {
        assert!(Instant::now() < deadline, "{what}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

async fn answered(channel: &mut Channel<Msg>, pieces: &[&[u8]], len: usize) -> Vec<u8> {
    let reading = async {
        for piece in pieces {
            channel.data(*piece).await.unwrap();
        }
        let mut got = Vec::new();
        while got.len() < len {
            match channel.wait().await {
                Some(ChannelMsg::Data { data }) => got.extend_from_slice(&data),
                None | Some(ChannelMsg::Close) => panic!("agent channel ended after {got:?}"),
                Some(_) => {}
            }
        }
        got
    };
    timeout(WAIT, reading).await.expect("no reply on the agent channel")
}

async fn assert_answered(channel: &mut Channel<Msg>, request: &[u8], expected: &[u8]) {
    assert_eq!(answered(channel, &[request], expected.len()).await, expected);
}

async fn assert_bridged(channel: &mut Channel<Msg>, body: &[u8]) {
    assert_answered(channel, &frame(IDENTITIES, body), &frame(IDENTITIES + 1, body)).await;
}

async fn asked_for_the_agent(server: &TestServer) {
    until(
        || server.requests().first().is_some_and(|names| names.iter().any(|name| name == AGENT_REQUEST)),
        "no agent request",
    )
    .await;
}

async fn closing(channel: &mut Channel<Msg>) {
    while !matches!(channel.wait().await, None | Some(ChannelMsg::Close)) {}
}

async fn ended(channel: &mut Channel<Msg>) {
    timeout(WAIT, closing(channel)).await.expect("the agent channel was not closed");
}

async fn ended_after(channel: &mut Channel<Msg>, request: &[u8]) {
    let sent_and_closed = async {
        channel.data(request).await.unwrap();
        closing(channel).await;
    };
    timeout(WAIT, sent_and_closed).await.expect("the agent channel was not closed");
}

async fn cancelled<T>(opening: tokio::task::JoinHandle<T>) {
    opening.abort();
    let joined = timeout(WAIT, opening).await.expect("the aborted open was not joined");
    assert!(joined.is_err_and(|error| error.is_cancelled()));
}

#[tokio::test]
async fn probe_distinguishes_missing_empty_and_broken_agents() {
    assert!(matches!(probe_agent(&AgentSource::Env, None).await, AgentProbe::Absent));
    for kind in [Kind::Empty, Kind::Oversized] {
        let agent = LocalAgent::start(kind);
        let result = probe_agent(&AgentSource::Env, Some(agent.path.clone())).await;
        match kind {
            Kind::Empty => assert!(matches!(result, AgentProbe::Listed { via, identities: 0 } if via == agent.path.display().to_string())),
            _ => assert!(matches!(result, AgentProbe::Failed(_))),
        }
    }
}

#[tokio::test]
async fn terminal_shells_request_agent_forwarding() {
    let agent = LocalAgent::start(Kind::Answering);
    let forwarding = server(ServerConfig::default()).await;
    let transport = transport(&forwarding, agent.source()).await;
    let _terminal = terminal(&transport).await;
    assert_eq!(forwarding.requests(), [["pty-req", AGENT_REQUEST, "shell"]]);
    let plain = server(ServerConfig::default()).await;
    let transport = self::transport(&plain, None).await;
    let _terminal = terminal(&transport).await;
    assert_eq!(plain.requests(), [["pty-req", "shell"]]);
}

#[tokio::test]
async fn terminals_with_a_command_also_request_it() {
    let agent = LocalAgent::start(Kind::Answering);
    let server = server(ServerConfig::default()).await;
    let transport = transport(&server, agent.source()).await;
    let _exec = session(&transport, ChannelOwner::Terminal(id(1)), pty(), Some("echo")).await;
    let _bare = session(&transport, ChannelOwner::Terminal(id(2)), None, None).await;
    let _command = session(&transport, ChannelOwner::Command(id(3)), pty(), None).await;
    let _later = session(&transport, ChannelOwner::Terminal(id(4)), pty(), Some("echo")).await;
    let forwarded = vec!["pty-req", AGENT_REQUEST, "exec"];
    assert_eq!(server.requests(), [forwarded.clone(), vec!["shell"], vec!["pty-req", "shell"], forwarded]);
}

#[tokio::test]
async fn a_refused_command_leaves_the_agent_usable() {
    let mut agent = LocalAgent::start(Kind::Answering);
    let server = server(ServerConfig {
        reject_exec: true,
        ..ServerConfig::default()
    })
    .await;
    let transport = transport(&server, agent.source()).await;
    let refused = try_session(&transport, ChannelOwner::Terminal(id(1)), pty(), Some("echo")).await.map(drop);
    assert!(matches!(refused, Err(ChannelError::Rejected(_))), "{refused:?}");
    let _terminal = terminal(&transport).await;
    let mut channel = server.open_agent().await.unwrap();
    assert_bridged(&mut channel, b"hello").await;
    assert_eq!(agent.next().await, Seen::Connected(0));
    assert_eq!(agent.next().await, Seen::Request(0, frame(IDENTITIES, b"hello")));
    channel.close().await.unwrap();
    assert_eq!(agent.next().await, Seen::Closed(0));
}

#[tokio::test]
async fn no_terminal_no_agent() {
    let agent = LocalAgent::start(Kind::Answering);
    let server = server(ServerConfig::default()).await;
    let transport = transport(&server, agent.source()).await;
    let _exec = session(&transport, ChannelOwner::Terminal(id(1)), None, Some("echo")).await;
    let _stream = transport
        .open_stream(ChannelOwner::Terminal(id(2)), StreamTarget::Subsystem("echo".to_owned()))
        .await
        .unwrap();
    assert_eq!(server.open_agent().await.err(), Some(prohibited()));
}

#[tokio::test]
async fn agent_open_right_after_the_reply_is_admitted() {
    let agent = LocalAgent::start(Kind::Answering);
    let server = server(ServerConfig {
        agent_open: Some(AgentOpen::AfterReply),
        ..ServerConfig::default()
    })
    .await;
    let transport = transport(&server, agent.source()).await;
    let _terminal = terminal(&transport).await;
    assert_eq!(server.answered_agents(), [Solicited::Accepted]);
}

#[tokio::test]
async fn agent_open_before_the_reply_is_refused() {
    let agent = LocalAgent::start(Kind::Answering);
    let server = server(ServerConfig {
        agent_open: Some(AgentOpen::BeforeReply),
        ..ServerConfig::default()
    })
    .await;
    let transport = transport(&server, agent.source()).await;
    let _terminal = terminal(&transport).await;
    assert_eq!(server.requests(), [["pty-req", AGENT_REQUEST, "shell"]]);
    assert_eq!(server.answered_agents(), [Solicited::Rejected("refused".to_owned())]);
    assert!(server.open_agent().await.is_ok());
}

#[tokio::test]
async fn closing_the_terminal_ends_admission_and_its_bridges() {
    let mut agent = LocalAgent::start(Kind::Answering);
    let server = server(ServerConfig::default()).await;
    let transport = transport(&server, agent.source()).await;
    let _hold = transport.hold(ChannelOwner::Forward(id(9))).unwrap();
    let (first, _events) = terminal(&transport).await;
    let mut bridged = server.open_agent().await.unwrap();
    assert_bridged(&mut bridged, b"first").await;
    assert_eq!(agent.next().await, Seen::Connected(0));
    assert_eq!(agent.next().await, Seen::Request(0, frame(IDENTITIES, b"first")));
    first.close().await;
    ended(&mut bridged).await;
    assert_eq!(agent.next().await, Seen::Closed(0));
    assert_eq!(server.open_agent().await.err(), Some(prohibited()));
    let _second = terminal(&transport).await;
    let mut bridged = server.open_agent().await.unwrap();
    assert_bridged(&mut bridged, b"second").await;
    server.output(1, Output::End).await;
    ended(&mut bridged).await;
    assert_eq!(agent.next().await, Seen::Connected(1));
    assert_eq!(agent.next().await, Seen::Request(1, frame(IDENTITIES, b"second")));
    assert_eq!(agent.next().await, Seen::Closed(1));
    assert_eq!(server.open_agent().await.err(), Some(prohibited()));
}

#[tokio::test]
async fn a_new_grant_does_not_keep_an_older_bridge() {
    let mut agent = LocalAgent::start(Kind::Answering);
    let server = server(ServerConfig::default()).await;
    let transport = transport(&server, agent.source()).await;
    let (first, _first_events) = terminal(&transport).await;
    let mut older = server.open_agent().await.unwrap();
    assert_bridged(&mut older, b"older").await;
    first.close().await;
    let _second = terminal(&transport).await;
    ended(&mut older).await;
    assert_eq!(agent.next().await, Seen::Connected(0));
    assert_eq!(agent.next().await, Seen::Request(0, frame(IDENTITIES, b"older")));
    assert_eq!(agent.next().await, Seen::Closed(0));
    let mut newer = server.open_agent().await.unwrap();
    assert_bridged(&mut newer, b"newer").await;
}

#[tokio::test]
async fn a_bridge_lasts_until_the_last_forwarding_terminal_closes() {
    let mut agent = LocalAgent::start(Kind::Answering);
    let server = server(ServerConfig::default()).await;
    let transport = transport(&server, agent.source()).await;
    let _hold = transport.hold(ChannelOwner::Forward(id(9))).unwrap();
    let (first, _first_events) = terminal(&transport).await;
    let (second, _second_events) = terminal(&transport).await;
    let mut bridged = server.open_agent().await.unwrap();
    assert_bridged(&mut bridged, b"both").await;
    first.close().await;
    assert_bridged(&mut bridged, b"one").await;
    second.close().await;
    ended(&mut bridged).await;
    assert_eq!(agent.next().await, Seen::Connected(0));
    assert_eq!(agent.next().await, Seen::Request(0, frame(IDENTITIES, b"both")));
    assert_eq!(agent.next().await, Seen::Request(0, frame(IDENTITIES, b"one")));
    assert_eq!(agent.next().await, Seen::Closed(0));
}

async fn bridged_before_the_shell_answer(agent: &mut LocalAgent, server: &TestServer) -> Channel<Msg> {
    until(
        || server.requests().first().is_some_and(|names| names.iter().any(|name| name == "shell")),
        "no shell request",
    )
    .await;
    let mut bridged = server.open_agent().await.unwrap();
    assert_bridged(&mut bridged, b"early").await;
    assert_eq!(agent.next().await, Seen::Connected(0));
    bridged
}

#[tokio::test]
async fn a_bridge_ends_when_its_shell_open_fails() {
    let mut agent = LocalAgent::start(Kind::Answering);
    let (_shell_gate, request_gate) = watch::channel(false);
    let server = server(ServerConfig {
        request_gate: Some(request_gate),
        ..ServerConfig::default()
    })
    .await;
    let mut spec = spec(&server, agent.source());
    spec.timeouts.handshake = Duration::from_secs(2);
    let transport = Arc::new(connect(spec, Arc::new(Script::default())).await.unwrap());
    let _hold = transport.hold(ChannelOwner::Forward(id(9))).unwrap();
    let opening = tokio::spawn({
        let transport = transport.clone();
        async move { try_session(&transport, ChannelOwner::Terminal(id(1)), pty(), None).await.map(drop) }
    });
    let mut bridged = bridged_before_the_shell_answer(&mut agent, &server).await;
    let opened = timeout(WAIT, opening).await.expect("the held shell open never failed").unwrap();
    assert_eq!(opened, Err(ChannelError::Timeout));
    ended(&mut bridged).await;
    assert_eq!(agent.next().await, Seen::Request(0, frame(IDENTITIES, b"early")));
    assert_eq!(agent.next().await, Seen::Closed(0));
}

#[tokio::test]
async fn a_bridge_ends_when_its_shell_open_is_cancelled() {
    let mut agent = LocalAgent::start(Kind::Answering);
    let (_shell_gate, request_gate) = watch::channel(false);
    let server = server(ServerConfig {
        request_gate: Some(request_gate),
        ..ServerConfig::default()
    })
    .await;
    let mut spec = spec(&server, agent.source());
    spec.timeouts.handshake = Duration::from_secs(30);
    let transport = Arc::new(connect(spec, Arc::new(Script::default())).await.unwrap());
    let _hold = transport.hold(ChannelOwner::Forward(id(9))).unwrap();
    let opening = tokio::spawn({
        let transport = transport.clone();
        async move { terminal(&transport).await }
    });
    let mut bridged = bridged_before_the_shell_answer(&mut agent, &server).await;
    cancelled(opening).await;
    ended(&mut bridged).await;
    assert_eq!(agent.next().await, Seen::Request(0, frame(IDENTITIES, b"early")));
    assert_eq!(agent.next().await, Seen::Closed(0));
}

#[tokio::test]
async fn the_transport_idles_once_the_last_grant_is_gone() {
    let mut agent = LocalAgent::start(Kind::Answering);
    let server = server(ServerConfig::default()).await;
    let mut spec = spec(&server, agent.source());
    spec.timeouts = Timeouts {
        idle: Duration::from_millis(500),
        ..spec.timeouts
    };
    let transport = connect(spec, Arc::new(Script::default())).await.unwrap();
    let (terminal, _events) = terminal(&transport).await;
    let mut bridged = server.open_agent().await.unwrap();
    assert_bridged(&mut bridged, b"busy").await;
    drop(terminal);
    ended(&mut bridged).await;
    assert_eq!(agent.next().await, Seen::Connected(0));
    assert_eq!(agent.next().await, Seen::Request(0, frame(IDENTITIES, b"busy")));
    assert_eq!(agent.next().await, Seen::Closed(0));
    let mut closed = transport.closed();
    let idled = timeout(WAIT, closed.wait_for(Option::is_some)).await.expect("the transport did not idle out");
    assert_eq!(*idled.unwrap(), Some(Disconnect::Local));
}

#[tokio::test]
async fn identity_and_sign_requests_reach_the_agent() {
    let mut agent = LocalAgent::start(Kind::Answering);
    let server = server(ServerConfig::default()).await;
    let transport = transport(&server, agent.source()).await;
    let _terminal = terminal(&transport).await;
    let mut channel = server.open_agent().await.unwrap();
    let sign = frame(SIGN, &[9; 300]);
    assert_answered(&mut channel, &frame(IDENTITIES, b""), &frame(IDENTITIES + 1, b"")).await;
    assert_answered(&mut channel, &sign, &frame(SIGN + 1, &[9; 300])).await;
    assert_eq!(agent.next().await, Seen::Connected(0));
    assert_eq!(agent.next().await, Seen::Request(0, frame(IDENTITIES, b"")));
    assert_eq!(agent.next().await, Seen::Request(0, sign));
}

#[tokio::test]
async fn other_requests_fail_without_reaching_the_agent() {
    let mut agent = LocalAgent::start(Kind::Answering);
    let server = server(ServerConfig::default()).await;
    let transport = transport(&server, agent.source()).await;
    let _terminal = terminal(&transport).await;
    let mut channel = server.open_agent().await.unwrap();
    for type_ in [20, 17, 27] {
        assert_answered(&mut channel, &frame(type_, b"provider"), &FAILURE).await;
    }
    assert_bridged(&mut channel, b"after").await;
    assert_eq!(agent.next().await, Seen::Connected(0));
    assert_eq!(agent.next().await, Seen::Request(0, frame(IDENTITIES, b"after")));
}

#[tokio::test]
async fn pipelined_requests_get_one_answer_each_in_order() {
    let mut agent = LocalAgent::start(Kind::Answering);
    let server = server(ServerConfig::default()).await;
    let transport = transport(&server, agent.source()).await;
    let _terminal = terminal(&transport).await;
    let mut channel = server.open_agent().await.unwrap();
    let requests = [frame(IDENTITIES, b"a"), frame(17, b"b"), frame(SIGN, b"c")].concat();
    let answers = [frame(IDENTITIES + 1, b"a"), FAILURE.to_vec(), frame(SIGN + 1, b"c")].concat();
    assert_answered(&mut channel, &requests, &answers).await;
    assert_bridged(&mut channel, b"d").await;
    assert_eq!(agent.next().await, Seen::Connected(0));
    assert_eq!(agent.next().await, Seen::Request(0, frame(IDENTITIES, b"a")));
    assert_eq!(agent.next().await, Seen::Request(0, frame(SIGN, b"c")));
    assert_eq!(agent.next().await, Seen::Request(0, frame(IDENTITIES, b"d")));
}

#[tokio::test]
async fn a_split_request_is_reassembled() {
    let mut agent = LocalAgent::start(Kind::Answering);
    let server = server(ServerConfig::default()).await;
    let transport = transport(&server, agent.source()).await;
    let _terminal = terminal(&transport).await;
    let mut channel = server.open_agent().await.unwrap();
    let sign = frame(SIGN, b"split across packets");
    let expected = frame(SIGN + 1, b"split across packets");
    assert_eq!(answered(&mut channel, &[&sign[..2], &sign[2..6], &sign[6..]], expected.len()).await, expected);
    assert_eq!(agent.next().await, Seen::Connected(0));
    assert_eq!(agent.next().await, Seen::Request(0, sign));
}

#[tokio::test]
async fn bad_request_lengths_close_the_channel_before_the_agent() {
    let mut agent = LocalAgent::start(Kind::Answering);
    let server = server(ServerConfig::default()).await;
    let transport = transport(&server, agent.source()).await;
    let _terminal = terminal(&transport).await;
    for (n, header) in [OVER_CAP, [0; 4]].into_iter().enumerate() {
        let mut channel = server.open_agent().await.unwrap();
        ended_after(&mut channel, &[&header[..], &[IDENTITIES; 16]].concat()).await;
        assert_eq!(agent.next().await, Seen::Connected(n));
        assert_eq!(agent.next().await, Seen::Closed(n));
    }
}

#[tokio::test]
async fn an_oversized_answer_closes_the_channel() {
    let mut agent = LocalAgent::start(Kind::Oversized);
    let server = server(ServerConfig::default()).await;
    let transport = transport(&server, agent.source()).await;
    let _terminal = terminal(&transport).await;
    let mut channel = server.open_agent().await.unwrap();
    ended_after(&mut channel, &frame(IDENTITIES, b"")).await;
    assert_eq!(agent.next().await, Seen::Connected(0));
    assert_eq!(agent.next().await, Seen::Request(0, frame(IDENTITIES, b"")));
    assert_eq!(agent.next().await, Seen::Closed(0));
}

#[tokio::test]
async fn refused_request_still_opens_the_shell() {
    let agent = LocalAgent::start(Kind::Answering);
    let server = server(ServerConfig {
        agent_reply: false,
        agent_open: Some(AgentOpen::AfterReply),
        ..ServerConfig::default()
    })
    .await;
    let transport = transport(&server, agent.source()).await;
    let (terminal, mut events) = terminal(&transport).await;
    echo(&terminal, &mut events).await;
    assert_eq!(server.requests(), [["pty-req", AGENT_REQUEST, "shell"]]);
    assert_eq!(server.answered_agents(), [prohibited()]);
}

#[tokio::test(flavor = "multi_thread")]
async fn local_close_revokes_before_the_close_goes_out() {
    let agent = LocalAgent::start(Kind::Answering);
    let server = server(ServerConfig {
        agent_on_close: true,
        ..ServerConfig::default()
    })
    .await;
    let transport = transport(&server, agent.source()).await;
    let _hold = transport.hold(ChannelOwner::Forward(id(9))).unwrap();
    let (terminal, _events) = terminal(&transport).await;
    let _admitted = server.open_agent().await.unwrap();
    terminal.close().await;
    until(
        || server.answered_agents().len() == 2,
        "the server's agent opens on the two closes were not answered",
    )
    .await;
    assert_eq!(server.answered_agents(), [prohibited(), prohibited()]);
}

#[tokio::test]
async fn abandoned_open_is_revoked_before_the_late_reply() {
    let agent = LocalAgent::start(Kind::Answering);
    let (release, agent_gate) = watch::channel(false);
    let server = server(ServerConfig {
        agent_gate: Some(agent_gate),
        agent_open: Some(AgentOpen::AfterReply),
        ..ServerConfig::default()
    })
    .await;
    let transport = Arc::new(transport(&server, agent.source()).await);
    let _hold = transport.hold(ChannelOwner::Forward(id(9))).unwrap();
    let opening = tokio::spawn({
        let transport = transport.clone();
        async move { terminal(&transport).await }
    });
    asked_for_the_agent(&server).await;
    cancelled(opening).await;
    release.send(true).unwrap();
    until(|| !server.answered_agents().is_empty(), "the server's agent open was not answered").await;
    assert_eq!(server.answered_agents(), [prohibited()]);
}

#[tokio::test]
async fn cancelled_open_leaves_no_admission() {
    let agent = LocalAgent::start(Kind::Answering);
    let (release, agent_gate) = watch::channel(false);
    let (_shell_gate, request_gate) = watch::channel(false);
    let server = server(ServerConfig {
        agent_gate: Some(agent_gate),
        request_gate: Some(request_gate),
        ..ServerConfig::default()
    })
    .await;
    let mut spec = spec(&server, agent.source());
    spec.timeouts.handshake = Duration::from_secs(30);
    let transport = Arc::new(connect(spec, Arc::new(Script::default())).await.unwrap());
    let _hold = transport.hold(ChannelOwner::Forward(id(9))).unwrap();
    let opening = tokio::spawn({
        let transport = transport.clone();
        async move { terminal(&transport).await }
    });
    asked_for_the_agent(&server).await;
    cancelled(opening).await;
    release.send(true).unwrap();
    until(|| !server.client_closes().is_empty(), "the abandoned session channel was not closed").await;
    assert_eq!(server.open_agent().await.err(), Some(prohibited()));
}

#[tokio::test]
async fn agent_channel_is_refused_without_forwarding() {
    let server = server(ServerConfig::default()).await;
    let transport = transport(&server, None).await;
    let _terminal = terminal(&transport).await;
    assert_eq!(server.open_agent().await.err(), Some(prohibited()));
}

#[tokio::test]
async fn jump_hops_refuse_agent_channels() {
    let agent = LocalAgent::start(Kind::Answering);
    let jump = server(ServerConfig::default()).await;
    let target = server(ServerConfig::default()).await;
    let spec = ConnectSpec {
        agent: agent.source(),
        ..route(vec![
            hop("127.0.0.1", jump.port(), "jumper", vec![AuthKind::Password]),
            hop("target.test", target.port(), "alice", vec![AuthKind::Password]),
        ])
    };
    let transport = connect(spec, Arc::new(Script::default())).await.unwrap();
    let _terminal = terminal(&transport).await;
    assert_eq!(jump.open_agent().await.err(), Some(prohibited()));
    assert!(target.open_agent().await.is_ok());
}

#[tokio::test]
async fn ninth_agent_channel_is_refused() {
    let mut agent = LocalAgent::start(Kind::Silent);
    let server = server(ServerConfig::default()).await;
    let transport = transport(&server, agent.source()).await;
    let _terminal = terminal(&transport).await;
    let mut channels = Vec::new();
    for n in 0..8 {
        channels.push(server.open_agent().await.unwrap());
        assert_eq!(agent.next().await, Seen::Connected(n));
    }
    let shortage = Solicited::Rejected("ResourceShortage".to_owned());
    assert_eq!(server.open_agent().await.err(), Some(shortage.clone()));
    channels.remove(0).close().await.unwrap();
    let _reopened = readmitted(&server, &shortage).await;
    assert!(agent.closed(0), "a slot was given back while its socket was still open");
    assert_eq!(agent.next().await, Seen::Connected(8));
}

async fn readmitted(server: &TestServer, shortage: &Solicited) -> Channel<Msg> {
    let deadline = Instant::now() + WAIT;
    loop {
        match server.open_agent().await {
            Ok(channel) => return channel,
            Err(refused) => assert_eq!(&refused, shortage),
        }
        assert!(Instant::now() < deadline, "the closed channel's slot was not given back");
    }
}

#[tokio::test]
async fn silent_agent_blocks_only_its_channel() {
    let mut agent = LocalAgent::start(Kind::Silent);
    let server = server(ServerConfig::default()).await;
    let mut spec = spec(&server, agent.source());
    spec.timeouts = Timeouts {
        idle: Duration::from_millis(500),
        ..spec.timeouts
    };
    let transport = connect(spec, Arc::new(Script::default())).await.unwrap();
    let hold = transport.hold(ChannelOwner::Forward(id(9))).unwrap();
    let (terminal, mut events) = terminal(&transport).await;
    let stuck = server.open_agent().await.unwrap();
    assert_eq!(agent.next().await, Seen::Connected(0));
    stuck.data(&[frame(IDENTITIES, b"stuck"), vec![7u8; 256 * 1024]].concat()[..]).await.unwrap();
    for _ in 0..20 {
        echo(&terminal, &mut events).await;
    }
    let mut others = Vec::new();
    for n in 1..8 {
        others.push(server.open_agent().await.unwrap());
        assert_eq!(agent.next().await, Seen::Connected(n));
    }
    let shortage = Solicited::Rejected("ResourceShortage".to_owned());
    assert_eq!(server.open_agent().await.err(), Some(shortage.clone()));
    stuck.close().await.unwrap();
    let reopened = readmitted(&server, &shortage).await;
    assert!(agent.closed(0), "a slot was given back while its socket was still open");
    assert_eq!(agent.next().await, Seen::Connected(8));
    drop((hold, terminal));
    for channel in others.iter().chain([&reopened]) {
        channel.close().await.unwrap();
    }
    let mut closed = transport.closed();
    let idled = timeout(WAIT, closed.wait_for(Option::is_some)).await.expect("the transport did not idle out");
    assert_eq!(*idled.unwrap(), Some(Disconnect::Local));
}

#[tokio::test]
async fn missing_socket_closes_only_that_channel() {
    let dir = tempfile::tempdir().unwrap();
    let server = server(ServerConfig::default()).await;
    let transport = transport(&server, Some(AgentSource::Path(dir.path().join("missing.sock")))).await;
    let (terminal, mut events) = terminal(&transport).await;
    let mut channel = server.open_agent().await.unwrap();
    ended(&mut channel).await;
    echo(&terminal, &mut events).await;
}

#[tokio::test]
async fn env_source_is_read_when_the_channel_opens() {
    let agent = LocalAgent::start(Kind::Answering);
    let server = server(ServerConfig::default()).await;
    let script = Arc::new(Script::default());
    let transport = connect(spec(&server, Some(AgentSource::Env)), script.clone()).await.unwrap();
    let _terminal = terminal(&transport).await;
    let mut unset = server.open_agent().await.unwrap();
    ended(&mut unset).await;
    *script.ssh_auth_sock.lock().unwrap() = Some(agent.path.clone());
    let mut channel = server.open_agent().await.unwrap();
    assert_bridged(&mut channel, b"env").await;
}
