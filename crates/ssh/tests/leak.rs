//! Measure retained heap per closed stream on separate single-thread runtimes. The allocator
//! charges the calling thread. Wait for close exchange before sampling and assert only client
//! growth since server logs accumulate.

mod common;

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::Arc;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::time::{Duration, Instant};

use common::{Script, id, local};
use rokan_ssh::auth::AuthKind;
use rokan_ssh::channel::{ChannelOwner, CloseReason};
use rokan_ssh::stream::{StreamChannel, StreamTarget};
use rokan_ssh::transport::{Transport, connect};
use rokan_ssh_testkit::{ServerConfig, TestServer};
use russh::MethodKind::Password;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const WARMUP: usize = 200;
const CHANNELS: usize = 2000;
const ALLOWED_PER_CHANNEL: isize = 128;

struct Counting;

static LIVE: [AtomicIsize; 5] = [const { AtomicIsize::new(0) }; 5];

thread_local! {
    static SIDE: Cell<usize> = const { Cell::new(0) };
}

fn track(delta: isize) {
    let side = SIDE.try_with(Cell::get).unwrap_or(0);
    if side != 0 {
        LIVE[side].fetch_add(delta, Ordering::Relaxed);
    }
}

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        track(layout.size() as isize);
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        track(layout.size() as isize);
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        track(-(layout.size() as isize));
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        track(new_size as isize - layout.size() as isize);
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

#[derive(Clone, Copy)]
enum Closer {
    Local,
    Peer,
}

fn live(side: usize) -> isize {
    LIVE[side].load(Ordering::Relaxed)
}

fn server_thread(side: usize) -> TestServer {
    let (started, server) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        SIDE.set(side);
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        runtime.block_on(async move {
            let config = ServerConfig {
                methods: vec![vec![Password]],
                ..ServerConfig::default()
            };
            started.send(TestServer::start(config).await).unwrap();
            std::future::pending::<()>().await
        });
    });
    server.recv().unwrap()
}

async fn until(what: &str, done: impl Fn() -> bool) {
    let started = Instant::now();
    while !done() {
        assert!(started.elapsed() < Duration::from_secs(30), "{what}");
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
}

async fn open(transport: &Transport, name: &str) -> StreamChannel {
    let target = StreamTarget::Subsystem(name.to_owned());
    transport.open_stream(ChannelOwner::Forward(id(1)), target).await.unwrap()
}

async fn cycle(transport: &Transport, server: &TestServer, probe: &mut StreamChannel, closer: Closer, count: usize) {
    let closed_before = server.client_closes().len();
    for _ in 0..count {
        match closer {
            Closer::Local => drop(open(transport, "echo").await),
            Closer::Peer => {
                let mut stream = open(transport, "hello").await;
                let mut greeting = Vec::new();
                stream.read_to_end(&mut greeting).await.unwrap();
                assert_eq!(greeting, b"hello");
                stream.shutdown().await.unwrap();
                tokio::time::timeout(Duration::from_secs(30), stream.closed().wait_for(Option::is_some))
                    .await
                    .expect("peer did not close")
                    .unwrap();
                assert_eq!(stream.ended(), Some(CloseReason::Remote));
            }
        }
    }
    if let Closer::Local = closer {
        until("server did not see every close", || server.client_closes().len() == closed_before + count).await;
    }
    until("channels still registered", || transport.channel_count() == 1).await;
    probe.write_all(b"ping").await.unwrap();
    let mut back = [0u8; 4];
    probe.read_exact(&mut back).await.unwrap();
    assert_eq!(&back, b"ping");
}

async fn per_channel(closer: Closer, client: usize, server_side: usize) -> (isize, isize) {
    SIDE.set(client);
    let server = server_thread(server_side);
    let transport = connect(local(server.port(), vec![AuthKind::Password]), Arc::new(Script::default()))
        .await
        .unwrap();
    let mut probe = open(&transport, "echo").await;
    cycle(&transport, &server, &mut probe, closer, WARMUP).await;
    let before = (live(client), live(server_side));
    cycle(&transport, &server, &mut probe, closer, CHANNELS).await;
    let after = (live(client), live(server_side));
    let n = CHANNELS as isize;
    ((after.0 - before.0) / n, (after.1 - before.1) / n)
}

#[tokio::test]
async fn local_close_leaves_nothing_behind() {
    let (client, server) = per_channel(Closer::Local, 1, 2).await;
    println!("local close: client {client} B/channel, server {server} B/channel");
    assert!(client < ALLOWED_PER_CHANNEL, "client keeps {client} bytes per closed channel");
}

#[tokio::test]
async fn peer_close_leaves_nothing_behind() {
    let (client, server) = per_channel(Closer::Peer, 3, 4).await;
    println!("peer close: client {client} B/channel, server {server} B/channel");
    assert!(client < ALLOWED_PER_CHANNEL, "client keeps {client} bytes per closed channel");
}
