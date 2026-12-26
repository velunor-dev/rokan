//! The data path of the direct tunnel between two servers, run as `rokan-agent tunnel <directory>` in its own service
//! under an unprivileged user. The agent (root) owns the truth about tunnels, writes `config.json` and `key` and talks
//! to the control socket; this process faces the internet and knows nothing else about the host.
//!
//! config.rs reads the configuration, identity.rs holds the keys and the TLS configurations, tcp.rs one link over TLS
//! on TCP, quic.rs one over QUIC, rules.rs the visitors, the targets and the copying between them and a link,
//! datagram.rs UDP ports, control.rs the control socket.
//!
//! A peer lives as long as the reloads keep its key, address and transport, a rule as long as they keep its number,
//! protocol and side (a new source only applies to new visitors): a reload replaces what differs and leaves every
//! other connection alone. The key of a removed peer is forgotten before its connections close. A removed listener is
//! gone before a new one binds, so a port can move from one rule to another in one reload.
//!
//! `Limits` holds every number of the design that is not part of the wire format; tests shorten them. `handshake` runs
//! from an accepted connection to its authenticated peer, or from an address to an established link, and `first` from
//! there to the end of the first frame. `dials`, our own handshakes with one peer at once, is half of `pending_source`,
//! because the other side still counts a handshake for a moment after it is finished for us. A visitor waits `wait` for
//! a connection to the other side and then `answer` for its answer; `target` is for one address of a target. `slow` is
//! how long a visitor or target takes next to nothing before it counts as slow, `slow_most` how many of these the QUIC
//! connection of one peer carries.
//!
//! `Gate` counts the connections whose peer has not proved itself, together and per source, where an IPv6 /64 is one
//! source. The source that a peer last proved itself from only has the limit per source, so that strangers cannot shut
//! it out. Above `pending_checked`, a source of UDP packets has to prove its address first.
//!
//! QUIC's last words leave with the next turn of its task, so closing gives it a moment for that.

mod config;
mod control;
mod datagram;
mod identity;
mod quic;
mod rules;
mod tcp;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::future::Future;
use std::io::{self, Write};
use std::net::{IpAddr, Ipv6Addr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ring::rand::{SecureRandom, SystemRandom};
pub use rokan_collect::tunnel::*;
use tokio::task::JoinHandle;
use tokio_rustls::TlsAcceptor;

pub use config::{check, is_host, split};
pub use control::ask;
pub use identity::{generate, public};
pub use tcp::{free_port, taken};

use identity::{Identity, Keys};
use rules::Link;

/// Runs until SIGTERM. Reads `directory/config.json` and `directory/key` and serves the control socket at `socket`.
pub fn run(directory: &Path, socket: &Path) -> io::Result<()> {
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
    let result = runtime.block_on(async {
        let node = Arc::new(Node::open(directory, Limits::default()).await?);
        control::serve(&node, socket).await
    });
    runtime.shutdown_timeout(Duration::from_secs(1));
    result
}

#[derive(Clone)]
pub(crate) struct Limits {
    connections: u32,
    handshake: Duration,
    first: Duration,
    pending: usize,
    pending_source: usize,
    pending_checked: usize,
    dials: usize,
    wait: Duration,
    answer: Duration,
    target: Duration,
    ping: Duration,
    silence: Duration,
    keepalive: Duration,
    spare: usize,
    spare_most: usize,
    spare_life: Duration,
    retry: Duration,
    retry_most: Duration,
    flow: Duration,
    partial: usize,
    partial_life: Duration,
    slow: Duration,
    slow_most: usize,
}

impl Default for Limits {
    fn default() -> Self {
        let seconds = Duration::from_secs;
        Self {
            connections: RULE_CONNECTIONS,
            handshake: seconds(10),
            first: seconds(10),
            pending: 256,
            pending_source: 16,
            pending_checked: 64,
            dials: 8,
            wait: seconds(10),
            answer: seconds(10),
            target: seconds(4),
            ping: seconds(20),
            silence: seconds(45),
            keepalive: seconds(15),
            spare: 4,
            spare_most: 32,
            spare_life: seconds(60),
            retry: seconds(1),
            retry_most: seconds(30),
            flow: seconds(60),
            partial: 256,
            partial_life: seconds(5),
            slow: seconds(10),
            slow_most: 32,
        }
    }
}

pub(crate) struct Retry {
    first: Duration,
    most: Duration,
    next: Duration,
}

impl Retry {
    fn new(limits: &Limits) -> Self {
        Self {
            first: limits.retry,
            most: limits.retry_most,
            next: limits.retry,
        }
    }

    fn reset(&mut self) {
        self.next = self.first;
    }

    fn pause(&mut self) -> Duration {
        let pause = self.next;
        self.next = (pause * 2).min(self.most);
        pause + pause.mul_f64(f64::from(random()) / f64::from(u32::MAX) / 8.0)
    }
}

#[derive(Default)]
pub(crate) struct Gate {
    pending: Mutex<HashMap<IpAddr, usize>>,
    known: Mutex<HashMap<PublicKey, IpAddr>>,
}

pub(crate) struct Pass {
    gate: Arc<Gate>,
    source: IpAddr,
}

impl Gate {
    fn source(address: IpAddr) -> IpAddr {
        match address.to_canonical() {
            IpAddr::V6(address) => Ipv6Addr::from_bits(address.to_bits() >> 64 << 64).into(),
            address => address,
        }
    }

    fn knows(&self, key: &PublicKey, pass: Pass) {
        lock(&self.known).insert(key.clone(), pass.source);
    }

    fn crowded(&self, address: IpAddr, limits: &Limits) -> bool {
        let sources = lock(&self.pending);
        sources.values().sum::<usize>() > limits.pending_checked || sources.get(&Self::source(address)).is_some_and(|count| *count >= limits.pending_source / 2)
    }

    fn enter(self: &Arc<Self>, address: IpAddr, limits: &Limits) -> Option<Pass> {
        let source = Self::source(address);
        let known = lock(&self.known).values().any(|known| *known == source);
        let mut sources = lock(&self.pending);
        if !known && sources.values().sum::<usize>() >= limits.pending || sources.get(&source).is_some_and(|count| *count >= limits.pending_source) {
            return None;
        }
        *sources.entry(source).or_default() += 1;
        Some(Pass { gate: self.clone(), source })
    }
}

impl Drop for Pass {
    fn drop(&mut self) {
        let mut sources = lock(&self.gate.pending);
        if let Some(count) = sources.get_mut(&self.source) {
            *count -= 1;
            if *count == 0 {
                sources.remove(&self.source);
            }
        }
    }
}

pub(crate) struct Shared {
    limits: Limits,
    identity: Identity,
    links: Mutex<BTreeMap<PublicKey, Arc<Link>>>,
    gate: Arc<Gate>,
    refused: AtomicU64,
    faults: Mutex<[Option<ListenFault>; 2]>,
    keys: [Keys; 2],
    acceptor: TlsAcceptor,
}

impl Shared {
    fn accepted(&self, key: &PublicKey, transport: Transport) -> Option<Arc<Link>> {
        lock(&self.links)
            .get(key)
            .filter(|link| link.dial.is_none() && link.transport == transport)
            .cloned()
    }

    fn keys(&self, transport: Transport) -> &Keys {
        &self.keys[transport as usize]
    }

    fn listening(&self, transport: Transport, port: u16, error: Option<&io::Error>) {
        lock(&self.faults)[transport as usize] = error.map(|error| {
            log(format_args!("port {port}: {error}"));
            match error.kind() {
                io::ErrorKind::AddrInUse => ListenFault::PortInUse,
                _ => ListenFault::Failed,
            }
        });
    }

    fn turned_away(&self) {
        self.refused.fetch_add(1, Ordering::Relaxed);
    }
}

type Listening = Option<(u16, JoinHandle<()>)>;

pub(crate) struct Node {
    directory: PathBuf,
    since: u64,
    shared: Arc<Shared>,
    listening: tokio::sync::Mutex<[Listening; 2]>,
}

impl Node {
    async fn open(directory: &Path, limits: Limits) -> io::Result<Self> {
        let (config, document) = config::load(directory)?;
        let identity = Identity::new(&document)?;
        let keys: [Keys; 2] = Default::default();
        let node = Self {
            directory: directory.to_owned(),
            since: now(),
            shared: Arc::new(Shared {
                limits,
                links: Mutex::default(),
                gate: Arc::default(),
                refused: AtomicU64::new(0),
                faults: Mutex::default(),
                acceptor: TlsAcceptor::from(Arc::new(identity.server(keys[Transport::Tcp as usize].clone()))),
                keys,
                identity,
            }),
            listening: tokio::sync::Mutex::default(),
        };
        log(format_args!(
            "version {} as {}",
            rokan_collect::AGENT_VERSION,
            node.shared.identity.public.short()
        ));
        node.apply(config).await;
        Ok(node)
    }

    async fn reload(&self) -> io::Result<()> {
        let (config, document) = config::load(&self.directory)?;
        if document != self.shared.identity.document {
            return Err(io::Error::other("the key has changed, which needs a restart"));
        }
        self.apply(config).await;
        Ok(())
    }

    async fn apply(&self, config: Config) {
        let mut listening = self.listening.lock().await;
        let shared = &self.shared;
        let comes = |transport| config.peers.iter().filter(move |peer| peer.dial.is_none() && peer.transport == transport);
        let ports = [Transport::Tcp, Transport::Quic].map(|transport| {
            let keys = comes(transport).map(|peer| peer.key.clone()).collect::<HashSet<_>>();
            let port = config.listen.filter(|_| !keys.is_empty());
            *shared.keys(transport).write().unwrap_or_else(PoisonError::into_inner) = keys;
            (transport, port)
        });
        for (transport, port) in ports {
            if let Some((_, task)) = listening[transport as usize].take_if(|(old, _)| Some(*old) != port) {
                end(task).await;
                lock(&shared.faults)[transport as usize] = None;
            }
        }
        let gone: Vec<_> = {
            let mut links = lock(&shared.links);
            let kept = |link: &Link| {
                config
                    .peers
                    .iter()
                    .any(|peer| peer.key == link.key && peer.dial == link.dial && peer.transport == link.transport)
            };
            links.extract_if(.., |_, link| !kept(link)).map(|(_, link)| link).collect()
        };
        for link in gone {
            log(format_args!("peer {}: removed", link.key.short()));
            lock(&shared.gate.known).remove(&link.key);
            link.close().await;
        }
        for peer in &config.peers {
            let known = lock(&shared.links).get(&peer.key).cloned();
            if let Some(link) = known {
                link.keep(&peer.rules).await;
            }
        }
        for peer in &config.peers {
            let known = lock(&shared.links).get(&peer.key).cloned();
            let link = known.unwrap_or_else(|| {
                let link = Arc::new(Link::new(peer, &shared.limits));
                lock(&shared.links).insert(peer.key.clone(), link.clone());
                if peer.dial.is_some() {
                    tokio::spawn(rules::dialer(shared.clone(), link.clone()));
                }
                link
            });
            link.add(shared, &peer.rules);
        }
        for (transport, port) in ports {
            if let Some(port) = port
                && listening[transport as usize].is_none()
            {
                let task = match transport {
                    Transport::Tcp => tcp::listen(shared, port),
                    Transport::Quic => quic::listen(shared, port),
                };
                listening[transport as usize] = Some((port, task));
            }
        }
    }

    fn status(&self) -> Status {
        let links: Vec<_> = lock(&self.shared.links).values().cloned().collect();
        let [tcp, quic] = *lock(&self.shared.faults);
        Status {
            version: rokan_collect::AGENT_VERSION.to_owned(),
            since: self.since,
            listen: ListenFaults { tcp, quic },
            refused: self.shared.refused.load(Ordering::Relaxed),
            peers: links.iter().map(|link| link.status()).collect(),
        }
    }

    async fn close(&self) {
        self.apply(Config {
            listen: None,
            peers: Vec::new(),
        })
        .await;
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

pub(crate) async fn bound<S>(limits: &Limits, first: io::Result<S>, bind: impl Fn() -> io::Result<S>) -> S {
    let mut retry = Retry::new(limits);
    let mut result = first;
    loop {
        match result {
            Ok(socket) => return socket,
            Err(_) => tokio::time::sleep(retry.pause()).await,
        }
        result = bind();
    }
}

pub(crate) async fn end(task: JoinHandle<()>) {
    task.abort();
    let _ = task.await;
}

pub(crate) async fn within<T>(limit: Duration, future: impl Future<Output = io::Result<T>>) -> io::Result<T> {
    tokio::time::timeout(limit, future).await.map_err(io::Error::from).flatten()
}

pub(crate) fn random() -> u32 {
    let mut bytes = [0; 4];
    SystemRandom::new().fill(&mut bytes).expect("the system has randomness");
    u32::from_ne_bytes(bytes)
}

pub(crate) fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) fn log(line: fmt::Arguments<'_>) {
    let _ = writeln!(io::stderr(), "rokan-tunnel: {line}");
}
