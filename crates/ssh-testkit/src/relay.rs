//! Loopback SOCKS5 CONNECT and HTTP CONNECT proxies and a controllable TCP relay. Ignore target
//! names to avoid DNS and keep traffic local. HTTP fixtures exercise split headers and SSH
//! bytes arriving with the header.
//!
//! Hold one upstream read per connection for backpressure while downstream traffic continues.
//! Count bytes against the generation at read time so a new hold neither counts nor blocks a
//! released read. Retarget only future connections. To simulate a lost reply, black-hole
//! traffic before forwarding the final request. A late relay delivers what the server sends after a fixed
//! delay, in order and without slowing the server down, so elapsed time counts round trips.

use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, AtomicU16, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt, copy_bidirectional};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio::time::{Instant, sleep_until};

async fn listen<F, Fut>(serve: F) -> (SocketAddr, JoinHandle<()>)
where
    F: Fn(TcpStream) -> Fut + Send + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let task = tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            tokio::spawn(serve(stream));
        }
    });
    (addr, task)
}

async fn loopback(port: u16) -> Option<TcpStream> {
    TcpStream::connect(("127.0.0.1", port)).await.ok()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SocksTarget {
    Domain(String, u16),
    Ip(SocketAddr),
}

impl SocksTarget {
    fn port(&self) -> u16 {
        match self {
            SocksTarget::Domain(_, port) => *port,
            SocksTarget::Ip(addr) => addr.port(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SocksRequest {
    pub credentials: Option<(String, String)>,
    pub target: SocksTarget,
}

pub struct Socks5Proxy {
    pub addr: SocketAddr,
    log: Arc<Mutex<Vec<SocksRequest>>>,
    task: JoinHandle<()>,
}

impl Socks5Proxy {
    pub async fn start(credentials: Option<(String, String)>) -> Socks5Proxy {
        let log = Arc::new(Mutex::new(Vec::new()));
        let shared = (log.clone(), Arc::new(credentials));
        let (addr, task) = listen(move |stream| {
            let (log, credentials) = shared.clone();
            async move {
                let _ = socks5(stream, &log, credentials.as_ref().as_ref()).await;
            }
        })
        .await;
        Socks5Proxy { addr, log, task }
    }

    pub fn port(&self) -> u16 {
        self.addr.port()
    }

    pub fn requests(&self) -> Vec<SocksRequest> {
        self.log.lock().unwrap().clone()
    }
}

impl Drop for Socks5Proxy {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn read_string(stream: &mut TcpStream) -> std::io::Result<String> {
    let len = stream.read_u8().await?;
    let mut bytes = vec![0; len.into()];
    stream.read_exact(&mut bytes).await?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

async fn socks5(mut stream: TcpStream, log: &Mutex<Vec<SocksRequest>>, expected: Option<&(String, String)>) -> std::io::Result<()> {
    let mut head = [0u8; 2];
    stream.read_exact(&mut head).await?;
    let mut methods = vec![0; head[1].into()];
    stream.read_exact(&mut methods).await?;
    let method = if expected.is_some() { 2 } else { 0 };
    if !methods.contains(&method) {
        return stream.write_all(&[5, 0xFF]).await;
    }
    stream.write_all(&[5, method]).await?;
    let mut credentials = None;
    if let Some(expected) = expected {
        stream.read_u8().await?;
        let given = (read_string(&mut stream).await?, read_string(&mut stream).await?);
        let ok = given == *expected;
        credentials = Some(given);
        stream.write_all(&[1, if ok { 0 } else { 1 }]).await?;
        if !ok {
            return Ok(());
        }
    }
    let mut request = [0u8; 4];
    stream.read_exact(&mut request).await?;
    let host = match request[3] {
        1 => IpAddr::from(stream.read_u32().await?.to_be_bytes()).to_string(),
        3 => read_string(&mut stream).await?,
        4 => IpAddr::from(stream.read_u128().await?.to_be_bytes()).to_string(),
        _ => return Ok(()),
    };
    let port = stream.read_u16().await?;
    let target = match host.parse::<IpAddr>() {
        Ok(ip) if request[3] != 3 => SocksTarget::Ip(SocketAddr::new(ip, port)),
        _ => SocksTarget::Domain(host, port),
    };
    let port = target.port();
    log.lock().unwrap().push(SocksRequest { credentials, target });
    let Some(mut upstream) = loopback(port).await else {
        return stream.write_all(&[5, 5, 0, 1, 0, 0, 0, 0, 0, 0]).await;
    };
    stream.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).await?;
    copy_bidirectional(&mut stream, &mut upstream).await.map(drop)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HttpReply {
    Established,
    ServerBytesInHeaderPacket,
    HeaderInPieces,
    Refuse { status: u16, body: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpRequest {
    pub request_line: String,
    pub headers: Vec<(String, String)>,
}

impl HttpRequest {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

pub struct HttpProxy {
    pub addr: SocketAddr,
    log: Arc<Mutex<Vec<HttpRequest>>>,
    task: JoinHandle<()>,
}

impl HttpProxy {
    pub async fn start(reply: HttpReply) -> HttpProxy {
        let log = Arc::new(Mutex::new(Vec::new()));
        let shared = (log.clone(), Arc::new(reply));
        let (addr, task) = listen(move |stream| {
            let (log, reply) = shared.clone();
            async move {
                let _ = http(stream, &log, &reply).await;
            }
        })
        .await;
        HttpProxy { addr, log, task }
    }

    pub fn port(&self) -> u16 {
        self.addr.port()
    }

    pub fn requests(&self) -> Vec<HttpRequest> {
        self.log.lock().unwrap().clone()
    }
}

impl Drop for HttpProxy {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn http(mut stream: TcpStream, log: &Mutex<Vec<HttpRequest>>, reply: &HttpReply) -> std::io::Result<()> {
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        head.push(stream.read_u8().await?);
    }
    let text = String::from_utf8_lossy(&head).into_owned();
    let mut lines = text.split("\r\n").filter(|l| !l.is_empty());
    let request_line = lines.next().unwrap_or_default().to_owned();
    let headers = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(n, v)| (n.trim().to_owned(), v.trim().to_owned()))
        .collect();
    let port = request_line
        .split(' ')
        .nth(1)
        .and_then(|authority| authority.rsplit_once(':'))
        .and_then(|(_, port)| port.parse().ok());
    log.lock().unwrap().push(HttpRequest { request_line, headers });
    if let HttpReply::Refuse { status, body } = reply {
        let response = format!(
            "HTTP/1.1 {status} Refused\r\nProxy-Authenticate: Basic\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        return stream.write_all(response.as_bytes()).await;
    }
    let Some(mut upstream) = (match port {
        Some(port) => loopback(port).await,
        None => None,
    }) else {
        return stream.write_all(b"HTTP/1.1 502 Bad Gateway\r\n\r\n").await;
    };
    const OK: &[u8] = b"HTTP/1.1 200 Connection established\r\n\r\n";
    match reply {
        HttpReply::ServerBytesInHeaderPacket => {
            let mut packet = OK.to_vec();
            let mut first = [0u8; 256];
            let n = upstream.read(&mut first).await?;
            packet.extend_from_slice(&first[..n]);
            stream.write_all(&packet).await?;
        }
        HttpReply::HeaderInPieces => {
            for piece in [&OK[..12], &OK[12..37], &OK[37..]] {
                stream.write_all(piece).await?;
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }
        _ => stream.write_all(OK).await?,
    }
    copy_bidirectional(&mut stream, &mut upstream).await.map(drop)
}

struct RelayState {
    target: AtomicU16,
    blackhole: AtomicBool,
    pass_one: AtomicBool,
    cut: watch::Sender<bool>,
    hold: watch::Sender<Hold>,
    connections: Mutex<usize>,
}

#[derive(Default)]
struct Hold {
    generation: u64,
    on: bool,
    bytes: usize,
}

impl RelayState {
    fn captured(&self) -> Option<u64> {
        let hold = self.hold.borrow();
        hold.on.then_some(hold.generation)
    }

    fn acknowledge(&self, generation: u64, bytes: usize) {
        self.hold.send_if_modified(|hold| {
            let current = hold.on && hold.generation == generation;
            if current {
                hold.bytes += bytes;
            }
            current
        });
    }
}

pub struct Relay {
    pub addr: SocketAddr,
    state: Arc<RelayState>,
    task: JoinHandle<()>,
}

impl Relay {
    pub async fn start(target_port: u16) -> Relay {
        Relay::late(target_port, Duration::ZERO).await
    }

    pub async fn late(target_port: u16, lag: Duration) -> Relay {
        let state = Arc::new(RelayState {
            target: AtomicU16::new(target_port),
            blackhole: AtomicBool::new(false),
            pass_one: AtomicBool::new(false),
            cut: watch::Sender::new(false),
            hold: watch::Sender::default(),
            connections: Mutex::new(0),
        });
        let shared = state.clone();
        let (addr, task) = listen(move |client| {
            let state = shared.clone();
            async move {
                *state.connections.lock().unwrap() += 1;
                let Some(server) = loopback(state.target.load(Ordering::SeqCst)).await else {
                    return;
                };
                let (client_read, client_write) = client.into_split();
                let (server_read, server_write) = server.into_split();
                let mut cut = state.cut.subscribe();
                let down = async {
                    match lag.is_zero() {
                        true => pump(server_read, client_write, &state, false).await,
                        false => trail(server_read, client_write, lag).await,
                    }
                };
                tokio::select! {
                    _ = async { tokio::join!(pump(client_read, server_write, &state, true), down) } => {}
                    () = async { drop(cut.wait_for(|cut| *cut).await) } => {}
                }
            }
        })
        .await;
        Relay { addr, state, task }
    }

    pub fn port(&self) -> u16 {
        self.addr.port()
    }

    pub fn connections(&self) -> usize {
        *self.state.connections.lock().unwrap()
    }

    pub fn cut(&self) {
        self.state.cut.send_replace(true);
    }

    pub fn restore(&self) {
        self.state.cut.send_replace(false);
    }

    pub fn retarget(&self, port: u16) {
        self.state.target.store(port, Ordering::SeqCst);
    }

    pub fn blackhole(&self) {
        self.state.blackhole.store(true, Ordering::SeqCst);
    }

    pub fn hold_upstream(&self) {
        self.state.hold.send_if_modified(|hold| {
            let start = !hold.on;
            if start {
                *hold = Hold {
                    generation: hold.generation + 1,
                    on: true,
                    bytes: 0,
                };
            }
            start
        });
    }

    pub async fn holding(&self, bytes: usize) {
        let _ = self.state.hold.subscribe().wait_for(|hold| hold.on && hold.bytes >= bytes).await;
    }

    pub fn release(&self) {
        self.state.hold.send_modify(|hold| {
            hold.on = false;
            hold.bytes = 0;
        });
    }

    pub fn pass_one_then_cut(&self) {
        self.state.pass_one.store(true, Ordering::SeqCst);
    }
}

impl Drop for Relay {
    fn drop(&mut self) {
        self.cut();
        self.task.abort();
    }
}

async fn trail(mut from: OwnedReadHalf, mut to: OwnedWriteHalf, lag: Duration) {
    let (queue, mut due) = mpsc::unbounded_channel();
    let read = async move {
        let mut buf = vec![0u8; 16 * 1024];
        while let Ok(n @ 1..) = from.read(&mut buf).await {
            let _ = queue.send((Instant::now() + lag, buf[..n].to_vec()));
        }
    };
    let write = async {
        while let Some((at, bytes)) = due.recv().await {
            sleep_until(at).await;
            if to.write_all(&bytes).await.is_err() {
                return;
            }
        }
    };
    tokio::join!(read, write);
}

async fn pump(mut from: OwnedReadHalf, mut to: OwnedWriteHalf, state: &RelayState, upstream: bool) {
    let mut buf = vec![0u8; 16 * 1024];
    loop {
        let n = match from.read(&mut buf).await {
            Ok(0) | Err(_) => return,
            Ok(n) => n,
        };
        if upstream && let Some(generation) = state.captured() {
            state.acknowledge(generation, n);
            let _ = state.hold.subscribe().wait_for(|hold| !hold.on || hold.generation != generation).await;
        }
        let last = upstream && state.pass_one.swap(false, Ordering::SeqCst);
        if last {
            state.blackhole.store(true, Ordering::SeqCst);
        }
        if (last || !state.blackhole.load(Ordering::SeqCst)) && to.write_all(&buf[..n]).await.is_err() {
            return;
        }
        if last {
            state.cut.send_replace(true);
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use tokio::time::timeout;

    use super::*;

    #[tokio::test]
    async fn a_hold_counts_only_the_bytes_it_holds() {
        let upstream = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let relay = Relay::start(upstream.local_addr().unwrap().port()).await;
        let mut client = TcpStream::connect(relay.addr).await.unwrap();
        relay.hold_upstream();
        let early = timeout(Duration::from_millis(100), relay.holding(1)).await;
        assert!(early.is_err(), "holding before any byte was held");
        client.write_all(b"bytes").await.unwrap();
        timeout(Duration::from_secs(5), relay.holding(5)).await.expect("the hold never took effect");
        assert!(timeout(Duration::ZERO, relay.holding(6)).await.is_err(), "holding more bytes than were sent");
    }
}
