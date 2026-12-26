//! Deploy, verify and revoke public keys in remote authorized_keys files.
//!
//! Register the (connection, key) turn before reading the key. Waiters count as busy
//! for deletion (vault before turn registry). Revokes serialize globally
//! and require an idle key. Persist intent before dialing for deployment or sending a
//! revocation. Compare the last stored states on update, and reject a lock transition
//! even if already unlocked again. Pin every hop's revision.
//! Resume only the same account, key id, fingerprint and pending action without
//! revocation. Rechecking never writes remotely.
//!
//! The login shell may be fish, so quote /bin/sh commands. Only the last READ line is
//! a marker. APPEND and REVOKE interpolate a single-quoted literal, so validate both
//! key fields and the eight lowercase hex digits of the persisted rokan- tag.
//! APPEND's substring match needs a fresh read to establish presence and restrictions.
//! Only the exact tagged line (ignoring final CR) identifies our write after a lost
//! reply.
//! Require an alternative login or a one-shot manual confirmation for the same route
//! after a probe requests it.
//! Recheck other users at Sent. Retry Sent idempotently. Require one revoke marker and exit zero.
//!
//! deploy_lock.sh claims a stale owner's observed token by rename, never by removal:
//! concurrent unlink or rmdir calls can all succeed on macOS APFS. Each attempt needs
//! a fresh token and sole ownership. Release before reporting success. deploy_revoke.sh
//! requires a unique match at the same byte offset on rescan and checks the bytes
//! before and after writing in place to preserve the inode, endings and appends.
//! shortcut: lock age comes from `find -mtime +60s` (BSD) or `find -mmin +1` (GNU, busybox), so a
//! `find` with neither never reclaims, upgrade to a timestamp stored in the lock when such servers
//! show up.
//! shortcut: POSIX sh has no atomic compare-and-delete, so an empty stale lock replaced by a fresh
//! one between the last age check and its `rmdir` is still removed, and its displaced acquirer may
//! publish its entry into a replacement directory before that directory's creator does; the
//! ownership check still keeps two runs from holding the lock together, but both may proceed one
//! after the other, and one whose entry write or release then fails reports its error marker even
//! if it wrote; a directory every sharer backed off from is reclaimed only once 60 seconds old;
//! upgrade to a server-side helper with an atomic compare-and-swap if killed deployments racing
//! concurrent ones become real.
//! shortcut: Rokan's lock holds back only Rokan's own scripts; another tool that rewrites the whole
//! file between the second scan and the write (milliseconds) gets the comment written at the same
//! offset of its new content, and one that removes the file there gets a new file holding only that
//! comment after NUL bytes; upgrade to a server-side helper (the agent) that compares and writes
//! atomically if such writers show up.
//!
//! Gate in-flight tests at channel open. The test server can finish READ and close
//! the channel before answering a gated exec request.

use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rokan_collect::{COMMAND, sh_input};
use rokan_ssh::Endpoint;
use rokan_ssh::auth::{AuthError, KeyProbe};
use rokan_ssh::channel::{ChannelError, ChannelOwner};
use rokan_ssh::transport::ConnectError;
use ssh_key::PublicKey;
use tokio::sync::mpsc::unbounded_channel;
use tokio::sync::{OwnedMutexGuard, watch};
use uuid::Uuid;
use zeroize::Zeroizing;

use super::exec::limited;
use super::manager::{Key, Route, Turn, changed};
use super::{ConnectionManager, ManagerError, Mode};
use crate::connections::{ConnectionError, ConnectionField, Deployment, Found, KeptReason, RevokeStatus, ServerCheck, VerifyStatus, WriteStatus, written};
use crate::keys::{KeyError, KeyInfo};
use crate::vault::open::{Vault, VaultError, random_uuid};

#[cfg(not(test))]
pub(super) const DEADLINE: Duration = Duration::from_secs(30);
#[cfg(test)]
pub(super) const DEADLINE: Duration = Duration::from_millis(500);
const APPEND: &str = concat!(include_str!("deploy_lock.sh"), include_str!("deploy_append.sh"));
const REVOKE: &str = concat!(include_str!("deploy_lock.sh"), include_str!("deploy_revoke.sh"));
const PLACEHOLDER: &str = "@ROKAN_KEY@";
const READ: &str = r#"/bin/sh -c 'f=~/.ssh/authorized_keys; if [ ! -e "$f" ]; then echo ROKAN-READ missing; elif cat "$f"; then printf "\nROKAN-READ ok\n"; else echo ROKAN-READ error; fi'"#;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Presence {
    Absent,
    Present,
    PresentRestricted,
}

enum Ran {
    Rejected,
    Done { stdout: String, exit: Option<u32> },
}

type Stored = Option<(WriteStatus, VerifyStatus)>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Guard {
    Probe,
    Manual,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Revocable {
    Line(String),
    Manual,
    No,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DeployTarget {
    pub endpoint: Endpoint,
    pub user: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeployRequest {
    Resume { id: Uuid, expected: DeployTarget },
    Verify { id: Uuid, expected: DeployTarget },
    New { expected: DeployTarget },
}

impl DeployRequest {
    fn expected(&self) -> &DeployTarget {
        match self {
            DeployRequest::Resume { expected, .. } | DeployRequest::Verify { expected, .. } | DeployRequest::New { expected } => expected,
        }
    }
}

#[derive(Default)]
pub struct DeploymentWrites(Mutex<Vec<Weak<Uuid>>>);

impl DeploymentWrites {
    pub fn start(&self, id: Uuid) -> Arc<Uuid> {
        let id = Arc::new(id);
        let mut writes = self.0.lock().unwrap();
        writes.retain(|record| record.strong_count() > 0);
        writes.push(Arc::downgrade(&id));
        id
    }

    pub fn active(&self) -> Vec<Uuid> {
        self.0.lock().unwrap().iter().filter_map(Weak::upgrade).map(|id| *id).collect()
    }
}

impl ConnectionManager {
    pub fn deployment_writes(&self) -> Vec<Uuid> {
        self.writes.active()
    }

    pub async fn deploy_public_key(&self, connection: Uuid, key: Uuid) -> Result<Deployment, ManagerError> {
        self.deploy_record(connection, key, None).await
    }

    pub async fn deploy(&self, connection: Uuid, key: Uuid, request: DeployRequest) -> Result<Deployment, ManagerError> {
        self.deploy_record(connection, key, Some(request)).await
    }

    async fn deploy_record(&self, connection: Uuid, key: Uuid, request: Option<DeployRequest>) -> Result<Deployment, ManagerError> {
        let _turn = self.deploy_turn(connection, key).lock_owned().await;
        let lock = self.lock_changes();
        self.ensure_unlocked()?;
        let route = self.route(connection).await?;
        let (Some(target), Some(&(_, revision))) = (route.hops.last().cloned(), route.key.last()) else {
            return Err(ConnectionError::NotFound.into());
        };
        let (pinned, since) = (route.key.clone(), lock.clone());
        let writes = self.writes.clone();
        let (public, mut record, mut stored, _writing) = self
            .with_vault(move |vault| {
                for &(hop, hop_revision) in &pinned {
                    if vault.get_connection(hop)?.map(|profile| profile.revision) != Some(hop_revision) {
                        return Err(changed());
                    }
                }
                if let Some(expected) = request.as_ref().map(DeployRequest::expected)
                    && (expected.endpoint != target.endpoint || expected.user != target.user)
                {
                    return Err(ManagerError::DeploymentChanged);
                }
                if since.has_changed().unwrap_or(true) {
                    return Err(ManagerError::Locked);
                }
                let info = vault.list_keys().map_err(key_error)?.into_iter().find(|info| info.id == key);
                let mut pending = vault.deployments_for_connection(connection)?.into_iter().filter(|d| {
                    info.as_ref().is_some_and(|info| same_key(d, info))
                        && d.target == target.endpoint
                        && d.user == target.user
                        && d.revoke.is_none()
                        && (d.write == WriteStatus::Pending || d.verify == VerifyStatus::Pending)
                });
                let previous = match request {
                    None => pending.next_back(),
                    Some(DeployRequest::New { .. }) => None,
                    Some(DeployRequest::Resume { id, .. }) => Some(
                        pending
                            .find(|d| d.id == id && d.write == WriteStatus::Pending)
                            .ok_or(ManagerError::DeploymentChanged)?,
                    ),
                    Some(DeployRequest::Verify { id, .. }) => Some(
                        pending
                            .find(|d| d.id == id && written(d) && d.verify == VerifyStatus::Pending)
                            .ok_or(ManagerError::DeploymentChanged)?,
                    ),
                };
                let info = info.ok_or(ConnectionError::NotFound)?;
                let invalid = || ManagerError::Profile(ConnectionError::Invalid(ConnectionField::Key));
                let public = PublicKey::from_openssh(&info.public_openssh).map_err(|_| invalid())?;
                let body = key_body(&info.public_openssh).ok_or_else(invalid)?;
                let stored = previous.as_ref().map(|record| (record.write, record.verify));
                let mut record = match previous {
                    Some(record) if record.write != WriteStatus::Pending => Deployment {
                        verify: VerifyStatus::Pending,
                        ..record
                    },
                    Some(record) => {
                        if !record.line.as_deref().is_some_and(|line| tagged(line, &body)) {
                            return Err(invalid());
                        }
                        Deployment {
                            revision,
                            verify: VerifyStatus::NotRun,
                            ..record
                        }
                    }
                    None => Deployment {
                        id: random_uuid().map_err(|e| ManagerError::Profile(e.into()))?,
                        connection,
                        key,
                        fingerprint: info.fingerprint,
                        target: target.endpoint.clone(),
                        user: target.user.clone(),
                        revision,
                        write: WriteStatus::Pending,
                        verify: VerifyStatus::NotRun,
                        updated_at: 0,
                        line: Some(format!(
                            "{body} rokan-{}",
                            &random_uuid().map_err(|e| ManagerError::Profile(e.into()))?.simple().to_string()[..8]
                        )),
                        revoke: None,
                    },
                };
                record.updated_at = now();
                let writing = (record.write == WriteStatus::Pending).then(|| writes.start(record.id));
                vault.record_deployment(&record, stored)?;
                let stored = Some((record.write, record.verify));
                Ok::<_, ManagerError>((public, record, stored, writing))
            })
            .await?;
        let gate = lock;
        if record.verify == VerifyStatus::Pending {
            return self.verified(&route, record, stored, &gate).await;
        }
        let line = record.line.as_deref().ok_or(ManagerError::DeploymentChanged)?;
        (record.write, record.line) = match self.write(connection, &route.key, record.id, &public, line, &gate).await {
            Ok((status, found)) => (status, found.or(record.line)),
            Err(error) => {
                if matches!(error, ManagerError::Profile(ConnectionError::RouteChanged) | ManagerError::CommandLimit(_)) {
                    record.write = WriteStatus::Failed;
                    self.save(&mut record, &mut stored, &gate).await?;
                }
                return Err(error);
            }
        };
        match record.write {
            WriteStatus::Written | WriteStatus::AlreadyPresent | WriteStatus::AlreadyPresentRestricted => self.verify(&route, record, stored, &gate).await,
            _ => {
                self.save(&mut record, &mut stored, &gate).await?;
                Ok(record)
            }
        }
    }

    pub fn delete_key(&self, key: Uuid) -> Result<(), KeyError> {
        let mut vault = self.vault.lock().unwrap();
        let deploying = self.deploys.lock().unwrap().iter().any(|(&(_, k), turn)| k == key && turn.strong_count() > 0);
        if deploying {
            return Err(KeyError::Deploying);
        }
        vault.delete_key(key)
    }

    pub async fn recheck(&self, connection: Uuid, deployment: Uuid, expected: Deployment) -> Result<Deployment, ManagerError> {
        let _turn = self.deploy_turn(connection, expected.key).lock_owned().await;
        let lock = self.lock_changes();
        self.ensure_unlocked()?;
        let route = self.route(connection).await?;
        let (Some(target), Some(&(_, revision))) = (route.hops.last().cloned(), route.key.last()) else {
            return Err(ConnectionError::NotFound.into());
        };
        let record = expected.clone();
        let current = self
            .with_vault(move |vault| {
                let stored = vault.deployments_for_connection(connection)?.into_iter().find(|d| d.id == deployment);
                let keys = vault.list_keys().map_err(key_error)?;
                let key = keys.into_iter().find(|info| info.id == record.key);
                Ok::<_, ManagerError>(
                    stored.as_ref() == Some(&record)
                        && key.is_some_and(|info| same_key(&record, &info))
                        && written(&record)
                        && record.revoke.is_none()
                        && record.verify == VerifyStatus::Pending
                        && (record.revision, &record.target, &record.user) == (revision, &target.endpoint, &target.user),
                )
            })
            .await?;
        if !current {
            return Err(ManagerError::DeploymentChanged);
        }
        let verify = match self.probe(&route, Mode::NonInteractive, expected.key).await? {
            KeyProbe::Accepted => VerifyStatus::Verified,
            KeyProbe::AcceptedPartial => VerifyStatus::VerifiedSecondFactor,
            KeyProbe::Rejected => VerifyStatus::Rejected,
        };
        let record = Deployment {
            verify,
            updated_at: now(),
            ..expected
        };
        #[cfg(test)]
        self.checkpoint();
        let (checked, pinned) = (record.clone(), route.key.clone());
        let stored = Some((checked.write, VerifyStatus::Pending));
        let committed = self.with_vault(move |vault| {
            (!lock.has_changed().unwrap_or(true))
                .then(|| Ok::<_, ManagerError>(vault.record_verification(&checked, stored, &pinned)?))
                .transpose()
        });
        match committed.await? {
            None => Err(ManagerError::Locked),
            Some(false) => Err(changed()),
            Some(true) => Ok(record),
        }
    }

    pub async fn revoke(&self, connection: Uuid, deployment: Uuid, expected: Deployment, guard: Guard) -> Result<Deployment, ManagerError> {
        let _one = self.revoking.lock().await;
        let _turn = self.revoke_turn(connection, expected.key)?;
        let lock = self.lock_changes();
        self.ensure_unlocked()?;
        let route = self.route(connection).await?;
        let Some(target) = route.hops.last().cloned() else {
            return Err(ConnectionError::NotFound.into());
        };
        let record = expected.clone();
        let (line, others, current) = self
            .with_vault(move |vault| {
                let same = vault.deployment(deployment)?.as_ref() == Some(&record)
                    && record.connection == connection
                    && (&record.target, &record.user) == (&target.endpoint, &target.user);
                let (true, Revocable::Line(line)) = (same, vault.revocable(deployment)?) else {
                    return Err(ManagerError::DeploymentChanged);
                };
                let (others, current) = key_users(vault, &record, connection)?;
                Ok((line, others, current))
            })
            .await?;
        if !others.is_empty() {
            return Err(ManagerError::InUseElsewhere(others));
        }
        let public = PublicKey::from_openssh(&line).map_err(|_| ConnectionError::Invalid(ConnectionField::Key))?;
        let manual = match guard {
            Guard::Probe => {
                self.confirmations.lock().unwrap().remove(&deployment);
                let probed = self.alternative(&route, &public, Mode::Interactive).await;
                if matches!(probed, Err(ManagerError::AlternativeNeedsConfirmation)) {
                    self.confirmations.lock().unwrap().insert(deployment, route.key.clone());
                }
                probed?;
                false
            }
            Guard::Manual if self.confirmations.lock().unwrap().remove(&deployment) == Some(route.key.clone()) => true,
            Guard::Manual => return Err(ManagerError::DeploymentChanged),
        };
        let done = self.send_revoke(&route, &lock, expected, &line, manual).await?;
        let (Some(RevokeStatus::Revoked { found, manual, .. }), true) = (done.revoke, current) else {
            return Ok(done);
        };
        let server = match self.probe(&route, Mode::NonInteractive, done.key).await {
            Ok(KeyProbe::Rejected) => ServerCheck::Refused,
            Ok(KeyProbe::Accepted | KeyProbe::AcceptedPartial) => ServerCheck::StillAccepted,
            Err(_) => return Ok(done),
        };
        let checked = Deployment {
            revoke: Some(RevokeStatus::Revoked { found, manual, server }),
            updated_at: now(),
            ..done.clone()
        };
        Ok(match self.commit_revoke(&lock, &checked, done.revoke, &line).await? {
            true => checked,
            false => done,
        })
    }

    async fn send_revoke(
        &self,
        route: &Route,
        lock: &watch::Receiver<bool>,
        expected: Deployment,
        line: &str,
        manual: bool,
    ) -> Result<Deployment, ManagerError> {
        let connection = expected.connection;
        let script = revoke_script(line)?;
        let sent = Deployment {
            revoke: Some(RevokeStatus::Sent),
            updated_at: now(),
            ..expected.clone()
        };
        #[cfg(test)]
        self.checkpoint();
        let (saved, pinned, recorded, since) = (sent.clone(), route.key.clone(), line.to_owned(), lock.clone());
        self.with_vault(move |vault| {
            if since.has_changed().unwrap_or(true) {
                return Err(ManagerError::Locked);
            }
            for &(hop, revision) in &pinned {
                if vault.get_connection(hop)?.map(|profile| profile.revision) != Some(revision) {
                    return Err(changed());
                }
            }
            let (others, _) = key_users(vault, &saved, connection)?;
            if !others.is_empty() {
                return Err(ManagerError::InUseElsewhere(others));
            }
            Ok(vault.record_revoke(&saved, expected.revoke, &recorded)?)
        })
        .await?;
        let status = match self
            .run(connection, &route.key, sent.id, COMMAND, Some(sh_input(&[script.as_bytes()])), Some(lock))
            .await?
        {
            Ran::Done { exit: None, .. } => return Err(ManagerError::Channel(ChannelError::Closed)),
            Ran::Done { stdout, exit } => outcome(&stdout, exit, manual),
            Ran::Rejected => RevokeStatus::Kept(KeptReason::Failed),
        };
        let done = Deployment {
            revoke: Some(status),
            updated_at: now(),
            ..sent
        };
        match self.commit_revoke(lock, &done, Some(RevokeStatus::Sent), line).await? {
            true => Ok(done),
            false => Err(ManagerError::Locked),
        }
    }

    async fn commit_revoke(&self, lock: &watch::Receiver<bool>, record: &Deployment, expected: Option<RevokeStatus>, line: &str) -> Result<bool, ManagerError> {
        let (lock, record, line) = (lock.clone(), record.clone(), line.to_owned());
        self.with_vault(move |vault| {
            if lock.has_changed().unwrap_or(true) {
                return Ok(false);
            }
            vault.record_revoke(&record, expected, &line)?;
            Ok(true)
        })
        .await
    }

    fn revoke_turn(&self, connection: Uuid, key: Uuid) -> Result<OwnedMutexGuard<()>, ManagerError> {
        let mut turns = self.deploys.lock().unwrap();
        turns.retain(|_, turn| turn.strong_count() > 0);
        if turns.keys().any(|&(_, k)| k == key) {
            return Err(ManagerError::Deploying);
        }
        let turn = Arc::<Turn>::default();
        turns.insert((connection, key), Arc::downgrade(&turn));
        turn.try_lock_owned().map_err(|_| ManagerError::Deploying)
    }

    fn deploy_turn(&self, connection: Uuid, key: Uuid) -> Arc<Turn> {
        let mut turns = self.deploys.lock().unwrap();
        turns.retain(|_, turn| turn.strong_count() > 0);
        if let Some(turn) = turns.get(&(connection, key)).and_then(std::sync::Weak::upgrade) {
            return turn;
        }
        let turn = Arc::default();
        turns.insert((connection, key), Arc::downgrade(&turn));
        turn
    }

    async fn write(
        &self,
        connection: Uuid,
        pinned: &Key,
        id: Uuid,
        public: &PublicKey,
        line: &str,
        gate: &watch::Receiver<bool>,
    ) -> Result<(WriteStatus, Option<String>), ManagerError> {
        match self.read(connection, pinned, id, public, line, gate).await? {
            Ok(None) => {}
            Ok(Some((status, found))) => return Ok((status, Some(found))),
            Err(status) => return Ok((status, None)),
        }
        let script = APPEND.replacen(PLACEHOLDER, line, 1);
        let Ran::Done { stdout, exit } = self
            .run(connection, pinned, id, COMMAND, Some(sh_input(&[script.as_bytes()])), Some(gate))
            .await?
        else {
            return Ok((WriteStatus::Unsupported, None));
        };
        let marked = |marker: &str| stdout.lines().any(|l| l == marker);
        let (written, present) = (marked("ROKAN-DEPLOY written"), marked("ROKAN-DEPLOY present"));
        Ok(match exit {
            _ if marked("ROKAN-DEPLOY error") => (WriteStatus::Failed, None),
            _ if !written && !present => (WriteStatus::Unsupported, None),
            Some(0) if written => (WriteStatus::Written, None),
            Some(0) => match self.read(connection, pinned, id, public, line, gate).await? {
                Ok(Some((status, found))) => (status, Some(found)),
                _ => (WriteStatus::Failed, None),
            },
            _ => (WriteStatus::Failed, None),
        })
    }

    async fn read(
        &self,
        connection: Uuid,
        pinned: &Key,
        id: Uuid,
        public: &PublicKey,
        ours: &str,
        gate: &watch::Receiver<bool>,
    ) -> Result<Result<Option<(WriteStatus, String)>, WriteStatus>, ManagerError> {
        let Ran::Done { stdout, .. } = self.run(connection, pinned, id, READ, None, Some(gate)).await? else {
            return Ok(Err(WriteStatus::Unsupported));
        };
        let body = stdout.strip_suffix('\n').unwrap_or(&stdout);
        let (before, last) = body.rsplit_once('\n').unwrap_or(("", body));
        Ok(match last {
            "ROKAN-READ ok" => Ok(existing(before, public, ours)),
            "ROKAN-READ missing" => Ok(None),
            "ROKAN-READ error" => Err(WriteStatus::Failed),
            _ => Err(WriteStatus::Unsupported),
        })
    }

    async fn run(
        &self,
        connection: Uuid,
        pinned: &Key,
        id: Uuid,
        command: &str,
        stdin: Option<Zeroizing<Vec<u8>>>,
        gate: Option<&watch::Receiver<bool>>,
    ) -> Result<Ran, ManagerError> {
        if let Some(gate) = gate {
            self.admit(gate).await?;
        }
        let (events, received) = unbounded_channel();
        let opened = self
            .open_channel_pinned(
                connection,
                pinned,
                Mode::Interactive,
                ChannelOwner::Command(id),
                Some(command.to_owned()),
                limited(events),
            )
            .await;
        let channel = match opened {
            Err(ManagerError::Channel(ChannelError::Refused(_) | ChannelError::Rejected(_))) => return Ok(Ran::Rejected),
            opened => opened?,
        };
        if stdin.is_some() {
            if self.route(connection).await?.key != *pinned {
                return Err(changed());
            }
            if let Some(gate) = gate {
                self.admit(gate).await?;
            }
        }
        let (stdout, exit) = self.finish(channel, received, stdin, DEADLINE).await?;
        Ok(Ran::Done { stdout, exit })
    }

    async fn admit(&self, gate: &watch::Receiver<bool>) -> Result<(), ManagerError> {
        #[cfg(test)]
        self.checkpoint();
        let lock = gate.clone();
        self.with_vault(move |vault| {
            if lock.has_changed().unwrap_or(true) {
                return Err(ManagerError::Locked);
            }
            vault.active_store().map_err(ConnectionError::from)?;
            Ok(())
        })
        .await
    }

    async fn verify(&self, route: &Route, mut record: Deployment, mut stored: Stored, gate: &watch::Receiver<bool>) -> Result<Deployment, ManagerError> {
        record.verify = VerifyStatus::Pending;
        self.save(&mut record, &mut stored, gate).await?;
        self.verified(route, record, stored, gate).await
    }

    async fn verified(&self, route: &Route, mut record: Deployment, mut stored: Stored, gate: &watch::Receiver<bool>) -> Result<Deployment, ManagerError> {
        record.verify = match self.probe(route, Mode::Interactive, record.key).await {
            Ok(KeyProbe::Accepted) => VerifyStatus::Verified,
            Ok(KeyProbe::AcceptedPartial) => VerifyStatus::VerifiedSecondFactor,
            Ok(KeyProbe::Rejected) => VerifyStatus::Rejected,
            Err(error) if interrupted(&error) => return Ok(record),
            Err(error) => {
                if matches!(error, ManagerError::Profile(ConnectionError::RouteChanged)) {
                    record.write = WriteStatus::Failed;
                }
                record.verify = VerifyStatus::NotRun;
                self.save(&mut record, &mut stored, gate).await?;
                return Err(error);
            }
        };
        record.updated_at = now();
        #[cfg(test)]
        self.checkpoint();
        let (verified, pinned, lock) = (record.clone(), route.key.clone(), gate.clone());
        let committed = self.with_vault(move |vault| {
            if lock.has_changed().unwrap_or(true) {
                return Err(ManagerError::Locked);
            }
            Ok(vault.record_verification(&verified, stored, &pinned)?)
        });
        if !committed.await? {
            (record.write, record.verify) = (WriteStatus::Failed, VerifyStatus::NotRun);
            self.save(&mut record, &mut stored, gate).await?;
            return Err(changed());
        }
        Ok(record)
    }

    async fn save(&self, record: &mut Deployment, stored: &mut Stored, gate: &watch::Receiver<bool>) -> Result<(), ManagerError> {
        record.updated_at = now();
        #[cfg(test)]
        self.checkpoint();
        let (saved, expected, lock) = (record.clone(), *stored, gate.clone());
        self.with_vault(move |vault| {
            if lock.has_changed().unwrap_or(true) {
                return Err(ManagerError::Locked);
            }
            Ok(vault.record_deployment(&saved, expected)?)
        })
        .await?;
        *stored = Some((record.write, record.verify));
        Ok(())
    }
}

fn existing(text: &str, key: &PublicKey, ours: &str) -> Option<(WriteStatus, String)> {
    if text.lines().any(|line| line.strip_suffix('\r').unwrap_or(line) == ours) {
        return Some((WriteStatus::Written, ours.to_owned()));
    }
    match find(text, key) {
        (Presence::Present, Some(line)) => Some((WriteStatus::AlreadyPresent, line.to_owned())),
        (Presence::PresentRestricted, Some(line)) => Some((WriteStatus::AlreadyPresentRestricted, line.to_owned())),
        _ => None,
    }
}

pub(super) fn key_users(vault: &Vault, record: &Deployment, connection: Uuid) -> Result<(Vec<Uuid>, bool), ManagerError> {
    let keys = vault.list_keys().map_err(key_error)?;
    let current = keys.iter().any(|info| same_key(record, info));
    let ids: Vec<Uuid> = keys
        .iter()
        .filter(|info| info.fingerprint == record.fingerprint)
        .map(|info| info.id)
        .chain(Some(record.key))
        .collect();
    let users = vault.key_users_at(Some((&record.target.host, &record.user)), &ids)?;
    Ok((users.into_iter().filter(|&id| id != connection).collect(), current))
}

pub(super) fn key_error(error: KeyError) -> ManagerError {
    match error {
        KeyError::Vault(VaultError::Locked) => ManagerError::Locked,
        KeyError::Vault(error) => ManagerError::Profile(error.into()),
        _ => ManagerError::Profile(ConnectionError::Invalid(ConnectionField::Key)),
    }
}

fn same_key(d: &Deployment, key: &KeyInfo) -> bool {
    d.key == key.id && d.fingerprint == key.fingerprint
}

fn interrupted(error: &ManagerError) -> bool {
    matches!(
        error,
        ManagerError::Connect(
            ConnectError::Io { .. }
                | ConnectError::Timeout { .. }
                | ConnectError::Auth {
                    error: AuthError::Disconnected,
                    ..
                }
        )
    )
}

pub(super) fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

fn find<'a>(text: &'a str, key: &PublicKey) -> (Presence, Option<&'a str>) {
    let openssh = key.to_openssh().unwrap_or_default();
    let Some(wanted) = fields(&openssh).map(Some) else {
        return (Presence::Absent, None);
    };
    let mut found = (Presence::Absent, None);
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if fields(line) == wanted {
            return (Presence::Present, Some(line));
        }
        if found.1.is_none() && fields(&line[options_end(line)..]) == wanted {
            found = (Presence::PresentRestricted, Some(line));
        }
    }
    found
}

fn fields(line: &str) -> Option<(&str, &str)> {
    let mut fields = line.split([' ', '\t']).filter(|field| !field.is_empty());
    Some((fields.next()?, fields.next()?))
}

fn options_end(line: &str) -> usize {
    let (mut quoted, mut escaped) = (false, false);
    for (i, c) in line.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' if quoted => escaped = true,
            '"' => quoted = !quoted,
            ' ' | '\t' if !quoted => return i,
            _ => {}
        }
    }
    line.len()
}

pub(super) fn key_body(openssh: &str) -> Option<String> {
    let mut fields = openssh.splitn(3, ' ');
    let (kind, body) = (fields.next()?, fields.next()?);
    let valid = |field: &str| !field.is_empty() && field.bytes().all(|b| b.is_ascii_alphanumeric() || b"+/=@.-".contains(&b));
    (valid(kind) && valid(body)).then(|| format!("{kind} {body}"))
}

pub(super) fn tagged(line: &str, body: &str) -> bool {
    let tag = line.strip_prefix(body).and_then(|rest| rest.strip_prefix(" rokan-"));
    tag.is_some_and(|tag| tag.len() == 8 && tag.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
}

fn revoke_script(line: &str) -> Result<String, ManagerError> {
    match key_body(line).is_some_and(|body| tagged(line, &body)) {
        true => Ok(REVOKE.replacen(PLACEHOLDER, line, 1)),
        false => Err(ConnectionError::Invalid(ConnectionField::Key).into()),
    }
}

fn outcome(stdout: &str, exit: Option<u32>, manual: bool) -> RevokeStatus {
    let mut markers = stdout.lines().filter_map(|line| line.strip_prefix("ROKAN-REVOKE "));
    let revoked = |found| RevokeStatus::Revoked {
        found,
        manual,
        server: ServerCheck::Unchecked,
    };
    match (markers.next(), markers.next(), exit) {
        (Some("removed"), None, Some(0)) => revoked(Found::Line),
        (Some("none"), None, Some(0)) => revoked(Found::NoLine),
        (Some("absent"), None, Some(0)) => revoked(Found::NoFile),
        (Some("ambiguous"), None, Some(0)) => RevokeStatus::Kept(KeptReason::Ambiguous),
        (Some("changed"), None, Some(0)) => RevokeStatus::Kept(KeptReason::Changed),
        (Some("denied"), None, Some(0)) => RevokeStatus::Kept(KeptReason::Denied),
        _ => RevokeStatus::Kept(KeptReason::Failed),
    }
}

impl Revocable {
    pub fn of(d: &Deployment, current: bool) -> Revocable {
        let open = matches!(d.revoke, None | Some(RevokeStatus::Sent | RevokeStatus::Kept(KeptReason::Failed)));
        if d.write != WriteStatus::Written || !open || !current {
            return Revocable::No;
        }
        match &d.line {
            Some(line) if key_body(line).is_some_and(|body| tagged(line, &body)) => Revocable::Line(line.clone()),
            _ => Revocable::Manual,
        }
    }
}

impl Vault {
    pub fn revocable(&self, deployment: Uuid) -> Result<Revocable, ConnectionError> {
        let d = self.deployment(deployment)?.ok_or(ConnectionError::NotFound)?;
        let profile = self.get_connection(d.connection)?.ok_or(ConnectionError::NotFound)?;
        let current = (d.target.host.as_str(), d.target.port, d.user.as_str()) == (profile.host.as_str(), profile.port, profile.user.as_str());
        Ok(Revocable::of(&d, current))
    }
}

#[cfg(test)]
mod tests;
