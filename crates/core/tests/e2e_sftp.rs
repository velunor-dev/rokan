//! SFTP operations and interrupted transfers in the jump container via scripts/e2e.sh.
//! Use per-test remote scratch directories and verify by downloading. The nofx
//! account forces SFTP even on exec, so remote checksums are unavailable.

mod common;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::{NoPrompts, docker, fast_reconnect};
use rokan_core::connections::{AuthRef, ConnectionDraft, SecretChange};
use rokan_core::datadir::DataDir;
use rokan_core::keystore::MemoryKeyStore;
use rokan_core::ssh::{
    ConnectionManager, Direction, Discarded, Extension, FileError, Kind, Mode, RunningTransfer, SessionEvent, Settings, Sftp, SftpError, TransferEvent,
    TransferRequest, remote_tree, remove_tree,
};
use rokan_core::vault::open::{OpenOutcome, Vault};
use rokan_ssh::Endpoint;
use rokan_ssh_testkit::{E2eEnv, Relay};
use tokio::runtime::Handle;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use tokio::time::timeout;
use uuid::Uuid;
use zeroize::Zeroizing;

const PASSWORD: &str = "rokan-test-pw";
const WAIT: Duration = Duration::from_secs(120);
const KIB: usize = 1024;
const MIB: usize = 1024 * KIB;
const CHECKSUM_DEADLINE: Duration = Duration::from_secs(30);

static NEXT: AtomicU64 = AtomicU64::new(1);

struct Env {
    _data: tempfile::TempDir,
    _home: tempfile::TempDir,
    local: tempfile::TempDir,
    manager: Arc<ConnectionManager>,
    id: Uuid,
}

struct Events(UnboundedReceiver<TransferEvent>);

fn e2e() -> E2eEnv {
    E2eEnv::from_env().expect("ROKAN_E2E_* is not set; run scripts/e2e.sh")
}

fn env(e2e: &E2eEnv, port: u16, user: &str, by_password: bool, settings: Settings) -> Env {
    let data = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let OpenOutcome::Ready(vault) = Vault::open(DataDir::open(data.path()).unwrap(), Arc::new(MemoryKeyStore::new())).unwrap() else {
        panic!("fresh vault not ready");
    };
    let auth = if by_password {
        AuthRef::Password
    } else {
        let key = vault.import_private_key("e2e", &std::fs::read_to_string(&e2e.user_key).unwrap(), None).unwrap();
        AuthRef::Key(key.id)
    };
    let password = if by_password {
        SecretChange::Set(Zeroizing::new(PASSWORD.to_owned()))
    } else {
        SecretChange::Keep
    };
    let id = vault
        .save_connection(
            None,
            ConnectionDraft {
                name: user.to_owned(),
                host: e2e.host.clone(),
                port,
                user: user.to_owned(),
                auth: vec![auth],
                jump: vec![],
                proxy: None,
                known_hosts: None,
                group: None,
                notes: String::new(),
                incomplete: vec![],
                tags: vec![],
                favorite: false,
                options: Default::default(),
            },
            None,
            password,
            SecretChange::Keep,
        )
        .unwrap()
        .id;
    let endpoint = Endpoint {
        host: Endpoint::parse_host(&e2e.host).unwrap(),
        port,
    };
    vault.trust_host_key_if_unknown(&endpoint, &e2e.host_key).unwrap();
    let manager = ConnectionManager::new(
        Arc::new(Mutex::new(vault)),
        Handle::current(),
        home.path().to_owned(),
        Arc::new(NoPrompts),
        settings,
    );
    Env {
        _data: data,
        _home: home,
        local: tempfile::tempdir().unwrap(),
        manager,
        id,
    }
}

impl Env {
    async fn sftp(&self) -> Arc<Sftp> {
        timeout(WAIT, self.manager.sftp(self.id, Mode::Interactive)).await.unwrap().unwrap()
    }

    async fn scratch(&self, sftp: &Sftp, name: &str) -> String {
        let home = sftp.realpath(".").await.unwrap();
        let dir = format!("{home}/rokan-e2e-{name}");
        sftp.mkdir(&dir).await.unwrap();
        dir
    }

    fn write(&self, name: &str, data: &[u8]) -> PathBuf {
        let path = self.local.path().join(name);
        std::fs::write(&path, data).unwrap();
        path
    }

    fn start(&self, direction: Direction, local: &Path, remote: &str, overwrite: bool) -> (RunningTransfer, Events) {
        let (tx, events) = unbounded_channel();
        let request = TransferRequest {
            id: Uuid::from_u128(u128::from(next())),
            connection: self.id,
            direction,
            local: local.to_owned(),
            remote: remote.to_owned(),
            overwrite,
            route: None,
            expect: None,
        };
        let running = self.manager.start_transfer(
            request,
            Mode::Interactive,
            Box::new(move |event| {
                let _ = tx.send(event);
            }),
        );
        (running, Events(events))
    }

    async fn transfer(&self, direction: Direction, local: &Path, remote: &str, overwrite: bool) -> Vec<TransferEvent> {
        let (_running, mut events) = self.start(direction, local, remote, overwrite);
        events.until(finished).await
    }

    async fn upload(&self, local: &Path, remote: &str, overwrite: bool) {
        succeeded(&self.transfer(Direction::Upload, local, remote, overwrite).await);
    }

    async fn fetch(&self, remote: &str) -> Vec<u8> {
        let local = self.local.path().join(format!("fetched-{}", next()));
        succeeded(&self.transfer(Direction::Download, &local, remote, false).await);
        std::fs::read(local).unwrap()
    }
}

impl Events {
    async fn until(&mut self, done: impl Fn(&TransferEvent) -> bool) -> Vec<TransferEvent> {
        let mut seen = Vec::new();
        loop {
            let event = timeout(WAIT, self.0.recv()).await.expect("no transfer event").expect("events closed");
            let last = done(&event);
            seen.push(event);
            if last {
                return seen;
            }
        }
    }
}

fn finished(event: &TransferEvent) -> bool {
    matches!(event, TransferEvent::Finished(_))
}

fn succeeded(seen: &[TransferEvent]) {
    assert!(matches!(seen.last(), Some(TransferEvent::Finished(Ok(())))), "{seen:?}");
}

fn next() -> u64 {
    NEXT.fetch_add(1, Ordering::SeqCst)
}

fn pattern(len: usize) -> Vec<u8> {
    (0..len).map(|i| (i % 251) as u8).collect()
}

async fn place_part(sftp: &Sftp, target: &str, data: &[u8]) {
    let handle = sftp.create(&format!("{target}.rokan-part"), 0o600).await.unwrap();
    let written = sftp.upload(&handle, 0, &mut &data[..], &AtomicU64::new(0)).await.unwrap();
    assert_eq!(written, data.len() as u64);
    sftp.close(handle).await.unwrap();
}

async fn names(sftp: &Sftp, dir: &str) -> Vec<String> {
    sftp.list(dir, 100).await.unwrap().into_iter().map(|entry| entry.name).collect()
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_list_and_file_operations() {
    let e2e = e2e();
    let env = env(&e2e, e2e.port, "key", false, Settings::default());
    let sftp = env.sftp().await;
    assert_eq!(sftp.realpath(".").await.unwrap(), "/home/key");
    let dir = env.scratch(&sftp, "list").await;
    let data = pattern(1000);
    env.upload(&env.write("small", &data), &format!("{dir}/small"), false).await;

    let listed = sftp.list(&dir, 100).await.unwrap();
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!((listed[0].name.as_str(), listed[0].addressable), ("small", true));
    assert_eq!((listed[0].meta.kind, listed[0].meta.size), (Kind::File, Some(1000)));

    sftp.mkdir(&format!("{dir}/sub")).await.unwrap();
    let tree = remote_tree(&sftp, &dir).await.unwrap();
    let entries: Vec<_> = tree.entries.iter().map(|entry| (entry.path.as_str(), entry.kind, entry.size)).collect();
    assert_eq!(entries, [("small", Kind::File, 1000), ("sub", Kind::Dir, 0)]);
    assert!(tree.skipped.is_empty(), "{tree:?}");

    remove_tree(&sftp, &dir, false).await.unwrap();
    assert!(matches!(sftp.lstat(&dir).await, Err(SftpError::NotFound)));
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_change_permissions_and_move() {
    let e2e = e2e();
    let env = env(&e2e, e2e.port, "key", false, Settings::default());
    let sftp = env.sftp().await;
    let dir = env.scratch(&sftp, "mode-move").await;
    let (file, sub) = (format!("{dir}/file"), format!("{dir}/sub"));
    let data = pattern(1000);
    env.upload(&env.write("file", &data), &file, false).await;
    sftp.mkdir(&sub).await.unwrap();

    let before = sftp.stat(&file).await.unwrap();
    sftp.set_mode(&file, 0o640).await.unwrap();
    let after = sftp.stat(&file).await.unwrap();
    assert_eq!(
        (after.kind, after.mode, after.size, after.modified),
        (Kind::File, Some(0o640), before.size, before.modified)
    );
    sftp.set_mode(&sub, 0o1750).await.unwrap();
    let folder = sftp.stat(&sub).await.unwrap();
    assert_eq!((folder.kind, folder.mode), (Kind::Dir, Some(0o1750)));
    assert!(sftp.supports(Extension::Lsetstat));
    sftp.lset_mode(&file, 0o4604).await.unwrap();
    let pinned = sftp.lstat(&file).await.unwrap();
    assert_eq!((pinned.kind, pinned.mode, pinned.size), (Kind::File, Some(0o4604), before.size));
    sftp.lset_mode(&sub, 0o750).await.unwrap();
    assert_eq!(sftp.lstat(&sub).await.unwrap().mode, Some(0o750));
    sftp.lset_mode(&file, 0o640).await.unwrap();
    assert!(matches!(sftp.lset_mode(&format!("{dir}/missing"), 0o600).await, Err(SftpError::NotFound)));

    sftp.rename(&file, &format!("{sub}/file")).await.unwrap();
    assert_eq!(names(&sftp, &dir).await, ["sub"]);
    assert_eq!(names(&sftp, &sub).await, ["file"]);
    assert_eq!(sftp.stat(&format!("{sub}/file")).await.unwrap().mode, Some(0o640));

    let other = pattern(10);
    env.upload(&env.write("other", &other), &file, false).await;
    assert!(matches!(sftp.rename(&file, &format!("{sub}/file")).await, Err(SftpError::Failure(_))));
    assert!(env.fetch(&format!("{sub}/file")).await == data, "the moved file was replaced");
    assert!(env.fetch(&file).await == other, "the refused file changed");
    assert!(sftp.rename(&sub, &format!("{sub}/inner")).await.is_err());
    assert_eq!(names(&sftp, &dir).await.len(), 2);

    remove_tree(&sftp, &dir, false).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_upload_and_download_round_trip() {
    let e2e = e2e();
    let env = env(&e2e, e2e.port, "key", false, Settings::default());
    let sftp = env.sftp().await;
    let dir = env.scratch(&sftp, "round-trip").await;
    let target = format!("{dir}/round");
    let data = pattern(8 * MIB);
    env.upload(&env.write("round", &data), &target, false).await;
    assert_eq!(names(&sftp, &dir).await, ["round"]);
    assert!(env.fetch(&target).await == data, "the downloaded copy differs");

    sftp.set_mode(&target, 0o640).await.unwrap();
    let half = pattern(4 * MIB);
    env.upload(&env.write("half", &half), &target, true).await;
    assert_eq!(names(&sftp, &dir).await, ["round"]);
    let replaced = sftp.stat(&target).await.unwrap();
    assert_eq!((replaced.size, replaced.mode.map(|mode| mode & 0o777)), (Some(4 * MIB as u64), Some(0o640)));
    assert!(env.fetch(&target).await == half, "the downloaded copy differs");

    remove_tree(&sftp, &dir, false).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_a_replaced_file_keeps_its_owner() {
    let e2e = e2e();
    let run = |script: &str| docker(&e2e.container, "root", script, b"");
    run(r#"umask 022; printf '%s\n' "$ROKAN_AUTHORIZED_KEY" > /etc/ssh/rokan-panel.pub; usermod -aG games key; install -d -m 777 /srv/owners"#);
    for (user, before, after) in [
        ("root", "www-data:www-data 640", "www-data:www-data 640"),
        ("root", "www-data:games 440", "www-data:games 440"),
        ("key", "key:games 640", "key:games 640"),
        ("key", "www-data:games 640", "key:games 640"),
        ("key", "www-data:www-data 640", "key:key 600"),
        ("key", "www-data:www-data 664", "key:key 644"),
    ] {
        let (owner, mode) = before.split_once(' ').unwrap();
        run(&format!("cd /srv/owners; echo old > page; chown {owner} page; chmod {mode} page"));
        let env = env(&e2e, e2e.port, user, false, Settings::default());
        env.upload(&env.write("page", b"new"), "/srv/owners/page", true).await;
        assert_eq!(
            run("cd /srv/owners; stat -c '%U:%G %a' *; cat page"),
            format!("{after}\nnew"),
            "{user} {before}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_resume_after_a_cut() {
    let e2e = e2e();
    let relay = Relay::start(e2e.port).await;
    let env = env(&e2e, relay.port(), "key", false, fast_reconnect());
    let dir = env.scratch(&*env.sftp().await, "resume").await;
    let target = format!("{dir}/big");
    let data = pattern(256 * MIB);
    let (running, mut events) = env.start(Direction::Upload, &env.write("big", &data), &target, false);

    let deadline = Instant::now() + WAIT;
    while running.progress().moved <= 4 * MIB as u64 {
        assert!(Instant::now() < deadline, "the upload never moved 4 MiB");
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    relay.cut();
    let at_cut = running.progress();
    assert!(at_cut.moved < at_cut.total, "the upload finished before the cut: {at_cut:?}");
    let mut seen = events
        .until(|event| matches!(event, TransferEvent::Session(SessionEvent::Disconnected(_))))
        .await;
    relay.restore();
    seen.extend(events.until(finished).await);

    let resumed = seen
        .iter()
        .position(|event| matches!(event, TransferEvent::Started { offset, .. } if *offset > 0))
        .unwrap_or_else(|| panic!("no resumed start after the cut at {at_cut:?}: {seen:?}"));
    assert!(
        seen[..resumed]
            .iter()
            .any(|event| matches!(event, TransferEvent::Session(SessionEvent::Reconnected))),
        "{seen:?}"
    );
    assert!(seen[resumed..].iter().any(|event| matches!(event, TransferEvent::Verifying)), "{seen:?}");
    succeeded(&seen);
    drop(running);

    let sftp = env.sftp().await;
    assert_eq!(names(&sftp, &dir).await, ["big"]);
    assert!(env.fetch(&target).await == data, "the downloaded copy differs");
    remove_tree(&sftp, &dir, false).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_checksum_under_fish_and_ash_login_shells() {
    let e2e = e2e();
    for user in ["fish", "ash"] {
        let env = env(&e2e, e2e.port, user, true, Settings::default());
        let sftp = env.sftp().await;
        let dir = env.scratch(&sftp, "login-shell").await;
        let target = format!(r#"{dir}/it's a "quoted" name"#);
        let data = pattern(MIB);
        place_part(&sftp, &target, &data[..64 * KIB]).await;

        let seen = env.transfer(Direction::Upload, &env.write("source", &data), &target, false).await;
        assert!(
            matches!(
                seen.as_slice(),
                [
                    TransferEvent::Started {
                        total,
                        offset: 65536,
                        discarded: None
                    },
                    TransferEvent::Verifying,
                    TransferEvent::Finished(Ok(())),
                ] if *total == MIB as u64
            ),
            "{user}: {seen:?}"
        );
        assert!(env.fetch(&target).await == data, "{user}: the downloaded copy differs");
        remove_tree(&sftp, &dir, false).await.unwrap();
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs scripts/e2e.sh"]
async fn e2e_a_server_without_extensions_or_exec() {
    let e2e = e2e();
    let env = env(&e2e, e2e.port, "nofx", false, Settings::default());
    let sftp = env.sftp().await;
    assert!(!sftp.supports(Extension::PosixRename));
    assert!(!sftp.supports(Extension::Fsync));
    let dir = env.scratch(&sftp, "no-extensions").await;

    let original = pattern(100 * KIB);
    let existing = format!("{dir}/existing");
    env.upload(&env.write("original", &original), &existing, false).await;
    assert!(env.fetch(&existing).await == original, "the downloaded copy differs");
    let replacement = env.write("replacement", &pattern(200 * KIB));
    let refused = env.transfer(Direction::Upload, &replacement, &existing, true).await;
    assert!(
        matches!(refused.last(), Some(TransferEvent::Finished(Err(FileError::CannotReplace)))),
        "{refused:?}"
    );
    assert!(env.fetch(&existing).await == original, "the downloaded copy differs");

    let data = pattern(MIB);
    let fresh = format!("{dir}/fresh");
    place_part(&sftp, &fresh, &data[..64 * KIB]).await;
    let began = Instant::now();
    let (_running, mut events) = env.start(Direction::Upload, &env.write("fresh", &data), &fresh, false);
    let first = events.until(|_| true).await;
    let took = began.elapsed();
    assert!(
        matches!(
            first.as_slice(),
            [TransferEvent::Started {
                offset: 0,
                discarded: Some(Discarded::Unverifiable),
                ..
            }]
        ),
        "{first:?}"
    );
    assert!(took < CHECKSUM_DEADLINE, "the unavailable checksum took {took:?}");
    succeeded(&events.until(finished).await);
    assert!(env.fetch(&fresh).await == data, "the downloaded copy differs");

    remove_tree(&sftp, &dir, false).await.unwrap();
}
