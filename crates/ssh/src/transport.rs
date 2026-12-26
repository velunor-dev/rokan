//! Authenticated SSH transport through optional proxy and jump hosts. Validate every endpoint
//! before network access. Verify each hop before asking for its credentials (handler.rs). Only
//! the target gets forwarding authority. Key probes never forward an agent.
//!
//! Enable the russh fork's manual window grants only on the target (channel.rs). Jump hops
//! carry ChannelStream, which does not issue grants. Keepalives track incoming traffic per hop
//! independently of transport usage.
//!
//! The first disconnect reason wins and ends all hops. A handle can close before russh reports
//! the reason or without a callback on shutdown failure, so allow a grace period before
//! reporting generic closure.
//!
//! Count in-flight opens, holds and forward registrations as users. Commit idle closure under
//! the registration lock only if the set is still empty and its generation unchanged. Even a
//! transient user restarts the timer. Refuse registrations after commitment.
//!
//! One stream can be lent the place of its session channel. When the server refuses a session, which it does once it has as
//! many as it allows, the lent stream is closed and the session asked for again: the server frees the place a little later.
//!
//! Each hop's greeting names its own system; windows() reports the target's only.

use std::borrow::Cow;
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use russh::Channel;
use russh::client::{self, Msg};
use russh::keys::PublicKey;
use russh::{Preferred, compression};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio::sync::watch;
use tokio::time::{sleep, timeout};
use uuid::Uuid;

use crate::auth::{AgentSource, AuthError, AuthKind, Authenticator, KeyProbe};
use crate::channel::{ChannelError, Channels, CloseReason, Inner, Owners};
use crate::forward::Forwards;
use crate::handler::{AbortableStream, Aborts, Agent, ClientHandler, Deadline, record};
use crate::proxy;
use crate::stream::StreamChannel;
use crate::trust::preferred_host_key_algorithms;
use crate::{Endpoint, Interaction};

pub const WINDOW: u32 = 2 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProxyKind {
    Socks5,
    Http,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HopSpec {
    pub endpoint: Endpoint,
    pub user: String,
    pub auth: Vec<AuthKind>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProxySpec {
    pub kind: ProxyKind,
    pub endpoint: Endpoint,
    pub user: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timeouts {
    pub connect: Duration,
    pub handshake: Duration,
    pub keepalive: Option<Duration>,
    pub keepalive_max: usize,
    pub idle: Duration,
}

impl Default for Timeouts {
    fn default() -> Self {
        Timeouts {
            connect: Duration::from_secs(15),
            handshake: Duration::from_secs(30),
            keepalive: Some(Duration::from_secs(15)),
            keepalive_max: 3,
            idle: Duration::from_secs(30),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectSpec {
    pub hops: Vec<HopSpec>,
    pub proxy: Option<ProxySpec>,
    pub timeouts: Timeouts,
    pub agent: Option<AgentSource>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectError {
    Io { hop: usize, error: String },
    Timeout { hop: usize },
    Proxy { error: String },
    HostKeyRejected { hop: usize },
    Auth { hop: usize, error: AuthError },
    Protocol { hop: usize, error: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Disconnect {
    ByServer(String),
    KeepaliveTimeout,
    Io(String),
    Local,
}

pub struct Transport {
    pub(crate) handle: Arc<client::Handle<ClientHandler>>,
    jumps: Arc<Vec<client::Handle<ClientHandler>>>,
    closed: watch::Sender<Option<Disconnect>>,
    aborts: Aborts,
    pub(crate) timeouts: Timeouts,
    pub(crate) owners: Arc<Owners>,
    pub(crate) forwards: Forwards,
    pub(crate) agent: Option<Agent>,
    lent: Arc<Mutex<Weak<Inner>>>,
    windows: bool,
}

const FALLBACK_GRACE: Duration = Duration::from_secs(1);
const FREED: [Duration; 3] = [Duration::from_millis(100), Duration::from_millis(300), Duration::from_millis(600)];

impl Transport {
    fn new(
        jumps: Vec<client::Handle<ClientHandler>>,
        target: Session,
        aborts: Aborts,
        timeouts: Timeouts,
        forwards: Forwards,
        agent: Option<Agent>,
    ) -> Transport {
        let windows = target.windows.load(Ordering::SeqCst);
        let handle = Arc::new(target.handle);
        let jumps = Arc::new(jumps);
        let owners = forwards.owners.clone();
        tokio::spawn(supervise(
            Arc::downgrade(&handle),
            Arc::downgrade(&jumps),
            target.closed.clone(),
            aborts.clone(),
        ));
        tokio::spawn(idle(owners.clone(), timeouts.idle, target.closed.clone()));
        Transport {
            handle,
            jumps,
            closed: target.closed,
            aborts,
            timeouts,
            owners,
            forwards,
            agent,
            lent: Arc::default(),
            windows,
        }
    }

    pub fn lend(&self, stream: &StreamChannel) {
        *self.lent.lock().unwrap() = Arc::downgrade(&stream.inner);
    }

    pub(crate) fn session(&self) -> impl Future<Output = Result<Channel<Msg>, russh::Error>> + Send + 'static {
        let (handle, lent) = (self.handle.clone(), self.lent.clone());
        async move {
            let refused = |opened: &Result<_, _>| matches!(opened, Err(russh::Error::ChannelOpenFailure(_)));
            let mut opened = handle.channel_open_session().await;
            if refused(&opened) && lent.lock().unwrap().upgrade().is_some_and(|stream| stream.end(CloseReason::Local)) {
                for wait in FREED {
                    sleep(wait).await;
                    opened = handle.channel_open_session().await;
                    if !refused(&opened) {
                        break;
                    }
                }
            }
            opened
        }
    }

    pub fn windows(&self) -> bool {
        self.windows
    }

    pub fn closed(&self) -> watch::Receiver<Option<Disconnect>> {
        self.closed.subscribe()
    }

    pub fn is_closed(&self) -> bool {
        self.handle.is_closed() || self.jumps.iter().any(client::Handle::is_closed) || self.closed.borrow().is_some()
    }

    pub fn close(&self) {
        record(&self.closed, Disconnect::Local);
        self.aborts.abort();
    }

    pub async fn ping(&self) -> Result<Duration, ChannelError> {
        let started = Instant::now();
        match timeout(self.timeouts.handshake, self.handle.send_global_request("keepalive@openssh.com", &[], true)).await {
            Ok(Ok(_) | Err(russh::Error::RequestDenied)) => Ok(started.elapsed()),
            Ok(Err(_)) => Err(ChannelError::TransportLost),
            Err(_) => Err(ChannelError::Timeout),
        }
    }
}

async fn supervise(
    target: Weak<client::Handle<ClientHandler>>,
    jumps: Weak<Vec<client::Handle<ClientHandler>>>,
    closed: watch::Sender<Option<Disconnect>>,
    aborts: Aborts,
) {
    let mut reason = closed.subscribe();
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    loop {
        let ended = tokio::select! {
            () = recorded(&mut reason) => break,
            _ = tick.tick() => match (target.upgrade(), jumps.upgrade()) {
                (Some(target), Some(jumps)) => target.is_closed() || jumps.iter().any(client::Handle::is_closed),
                _ => break,
            },
        };
        if ended {
            if timeout(FALLBACK_GRACE, recorded(&mut reason)).await.is_err() {
                record(&closed, Disconnect::Io("closed".to_owned()));
            }
            break;
        }
    }
    aborts.abort();
}

async fn idle(owners: Arc<Owners>, limit: Duration, closed: watch::Sender<Option<Disconnect>>) {
    let mut changes = owners.subscribe();
    let mut reason = closed.subscribe();
    loop {
        let generation = tokio::select! {
            () = recorded(&mut reason) => return,
            quiet = quiet_for(&mut changes, limit) => match quiet {
                Some(generation) => generation,
                None => continue,
            },
        };
        let mut expired = false;
        owners.send_if_modified(|channels| {
            expired = channels.open.is_empty() && channels.generation == generation;
            channels.idle_closed |= expired;
            false
        });
        if expired {
            record(&closed, Disconnect::Local);
            return;
        }
    }
}

async fn quiet_for(changes: &mut watch::Receiver<Channels>, limit: Duration) -> Option<u64> {
    let generation = changes.wait_for(|channels| channels.open.is_empty()).await.ok()?.generation;
    timeout(limit, changes.changed()).await.is_err().then_some(generation)
}

async fn recorded(reason: &mut watch::Receiver<Option<Disconnect>>) {
    let _ = reason.wait_for(Option::is_some).await;
}

pub(crate) struct Session {
    pub(crate) handle: client::Handle<ClientHandler>,
    pub(crate) closed: watch::Sender<Option<Disconnect>>,
    windows: Arc<AtomicBool>,
}

impl Session {
    pub(crate) fn is_closed(&self) -> bool {
        self.handle.is_closed() || self.closed.borrow().is_some()
    }
}

pub async fn connect(spec: ConnectSpec, interaction: Arc<dyn Interaction>) -> Result<Transport, ConnectError> {
    let started = std::time::Instant::now();
    let result = async {
        let spec = normalized(spec)?;
        let mut aborts = Aborts::default();
        let forwards = Forwards::default();
        let agent = spec.agent.clone().map(Agent::new);
        let (jumps, mut target) = route(&spec, &interaction, &mut aborts, &forwards, &agent).await?;
        let last = spec.hops.len() - 1;
        authenticator(&mut target, last, &spec, interaction.as_ref()).run(&spec.hops[last].auth).await?;
        Ok(Transport::new(jumps, target, aborts, spec.timeouts, forwards, agent))
    }
    .await;
    match &result {
        Ok(_) => log::info!(target: "ssh.connect", "ready elapsed_ms={}", started.elapsed().as_millis()),
        Err(error) => {
            let reason = match error {
                ConnectError::Io { .. } => "I/O",
                ConnectError::Timeout { .. } => "timeout",
                ConnectError::Proxy { .. } => "proxy",
                ConnectError::HostKeyRejected { .. } => "host key rejected",
                ConnectError::Auth { error, .. } => match error {
                    AuthError::Cancelled => "authentication cancelled",
                    AuthError::InteractionRequired => "interaction required",
                    AuthError::Locked => "locked",
                    AuthError::Exhausted { .. } => "authentication exhausted",
                    AuthError::Agent(_) => "SSH agent",
                    AuthError::Credential(_) => "credential",
                    AuthError::Disconnected => "authentication disconnected",
                },
                ConnectError::Protocol { .. } => "protocol",
            };
            log::error!(target: "ssh.connect", "failed reason={reason} elapsed_ms={}", started.elapsed().as_millis());
        }
    }
    result
}

pub async fn probe_public_key(spec: ConnectSpec, interaction: Arc<dyn Interaction>, key: Uuid) -> Result<KeyProbe, ConnectError> {
    let spec = normalized(spec)?;
    let mut aborts = Aborts::default();
    let (_jumps, mut target) = route(&spec, &interaction, &mut aborts, &Forwards::default(), &None).await?;
    authenticator(&mut target, spec.hops.len() - 1, &spec, interaction.as_ref()).probe(key).await
}

fn authenticator<'a>(session: &'a mut Session, hop: usize, spec: &'a ConnectSpec, interaction: &'a dyn Interaction) -> Authenticator<'a> {
    Authenticator {
        session,
        hop,
        endpoint: &spec.hops[hop].endpoint,
        user: &spec.hops[hop].user,
        interaction,
        timeout: spec.timeouts.handshake,
    }
}

fn normalized(mut spec: ConnectSpec) -> Result<ConnectSpec, ConnectError> {
    if spec.hops.is_empty() {
        return Err(ConnectError::Protocol {
            hop: 0,
            error: "no hops".to_owned(),
        });
    }
    for (hop, h) in spec.hops.iter_mut().enumerate() {
        h.endpoint = checked(hop, &h.endpoint)?;
    }
    if let Some(proxy) = &mut spec.proxy {
        proxy.endpoint = checked(0, &proxy.endpoint)?;
    }
    Ok(spec)
}

fn checked(hop: usize, endpoint: &Endpoint) -> Result<Endpoint, ConnectError> {
    match Endpoint::parse_host(&endpoint.host) {
        Ok(host) if endpoint.port != 0 => Ok(Endpoint { host, port: endpoint.port }),
        _ => Err(ConnectError::Protocol {
            hop,
            error: "invalid host or port".to_owned(),
        }),
    }
}

async fn route(
    spec: &ConnectSpec,
    interaction: &Arc<dyn Interaction>,
    aborts: &mut Aborts,
    forwards: &Forwards,
    agent: &Option<Agent>,
) -> Result<(Vec<client::Handle<ClientHandler>>, Session), ConnectError> {
    let closed = watch::Sender::new(None);
    let config = |hop: usize| {
        client_config(
            &spec.timeouts,
            &interaction.known_host_keys(hop, &spec.hops[hop].endpoint),
            hop == spec.hops.len() - 1,
        )
    };
    let table = |hop: usize| match hop == spec.hops.len() - 1 {
        true => (forwards.clone(), agent.clone()),
        false => (Forwards::default(), None),
    };
    let first = &spec.hops[0].endpoint;
    let mut session = match &spec.proxy {
        None => {
            let stream = aborts.wrap(tcp(first, &spec.timeouts).await?);
            open_hop(0, first, stream, &spec.timeouts, interaction, &closed, config(0), table(0)).await?
        }
        Some(proxy) => {
            let stream = aborts.wrap(proxy::connect(proxy, first, &spec.timeouts, interaction.as_ref()).await?);
            open_hop(0, first, stream, &spec.timeouts, interaction, &closed, config(0), table(0)).await?
        }
    };
    let mut jumps = Vec::new();
    for hop in 1..spec.hops.len() {
        authenticator(&mut session, hop - 1, spec, interaction.as_ref())
            .run(&spec.hops[hop - 1].auth)
            .await?;
        let next = &spec.hops[hop].endpoint;
        let channel = timeout(
            spec.timeouts.handshake,
            session
                .handle
                .channel_open_direct_tcpip(next.host.as_str(), u32::from(next.port), "127.0.0.1", 0),
        )
        .await
        .map_err(|_| ConnectError::Timeout { hop })?
        .map_err(|error| handshake_error(hop, error))?;
        let stream = aborts.wrap(channel.into_stream());
        let next = open_hop(hop, next, stream, &spec.timeouts, interaction, &closed, config(hop), table(hop)).await?;
        jumps.push(std::mem::replace(&mut session, next).handle);
    }
    Ok((jumps, session))
}

fn client_config(timeouts: &Timeouts, known: &[PublicKey], target: bool) -> client::Config {
    client::Config {
        window_size: WINDOW,
        manual_window_adjust: target,
        preferred: Preferred {
            key: Cow::Owned(preferred_host_key_algorithms(known)),
            compression: Cow::Borrowed(&[compression::NONE]),
            ..Preferred::default()
        },
        keepalive_interval: timeouts.keepalive,
        keepalive_max: timeouts.keepalive_max,
        inactivity_timeout: None,
        ..client::Config::default()
    }
}

async fn tcp(endpoint: &Endpoint, timeouts: &Timeouts) -> Result<TcpStream, ConnectError> {
    let io = |error: std::io::Error| ConnectError::Io {
        hop: 0,
        error: error.to_string(),
    };
    let started = std::time::Instant::now();
    let tcp = timeout(timeouts.connect, TcpStream::connect((endpoint.host.as_str(), endpoint.port)))
        .await
        .map_err(|_| ConnectError::Timeout { hop: 0 })?
        .map_err(io)?;
    log::debug!(target: "ssh.connect", "resolve and connect elapsed_ms={} timeout_ms={}", started.elapsed().as_millis(), timeouts.connect.as_millis());
    tcp.set_nodelay(true).map_err(io)?;
    if let Ok(peer) = tcp.peer_addr() {
        log::info!(target: "ssh.connect", "TCP connected addr={:?} port={}", peer.ip().to_string(), peer.port());
    }
    Ok(tcp)
}

#[allow(clippy::too_many_arguments)]
async fn open_hop<S>(
    hop: usize,
    endpoint: &Endpoint,
    stream: AbortableStream<S>,
    timeouts: &Timeouts,
    interaction: &Arc<dyn Interaction>,
    closed: &watch::Sender<Option<Disconnect>>,
    config: client::Config,
    (forwards, agent): (Forwards, Option<Agent>),
) -> Result<Session, ConnectError>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let started = std::time::Instant::now();
    let deadline = Deadline::new(timeouts.handshake);
    let windows = Arc::<AtomicBool>::default();
    let handler = ClientHandler {
        hop,
        endpoint: endpoint.clone(),
        interaction: interaction.clone(),
        deadline: deadline.clone(),
        abort: stream.abort(),
        closed: closed.clone(),
        forwards,
        agent,
        windows: windows.clone(),
    };
    let result = tokio::select! {
        result = client::connect_stream(Arc::new(config), stream, handler) => match result {
            Ok(handle) => Ok(Session { handle, closed: closed.clone(), windows }),
            Err(_) if deadline.is_expired() => Err(ConnectError::Timeout { hop }),
            Err(error) => Err(handshake_error(hop, error)),
        },
        () = deadline.expired() => Err(ConnectError::Timeout { hop }),
    };
    log::debug!(target: "ssh.connect", "handshake hop={hop} elapsed_ms={} timeout_ms={}", started.elapsed().as_millis(), timeouts.handshake.as_millis());
    result
}

fn handshake_error(hop: usize, error: russh::Error) -> ConnectError {
    use russh::Error::*;
    match error {
        UnknownKey => ConnectError::HostKeyRejected { hop },
        IO(_) | Disconnect | HUP | ConnectionTimeout | KeepaliveTimeout | InactivityTimeout | SendError | RecvError | Join(_) | ChannelOpenFailure(_) => {
            ConnectError::Io { hop, error: error.to_string() }
        }
        error => ConnectError::Protocol { hop, error: error.to_string() },
    }
}

impl fmt::Display for ConnectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ConnectError::Io { hop, error } => write!(f, "hop {hop}: connection failed: {error}"),
            ConnectError::Timeout { hop } => write!(f, "hop {hop}: timed out"),
            ConnectError::Proxy { error } => write!(f, "proxy: {error}"),
            ConnectError::HostKeyRejected { hop } => write!(f, "hop {hop}: host key rejected"),
            ConnectError::Auth { hop, error } => write!(f, "hop {hop}: {error}"),
            ConnectError::Protocol { hop, error } => write!(f, "hop {hop}: protocol error: {error}"),
        }
    }
}

impl std::error::Error for ConnectError {}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicUsize;

    use rokan_ssh_testkit::{ServerConfig, TestServer, ed25519_key, host_certificate};
    use russh::keys::{Algorithm, PrivateKey};
    use zeroize::Zeroizing;

    use super::*;
    use crate::BoxFuture;
    use crate::auth::KbdRequest;

    #[derive(Default)]
    struct Verifications(AtomicUsize);

    impl Interaction for Verifications {
        fn interactive(&self) -> bool {
            true
        }

        fn known_host_keys(&self, _hop: usize, _endpoint: &Endpoint) -> Vec<PublicKey> {
            Vec::new()
        }

        fn verify_host_key<'a>(&'a self, _hop: usize, _endpoint: &'a Endpoint, _key: &'a PublicKey) -> BoxFuture<'a, bool> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Box::pin(async { true })
        }

        fn password<'a>(&'a self, _hop: usize, _endpoint: &'a Endpoint, _user: &'a str) -> BoxFuture<'a, Result<Option<Zeroizing<String>>, AuthError>> {
            unreachable!()
        }

        fn private_key<'a>(&'a self, _hop: usize, _key: Uuid) -> BoxFuture<'a, Result<Arc<PrivateKey>, AuthError>> {
            unreachable!()
        }

        fn keyboard_interactive<'a>(&'a self, _hop: usize, _request: &'a KbdRequest) -> BoxFuture<'a, Result<Option<Vec<Zeroizing<String>>>, AuthError>> {
            unreachable!()
        }

        fn proxy_password<'a>(&'a self) -> BoxFuture<'a, Result<Option<Zeroizing<String>>, AuthError>> {
            unreachable!()
        }

        fn authorize_signature<'a>(&'a self, _hop: usize) -> BoxFuture<'a, Result<(), AuthError>> {
            unreachable!()
        }

        fn banner(&self, _hop: usize, _text: &str) {}
    }

    #[tokio::test]
    async fn certificate_rejected_when_enabled() {
        let host_key = ed25519_key(0xA0);
        let server = TestServer::start(ServerConfig {
            host_certificate: Some(host_certificate(&host_key)),
            host_key,
            ..ServerConfig::default()
        })
        .await;
        let verifications = Arc::new(Verifications::default());
        let interaction: Arc<dyn Interaction> = verifications.clone();
        let timeouts = Timeouts::default();
        let mut config = client_config(&timeouts, &[], true);
        config.preferred.host_key_certificates = Cow::Borrowed(&[Algorithm::Ed25519]);
        let endpoint = Endpoint {
            host: "127.0.0.1".to_owned(),
            port: server.port(),
        };
        let mut aborts = Aborts::default();
        let stream = aborts.wrap(tcp(&endpoint, &timeouts).await.unwrap());
        let result = open_hop(
            0,
            &endpoint,
            stream,
            &timeouts,
            &interaction,
            &watch::Sender::new(None),
            config,
            (Forwards::default(), None),
        )
        .await;
        assert!(matches!(result, Err(ConnectError::HostKeyRejected { hop: 0 })));
        assert_eq!(verifications.0.load(Ordering::SeqCst), 0);
        assert!(server.attempts().is_empty());
    }
}
