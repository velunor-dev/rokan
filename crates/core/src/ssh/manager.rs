//! Resolve SSH routes, pool transports and commit channel opens on the supplied runtime.
//!
//! Pool by every hop's (id, revision). Include mode in the dial slot so background
//! work never waits for a prompt. The last waiter cancels an unfinished dial. Only
//! the current dial may publish. A Line is unique within a manager and remains usable
//! after eviction until transport close. held rechecks that exact line and never dials.
//! Recheck every host key against current OpenSSH files and unchanged Rokan records,
//! then resolve again before committing an open. Later trust changes affect later
//! opens. Build the opener under the pool mutex from that last route, without blocking.
//! Terminal retries stay within that commit. The target supplies proxy, keepalive
//! and forwarding options. A PTY requiring forwarding must skip agentless entries.
//! Only terminal owners may request it, so unattended PTYs need command ownership.
//!
//! Serialize vault lock and unlock externally. Never call either or set_locked under
//! the vault mutex. Publish the lock before draining vault readers, then abort dials
//! and probes under the pool mutex. Check under the vault mutex for credential reads
//! and under the pool mutex for dial start, publication and open commit. Install keys
//! before publishing unlock. Keep blocking vault work off executor threads and never
//! hold either mutex across await. A lock cycle invalidates even a completed trial.
//!
//! Bind resolve_host_key to the displayed hop revision, endpoint, key and trust state.
//! Replace only Rokan conflicts matching the displayed fingerprints. Trial refusals
//! are display-only: the draft's prompt id is synthetic. Alternative login must exclude
//! copies of the key, including agent identities (see policy.rs). Firewall checks use
//! a fresh unattended route pinned to every original host key before authentication.
//! Only firewall probes may stop at target authentication. SSH probes must log in.
//! Bind a port migration to the verified line and revision, retaining its credentials
//! and accepting an unknown port only with the original key and no trust conflict.
//!
//! A refused terminal channel may need collection to release a session (see collect.rs).
//! Other SFTP users can keep the shared session open throughout the retries.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};

use rokan_ssh::Endpoint;
use rokan_ssh::auth::{AgentSource, AuthError, AuthKind, KeyProbe};
use rokan_ssh::channel::{ChannelError, ChannelEvent, ChannelOwner, PtyRequest, SessionChannel};
use rokan_ssh::sftp::Sftp;
use rokan_ssh::stream::{StreamChannel, StreamTarget};
use rokan_ssh::transport::{ConnectError, ConnectSpec, Disconnect, HopSpec, ProxySpec, Timeouts, Transport, connect, probe_public_key};
use rokan_ssh::trust::{KeySource, OpenSshFile, TrustState, Undecidable, decide};
use ssh_key::PublicKey;
use tokio::runtime::Handle;
use tokio::sync::watch;
use tokio::task::{AbortHandle, JoinHandle};
use uuid::Uuid;

use super::collect;
use super::policy::{Accepted, Hop, Policy, Refusal, Trial, fingerprint, known_keys, native_path, off_executor, openssh_files, same_keys};
use super::transfer::{self, Target};
use super::trial::{self, TrialReport};
use super::windows::{refuse_sh, remember_system};
use super::{ManagerError, Mode, RunningPin, SessionEvent, Settings, Shell, UserPrompts};
use crate::connections::{
    AuthRef, ConnectionDraft, ConnectionError, ConnectionField, ConnectionOptions, ConnectionProfile, ProxyConfig, Reached, SecretChange, endpoint_host,
    validate_in,
};
use crate::vault::kdf::RootKey;
use crate::vault::keychain::Keychain;
use crate::vault::keychain::Unlocked;
use crate::vault::open::{Vault, VaultError};
use crate::vault::password::Params;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrustKind {
    Unknown,
    CertAuthorityOnly,
    Mismatch,
}

pub(super) type Key = Vec<(Uuid, u64)>;
pub(super) type Turn = tokio::sync::Mutex<()>;
type Slot = (Key, Mode);
type Done = Arc<watch::Sender<Option<Result<(), DialFailure>>>>;
type Outcome = watch::Receiver<Option<Result<(), DialFailure>>>;

pub struct ConnectionManager {
    pub(super) vault: Arc<Mutex<Vault>>,
    pub(super) runtime: Handle,
    home: PathBuf,
    prompts: Arc<dyn UserPrompts>,
    pub(super) settings: Settings,
    locked: Arc<watch::Sender<bool>>,
    keychain: Keychain,
    state: Arc<Mutex<State>>,
    pub(super) deploys: Mutex<HashMap<(Uuid, Uuid), Weak<Turn>>>,
    pub(super) writes: Arc<super::DeploymentWrites>,
    pub(super) revoking: Turn,
    pub(super) confirmations: Mutex<HashMap<Uuid, Key>>,
    pub(super) transfers: Mutex<HashMap<Target, transfer::Owners>>,
    #[cfg(test)]
    pub(super) wait_for_arrival: std::sync::atomic::AtomicBool,
    #[cfg(test)]
    pub(super) before_commit: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    #[cfg(test)]
    pub(super) feed_hook: Mutex<Option<FeedHook>>,
}

#[cfg(test)]
pub(super) type FeedHook = Arc<dyn Fn(u64, &dyn Fn()) + Send + Sync>;

#[derive(Default)]
struct State {
    pool: HashMap<Key, Arc<Entry>>,
    dials: HashMap<Slot, Dial>,
    probes: HashMap<u64, AbortHandle>,
    lines: HashMap<u64, Weak<Entry>>,
    next_dial: u64,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Line(pub u64);

pub(super) struct Entry {
    pub(super) method: Option<rokan_collect::manage::LoginMethod>,
    verified_port: Mutex<Option<(u16, u64)>>,
    pub(super) user: String,
    pub(super) connection: Uuid,
    pub(super) endpoint: Endpoint,
    pub(super) id: u64,
    pub(super) transport: Transport,
    forward_agent: bool,
    accepted: Vec<Accepted>,
    pub(super) sftp: tokio::sync::Mutex<Weak<Sftp>>,
    pub(super) ahead: tokio::sync::Mutex<super::sftp::Ahead>,
    pub(super) collect: Mutex<Collecting>,
    pub(super) docker: tokio::sync::Mutex<Option<super::docker::Detection>>,
    pub(super) shell: tokio::sync::OnceCell<super::windows::LoginShell>,
    pub(super) control: super::control::Shared,
}

#[cfg(not(test))]
pub(super) const PAUSE: Duration = Duration::from_secs(30);
#[cfg(test)]
pub(super) const PAUSE: Duration = Duration::from_secs(2);

const RETRY: [Duration; 3] = [Duration::from_millis(100), Duration::from_millis(300), Duration::from_millis(600)];

#[derive(Default)]
pub(super) struct Collecting {
    pub(super) disks_off: bool,
    pub(super) until: Option<Instant>,
    pub(super) gpu_after: Option<Instant>,
    pub(super) aside: watch::Sender<u64>,
    pub(super) work: usize,
    pub(super) held: Vec<Weak<collect::Slot>>,
}

impl Entry {
    pub(super) fn step_aside(&self) -> bool {
        let mut state = self.collect.lock().unwrap();
        state.until = Some(Instant::now() + PAUSE);
        state.aside.send_modify(|count| *count += 1);
        let taken: Vec<_> = state.held.drain(..).filter_map(|slot| slot.upgrade()?.lock().unwrap().take()).collect();
        let working = state.work > 0;
        drop(state);
        !taken.is_empty() || working
    }
}

pub(super) struct Attached<T> {
    pub(super) entry: Arc<Entry>,
    pub(super) key: Key,
    pub(super) held: T,
    pub(super) closed: watch::Receiver<Option<Disconnect>>,
}

struct Dial {
    id: u64,
    done: Done,
    abort: AbortHandle,
    waiters: usize,
}

struct Waiter {
    state: Arc<Mutex<State>>,
    slot: Slot,
    id: u64,
}

struct DialGuard {
    state: Arc<Mutex<State>>,
    slot: Slot,
    id: u64,
    done: Done,
    finished: bool,
}

#[derive(Debug, Clone)]
enum DialFailure {
    Login(Box<super::LoginError>),
    Connect(ConnectError),
    HostKey(Refusal),
    Locked,
    Stale,
}

pub(super) struct Route {
    pub(super) key: Key,
    pub(super) hops: Vec<Hop>,
    pub(super) proxy: Option<ProxySpec>,
    pub(super) keepalive: Option<Duration>,
    pub(super) agent: Option<AgentSource>,
    pub(super) options: ConnectionOptions,
}

impl Route {
    pub(super) fn shell(&self) -> Shell {
        let target = self.hops.last().expect("a route ends at its target");
        Shell {
            user: target.user.clone(),
            endpoint: target.endpoint.clone(),
            encoding: self.options.encoding.clone(),
            route: transfer::Route(self.key.clone()),
        }
    }
}

fn session_owner(mode: Mode, owner: ChannelOwner) -> ChannelOwner {
    match (mode, owner) {
        (Mode::Unattended, ChannelOwner::Terminal(id)) => ChannelOwner::Command(id),
        _ => owner,
    }
}

impl ConnectionManager {
    pub fn new(vault: Arc<Mutex<Vault>>, runtime: Handle, home: PathBuf, prompts: Arc<dyn UserPrompts>, settings: Settings) -> Arc<ConnectionManager> {
        let (locked, keychain) = {
            let v = vault.lock().unwrap();
            (v.is_locked(), v.keychain())
        };
        Arc::new(ConnectionManager {
            vault,
            runtime,
            home,
            prompts,
            settings,
            locked: Arc::new(watch::Sender::new(locked)),
            keychain,
            state: Arc::default(),
            deploys: Mutex::default(),
            writes: Arc::default(),
            revoking: Turn::default(),
            confirmations: Mutex::default(),
            transfers: Mutex::default(),
            #[cfg(test)]
            wait_for_arrival: Default::default(),
            #[cfg(test)]
            before_commit: Mutex::default(),
            #[cfg(test)]
            feed_hook: Mutex::default(),
        })
    }

    pub async fn open_channel(
        &self,
        connection: Uuid,
        mode: Mode,
        owner: ChannelOwner,
        pty: Option<PtyRequest>,
        command: Option<String>,
        sink: Box<dyn FnMut(ChannelEvent) + Send>,
    ) -> Result<SessionChannel, ManagerError> {
        let owner = session_owner(mode, owner);
        let terminal = pty.is_some() && matches!(owner, ChannelOwner::Terminal(_));
        let open = move |_: &Route, entry: Arc<Entry>| async move { entry.transport.open_session(owner, pty, command, sink).await };
        Ok(self.open_on(connection, None, mode, terminal, open).await?.0)
    }

    pub(super) async fn open_shell<T: Send + 'static>(
        &self,
        connection: Uuid,
        mode: Mode,
        owner: ChannelOwner,
        shell: impl Fn(&ConnectionOptions, bool) -> (PtyRequest, Box<dyn FnMut(ChannelEvent) + Send>, T) + Send + 'static,
    ) -> Result<(SessionChannel, watch::Receiver<Option<Disconnect>>, (ConnectionOptions, Shell), Line, T), ManagerError> {
        let owner = session_owner(mode, owner);
        let open = move |route: &Route, entry: Arc<Entry>| {
            let (mut options, shell_of) = (route.options.clone(), route.shell());
            options.shell_integration &= !entry.transport.windows();
            let line = Line(entry.id);
            let command = options.shell_integration.then(crate::shell::remote_command);
            let mut made = shell(&options, false);
            async move {
                let mut tried = 0;
                loop {
                    let (pty, sink, first) = made;
                    let opened = match entry.transport.open_session(owner, Some(pty), command.clone(), sink).await {
                        Err(ChannelError::Rejected(_)) if command.is_some() => {
                            log::warn!(target: "ssh.channel", "exec rejected, falling back to shell conn={connection}");
                            let (pty, sink, made) = shell(&options, true);
                            entry.transport.open_session(owner, Some(pty), None, sink).await.map(|channel| (channel, made))
                        }
                        opened => opened.map(|channel| (channel, first)),
                    };
                    if let Some(wait) = again(&entry, &mut tried, &opened) {
                        tokio::time::sleep(wait).await;
                        made = shell(&options, false);
                        continue;
                    }
                    let (channel, made) = opened.inspect_err(|error| {
                        log::error!(target: "ssh.channel", "terminal open failed conn={connection} reason={error}");
                    })?;
                    return Ok((channel, (options, shell_of), line, made));
                }
            }
        };
        let ((channel, options, line, made), closed) = self.open_on(connection, None, mode, matches!(owner, ChannelOwner::Terminal(_)), open).await?;
        Ok((channel, closed, options, line, made))
    }

    pub async fn open_stream(&self, connection: Uuid, mode: Mode, owner: ChannelOwner, target: StreamTarget) -> Result<StreamChannel, ManagerError> {
        let open = move |_: &Route, entry: Arc<Entry>| async move { entry.transport.open_stream(owner, target).await };
        Ok(self.open_on(connection, None, mode, false, open).await?.0)
    }

    pub(super) async fn open_channel_pinned(
        &self,
        connection: Uuid,
        pinned: &Key,
        mode: Mode,
        owner: ChannelOwner,
        command: Option<String>,
        sink: Box<dyn FnMut(ChannelEvent) + Send>,
    ) -> Result<SessionChannel, ManagerError> {
        let open = move |_: &Route, entry: Arc<Entry>| async move {
            refuse_sh(&entry)?;
            entry.transport.open_session(owner, None, command, sink).await
        };
        Ok(self.open_on(connection, Some(pinned), mode, false, open).await?.0)
    }

    pub fn start_pin(self: &Arc<ConnectionManager>, connection: Uuid, events: Box<dyn Fn(SessionEvent) + Send + Sync>) -> RunningPin {
        RunningPin::start(self, connection, events)
    }

    pub(super) async fn attach<T, F>(
        &self,
        connection: Uuid,
        pinned: Option<&Key>,
        mode: Mode,
        hold: impl FnOnce(Arc<Entry>) -> F,
    ) -> Result<Attached<T>, ManagerError>
    where
        F: Future<Output = Result<T, ChannelError>> + Send + 'static,
        T: Send + 'static,
    {
        let open = move |route: &Route, entry: Arc<Entry>| {
            let (key, holding) = (route.key.clone(), hold(entry.clone()));
            async move { Ok((entry, key, holding.await?)) }
        };
        let ((entry, key, held), closed) = self.open_on(connection, pinned, mode, false, open).await?;
        Ok(Attached { entry, key, held, closed })
    }

    pub(super) async fn current(&self, connection: Uuid, key: &Key, entry: &Arc<Entry>) -> bool {
        if self.is_locked() {
            return self.ensure_active().is_ok();
        }
        let (vault, locked, home) = (self.vault.clone(), self.locked.clone(), self.home.clone());
        let (key, entry) = (key.clone(), entry.clone());
        #[cfg(test)]
        let hook = self.before_commit.lock().unwrap().take();
        let current = off_executor(&self.runtime, move || {
            let read = || unlocked(&vault, &locked).map(|vault| resolve(&vault, connection));
            match read() {
                None => return true,
                Some(Ok(route)) if route.key == key => {}
                Some(_) => return false,
            }
            match trusted(&vault, &locked, &home, &entry) {
                None => return true,
                Some(Ok(true)) => {}
                Some(_) => return false,
            }
            #[cfg(test)]
            if let Some(hook) = hook {
                hook();
            }
            read().is_none_or(|again| again.is_ok_and(|again| again.key == key))
        })
        .await;
        (current || self.is_locked()) && self.ensure_active().is_ok()
    }

    pub(super) fn pooled_line(&self, key: &Key) -> Option<Line> {
        self.state
            .lock()
            .unwrap()
            .pool
            .get(key)
            .filter(|entry| !entry.transport.is_closed())
            .map(|entry| Line(entry.id))
    }

    pub(super) fn evict(&self, key: &Key, entry: &Arc<Entry>) {
        forget(&mut self.state.lock().unwrap(), key, entry);
    }

    fn entry(&self, line: Line) -> Option<Arc<Entry>> {
        self.state.lock().unwrap().lines.get(&line.0).and_then(Weak::upgrade)
    }

    pub(super) fn line_connection(&self, line: Line) -> String {
        self.entry(line)
            .map_or_else(|| format!("unknown line={}", line.0), |entry| entry.connection.to_string())
    }

    pub fn line_endpoint(&self, line: Line) -> Option<(String, Endpoint)> {
        self.entry(line).map(|entry| (entry.user.clone(), entry.endpoint.clone()))
    }

    pub fn line_reached(&self, line: Line) -> Option<Reached> {
        let entry = self.entry(line)?;
        Some(Reached {
            user: entry.user.clone(),
            endpoint: entry.endpoint.clone(),
            fingerprint: fingerprint(&entry.accepted.last()?.key),
        })
    }

    pub fn line_windows(&self, line: Line) -> bool {
        self.entry(line).is_some_and(|entry| entry.transport.windows())
    }

    pub(super) async fn held(&self, line: Line) -> Result<Arc<Entry>, ManagerError> {
        self.ensure_unlocked()?;
        let lost = || ManagerError::Channel(ChannelError::TransportLost);
        let entry = self.entry(line).filter(|entry| !entry.transport.is_closed()).ok_or_else(lost)?;
        let (vault, locked, home, checked) = (self.vault.clone(), self.locked.clone(), self.home.clone(), entry.clone());
        #[cfg(test)]
        let hook = self.before_commit.lock().unwrap().take();
        let trust = off_executor(&self.runtime, move || {
            #[cfg(test)]
            if let Some(hook) = hook {
                hook();
            }
            trusted(&vault, &locked, &home, &checked)
        })
        .await;
        match trust {
            None => return Err(ManagerError::Locked),
            Some(Err(error)) => return Err(ManagerError::Profile(error)),
            Some(Ok(false)) => return Err(lost()),
            Some(Ok(true)) => {}
        }
        self.ensure_unlocked()?;
        Ok(entry)
    }

    pub async fn reachable(self: &Arc<Self>, line: Line, port: Option<u16>) -> bool {
        const LIMIT: Duration = Duration::from_secs(10);
        let since = self.lock_changes();
        let manager = self.clone();
        let Ok((task, _tracked)) = self.tracked(&since, async move {
            tokio::time::timeout(LIMIT, manager.check_route(line, port, LIMIT)).await.unwrap_or(Ok(false))
        }) else {
            return false;
        };
        self.joined(task, "firewall verification").await.unwrap_or(false) && !since.has_changed().unwrap_or(true) && !self.is_locked()
    }

    pub async fn save_ssh_port(&self, line: Line, port: u16) -> bool {
        let Ok(entry) = self.held(line).await else { return false };
        let Some((checked, revision)) = entry.verified_port.lock().unwrap().take() else {
            return false;
        };
        if checked != port {
            return false;
        }
        let home = self.home.clone();
        let locked = self.locked.clone();
        self.with_vault(move |vault| {
            if *locked.borrow() {
                return false;
            }
            let Some(last) = entry.accepted.last() else { return false };
            let mut endpoint = last.endpoint.clone();
            endpoint.port = port;
            let Ok(keys) = vault.trusted_host_keys(&endpoint) else { return false };
            let trust = decide(&endpoint, &last.key, &keys, &openssh_files(&home, last.known_hosts.as_deref()));
            let key = match trust {
                TrustState::Trusted => None,
                TrustState::Unknown => Some(&last.key),
                _ => return false,
            };
            vault.move_ssh_port(entry.connection, revision, port, key).is_ok()
        })
        .await
    }

    async fn check_route(&self, line: Line, port: Option<u16>, limit: Duration) -> Result<bool, ManagerError> {
        let original = self.held(line).await?;
        let target = self
            .state
            .lock()
            .unwrap()
            .pool
            .iter()
            .find(|(_, entry)| Arc::ptr_eq(entry, &original))
            .and_then(|(key, _)| key.last().map(|&(id, _)| id))
            .ok_or_else(changed)?;
        let route = self.route(target).await?;
        if self.pooled_line(&route.key) != Some(line) || route.hops.len() != original.accepted.len() {
            return Ok(false);
        }
        let mode = if port.is_some() { Mode::Interactive } else { Mode::Unattended };
        let mut policy = self.policy(&route, mode, None, false, None).await;
        Arc::get_mut(&mut policy).ok_or_else(changed)?.pinned = Some(original.accepted.iter().map(|a| a.key.clone()).collect());
        let mut spec = policy.configure(self.probe_spec(&route));
        if let Some(port) = port {
            *original.verified_port.lock().unwrap() = None;
            spec.hops.last_mut().ok_or_else(changed)?.endpoint.port = port;
        }
        spec.timeouts.connect = limit;
        spec.timeouts.handshake = limit;
        match connect(spec, policy.clone()).await {
            Ok(transport) => transport.close(),
            Err(ConnectError::Auth {
                hop,
                error: AuthError::Exhausted { .. } | AuthError::InteractionRequired | AuthError::Credential(_),
            }) if port.is_none() && hop + 1 == route.hops.len() => {}
            Err(_) => return Ok(false),
        }
        if policy.stale.load(Ordering::SeqCst) || policy.presented.lock().unwrap().len() != original.accepted.len() {
            return Ok(false);
        }
        self.held(line).await?;
        let valid = self.pooled_line(&route.key) == Some(line) && self.route(target).await?.key == route.key;
        if valid && let Some(port) = port {
            *original.verified_port.lock().unwrap() = Some((port, route.key.last().ok_or_else(changed)?.1));
        }
        Ok(valid)
    }

    pub(super) async fn probe(&self, route: &Route, mode: Mode, key: Uuid) -> Result<KeyProbe, ManagerError> {
        let lock = self.lock_changes();
        let spec = self.probe_spec(route);
        let policy = self.policy(route, mode, None, mode == Mode::Interactive, None);
        let (task, _tracked) = self.tracked(&lock, async move {
            let policy = policy.await;
            let probed = probe_public_key(policy.configure(spec), policy.clone(), key).await;
            probed.map_err(|error| failed(&policy, error))
        })?;
        self.joined(task, "probe").await
    }

    pub async fn probe_alternative(&self, connection: Uuid, key: Uuid, mode: Mode) -> Result<(), ManagerError> {
        let route = self.route(connection).await?;
        let keys = self.with_vault(Vault::list_keys).await.map_err(super::deploy::key_error)?;
        let info = keys.into_iter().find(|info| info.id == key).ok_or(ConnectionError::NotFound)?;
        let public = PublicKey::from_openssh(&info.public_openssh).map_err(|_| ConnectionError::Invalid(ConnectionField::Key))?;
        self.alternative(&route, &public, mode).await
    }

    pub(super) async fn alternative(&self, route: &Route, public: &PublicKey, mode: Mode) -> Result<(), ManagerError> {
        let keys = self.with_vault(Vault::list_keys).await.map_err(super::deploy::key_error)?;
        let same: Vec<Uuid> = keys
            .iter()
            .filter(|info| PublicKey::from_openssh(&info.public_openssh).is_ok_and(|key| key.key_data() == public.key_data()))
            .map(|info| info.id)
            .collect();
        let mut spec = self.probe_spec(route);
        for hop in &mut spec.hops {
            hop.auth.retain(|auth| !matches!(auth, AuthKind::PublicKey(id) if same.contains(id)));
        }
        if spec.hops.iter().any(|hop| hop.auth.is_empty()) {
            return Err(ManagerError::NoAlternative);
        }
        let policy = self.policy(route, mode, None, mode == Mode::Interactive, Some(public.clone()));
        let (task, _tracked) = self.tracked(&self.lock_changes(), async move {
            let policy = policy.await;
            let transport = connect(policy.configure(spec), policy.clone()).await.map_err(|error| failed(&policy, error))?;
            transport.close();
            Ok(())
        })?;
        match self.joined(task, "probe").await {
            Err(ManagerError::Connect(ConnectError::Auth {
                error: AuthError::Cancelled | AuthError::InteractionRequired,
                ..
            })) => Err(ManagerError::AlternativeNeedsConfirmation),
            Err(ManagerError::Connect(ConnectError::Auth {
                error: AuthError::Exhausted { .. },
                ..
            })) => Err(ManagerError::AlternativeRejected),
            result => result,
        }
    }

    pub async fn test_connection(
        &self,
        prompt: Uuid,
        saved: Option<(Uuid, u64)>,
        draft: ConnectionDraft,
        password: SecretChange,
        proxy_password: SecretChange,
    ) -> Result<TrialReport, ManagerError> {
        let lock = self.lock_changes();
        self.ensure_active()?;
        let changed = |lock: &watch::Receiver<bool>| lock.has_changed().unwrap_or(true);
        let (vault, locked) = (self.vault.clone(), self.locked.clone());
        let prepared = off_executor(&self.runtime, move || {
            let vault = unlocked(&vault, &locked).ok_or(ManagerError::Locked)?;
            let (route, same_login, same_proxy) = trial_route(&vault, prompt, saved, draft)?;
            let trial = Trial {
                saved,
                password,
                proxy_password,
                same_login,
                same_proxy,
            };
            Ok::<_, ManagerError>((route, trial))
        })
        .await;
        let (route, trial) = match prepared {
            _ if changed(&lock) => return Err(ManagerError::Locked),
            prepared => prepared?,
        };
        #[cfg(test)]
        self.checkpoint();
        let (spec, policy) = (self.spec(&route), self.policy(&route, Mode::Interactive, Some(trial), false, None));
        let mut changes = lock.clone();
        let (task, _tracked) = self.tracked(&lock, async move {
            let policy = policy.await;
            let transport = tokio::select! {
                biased;
                _ = changes.changed() => return Err(ManagerError::Locked),
                connected = connect(spec, policy.clone()) => connected.map_err(|error| failed(&policy, error))?,
            };
            let shown = {
                let presented = policy.presented.lock().unwrap();
                fingerprint(&presented[presented.len() - 1].key)
            };
            let report = tokio::select! {
                biased;
                _ = changes.changed() => Err(ManagerError::Locked),
                report = trial::measure(&transport, prompt, shown) => report.map_err(ManagerError::Channel),
            };
            transport.close();
            report
        })?;
        match task.await {
            Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
            _ if changed(&lock) => Err(ManagerError::Locked),
            Ok(report) => report,
            Err(_) => Err(ManagerError::Connect(ConnectError::Protocol {
                hop: 0,
                error: "trial task failed".to_owned(),
            })),
        }
    }

    fn tracked<T: Send + 'static>(
        &self,
        since: &watch::Receiver<bool>,
        work: impl Future<Output = T> + Send + 'static,
    ) -> Result<(JoinHandle<T>, Tracked), ManagerError> {
        let mut state = self.state.lock().unwrap();
        self.ensure_unlocked()?;
        if since.has_changed().unwrap_or(true) {
            return Err(ManagerError::Locked);
        }
        let id = state.next_dial;
        state.next_dial += 1;
        let task = self.runtime.spawn(work);
        state.probes.insert(id, task.abort_handle());
        let tracked = Tracked {
            state: self.state.clone(),
            id,
            abort: task.abort_handle(),
        };
        Ok((task, tracked))
    }

    async fn joined<T>(&self, task: JoinHandle<Result<T, ManagerError>>, what: &str) -> Result<T, ManagerError> {
        match task.await {
            Ok(result) => result,
            Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
            Err(_) if self.is_locked() => Err(ManagerError::Locked),
            Err(_) => Err(ManagerError::Connect(ConnectError::Protocol {
                hop: 0,
                error: format!("{what} task failed"),
            })),
        }
    }

    #[cfg(test)]
    pub(super) fn checkpoint(&self) {
        let hook = self.before_commit.lock().unwrap().take();
        if let Some(hook) = hook {
            hook();
        }
    }

    pub(super) async fn with_vault<T: Send + 'static>(&self, work: impl FnOnce(&Vault) -> T + Send + 'static) -> T {
        self.with_vault_mut(move |vault| work(vault)).await
    }

    pub(super) async fn with_vault_mut<T: Send + 'static>(&self, work: impl FnOnce(&mut Vault) -> T + Send + 'static) -> T {
        let vault = self.vault.clone();
        off_executor(&self.runtime, move || work(&mut vault.lock().unwrap())).await
    }

    pub(super) fn commit<T>(&self, start: impl FnOnce() -> T) -> Result<T, ManagerError> {
        let _state = self.state.lock().unwrap();
        self.ensure_unlocked()?;
        Ok(start())
    }

    pub(super) async fn open_on<T, F>(
        &self,
        connection: Uuid,
        pinned: Option<&Key>,
        mode: Mode,
        terminal: bool,
        open: impl FnOnce(&Route, Arc<Entry>) -> F,
    ) -> Result<(T, watch::Receiver<Option<Disconnect>>), ManagerError>
    where
        F: Future<Output = Result<T, ChannelError>> + Send + 'static,
        T: Send + 'static,
    {
        let (opening, closed) = loop {
            let (route, entry) = self.pooled(connection, pinned, mode, terminal).await?;
            if !self.still_trusted(&entry).await? {
                self.evict(&route.key, &entry);
                continue;
            }
            #[cfg(test)]
            self.checkpoint();
            let current = self.route(connection).await?;
            if current.key != route.key {
                continue;
            }
            let state = self.state.lock().unwrap();
            self.ensure_unlocked()?;
            if !state.pool.get(&route.key).is_some_and(|pooled| Arc::ptr_eq(pooled, &entry)) {
                continue;
            }
            let closed = entry.transport.closed();
            break (self.runtime.spawn(open(&current, entry)), closed);
        };
        let _abort = AbortOnDrop(opening.abort_handle());
        match opening.await {
            Ok(channel) => Ok((channel.map_err(ManagerError::Channel)?, closed)),
            Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
            Err(_) => Err(ManagerError::Channel(ChannelError::TransportLost)),
        }
    }

    pub async fn trust_host_key(&self, connection: Uuid, endpoint: &Endpoint, key: &PublicKey) -> Result<(), ManagerError> {
        let profile = self
            .with_vault(move |vault| vault.get_connection(connection))
            .await?
            .ok_or(ManagerError::Profile(ConnectionError::NotFound))?;
        let home = self.home.clone();
        let known_hosts = profile.known_hosts.clone();
        let files = off_executor(&self.runtime, move || openssh_files(&home, known_hosts.as_deref())).await;
        let (endpoint, key) = (endpoint.clone(), key.clone());
        self.with_vault(move |vault| {
            let allowed = |rokan: &[PublicKey]| {
                matches!(
                    decide(&endpoint, &key, rokan, &files),
                    TrustState::Unknown | TrustState::Undecidable(Undecidable::CertAuthorityOnly)
                )
            };
            if vault.trust_host_key_if(&endpoint, &key, allowed)? {
                return Ok(());
            }
            Err(refused(vault, connection, profile.revision, &endpoint, &key, &files)?)
        })
        .await
    }

    pub async fn resolve_host_key(
        &self,
        connection: Uuid,
        revision: u64,
        endpoint: &Endpoint,
        key: &PublicKey,
        seen: TrustKind,
        shown: &[String],
    ) -> Result<(), ManagerError> {
        let profile = self
            .with_vault(move |vault| vault.get_connection(connection))
            .await?
            .ok_or(ConnectionError::NotFound)?;
        let home = self.home.clone();
        let files = off_executor(&self.runtime, move || openssh_files(&home, profile.known_hosts.as_deref())).await;
        let (endpoint, key, shown) = (endpoint.clone(), key.clone(), shown.to_vec());
        self.with_vault(move |vault| {
            let current = vault.get_connection(connection)?.ok_or(ConnectionError::NotFound)?;
            if current.revision != revision || endpoint.port != current.port || endpoint_host(&endpoint).ok().as_ref() != Some(&current.host) {
                return Err(changed());
            }
            let endpoint = &Endpoint {
                host: current.host,
                port: current.port,
            };
            let state = |rokan: &[PublicKey]| decide(endpoint, &key, rokan, &files);
            let written = match seen {
                TrustKind::Unknown => vault.trust_host_key_if(endpoint, &key, |rokan| state(rokan) == TrustState::Unknown)?,
                TrustKind::CertAuthorityOnly => {
                    vault.trust_host_key_if(endpoint, &key, |rokan| state(rokan) == TrustState::Undecidable(Undecidable::CertAuthorityOnly))?
                }
                TrustKind::Mismatch => vault.replace_host_key_if(endpoint, &key, |rokan| match state(rokan) {
                    TrustState::Mismatch { known } => {
                        let old: BTreeSet<String> = known.iter().map(|k| fingerprint(&k.key)).collect();
                        known.iter().all(|k| k.source == KeySource::Rokan) && old == shown.iter().cloned().collect()
                    }
                    _ => false,
                })?,
            };
            if written {
                return Ok(());
            }
            Err(refused(vault, connection, revision, endpoint, &key, &files)?)
        })
        .await
    }

    pub fn set_locked(&self, locked: bool) {
        self.locked.send_replace(locked);
        if locked {
            drop(self.vault.lock().unwrap());
            let mut state = self.state.lock().unwrap();
            for (_, dial) in state.dials.drain() {
                finish(&dial.done, Err(DialFailure::Locked));
                dial.abort.abort();
            }
            for (_, probe) in state.probes.drain() {
                probe.abort();
            }
        }
    }

    pub(super) fn ensure_active(&self) -> Result<(), ManagerError> {
        self.keychain.ensure_active().map_err(|error| ManagerError::Profile(error.into()))
    }

    pub(super) fn ensure_unlocked(&self) -> Result<(), ManagerError> {
        self.ensure_active()?;
        if self.is_locked() { Err(ManagerError::Locked) } else { Ok(()) }
    }

    pub fn is_locked(&self) -> bool {
        *self.locked.borrow()
    }

    pub fn lock_vault(&self) {
        self.set_locked(true);
        let mut vault = self.vault.lock().unwrap();
        vault.clear_key();
        let interrupted = vault.needs_restart();
        drop(vault);
        if interrupted {
            for entry in self.state.lock().unwrap().lines.values().filter_map(Weak::upgrade) {
                entry.transport.close();
            }
        }
    }

    pub fn change_root(&self, unlocked: &Unlocked, new_root: &RootKey, password: Option<(&[u8], Params)>) -> Result<(), ManagerError> {
        let lock = self.lock_changes();
        let mut vault = self.vault.lock().unwrap();
        self.ensure_active()?;
        let state = lock.borrow();
        if *state || state.has_changed() {
            return Err(ManagerError::Locked);
        }
        let prepared = vault.keychain().prepare_root(unlocked, new_root, password).map_err(ConnectionError::from)?;
        vault.change_root(new_root, &prepared).map_err(ConnectionError::from)?;
        Ok(())
    }

    pub fn unlock_vault(&self, root: &RootKey) -> Result<(), VaultError> {
        self.vault.lock().unwrap().install_keys(root)?;
        self.set_locked(false);
        Ok(())
    }

    pub fn lock_changes(&self) -> watch::Receiver<bool> {
        self.locked.subscribe()
    }

    async fn pooled(&self, connection: Uuid, pinned: Option<&Key>, mode: Mode, terminal: bool) -> Result<(Route, Arc<Entry>), ManagerError> {
        loop {
            self.ensure_unlocked()?;
            let route = self.route(connection).await?;
            if let Some(pinned) = pinned
                && *pinned != route.key
            {
                return Err(changed());
            }
            let (mut outcome, waiter) = {
                let mut state = self.state.lock().unwrap();
                self.ensure_unlocked()?;
                match state.pool.get(&route.key) {
                    Some(entry) if !entry.transport.is_closed() && (!terminal || route.agent.is_none() || entry.forward_agent) => {
                        return Ok((route, entry.clone()));
                    }
                    _ => self.dial(&mut state, &route, mode),
                }
            };
            let done = outcome.wait_for(Option::is_some).await.map(|done| done.clone());
            drop(waiter);
            match done {
                Ok(Some(Err(DialFailure::Stale))) => {}
                Ok(Some(Err(failure))) => return Err(failure.into()),
                Ok(_) => {}
                Err(_) => return Err(dial_failed().into()),
            }
        }
    }

    pub(super) async fn route(&self, connection: Uuid) -> Result<Route, ManagerError> {
        self.with_vault(move |vault| resolve(vault, connection)).await
    }

    async fn still_trusted(&self, entry: &Arc<Entry>) -> Result<bool, ManagerError> {
        let (vault, locked, home, entry) = (self.vault.clone(), self.locked.clone(), self.home.clone(), entry.clone());
        off_executor(&self.runtime, move || {
            trusted(&vault, &locked, &home, &entry).unwrap_or(Ok(true)).map_err(ManagerError::Profile)
        })
        .await
    }

    fn dial(&self, state: &mut State, route: &Route, mode: Mode) -> (Outcome, Waiter) {
        let slot = (route.key.clone(), mode);
        if let Some(dial) = state.dials.get_mut(&slot) {
            dial.waiters += 1;
            let waiter = Waiter {
                state: self.state.clone(),
                slot,
                id: dial.id,
            };
            return (dial.done.subscribe(), waiter);
        }
        let id = state.next_dial;
        state.next_dial += 1;
        let done: Done = Arc::new(watch::Sender::new(None));
        let (spec, policy, locked) = (self.spec(route), self.policy(route, mode, None, true, None), self.locked.clone());
        let target = route.hops.last().expect("a route ends at its target");
        let (connection, endpoint, user) = (target.connection, target.endpoint.clone(), target.user.clone());
        let (shared, guarded) = (self.state.clone(), (slot.clone(), done.clone()));
        let (vault, runtime) = (self.vault.clone(), self.runtime.clone());
        let task = self.runtime.spawn(async move {
            let (slot, done) = guarded;
            let mut guard = DialGuard {
                state: shared.clone(),
                slot,
                id,
                done,
                finished: false,
            };
            let policy = policy.await;
            let spec = policy.configure(spec);
            let forward_agent = spec.agent.is_some();
            let connected = connect(spec, policy.clone()).await;
            let result = {
                let mut state = shared.lock().unwrap();
                let current = state.dials.get(&guard.slot).is_some_and(|dial| dial.id == id);
                if current {
                    state.dials.remove(&guard.slot);
                }
                guard.finished = true;
                match connected {
                    Ok(transport) if current && !*locked.borrow() => {
                        let accepted = std::mem::take(&mut *policy.presented.lock().unwrap());
                        let entry = Arc::new(Entry {
                            method: *policy.method.lock().unwrap(),
                            verified_port: Mutex::default(),
                            user,
                            connection,
                            endpoint,
                            id,
                            transport,
                            forward_agent,
                            accepted,
                            sftp: Default::default(),
                            ahead: Default::default(),
                            collect: Default::default(),
                            docker: Default::default(),
                            shell: Default::default(),
                            control: Default::default(),
                        });
                        state.pool.insert(guard.slot.0.clone(), entry.clone());
                        state.lines.insert(id, Arc::downgrade(&entry));
                        let dialled = entry.clone();
                        runtime.spawn_blocking(move || remember_system(&vault.lock().unwrap(), &dialled));
                        tokio::spawn(hold(Arc::downgrade(&shared), guard.slot.0.clone(), entry));
                        Ok(())
                    }
                    Ok(transport) => {
                        transport.close();
                        Err(DialFailure::Locked)
                    }
                    Err(_) if policy.stale.load(Ordering::SeqCst) => Err(DialFailure::Stale),
                    Err(error) => Err(match policy.refusal.lock().unwrap().take() {
                        Some(refusal) => DialFailure::HostKey(refusal),
                        None => match error {
                            ConnectError::Auth {
                                hop,
                                error: AuthError::Exhausted { ref attempted, .. },
                            } if mode == Mode::Unattended && attempted.is_empty() => DialFailure::Connect(ConnectError::Auth {
                                hop,
                                error: AuthError::InteractionRequired,
                            }),
                            ConnectError::Auth {
                                hop,
                                error: AuthError::Exhausted { .. } | AuthError::Agent(_) | AuthError::Credential(_),
                            } => {
                                let server = &policy.hops[hop];
                                let banner = policy.last_banner.lock().unwrap().take().filter(|(id, _)| *id == hop).map(|(_, text)| text);
                                DialFailure::Login(Box::new(super::LoginError {
                                    connection: server.connection,
                                    address: format!("{}@{}", server.user, server.endpoint.authority()),
                                    banner,
                                    cause: error,
                                }))
                            }
                            _ => DialFailure::from(error),
                        },
                    }),
                }
            };
            finish(&guard.done, result);
        });
        state.dials.insert(
            slot.clone(),
            Dial {
                id,
                done: done.clone(),
                abort: task.abort_handle(),
                waiters: 1,
            },
        );
        let waiter = Waiter {
            state: self.state.clone(),
            slot,
            id,
        };
        (done.subscribe(), waiter)
    }

    fn spec(&self, route: &Route) -> ConnectSpec {
        ConnectSpec {
            hops: route
                .hops
                .iter()
                .map(|hop| HopSpec {
                    endpoint: hop.endpoint.clone(),
                    user: hop.user.clone(),
                    auth: hop.auth.clone(),
                })
                .collect(),
            proxy: route.proxy.clone(),
            timeouts: Timeouts {
                keepalive: route.keepalive,
                ..self.settings.timeouts
            },
            agent: route.agent.clone(),
        }
    }

    fn probe_spec(&self, route: &Route) -> ConnectSpec {
        ConnectSpec {
            agent: None,
            ..self.spec(route)
        }
    }

    fn policy(
        &self,
        route: &Route,
        mode: Mode,
        trial: Option<Trial>,
        banners: bool,
        excluded: Option<PublicKey>,
    ) -> impl Future<Output = Arc<Policy>> + Send + 'static {
        let (hops, pinned) = (route.hops.clone(), route.key.clone());
        let (vault, prompts, home, locked, runtime) = (
            self.vault.clone(),
            self.prompts.clone(),
            self.home.clone(),
            self.locked.clone(),
            self.runtime.clone(),
        );
        async move {
            let known = {
                let (vault, home, hops) = (vault.clone(), home.clone(), hops.clone());
                off_executor(&runtime, move || hops.iter().map(|hop| known_keys(&vault, &home, hop)).collect()).await
            };
            Arc::new(Policy {
                vault,
                prompts,
                home,
                locked,
                runtime,
                mode,
                route: pinned,
                hops,
                known,
                pinned: None,
                method: Mutex::default(),
                presented: Mutex::default(),
                refusal: Mutex::default(),
                stale: Default::default(),
                trial,
                banners,
                last_banner: Mutex::new(None),
                excluded,
            })
        }
    }
}

pub(super) fn again<T>(entry: &Entry, tried: &mut usize, opened: &Result<T, ChannelError>) -> Option<Duration> {
    let retry = matches!(opened, Err(ChannelError::Refused(_))) && *tried < RETRY.len() && (*tried > 0 || entry.step_aside());
    *tried += usize::from(retry);
    retry.then(|| {
        let delay = RETRY[*tried - 1];
        log::warn!(target: "ssh.channel", "retry refused channel conn={} attempt={} delay_ms={}", entry.connection, *tried, delay.as_millis());
        delay
    })
}

pub(super) struct AbortOnDrop(pub(super) AbortHandle);

struct Tracked {
    state: Arc<Mutex<State>>,
    id: u64,
    abort: AbortHandle,
}

impl Drop for Tracked {
    fn drop(&mut self) {
        self.abort.abort();
        if let Ok(mut state) = self.state.lock() {
            state.probes.remove(&self.id);
        }
    }
}

pub(super) fn changed() -> ManagerError {
    ManagerError::Profile(ConnectionError::RouteChanged)
}

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl Drop for Waiter {
    fn drop(&mut self) {
        let Ok(mut state) = self.state.lock() else {
            return;
        };
        let Some(dial) = state.dials.get_mut(&self.slot).filter(|dial| dial.id == self.id) else {
            return;
        };
        dial.waiters -= 1;
        if dial.waiters == 0
            && let Some(dial) = state.dials.remove(&self.slot)
        {
            dial.abort.abort();
        }
    }
}

impl Drop for DialGuard {
    fn drop(&mut self) {
        if self.finished {
            return;
        }
        if let Ok(mut state) = self.state.lock()
            && state.dials.get(&self.slot).is_some_and(|dial| dial.id == self.id)
        {
            state.dials.remove(&self.slot);
        }
        finish(&self.done, Err(dial_failed()));
    }
}

fn finish(done: &Done, result: Result<(), DialFailure>) {
    done.send_if_modified(|outcome| {
        if outcome.is_some() {
            return false;
        }
        *outcome = Some(result);
        true
    });
}

fn dial_failed() -> DialFailure {
    DialFailure::Connect(ConnectError::Protocol {
        hop: 0,
        error: "dial task failed".to_owned(),
    })
}

async fn hold(state: Weak<Mutex<State>>, key: Key, entry: Arc<Entry>) {
    let _ = entry.transport.closed().wait_for(Option::is_some).await;
    if let Some(state) = state.upgrade() {
        let mut state = state.lock().unwrap();
        state.lines.remove(&entry.id);
        forget(&mut state, &key, &entry);
    }
}

fn forget(state: &mut State, key: &Key, entry: &Arc<Entry>) {
    if state.pool.get(key).is_some_and(|pooled| Arc::ptr_eq(pooled, entry)) {
        state.pool.remove(key);
    }
}

fn refused(
    vault: &Vault,
    connection: Uuid,
    revision: u64,
    endpoint: &Endpoint,
    key: &PublicKey,
    files: &[OpenSshFile],
) -> Result<ManagerError, ConnectionError> {
    Ok(ManagerError::HostKey {
        connection,
        endpoint: endpoint.clone(),
        state: decide(endpoint, key, &vault.trusted_host_keys(endpoint)?, files),
        fingerprint: fingerprint(key),
        key: Box::new(key.clone()),
        revision,
    })
}

fn failed(policy: &Policy, error: ConnectError) -> ManagerError {
    let failure = match policy.stale.load(Ordering::SeqCst) {
        true => DialFailure::Stale,
        false => policy
            .refusal
            .lock()
            .unwrap()
            .take()
            .map_or_else(|| DialFailure::from(error), DialFailure::HostKey),
    };
    failure.into()
}

fn trial_route(vault: &Vault, prompt: Uuid, saved: Option<(Uuid, u64)>, draft: ConnectionDraft) -> Result<(Route, bool, bool), ManagerError> {
    let load = |id: Uuid| vault.get_connection(id)?.ok_or(ConnectionError::NotFound);
    let old = match saved {
        Some((id, version)) => {
            let old = load(id)?;
            if old.edit_version != version {
                return Err(ConnectionError::Changed.into());
            }
            Some(old)
        }
        None => None,
    };
    let draft = validate_in(&vault.store.conn, old.as_ref(), draft)?;
    let jumps = draft.jump.iter().map(|&id| load(id)).collect::<Result<Vec<_>, _>>()?;
    let incomplete = jumps
        .iter()
        .map(|jump| (jump.id, &jump.incomplete))
        .chain([(prompt, &draft.incomplete)])
        .find(|(_, reasons)| !reasons.is_empty());
    if let Some((connection, _)) = incomplete {
        return Err(ConnectionError::Incomplete { connection }.into());
    }
    let same_login = old
        .as_ref()
        .is_some_and(|old| (&old.host, old.port, &old.user) == (&draft.host, draft.port, &draft.user));
    let same_proxy = old.as_ref().is_some_and(|old| old.proxy == draft.proxy);
    let key = jumps.iter().map(|jump| (jump.id, jump.revision)).collect();
    let mut hops: Vec<Hop> = jumps.into_iter().map(hop).collect();
    hops.push(Hop {
        connection: prompt,
        endpoint: Endpoint {
            host: draft.host,
            port: draft.port,
        },
        user: draft.user,
        auth: auth_kinds(draft.auth),
        known_hosts: draft.known_hosts,
        expected: draft.options.host_key.clone(),
    });
    let route = Route {
        key,
        hops,
        proxy: proxy_spec(draft.proxy),
        keepalive: (draft.options.keepalive != 0).then(|| Duration::from_secs(draft.options.keepalive.into())),
        agent: None,
        options: draft.options,
    };
    Ok((route, same_login, same_proxy))
}

fn proxy_spec(proxy: Option<ProxyConfig>) -> Option<ProxySpec> {
    proxy.map(|proxy| ProxySpec {
        kind: proxy.kind,
        endpoint: Endpoint {
            host: proxy.host,
            port: proxy.port,
        },
        user: proxy.user,
    })
}

fn resolve(vault: &Vault, connection: Uuid) -> Result<Route, ManagerError> {
    let load = |id: Uuid| vault.get_connection(id)?.ok_or(ConnectionError::NotFound);
    let target = load(connection)?;
    let mut profiles = target.jump.iter().map(|&id| load(id)).collect::<Result<Vec<_>, _>>()?;
    let proxy = proxy_spec(target.proxy.clone());
    let keepalive = (target.options.keepalive != 0).then(|| Duration::from_secs(target.options.keepalive.into()));
    let agent = target.options.forward_agent.then(|| {
        let path = target.auth.iter().find_map(|auth| match auth {
            AuthRef::AgentPath(path) => Some(path.clone()),
            _ => None,
        });
        path.map_or(AgentSource::Env, agent_source)
    });
    let options = target.options.clone();
    profiles.push(target);
    if let Some(profile) = profiles.iter().find(|p| !p.incomplete.is_empty()) {
        return Err(ManagerError::Profile(ConnectionError::Incomplete { connection: profile.id }));
    }
    let key = profiles.iter().map(|p| (p.id, p.revision)).collect();
    let mut hops: Vec<Hop> = profiles.into_iter().map(hop).collect();
    hops.last_mut().expect("a route ends at its target").expected = options.host_key.clone();
    Ok(Route {
        key,
        hops,
        proxy,
        keepalive,
        agent,
        options,
    })
}

fn unlocked<'a>(vault: &'a Mutex<Vault>, locked: &watch::Sender<bool>) -> Option<MutexGuard<'a, Vault>> {
    let vault = vault.lock().unwrap();
    (!*locked.borrow()).then_some(vault)
}

fn trusted(vault: &Mutex<Vault>, locked: &watch::Sender<bool>, home: &Path, entry: &Entry) -> Option<Result<bool, ConnectionError>> {
    for accepted in &entry.accepted {
        let rokan = match unlocked(vault, locked)?.trusted_host_keys(&accepted.endpoint) {
            Ok(rokan) => rokan,
            Err(error) => return Some(Err(error)),
        };
        let state = decide(&accepted.endpoint, &accepted.key, &rokan, &openssh_files(home, accepted.known_hosts.as_deref()));
        if state != TrustState::Trusted || !same_keys(&rokan, &accepted.rokan) {
            return Some(Ok(false));
        }
    }
    Some(Ok(true))
}

fn hop(profile: ConnectionProfile) -> Hop {
    Hop {
        connection: profile.id,
        endpoint: Endpoint {
            host: profile.host,
            port: profile.port,
        },
        user: profile.user,
        auth: auth_kinds(profile.auth),
        known_hosts: profile.known_hosts,
        expected: None,
    }
}

fn agent_source(path: PathBuf) -> AgentSource {
    if native_path(&path, std::env::consts::OS) {
        AgentSource::Path(path)
    } else {
        AgentSource::Env
    }
}

fn auth_kinds(auth: Vec<AuthRef>) -> Vec<AuthKind> {
    auth.into_iter()
        .map(|auth| match auth {
            AuthRef::Password => AuthKind::Password,
            AuthRef::Key(id) => AuthKind::PublicKey(id),
            AuthRef::Agent => AuthKind::Agent(AgentSource::Env),
            AuthRef::AgentPath(path) => AuthKind::Agent(agent_source(path)),
            AuthRef::KeyboardInteractive => AuthKind::KeyboardInteractive,
        })
        .collect()
}

impl From<ConnectError> for DialFailure {
    fn from(error: ConnectError) -> Self {
        match error {
            ConnectError::Auth { error: AuthError::Locked, .. } => DialFailure::Locked,
            error => DialFailure::Connect(error),
        }
    }
}

impl From<DialFailure> for ManagerError {
    fn from(failure: DialFailure) -> Self {
        match failure {
            DialFailure::Connect(error) => ManagerError::Connect(error),
            DialFailure::Login(error) => ManagerError::Login(error),
            DialFailure::HostKey(Refusal::Unexpected { connection, endpoint }) => ManagerError::HostKeyUnexpected { connection, endpoint },
            DialFailure::HostKey(Refusal::Key {
                connection,
                endpoint,
                state,
                fingerprint,
                key,
                revision,
            }) => ManagerError::HostKey {
                connection,
                endpoint,
                state,
                fingerprint,
                key,
                revision,
            },
            DialFailure::Locked => ManagerError::Locked,
            DialFailure::Stale => changed(),
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
