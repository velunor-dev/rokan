//! Two or more hosts on loopback, each with a runtime of its own, so that one can die without a word (`Host::kill`).
//! `Pair` is an entry and an exit with a link between them; `WAYS` says which side dials.
//! Limits are shortened per test; the numbers of the design are only used where no time passes.
//! A panic in a task of the test does not fail it by itself, so `service` notes it and the end of a `Host` looks. A
//! port is not held until it is opened, so `own_port` gives each test another one, below those the system gives out
//! by itself.

mod datagrams;
mod link;

use std::cell::Cell;
use std::collections::BTreeSet;
use std::future::Future;

use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::runtime::Runtime;
use tokio::time::{Instant, sleep};

use super::*;

const PATIENCE: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, Copy)]
struct Way {
    transport: Transport,
    entry_dials: bool,
}

const WAYS: [Way; 4] = [
    Way {
        transport: Transport::Tcp,
        entry_dials: true,
    },
    Way {
        transport: Transport::Tcp,
        entry_dials: false,
    },
    Way {
        transport: Transport::Quic,
        entry_dials: true,
    },
    Way {
        transport: Transport::Quic,
        entry_dials: false,
    },
];

fn quick() -> Limits {
    Limits {
        retry: Duration::from_millis(50),
        retry_most: Duration::from_millis(200),
        ..Limits::default()
    }
}

struct Host {
    dir: TempDir,
    key: PublicKey,
    config: Config,
    limits: Limits,
    running: Option<(Runtime, Arc<Node>)>,
}

impl Host {
    fn new(limits: Limits) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let (document, key) = generate();
        std::fs::write(dir.path().join("key"), document).unwrap();
        let config = Config {
            listen: Some(own_port()),
            peers: Vec::new(),
        };
        Self {
            dir,
            key,
            config,
            limits,
            running: None,
        }
    }

    fn write(&self) {
        std::fs::write(self.dir.path().join("config.json"), serde_json::to_vec(&self.config).unwrap()).unwrap();
    }

    async fn start(&mut self) {
        self.write();
        let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
        let (directory, limits) = (self.dir.path().to_owned(), self.limits.clone());
        let node = runtime.spawn(async move { Node::open(&directory, limits).await.unwrap() }).await.unwrap();
        self.running = Some((runtime, Arc::new(node)));
    }

    async fn on<T: Send + 'static>(&self, work: impl AsyncFnOnce(Arc<Node>) -> T + Send + 'static) -> T {
        let (runtime, node) = self.running.as_ref().unwrap();
        let (node, handle) = (node.clone(), runtime.handle().clone());
        tokio::task::spawn_blocking(move || handle.block_on(work(node))).await.unwrap()
    }

    async fn reload(&self) {
        self.write();
        self.on(async |node| node.reload().await.unwrap()).await;
    }

    async fn stop(&mut self) {
        self.on(async |node| node.close().await).await;
        self.kill();
    }

    fn kill(&mut self) {
        if let Some((runtime, _)) = self.running.take() {
            runtime.shutdown_background();
        }
    }

    fn status(&self) -> Status {
        self.running.as_ref().unwrap().1.status()
    }

    fn peer(&self, key: &PublicKey) -> PeerStatus {
        self.status().peers.into_iter().find(|peer| peer.key == *key).unwrap()
    }

    fn rule(&self, id: u32) -> RuleStatus {
        self.status().peers.into_iter().flat_map(|peer| peer.rules).find(|rule| rule.id == id).unwrap()
    }

    fn address(&self) -> String {
        format!("127.0.0.1:{}", self.config.listen.unwrap())
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.kill();
        assert!(std::thread::panicking() || !FAILED.get(), "a service failed");
    }
}

thread_local! {
    static FAILED: Cell<bool> = const { Cell::new(false) };
}

struct Watched;

impl Drop for Watched {
    fn drop(&mut self) {
        if std::thread::panicking() {
            FAILED.set(true);
        }
    }
}

fn entry(id: u32, protocol: Protocol) -> Rule {
    let port = own_port();
    Rule {
        id,
        protocol,
        side: Side::Entry { port, source: None },
    }
}

fn from(source: &str, mut rule: Rule) -> Rule {
    if let Side::Entry { source: of, .. } = &mut rule.side {
        *of = Some(source.parse().unwrap());
    }
    rule
}

fn exit(id: u32, protocol: Protocol, port: u16) -> Rule {
    let side = Side::Exit { address: None, port };
    Rule { id, protocol, side }
}

fn port(rule: &Rule) -> u16 {
    match rule.side {
        Side::Entry { port, .. } | Side::Exit { port, .. } => port,
    }
}

fn introduce(dials: &mut Host, listens: &mut Host, transport: Transport, rules: [Vec<Rule>; 2]) {
    let [ours, theirs] = rules;
    let dial = Some(listens.address());
    dials.config.peers.push(Peer {
        key: listens.key.clone(),
        dial,
        transport,
        rules: ours,
    });
    listens.config.peers.push(Peer {
        key: dials.key.clone(),
        dial: None,
        transport,
        rules: theirs,
    });
}

struct Pair {
    entry: Host,
    exit: Host,
}

impl Pair {
    async fn new(way: Way, limits: Limits, entries: Vec<Rule>, exits: Vec<Rule>) -> Self {
        let mut pair = Self {
            entry: Host::new(limits.clone()),
            exit: Host::new(limits),
        };
        if way.entry_dials {
            introduce(&mut pair.entry, &mut pair.exit, way.transport, [entries, exits]);
        } else {
            introduce(&mut pair.exit, &mut pair.entry, way.transport, [exits, entries]);
        }
        pair.exit.start().await;
        pair.entry.start().await;
        pair.up().await;
        pair
    }

    async fn one(way: Way, limits: Limits, target: u16) -> (Self, u16) {
        let rule = entry(1, Protocol::Tcp);
        let port = port(&rule);
        (Self::new(way, limits, vec![rule], vec![exit(1, Protocol::Tcp, target)]).await, port)
    }

    async fn up(&self) {
        until("the link is up", || {
            self.entry.peer(&self.exit.key).link == LinkState::Up && self.exit.peer(&self.entry.key).link == LinkState::Up
        })
        .await;
    }
}

async fn until(what: &str, condition: impl Fn() -> bool) {
    let deadline = Instant::now() + PATIENCE;
    while !condition() {
        assert!(Instant::now() < deadline, "{what} never came true");
        sleep(Duration::from_millis(5)).await;
    }
}

async fn soon<T>(future: impl Future<Output = T>) -> T {
    tokio::time::timeout(PATIENCE, future).await.expect("in time")
}

fn own_port() -> u16 {
    static TAKEN: Mutex<BTreeSet<u16>> = Mutex::new(BTreeSet::new());
    loop {
        let port = free_port().unwrap();
        if port < 32768 && lock(&TAKEN).insert(port) {
            return port;
        }
    }
}

async fn service<F: Future<Output = ()> + Send>(serve: impl Fn(TcpStream) -> F + Clone + Send + 'static) -> u16 {
    let listener = tcp::listener(own_port()).unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let serve = serve.clone();
            tokio::spawn(async move {
                let _watched = Watched;
                serve(stream).await;
            });
        }
    });
    port
}

async fn echo() -> u16 {
    service(|mut stream| async move {
        let (mut reader, mut writer) = stream.split();
        let _ = tokio::io::copy(&mut reader, &mut writer).await;
        let _ = writer.shutdown().await;
    })
    .await
}

async fn visit(port: u16) -> TcpStream {
    TcpStream::connect(("127.0.0.1", port)).await.unwrap()
}

async fn heard(stream: &mut TcpStream, said: &[u8]) {
    stream.write_all(said).await.unwrap();
    let mut back = vec![0; said.len()];
    soon(stream.read_exact(&mut back)).await.unwrap();
    assert!(back == said);
}

async fn turned_away(port: u16) {
    let answer = async {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).await?;
        stream.write_all(b"hello").await?;
        soon(stream.read(&mut [0; 1])).await
    };
    let kind = answer.await.expect_err("a reset").kind();
    assert!(matches!(kind, io::ErrorKind::ConnectionReset | io::ErrorKind::BrokenPipe), "{kind}");
}
