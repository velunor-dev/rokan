//! `rokan_ssh::sftp` against the in-process server's `sftp` subsystem, which serves a temporary
//! directory and is reached only with the server's run password (`exec_password`). Unix only: the
//! server's subsystem uses Unix file modes and the tests make symbolic links.

#![cfg(unix)]

mod common;

use std::ops::Range;
use std::path::Path;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use common::{Script, id, local};
use rokan_ssh::auth::AuthKind;
use rokan_ssh::channel::{ChannelError, ChannelOwner};
use rokan_ssh::sftp::{BLOCK, CopyError, Extension, Handle, Kind, REQUESTS, Sftp, SftpError, Statvfs};
use rokan_ssh::stream::{StreamChannel, StreamTarget};
use rokan_ssh::transport::{Transport, connect};
use rokan_ssh_testkit::{Relay, ServerConfig, SftpConfig, TestServer, ed25519_key};
use russh::MethodKind::{Password, PublicKey};
use std::os::unix::fs::{PermissionsExt, symlink};
use tokio::io::AsyncWrite;

const REPLY: Duration = Duration::from_secs(30);
const COPY: Duration = Duration::from_secs(60);

struct Fixture {
    sftp: Arc<Sftp>,
    transport: Transport,
    server: TestServer,
    root: tempfile::TempDir,
    _relay: Option<Relay>,
}

impl Fixture {
    fn root(&self) -> String {
        self.root.path().to_str().unwrap().to_owned()
    }

    fn path(&self, name: &str) -> String {
        format!("{}/{name}", self.root())
    }

    fn local(&self, name: &str) -> std::path::PathBuf {
        self.root.path().join(name)
    }
}

async fn open(transport: &Transport) -> Result<StreamChannel, ChannelError> {
    transport.open_stream(ChannelOwner::Sftp, StreamTarget::Subsystem("sftp".to_owned())).await
}

async fn start(sftp: impl FnOnce(&Path) -> SftpConfig) -> Fixture {
    reach(sftp, None).await
}

async fn late(lag: Duration) -> Fixture {
    reach(|root| SftpConfig::new(root.to_owned()), Some(lag)).await
}

async fn reach(sftp: impl FnOnce(&Path) -> SftpConfig, lag: Option<Duration>) -> Fixture {
    let root = tempfile::tempdir().unwrap();
    let server = TestServer::start(ServerConfig {
        methods: vec![vec![Password]],
        sftp: Some(sftp(root.path())),
        ..ServerConfig::default()
    })
    .await;
    let script = Script {
        password: Ok(Some(server.exec_password().unwrap().to_owned())),
        ..Script::default()
    };
    let relay = match lag {
        Some(lag) => Some(Relay::late(server.port(), lag).await),
        None => None,
    };
    let port = relay.as_ref().map_or(server.port(), Relay::port);
    let transport = connect(local(port, vec![AuthKind::Password]), Arc::new(script)).await.unwrap();
    let sftp = Sftp::open(open(&transport).await.unwrap(), REPLY).await.unwrap();
    Fixture {
        sftp,
        transport,
        server,
        root,
        _relay: relay,
    }
}

async fn fixture() -> Fixture {
    start(|root| SftpConfig::new(root.to_owned())).await
}

fn pattern(len: usize) -> Vec<u8> {
    (0..len).map(|i| (i % 251) as u8).collect()
}

async fn until(what: &str, done: impl Fn() -> bool) {
    let started = Instant::now();
    while !done() {
        assert!(started.elapsed() < Duration::from_secs(5), "{what}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

async fn fetch(f: &Fixture, name: &str, range: Range<u64>) -> Result<(Vec<u8>, u64), CopyError> {
    let handle = f.sftp.open_read(&f.path(name)).await.unwrap();
    let (mut to, moved) = (Vec::new(), AtomicU64::new(0));
    f.sftp.download(&handle, range, &mut to, &moved).await?;
    f.sftp.close(handle).await.unwrap();
    Ok((to, moved.into_inner()))
}

async fn send(f: &Fixture, handle: Handle, offset: u64, data: &[u8]) -> Result<(u64, u64), CopyError> {
    let moved = AtomicU64::new(0);
    let written = f.sftp.upload(&handle, offset, &mut &data[..], &moved).await?;
    f.sftp.close(handle).await.unwrap();
    Ok((written, moved.into_inner()))
}

struct Stuck(Arc<AtomicBool>);

impl AsyncWrite for Stuck {
    fn poll_write(self: Pin<&mut Self>, _: &mut Context<'_>, _: &[u8]) -> Poll<std::io::Result<usize>> {
        self.0.store(true, Ordering::SeqCst);
        Poll::Pending
    }

    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}

fn closed_after(ops: &[String], opened: &str) -> bool {
    ops.iter()
        .position(|op| op == opened)
        .is_some_and(|at| ops[at..].iter().any(|op| op == "close"))
}

#[tokio::test]
async fn init_reads_the_extensions() {
    let full = fixture().await;
    assert!(full.sftp.supports(Extension::PosixRename) && full.sftp.supports(Extension::Fsync));

    let bare = start(|root| SftpConfig {
        posix_rename: false,
        fsync: false,
        ..SftpConfig::new(root.to_owned())
    })
    .await;
    assert!(!bare.sftp.supports(Extension::PosixRename));
    assert!(!bare.sftp.supports(Extension::Fsync));
    std::fs::write(bare.local("a"), pattern(3)).unwrap();
    assert_eq!(bare.sftp.rename_over(&bare.path("a"), &bare.path("b")).await, Err(SftpError::Unsupported));
    let handle = bare.sftp.open_write(&bare.path("a")).await.unwrap();
    assert_eq!(bare.sftp.sync(&handle).await, Err(SftpError::Unsupported));
    bare.sftp.close(handle).await.unwrap();
    let ops = bare.server.sftp().ops();
    assert!(!ops.iter().any(|op| op.starts_with("posix-rename") || op.starts_with("fsync")), "{ops:?}");
}

#[tokio::test]
async fn lset_mode_sets_the_entry_itself_and_never_follows_a_link() {
    let f = fixture().await;
    assert!(f.sftp.supports(Extension::Lsetstat));
    std::fs::write(f.local("a"), pattern(3)).unwrap();
    std::fs::set_permissions(f.local("a"), std::fs::Permissions::from_mode(0o644)).unwrap();
    symlink(f.local("a"), f.local("l")).unwrap();
    f.sftp.lset_mode(&f.path("a"), 0o640).await.unwrap();
    assert_eq!(f.sftp.lstat(&f.path("a")).await.unwrap().mode, Some(0o640));
    assert!(matches!(f.sftp.lset_mode(&f.path("l"), 0o600).await, Err(SftpError::Failure(_))));
    assert_eq!(f.sftp.lstat(&f.path("a")).await.unwrap().mode, Some(0o640));
    assert_eq!(ops_on(&f, &f.path("l")), [format!("lsetstat {}", f.path("l"))]);

    let bare = start(|root| SftpConfig {
        lsetstat: false,
        ..SftpConfig::new(root.to_owned())
    })
    .await;
    assert!(!bare.sftp.supports(Extension::Lsetstat));
    std::fs::write(bare.local("a"), pattern(3)).unwrap();
    assert_eq!(bare.sftp.lset_mode(&bare.path("a"), 0o600).await, Err(SftpError::Unsupported));
    let ops = bare.server.sftp().ops();
    assert!(!ops.iter().any(|op| op.starts_with("lsetstat")), "{ops:?}");
}

#[tokio::test]
async fn list_reports_kinds_sizes_and_modes() {
    let f = fixture().await;
    std::fs::write(f.local("a.txt"), pattern(5)).unwrap();
    std::fs::set_permissions(f.local("a.txt"), std::fs::Permissions::from_mode(0o640)).unwrap();
    std::fs::create_dir(f.local("b")).unwrap();
    symlink(f.local("a.txt"), f.local("c")).unwrap();

    let mut entries = f.sftp.list(&f.root(), 100).await.unwrap();
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    let names = entries.iter().map(|entry| entry.name.as_str()).collect::<Vec<_>>();
    assert_eq!(names, ["a.txt", "b", "c"]);
    let kinds = entries.iter().map(|entry| entry.meta.kind).collect::<Vec<_>>();
    assert_eq!(kinds, [Kind::File, Kind::Dir, Kind::Symlink]);
    assert_eq!(entries[0].meta.size, Some(5));
    assert_eq!(entries[0].meta.mode, Some(0o640));
    assert!(entries.iter().all(|entry| entry.addressable));
    listing_closed(&f).await;
}

async fn listing_closed(f: &Fixture) {
    let opened = format!("opendir {}", f.root());
    until("the listing left its handle open", || closed_after(&f.server.sftp().ops(), &opened)).await;
}

fn fill(f: &Fixture, files: usize) {
    for n in 0..files {
        std::fs::write(f.local(&format!("f{n}")), b"").unwrap();
    }
}

#[tokio::test]
async fn a_listing_takes_few_round_trips() {
    const LAG: Duration = Duration::from_millis(250);
    for (files, trips) in [(0, 2), (90, 2), (290, 2), (700, 4)] {
        let f = late(LAG).await;
        f.server.sftp().batch(100);
        fill(&f, files);
        let started = Instant::now();
        let entries = f.sftp.list(&f.root(), 1000).await.unwrap();
        let took = started.elapsed();
        assert!(took >= LAG * trips && took < LAG * (trips + 1), "{files} files took {took:?}");
        let names: std::collections::HashSet<_> = entries.iter().map(|entry| &entry.name).collect();
        assert_eq!((entries.len(), names.len()), (files, files));
        listing_closed(&f).await;
    }
}

#[tokio::test]
async fn a_listing_sends_its_close_without_waiting_for_the_reply() {
    let f = fixture().await;
    fill(&f, 1);
    f.server.sftp().stall("close", 1);
    let listed = tokio::time::timeout(Duration::from_secs(5), f.sftp.list(&f.root(), 100)).await;
    assert_eq!(listed.expect("the listing waited for its close").unwrap().len(), 1);

    let f = fixture().await;
    f.sftp.mkdir(&f.path("d")).await.unwrap();
    for _ in 0..20 {
        f.sftp.list(&f.path("d"), 100).await.unwrap();
        f.sftp.lstat(&f.path("d")).await.unwrap();
    }
    let ops = f.server.sftp().ops();
    assert!(ops.windows(2).all(|pair| !pair[1].starts_with("lstat") || pair[0] == "close"), "{ops:?}");
}

#[tokio::test]
async fn only_an_error_before_the_end_fails_a_listing() {
    for (nth, fails) in [(1, true), (2, true), (3, false), (4, false)] {
        let f = fixture().await;
        f.server.sftp().batch(3);
        fill(&f, 1);
        f.server.sftp().fail("readdir", nth);
        let listed = f.sftp.list(&f.root(), 100).await;
        assert_eq!(matches!(listed, Err(SftpError::Failure(_))), fails, "{nth}: {listed:?}");
        listing_closed(&f).await;
        assert_eq!(f.sftp.list(&f.root(), 100).await.unwrap().len(), 1);
    }
}

#[tokio::test]
async fn a_cancelled_listing_closes_its_handle() {
    const LAG: Duration = Duration::from_millis(200);
    for wait in [LAG / 2, LAG * 3 / 2] {
        let f = late(LAG).await;
        fill(&f, 1);
        assert!(tokio::time::timeout(wait, f.sftp.list(&f.root(), 100)).await.is_err());
        listing_closed(&f).await;
        assert_eq!(f.sftp.list(&f.root(), 100).await.unwrap().len(), 1);
    }
}

#[tokio::test]
async fn a_lost_connection_ends_a_listing() {
    let f = fixture().await;
    fill(&f, 1);
    f.server.sftp().hang_up("readdir", 2, false);
    assert_eq!(f.sftp.list(&f.root(), 100).await, Err(SftpError::Closed));
    assert!(f.sftp.is_closed());
}

#[tokio::test]
async fn names_that_cannot_be_addressed_are_flagged() {
    let f = fixture().await;
    std::fs::write(f.local("real.txt"), pattern(4)).unwrap();
    for name in [&b"a\xffb"[..], b"x/y", b"/abs"] {
        f.server.sftp().extra_name(&f.root(), name);
    }

    let entries = f.sftp.list(&f.root(), 100).await.unwrap();
    assert_eq!(entries.len(), 4, "{entries:?}");
    let flagged = entries
        .iter()
        .filter(|entry| !entry.addressable)
        .map(|entry| entry.name.as_str())
        .collect::<Vec<_>>();
    assert_eq!(flagged.len(), 3, "{entries:?}");
    assert!(flagged.contains(&"a\u{fffd}b"), "{flagged:?}");
    assert!(entries.iter().any(|entry| entry.name == "real.txt" && entry.addressable), "{entries:?}");
}

#[tokio::test]
async fn a_listing_past_the_limit_is_refused() {
    let f = fixture().await;
    for n in 0..5 {
        std::fs::write(f.local(&format!("f{n}")), pattern(n + 1)).unwrap();
    }

    assert_eq!(f.sftp.list(&f.root(), 3).await, Err(SftpError::TooMany));
    listing_closed(&f).await;
    let ops = f.server.sftp().ops();
    let reads = ops.iter().take_while(|op| *op != "close").filter(|op| *op == "readdir").count();
    assert!(reads <= 4, "{ops:?}");
    assert_eq!(f.sftp.list(&f.root(), 5).await.unwrap().len(), 5);
}

#[tokio::test]
async fn a_failed_close_does_not_hide_the_listing_error() {
    let f = fixture().await;
    for n in 0..5 {
        std::fs::write(f.local(&format!("f{n}")), pattern(n + 1)).unwrap();
    }

    f.server.sftp().fail("close", 1);
    assert_eq!(f.sftp.list(&f.root(), 3).await, Err(SftpError::TooMany));
    listing_closed(&f).await;
}

#[tokio::test]
async fn status_codes_map_to_errors() {
    let f = fixture().await;
    assert_eq!(f.sftp.stat(&f.path("missing")).await, Err(SftpError::NotFound));
    let outside = f.root.path().parent().unwrap().to_str().unwrap().to_owned();
    assert_eq!(f.sftp.stat(&outside).await, Err(SftpError::PermissionDenied));

    f.server.sftp().fail("mkdir", 1);
    assert!(matches!(f.sftp.mkdir(&f.path("d")).await, Err(SftpError::Failure(_))));
    f.sftp.mkdir(&f.path("d")).await.unwrap();
    assert!(f.local("d").is_dir());

    let before = f.server.sftp().ops().len();
    assert!(matches!(f.sftp.stat(&f.path("a\0b")).await, Err(SftpError::Protocol(_))));
    assert_eq!(f.server.sftp().ops().len(), before);
}

#[tokio::test]
async fn file_operations_round_trip() {
    let f = fixture().await;
    let sftp = &f.sftp;
    sftp.mkdir(&f.path("d")).await.unwrap();
    assert_eq!(sftp.stat(&f.path("d")).await.unwrap().kind, Kind::Dir);

    let handle = sftp.create(&f.path("d/a"), 0o644).await.unwrap();
    sftp.close(handle).await.unwrap();
    assert!(f.local("d/a").is_file());
    assert!(matches!(sftp.create(&f.path("d/a"), 0o644).await, Err(SftpError::Failure(_))));
    symlink(f.local("d/nowhere"), f.local("d/link")).unwrap();
    assert!(matches!(sftp.create(&f.path("d/link"), 0o644).await, Err(SftpError::Failure(_))));
    assert!(!f.local("d/nowhere").exists());

    sftp.rename(&f.path("d/a"), &f.path("d/b")).await.unwrap();
    assert!(!f.local("d/a").exists() && f.local("d/b").is_file());
    std::fs::write(f.local("d/c"), pattern(7)).unwrap();
    assert!(matches!(sftp.rename(&f.path("d/b"), &f.path("d/c")).await, Err(SftpError::Failure(_))));
    assert_eq!(std::fs::read(f.local("d/c")).unwrap(), pattern(7));
    sftp.rename_over(&f.path("d/b"), &f.path("d/c")).await.unwrap();
    assert!(!f.local("d/b").exists());
    assert_eq!(std::fs::read(f.local("d/c")).unwrap(), b"");

    sftp.set_mode(&f.path("d/c"), 0o600).await.unwrap();
    assert_eq!(sftp.stat(&f.path("d/c")).await.unwrap().mode, Some(0o600));
    let handle = sftp.open_write(&f.path("d/c")).await.unwrap();
    sftp.fset_mode(&handle, 0o640).await.unwrap();
    let meta = sftp.fstat(&handle).await.unwrap();
    assert_eq!((meta.kind, meta.mode, meta.size), (Kind::File, Some(0o640), Some(0)));
    sftp.sync(&handle).await.unwrap();
    sftp.close(handle).await.unwrap();
    assert_eq!(sftp.lstat(&f.path("d/link")).await.unwrap().kind, Kind::Symlink);

    sftp.remove(&f.path("d/c")).await.unwrap();
    sftp.remove(&f.path("d/link")).await.unwrap();
    sftp.rmdir(&f.path("d")).await.unwrap();
    assert!(!f.local("d").exists());
    assert_eq!(sftp.realpath(&f.path("x/../y")).await.unwrap(), f.path("y"));
}

fn ops_on(f: &Fixture, path: &str) -> Vec<String> {
    let suffix = format!(" {path}");
    f.server.sftp().ops().into_iter().filter(|op| op.ends_with(&suffix)).collect()
}

#[tokio::test]
async fn a_private_directory_is_owner_only() {
    let f = fixture().await;
    let path = f.path("p");
    f.sftp.mkdir_private(&path).await.unwrap();
    assert_eq!(ops_on(&f, &path), [format!("mkdir {path}"), format!("setstat {path}")]);
    let meta = f.sftp.lstat(&path).await.unwrap();
    assert_eq!((meta.kind, meta.mode.map(|mode| mode & 0o777)), (Kind::Dir, Some(0o700)));
}

#[tokio::test]
async fn a_private_directory_asks_for_its_mode_when_made() {
    let f = fixture().await;
    let path = f.path("p");
    f.server.sftp().fail("setstat", 1);
    assert!(matches!(f.sftp.mkdir_private(&path).await, Err(SftpError::Failure(_))));
    assert_eq!(f.sftp.lstat(&path).await.unwrap().mode.map(|mode| mode & 0o777), Some(0o700));
}

#[tokio::test]
async fn a_fixture_can_track_directory_creation_before_setstat() {
    let f = fixture().await;
    let path = f.path("fixture");
    f.server.sftp().fail("setstat", 1);
    f.sftp.mkdir_with_mode(&path, 0o700).await.unwrap();
    assert_eq!(ops_on(&f, &path), [format!("mkdir {path}")]);
    assert_eq!(f.sftp.lstat(&path).await.unwrap().mode.map(|mode| mode & 0o777), Some(0o700));
    assert!(f.sftp.set_mode(&path, 0o700).await.is_err());
    f.sftp.rmdir(&path).await.unwrap();
    assert_eq!(f.sftp.lstat(&path).await, Err(SftpError::NotFound));
}

#[tokio::test]
async fn a_private_directory_never_takes_over_a_path() {
    let f = fixture().await;
    std::fs::create_dir(f.local("p")).unwrap();
    std::fs::set_permissions(f.local("p"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = f.path("p");
    assert!(f.sftp.mkdir_private(&path).await.is_err());
    assert_eq!(f.sftp.lstat(&path).await.unwrap().mode.map(|mode| mode & 0o777), Some(0o755));
    assert!(!ops_on(&f, &path).iter().any(|op| op.starts_with("setstat")));

    symlink(f.local("p"), f.local("l")).unwrap();
    assert!(f.sftp.mkdir_private(&f.path("l")).await.is_err());
    assert_eq!(f.sftp.lstat(&path).await.unwrap().mode.map(|mode| mode & 0o777), Some(0o755));
}

#[tokio::test]
async fn a_dropped_open_is_closed() {
    let f = fixture().await;
    std::fs::write(f.local("a"), pattern(9)).unwrap();
    let path = f.path("a");
    let mut open = Box::pin(f.sftp.open_read(&path));
    let pending = std::future::poll_fn(|cx| Poll::Ready(open.as_mut().poll(cx).is_pending())).await;
    assert!(pending, "the open finished within one poll");
    drop(open);
    let opened = format!("open {path}");
    until("the abandoned open was not closed", || closed_after(&f.server.sftp().ops(), &opened)).await;
}

#[tokio::test]
async fn the_session_reports_its_end() {
    let f = fixture().await;
    assert!(!f.sftp.is_closed());
    f.server.sftp().hang_up("stat", 1, false);
    assert_eq!(f.sftp.stat(&f.root()).await, Err(SftpError::Closed));
    assert!(f.sftp.is_closed());
    assert_eq!(f.sftp.mkdir(&f.path("d")).await, Err(SftpError::Closed));
    assert_eq!(f.sftp.list(&f.root(), 10).await, Err(SftpError::Closed));
    assert!(!f.local("d").exists());
}

#[tokio::test]
async fn the_sftp_subsystem_needs_the_run_password() {
    let root = tempfile::tempdir().unwrap();
    let server = TestServer::start(ServerConfig {
        methods: vec![vec![Password], vec![PublicKey]],
        authorized_keys: vec![ed25519_key(1).public_key().clone()],
        sftp: Some(SftpConfig::new(root.path().to_owned())),
        ..ServerConfig::default()
    })
    .await;
    let script = Script {
        keys: vec![(id(1), Ok(Arc::new(ed25519_key(1))))],
        ..Script::default()
    };
    let transport = connect(local(server.port(), vec![AuthKind::PublicKey(id(1))]), Arc::new(script)).await.unwrap();
    assert!(matches!(open(&transport).await.err(), Some(ChannelError::Rejected(_))));
}

#[tokio::test]
async fn a_range_is_read_whole_and_ends_with_the_file() {
    let f = fixture().await;
    let data = pattern(5 * BLOCK + 9);
    std::fs::write(f.local("a"), &data).unwrap();
    let handle = f.sftp.open_read(&f.path("a")).await.unwrap();
    let len = data.len() as u64;
    for limit in [BLOCK as u32, 1000] {
        f.server.sftp().short_reads(limit);
        for range in [0..len, 7..3 * BLOCK as u64, 0..len + 10, BLOCK as u64..20 * BLOCK as u64, len..len + 1, 0..0] {
            let want = &data[range.start as usize..range.end.min(len) as usize];
            assert!(f.sftp.read_range(&handle, range.clone()).await.unwrap() == want, "{limit} {range:?}");
        }
    }
    f.server.sftp().fail_read(&f.path("a"));
    assert!(matches!(f.sftp.read_range(&handle, 0..len).await, Err(SftpError::Failure(_))));
}

#[tokio::test]
async fn download_copies_a_range_in_order() {
    for (case, size, start, limit) in [("offset", (1 << 20) + 5, 7, None), ("short reads", 300 * 1024, 0, Some(1000))] {
        println!("{case}");
        let f = fixture().await;
        let data = pattern(size);
        std::fs::write(f.local("a"), &data).unwrap();
        if let Some(limit) = limit {
            f.server.sftp().short_reads(limit);
        }
        let (got, moved) = fetch(&f, "a", start..data.len() as u64).await.unwrap();
        assert!(got == data[start as usize..], "{case}: {} bytes differ from the source", got.len());
        assert_eq!(moved, data.len() as u64 - start, "{case}");
    }
}

#[tokio::test]
async fn download_of_a_shrunken_file_is_short() {
    let f = fixture().await;
    let data = pattern(100 * 1024);
    std::fs::write(f.local("a"), &data).unwrap();
    let result = fetch(&f, "a", 0..data.len() as u64 + 10).await;
    assert!(matches!(result, Err(CopyError::Short)), "{result:?}");
}

#[tokio::test]
async fn upload_writes_from_an_offset() {
    let f = fixture().await;
    let whole = pattern(10 + 300 * 1024);
    std::fs::write(f.local("a"), &whole[..10]).unwrap();
    let handle = f.sftp.open_write(&f.path("a")).await.unwrap();
    let (written, moved) = send(&f, handle, 10, &whole[10..]).await.unwrap();
    assert_eq!((written, moved), (300 * 1024, 300 * 1024));
    assert!(std::fs::read(f.local("a")).unwrap() == whole);
}

#[tokio::test]
async fn empty_and_block_aligned_sizes() {
    let f = fixture().await;
    for len in [0, BLOCK, 2 * BLOCK] {
        let data = pattern(len);
        let name = format!("f{len}");
        let handle = f.sftp.create(&f.path(&name), 0o644).await.unwrap();
        assert_eq!(send(&f, handle, 0, &data).await.unwrap(), (len as u64, len as u64));
        assert!(std::fs::read(f.local(&name)).unwrap() == data, "upload of {len}");
        let (got, moved) = fetch(&f, &name, 0..len as u64).await.unwrap();
        assert!(got == data, "download of {len}");
        assert_eq!(moved, len as u64);
    }
}

#[tokio::test]
async fn two_copies_share_the_budget_without_stalling() {
    let f = fixture().await;
    let data = pattern(4 << 20);
    let len = data.len() as u64;
    std::fs::write(f.local("down"), &data).unwrap();
    let (up, down_path) = (f.sftp.create(&f.path("up"), 0o644).await.unwrap(), f.path("down"));
    let both = async { tokio::join!(fetch(&f, "down", 0..len), send(&f, up, 0, &data), f.sftp.stat(&down_path)) };
    let (down, up, stat) = tokio::time::timeout(COPY, both).await.expect("a download and an upload stalled");
    assert!(down.unwrap().0 == data);
    assert_eq!(up.unwrap(), (len, len));
    assert!(std::fs::read(f.local("up")).unwrap() == data);
    assert_eq!(stat.unwrap().size, Some(len));

    let both = async { tokio::join!(fetch(&f, "down", 0..len), fetch(&f, "up", 0..len)) };
    let (first, second) = tokio::time::timeout(COPY, both).await.expect("two downloads stalled");
    assert!(first.unwrap().0 == data && second.unwrap().0 == data);
}

#[tokio::test]
async fn a_slow_local_writer_holds_back_requests() {
    let f = fixture().await;
    let len = 8 << 20;
    std::fs::write(f.local("a"), pattern(len)).unwrap();
    let handle = f.sftp.open_read(&f.path("a")).await.unwrap();
    let (called, moved) = (Arc::new(AtomicBool::new(false)), AtomicU64::new(0));
    let mut stuck = Stuck(called.clone());
    let copy = f.sftp.download(&handle, 0..len as u64, &mut stuck, &moved);
    tokio::select! {
        result = copy => panic!("the download ended: {result:?}"),
        () = async {
            until("the writer was not called", || called.load(Ordering::SeqCst)).await;
            f.sftp.stat(&f.root()).await.unwrap();
            let served = f.server.sftp().moved();
            f.sftp.stat(&f.root()).await.unwrap();
            assert_eq!(f.server.sftp().moved(), served);
            assert!(served <= (REQUESTS * BLOCK) as u64, "{served}");
        } => {}
    }
}

#[tokio::test]
async fn a_dropped_copy_returns_its_permits() {
    let f = fixture().await;
    let data = pattern(8 << 20);
    std::fs::write(f.local("a"), &data).unwrap();
    let handle = f.sftp.open_read(&f.path("a")).await.unwrap();
    let (called, moved) = (Arc::new(AtomicBool::new(false)), AtomicU64::new(0));
    let mut stuck = Stuck(called.clone());
    let mut copy = Box::pin(f.sftp.download(&handle, 0..data.len() as u64, &mut stuck, &moved));
    tokio::select! {
        result = &mut copy => panic!("the download ended: {result:?}"),
        () = until("the writer was not called", || called.load(Ordering::SeqCst)) => {}
    }
    drop(copy);

    let again = tokio::time::timeout(COPY, fetch(&f, "a", 0..4 << 20))
        .await
        .expect("the permits were not returned");
    assert!(again.unwrap().0 == data[..4 << 20]);
}

#[tokio::test]
async fn a_failed_write_fails_the_upload() {
    let f = fixture().await;
    let handle = f.sftp.create(&f.path("a"), 0o644).await.unwrap();
    f.server.sftp().fail("write", 3);
    let result = send(&f, handle, 0, &pattern(300 * 1024)).await;
    assert!(matches!(result, Err(CopyError::Remote(SftpError::Failure(_)))), "{result:?}");
}

#[tokio::test]
async fn a_reply_that_never_comes_kills_the_session() {
    let f = fixture().await;
    let len = 4 * BLOCK as u64;
    std::fs::write(f.local("a"), pattern(len as usize)).unwrap();
    let sftp = Sftp::open(open(&f.transport).await.unwrap(), Duration::from_secs(1)).await.unwrap();
    let handle = sftp.open_read(&f.path("a")).await.unwrap();
    let _gate = f.server.sftp().hold_after(0);
    let (mut to, moved) = (Vec::new(), AtomicU64::new(0));
    let result = sftp.download(&handle, 0..len, &mut to, &moved).await;
    assert!(matches!(result, Err(CopyError::Remote(SftpError::Timeout))), "{result:?}");
    assert!(sftp.is_closed());
}

#[tokio::test]
async fn a_dead_session_fails_a_copy_waiting_for_the_budget() {
    let f = fixture().await;
    let len = 8 << 20;
    std::fs::write(f.local("a"), pattern(len)).unwrap();
    let handle = f.sftp.open_read(&f.path("a")).await.unwrap();
    let (called, moved) = (Arc::new(AtomicBool::new(false)), AtomicU64::new(0));
    let mut stuck = Stuck(called.clone());
    let copy = f.sftp.download(&handle, 0..len as u64, &mut stuck, &moved);
    tokio::select! {
        result = copy => panic!("the stuck download ended: {result:?}"),
        () = async {
            until("the writer was not called", || called.load(Ordering::SeqCst)).await;
            f.server.sftp().hang_up("stat", 1, false);
            let (mut to, second, root) = (Vec::new(), AtomicU64::new(0), f.root());
            let waiting = f.sftp.download(&handle, 0..len as u64, &mut to, &second);
            let both = async { tokio::join!(waiting, f.sftp.stat(&root)) };
            let (waiting, stat) = tokio::time::timeout(COPY, both).await.expect("the waiting download was not failed");
            assert_eq!(stat, Err(SftpError::Closed));
            assert!(matches!(waiting, Err(CopyError::Remote(SftpError::Closed))), "{waiting:?}");
        } => {}
    }
}

#[tokio::test]
async fn read_all_reads_to_the_end_across_short_replies() {
    let f = fixture().await;
    std::fs::write(f.local("a"), pattern(100)).unwrap();
    f.server.sftp().short_reads(7);
    assert_eq!(f.sftp.read_all(&f.path("a"), 1000).await.unwrap(), pattern(100));
    assert!(closed_after(&f.server.sftp().ops(), &format!("open {}", f.path("a"))));
}

#[tokio::test]
async fn read_all_stops_at_its_limit() {
    let f = fixture().await;
    std::fs::write(f.local("a"), pattern(100)).unwrap();
    std::fs::write(f.local("empty"), b"").unwrap();
    assert_eq!(f.sftp.read_all(&f.path("a"), 99).await, Err(SftpError::TooMany));
    assert!(closed_after(&f.server.sftp().ops(), &format!("open {}", f.path("a"))));
    assert_eq!(f.sftp.read_all(&f.path("a"), 100).await.unwrap(), pattern(100));
    assert_eq!(f.sftp.read_all(&f.path("empty"), 100).await.unwrap(), b"");
}

#[tokio::test]
async fn a_handle_reads_to_the_end_again_and_again() {
    let f = fixture().await;
    std::fs::write(f.local("a"), pattern(BLOCK * 2 + 5)).unwrap();
    let handle = f.sftp.open_read(&f.path("a")).await.unwrap();
    assert_eq!(handle.read_to_eof(BLOCK * 3).await.unwrap(), pattern(BLOCK * 2 + 5));
    std::fs::write(f.local("a"), pattern(7)).unwrap();
    assert_eq!(handle.read_to_eof(BLOCK * 3).await.unwrap(), pattern(7));
    let path = f.path("a");
    let offsets: Vec<u64> = f
        .server
        .sftp()
        .reads()
        .into_iter()
        .filter(|(read, _, _)| *read == path)
        .map(|(_, offset, _)| offset)
        .collect();
    assert_eq!(offsets, [0, BLOCK as u64, 2 * BLOCK as u64, 2 * BLOCK as u64 + 5, 0, 7]);
    f.sftp.close(handle).await.unwrap();
}

#[tokio::test]
async fn an_abandoned_handle_sends_no_close() {
    let f = fixture().await;
    std::fs::write(f.local("a"), b"rokan").unwrap();
    f.sftp.open_read(&f.path("a")).await.unwrap().abandon();
    drop(f.sftp.open_read(&f.path("a")).await.unwrap());
    let closes = || f.server.sftp().ops().iter().filter(|op| *op == "close").count();
    until("the dropped handle was not closed", || closes() > 0).await;
    f.sftp.stat(&f.root()).await.unwrap();
    assert_eq!(closes(), 1);
}

#[tokio::test]
async fn statvfs_answers_what_the_server_said() {
    let f = start(|root| SftpConfig {
        statvfs: Some("2".to_owned()),
        ..SftpConfig::new(root.to_owned())
    })
    .await;
    assert!(f.sftp.supports(Extension::Statvfs));
    f.server.sftp().space(&f.root(), 4096, 1000, 400, 300, 77);
    let expected = Statvfs {
        fragment: 4096,
        blocks: 1000,
        free: 400,
        available: 300,
        id: 77,
    };
    assert_eq!(f.sftp.statvfs(&format!("{}/x/..", f.root())).await, Ok(expected));
    assert!(matches!(f.sftp.statvfs(&f.path("other")).await, Err(SftpError::Failure(_))));
    assert!(f.server.sftp().ops().contains(&format!("statvfs {}", f.path("other"))));

    f.server.sftp().space(&f.path("sub/../target"), 512, 10, 4, 3, 9);
    let registered = Statvfs {
        fragment: 512,
        blocks: 10,
        free: 4,
        available: 3,
        id: 9,
    };
    assert_eq!(f.sftp.statvfs(&f.path("target")).await, Ok(registered));
}

#[tokio::test]
async fn statvfs_needs_version_2() {
    for version in [None, Some("1".to_owned())] {
        let f = start(|root| SftpConfig {
            statvfs: version.clone(),
            ..SftpConfig::new(root.to_owned())
        })
        .await;
        f.server.sftp().space(&f.root(), 4096, 1000, 400, 300, 77);
        assert!(!f.sftp.supports(Extension::Statvfs));
        assert_eq!(f.sftp.statvfs(&f.root()).await, Err(SftpError::Unsupported));
        let ops = f.server.sftp().ops();
        assert!(!ops.iter().any(|op| op.starts_with("statvfs")), "{ops:?}");
    }
}
