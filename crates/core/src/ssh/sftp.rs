//! Share one SFTP session and request budget per transport.
//!
//! Go through attach even on reuse to enforce route pins, trust and lock checks.
//! Collectors already hold a checked entry. Hold its async SFTP mutex through the
//! handshake to prevent duplicate opens. Keep only a Weak so the last user or file
//! handle can release the channel. Holders of a dead session must reacquire it.
//! Login script output can corrupt the handshake. EOF may prompt a server CLOSE
//! before the library releases its stream.
//!
//! A folder that nobody asked for yet is read on a session of its own (list_ahead), never on the shared one: OpenSSH
//! answers one request after the other, so a folder on a mount that lost its server would hold up everything else.
//! The session never dials, closes when idle and gives its place to any other session the server refuses. The first
//! read without an answer in time ends reading ahead for the transport, not only for that folder: the server keeps the
//! stuck process and its place until the mount answers, and folders on one mount would soon take them all.

use std::sync::Arc;
use std::time::Duration;

use rokan_ssh::channel::{ChannelError, ChannelOwner};
use rokan_ssh::sftp::{Kind, Sftp, SftpError};
use rokan_ssh::stream::{StreamChannel, StreamTarget};
use tokio::time::{sleep, timeout};
use uuid::Uuid;

use super::manager::{Attached, ConnectionManager, Entry, Key};
use super::transfer::Route;
use super::{ManagerError, Mode};

const REPLY_TIMEOUT: Duration = Duration::from_secs(120);
const AHEAD_REPLY: Duration = Duration::from_secs(3);
#[cfg(not(test))]
const AHEAD_IDLE: Duration = Duration::from_secs(10);
#[cfg(test)]
const AHEAD_IDLE: Duration = Duration::from_millis(500);

#[derive(Default)]
pub(super) struct Ahead {
    sftp: Option<Arc<Sftp>>,
    reads: u64,
    over: bool,
}

impl ConnectionManager {
    pub async fn sftp(&self, connection: Uuid, mode: Mode) -> Result<Arc<Sftp>, ManagerError> {
        Ok(self.sftp_attached(connection, None, mode).await?.held)
    }

    pub async fn sftp_routed(&self, connection: Uuid, pinned: Option<&Route>, mode: Mode) -> Result<(Arc<Sftp>, Route, bool), ManagerError> {
        let attached = self.sftp_attached(connection, pinned.map(|route| &route.0), mode).await?;
        Ok((attached.held, Route(attached.key), attached.entry.transport.windows()))
    }

    pub(super) async fn sftp_attached(&self, connection: Uuid, pinned: Option<&Key>, mode: Mode) -> Result<Attached<Arc<Sftp>>, ManagerError> {
        self.attach(connection, pinned, mode, |entry: Arc<Entry>| async move { shared(&entry).await })
            .await
    }

    /// Lists a folder, or what a link leads to if that is a folder. Fails without a reason, since nobody asked for it.
    pub async fn list_ahead(&self, route: &Route, dir: &str, link: bool, limit: usize) -> Option<Vec<rokan_ssh::sftp::Entry>> {
        let entry = self.held(self.pooled_line(&route.0)?).await.ok()?;
        let mut ahead = entry.ahead.lock().await;
        if ahead.over {
            return None;
        }
        let sftp = match ahead.sftp.take().filter(|sftp| !sftp.is_closed()) {
            Some(sftp) => sftp,
            None => match timeout(AHEAD_REPLY, open_ahead(&entry)).await {
                Ok(Ok(sftp)) => sftp,
                Ok(Err(ChannelError::Refused(_) | ChannelError::Closed | ChannelError::TransportLost)) => return None,
                Ok(Err(_)) | Err(_) => {
                    ahead.over = true;
                    return None;
                }
            },
        };
        let listing = async {
            if link && sftp.stat(dir).await?.kind != Kind::Dir {
                return Ok(None);
            }
            sftp.list(dir, limit).await.map(Some)
        };
        let listed = listing.await;
        ahead.over = matches!(listed, Err(SftpError::Timeout));
        if !ahead.over {
            ahead.sftp = Some(sftp);
            ahead.reads += 1;
            let (reads, entry) = (ahead.reads, Arc::downgrade(&entry));
            self.runtime.spawn(async move {
                sleep(AHEAD_IDLE).await;
                if let Some(entry) = entry.upgrade() {
                    let mut ahead = entry.ahead.lock().await;
                    if ahead.reads == reads {
                        ahead.sftp = None;
                    }
                }
            });
        }
        listed.ok().flatten()
    }
}

pub(super) async fn shared(entry: &Entry) -> Result<Arc<Sftp>, ChannelError> {
    let mut shared = entry.sftp.lock().await;
    if let Some(sftp) = shared.upgrade().filter(|sftp| !sftp.is_closed()) {
        return Ok(sftp);
    }
    let sftp = open_sftp(entry, REPLY_TIMEOUT).await?;
    *shared = Arc::downgrade(&sftp);
    Ok(sftp)
}

pub(super) async fn open_sftp(entry: &Entry, reply_timeout: Duration) -> Result<Arc<Sftp>, ChannelError> {
    greet(subsystem(entry).await?, reply_timeout).await
}

async fn open_ahead(entry: &Entry) -> Result<Arc<Sftp>, ChannelError> {
    let stream = subsystem(entry).await?;
    entry.transport.lend(&stream);
    greet(stream, AHEAD_REPLY).await
}

async fn subsystem(entry: &Entry) -> Result<StreamChannel, ChannelError> {
    let target = StreamTarget::Subsystem("sftp".to_owned());
    entry.transport.open_stream(ChannelOwner::Sftp, target).await
}

async fn greet(stream: StreamChannel, reply_timeout: Duration) -> Result<Arc<Sftp>, ChannelError> {
    Sftp::open(stream, reply_timeout)
        .await
        .map_err(|error| ChannelError::Rejected(format!("sftp: {error:?}")))
}

#[cfg(all(test, unix))]
pub(super) mod tests {
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use rokan_ssh::channel::{ChannelError, ChannelOwner};
    use rokan_ssh::sftp::SftpError;
    use rokan_ssh::stream::StreamTarget;
    use rokan_ssh_testkit::{ServerConfig, SftpConfig};

    use super::AHEAD_REPLY;
    use crate::ssh::Route;
    use crate::ssh::forward::tests::until;
    use crate::ssh::{ManagerError, Mode, ReconnectPolicy};
    use crate::testing::{Fixture, fast, fixture};

    pub(crate) async fn served(sftp: fn(PathBuf) -> SftpConfig) -> (Fixture, tempfile::TempDir, String) {
        served_with(ServerConfig::default(), false, fast(), sftp).await
    }

    pub(crate) async fn served_with(
        config: ServerConfig,
        relayed: bool,
        reconnect: ReconnectPolicy,
        sftp: fn(PathBuf) -> SftpConfig,
    ) -> (Fixture, tempfile::TempDir, String) {
        let root = tempfile::tempdir().unwrap();
        let config = ServerConfig {
            exec_home: Some(root.path().to_owned()),
            sftp: Some(sftp(root.path().to_owned())),
            streamlocal_root: Some(root.path().to_owned()),
            ..config
        };
        let env = fixture(config, relayed, reconnect).await;
        env.manager
            .vault
            .lock()
            .unwrap()
            .set_connection_password(env.id, env.server.exec_password())
            .unwrap();
        std::fs::write(root.path().join("a"), b"rokan").unwrap();
        let path = root.path().to_str().unwrap().to_owned();
        (env, root, path)
    }

    async fn names(sftp: &rokan_ssh::sftp::Sftp, dir: &str) -> Vec<String> {
        sftp.list(dir, 10).await.unwrap().into_iter().map(|entry| entry.name).collect()
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn restart_lock_closes_a_held_sftp_channel() {
        let (env, _root, _) = served(SftpConfig::new).await;
        let link = env.manager.sftp(env.id, Mode::Interactive).await.unwrap();
        link.realpath(".").await.unwrap();
        crate::ssh::manager_tests::interrupt_root_change(&mut env.manager.vault.lock().unwrap());
        env.manager.lock_vault();
        assert!(link.realpath(".").await.is_err());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn callers_share_one_session() {
        let (env, _root, root) = served(SftpConfig::new).await;
        let (a, b) = tokio::join!(env.manager.sftp(env.id, Mode::Interactive), env.manager.sftp(env.id, Mode::Interactive));
        let (a, b) = (a.unwrap(), b.unwrap());
        assert!(Arc::ptr_eq(&a, &b));
        assert_eq!(env.server.subsystems(), ["sftp"]);
        assert_eq!(names(&a, &root).await, ["a"]);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_session_ends_with_its_last_user() {
        let (env, _root, root) = served(SftpConfig::new).await;
        let first = env.manager.sftp_attached(env.id, None, Mode::Interactive).await.unwrap();
        let again = env.manager.sftp(env.id, Mode::Interactive).await.unwrap();
        assert_eq!(names(&first.held, &root).await, ["a"]);
        assert_eq!(first.entry.transport.channel_count(), 1);
        let entry = first.entry.clone();
        drop(first);
        assert_eq!(names(&again, &root).await, ["a"]);
        assert_eq!(entry.transport.channel_count(), 1);
        drop(again);
        until(|| entry.transport.channel_count() == 0, "the session's channel was not closed").await;
        let second = env.manager.sftp(env.id, Mode::Interactive).await.unwrap();
        assert_eq!(names(&second, &root).await, ["a"]);
        assert_eq!(env.server.subsystems(), ["sftp", "sftp"]);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_dead_session_is_replaced() {
        let (env, _root, root) = served(SftpConfig::new).await;
        let old = env.manager.sftp(env.id, Mode::Interactive).await.unwrap();
        let accepted = env.server.accepted_connections();
        env.server.sftp().hang_up("stat", 1, false);
        assert!(matches!(old.stat(&root).await, Err(SftpError::Closed)));
        assert!(old.is_closed());
        let new = env.manager.sftp(env.id, Mode::Interactive).await.unwrap();
        assert!(!Arc::ptr_eq(&old, &new));
        assert_eq!(names(&new, &root).await, ["a"]);
        assert_eq!(env.server.accepted_connections(), accepted);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn sftp_is_refused_while_locked_and_an_open_session_keeps_working() {
        let (env, _root, root) = served(SftpConfig::new).await;
        let held = env.manager.sftp(env.id, Mode::Interactive).await.unwrap();
        env.manager.set_locked(true);
        let refused = env.manager.sftp(env.id, Mode::Interactive).await;
        assert!(matches!(refused, Err(ManagerError::Locked)), "{:?}", refused.err());
        assert_eq!(names(&held, &root).await, ["a"]);
    }

    async fn ahead(env: &Fixture, route: &Route, dir: &str) -> Option<Vec<String>> {
        let entries = env.manager.list_ahead(route, dir, false, 10).await?;
        Some(entries.into_iter().map(|entry| entry.name).collect())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn reading_ahead_uses_a_session_of_its_own_and_closes_it() {
        let (env, _root, root) = served(SftpConfig::new).await;
        let route = Route(env.manager.route(env.id).await.unwrap().key);
        assert_eq!(ahead(&env, &route, &root).await, None, "it never dials");
        assert_eq!(env.server.accepted_connections(), 0);
        let attached = env.manager.sftp_attached(env.id, None, Mode::Interactive).await.unwrap();
        let listed = Some(vec!["a".to_owned()]);
        for _ in 0..2 {
            assert_eq!(ahead(&env, &route, &root).await, listed);
        }
        assert_eq!(ahead(&env, &route, "/missing").await, None);
        assert_eq!(ahead(&env, &route, &root).await, listed);
        assert_eq!(env.server.subsystems(), ["sftp", "sftp"]);
        until(|| attached.entry.transport.channel_count() == 1, "the idle session was not closed").await;
        assert_eq!(ahead(&env, &route, &root).await, listed);
        env.manager.set_locked(true);
        assert_eq!(ahead(&env, &route, &root).await, None);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_folder_that_does_not_answer_ends_reading_ahead() {
        let (env, _root, root) = served(SftpConfig::new).await;
        let attached = env.manager.sftp_attached(env.id, None, Mode::Interactive).await.unwrap();
        let route = Route(attached.key.clone());
        env.server.sftp().stall("opendir", 1);
        let began = Instant::now();
        let mut reading = std::pin::pin!(ahead(&env, &route, &root));
        tokio::select! {
            _ = &mut reading => panic!("the folder answered"),
            () = until(|| env.server.sftp().ops().iter().any(|op| op.starts_with("opendir")), "the folder was not asked for") => {}
        }
        assert_eq!(names(&attached.held, &root).await, ["a"]);
        assert!(began.elapsed() < Duration::from_secs(2));
        assert_eq!(reading.await, None);
        assert!(began.elapsed() < AHEAD_REPLY * 2);
        until(|| attached.entry.transport.channel_count() == 1, "the stuck session was not closed").await;
        assert_eq!(ahead(&env, &route, &root).await, None);
        assert_eq!(env.server.subsystems(), ["sftp", "sftp"]);
        assert_eq!(names(&attached.held, &root).await, ["a"]);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn reading_ahead_leaves_the_last_place_to_others() {
        for sessions in [1, 2] {
            let config = ServerConfig {
                max_sessions: Some(sessions),
                ..ServerConfig::default()
            };
            let (env, _root, root) = served_with(config, false, fast(), SftpConfig::new).await;
            let attached = env.manager.sftp_attached(env.id, None, Mode::Interactive).await.unwrap();
            let route = Route(attached.key.clone());
            assert_eq!(ahead(&env, &route, &root).await.is_some(), sessions == 2);
            let opened = env
                .manager
                .open_stream(env.id, Mode::Interactive, ChannelOwner::Sftp, StreamTarget::Subsystem("sftp".to_owned()));
            assert_eq!(opened.await.is_ok(), sessions == 2);
            assert_eq!(names(&attached.held, &root).await, ["a"]);
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_server_without_sftp_says_so() {
        let env = fixture(ServerConfig::default(), false, fast()).await;
        let refused = env.manager.sftp(env.id, Mode::Interactive).await;
        assert!(matches!(refused, Err(ManagerError::Channel(ChannelError::Rejected(_)))), "{:?}", refused.err());
    }
}
