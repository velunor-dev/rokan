use std::collections::BTreeSet;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::task::Poll;

use rokan_ssh::Endpoint;
use rokan_ssh::sftp::SftpError;
use rokan_ssh_testkit::{ServerConfig, SftpConfig, TestServer, fifo, regroup};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio::time::timeout;
use uuid::Uuid;

use super::*;
use crate::connections::ConnectionError;
use crate::ssh::forward::tests::{pattern, until};
use crate::ssh::sftp::tests::{served, served_with};
use crate::ssh::{ManagerError, Mode, ReconnectPolicy};
use crate::testing::{Fixture, WAIT, draft_of, fast, server_key};

const KIB: usize = 1024;
const MIB: usize = 1024 * 1024;

struct Events(UnboundedReceiver<TransferEvent>);

impl Events {
    async fn next(&mut self) -> TransferEvent {
        timeout(WAIT, self.0.recv()).await.expect("no transfer event").expect("events closed")
    }

    async fn finished(&mut self) -> Result<(), FileError> {
        loop {
            if let TransferEvent::Finished(result) = self.next().await {
                return result;
            }
        }
    }

    fn rest(&mut self) -> Vec<TransferEvent> {
        std::iter::from_fn(|| self.0.try_recv().ok()).collect()
    }

    async fn until(&mut self, done: impl Fn(&TransferEvent) -> bool) -> Vec<TransferEvent> {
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

    async fn outcome(&mut self) -> (Vec<TransferEvent>, Result<(), FileError>) {
        let mut seen = self.until(|event| matches!(event, TransferEvent::Finished(_))).await;
        let Some(TransferEvent::Finished(result)) = seen.pop() else { unreachable!() };
        (seen, result)
    }

    async fn quiet(&mut self, period: Duration) {
        if let Ok(Some(event)) = timeout(period, self.0.recv()).await {
            panic!("unexpected {event:?}");
        }
    }

    async fn closed(&mut self) {
        assert!(timeout(WAIT, self.0.recv()).await.expect("the task kept running").is_none());
    }
}

fn story(seen: &[TransferEvent]) -> Vec<&'static str> {
    let mut story: Vec<_> = seen
        .iter()
        .map(|event| match event {
            TransferEvent::Started { offset: 0, .. } => "started",
            TransferEvent::Started { offset, total, .. } if offset == total => "complete",
            TransferEvent::Started { .. } => "resumed",
            TransferEvent::Verifying => "verifying",
            TransferEvent::Session(SessionEvent::Disconnected(_)) => "disconnected",
            TransferEvent::Session(SessionEvent::Reconnecting { .. }) => "reconnecting",
            TransferEvent::Session(SessionEvent::Reconnected) => "reconnected",
            TransferEvent::Session(_) => "other",
            TransferEvent::Finished(_) => "finished",
        })
        .collect();
    story.dedup();
    story
}

fn disconnected(event: &TransferEvent) -> bool {
    matches!(event, TransferEvent::Session(SessionEvent::Disconnected(_)))
}

fn reconnecting(event: &TransferEvent) -> bool {
    matches!(event, TransferEvent::Session(SessionEvent::Reconnecting { .. }))
}

fn request(env: &Fixture, local: &Path, remote: &str, overwrite: bool) -> TransferRequest {
    TransferRequest {
        id: Uuid::from_u128(5),
        connection: env.id,
        direction: Direction::Upload,
        local: local.to_owned(),
        remote: remote.to_owned(),
        overwrite,
        route: None,
        expect: None,
    }
}

fn expecting(request: TransferRequest, expect: (u64, u64)) -> TransferRequest {
    TransferRequest {
        expect: Some(expect),
        ..request
    }
}

pub(crate) fn version(path: &Path) -> (u64, u64) {
    let meta = std::fs::metadata(path).unwrap();
    let modified = meta.modified().unwrap().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    (meta.len(), modified)
}

fn fetch(env: &Fixture, local: &Path, remote: &str, overwrite: bool) -> TransferRequest {
    TransferRequest {
        direction: Direction::Download,
        ..request(env, local, remote, overwrite)
    }
}

fn start(env: &Fixture, request: TransferRequest) -> (RunningTransfer, Events) {
    start_with(env, request, |_| {})
}

fn start_with(env: &Fixture, request: TransferRequest, hook: impl Fn(&TransferEvent) + Send + Sync + 'static) -> (RunningTransfer, Events) {
    let (tx, events) = unbounded_channel();
    let sink = Box::new(move |event| {
        hook(&event);
        let _ = tx.send(event);
    });
    (env.manager.start_transfer(request, Mode::Interactive, sink), Events(events))
}

async fn transfer(env: &Fixture, request: TransferRequest) -> Result<(), FileError> {
    let (_running, mut events) = start(env, request);
    events.finished().await
}

async fn files() -> (Fixture, tempfile::TempDir, String, tempfile::TempDir) {
    let (env, root, base) = served(SftpConfig::new).await;
    (env, root, base, tempfile::tempdir().unwrap())
}

fn source(dir: &Path, size: usize) -> (Vec<u8>, PathBuf) {
    let data = pattern(size);
    let from = write(dir, "source", &data);
    (data, from)
}

fn write(dir: &Path, name: &str, data: &[u8]) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, data).unwrap();
    path
}

fn mode(path: &Path) -> u32 {
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

fn set_mode(path: &Path, mode: u32) {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

fn names(dir: &Path) -> BTreeSet<String> {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect()
}

fn absent(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_err()
}

fn in_order(ops: &[String], expected: &[String]) -> bool {
    let mut ops = ops.iter();
    expected.iter().all(|want| ops.any(|op| op == want))
}

async fn stop_held<T>(stopping: impl Future<Output = T>, gate: &watch::Sender<bool>) -> T {
    let mut stopping = Box::pin(stopping);
    let first = std::future::poll_fn(|cx| Poll::Ready(stopping.as_mut().poll(cx))).await;
    gate.send_replace(true);
    match first {
        Poll::Ready(done) => done,
        Poll::Pending => timeout(WAIT, stopping).await.expect("stop never returned"),
    }
}

async fn leftover(env: &Fixture, request: TransferRequest, op: &str) -> Leftover {
    let closes = || env.server.sftp().ops().iter().filter(|op| *op == "close").count();
    let before = closes();
    env.server.sftp().fail(op, 3);
    let (running, mut events) = start(env, request);
    let failed = events.finished().await;
    assert!(matches!(failed, Err(FileError::Remote(SftpError::Failure(_)))), "{failed:?}");
    until(|| closes() > before, "failed handle still open").await;
    running.pause().await.expect("the failed run left no part")
}

fn route_changed(result: &Result<(), FileError>) -> bool {
    matches!(result, Err(FileError::Connection(ManagerError::Profile(ConnectionError::RouteChanged))))
}

async fn hold_transfer(env: &Fixture, req: TransferRequest, bytes: u64) -> (RunningTransfer, Events, watch::Sender<bool>) {
    let gate = env.server.sftp().hold_after(bytes);
    let (running, events) = start(env, req);
    held(env, bytes).await;
    (running, events, gate)
}

async fn held(env: &Fixture, bytes: u64) {
    until(|| env.server.sftp().moved() >= bytes, "the transfer never reached the hold").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn transfers_publish_through_the_part_and_report_full_progress() {
    for upload in [true, false] {
        let (env, root, base, local) = files().await;
        let data = pattern(300 * KIB);
        let path = local.path().join("f");
        let dest = format!("{base}/f");
        let req = if upload {
            let from = write(local.path(), "source", &data);
            request(&env, &from, &dest, true)
        } else {
            write(root.path(), "f", &data);
            fetch(&env, &path, &dest, false)
        };
        let (running, mut events) = start(&env, req);
        let total = data.len() as u64;
        let started = events.next().await;
        assert!(
            matches!(started, TransferEvent::Started { total: t, offset: 0, discarded: None } if t == total),
            "upload={upload}: {started:?}"
        );
        assert!(matches!(events.next().await, TransferEvent::Finished(Ok(()))));
        if upload {
            assert!(std::fs::read(root.path().join("f")).unwrap() == data);
            assert!(absent(&root.path().join("f.rokan-part")));
            let part = format!("{dest}.rokan-part");
            let expected = [
                format!("open {part}"),
                "fsync".to_owned(),
                "close".to_owned(),
                format!("posix-rename {part} {dest}"),
            ];
            let ops = env.server.sftp().ops();
            assert!(in_order(&ops, &expected), "{ops:?}");
        } else {
            assert!(std::fs::read(&path).unwrap() == data);
            assert_eq!(names(local.path()), BTreeSet::from(["f".to_owned()]));
            let ops = env.server.sftp().ops();
            assert!(in_order(&ops, &[format!("open {dest}"), "close".to_owned()]), "{ops:?}");
        }
        assert_eq!(running.progress(), TransferProgress { moved: total, total });
        running.stop().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn upload_checks_overwrite_and_expected_version_before_replacing_or_creating() {
    let (env, root, base, local) = files().await;
    let (data, from) = source(local.path(), 100 * KIB);
    let target = write(root.path(), "f", b"old");
    let dest = format!("{base}/f");
    let refused = transfer(&env, request(&env, &from, &dest, false)).await;
    assert!(matches!(refused, Err(FileError::Exists)), "{refused:?}");
    assert_eq!(std::fs::read(&target).unwrap(), b"old");
    assert!(absent(&root.path().join("f.rokan-part")));
    let ops = env.server.sftp().ops();
    assert!(!ops.iter().any(|op| op.starts_with("open ")), "{ops:?}");
    transfer(&env, request(&env, &from, &dest, true)).await.unwrap();
    assert!(std::fs::read(&target).unwrap() == data);
    let target = write(root.path(), "f", b"old");
    let (size, modified) = version(&target);

    for expect in [(size + 1, modified), (size, modified + 1)] {
        let upload = expecting(request(&env, &from, &format!("{base}/f"), true), expect);
        let refused = transfer(&env, upload).await;
        assert!(matches!(refused, Err(FileError::Exists)), "{expect:?}: {refused:?}");
        assert_eq!(std::fs::read(&target).unwrap(), b"old");
        assert!(absent(&root.path().join("f.rokan-part")));
    }
    let upload = expecting(request(&env, &from, &format!("{base}/f"), true), version(&target));
    transfer(&env, upload).await.unwrap();
    assert!(std::fs::read(&target).unwrap() == data, "matching version");
    assert!(absent(&root.path().join("f.rokan-part")));
    std::fs::remove_file(target).unwrap();
    let upload = expecting(request(&env, &from, &format!("{base}/f"), true), (3, 1));
    transfer(&env, upload).await.unwrap();
    assert!(std::fs::read(root.path().join("f")).unwrap() == data, "missing target");
}

#[tokio::test(flavor = "multi_thread")]
async fn upload_creates_without_replacing_and_writes_through_symlinks() {
    let (env, root, base, local) = files().await;
    let (data, from) = source(local.path(), 100 * KIB);
    let dest = format!("{base}/f");
    transfer(&env, request(&env, &from, &dest, false)).await.unwrap();
    assert!(std::fs::read(root.path().join("f")).unwrap() == data);
    let ops = env.server.sftp().ops();
    assert!(ops.contains(&format!("rename {dest}.rokan-part {dest}")), "{ops:?}");
    assert!(!ops.iter().any(|op| op.starts_with("posix-rename")), "{ops:?}");

    let real = write(root.path(), "real.txt", b"old");
    std::os::unix::fs::symlink("real.txt", root.path().join("link")).unwrap();
    transfer(&env, request(&env, &from, &format!("{base}/link"), true)).await.unwrap();
    assert!(std::fs::read(&real).unwrap() == data);
    assert!(std::fs::symlink_metadata(root.path().join("link")).unwrap().file_type().is_symlink());
    let ops = env.server.sftp().ops();
    assert!(ops.contains(&format!("open {base}/real.txt.rokan-part")), "{ops:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn publishing_never_clobbers_a_new_target_and_read_only_downloads_resume() {
    for (case, upload, readonly) in [("upload", true, false), ("download", false, false), ("read-only download", false, true)] {
        let (env, root, base, local) = files().await;
        let data = pattern(MIB);
        let total = data.len() as u64;
        let dest = format!("{base}/f");
        let to = local.path().join("f");
        let req = if upload {
            let from = write(local.path(), "source", &data);
            request(&env, &from, &dest, false)
        } else {
            let source = write(root.path(), "f", &data);
            if readonly {
                set_mode(&source, 0o444);
            }
            fetch(&env, &to, &dest, false)
        };
        let dir = if upload { root.path() } else { local.path() };
        let gate = env.server.sftp().hold_after(64 * KIB as u64);
        let (_running, mut events) = start(&env, req);
        held(&env, 64 * KIB as u64).await;

        let target = write(dir, "f", b"intruder");
        gate.send_replace(true);
        let refused = events.finished().await;
        assert!(matches!(refused, Err(FileError::Exists)), "{case}: {refused:?}");
        assert_eq!(std::fs::read(&target).unwrap(), b"intruder");
        assert!(std::fs::read(dir.join("f.rokan-part")).unwrap() == data);
        if readonly {
            let part = local.path().join("f.rokan-part");

            assert_eq!(mode(&part) & 0o200, 0);
            let (_running, mut events) = start(&env, fetch(&env, &to, &format!("{base}/f"), true));
            assert_eq!(started_at(&mut events).await, (total, None));
            let finished = events.next().await;
            assert!(matches!(finished, TransferEvent::Finished(Ok(()))), "{finished:?}");
            assert!(std::fs::read(&to).unwrap() == data);
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn upload_preserves_a_changed_target_and_keeps_the_completed_part() {
    for directory in [false, true] {
        let (env, root, base, local) = files().await;
        let (data, from) = source(local.path(), MIB);
        let target = write(root.path(), "f", b"old");
        let upload = expecting(request(&env, &from, &format!("{base}/f"), true), version(&target));
        let (_running, mut events, gate) = hold_transfer(&env, upload, 64 * KIB as u64).await;
        if directory {
            std::fs::remove_file(&target).unwrap();
            std::fs::create_dir(&target).unwrap();
        } else {
            std::fs::write(&target, b"someone else").unwrap();
        }
        gate.send_replace(true);
        let refused = events.finished().await;
        if directory {
            assert!(matches!(refused, Err(FileError::NotAFile)), "{refused:?}");
            assert!(target.is_dir());
        } else {
            assert!(matches!(refused, Err(FileError::Exists)), "{refused:?}");
            assert_eq!(std::fs::read(&target).unwrap(), b"someone else");
        }
        assert!(std::fs::read(root.path().join("f.rokan-part")).unwrap() == data, "directory={directory}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn uploads_and_downloads_preserve_target_modes_and_restrict_new_files() {
    let (env, root, base, local) = files().await;
    let (data, from) = source(local.path(), 64 * KIB);
    set_mode(&from, 0o600);

    for (name, want) in [("kept", 0o640), ("readonly", 0o444)] {
        let target = write(root.path(), name, b"old");
        let group = regroup(&target);
        set_mode(&target, want);
        transfer(&env, request(&env, &from, &format!("{base}/{name}"), true)).await.unwrap();
        assert_eq!((mode(&target), std::fs::metadata(&target).unwrap().gid()), (want, group), "{name}");
        if name == "readonly" {
            assert!(std::fs::read(&target).unwrap() == data);
        }
    }
    let owner_read = write(local.path(), "owner-read", &data);
    set_mode(&owner_read, 0o400);
    transfer(&env, request(&env, &owner_read, &format!("{base}/new"), false)).await.unwrap();
    assert_eq!(mode(&root.path().join("new")) & 0o600, 0o400);

    let refused_mode = write(root.path(), "refused", b"old");
    set_mode(&refused_mode, 0o444);
    env.server.sftp().fail("fsetstat", 1);
    let failed = transfer(&env, request(&env, &from, &format!("{base}/refused"), true)).await;
    assert!(matches!(failed, Err(FileError::Remote(SftpError::Failure(_)))), "{failed:?}");
    assert_eq!(std::fs::read(&refused_mode).unwrap(), b"old");
    let source = write(root.path(), "f", &data);
    set_mode(&source, 0o600);
    let kept = write(local.path(), "kept", b"old");
    set_mode(&kept, 0o640);
    transfer(&env, fetch(&env, &kept, &format!("{base}/f"), true)).await.unwrap();
    assert_eq!(mode(&kept), 0o640);
    let new = local.path().join("new");
    transfer(&env, fetch(&env, &new, &format!("{base}/f"), false)).await.unwrap();
    assert_eq!(mode(&new) & 0o077, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn transfers_to_one_target_do_not_run_together() {
    let (env, root, base, local) = files().await;
    let big = pattern(16 * MIB);
    let large = write(local.path(), "large", &big);
    let small = write(local.path(), "small", &pattern(KIB));
    std::fs::create_dir(root.path().join("d")).unwrap();
    write(&root.path().join("d"), "f", b"old");
    std::os::unix::fs::symlink("d/f", root.path().join("link")).unwrap();
    std::os::unix::fs::symlink("d", root.path().join("via")).unwrap();
    let dest = format!("{base}/d/f");
    let (_first, mut first, gate) = hold_transfer(&env, request(&env, &large, &dest, true), 64 * KIB as u64).await;
    let others: Vec<_> = [dest.clone(), format!("{base}/link"), format!("{base}/d/./f"), format!("{base}/via/f")]
        .iter()
        .map(|alias| start(&env, request(&env, &small, alias, true)))
        .collect();
    gate.send_replace(true);
    for (_running, mut events) in others {
        let refused = events.finished().await;
        assert!(matches!(refused, Err(FileError::Busy)), "{refused:?}");
    }
    let early = first.rest();
    assert!(!early.iter().any(|event| matches!(event, TransferEvent::Finished(_))), "{early:?}");
    first.finished().await.unwrap();
    assert!(std::fs::read(root.path().join("d/f")).unwrap() == big);
    transfer(&env, request(&env, &small, &dest, true)).await.unwrap();
    assert!(std::fs::read(root.path().join("d/f")).unwrap() == pattern(KIB));
}

#[tokio::test(flavor = "multi_thread")]
async fn upload_rejects_invalid_paths_directories_and_fifo_sources() {
    let (env, root, base, local) = files().await;
    let from = write(local.path(), "source", &pattern(KIB));
    for remote in ["x/y".to_owned(), format!("{base}/f/"), format!("{base}/f/."), format!("{base}/f/..")] {
        let refused = transfer(&env, request(&env, &from, &remote, true)).await;
        assert!(matches!(refused, Err(FileError::Invalid(_))), "{remote}: {refused:?}");
    }
    let refused = transfer(&env, request(&env, Path::new("source"), &format!("{base}/f"), true)).await;
    assert!(matches!(refused, Err(FileError::Invalid(_))), "{refused:?}");
    let refused = transfer(&env, request(&env, local.path(), &format!("{base}/f"), true)).await;
    assert!(matches!(refused, Err(FileError::NotAFile)), "{refused:?}");
    std::fs::create_dir(root.path().join("d")).unwrap();
    let refused = transfer(&env, request(&env, &from, &format!("{base}/d"), true)).await;
    assert!(matches!(refused, Err(FileError::NotAFile)), "{refused:?}");

    let pipe = local.path().join("fifo");
    fifo(&pipe);
    let refused = transfer(&env, request(&env, &pipe, &format!("{base}/f"), false)).await;
    assert!(matches!(refused, Err(FileError::NotAFile)), "{refused:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn without_posix_rename_an_existing_target_is_not_replaced() {
    let no_posix_rename = |root| SftpConfig {
        posix_rename: false,
        ..SftpConfig::new(root)
    };
    let (env, root, base) = served(no_posix_rename).await;
    let local = tempfile::tempdir().unwrap();
    let (data, from) = source(local.path(), 100 * KIB);
    let target = write(root.path(), "f", b"old");
    let mut before = names(root.path());
    let refused = transfer(&env, request(&env, &from, &format!("{base}/f"), true)).await;
    assert!(matches!(refused, Err(FileError::CannotReplace)), "{refused:?}");
    assert_eq!(std::fs::read(&target).unwrap(), b"old");
    assert!(std::fs::read(root.path().join("f.rokan-part")).unwrap() == data);
    before.insert("f.rokan-part".to_owned());
    assert_eq!(names(root.path()), before);
    transfer(&env, request(&env, &from, &format!("{base}/g"), true)).await.unwrap();
    assert!(std::fs::read(root.path().join("g")).unwrap() == data);
}

#[tokio::test(flavor = "multi_thread")]
async fn failed_finish_preserves_the_target_and_missing_fsync_is_skipped() {
    let (env, root, base, local) = files().await;
    let (data, from) = source(local.path(), 100 * KIB);
    for op in ["close", "fsync", "posix-rename"] {
        let target = write(root.path(), "f", b"old");
        env.server.sftp().fail(op, 1);
        let failed = transfer(&env, request(&env, &from, &format!("{base}/f"), true)).await;
        assert!(matches!(failed, Err(FileError::Remote(SftpError::Failure(_)))), "{op}: {failed:?}");
        assert_eq!(std::fs::read(&target).unwrap(), b"old");
        if op == "posix-rename" {
            assert!(std::fs::read(root.path().join("f.rokan-part")).unwrap() == data);
        }
    }
    let no_fsync = |root| SftpConfig {
        fsync: false,
        ..SftpConfig::new(root)
    };
    let (env, root, base) = served(no_fsync).await;
    transfer(&env, request(&env, &from, &format!("{base}/f"), true)).await.unwrap();
    assert!(std::fs::read(root.path().join("f")).unwrap() == data);
    let ops = env.server.sftp().ops();
    assert!(!ops.iter().any(|op| op == "fsync"), "{ops:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_source_that_changes_during_the_transfer_fails_it() {
    let (env, root, base, local) = files().await;
    let target = write(root.path(), "f", b"old");
    let part = root.path().join("f.rokan-part");
    let dest = format!("{base}/f");

    let shrinking = write(local.path(), "shrinking", &pattern(8 * MIB));
    let (_running, mut events, gate) = hold_transfer(&env, request(&env, &shrinking, &dest, true), 64 * KIB as u64).await;
    std::fs::OpenOptions::new()
        .write(true)
        .open(&shrinking)
        .unwrap()
        .set_len(3 * MIB as u64)
        .unwrap();
    gate.send_replace(true);
    let failed = events.finished().await;
    assert!(matches!(failed, Err(FileError::SourceChanged)), "{failed:?}");
    assert!(absent(&part));
    assert_eq!(std::fs::read(&target).unwrap(), b"old");

    let growing = write(local.path(), "growing", &pattern(MIB));
    let hold = env.server.sftp().moved() + 64 * KIB as u64;
    let (_running, mut events, gate) = hold_transfer(&env, request(&env, &growing, &dest, true), hold).await;
    std::io::Write::write_all(&mut std::fs::OpenOptions::new().append(true).open(&growing).unwrap(), b"+").unwrap();
    gate.send_replace(true);
    let failed = events.finished().await;
    assert!(matches!(failed, Err(FileError::SourceChanged)), "{failed:?}");
    assert!(absent(&part));
    assert_eq!(std::fs::read(&target).unwrap(), b"old");
}

#[tokio::test(flavor = "multi_thread")]
async fn stop_removes_the_part_and_closes_the_handle_in_both_directions() {
    for upload in [true, false] {
        let (env, root, base, local) = files().await;
        let dest = format!("{base}/f");
        let path = if upload {
            write(local.path(), "source", &pattern(MIB))
        } else {
            write(root.path(), "f", &pattern(MIB));
            local.path().join("f")
        };
        let req = || {
            if upload {
                request(&env, &path, &dest, false)
            } else {
                fetch(&env, &path, &dest, false)
            }
        };
        let (running, mut events, gate) = hold_transfer(&env, req(), 64 * KIB as u64).await;
        stop_held(running.stop(), &gate).await;
        until(|| env.server.sftp().ops().iter().any(|op| op == "close"), "the handle was not closed").await;
        if upload {
            let ops = env.server.sftp().ops();
            assert!(ops.contains(&format!("remove {dest}.rokan-part")), "{ops:?}");
            assert!(absent(&root.path().join("f.rokan-part")));
        } else {
            assert!(names(local.path()).is_empty());
        }
        let seen = events.rest();
        assert!(
            !seen.iter().any(|event| matches!(event, TransferEvent::Finished(_))),
            "upload={upload}: {seen:?}"
        );
        transfer(&env, req()).await.unwrap();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn stop_cannot_take_back_a_publish() {
    let (env, root, base, local) = files().await;
    let (data, from) = source(local.path(), MIB);
    let target = write(root.path(), "f", b"old");
    let (running, mut events) = start(&env, request(&env, &from, &format!("{base}/f"), true));
    until(|| env.server.sftp().ops().iter().any(|op| op == "close"), "the finish never closed the part").await;
    running.stop().await;
    let finished: Vec<_> = events
        .rest()
        .into_iter()
        .filter_map(|event| match event {
            TransferEvent::Finished(result) => Some(result),
            TransferEvent::Started { .. } | TransferEvent::Verifying | TransferEvent::Session(_) => None,
        })
        .collect();
    match finished.as_slice() {
        [] => {
            assert_eq!(std::fs::read(&target).unwrap(), b"old");
            assert!(absent(&root.path().join("f.rokan-part")));
        }
        [Ok(())] => assert!(std::fs::read(&target).unwrap() == data),
        other => panic!("{other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stale_part_that_is_not_a_file_is_replaced_or_fails() {
    let (env, root, base, local) = files().await;
    let (data, from) = source(local.path(), 100 * KIB);
    let elsewhere = write(root.path(), "elsewhere", b"keep");
    std::os::unix::fs::symlink("elsewhere", root.path().join("f.rokan-part")).unwrap();
    transfer(&env, request(&env, &from, &format!("{base}/f"), false)).await.unwrap();
    assert!(std::fs::read(root.path().join("f")).unwrap() == data);
    assert_eq!(std::fs::read(&elsewhere).unwrap(), b"keep");

    let target = write(root.path(), "g", b"old");
    std::fs::create_dir(root.path().join("g.rokan-part")).unwrap();
    write(&root.path().join("g.rokan-part"), "inside", b"x");
    let failed = transfer(&env, request(&env, &from, &format!("{base}/g"), true)).await;
    assert!(matches!(failed, Err(FileError::Remote(_))), "{failed:?}");
    assert_eq!(std::fs::read(&target).unwrap(), b"old");
}

#[tokio::test(flavor = "multi_thread")]
async fn empty_files_transfer() {
    let (env, root, base, local) = files().await;
    let from = write(local.path(), "source", b"");
    transfer(&env, request(&env, &from, &format!("{base}/f"), false)).await.unwrap();
    assert_eq!(std::fs::read(root.path().join("f")).unwrap(), b"");
    write(root.path(), "g", b"");
    let to = local.path().join("g");
    transfer(&env, fetch(&env, &to, &format!("{base}/g"), false)).await.unwrap();
    assert_eq!(std::fs::read(&to).unwrap(), b"");
}

#[tokio::test(flavor = "multi_thread")]
async fn start_while_locked_fails() {
    let (env, _root, base, local) = files().await;
    let from = write(local.path(), "source", b"x");
    env.manager.set_locked(true);
    let refused = transfer(&env, request(&env, &from, &format!("{base}/f"), false)).await;
    assert!(matches!(refused, Err(FileError::Connection(ManagerError::Locked))), "{refused:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_download_needs_overwrite_for_an_existing_file() {
    let (env, root, base, local) = files().await;
    let data = pattern(100 * KIB);
    write(root.path(), "f", &data);
    let to = write(local.path(), "f", b"old");
    let refused = transfer(&env, fetch(&env, &to, &format!("{base}/f"), false)).await;
    assert!(matches!(refused, Err(FileError::Exists)), "{refused:?}");
    assert_eq!(std::fs::read(&to).unwrap(), b"old");
    assert!(absent(&local.path().join("f.rokan-part")));
    transfer(&env, fetch(&env, &to, &format!("{base}/f"), true)).await.unwrap();
    assert!(std::fs::read(&to).unwrap() == data);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_local_symlink_target_is_written_through() {
    let (env, root, base, local) = files().await;
    let data = pattern(100 * KIB);
    write(root.path(), "f", &data);
    let real = write(local.path(), "real.txt", b"old");
    let link = local.path().join("link");
    std::os::unix::fs::symlink("real.txt", &link).unwrap();
    transfer(&env, fetch(&env, &link, &format!("{base}/f"), true)).await.unwrap();
    assert!(std::fs::read(&real).unwrap() == data);
    assert!(std::fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
    assert_eq!(names(local.path()), BTreeSet::from(["link".to_owned(), "real.txt".to_owned()]));
}

#[tokio::test(flavor = "multi_thread")]
async fn two_downloads_to_one_file_do_not_run_together() {
    let (env, root, base, local) = files().await;
    let big = pattern(16 * MIB);
    write(root.path(), "large", &big);
    write(root.path(), "small", &pattern(KIB));
    let to = local.path().join("f");
    let started = Arc::new(AtomicBool::new(false));
    let (release, held) = std::sync::mpsc::channel::<()>();
    let held = Mutex::new(held);
    let hold = {
        let started = started.clone();
        move |event: &TransferEvent| {
            if matches!(event, TransferEvent::Started { .. }) {
                started.store(true, Ordering::SeqCst);
                tokio::task::block_in_place(|| held.lock().unwrap().recv().ok());
            }
        }
    };
    let (_first, mut first) = start_with(&env, fetch(&env, &to, &format!("{base}/large"), false), hold);
    until(|| started.load(Ordering::SeqCst), "the first download never started").await;

    std::fs::create_dir(local.path().join("d")).unwrap();
    let alias = local.path().join("d/../f");
    let mut targets = vec![to.clone(), alias];
    if cfg!(target_os = "macos") {
        targets.push(local.path().join("F"));
    }
    for path in targets {
        let (_running, mut events) = start(&env, fetch(&env, &path, &format!("{base}/small"), true));
        let refused = events.finished().await;
        assert!(matches!(refused, Err(FileError::Busy)), "{path:?}: {refused:?}");
    }
    drop(release);
    first.finished().await.unwrap();
    assert!(std::fs::read(&to).unwrap() == big);
    transfer(&env, fetch(&env, &to, &format!("{base}/small"), true)).await.unwrap();
    assert!(std::fs::read(&to).unwrap() == pattern(KIB));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_remote_file_cut_short_during_the_download_fails_it() {
    let (env, root, base, local) = files().await;
    let source = write(root.path(), "f", &pattern(8 * MIB));
    let to = write(local.path(), "f", b"old");
    let (_running, mut events, gate) = hold_transfer(&env, fetch(&env, &to, &format!("{base}/f"), true), 64 * KIB as u64).await;
    std::fs::OpenOptions::new().write(true).open(&source).unwrap().set_len(3 * MIB as u64).unwrap();
    gate.send_replace(true);
    let failed = events.finished().await;
    assert!(matches!(failed, Err(FileError::SourceChanged)), "{failed:?}");
    assert!(absent(&local.path().join("f.rokan-part")));
    assert_eq!(std::fs::read(&to).unwrap(), b"old");

    let growing = write(root.path(), "g", &pattern(MIB));
    let hold = env.server.sftp().moved() + 64 * KIB as u64;
    let (_running, mut events, gate) = hold_transfer(&env, fetch(&env, &to, &format!("{base}/g"), true), hold).await;
    std::io::Write::write_all(&mut std::fs::OpenOptions::new().append(true).open(&growing).unwrap(), b"+").unwrap();
    gate.send_replace(true);
    let failed = events.finished().await;
    assert!(matches!(failed, Err(FileError::SourceChanged)), "{failed:?}");
    assert!(absent(&local.path().join("f.rokan-part")));
    assert_eq!(std::fs::read(&to).unwrap(), b"old");
}

#[tokio::test(flavor = "multi_thread")]
async fn downloads_refuse_directories_fifos_and_unaddressable_paths() {
    let (env, root, base, local) = files().await;
    let source = format!("{base}/a");
    for to in [PathBuf::from("f"), local.path().join("f/"), local.path().join("f/."), local.path().join("..")] {
        let refused = transfer(&env, fetch(&env, &to, &source, true)).await;
        assert!(matches!(refused, Err(FileError::Invalid(_))), "{to:?}: {refused:?}");
    }
    let to = local.path().join("f");
    let refused = transfer(&env, fetch(&env, &to, "a", true)).await;
    assert!(matches!(refused, Err(FileError::Invalid(_))), "{refused:?}");
    let refused = transfer(&env, fetch(&env, local.path(), &source, true)).await;
    assert!(matches!(refused, Err(FileError::NotAFile)), "{refused:?}");
    fifo(&root.path().join("fifo"));
    for source in [base.clone(), format!("{base}/fifo")] {
        let refused = transfer(&env, fetch(&env, &to, &source, true)).await;
        assert!(matches!(refused, Err(FileError::NotAFile)), "{refused:?}");
    }
    let ops = env.server.sftp().ops();
    assert!(!ops.contains(&format!("open {base}/fifo")), "{ops:?}");
    assert!(names(local.path()).is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_remote_file_replaced_by_a_fifo_while_disconnected_is_not_opened() {
    let (env, root, base) = served_with(ServerConfig::default(), true, fast(), SftpConfig::new).await;
    let local = tempfile::tempdir().unwrap();
    let source = write(root.path(), "f", &pattern(MIB));
    let to = local.path().join("f");
    let (_running, mut events, gate) = hold_transfer(&env, fetch(&env, &to, &format!("{base}/f"), true), 256 * KIB as u64).await;
    env.relay().cut();
    std::fs::remove_file(&source).unwrap();
    fifo(&source);
    gate.send_replace(true);
    events.until(disconnected).await;
    env.relay().restore();
    let (_, finished) = events.outcome().await;
    assert!(matches!(finished, Err(FileError::SourceChanged)), "{finished:?}");
    let ops = env.server.sftp().ops();
    assert_eq!(ops.iter().filter(|op| op.starts_with("open ")).count(), 1, "{ops:?}");
    assert!(absent(&to));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_target_named_like_a_part_file_is_refused() {
    let (env, root, base, local) = files().await;
    let (_, from) = source(local.path(), 64 * KIB);
    let refused = transfer(&env, request(&env, &from, &format!("{base}/f.rokan-part"), true)).await;
    assert!(matches!(refused, Err(FileError::Invalid("remote"))), "{refused:?}");
    assert_eq!(names(root.path()), BTreeSet::from(["a".to_owned()]));

    let leftover = write(root.path(), "f.rokan-part", b"old");
    std::os::unix::fs::symlink("f.rokan-part", root.path().join("l")).unwrap();
    let refused = transfer(&env, request(&env, &from, &format!("{base}/l"), true)).await;
    assert!(matches!(refused, Err(FileError::Invalid("remote"))), "{refused:?}");
    assert_eq!(names(root.path()), BTreeSet::from(["a".to_owned(), "f.rokan-part".to_owned(), "l".to_owned()]));
    assert_eq!(std::fs::read(&leftover).unwrap(), b"old");

    let into = tempfile::tempdir().unwrap();
    for name in ["f.rokan-part", "F.ROKAN-PART"] {
        let refused = transfer(&env, fetch(&env, &into.path().join(name), &format!("{base}/a"), true)).await;
        assert!(matches!(refused, Err(FileError::Invalid("local"))), "{name}: {refused:?}");
    }
    assert!(names(into.path()).is_empty());
}

async fn started_at(events: &mut Events) -> (u64, Option<Discarded>) {
    match events.next().await {
        TransferEvent::Started { offset, discarded, .. } => (offset, discarded),
        other => panic!("{other:?}"),
    }
}

fn execs(env: &Fixture) -> usize {
    env.server.requests().iter().flatten().filter(|name| *name == "exec").count()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_transfer_resumes_from_a_verified_part() {
    for upload in [true, false] {
        let (env, root, base, local) = files().await;
        let data = pattern(MIB);
        let total = data.len() as u64;
        let (to, request) = if upload {
            let from = write(local.path(), "source", &data);
            write(root.path(), "f.rokan-part", &data[..100 * KIB]);
            (root.path().join("f"), request(&env, &from, &format!("{base}/f"), false))
        } else {
            write(root.path(), "f", &data);
            write(local.path(), "f.rokan-part", &data[..100 * KIB]);
            let to = local.path().join("f");
            (to.clone(), fetch(&env, &to, &format!("{base}/f"), false))
        };
        let (running, mut events) = start(&env, request);
        let first = events.next().await;
        assert!(
            matches!(first, TransferEvent::Started { total: t, offset: 102400, discarded: None } if t == total),
            "upload {upload}: {first:?}"
        );
        assert!(matches!(events.next().await, TransferEvent::Verifying));
        let finished = events.next().await;
        assert!(matches!(finished, TransferEvent::Finished(Ok(()))), "upload {upload}: {finished:?}");
        assert_eq!(env.server.sftp().moved(), total - 102400);
        assert!(std::fs::read(&to).unwrap() == data);
        if !upload {
            assert_eq!(names(local.path()), BTreeSet::from(["f".to_owned()]));
        }
        assert_eq!(running.progress(), TransferProgress { moved: total, total });
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn complete_and_partial_resumes_preserve_content_and_permissions() {
    for (size, offset) in [(300 * KIB, 300 * KIB), (MIB, 100 * KIB)] {
        let (env, root, base, local) = files().await;
        let data = pattern(size);
        let complete = size == offset;
        for (name, src, dst, checks) in [("f", local.path(), root.path(), 1), ("g", root.path(), local.path(), 2)] {
            let source = write(src, if name == "f" { "source" } else { name }, &data);
            let part = write(dst, &format!("{name}.rokan-part"), &data[..offset]);
            if !complete {
                set_mode(&source, 0o600);
                set_mode(&part, 0o644);
            }
            let to = dst.join(name);
            let remote = format!("{base}/{name}");
            let req = if name == "f" {
                request(&env, &source, &remote, false)
            } else {
                fetch(&env, &to, &remote, false)
            };
            let (_running, mut events) = start(&env, req);
            assert_eq!(started_at(&mut events).await, (offset as u64, None), "{name} {size}");
            if complete {
                let finished = events.next().await;
                assert!(matches!(finished, TransferEvent::Finished(Ok(()))), "{finished:?}");
                assert_eq!(env.server.sftp().moved(), 0);
                assert_eq!(execs(&env), checks);
            } else {
                events.finished().await.unwrap();
                assert_eq!(mode(&to) & 0o077, 0);
            }
            assert!(std::fs::read(&to).unwrap() == data, "{name} {size}");
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_part_that_differs_is_discarded() {
    let (env, root, base, local) = files().await;
    let (data, from) = source(local.path(), MIB);
    let mut changed = data[..100 * KIB].to_vec();
    changed[50 * KIB] ^= 0xff;

    let mut longer = data.clone();
    longer.push(b'+');
    for (name, part) in [("f", &changed), ("g", &longer)] {
        write(root.path(), &format!("{name}.rokan-part"), part);
        let (_running, mut events) = start(&env, request(&env, &from, &format!("{base}/{name}"), false));
        assert_eq!(started_at(&mut events).await, (0, Some(Discarded::Mismatch)));
        events.finished().await.unwrap();
        assert!(std::fs::read(root.path().join(name)).unwrap() == data);
    }
    write(local.path(), "h.rokan-part", &changed);
    let to = local.path().join("h");
    let (_running, mut events) = start(&env, fetch(&env, &to, &format!("{base}/f"), false));
    assert_eq!(started_at(&mut events).await, (0, Some(Discarded::Mismatch)));
    events.finished().await.unwrap();
    assert!(std::fs::read(&to).unwrap() == data);
}

#[tokio::test(flavor = "multi_thread")]
async fn without_exec_a_part_is_discarded() {
    unverifiable(ServerConfig {
        reject_exec: true,
        ..ServerConfig::default()
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_interrupted_upload_beside_the_drives_of_windows_starts_over() {
    unverifiable(crate::testing::windows(ServerConfig::default())).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_colon_in_a_windows_name_is_refused() {
    let (env, root, base) = served_with(crate::testing::windows(ServerConfig::default()), false, fast(), SftpConfig::new).await;
    let local = tempfile::tempdir().unwrap();
    let (_data, from) = source(local.path(), KIB);
    let before = std::fs::read_dir(root.path()).unwrap().count();
    for name in ["a:b", r"a\b"] {
        let (_running, mut events) = start(&env, request(&env, &from, &format!("{base}/{name}"), false));
        let finished = events.finished().await;
        assert!(matches!(finished, Err(FileError::Invalid("remote"))), "{finished:?}");
    }
    assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), before);
}

async fn unverifiable(config: ServerConfig) {
    let (env, root, base) = served_with(config, false, fast(), SftpConfig::new).await;
    let local = tempfile::tempdir().unwrap();
    let (data, from) = source(local.path(), MIB);
    write(root.path(), "f.rokan-part", &data[..100 * KIB]);
    let (_running, mut events) = start(&env, request(&env, &from, &format!("{base}/f"), false));
    assert_eq!(started_at(&mut events).await, (0, Some(Discarded::Unverifiable)));
    let finished = events.next().await;
    assert!(matches!(finished, TransferEvent::Finished(Ok(()))), "{finished:?}");
    assert!(std::fs::read(root.path().join("f")).unwrap() == data);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_read_only_target_can_be_resumed() {
    let (env, root, base, local) = files().await;
    let (data, from) = source(local.path(), MIB);
    let target = write(root.path(), "f", b"old");
    set_mode(&target, 0o444);
    let part = write(root.path(), "f.rokan-part", &data[..100 * KIB]);
    set_mode(&part, 0o644);
    let (_running, mut events) = start(&env, request(&env, &from, &format!("{base}/f"), true));
    assert_eq!(started_at(&mut events).await, (100 * KIB as u64, None));
    events.finished().await.unwrap();
    assert!(std::fs::read(&target).unwrap() == data);
    assert_eq!(mode(&target), 0o444);
}

#[tokio::test(flavor = "multi_thread")]
async fn failed_resume_verification_discards_only_a_known_mismatch() {
    for mismatch in [true, false] {
        let (env, root, base, local) = files().await;
        let (data, from) = source(local.path(), MIB);
        let part = write(root.path(), "f.rokan-part", &data[..100 * KIB]);
        let (_running, mut events, gate) = hold_transfer(&env, request(&env, &from, &format!("{base}/f"), false), 64 * KIB as u64).await;
        if mismatch {
            let file = std::fs::OpenOptions::new().write(true).open(&part).unwrap();
            std::os::unix::fs::FileExt::write_at(&file, &[!data[0]], 0).unwrap();
        } else {
            set_mode(&part, 0o000);
        }
        gate.send_replace(true);
        assert_eq!(started_at(&mut events).await, (100 * KIB as u64, None));
        assert!(matches!(events.next().await, TransferEvent::Verifying));
        let finished = events.finished().await;
        assert!(absent(&root.path().join("f")), "mismatch={mismatch}");
        if mismatch {
            assert!(matches!(finished, Err(FileError::Mismatch)), "{finished:?}");

            assert!(absent(&part));
        } else {
            assert!(matches!(finished, Err(FileError::Unverified)), "{finished:?}");

            set_mode(&part, 0o600);
            assert!(std::fs::read(&part).unwrap() == data);
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_read_only_part_left_by_a_failed_finish_is_resumed() {
    let (env, root, base, local) = files().await;
    let data = pattern(300 * KIB);
    let total = data.len() as u64;
    let from = write(local.path(), "source", &data);
    let target = write(root.path(), "f", b"old");
    set_mode(&target, 0o444);
    let dest = format!("{base}/f");
    env.server.sftp().fail("posix-rename", 1);
    let failed = transfer(&env, request(&env, &from, &dest, true)).await;
    assert!(matches!(failed, Err(FileError::Remote(SftpError::Failure(_)))), "{failed:?}");
    let part = root.path().join("f.rokan-part");
    assert!(std::fs::read(&part).unwrap() == data);
    assert_eq!(mode(&part) & 0o200, 0);
    let (_running, mut events) = start(&env, request(&env, &from, &dest, true));
    assert_eq!(started_at(&mut events).await, (total, None));
    let finished = events.next().await;
    assert!(matches!(finished, TransferEvent::Finished(Ok(()))), "{finished:?}");
    assert!(std::fs::read(&target).unwrap() == data);
    assert_eq!(mode(&target), 0o444);
}

async fn cut_and_resume(env: &Fixture, events: &mut Events, gate: &watch::Sender<bool>) -> Vec<TransferEvent> {
    env.relay().cut();
    let mut seen = events.until(disconnected).await;
    env.relay().restore();
    seen.extend(events.until(|event| matches!(event, TransferEvent::Started { .. })).await);
    gate.send_replace(true);
    let (rest, finished) = events.outcome().await;
    finished.unwrap();
    seen.extend(rest);
    seen
}

fn other_route(env: &Fixture, other: &TestServer) {
    let vault = env.manager.vault.lock().unwrap();
    let endpoint = Endpoint {
        host: "127.0.0.1".to_owned(),
        port: other.port(),
    };
    assert!(vault.trust_host_key_if_unknown(&endpoint, &server_key()).unwrap());
    let mut draft = draft_of(&vault.get_connection(env.id).unwrap().unwrap());
    draft.port = other.port();
    vault.update_connection(env.id, draft).unwrap();
    vault.set_connection_password(env.id, other.exec_password()).unwrap();
}

fn touches(ops: &[String], path: &str) -> bool {
    ops.iter().any(|op| op.split(' ').skip(1).any(|named| named == path))
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cut_connection_resumes_after_reconnect() {
    let (env, root, base) = served_with(ServerConfig::default(), true, fast(), SftpConfig::new).await;
    let local = tempfile::tempdir().unwrap();
    let (data, from) = source(local.path(), MIB);
    let resumed = ["started", "disconnected", "reconnecting", "reconnected", "resumed", "verifying"];

    let hold = 256 * KIB as u64;
    let (_running, mut events, gate) = hold_transfer(&env, request(&env, &from, &format!("{base}/f"), false), hold).await;
    let seen = cut_and_resume(&env, &mut events, &gate).await;
    assert_eq!(story(&seen), resumed, "{seen:?}");
    assert!(std::fs::read(root.path().join("f")).unwrap() == data);

    write(root.path(), "g", &data);
    let gate = env.server.sftp().hold_after(env.server.sftp().moved() + 256 * KIB as u64);
    let to = local.path().join("g");
    let (running, mut events) = start(&env, fetch(&env, &to, &format!("{base}/g"), false));
    until(|| running.progress().moved >= 256 * KIB as u64, "the download never reached the hold").await;
    let seen = cut_and_resume(&env, &mut events, &gate).await;
    assert_eq!(story(&seen), resumed, "{seen:?}");
    assert!(std::fs::read(&to).unwrap() == data);
    assert_eq!(names(local.path()), BTreeSet::from(["g".to_owned(), "source".to_owned()]));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_dead_session_on_a_live_connection_is_reopened() {
    let (env, root, base, local) = files().await;
    let (data, from) = source(local.path(), MIB);
    env.server.sftp().hang_up("write", 5, false);
    let (_running, mut events) = start(&env, request(&env, &from, &format!("{base}/f"), false));
    let (seen, finished) = events.outcome().await;
    finished.unwrap();
    assert_eq!(
        story(&seen),
        ["started", "disconnected", "reconnecting", "reconnected", "resumed", "verifying"],
        "{seen:?}"
    );
    assert!(std::fs::read(root.path().join("f")).unwrap() == data);
    assert_eq!(env.server.accepted_connections(), 1);
    assert_eq!(env.server.subsystems(), ["sftp", "sftp"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lost_rename_reply_is_settled_by_looking() {
    let (env, root, base, local) = files().await;
    let (data, from) = source(local.path(), 300 * KIB);
    let renames = |env: &Fixture| env.server.sftp().ops().iter().filter(|op| op.starts_with("posix-rename")).count();

    let target = write(root.path(), "f", b"old");
    env.server.sftp().hang_up("posix-rename", 1, true);
    let (_running, mut events) = start(&env, request(&env, &from, &format!("{base}/f"), true));
    let (seen, finished) = events.outcome().await;
    finished.unwrap();
    assert_eq!(story(&seen), ["started", "disconnected", "reconnecting", "reconnected"], "{seen:?}");
    assert!(std::fs::read(&target).unwrap() == data);
    assert_eq!(renames(&env), 1);

    let target = write(root.path(), "g", b"old");
    env.server.sftp().hang_up("posix-rename", 1, false);
    let (_running, mut events) = start(&env, request(&env, &from, &format!("{base}/g"), true));
    let (seen, finished) = events.outcome().await;
    finished.unwrap();
    assert_eq!(story(&seen), ["started", "disconnected", "reconnecting", "reconnected", "complete"], "{seen:?}");
    assert!(std::fs::read(&target).unwrap() == data);
    assert!(absent(&root.path().join("g.rokan-part")));
    assert_eq!(renames(&env), 3);

    let target = write(root.path(), "h", b"old");
    let other = pattern(data.len() + 1)[1..].to_vec();
    let (swapped, replacement) = (target.clone(), other.clone());
    env.server.sftp().hang_up("posix-rename", 1, true);
    let swap = move |event: &TransferEvent| {
        if disconnected(event) {
            std::fs::write(&swapped, &replacement).unwrap();
        }
    };
    let dest = format!("{base}/h");
    let (_running, mut events) = start_with(&env, request(&env, &from, &dest, true), swap);
    let (_, finished) = events.outcome().await;
    assert!(matches!(finished, Err(FileError::Unconfirmed)), "{finished:?}");
    assert!(std::fs::read(&target).unwrap() == other);
    assert!(absent(&root.path().join("h.rokan-part")));

    let config = ServerConfig {
        reject_exec: true,
        ..ServerConfig::default()
    };
    let (env, root, base) = served_with(config, false, fast(), SftpConfig::new).await;
    let target = write(root.path(), "f", b"old");
    env.server.sftp().hang_up("posix-rename", 1, true);
    let dest = format!("{base}/f");
    let (_running, mut events) = start(&env, request(&env, &from, &dest, true));
    let (seen, finished) = events.outcome().await;
    assert!(matches!(finished, Err(FileError::Unconfirmed)), "{finished:?}");
    assert_eq!(story(&seen), ["started", "disconnected", "reconnecting", "reconnected"], "{seen:?}");
    assert!(std::fs::read(&target).unwrap() == data);
    let ops = env.server.sftp().ops();
    let renamed = ops.iter().position(|op| op.starts_with("posix-rename")).unwrap();
    assert!(!touches(&ops[renamed + 1..], &dest), "{ops:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn reconnects_without_progress_give_up() {
    let policy = ReconnectPolicy {
        initial: Duration::from_millis(10),
        attempts: 2,
        ..fast()
    };
    let config = ServerConfig {
        reject_exec: true,
        ..ServerConfig::default()
    };
    let (env, root, base) = served_with(config, false, policy, SftpConfig::new).await;
    let local = tempfile::tempdir().unwrap();
    let from = write(local.path(), "source", &pattern(MIB));
    for _ in 0..8 {
        env.server.sftp().hang_up("write", 5, false);
    }
    let (_running, mut events) = start(&env, request(&env, &from, &format!("{base}/f"), false));
    let (seen, finished) = events.outcome().await;
    assert!(matches!(finished, Err(FileError::Connection(_))), "{finished:?}");
    assert!(seen.iter().any(reconnecting), "{seen:?}");
    assert!(std::fs::metadata(root.path().join("f.rokan-part")).unwrap().is_file());
    assert!(absent(&root.path().join("f")));

    let (env, root, base) = served_with(ServerConfig::default(), false, policy, SftpConfig::new).await;
    let data = pattern(4 * MIB);
    let from = write(local.path(), "large", &data);
    for nth in [5, 30, 60] {
        env.server.sftp().hang_up("write", nth, false);
    }
    let (_running, mut events) = start(&env, request(&env, &from, &format!("{base}/f"), false));
    let (seen, finished) = events.outcome().await;
    finished.unwrap();
    assert_eq!(seen.iter().filter(|event| disconnected(event)).count(), 3, "{seen:?}");
    assert!(std::fs::read(root.path().join("f")).unwrap() == data);
}

#[tokio::test(flavor = "multi_thread")]
async fn disconnected_upload_exhausts_retries_or_stops_quietly() {
    for stop in [true, false] {
        let policy = if stop { fast() } else { ReconnectPolicy { attempts: 2, ..fast() } };

        let (env, root, base) = served_with(ServerConfig::default(), true, policy, SftpConfig::new).await;
        let local = tempfile::tempdir().unwrap();
        let from = write(local.path(), "source", &pattern(MIB));
        let (running, mut events, gate) = hold_transfer(&env, request(&env, &from, &format!("{base}/f"), false), 256 * KIB as u64).await;
        env.relay().cut();
        gate.send_replace(true);
        if stop {
            events.until(reconnecting).await;
            timeout(WAIT, running.stop()).await.expect("stop never returned");
            let left = events.rest();
            assert!(left.iter().all(reconnecting), "{left:?}");
            events.closed().await;
        } else {
            let (seen, finished) = events.outcome().await;
            assert!(matches!(finished, Err(FileError::Connection(_))), "{finished:?}");
            assert_eq!(story(&seen), ["started", "disconnected", "reconnecting"], "{seen:?}");
            running.stop().await;
            assert!(events.rest().is_empty());
            events.closed().await;
            assert!(std::fs::metadata(root.path().join("f.rokan-part")).unwrap().is_file());
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_edited_route_ends_the_transfer() {
    let (env, root, base) = served_with(ServerConfig::default(), true, fast(), SftpConfig::new).await;
    let elsewhere = tempfile::tempdir().unwrap();
    let other = TestServer::start(ServerConfig {
        sftp: Some(SftpConfig::new(elsewhere.path().to_owned())),
        ..ServerConfig::default()
    })
    .await;
    let local = tempfile::tempdir().unwrap();
    let from = write(local.path(), "source", &pattern(MIB));
    let (_running, mut events, gate) = hold_transfer(&env, request(&env, &from, &format!("{base}/f"), false), 256 * KIB as u64).await;
    other_route(&env, &other);
    env.relay().cut();
    gate.send_replace(true);
    events.until(disconnected).await;
    env.relay().restore();
    let (_, finished) = events.outcome().await;
    assert!(
        matches!(&finished, Err(FileError::Connection(ManagerError::Profile(ConnectionError::RouteChanged)))),
        "{finished:?}"
    );
    assert_eq!(other.accepted_connections(), 0);
    assert!(std::fs::metadata(root.path().join("f.rokan-part")).unwrap().is_file());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_source_replaced_while_disconnected_fails_the_transfer() {
    let (env, root, base) = served_with(ServerConfig::default(), true, fast(), SftpConfig::new).await;
    let local = tempfile::tempdir().unwrap();
    let from = write(local.path(), "source", &pattern(MIB));
    let target = write(root.path(), "f", b"old");
    let (_running, mut events, gate) = hold_transfer(&env, request(&env, &from, &format!("{base}/f"), true), 256 * KIB as u64).await;
    env.relay().cut();
    let before = std::fs::metadata(&from).unwrap().modified().unwrap();
    std::fs::write(&from, &pattern(MIB + 1)[1..]).unwrap();
    let file = std::fs::File::options().write(true).open(&from).unwrap();
    file.set_modified(before + Duration::from_secs(10)).unwrap();
    gate.send_replace(true);
    events.until(disconnected).await;
    env.relay().restore();
    let (_, finished) = events.outcome().await;
    assert!(matches!(finished, Err(FileError::SourceChanged)), "{finished:?}");
    assert_eq!(std::fs::read(&target).unwrap(), b"old");
    assert!(absent(&root.path().join("f.rokan-part")));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_resumed_transfer_waits_out_a_lock_before_verifying() {
    let (env, root, base, local) = files().await;
    let (data, from) = source(local.path(), MIB);
    write(root.path(), "f.rokan-part", &data[..100 * KIB]);
    let (_running, mut events, gate) = hold_transfer(&env, request(&env, &from, &format!("{base}/f"), false), 64 * KIB as u64).await;
    env.manager.set_locked(true);
    gate.send_replace(true);
    assert_eq!(started_at(&mut events).await, (100 * KIB as u64, None));
    assert!(matches!(events.next().await, TransferEvent::Verifying));
    events.quiet(Duration::from_millis(200)).await;
    assert_eq!(execs(&env), 1);
    env.manager.set_locked(false);
    let finished = events.next().await;
    assert!(matches!(finished, TransferEvent::Finished(Ok(()))), "{finished:?}");
    assert!(std::fs::read(root.path().join("f")).unwrap() == data);
}

#[tokio::test(flavor = "multi_thread")]
async fn pause_keeps_a_flushed_part_for_resume_in_both_directions() {
    for (upload, size) in [(true, 256 * KIB), (false, MIB)] {
        let (env, root, base, local) = files().await;
        let data = pattern(size);
        let dest = format!("{base}/f");
        let path = if upload {
            write(local.path(), "source", &data)
        } else {
            write(root.path(), "f", &data);
            local.path().join("f")
        };
        let req = || {
            if upload {
                request(&env, &path, &dest, false)
            } else {
                fetch(&env, &path, &dest, false)
            }
        };
        let dir = if upload { root.path() } else { local.path() };
        let gate = env.server.sftp().hold_after(64 * KIB as u64);
        let (running, mut events) = start(&env, req());
        if upload {
            held(&env, 64 * KIB as u64).await;
        } else {
            until(|| running.progress().moved >= 64 * KIB as u64, "the download never reached the hold").await;
        }
        assert!(stop_held(running.pause(), &gate).await.is_some());
        let part = std::fs::read(dir.join("f.rokan-part")).unwrap();
        assert!(!part.is_empty() && (upload || data.starts_with(&part)), "upload={upload}: {}", part.len());
        assert!(absent(&dir.join("f")));

        let seen = events.rest();
        assert!(
            !seen.iter().any(|event| matches!(event, TransferEvent::Finished(_))),
            "upload={upload}: {seen:?}"
        );
        events.closed().await;
        let (_running, mut events) = start(&env, req());
        let (offset, discarded) = started_at(&mut events).await;
        assert!(offset > 0 && discarded.is_none(), "upload={upload}: {offset} {discarded:?}");
        if !upload {
            assert_eq!(offset, part.len() as u64, "flushed download");
        }
        events.finished().await.unwrap();
        assert!(std::fs::read(dir.join("f")).unwrap() == data);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_run_that_never_took_the_part_leaves_no_leftover() {
    let (env, root, base, local) = files().await;
    let from = write(local.path(), "source", &pattern(64 * KIB));
    let target = write(root.path(), "f", b"theirs");
    let part = write(root.path(), "f.rokan-part", b"stale");
    let (running, mut events) = start(&env, request(&env, &from, &format!("{base}/f"), false));
    let refused = events.finished().await;
    assert!(matches!(refused, Err(FileError::Exists)), "{refused:?}");
    assert!(running.pause().await.is_none());
    assert_eq!(std::fs::read(&target).unwrap(), b"theirs");
    assert_eq!(std::fs::read(&part).unwrap(), b"stale");

    let target = write(local.path(), "f", b"theirs");
    let part = write(local.path(), "f.rokan-part", b"stale");
    let (running, mut events) = start(&env, fetch(&env, &target, &format!("{base}/a"), false));
    let refused = events.finished().await;
    assert!(matches!(refused, Err(FileError::Exists)), "{refused:?}");
    assert!(running.pause().await.is_none());
    assert_eq!(std::fs::read(&target).unwrap(), b"theirs");
    assert_eq!(std::fs::read(&part).unwrap(), b"stale");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_run_hands_over_its_part_and_discard_removes_it() {
    let (env, root, base, local) = files().await;
    let (data, from) = source(local.path(), 256 * KIB);
    let dest = format!("{base}/f");
    let part = root.path().join("f.rokan-part");
    let left = leftover(&env, request(&env, &from, &dest, false), "write").await;
    assert!(std::fs::metadata(&part).unwrap().is_file());
    env.manager.discard(left).await.unwrap();
    assert!(absent(&part));
    assert!(absent(&root.path().join("f")));

    let left = leftover(&env, request(&env, &from, &dest, false), "write").await;
    std::fs::remove_file(&part).unwrap();
    std::fs::create_dir(&part).unwrap();
    env.manager.discard(left).await.unwrap();
    assert!(std::fs::metadata(&part).unwrap().is_dir());

    write(root.path(), "g", &data);
    let to = local.path().join("g");
    let left = leftover(&env, fetch(&env, &to, &format!("{base}/g"), false), "read").await;
    let second = leftover(&env, fetch(&env, &to, &format!("{base}/g"), false), "read").await;
    env.manager.discard(second).await.unwrap();
    assert!(std::fs::metadata(local.path().join("g.rokan-part")).unwrap().is_file());
    env.manager.discard(left).await.unwrap();
    assert_eq!(names(local.path()), BTreeSet::from(["source".to_owned()]));
}

#[tokio::test(flavor = "multi_thread")]
async fn discard_respects_paused_owners_and_active_transfers() {
    let (env, root, base, local) = files().await;
    let (data, from) = source(local.path(), 4 * MIB);
    let dest = format!("{base}/f");
    let part = root.path().join("f.rokan-part");
    let pause = async || {
        let closes = || env.server.sftp().ops().iter().filter(|op| *op == "close").count();
        let before = closes();
        let hold = env.server.sftp().moved() + 64 * KIB as u64;
        let (running, _events, gate) = hold_transfer(&env, request(&env, &from, &dest, false), hold).await;
        let left = stop_held(running.pause(), &gate).await.unwrap();
        until(|| closes() > before, "the paused handle was not closed").await;
        left
    };
    let first = pause().await;
    let second = pause().await;
    let bytes = std::fs::read(&part).unwrap();
    env.manager.discard(first).await.unwrap();
    assert_eq!(std::fs::read(&part).unwrap(), bytes);
    env.manager.discard(second).await.unwrap();
    assert!(absent(&part));
    let left = pause().await;
    let hold = env.server.sftp().moved() + 64 * KIB as u64;
    let (_running, mut events, gate) = hold_transfer(&env, request(&env, &from, &dest, false), hold).await;
    let refused = timeout(WAIT, env.manager.discard(left)).await.expect("discard waited for the held session");
    assert!(matches!(refused, Err(FileError::Busy)), "{refused:?}");
    gate.send_replace(true);
    events.finished().await.unwrap();
    assert!(std::fs::read(root.path().join("f")).unwrap() == data);
}

#[tokio::test(flavor = "multi_thread")]
async fn stopping_a_resumed_transfer_keeps_the_paused_owners_part() {
    let (env, root, base, local) = files().await;
    let (data, from) = source(local.path(), 8 * MIB);
    let dest = format!("{base}/f");
    let part = root.path().join("f.rokan-part");
    let start_held = async || {
        let hold = env.server.sftp().moved() + 64 * KIB as u64;
        let gate = env.server.sftp().hold_after(hold);
        let (running, mut events) = start(&env, request(&env, &from, &dest, false));
        let (offset, discarded) = started_at(&mut events).await;
        assert!(discarded.is_none());
        held(&env, hold).await;
        (running, gate, offset)
    };
    let closes = || env.server.sftp().ops().iter().filter(|op| *op == "close").count();
    let (first, gate, _) = start_held().await;
    let left = stop_held(first.pause(), &gate).await.unwrap();
    until(|| closes() >= 1, "first handle still open").await;
    let (second, gate, offset) = start_held().await;
    assert!(offset > 0);
    stop_held(second.stop(), &gate).await;
    until(|| closes() >= 2, "second handle still open").await;
    let bytes = std::fs::read(&part).unwrap();
    assert!(bytes.len() >= offset as usize && data.starts_with(&bytes));
    let (third, gate, resumed) = start_held().await;
    assert_eq!(resumed, bytes.len() as u64);
    stop_held(third.stop(), &gate).await;
    until(|| closes() >= 3, "third handle still open").await;
    env.manager.discard(left).await.unwrap();
    assert!(absent(&part));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_transfer_on_another_route_touches_nothing() {
    let (env, root, base, local) = files().await;
    let (data, from) = source(local.path(), 256 * KIB);
    let dest = format!("{base}/f");
    let pinned = |route| TransferRequest {
        route: Some(route),
        ..request(&env, &from, &dest, false)
    };
    let refused = transfer(&env, pinned(Route(vec![(Uuid::from_u128(99), 0)]))).await;
    assert!(route_changed(&refused), "{refused:?}");
    assert_eq!(names(root.path()), BTreeSet::from(["a".to_owned()]));
    assert!(env.server.sftp().ops().is_empty(), "{:?}", env.server.sftp().ops());
    let (_sftp, route, _) = env.manager.sftp_routed(env.id, None, Mode::Interactive).await.unwrap();
    transfer(&env, pinned(route.clone())).await.unwrap();
    assert!(std::fs::read(root.path().join("f")).unwrap() == data);

    let left = leftover(&env, request(&env, &from, &format!("{base}/g"), false), "write").await;
    let elsewhere = tempfile::tempdir().unwrap();
    let other = TestServer::start(ServerConfig {
        sftp: Some(SftpConfig::new(elsewhere.path().to_owned())),
        ..ServerConfig::default()
    })
    .await;
    other_route(&env, &other);
    let refused = env.manager.discard(left).await;
    assert!(route_changed(&refused), "{refused:?}");
    assert!(std::fs::metadata(root.path().join("g.rokan-part")).unwrap().is_file());
    let refused = transfer(&env, pinned(route)).await;
    assert!(route_changed(&refused), "{refused:?}");
    assert_eq!(other.accepted_connections(), 0);
}
